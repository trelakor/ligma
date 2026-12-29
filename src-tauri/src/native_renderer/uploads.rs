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
use skia_safe::{AlphaType, ColorSpace, ColorType, ISize, Image, ImageInfo, PictureRecorder, Rect, Surface};
use windows::core::Interface;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};

use super::committed::SmallImages;
use super::draw::Img;
use super::sheets::{self, Cell, Sheets};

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

/// Copies the smaller levels of images on the GPU to textures of their own,
/// on Skia's queue, for one made smaller to be just as if it was had so
pub struct Smaller {
    device: ID3D12Device,
    small: SmallImages,
    sheets: Sheets,
    /// Each used again once the GPU's past what it was last sent with
    allocators: Vec<(ID3D12CommandAllocator, u64)>,
    list: Option<ID3D12GraphicsCommandList>,
    /// Neither the queue nor Skia hold those being copied
    held: VecDeque<(u64, [ID3D12Resource; 2])>,
}

impl Smaller {
    pub fn new(device: &ID3D12Device) -> Self {
        Self { device: device.clone(), small: SmallImages::new(device), sheets: Sheets::new(device), allocators: Vec::new(), list: None, held: VecDeque::new() }
    }

    /// Lets go of those the GPU's done with, past `done`
    pub fn tidy(&mut self, done: u64) {
        while self.held.front().is_some_and(|(value, _)| *value <= done) {
            self.held.pop_front();
        }
    }

    /// Level `down` of what `from` has and those after it, copied into a
    /// place in a sheet. As `copy`, but for Skia having nothing of it. None
    /// where there's no such level or no room
    pub fn to_cell(&mut self, queue: &ID3D12CommandQueue, from: Source, down: u32, (value, done): (u64, u64)) -> Option<windows::core::Result<Arc<Cell>>> {
        let from = From::of(from)?;
        let levels = from.levels.checked_sub(down).filter(|levels| *levels > 0)?;
        let size = ((from.size.0 >> down).max(1), (from.size.1 >> down).max(1));
        let cell = self.sheets.place(size, levels)?;
        // Nothing's copied from a texture into itself
        if from.texture == cell.texture {
            return None;
        }
        Some(self.levels(queue, &from, down, (&cell.texture, levels, Some(&cell), None), (value, done)).map(|()| cell))
    }

    /// The image in `cell` in a texture of its own, for Skia
    pub fn alone(&mut self, queue: &ID3D12CommandQueue, cell: &Cell, info: &ImageInfo, (value, done): (u64, u64)) -> windows::core::Result<Uploaded> {
        let (texture, shares) = texture(&self.device, &self.small, (cell.size.0 as usize, cell.size.1 as usize), cell.levels as usize)?;
        let from = From { texture: cell.texture.clone(), state: None, levels: cell.levels, size: cell.size, cell: Some(cell) };
        self.levels(queue, &from, 0, (&texture, cell.levels, None, Some(shares)), (value, done))?;
        Ok(Uploaded { texture, levels: cell.levels, info: info.clone() })
    }

    /// Copies `levels` levels of `from` from level `down` on to `to`: a place
    /// in a sheet, or a texture new in the common state, `shares` its memory
    /// or not
    fn levels(&mut self, queue: &ID3D12CommandQueue, from: &From, down: u32, (to, levels, cell, shares): (&ID3D12Resource, u32, Option<&Cell>, Option<bool>), (value, done): (u64, u64)) -> windows::core::Result<()> {
        let list = self.list((value, done))?;
        let place = |of: &ID3D12Resource, cell: Option<&Cell>, level: u32| match cell {
            Some(cell) => sheets::location(cell),
            None => D3D12_TEXTURE_COPY_LOCATION {
                // Borrowed, not dropped
                pResource: unsafe { std::mem::transmute_copy(of) },
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: level },
            },
        };
        let source = D3D12_RESOURCE_STATE_COPY_SOURCE;
        let turned = from.state.filter(|state| *state != source);
        unsafe {
            if shares == Some(true) {
                list.ResourceBarrier(&[super::committed::aliasing(to)]);
            }
            if let Some(state) = turned {
                list.ResourceBarrier(&[super::committed::transition(&from.texture, state, source)]);
            }
            for level in 0..levels {
                let (w, h) = ((from.size.0 >> (down + level)).max(1), (from.size.1 >> (down + level)).max(1));
                let (x, y) = cell.map_or((0, 0), |cell| cell.level(level).0);
                let (left, top) = from.cell.map_or((0, 0), |cell| cell.level(down + level).0);
                let area = D3D12_BOX { left, top, front: 0, right: left + w, bottom: top + h, back: 1 };
                list.CopyTextureRegion(&place(to, cell, level), x, y, 0, &place(&from.texture, from.cell, down + level), Some(&area));
            }
            if let Some(state) = turned {
                list.ResourceBarrier(&[super::committed::transition(&from.texture, source, state)]);
            }
            // What it was taken to by being copied into is left as Skia's told
            // it is
            if cell.is_none() {
                list.ResourceBarrier(&[super::committed::transition(to, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON)]);
            }
            list.Close()?;
            queue.ExecuteCommandLists(&[Some(list.cast::<ID3D12CommandList>()?)]);
        }
        self.held.push_back((value, [from.texture.clone(), to.clone()]));
        Ok(())
    }

    /// The textures small images are to be moved from, for them or the heaps
    /// they're in to go
    pub fn gather(&self) -> super::fast::HashSet<usize> {
        let mut from = self.small.gather();
        from.extend(self.sheets.gather());
        from
    }

    /// How many heaps and sheets small images are in, and what of those they
    /// take
    pub fn held(&self) -> [(usize, usize); 2] {
        [self.small.held(), self.sheets.held()]
    }

    /// Frees sheets with nothing in them
    pub fn tidy_sheets(&self) {
        self.sheets.tidy();
    }

    /// `image` from level `down` on, in the state Skia has it in, of which
    /// it's submitted all. What's sent is done once the GPU's past `value`,
    /// and it's past `done`. None where it has no such level
    pub fn copy(&mut self, queue: &ID3D12CommandQueue, image: &Image, down: u32, (value, done): (u64, u64)) -> Option<windows::core::Result<Uploaded>> {
        let (backend, _) = gpu::images::get_backend_texture_from_image(image, false)?;
        let from = backend.d3d_texture_resource_info()?;
        let levels = from.level_count.checked_sub(down).filter(|levels| *levels > 0 && from.format == DXGI_FORMAT_R8G8B8A8_UNORM)?;
        let info = image.image_info().with_dimensions(((image.width() >> down).max(1), (image.height() >> down).max(1)));
        Some(self.send(queue, (&from.resource, from.resource_state, down), (&info, levels), (value, done)).map(|texture| Uploaded { texture, levels, info }))
    }

    fn send(&mut self, queue: &ID3D12CommandQueue, (from, state, down): (&ID3D12Resource, D3D12_RESOURCE_STATES, u32), (info, levels): (&ImageInfo, u32), (value, done): (u64, u64)) -> windows::core::Result<ID3D12Resource> {
        let (texture, shares) = texture(&self.device, &self.small, (info.width() as usize, info.height() as usize), levels as usize)?;
        let list = self.list((value, done))?;
        unsafe {
            record(&list, (from, state, down), (&texture, shares, levels));
            list.Close()?;
            queue.ExecuteCommandLists(&[Some(list.cast::<ID3D12CommandList>()?)]);
        }
        self.held.push_back((value, [from.clone(), texture.clone()]));
        Ok(texture)
    }

    /// Each of `images` whole, as `copy` copies them, all at once
    pub fn again(&mut self, queue: &ID3D12CommandQueue, images: &[&Image], (value, done): (u64, u64)) -> windows::core::Result<Vec<Option<Uploaded>>> {
        let list = self.list((value, done))?;
        let mut made = Vec::with_capacity(images.len());
        for image in images {
            let from = gpu::images::get_backend_texture_from_image(image, false).and_then(|(backend, _)| backend.d3d_texture_resource_info());
            let Some(from) = from.filter(|from| from.format == DXGI_FORMAT_R8G8B8A8_UNORM) else {
                made.push(None);
                continue;
            };
            let to = texture(&self.device, &self.small, (image.width() as usize, image.height() as usize), from.level_count as usize);
            made.push(to.ok().map(|(texture, shares)| {
                unsafe { record(&list, (&from.resource, from.resource_state, 0), (&texture, shares, from.level_count)) };
                self.held.push_back((value, [from.resource.clone(), texture.clone()]));
                Uploaded { texture, levels: from.level_count, info: image.image_info().clone() }
            }));
        }
        unsafe {
            list.Close()?;
            queue.ExecuteCommandLists(&[Some(list.cast::<ID3D12CommandList>()?)]);
        }
        Ok(made)
    }

    /// Where the small ones are
    pub fn small(&self) -> &SmallImages {
        &self.small
    }

    /// A list to record copies in, done once the GPU's past `value`, and
    /// it's past `done`
    fn list(&mut self, (value, done): (u64, u64)) -> windows::core::Result<ID3D12GraphicsCommandList> {
        let allocator = match self.allocators.iter_mut().find(|(_, sent)| *sent <= done) {
            Some((allocator, sent)) => {
                unsafe { allocator.Reset() }?;
                *sent = value;
                allocator.clone()
            }
            None => {
                let allocator: ID3D12CommandAllocator = unsafe { self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }?;
                self.allocators.push((allocator.clone(), value));
                allocator
            }
        };
        Ok(match &self.list {
            Some(list) => {
                unsafe { list.Reset(&allocator, None) }?;
                list.clone()
            }
            None => self.list.insert(unsafe { self.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None) }?).clone(),
        })
    }
}

/// What an image's copied from: a texture of Skia's, or a place in a sheet
pub enum Source<'a> {
    Alone(&'a Image),
    Cell(&'a Cell),
}

struct From<'a> {
    texture: ID3D12Resource,
    /// None where it's in the common state, for copies to take it from there
    state: Option<D3D12_RESOURCE_STATES>,
    levels: u32,
    size: (u32, u32),
    cell: Option<&'a Cell>,
}

impl<'a> From<'a> {
    fn of(from: Source<'a>) -> Option<Self> {
        Some(match from {
            Source::Cell(cell) => Self { texture: cell.texture.clone(), state: None, levels: cell.levels, size: cell.size, cell: Some(cell) },
            Source::Alone(image) => {
                let (backend, _) = gpu::images::get_backend_texture_from_image(image, false)?;
                let info = backend.d3d_texture_resource_info().filter(|info| info.format == DXGI_FORMAT_R8G8B8A8_UNORM)?;
                Self { texture: info.resource.clone(), state: Some(info.resource_state), levels: info.level_count, size: (image.width() as u32, image.height() as u32), cell: None }
            }
        })
    }
}

/// Copies `levels` levels of `from`, in `state`, from level `down` on, to
/// `texture`, which `shares` its memory or not
unsafe fn record(list: &ID3D12GraphicsCommandList, (from, state, down): (&ID3D12Resource, D3D12_RESOURCE_STATES, u32), (texture, shares, levels): (&ID3D12Resource, bool, u32)) {
    // Both borrowed, not dropped
    let level = |of: &ID3D12Resource, level: u32| D3D12_TEXTURE_COPY_LOCATION {
        pResource: std::mem::transmute_copy(of),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: level },
    };
    let turn = |before: bool| {
        let to = |state, copies| if before { (state, copies) } else { (copies, state) };
        let (source, target) = (to(state, D3D12_RESOURCE_STATE_COPY_SOURCE), to(D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST));
        let both = [super::committed::transition(texture, target.0, target.1), super::committed::transition(from, source.0, source.1)];
        list.ResourceBarrier(if state == D3D12_RESOURCE_STATE_COPY_SOURCE { &both[..1] } else { &both });
    };
    if shares {
        list.ResourceBarrier(&[super::committed::aliasing(texture)]);
    }
    turn(true);
    (0..levels).for_each(|to| list.CopyTextureRegion(&level(texture, to), 0, 0, 0, &level(from, down + to), None));
    turn(false);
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
    sheets: Sheets,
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

/// Bytes past which a PNG's copied as it's decoded, as the biggest take 84 MB
/// with their smaller copies, and as much again as a texture
const BY_ROWS: usize = 8 << 20;
#[cfg(test)]
pub static BY_ROWS_IN_TEST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(BY_ROWS);

fn by_rows() -> usize {
    #[cfg(test)]
    return BY_ROWS_IN_TEST.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(test))]
    BY_ROWS
}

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

/// What fails of the next copy sent: 1 telling when it's done, 2 being woken
/// as it is, and 3 the first as the GPU's lost
#[cfg(test)]
static FAIL_SEND: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// What's never let go of, for a test to, as the GPU's there for as long
#[cfg(test)]
type Kept = (Engine, [Option<Through>; 2], ID3D12Resource);
#[cfg(test)]
thread_local!(static KEPT: std::cell::RefCell<Vec<Kept>> = const { std::cell::RefCell::new(Vec::new()) });

/// `result`, failed where a test has it `step` fail
fn tried(step: u8, result: impl FnOnce() -> windows::core::Result<()>) -> windows::core::Result<()> {
    #[cfg(test)]
    if FAIL_SEND.compare_exchange(step, 0, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst).is_ok() {
        return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into());
    }
    let _ = step;
    result()
}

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

/// An image copied where `fails` of that does, see `FAIL_SEND`: whether it's
/// as it was, or none, and how many of it and the buffer it went through were
/// let go of after
#[cfg(test)]
pub fn copied_in_test(device: &ID3D12Device, fails: u8) -> (Option<bool>, usize) {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use windows::Win32::Graphics::Direct3D::ID3DDestructionNotifier;
    static GONE: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "system" fn gone(_: *mut std::ffi::c_void) {
        GONE.fetch_add(1, SeqCst);
    }
    let (wide, high) = (700, 300);
    let pixels: Vec<u8> = (0..wide * high * 4).map(|at| (at % 251) as u8).collect();
    let mut copier = Copier::new(device).unwrap();
    let texture = copier.texture((wide, high), 1).unwrap().0;
    let through = copier.through(D3D12_HEAP_TYPE_UPLOAD).unwrap().buffer;
    for held in [&texture, &through] {
        unsafe { held.cast::<ID3DDestructionNotifier>().unwrap().RegisterDestructionCallback(Some(gone), std::ptr::null()) }.unwrap();
    }
    drop(through);
    // Where it isn't told when that's done, it's sure not to be
    let held: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
    if fails == 1 {
        unsafe { copier.engine.insert(Engine::new(device).unwrap()).queue.Wait(&held, 1) }.unwrap();
    }
    GONE.store(0, SeqCst);
    FAIL_SEND.store(fails, SeqCst);
    let copied = copier.fill(&texture, false, None, &[Part { bytes: &pixels, row: wide * 4, wide, level: 0, from: 0 }]);
    // A GPU can be done before it's waited for, which Windows' own renderer
    // isn't
    let left = FAIL_SEND.swap(0, SeqCst);
    assert!(left == 0 || left == 2, "{fails} never failed");
    let same = copied.is_ok().then(|| copier.read(&texture).unwrap() == pixels);
    drop((copier, texture));
    let gone = GONE.load(SeqCst);
    if fails == 1 {
        unsafe { held.Signal(1) }.unwrap();
    }
    for kept in KEPT.take() {
        let done: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
        unsafe { kept.0.queue.Signal(&done, 1) }.unwrap();
        // Without an event it returns once it's there
        unsafe { done.SetEventOnCompletion(1, HANDLE::default()) }.unwrap();
    }
    (same, gone)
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
        if img.uploaded.is_some() || img.cell.is_some() {
            return;
        }
        match self.uploaded(&img.image) {
            Some(Copied::Alone(uploaded)) => img.uploaded = Some(uploaded),
            Some(Copied::Cell(cell)) => img.cell = Some(cell),
            None => {}
        }
        if img.uploaded.is_some() || img.cell.is_some() {
            if let Some(image) = without_pixels(img.image.dimensions()) {
                img.image = image;
            }
        } else if !img.image.is_texture_backed() {
            if let Some(image) = img.image.with_default_mipmaps() {
                img.image = image;
            }
        }
    }

    fn uploaded(&self, image: &Image) -> Option<Copied> {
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
        let (info, image) = (info.clone(), image.clone());
        let made = self.done(Ask::Copy, move |copier| {
            let _purpose = super::gpu_census::purpose("image");
            #[cfg(test)]
            let _timed = super::span::alone("copy an image");
            let pixels = image.peek_pixels()?;
            let mut levels = vec![Part { bytes: pixels.bytes()?, row, wide: width, level: 0, from: 0 }];
            levels.extend(smaller.iter().zip(1..).map(|((bytes, width, _), level)| Part { bytes, row: width * 4, wide: *width, level, from: 0 }));
            if sheets::wants((width as u32, height as u32)) {
                if let Some(cell) = copier.sheets.place((width as u32, height as u32), levels.len() as u32) {
                    let filled = copier.fill(&cell.texture, false, Some(&cell), &levels);
                    return Some(filled.map(|()| Copied::Cell(cell)));
                }
            }
            let count = levels.len() as u32;
            Some(copier.copy((width, height), &levels).map(|texture| Copied::Alone(Uploaded { texture, levels: count, info })))
        });
        match made?? {
            Ok(copied) => Some(copied),
            Err(error) => {
                log::warn!("native renderer: an image couldn't be copied to the GPU: {error}");
                None
            }
        }
    }
}

impl Uploads {
    /// PNG `bytes`, halved as often as `kept` has it for its size, on the GPU
    /// as it was decoded, where that's big. None where it isn't or can't be, or
    /// anything's wrong with it, to be decoded whole
    pub fn png(&self, bytes: &[u8], kept: impl Fn((u32, u32)) -> u32) -> Option<Img> {
        if !self.started() {
            return None;
        }
        let big = |size: (u32, u32)| {
            let (count, whole) = (kept(size), size.0 as usize * size.1 as usize * 4);
            (whole >> (count * 2).min(63) >= by_rows()).then_some(count)
        };
        let mut rows = Rows::default();
        let (original, _) = super::shrink::png_rows(bytes, big, |size, row| {
            rows.come(size, row);
            let made = &rows.levels[0].made;
            made.len() + row.len() <= made.capacity() || self.copy_rows(&mut rows).is_some()
        })?;
        self.copy_rows(&mut rows)?;
        let (width, height) = rows.levels[0].size;
        let info = ImageInfo::new((width as i32, height as i32), ColorType::RGBA8888, AlphaType::Premul, None);
        let uploaded = Uploaded { texture: rows.texture?, levels: rows.levels.len() as u32, info };
        Some(Img { image: without_pixels(uploaded.info.dimensions())?, original, area: None, opaque: !rows.clear, stale: false, uploaded: Some(uploaded), known: None, cell: None })
    }

    fn copy_rows(&self, rows: &mut Rows) -> Option<()> {
        let mut sent = std::mem::take(rows);
        let (sent, copied) = self.done(Ask::Copy, move |copier| {
            let _purpose = super::gpu_census::purpose("image");
            #[cfg(test)]
            let _timed = super::span::alone("copy an image");
            let copied = copier.copy_rows(&mut sent);
            (sent, copied)
        })?;
        *rows = sent;
        copied.map_err(|error| log::warn!("native renderer: an image couldn't be copied to the GPU: {error}")).ok()
    }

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

/// An image that's on the GPU, in a texture of its own or in a sheet
enum Copied {
    Alone(Uploaded),
    Cell(Arc<Cell>),
}

/// An image `size` big with nothing in it, which takes no memory
pub(super) fn without_pixels(size: ISize) -> Option<Image> {
    let mut recorder = PictureRecorder::new();
    recorder.begin_recording(Rect::from_isize(size), false);
    let nothing = recorder.finish_recording_as_picture(None)?;
    skia_safe::images::deferred_from_picture(nothing, size, None, None, BitDepth::U8, ColorSpace::new_srgb(), None)
}

/// Rows of an image's `level`, `row` bytes from one to the next, each `wide`
/// pixels, from its row `from` on
struct Part<'a> {
    bytes: &'a [u8],
    row: usize,
    wide: usize,
    level: u32,
    from: usize,
}

/// An image that's copied as its rows come
#[derive(Default)]
struct Rows {
    texture: Option<ID3D12Resource>,
    levels: Vec<Level>,
    /// Whether any of it isn't opaque
    clear: bool,
}

impl Rows {
    /// The next row, not premultiplied, of what's `size` big
    fn come(&mut self, size: (u32, u32), row: &[u8]) {
        if self.levels.is_empty() {
            let size = (size.0 as usize, size.1 as usize);
            self.levels.push(Level { size, ..Default::default() });
            self.levels.extend(under(size));
            // As many as the buffer takes, with their smaller copies
            let most = (THROUGH / 4 * 3 / row.len()).clamp(1, size.1);
            for (level, at) in self.levels.iter_mut().zip(0..) {
                level.made.reserve_exact(((most >> at) + 1) * level.size.0 * 4);
            }
        }
        self.clear = self.clear || row.chunks_exact(4).any(|texel| texel[3] != 255);
        let (all, smaller) = self.levels.split_first_mut().unwrap();
        let from = all.made.len();
        all.made.extend_from_slice(row);
        super::texels::premultiply(&mut all.made[from..]);
        come(smaller, &all.made[from..]);
    }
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
        Ok(Self { device: device.clone(), small: SmallImages::new(device), sheets: Sheets::new(device), engine: None, through: Default::default(), fence, sent: 0, sent_at: Instant::now(), done: unsafe { CreateEventW(None, false, false, None) }?, #[cfg(test)] made: 0 })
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
        make(&self.device, heap, desc, state)
    }

    fn texture(&mut self, size: (usize, usize), levels: usize) -> windows::core::Result<(ID3D12Resource, bool)> {
        texture(&self.device, &self.small, size, levels)
    }

    /// A texture of `levels`, the first `size` big, once the GPU's copied
    /// them into it
    fn copy(&mut self, size: (usize, usize), levels: &[Part]) -> windows::core::Result<ID3D12Resource> {
        let (texture, shares) = self.texture(size, levels.len())?;
        self.fill(&texture, shares, None, levels)?;
        Ok(texture)
    }

    /// Copies the rows that came since the last time
    fn copy_rows(&mut self, rows: &mut Rows) -> windows::core::Result<()> {
        let (texture, new) = match rows.texture.take() {
            Some(texture) => (texture, false),
            None => self.texture(rows.levels[0].size, rows.levels.len())?,
        };
        let parts: Vec<Part> = rows.levels.iter().zip(0..).map(|(made, level)| Part { bytes: &made.made, row: made.size.0 * 4, wide: made.size.0, level, from: made.gone }).collect();
        self.fill(&texture, new, None, &parts)?;
        for level in &mut rows.levels {
            level.gone += level.made.len() / (level.size.0 * 4);
            level.made.clear();
        }
        rows.texture = Some(texture);
        Ok(())
    }

    /// Copies `parts` into `texture`, once the GPU has, which is the first to
    /// of what shares its memory if it `shares` it. Into the place of `cell`
    /// where it's a sheet
    fn fill(&mut self, texture: &ID3D12Resource, shares: bool, cell: Option<&Cell>, parts: &[Part]) -> windows::core::Result<()> {
        unsafe {
            let through = self.through(D3D12_HEAP_TYPE_UPLOAD)?;
            let mut engine = self.engine()?;
            if shares {
                engine.list.ResourceBarrier(&[super::committed::aliasing(texture)]);
            }
            let mut used = 0usize;
            for part in parts {
                let (wide, high) = (part.wide, part.bytes.len().div_ceil(part.row));
                let pitch = pitch(wide);
                let mut y = 0;
                while y < high {
                    let at = used.next_multiple_of(D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT as usize);
                    let rows = (THROUGH.saturating_sub(at) / pitch).min(high - y);
                    if rows == 0 {
                        self.send(&engine, texture)?;
                        engine = self.engine()?;
                        used = 0;
                        continue;
                    }
                    for row in 0..rows {
                        std::ptr::copy_nonoverlapping(part.bytes[(y + row) * part.row..][..wide * 4].as_ptr(), through.at.add(at + row * pitch), wide * 4);
                    }
                    // Both borrowed, not dropped
                    let to = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(texture),
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: if cell.is_some() { 0 } else { part.level } },
                    };
                    let (left, top) = cell.map_or((0, 0), |cell| cell.level(part.level).0);
                    engine.list.CopyTextureRegion(&to, left, top + (part.from + y) as u32, 0, &through.rows(at, wide, rows), None);
                    used = at + rows * pitch;
                    y += rows;
                }
            }
            self.send(&engine, texture)
        }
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
                self.send(&engine, texture)?;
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

    /// Has the GPU do what's recorded, which `texture` is copied by, and waits
    /// for it
    unsafe fn send(&mut self, engine: &Engine, texture: &ID3D12Resource) -> windows::core::Result<()> {
        engine.list.Close()?;
        engine.queue.ExecuteCommandLists(&[Some(engine.list.cast::<ID3D12CommandList>()?)]);
        self.sent += 1;
        self.sent_at = Instant::now();
        #[cfg(test)]
        if FAIL_SEND.load(std::sync::atomic::Ordering::SeqCst) == 3 {
            // Windows' own renderer crashes if it goes as it copies
            std::thread::sleep(Duration::from_millis(100));
            self.device.cast::<windows::Win32::Graphics::Direct3D12::ID3D12Device5>()?.RemoveDevice();
            FAIL_SEND.store(1, std::sync::atomic::Ordering::SeqCst);
        }
        if let Err(error) = tried(1, || engine.queue.Signal(&self.fence, self.sent)) {
            // There's no telling when the GPU's done with these, so they're
            // never let go of. One that's gone is, and has to be let go of
            if self.device.GetDeviceRemovedReason().is_ok() {
                let kept = (engine.clone(), self.through.clone(), texture.clone());
                #[cfg(not(test))]
                std::mem::forget(kept);
                #[cfg(test)]
                KEPT.with_borrow_mut(|all| all.push(kept));
            }
            self.rest();
            return Err(error);
        }
        if self.fence.GetCompletedValue() < self.sent {
            if tried(2, || self.fence.SetEventOnCompletion(self.sent, self.done)).is_ok() {
                WaitForSingleObject(self.done, INFINITE);
            }
            // Out of memory to be woken with, it's looked for
            while self.fence.GetCompletedValue() < self.sent {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        Ok(())
    }
}

fn make(device: &ID3D12Device, heap: D3D12_HEAP_TYPE, desc: &D3D12_RESOURCE_DESC, state: D3D12_RESOURCE_STATES) -> windows::core::Result<ID3D12Resource> {
    let mut made: Option<ID3D12Resource> = None;
    unsafe { device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() }, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut made) }?;
    made.ok_or_else(|| windows::Win32::Foundation::E_OUTOFMEMORY.into())
}

/// A texture `size` big with `levels`, and whether it shares its memory
fn texture(device: &ID3D12Device, small: &SmallImages, size: (usize, usize), levels: usize) -> windows::core::Result<(ID3D12Resource, bool)> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: size.0 as u64,
        Height: size.1 as u32,
        DepthOrArraySize: 1,
        MipLevels: levels as u16,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        ..Default::default()
    };
    // In the common state, which a copy takes it from and leaves it in
    let placed = small.place(&desc);
    let shares = placed.is_some();
    let texture = placed.map_or_else(|| make(device, D3D12_HEAP_TYPE_DEFAULT, &desc, D3D12_RESOURCE_STATE_COMMON), Ok)?;
    let _ = unsafe { texture.SetName(windows::core::w!("Ligma image")) };
    Ok((texture, shares))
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
    let mut levels = under((width, height));
    levels.iter_mut().for_each(|level| level.made.reserve_exact(level.size.0 * level.size.1 * 4));
    pixels.chunks(row).take(height).for_each(|row| come(&mut levels, &row[..width * 4]));
    levels.into_iter().map(|level| (level.made, level.size.0, level.size.1)).collect()
}

/// One of an image's smaller copies, made as the rows of the one before come
#[derive(Default)]
struct Level {
    size: (usize, usize),
    /// How high the one before is, how many rows of it came, and the last two
    of: usize,
    came: usize,
    last: [Vec<u8>; 2],
    made: Vec<u8>,
    /// Rows copied already, no longer in `made`
    gone: usize,
}

/// Every level under an image `size` big
fn under((mut w, mut h): (usize, usize)) -> Vec<Level> {
    let mut levels = Vec::new();
    while w > 1 || h > 1 {
        let of = h;
        (w, h) = ((w / 2).max(1), (h / 2).max(1));
        levels.push(Level { size: (w, h), of, ..Default::default() });
    }
    levels
}

/// The next `row` of the one before `levels`
fn come(levels: &mut [Level], row: &[u8]) {
    let Some((level, rest)) = levels.split_first_mut() else { return };
    let (y, odd) = (level.came, level.of % 2 == 1);
    level.came += 1;
    if level.of == 1 || y > 0 && (y % 2 == 0) == odd {
        let from = level.made.len();
        level.made.resize(from + level.size.0 * 4, 0);
        let to = &mut level.made[from..];
        let [upper, lower] = &level.last;
        match (level.of, odd) {
            (1, _) => super::texels::mean_of_three([row; 3], to),
            (_, true) => super::texels::mean_of_three([upper, lower, row], to),
            // Both sides even, as nearly all of the big ones are
            _ if row.len() % 8 == 0 => super::texels::mean(upper, row, to, true),
            _ => super::texels::mean_of_three([upper, row, upper], to),
        }
        come(rest, &level.made[from..]);
    }
    let last = &mut level.last[y % 2];
    last.clear();
    last.extend_from_slice(row);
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
