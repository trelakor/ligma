//! Copies images that came to the GPU, on the threads that decode them and
//! run effects, and what effects run on back from it. Skia does it on the
//! render thread, up to 40 ms for a big one, in which nothing's drawn, and
//! on the queue it draws with, which frames wait on

use std::sync::{Arc, Mutex, OnceLock, Weak};

use skia_safe::gpu::d3d::TextureResourceInfo;
use skia_safe::gpu::{self, Protected, SurfaceOrigin};
use skia_safe::surface::BackendHandleAccess;
use skia_safe::{ColorType, Image, Surface};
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

/// What the render thread drew for another to read, held till it's read
pub struct Drawn {
    texture: TextureResourceInfo,
    /// The GPU's done drawing it once this passes the value with it
    done: (ID3D12Fence, u64),
    /// Gone once it's read
    _held: Arc<()>,
}

/// Surfaces handed to other threads to read, held till they have: Skia has
/// the next one of a size draw on the texture of one let go
#[derive(Default)]
pub struct Handed(Vec<(Surface, Weak<()>)>);

impl Handed {
    /// `surface`, submitted already and left ready to present, drawn once
    /// `done` passes the value with it
    pub fn hand(&mut self, mut surface: Surface, done: (ID3D12Fence, u64)) -> Option<Drawn> {
        let texture = gpu::surfaces::get_backend_texture(&mut surface, BackendHandleAccess::FlushRead)?.d3d_texture_resource_info()?;
        let held = Arc::new(());
        self.0.push((surface, Arc::downgrade(&held)));
        Some(Drawn { texture, done, _held: held })
    }

    /// Lets go of those read
    pub fn tidy(&mut self) {
        self.0.retain(|(_, held)| held.strong_count() > 0);
    }
}

/// One image is copied at a time, so no more than one's copy on the way up
/// is held
#[derive(Default)]
pub struct Uploads(OnceLock<Mutex<Copier>>);

struct Copier {
    device: ID3D12Device,
    small: SmallImages,
    engine: Option<Engine>,
    fence: ID3D12Fence,
    sent: u64,
    done: HANDLE,
}

/// What a copy's sent with, made as images come and let go of once they
/// don't: it takes 12 MB of the process's memory and as much of the GPU's
#[derive(Clone)]
struct Engine {
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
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

    /// Lets go of what copies images till another comes, unless it's copying
    /// one now
    pub fn rest(&self) {
        if let Some(Ok(mut copier)) = self.0.get().map(Mutex::try_lock) {
            copier.engine = None;
        }
    }

    #[cfg(test)]
    pub fn at_rest(&self) -> bool {
        self.0.get().is_some_and(|copier| copier.lock().unwrap().engine.is_none())
    }

    /// `img` copied to the GPU, where it can be. The render thread does it
    /// otherwise, with its smaller copies made here, which take a hundred
    /// milliseconds or more for a big one, holding up all it draws. Only
    /// then, as Skia copies all of it to make them
    pub fn upload(&self, img: &mut Img) {
        img.uploaded = self.uploaded(&img.image);
        if img.uploaded.is_none() && !img.image.is_texture_backed() {
            if let Some(image) = img.image.with_default_mipmaps() {
                img.image = image;
            }
        }
    }

    fn uploaded(&self, image: &Image) -> Option<Uploaded> {
        let copier = self.0.get()?;
        let info = image.image_info();
        if info.color_type() != ColorType::RGBA8888 || image.is_texture_backed() {
            return None;
        }
        let pixels = image.peek_pixels()?;
        let (width, height, row) = (info.width() as usize, info.height() as usize, pixels.row_bytes());
        let bytes = pixels.bytes()?;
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
            Ok(texture) => Some(Uploaded { texture, levels: levels.len() as u32 }),
            Err(error) => {
                log::warn!("native renderer: an image couldn't be copied to the GPU: {error}");
                None
            }
        }
    }
}

impl Uploads {
    /// The pixels of `drawn`, row by row, waiting for the GPU to draw them
    pub fn read(&self, drawn: Drawn) -> Result<Vec<u8>, String> {
        let (fence, value) = &drawn.done;
        // Waited for first, as images are copied meanwhile. With no event,
        // it returns once it's passed
        if unsafe { fence.GetCompletedValue() } < *value {
            unsafe { fence.SetEventOnCompletion(*value, HANDLE::default()) }.map_err(|error| error.to_string())?;
        }
        let copier = self.0.get().ok_or("nothing to read it with")?;
        copier.lock().unwrap().read(&drawn.texture.resource).map_err(|error| error.to_string())
    }
}

struct Level<'a> {
    bytes: &'a [u8],
    row: usize,
    height: usize,
}

impl Engine {
    fn new(device: &ID3D12Device) -> windows::core::Result<Self> {
        unsafe {
            let queue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_COPY, ..Default::default() })?;
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY)?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None)?;
            list.Close()?;
            Ok(Self { queue, allocator, list })
        }
    }
}

impl Copier {
    fn new(device: &ID3D12Device) -> windows::core::Result<Self> {
        let fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }?;
        Ok(Self { device: device.clone(), small: SmallImages::new(device), engine: None, fence, sent: 0, done: unsafe { CreateEventW(None, false, false, None) }? })
    }

    /// What the next copy's recorded and sent with, ready to record it
    unsafe fn engine(&mut self) -> windows::core::Result<Engine> {
        let engine = match &self.engine {
            Some(engine) => engine.clone(),
            None => self.engine.insert(Engine::new(&self.device)?).clone(),
        };
        engine.allocator.Reset()?;
        engine.list.Reset(&engine.allocator, None)?;
        Ok(engine)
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
        let buffer = self.make(D3D12_HEAP_TYPE_UPLOAD, &buffer(total), D3D12_RESOURCE_STATE_GENERIC_READ)?;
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
            let engine = self.engine()?;
            if shares {
                engine.list.ResourceBarrier(&[super::committed::aliasing(&texture)]);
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
                engine.list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            }
            self.send(&engine)?;
        }
        Ok(texture)
    }

    /// The pixels of `texture`, 4 bytes each, which has one level and is in
    /// the common state
    fn read(&mut self, texture: &ID3D12Resource) -> windows::core::Result<Vec<u8>> {
        unsafe {
            let desc = texture.GetDesc();
            let mut place = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
            let mut total = 0u64;
            self.device.GetCopyableFootprints(&desc, 0, 1, 0, Some(&mut place), None, None, Some(&mut total));
            let buffer = self.make(D3D12_HEAP_TYPE_READBACK, &buffer(total), D3D12_RESOURCE_STATE_COPY_DEST)?;
            let engine = self.engine()?;
            // Both borrowed, not dropped
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&buffer),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: place },
            };
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(texture),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            engine.list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            self.send(&engine)?;
            let mut at = std::ptr::null_mut();
            buffer.Map(0, Some(&D3D12_RANGE { Begin: 0, End: total as usize }), Some(&mut at))?;
            let (wide, high) = (desc.Width as usize * 4, desc.Height as usize);
            let mut pixels = Vec::with_capacity(wide * high);
            for y in 0..high {
                pixels.extend_from_slice(std::slice::from_raw_parts((at as *const u8).add(y * place.Footprint.RowPitch as usize), wide));
            }
            buffer.Unmap(0, Some(&D3D12_RANGE::default()));
            Ok(pixels)
        }
    }

    /// Has the GPU do what's recorded, and waits for it
    unsafe fn send(&mut self, engine: &Engine) -> windows::core::Result<()> {
        engine.list.Close()?;
        engine.queue.ExecuteCommandLists(&[Some(engine.list.cast::<ID3D12CommandList>()?)]);
        self.sent += 1;
        engine.queue.Signal(&self.fence, self.sent)?;
        if self.fence.GetCompletedValue() < self.sent {
            self.fence.SetEventOnCompletion(self.sent, self.done)?;
            WaitForSingleObject(self.done, INFINITE);
        }
        Ok(())
    }
}

fn buffer(bytes: u64) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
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
        // Both sides even, as nearly all of the big ones are
        if w % 2 == 0 && h % 2 == 0 {
            for (y, to) in to.chunks_exact_mut(to_w * 4).enumerate() {
                super::texels::mean(&from[y * 2 * row..][..w * 4], &from[(y * 2 + 1) * row..][..w * 4], to, true);
            }
            levels.push((to, to_w, to_h));
            (w, h) = (to_w, to_h);
            continue;
        }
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
