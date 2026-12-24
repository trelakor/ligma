//! Copies images that came to the GPU, on the threads that decode them and
//! run effects. Skia does it on the render thread, up to 40 ms for a big
//! one, in which nothing's drawn, and on the queue it draws with, which
//! frames wait on

use std::sync::{Mutex, OnceLock};

use skia_safe::gpu::d3d::TextureResourceInfo;
use skia_safe::gpu::{self, Protected, SurfaceOrigin};
use skia_safe::{ColorType, Image};
use windows::core::Interface;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};

use super::committed::SmallImages;
use super::draw::Img;

/// An image's texture with its mipmaps, all there, for Skia to wrap
#[derive(Clone)]
pub struct Uploaded {
    texture: ID3D12Resource,
    levels: u32,
}

// D3D12's are free-threaded
unsafe impl Send for Uploaded {}
unsafe impl Sync for Uploaded {}

impl Uploaded {
    /// `image`, which it was made from, on the GPU
    pub fn wrap(self, context: &mut gpu::DirectContext, image: &Image) -> Option<Image> {
        let info = TextureResourceInfo {
            resource: self.texture,
            alloc: None,
            resource_state: D3D12_RESOURCE_STATE_COMMON,
            format: DXGI_FORMAT_R8G8B8A8_UNORM,
            sample_count: 1,
            level_count: self.levels,
            sample_quality_pattern: 0,
            protected: Protected::No,
        };
        let texture = gpu::backend_textures::make_d3d((image.width(), image.height()), &info, "ligma image");
        gpu::images::borrow_texture_from(context, &texture, SurfaceOrigin::TopLeft, image.color_type(), image.alpha_type(), image.color_space())
    }
}

/// One image is copied at a time, so no more than one's copy on the way up
/// is held
#[derive(Default)]
pub struct Uploads(OnceLock<Mutex<Copier>>);

struct Copier {
    device: ID3D12Device,
    small: SmallImages,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    sent: u64,
    done: HANDLE,
}

unsafe impl Send for Copier {}

impl Drop for Copier {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.done) };
    }
}

impl Uploads {
    /// From now on copies to `device`, the render thread's
    pub fn start(&self, device: &ID3D12Device) {
        match Copier::new(device) {
            Ok(copier) => drop(self.0.set(Mutex::new(copier))),
            Err(error) => log::warn!("native renderer: images are copied to the GPU as they're drawn: {error}"),
        }
    }

    /// `img` copied to the GPU, where it can be. The render thread does it
    /// otherwise
    pub fn upload(&self, img: &mut Img) {
        let Some(copier) = self.0.get() else { return };
        let info = img.image.image_info();
        if info.color_type() != ColorType::RGBA8888 || img.image.is_texture_backed() {
            return;
        }
        let Some(pixels) = img.image.peek_pixels() else { return };
        let (width, height, row) = (info.width() as usize, info.height() as usize, pixels.row_bytes());
        let Some(bytes) = pixels.bytes() else { return };
        // Made before the others are waited for
        let smaller = smaller(bytes, row, width, height);
        let mut levels = vec![Level { bytes, row, height }];
        levels.extend(smaller.iter().map(|(bytes, width, height)| Level { bytes, row: width * 4, height: *height }));
        let _purpose = super::gpu_census::purpose("image");
        let mut copier = copier.lock().unwrap();
        #[cfg(test)]
        let _timed = super::span::alone("copy an image");
        let made = copier.copy((width, height), &levels);
        match made {
            Ok(texture) => img.uploaded = Some(Uploaded { texture, levels: levels.len() as u32 }),
            Err(error) => log::warn!("native renderer: an image couldn't be copied to the GPU: {error}"),
        }
    }
}

struct Level<'a> {
    bytes: &'a [u8],
    row: usize,
    height: usize,
}

impl Copier {
    fn new(device: &ID3D12Device) -> windows::core::Result<Self> {
        unsafe {
            let queue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_COPY, ..Default::default() })?;
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY)?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None)?;
            list.Close()?;
            Ok(Self { device: device.clone(), small: SmallImages::new(device), queue, allocator, list, fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?, sent: 0, done: CreateEventW(None, false, false, None)? })
        }
    }

    fn make(&self, heap: D3D12_HEAP_TYPE, desc: &D3D12_RESOURCE_DESC, state: D3D12_RESOURCE_STATES) -> windows::core::Result<ID3D12Resource> {
        let mut made: Option<ID3D12Resource> = None;
        unsafe { self.device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() }, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut made) }?;
        made.ok_or_else(|| windows::Win32::Foundation::E_OUTOFMEMORY.into())
    }

    /// A texture of `levels`, the first `size` big, once the GPU's copied
    /// them into it
    fn copy(&mut self, size: (usize, usize), levels: &[Level]) -> windows::core::Result<ID3D12Resource> {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: size.0 as u64,
            Height: size.1 as u32,
            DepthOrArraySize: 1,
            MipLevels: levels.len() as u16,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            ..Default::default()
        };
        // In the common state, which a copy takes it from and leaves it in
        let placed = self.small.place(&desc);
        let shares = placed.is_some();
        let texture = placed.map_or_else(|| self.make(D3D12_HEAP_TYPE_DEFAULT, &desc, D3D12_RESOURCE_STATE_COMMON), Ok)?;
        let _ = unsafe { texture.SetName(windows::core::w!("Ligma image")) };
        let mut places = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); levels.len()];
        let mut total = 0u64;
        unsafe { self.device.GetCopyableFootprints(&desc, 0, levels.len() as u32, 0, Some(places.as_mut_ptr()), None, None, Some(&mut total)) };
        let buffer = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: total,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let buffer = self.make(D3D12_HEAP_TYPE_UPLOAD, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ)?;
        unsafe {
            let mut at = std::ptr::null_mut();
            buffer.Map(0, Some(&D3D12_RANGE::default()), Some(&mut at))?;
            for (level, place) in levels.iter().zip(&places) {
                let to = (at as *mut u8).add(place.Offset as usize);
                let wide = place.Footprint.Width as usize * 4;
                for y in 0..level.height {
                    std::ptr::copy_nonoverlapping(level.bytes[y * level.row..][..wide].as_ptr(), to.add(y * place.Footprint.RowPitch as usize), wide);
                }
            }
            buffer.Unmap(0, None);
            self.allocator.Reset()?;
            self.list.Reset(&self.allocator, None)?;
            if shares {
                self.list.ResourceBarrier(&[super::committed::aliasing(&texture)]);
            }
            for (index, place) in places.iter().enumerate() {
                // Both borrowed, not dropped
                let to = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&texture),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: index as u32 },
                };
                let from = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&buffer),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *place },
                };
                self.list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            }
            self.list.Close()?;
            self.queue.ExecuteCommandLists(&[Some(self.list.cast::<ID3D12CommandList>()?)]);
            self.sent += 1;
            self.queue.Signal(&self.fence, self.sent)?;
            if self.fence.GetCompletedValue() < self.sent {
                self.fence.SetEventOnCompletion(self.sent, self.done)?;
                WaitForSingleObject(self.done, INFINITE);
            }
        }
        Ok(texture)
    }
}

/// Every level under `pixels`, `row` bytes a row, with its size, each half
/// the one before, as Skia makes mipmaps, whose own can't be read: the mean
/// of 2 by 2, or where a side's odd, of 3 with the middle one twice, each
/// rounded down
fn smaller(pixels: &[u8], row: usize, width: usize, height: usize) -> Vec<(Vec<u8>, usize, usize)> {
    let mut levels: Vec<(Vec<u8>, usize, usize)> = Vec::new();
    let (mut w, mut h) = (width, height);
    while w > 1 || h > 1 {
        let (from, row) = levels.last().map_or((pixels, row), |(level, w, _)| (&level[..], w * 4));
        let (to_w, to_h) = ((w / 2).max(1), (h / 2).max(1));
        // Where each pixel's weighed from, across and down
        let (across, down) = (weights(w), weights(h));
        let shift = across.iter().sum::<u32>().ilog2() + down.iter().sum::<u32>().ilog2();
        let mut to = vec![0u8; to_w * to_h * 4];
        let mut sums = vec![0u32; w * 4];
        for (y, to) in to.chunks_exact_mut(to_w * 4).enumerate() {
            sums.fill(0);
            for (weight, line) in down.iter().zip(y * 2..) {
                for (sum, &value) in sums.iter_mut().zip(&from[line * row..][..w * 4]) {
                    *sum += value as u32 * weight;
                }
            }
            match across {
                [1, 1] => {
                    for (to, two) in to.chunks_exact_mut(4).zip(sums.chunks_exact(8)) {
                        for c in 0..4 {
                            to[c] = ((two[c] + two[c + 4]) >> shift) as u8;
                        }
                    }
                }
                _ => {
                    for (x, to) in to.chunks_exact_mut(4).enumerate() {
                        for c in 0..4 {
                            to[c] = (across.iter().enumerate().map(|(index, weight)| sums[(x * 2 + index) * 4 + c] * weight).sum::<u32>() >> shift) as u8;
                        }
                    }
                }
            }
        }
        levels.push((to, to_w, to_h));
        (w, h) = (to_w, to_h);
    }
    levels
}

fn weights(side: usize) -> &'static [u32] {
    match side {
        1 => &[1],
        _ if side % 2 == 0 => &[1, 1],
        _ => &[1, 2, 1],
    }
}
