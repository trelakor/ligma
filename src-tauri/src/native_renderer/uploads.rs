//! Copies images that came to the GPU, on a thread of its own the threads
//! that decode them wait for, and what effects run on back from it. Skia does
//! it on the render thread, up to 40 ms for a big one, in which nothing's
//! drawn, and on the queue it draws with, which frames wait on

use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use skia_safe::gpu::d3d::TextureResourceInfo;
use skia_safe::gpu::{self, Protected, SurfaceOrigin};
use skia_safe::images::BitDepth;
use skia_safe::surface::BackendHandleAccess;
use skia_safe::{ColorSpace, ColorType, ISize, Image, ImageInfo, PictureRecorder, Rect, Surface};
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
    info: ImageInfo,
}

// D3D12's are free-threaded
unsafe impl Send for Uploaded {}
unsafe impl Sync for Uploaded {}

impl Uploaded {
    /// The image it was made from, on the GPU
    pub fn wrap(self, context: &mut gpu::DirectContext) -> Option<Image> {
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
        let texture = gpu::backend_textures::make_d3d((self.info.width(), self.info.height()), &info, "ligma image");
        gpu::images::borrow_texture_from(context, &texture, SurfaceOrigin::TopLeft, self.info.color_type(), self.info.alpha_type(), self.info.color_space())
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

/// One image is copied at a time, a part at a time where it's big, all
/// through one buffer and on one thread: NVIDIA's driver has a heap for each
/// that makes things, so what copies them, made again after each rest by
/// whichever came first, left 5 MB in that of every thread that ever did
#[derive(Default)]
pub struct Uploads(Mutex<Option<(Sender<Ask>, JoinHandle<()>)>>);

type Job = Box<dyn FnOnce(&mut Copier) + Send>;

enum Ask {
    Copy(Job),
    /// Done before any copies that wait
    Read(Job),
    Rest,
    Stop,
}

struct Copier {
    device: ID3D12Device,
    small: SmallImages,
    engine: Option<Engine>,
    /// Up and down
    through: [Option<Through>; 2],
    fence: ID3D12Fence,
    sent: u64,
    /// When the last was sent
    sent_at: Instant,
    done: HANDLE,
    /// Buffers made to copy through
    #[cfg(test)]
    made: usize,
}

/// What a copy's sent with, made as images come and let go of once they
/// don't: it takes 12 MB of the process's memory and as much of the GPU's
#[derive(Clone)]
struct Engine {
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
}

/// Bytes of the buffer pixels are copied through. One made for each image,
/// as big as it is, took as long to make and let go of as to copy through,
/// and hundreds come as a file opens
const THROUGH: usize = 4 << 20;

/// How long what copies images is kept after the last
const KEPT_IDLE: Duration = Duration::from_secs(1);

/// A buffer of `THROUGH` bytes, `at` being where it's mapped
#[derive(Clone)]
struct Through {
    buffer: ID3D12Resource,
    at: *mut u8,
}

impl Through {
    /// `rows` of `wide` pixels from its byte `at` on, borrowing the buffer
    fn rows(&self, at: usize, wide: usize, rows: usize) -> D3D12_TEXTURE_COPY_LOCATION {
        let footprint = D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R8G8B8A8_UNORM, Width: wide as u32, Height: rows as u32, Depth: 1, RowPitch: pitch(wide) as u32 };
        D3D12_TEXTURE_COPY_LOCATION {
            pResource: unsafe { std::mem::transmute_copy(&self.buffer) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: at as u64, Footprint: footprint } },
        }
    }
}

/// Bytes from one row of `wide` pixels to the next in a buffer
fn pitch(wide: usize) -> usize {
    (wide * 4).next_multiple_of(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT as usize)
}

unsafe impl Send for Copier {}

/// Does what's asked till there's no one left to ask, or it's to stop. Those
/// waiting for what it hasn't done by then learn it as their jobs are dropped
fn work(mut copier: Copier, asked: Receiver<Ask>) {
    let (mut reads, mut copies) = (VecDeque::<Job>::new(), VecDeque::<Job>::new());
    loop {
        let ask = if !reads.is_empty() || !copies.is_empty() {
            asked.try_recv().ok()
        } else {
            let ask = match copier.left() {
                Some(left) => asked.recv_timeout(left),
                None => asked.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match ask {
                Ok(ask) => Some(ask),
                // The view can go on moving for minutes after the last came
                Err(RecvTimeoutError::Timeout) => {
                    copier.rest();
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
        match ask {
            Some(Ask::Copy(job)) => copies.push_back(job),
            Some(Ask::Read(job)) => reads.push_back(job),
            Some(Ask::Rest) if reads.is_empty() && copies.is_empty() => copier.rest(),
            Some(Ask::Rest) => {}
            Some(Ask::Stop) => return,
            None => {
                if let Some(job) = reads.pop_front().or_else(|| copies.pop_front()) {
                    job(&mut copier);
                }
            }
        }
    }
}

impl Drop for Copier {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.done) };
    }
}

impl Uploads {
    /// From now on copies to `device`, the render thread's
    pub fn start(&self, device: &ID3D12Device) {
        let started = Copier::new(device).map_err(|error| error.to_string()).and_then(|copier| {
            let (ask, asked) = channel();
            let thread = std::thread::Builder::new().name("native-copy".into()).spawn(move || work(copier, asked));
            thread.map(|thread| (ask, thread)).map_err(|error| error.to_string())
        });
        match started {
            Ok(started) => *self.0.lock().unwrap() = Some(started),
            Err(error) => log::warn!("native renderer: images are copied to the GPU as they're drawn: {error}"),
        }
    }

    fn ask(&self, ask: Ask) {
        if let Some((asks, _)) = &*self.0.lock().unwrap() {
            let _ = asks.send(ask);
        }
    }

    /// What `act` comes to on the thread that copies, if there's one still
    fn done<T: Send + 'static>(&self, ask: fn(Job) -> Ask, act: impl FnOnce(&mut Copier) -> T + Send + 'static) -> Option<T> {
        let (done, wait) = channel();
        self.ask(ask(Box::new(move |copier| drop(done.send(act(copier))))));
        wait.recv().ok()
    }

    /// Lets go of what copies images till another comes, unless there are
    /// some to copy now
    pub fn rest(&self) {
        self.ask(Ask::Rest);
    }

    /// Lets go of the GPU, as those asking for images may be waiting on a
    /// page long after, and one removed is there till all have let go of it
    pub fn stop(&self) {
        self.ask(Ask::Stop);
        let started = self.0.lock().unwrap().take();
        if let Some((_, thread)) = started {
            let _ = thread.join();
        }
    }

    /// Has `act` wait its turn as a copy does, or as what's read back
    #[cfg(test)]
    pub fn in_turn<T: Send + 'static>(&self, read: bool, act: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
        let (done, wait) = channel();
        let job: Job = Box::new(move |_| drop(done.send(act())));
        self.ask(if read { Ask::Read(job) } else { Ask::Copy(job) });
        wait
    }

    pub fn started(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }

    #[cfg(test)]
    pub fn at_rest(&self) -> bool {
        self.done(Ask::Copy, |copier| copier.engine.is_none() && copier.through.iter().all(Option::is_none)).unwrap_or(true)
    }

    /// Buffers made to copy through so far
    #[cfg(test)]
    pub fn buffers_made(&self) -> usize {
        self.done(Ask::Copy, |copier| copier.made).unwrap_or(0)
    }

    /// `img` copied to the GPU, where it can be. The render thread does it
    /// otherwise, with its smaller copies made here, which take a hundred
    /// milliseconds or more for a big one, holding up all it draws. Only
    /// then, as Skia copies all of it to make them. Its pixels go once the
    /// GPU has them, as hundreds can wait for the render thread while it's
    /// at a big scene
    pub fn upload(&self, img: &mut Img) {
        img.uploaded = self.uploaded(&img.image);
        if img.uploaded.is_some() {
            if let Some(image) = without_pixels(img.image.dimensions()) {
                img.image = image;
            }
        } else if !img.image.is_texture_backed() {
            if let Some(image) = img.image.with_default_mipmaps() {
                img.image = image;
            }
        }
    }

    fn uploaded(&self, image: &Image) -> Option<Uploaded> {
        let info = image.image_info();
        if !self.started() || info.color_type() != ColorType::RGBA8888 || image.is_texture_backed() {
            return None;
        }
        let pixels = image.peek_pixels()?;
        let (width, height, row) = (info.width() as usize, info.height() as usize, pixels.row_bytes());
        let bytes = pixels.bytes()?;
        // Made here, so others are copied meanwhile
        let smaller = {
            #[cfg(test)]
            let _timed = super::span::alone("make an image's smaller copies");
            smaller(bytes, row, width, height)
        };
        let (levels, image) = (smaller.len() as u32 + 1, image.clone());
        let made = self.done(Ask::Copy, move |copier| {
            let _purpose = super::gpu_census::purpose("image");
            #[cfg(test)]
            let _timed = super::span::alone("copy an image");
            let pixels = image.peek_pixels()?;
            let mut levels = vec![Level { bytes: pixels.bytes()?, row, height }];
            levels.extend(smaller.iter().map(|(bytes, width, height)| Level { bytes, row: width * 4, height: *height }));
            Some(copier.copy((width, height), &levels))
        });
        match made?? {
            Ok(texture) => Some(Uploaded { texture, levels, info: info.clone() }),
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
        // Waited for here, as images are copied meanwhile. With no event,
        // it returns once it's passed
        if unsafe { fence.GetCompletedValue() } < *value {
            unsafe { fence.SetEventOnCompletion(*value, HANDLE::default()) }.map_err(|error| error.to_string())?;
        }
        let read = self.done(Ask::Read, move |copier| copier.read(&drawn.texture.resource));
        read.ok_or("nothing to read it with")?.map_err(|error| error.to_string())
    }
}

/// An image `size` big with nothing in it, which takes no memory
fn without_pixels(size: ISize) -> Option<Image> {
    let mut recorder = PictureRecorder::new();
    recorder.begin_recording(Rect::from_isize(size), false);
    let nothing = recorder.finish_recording_as_picture(None)?;
    skia_safe::images::deferred_from_picture(nothing, size, None, None, BitDepth::U8, ColorSpace::new_srgb(), None)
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
        Ok(Self { device: device.clone(), small: SmallImages::new(device), engine: None, through: Default::default(), fence, sent: 0, sent_at: Instant::now(), done: unsafe { CreateEventW(None, false, false, None) }?, #[cfg(test)] made: 0 })
    }

    /// How long till what copies is to be let go of, if there's any
    fn left(&self) -> Option<Duration> {
        let held = self.engine.is_some() || self.through.iter().any(Option::is_some);
        held.then(|| KEPT_IDLE.saturating_sub(self.sent_at.elapsed()))
    }

    fn rest(&mut self) {
        self.engine = None;
        self.through = Default::default();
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
        unsafe {
            let through = self.through(D3D12_HEAP_TYPE_UPLOAD)?;
            let mut engine = self.engine()?;
            if shares {
                engine.list.ResourceBarrier(&[super::committed::aliasing(&texture)]);
            }
            let mut used = 0usize;
            for (index, level) in levels.iter().enumerate() {
                let wide = (size.0 >> index).max(1);
                let pitch = pitch(wide);
                let mut y = 0;
                while y < level.height {
                    let at = used.next_multiple_of(D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT as usize);
                    let rows = (THROUGH.saturating_sub(at) / pitch).min(level.height - y);
                    if rows == 0 {
                        self.send(&engine)?;
                        engine = self.engine()?;
                        used = 0;
                        continue;
                    }
                    for row in 0..rows {
                        std::ptr::copy_nonoverlapping(level.bytes[(y + row) * level.row..][..wide * 4].as_ptr(), through.at.add(at + row * pitch), wide * 4);
                    }
                    // Both borrowed, not dropped
                    let to = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(&texture),
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: index as u32 },
                    };
                    engine.list.CopyTextureRegion(&to, 0, y as u32, 0, &through.rows(at, wide, rows), None);
                    used = at + rows * pitch;
                    y += rows;
                }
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
            let (wide, high) = (desc.Width as usize, desc.Height as usize);
            let through = self.through(D3D12_HEAP_TYPE_READBACK)?;
            let pitch = pitch(wide);
            let mut pixels = Vec::with_capacity(wide * 4 * high);
            for y in (0..high).step_by(THROUGH / pitch) {
                let rows = (THROUGH / pitch).min(high - y);
                let engine = self.engine()?;
                // Both borrowed, not dropped
                let from = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(texture),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                let band = D3D12_BOX { left: 0, top: y as u32, front: 0, right: wide as u32, bottom: (y + rows) as u32, back: 1 };
                engine.list.CopyTextureRegion(&through.rows(0, wide, rows), 0, 0, 0, &from, Some(&band));
                self.send(&engine)?;
                for row in 0..rows {
                    pixels.extend_from_slice(std::slice::from_raw_parts(through.at.add(row * pitch), wide * 4));
                }
            }
            Ok(pixels)
        }
    }

    /// The buffer pixels go up through, or down
    fn through(&mut self, heap: D3D12_HEAP_TYPE) -> windows::core::Result<Through> {
        let down = heap == D3D12_HEAP_TYPE_READBACK;
        if let Some(through) = &self.through[down as usize] {
            return Ok(through.clone());
        }
        let state = if down { D3D12_RESOURCE_STATE_COPY_DEST } else { D3D12_RESOURCE_STATE_GENERIC_READ };
        #[cfg(test)]
        {
            self.made += 1;
        }
        let buffer = self.make(heap, &buffer(THROUGH as u64), state)?;
        let mut at = std::ptr::null_mut();
        unsafe { buffer.Map(0, None, Some(&mut at)) }?;
        Ok(self.through[down as usize].insert(Through { buffer, at: at as *mut u8 }).clone())
    }

    /// Has the GPU do what's recorded, and waits for it
    unsafe fn send(&mut self, engine: &Engine) -> windows::core::Result<()> {
        engine.list.Close()?;
        engine.queue.ExecuteCommandLists(&[Some(engine.list.cast::<ID3D12CommandList>()?)]);
        self.sent += 1;
        self.sent_at = Instant::now();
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
        let mut to = vec![0u8; to_w * to_h * 4];
        let line = |y: usize| &from[y.min(h - 1) * row..][..w * 4];
        for (y, to) in to.chunks_exact_mut(to_w * 4).enumerate() {
            let (upper, lower) = (line(y * 2), line(y * 2 + 1));
            // Both sides even, as nearly all of the big ones are
            if w % 2 == 0 && h % 2 == 0 {
                super::texels::mean(upper, lower, to, true);
            } else {
                super::texels::mean_of_three([upper, lower, if h % 2 == 0 { upper } else { line(y * 2 + 2) }], to);
            }
        }
        levels.push((to, to_w, to_h));
        (w, h) = (to_w, to_h);
    }
    levels
}

#[cfg(test)]
mod tests {
    use super::super::texels::ALONE;
    use super::*;

    /// One level down, a pixel at a time
    fn plain(from: &[u8], row: usize, w: usize, h: usize) -> Vec<u8> {
        let weights = |side: usize| -> &[u32] {
            match side {
                1 => &[1],
                _ if side % 2 == 0 => &[1, 1],
                _ => &[1, 2, 1],
            }
        };
        let (across, down) = (weights(w), weights(h));
        let whole = across.iter().sum::<u32>() * down.iter().sum::<u32>();
        let mut to = Vec::new();
        for (y, x, c) in (0..(h / 2).max(1)).flat_map(|y| (0..(w / 2).max(1)).flat_map(move |x| (0..4).map(move |c| (y, x, c)))) {
            let sum: u32 = down.iter().enumerate().flat_map(|(dy, dw)| across.iter().enumerate().map(move |(dx, aw)| from[(y * 2 + dy) * row + (x * 2 + dx) * 4 + c] as u32 * dw * aw)).sum();
            to.push((sum / whole) as u8);
        }
        to
    }

    /// Smaller copies of an image with an odd side are as a pixel at a time
    /// makes them, and hardly any are made so, which kept the last image of
    /// a zoom from the screen for tens of milliseconds
    #[test]
    fn odd_sides() {
        let mut seed = 7u32;
        let mut noise = |bytes: usize| -> Vec<u8> {
            let next = || {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 16) as u8
            };
            std::iter::repeat_with(next).take(bytes).collect()
        };
        for (w, h) in (1..24).flat_map(|w| (1..24).map(move |h| (w, h))).chain([(547, 301), (546, 301), (547, 300)]) {
            // Rows further apart than they're wide
            let row = w * 4 + 12;
            let pixels = noise(row * h);
            let (mut above, mut above_row, mut size) = (pixels.clone(), row, (w, h));
            for (level, to_w, to_h) in smaller(&pixels, row, w, h) {
                assert!(level == plain(&above, above_row, size.0, size.1), "{w} by {h}, {to_w} by {to_h}");
                (above, above_row, size) = (level, to_w * 4, (to_w, to_h));
            }
        }
        ALONE.set(0);
        let made: usize = smaller(&noise(1095 * 1095 * 4), 1095 * 4, 1095, 1095).iter().map(|(level, ..)| level.len() / 4).sum();
        if cfg!(target_arch = "x86_64") {
            assert!(ALONE.get() * 100 < made, "{} of {made} made one at a time", ALONE.get());
        }
    }
}
