//! Draws the whole view with Vello, which fills paths on the GPU in compute
//! shaders, all of the view in a few passes however many paths and layers
//! it has, rather than a draw and often a render pass each as Skia does. On
//! a device of its own on the same GPU, sharing textures and fences with
//! Skia's. What Vello can't draw exactly, images, blurs, shadows and
//! effects, Skia draws into an atlas at the same zoom first, which Vello
//! places where it goes, under the same clips, masks and layers

use crate::native_renderer::fast::{HashMap, HashSet, Name};
use std::ffi::c_void;
use std::sync::{Arc, OnceLock};

use skia_safe::RoundOut as _;
use skia_safe::{Color4f, IRect, Matrix, Path, PathFillType, PathVerb, Point, Rect};
use vello::kurbo::{self, Affine, BezPath};
use vello::peniko::{self, color::AlphaColor, color::DynamicColor, color::Srgb, BlendMode, ColorStop, Compose, Extend, Fill, ImageBrush, ImageData, ImageQuality, ImageSampler, Mix};
use vello::low_level::vello_encoding::{Encoding, Lately, Patch, Transform};
use vello::wgpu;
use windows::core::{Interface, HRESULT};
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE, LUID};
use windows::Win32::Graphics::Direct3D12::{ID3D12CommandQueue, ID3D12Device, ID3D12Fence, ID3D12Resource, D3D12_FENCE_FLAG_SHARED};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, DXGI_ERROR_NOT_FOUND};

use super::draw::{self, Counts, Img, Kit};
use super::present::Tex;
use super::run::{always_whole, casting, smallest, CASTING_TEXELS};
use super::rt::{self, MaskOpType, Node, Op, PaintType};
use super::spatial;
use super::tree::{self, Drawer, Place, Tree};
use super::vello_blur::{FIGMA_TILE, glass_level, level as blur_level, past_reach, Blurrer, Glass, GlassLook, Job};
use super::vello_blur::Effect as SlotEffect;
use super::{vello_blur, vello_glass};

type Dx12 = wgpu::hal::api::Dx12;

/// Most pages of the atlas, each the size of the view, as much as Skia
/// draws in one
const PAGES: usize = 4;

/// Bytes of images let go of whose pictures go at once, not at the next look
/// over them, see `Vello::keep_pictures`
const GONE_MOST: usize = 8 << 20;

/// How long a page of the atlas no view has needed is kept
const PAGE_KEPT: std::time::Duration = std::time::Duration::from_secs(3);

/// A D3D12 object made on Skia's device, opened on Vello's
struct Shared<T> {
    skia: T,
    vello: T,
}

unsafe impl<T> Send for Shared<T> {}

/// A texture of Skia's that Vello reads or writes
struct Target {
    tex: Arc<Tex>,
    raw: ID3D12Resource,
}

unsafe impl Send for Target {}

/// A page of the atlas Skia draws what Vello can't into
struct Page {
    target: Target,
    used: std::time::Instant,
}

/// What shaders may bind at once, see `Vello::new`
pub const BINDINGS: u32 = 1 << 16;

/// The most bytes any one of Vello's buffers a render allocates from takes
const MOST_BUFFER: u64 = 384 << 20;

pub struct Vello {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: vello::Renderer,
    /// Skia signals it once the atlas is drawn, Vello waits for it
    atlas_drawn: Shared<ID3D12Fence>,
    /// Vello signals it once the view's drawn, Skia waits for it
    view_drawn: Shared<ID3D12Fence>,
    signalled: u64,
    /// How long Vello took to hand the last view to the GPU
    pub took: std::time::Duration,
    /// Dev tools: of which drawing blurs, and waiting to know buffers had
    /// room
    pub took_blurs: std::time::Duration,
    pub waited: std::time::Duration,
    /// Dev tools: each stage's GPU time, where it's synced after each
    pub stages: String,
    /// The last view's scene, cleared, so its memory's used again rather
    /// than new memory made ready each frame
    pub spare: vello::Scene,
    /// How many renders of Vello's the last view took
    pub renders: usize,
    out: Option<Target>,
    /// What's under the units an edit changes and what's over them, each
    /// drawn once and kept, and the image it is in Vello's atlas, see
    /// `put_kept`
    kept: [Option<(Target, ImageData)>; 3],
    pages: Vec<Page>,
    /// What Skia drew onto the atlas for earlier views, drawn again from
    /// here where it would be the same, and the views drawn
    pieces: HashMap<PieceKey, Piece>,
    /// Pieces drawn and not kept, and the last view each was in: one's kept
    /// once it's drawn again, as an edit does, as each takes a texture of its
    /// own and none's the same from one step of a zoom to the next
    pieces_drawn: HashMap<PieceKey, u64>,
    piece_bytes: usize,
    views: u64,
    /// Vello's copies of paths, by the path they're of

    /// Set if wgpu reports an error, after which Vello isn't used
    broken: Arc<std::sync::atomic::AtomicBool>,
    /// Image fills' textures Vello has, by key and mipmap level
    pictures: HashMap<(Name, u32), Held>,
    /// Sheets those are in as wgpu's, by their address
    sheets: HashMap<usize, wgpu::Texture>,
    /// Parts of pictures views put in the atlas alone, see `part`
    parts: HashMap<(Name, u32), Vec<Part>>,
    /// Patterns' tiles, by their images' ids, and the last view to draw each
    patterns: HashMap<u32, (ImageData, u64)>,
    /// When `keep_pictures` last looked over them
    kept_pictures: std::time::Instant,
    barriers: Barriers,
    skia: SendDevice,
    blurrer: Option<Blurrer>,
    /// The textures blurs' sources are drawn into, by how deep in other
    /// blurs they are, when each was last used, and how big it was needed
    /// lately, see `vello_blur::remade`
    blurred: Vec<Option<(wgpu::Texture, std::time::Instant, Lately<2>)>>,
    /// What each of `blurred` holds, where it's blurs alone of sources
    /// that don't change, for a view drawing the same to use it again
    blurred_keys: Vec<Option<u64>>,
}

/// An image fill's texture, Skia's, which Vello copies into its atlas
struct Held {
    data: ImageData,
    /// Its texture as wgpu's, which parts of it are copied from
    texture: wgpu::Texture,
    /// Which level of that it is, and where in it
    from: (u32, (u32, u32)),
    /// Skia's, whose state it tracks, or its place in a sheet
    kept: Whose,
    /// The Skia image's, so a new one for the key makes a new picture
    id: u32,
}

impl Held {
    /// Bytes of all of the image
    #[cfg(test)]
    fn whole(&self) -> usize {
        let (width, height) = match &self.kept {
            Whose::Alone(backend, _) => (backend.width() as usize, backend.height() as usize),
            Whose::Cell(cell) => (cell.size.0 as usize, cell.size.1 as usize),
        };
        width * height * 4 * 4 / 3
    }

    fn sheet(&self) -> usize {
        match &self.kept {
            Whose::Alone(..) => 0,
            Whose::Cell(cell) => cell.texture.as_raw() as usize,
        }
    }
}

enum Whose {
    Alone(skia_safe::gpu::BackendTexture, ID3D12Resource),
    Cell(Arc<super::sheets::Cell>),
}

impl Whose {
    /// Bytes gone with it, none for a place in a sheet, which stays
    fn bytes(&self) -> usize {
        match self {
            Whose::Alone(backend, _) => backend.width() as usize * backend.height() as usize * 4 * 4 / 3,
            Whose::Cell(_) => 0,
        }
    }
}

/// Barriers on Skia's queue, from command allocators each used again once
/// the GPU's past the fence value it was last sent with
struct Barriers {
    allocators: Vec<(windows::Win32::Graphics::Direct3D12::ID3D12CommandAllocator, u64)>,
    list: Option<windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList>,
    /// The textures each value's were of. Neither they nor the queue hold
    /// them, and where the render after fails, nothing copies them that does
    held: Vec<(u64, Vec<ID3D12Resource>)>,
    /// Passes the last value sent once they're done
    fence: ID3D12Fence,
    sent: u64,
}

impl Barriers {
    /// Lets go of the textures of those the GPU's past
    fn tidy(&mut self) {
        if !self.held.is_empty() {
            let done = unsafe { self.fence.GetCompletedValue() };
            self.held.retain(|(value, _)| *value > done);
        }
    }
}

impl Drop for Barriers {
    /// Waits for them, as when Vello stops after an error
    fn drop(&mut self) {
        if unsafe { self.fence.GetCompletedValue() } < self.sent {
            let _ = unsafe { self.fence.SetEventOnCompletion(self.sent, Default::default()) };
        }
    }
}

unsafe impl Send for Held {}
unsafe impl Send for Barriers {}

struct SendDevice(ID3D12Device);

unsafe impl Send for SendDevice {}

/// Skia's GPU as wgpu draws with it, on D3D12 devices of its own, for Vello
/// and for custom effects. Looking for it can open every GPU there is and
/// let go of the others (see `Only`), which NVIDIA's driver can deadlock on
/// while anything draws. So they're found before that, and held by each
/// thread that draws till it ends
#[derive(Clone)]
pub struct Adapters {
    pub vello: Result<wgpu::Adapter, String>,
    pub effects: Result<wgpu::Adapter, String>,
}

/// Held while Vello's shaders are made or GPUs found, as letting go of one
/// found while shaders are made can deadlock NVIDIA's driver, as when the
/// renderer's started again before the last had
static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());

thread_local! {
    /// The one GPU this thread has DXGI list
    static ONLY: std::cell::Cell<Option<LUID>> = const { std::cell::Cell::new(None) };
}

type EnumAdapters1 = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;

/// DXGI's own
static ENUM_ADAPTERS: OnceLock<EnumAdapters1> = OnceLock::new();

unsafe extern "system" fn enum_adapters(this: *mut c_void, index: u32, out: *mut *mut c_void) -> HRESULT {
    let Some(&listed) = ENUM_ADAPTERS.get() else { return DXGI_ERROR_NOT_FOUND };
    let Some(only) = ONLY.get() else { return listed(this, index, out) };
    if index > 0 {
        return DXGI_ERROR_NOT_FOUND;
    }
    for index in 0.. {
        let result = listed(this, index, out);
        if result.is_err() {
            return result;
        }
        let adapter = IDXGIAdapter1::from_raw(*out);
        if adapter.GetDesc1().is_ok_and(|desc| desc.AdapterLuid == only) {
            *out = adapter.into_raw();
            return result;
        }
    }
    DXGI_ERROR_NOT_FOUND
}

/// While it's held, DXGI lists one GPU alone to this thread. wgpu opens each
/// that's listed to find out what it can do, and their drivers keep much of
/// what that takes once they're let go: 20 MB where a virtual display has
/// the same one listed again
struct Only;

impl Only {
    /// With `STARTING` held
    fn new(luid: LUID) -> Self {
        if ENUM_ADAPTERS.get().is_none() {
            if let Ok(factory) = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() } {
                // Every factory has the same table
                let slot = std::ptr::addr_of!(Interface::vtable(&factory).EnumAdapters1);
                let _ = ENUM_ADAPTERS.set(unsafe { slot.read() });
                unsafe { super::shader_cache::replace(slot as *mut *const c_void, enum_adapters as *const c_void) };
            }
        }
        ONLY.set(Some(luid));
        Only
    }
}

impl Drop for Only {
    fn drop(&mut self) {
        ONLY.set(None);
    }
}

/// `luid`'s GPU as wgpu has it, with any other it opened
pub fn gpus(luid: LUID, compiler: wgpu::Dx12Compiler) -> Vec<wgpu::Adapter> {
    let _only = Only::new(luid);
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::DX12;
    desc.flags = instance_flags();
    // The oldest that all it takes run, as none need a newer one. Left to
    // itself it's the newest the GPU, its driver and Windows have, and
    // programs for another than the ones that come with the app were
    // compiled on each of those
    if matches!(compiler, wgpu::Dx12Compiler::StaticDxc) {
        // SAFETY: any GPU that runs what DXC makes has it
        desc.backend_options.dx12.force_shader_model = unsafe { wgpu::ForceShaderModelToken::with_shader_model(wgpu::DxcShaderModel::V6_0) };
    }
    desc.backend_options.dx12.shader_compiler = compiler;
    pollster::block_on(wgpu::Instance::new(desc).enumerate_adapters(wgpu::Backends::DX12))
}

/// Which GPU it is
pub fn luid(adapter: &wgpu::Adapter) -> Option<LUID> {
    Some(unsafe { adapter.as_hal::<Dx12>()?.as_raw().GetDesc1() }.ok()?.AdapterLuid)
}

impl Adapters {
    pub fn find(skia: &ID3D12Device) -> Self {
        let started = std::time::Instant::now();
        let _starting = STARTING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let luid: LUID = unsafe { skia.GetAdapterLuid() };
        let find = |compiler: wgpu::Dx12Compiler| {
            let found = gpus(luid, compiler).into_iter().find(|adapter| self::luid(adapter) == Some(luid));
            found.ok_or("no wgpu adapter for Skia's GPU".to_string())
        };
        let adapters = Adapters {
            vello: find(wgpu::Dx12Compiler::StaticDxc),
            // Windows' own compiler: left to choose, wgpu takes any
            // dxcompiler.dll on the PATH, which some other app's old one
            // crashes
            effects: find(wgpu::Dx12Compiler::Fxc),
        };
        super::render::trace(|| format!("wgpu's GPUs found in {:.0}ms", started.elapsed().as_secs_f64() * 1000.0));
        adapters
    }
}

/// Vello's device, and the queue it draws on
pub type Opened = (wgpu::Device, wgpu::Queue);

/// Opens Vello's device ahead of `start`, unless the shaders of one before
/// are still being made, which can take seconds
pub fn open_ahead(adapter: &wgpu::Adapter) -> Option<Opened> {
    let _starting = STARTING.try_lock().ok()?;
    open_device(adapter).ok()
}

/// The queue it draws on, for Skia to draw on too
pub fn queue_of(opened: &Opened) -> Option<ID3D12CommandQueue> {
    Some(unsafe { opened.1.as_hal::<Dx12>() }?.as_raw().clone())
}

/// How many times it's yet to fail to start
#[cfg(test)]
pub static FAIL_START: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Starts Vello on its own thread, as making its shaders takes a moment, on
/// its device `opened` ahead if it was
pub fn start(device: &ID3D12Device, adapter: Result<wgpu::Adapter, String>, opened: Option<Opened>) -> std::sync::mpsc::Receiver<Result<Vello, String>> {
    let (send, receive) = std::sync::mpsc::channel();
    let device = SendDevice(device.clone());
    let _ = std::thread::Builder::new().name("native-vello-start".into()).stack_size(64 << 20).spawn(move || {
        let device = device;
        let _starting = STARTING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let started = std::time::Instant::now();
        #[cfg(test)]
        let opened = match FAIL_START.load(std::sync::atomic::Ordering::SeqCst) {
            0 => opened,
            left => {
                FAIL_START.store(left - 1, std::sync::atomic::Ordering::SeqCst);
                let _ = send.send(Err("a test has it fail".into()));
                return;
            }
        };
        let made = opened.map_or_else(|| open_device(&adapter?), Ok).and_then(|opened| Vello::new(&device.0, opened));
        match &made {
            Ok(_) => {
                let from = super::packed::FROM.each_ref().map(|count| count.load(std::sync::atomic::Ordering::Relaxed));
                let said = format!("Vello started in {:.0}ms, {} of its programs from the app, {} from disk and {} compiled", started.elapsed().as_secs_f64() * 1000.0, from[0], from[1], from[2]);
                log::info!("native renderer: {said}");
                super::render::trace(|| said);
            }
            Err(error) => {
                log::warn!("native renderer: Vello didn't start: {error}");
                super::render::trace(|| format!("Vello didn't start: {error}"));
            }
        }
        let _ = send.send(made);
    });
    receive
}

fn shared_handle(device: &ID3D12Device, object: &windows::core::IUnknown) -> Result<HANDLE, String> {
    let child: windows::Win32::Graphics::Direct3D12::ID3D12DeviceChild = object.cast().map_err(|error| error.to_string())?;
    unsafe { device.CreateSharedHandle(&child, None, GENERIC_ALL.0, windows::core::PCWSTR::null()) }.map_err(|error| format!("shared handle: {error}"))
}

fn open<T: Interface>(device: &ID3D12Device, handle: HANDLE) -> Result<T, String> {
    let mut out: Option<T> = None;
    let opened = unsafe { device.OpenSharedHandle(handle, &mut out) };
    let _ = unsafe { CloseHandle(handle) };
    opened.map_err(|error| format!("open shared: {error}"))?;
    out.ok_or_else(|| "open shared: nothing".to_string())
}

/// wgpu's checks only with D3D12's, as LIGMA_NATIVE_D3D_DEBUG turns on.
/// Left to itself it turns them on in debug builds, and D3D12's debug layer
/// turned on once Skia's device is made removes that device
pub fn instance_flags() -> wgpu::InstanceFlags {
    match std::env::var_os("LIGMA_NATIVE_D3D_DEBUG").is_some() && super::dev() {
        true => wgpu::InstanceFlags::debugging(),
        false => wgpu::InstanceFlags::empty(),
    }
}

fn open_device(adapter: &wgpu::Adapter) -> Result<Opened, String> {
    super::dxc_cache::install();
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ligma vello"),
        // Dev tools: timing what's drawn on the GPU
        required_features: adapter.features()
            & (wgpu::Features::CLEAR_TEXTURE
                | if std::env::var_os("LIGMA_NATIVE_VELLO_TIMES").is_some() { wgpu::Features::TIMESTAMP_QUERY } else { wgpu::Features::empty() }),
        // Its table of what shaders bind, kept in GPU memory, is as big
        // as this says, 32 MB at the most there could be, where a render
        // takes a few hundred
        required_limits: wgpu::Limits { max_non_sampler_bindings: BINDINGS, ..adapter.limits() },
        // Small blocks of GPU memory, rather than ones far bigger than
        // what's in them, and memory of its own for anything bigger,
        // given back the moment it's let go
        memory_hints: wgpu::MemoryHints::Manual { suballocated_device_memory_block_size: (4 << 20)..(4 << 20) },
        ..Default::default()
    }))
    .map_err(|error| format!("device: {error}"))
}

impl Vello {
    fn new(skia: &ID3D12Device, (device, queue): Opened) -> Result<Self, String> {
        // A buffer past what the device takes is an error that stops every
        // render after, and the pool makes buffers up to a quarter bigger
        // than asked. A render needing more than this is drawn in tiles
        let limits = device.limits();
        let most = limits.max_buffer_size.min(limits.max_storage_buffer_binding_size as u64) / 5 * 4;
        vello::low_level::vello_encoding::MOST_BYTES.store(most.min(MOST_BUFFER) as u32, std::sync::atomic::Ordering::Relaxed);
        // Started again after an error, not with the room that led to it
        vello::reset_room();
        let broken = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = broken.clone();
        device.on_uncaptured_error(Arc::new(move |error| {
            log::warn!("native renderer: Vello: {error}");
            super::render::trace(|| format!("Vello error: {error}"));
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }));
        // wgpu gives up a device that's run out of memory too, and says so
        // here alone, as nothing's drawn on it anymore
        let flag = broken.clone();
        device.set_device_lost_callback(move |reason, message| {
            if !matches!(reason, wgpu::DeviceLostReason::Destroyed) {
                log::warn!("native renderer: Vello's device is lost: {message}");
            }
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        // Blurs' shaders are made here too, off the render thread, as they take
        // a while, which the first view with a blur would wait on
        let (renderer, blurrer) = std::thread::scope(|scope| {
            // It makes some itself, which goes deep
            let blurrer = std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(scope, || Blurrer::new(&device, &queue)).map_err(|error| error.to_string())?;
            let renderer = vello::Renderer::new(
                &device,
                vello::RendererOptions { antialiasing_support: vello::AaSupport { area: false, msaa4: false, msaa8: false, msaa16: true }, ..Default::default() },
            );
            Ok::<_, String>((renderer, blurrer.join()))
        })?;
        let renderer = renderer.map_err(|error| format!("renderer: {error}"))?;
        let blurrer = blurrer.map_err(|_| "blurs' shaders")?;
        let raw = Self::raw_device(&device)?;
        let fence = |name: &str| -> Result<Shared<ID3D12Fence>, String> {
            let skia_fence: ID3D12Fence = unsafe { skia.CreateFence(0, D3D12_FENCE_FLAG_SHARED) }.map_err(|error| format!("{name}: {error}"))?;
            let handle = shared_handle(skia, &skia_fence.cast().map_err(|error| error.to_string())?)?;
            Ok(Shared { skia: skia_fence, vello: open(&raw, handle)? })
        };
        let atlas_drawn = fence("atlas fence")?;
        Ok(Self {
            barriers: Barriers { allocators: Vec::new(), list: None, held: Vec::new(), fence: atlas_drawn.skia.clone(), sent: 0 },
            atlas_drawn,
            view_drawn: fence("view fence")?,
            device,
            queue,
            renderer,
            signalled: 0,
            took: std::time::Duration::ZERO,
            took_blurs: std::time::Duration::ZERO,
            waited: std::time::Duration::ZERO,
            stages: String::new(),
            spare: vello::Scene::new(),
            renders: 0,
            out: None,
            kept: [None, None, None],
            pages: Vec::new(),
            pieces: HashMap::default(),
            pieces_drawn: HashMap::default(),
            piece_bytes: 0,
            views: 0,

            broken,
            pictures: HashMap::default(),
            sheets: HashMap::default(),
            parts: HashMap::default(),
            patterns: HashMap::default(),
            kept_pictures: std::time::Instant::now(),
            skia: SendDevice(skia.clone()),
            blurrer: Some(blurrer),
            blurred: Vec::new(),
            blurred_keys: Vec::new(),
        })
    }

    /// Dev tools: what it holds, for the trace
    pub fn holds(&self) -> String {
        let mb = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
        let blurred: Vec<&wgpu::Texture> = self.blurred.iter().flatten().map(|(texture, ..)| texture).collect();
        let blurred_bytes = blurred.iter().map(|texture| texture.width() as u64 * texture.height() as u64 * 4).sum::<u64>() + self.blurrer.as_ref().map_or(0, Blurrer::holds);
        format!(
            "vello pages={} pieces={} {:.0}MB pictures={} blurred={} {:.0}MB renders={}",
            self.pages.len(),
            self.pieces.len(),
            mb(self.piece_bytes as u64),
            self.pictures.len(),
            blurred.len(),
            mb(blurred_bytes),
            self.renders,
        )
    }

    fn raw_device(device: &wgpu::Device) -> Result<ID3D12Device, String> {
        let hal = unsafe { device.as_hal::<Dx12>() }.ok_or("not D3D12")?;
        Ok(hal.raw_device().clone())
    }

    /// As an error does
    #[cfg(test)]
    pub fn stop(&self) {
        self.broken.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// As the GPU removed or out of memory does: nothing more can be made on
    /// it, though what's drawn next only finds out as it's drawn
    #[cfg(test)]
    pub fn lose(&self) {
        self.device.destroy();
    }

    pub fn broken(&self) -> bool {
        self.broken.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// A texture of Skia's of at least `width` by `height` that Vello can
    /// also use, kept in `slot` and made again only when it's too small
    fn target(skia: &ID3D12Device, vello: &wgpu::Device, slot: &mut Option<Target>, width: i32, height: i32) -> Result<Arc<Tex>, String> {
        let _span = super::span::span("vello target");
        if let Some(target) = slot.as_ref().filter(|target| target.tex.width >= width && target.tex.height >= height) {
            return Ok(target.tex.clone());
        }
        let (width, height) = Self::grown(slot.as_ref().map(|target| &*target.tex), width, height);
        let target = Self::make(skia, vello, width, height)?;
        let tex = target.tex.clone();
        *slot = Some(target);
        Ok(tex)
    }

    /// How big to make a texture again that's too small for `width` by
    /// `height`: as tiles are drawn in turn in wide groups and in tall ones,
    /// so it holds both, and isn't made again each time. Windows also counts
    /// each one shared as taken for good, though the GPU has it back
    fn grown(had: Option<&Tex>, width: i32, height: i32) -> (i32, i32) {
        let (wide, tall) = had.map_or((width, height), |had| (had.width.max(width), had.height.max(height)));
        if wide as i64 * tall as i64 <= TARGET_GROWN { (wide, tall) } else { (width, height) }
    }

    fn make(skia: &ID3D12Device, vello: &wgpu::Device, width: i32, height: i32) -> Result<Target, String> {
        // In steps, so a slightly bigger view doesn't make another
        let step = |size: i32| (size + 255) / 256 * 256;
        let (width, height) = (step(width), step(height));
        super::render::trace(|| format!("  vello texture {width}x{height}"));
        #[cfg(test)]
        SHARED_MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tex = Tex::new_shared(skia, width, height).ok_or("shared texture")?;
        let handle = shared_handle(skia, &tex.resource().cast().map_err(|error| error.to_string())?)?;
        let raw = open(&Self::raw_device(vello)?, handle)?;
        Ok(Target { tex, raw })
    }

    /// `target`'s texture as wgpu's, as it is between submissions
    fn wrap(&self, target: &Target, usage: wgpu::TextureUsages) -> wgpu::Texture {
        let size = wgpu::Extent3d { width: target.tex.width as u32, height: target.tex.height as u32, depth_or_array_layers: 1 };
        let hal = unsafe { <Dx12 as wgpu::hal::Api>::Device::texture_from_raw(target.raw.clone(), wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureDimension::D2, size, 1, 1) };
        let desc = wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage,
            view_formats: &[],
        };
        unsafe { self.device.create_texture_from_hal::<Dx12>(hal, &desc, wgpu::TextureUses::UNINITIALIZED) }
    }

    /// Page `index` of the atlas, for Skia to draw into, at least `width` by
    /// `height`
    fn page(&mut self, skia: &ID3D12Device, index: usize, width: i32, height: i32) -> Result<Arc<Tex>, String> {
        let had = self.pages.first().map(|page| page.target.tex.clone());
        let (width, height) = Self::grown(had.as_deref(), width, height);
        if had.is_some_and(|had| had.width < width || had.height < height) {
            self.pages.clear();
        }
        while self.pages.len() <= index {
            let target = Self::make(skia, &self.device, width, height)?;
            self.pages.push(Page { target, used: std::time::Instant::now() });
        }
        let page = &mut self.pages[index];
        page.used = std::time::Instant::now();
        Ok(page.target.tex.clone())
    }

    /// Draws `scene` over `width` by `height` pixels into the texture it
    /// returns, unpremultiplied, once Skia's queue has drawn the atlas.
    /// Skia's queue waits for it before what's submitted after
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        skia: &ID3D12Device,
        skia_queue: &ID3D12CommandQueue,
        scene: &vello::Scene,
        width: i32,
        height: i32,
        pages: usize,
        pictures: &[(Name, u32)],
        plan: &Plan,
        kept: Kept,
    ) -> Result<Arc<Tex>, String> {
        let _span = super::span::span("vello submit");
        let _purpose = super::gpu_census::purpose("vello");
        let out = Self::target(skia, &self.device, &mut self.out, width, height)?;
        self.signalled += 1;
        let value = self.signalled;
        self.ready(skia_queue, pictures, value)?;
        unsafe { skia_queue.Signal(&self.atlas_drawn.skia, value) }.map_err(|error| format!("signal: {error}"))?;
        self.barriers.sent = value;
        let out_texture = self.wrap(self.out.as_ref().ok_or("no target")?, wgpu::TextureUsages::STORAGE_BINDING);
        let textures: Vec<wgpu::Texture> = (0..pages.min(self.pages.len())).map(|index| self.wrap(&self.pages[index].target, wgpu::TextureUsages::COPY_SRC)).collect();
        for (image, page, x, y) in &plan.skia {
            let Some(texture) = textures.get(*page) else { continue };
            let origin = wgpu::Origin3d { x: *x as u32, y: *y as u32, z: 0 };
            let base = wgpu::TexelCopyTextureInfoBase { texture: texture.clone(), mip_level: 0, origin, aspect: wgpu::TextureAspect::All };
            self.renderer.override_image(image, Some(base));
        }
        // Pages no view has needed for a while go
        while self.pages.len() > pages && self.pages.last().is_some_and(|page| page.used.elapsed() > PAGE_KEPT) {
            self.pages.pop();
        }
        {
            let hal = unsafe { self.queue.as_hal::<Dx12>() }.ok_or("not D3D12")?;
            hal.add_wait_fence(self.atlas_drawn.vello.clone(), value);
        }
        let view = out_texture.create_view(&Default::default());
        let params = vello::RenderParams {
            base_color: plan.under.map_or(AlphaColor::TRANSPARENT, color),
            width: width as u32,
            height: height as u32,
            // 16 samples a pixel, as Figma draws
            antialiasing_method: vello::AaConfig::Msaa16,
            view: kept.view,
            retain: kept.id,
            reuse: kept.again,
            one_off: kept.one_off,
            parts: kept.parts,
            // So glass's light over nothing is kept, as Figma adds it to
            // what it's drawn over
            premultiplied: true,
        };
        let at = std::time::Instant::now();
        let dropped = vello::low_level::vello_encoding::DROPPED_IMAGES.load(std::sync::atomic::Ordering::Relaxed);
        let unchecked = self.renderer.unchecked();
        self.stages.clear();
        let blurred = self.blur(plan, params.antialiasing_method);
        self.took_blurs = at.elapsed();
        // Signalled once the render's done, on its own submission, which a
        // submission of its own for it took a millisecond more of
        {
            let hal = unsafe { self.queue.as_hal::<Dx12>() }.ok_or("not D3D12")?;
            hal.add_signal_fence(self.view_drawn.vello.clone(), value);
        }
        let render_span = super::span::span("vello render to texture");
        let rendered = blurred.and_then(|()| self.renderer.render_to_texture(&self.device, &self.queue, scene, &view, &params).map_err(|error| format!("render: {error}")));
        // Timed on their own, with nothing between them
        #[cfg(test)]
        for index in 0..REPEATS.load(std::sync::atomic::Ordering::Relaxed) {
            // Each way it's compared drawn in turn
            let ways = WAYS.lock().unwrap().clone();
            if let Some(way) = ways.get(index % ways.len().max(1)) {
                std::env::set_var("LIGMA_NATIVE_VELLO_ABLATE", (way & 0xffff).to_string());
                // Past those, all shapes dealt out at once
                vello::COARSE_EACH.store(if way & 1 << 16 != 0 { u32::MAX } else { 8 }, std::sync::atomic::Ordering::Relaxed);
            }
            self.renderer.render_to_texture(&self.device, &self.queue, scene, &view, &params).map_err(|error| format!("render again: {error}"))?;
        }
        #[cfg(test)]
        if !WAYS.lock().unwrap().is_empty() {
            std::env::remove_var("LIGMA_NATIVE_VELLO_ABLATE");
        }
        self.stages += &format!(
            " record={:.1} run={:.1} {:?}",
            self.renderer.timing.0,
            self.renderer.timing.1,
            vello::RUN_PARTS.iter().map(|n| (n.swap(0, std::sync::atomic::Ordering::Relaxed) / 100_000) as f64 / 10.0).collect::<Vec<_>>()
        );
        drop(render_span);
        // Where what was to be drawn with them failed, blurs still go, as
        // they're kept as drawn
        if let Some(blurs) = self.renderer.take_lead() {
            self.queue.submit([blurs.finish()]);
        }
        self.renders = self.renderer.unchecked() - unchecked;
        for depth in &plan.depths {
            for blur in &depth.blurs {
                self.renderer.override_image(&blur.image, None);
            }
        }
        for (image, ..) in &plan.skia {
            self.renderer.override_image(image, None);
        }
        self.took = at.elapsed();
        let left_out = vello::low_level::vello_encoding::DROPPED_IMAGES.load(std::sync::atomic::Ordering::Relaxed) != dropped;
        // Where nothing was submitted, as it failed first, on a submission
        // of its own, as Skia's queue waits for it
        let _signal = super::span::span("vello signal");
        let unsent = {
            let hal = unsafe { self.queue.as_hal::<Dx12>() }.ok_or("not D3D12")?;
            let unsent = hal.remove_signal_fence(&self.view_drawn.vello);
            if unsent {
                hal.add_signal_fence(self.view_drawn.vello.clone(), value);
            }
            unsent
        };
        if unsent {
            self.queue.submit([self.device.create_command_encoder(&Default::default()).finish()]);
            // Nor does a device that's lost submit that, which Skia's queue
            // would wait for forever
            let hal = unsafe { self.queue.as_hal::<Dx12>() }.ok_or("not D3D12")?;
            if hal.remove_signal_fence(&self.view_drawn.vello) {
                unsafe { self.view_drawn.vello.Signal(value) }.map_err(|error| format!("signal: {error}"))?;
            }
        }
        let _ = self.device.poll(wgpu::PollType::Poll);
        unsafe { skia_queue.Wait(&self.view_drawn.skia, value) }.map_err(|error| format!("wait: {error}"))?;
        rendered?;
        #[cfg(test)]
        if let Some(held) = HELD.lock().unwrap().as_mut() {
            let now = self.device.generate_allocator_report().map_or(0, |report| report.total_reserved_bytes);
            *held = (held.0.max(now), now);
        }
        // Drawn without an image its atlas had no room for
        if left_out {
            return Err("images past Vello's atlas".into());
        }
        Ok(out)
    }

    /// Keeps the last render's top left `width` by `height` as what's
    /// under, or `over`, what others draw with (see `put_kept`). Vello's
    /// atlas takes it once, with the next render, rather than the part of
    /// it each render draws, which took 3 milliseconds each
    pub fn keep(&mut self, layer: usize, skia: &ID3D12Device, width: i32, height: i32) -> Result<(), String> {
        let target = match self.kept[layer].take() {
            Some((target, image)) => {
                self.renderer.override_image(&image, None);
                target
            }
            None => Self::make(skia, &self.device, width, height)?,
        };
        let target = if target.tex.width >= width && target.tex.height >= height { target } else { Self::make(skia, &self.device, width, height)? };
        let out = self.wrap(self.out.as_ref().ok_or("no target")?, wgpu::TextureUsages::COPY_SRC);
        let under = self.wrap(&target, wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_texture(out.as_image_copy(), under.as_image_copy(), wgpu::Extent3d { width: width as u32, height: height as u32, depth_or_array_layers: 1 });
        self.queue.submit([encoder.finish()]);
        let image = ImageData {
            data: peniko::Blob::new(Arc::new([0u8; 0])),
            format: peniko::ImageFormat::Rgba8,
            // As Vello draws it
            alpha_type: peniko::ImageAlphaType::AlphaPremultiplied,
            width: width as u32,
            height: height as u32,
        };
        self.renderer.override_image(&image, Some(wgpu::TexelCopyTextureInfoBase { texture: under, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All }));
        self.kept[layer] = Some((target, image));
        Ok(())
    }

    /// What `keep` kept, to draw with `put_kept`
    pub fn kept(&self, layer: usize) -> Option<ImageData> {
        self.kept[layer].as_ref().map(|(_, image)| image.clone())
    }

    /// Lets go of what `keep` kept as `layer`
    pub fn drop_kept_one(&mut self, layer: usize) {
        if let Some((_, image)) = self.kept[layer].take() {
            self.renderer.override_image(&image, None);
        }
    }

    pub fn drop_kept(&mut self) {
        for kept in &mut self.kept {
            if let Some((_, image)) = kept.take() {
                self.renderer.override_image(&image, None);
            }
        }
    }

    /// How many renders the GPU's been handed that aren't checked yet
    pub fn unchecked(&self) -> usize {
        self.renderer.unchecked()
    }

    /// Once the GPU's drawn what's been rendered, what ran out of room in
    /// Vello's buffers if any of it did, which are made bigger for it to be
    /// rendered again
    /// of the first `renders` not yet checked, waiting for those alone
    pub fn check(&mut self, renders: usize) -> Result<Option<String>, String> {
        let _span = super::span::span("vello wait for GPU");
        #[cfg(test)]
        if renders == usize::MAX && self.unchecked() > 0 {
            WAITS_FOR_GPU.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let at = std::time::Instant::now();
        let fits = self.renderer.check(&self.device, renders).map_err(|error| format!("check: {error}"));
        // Blurs drawn past their buffers' room are drawn again. They're
        // rendered before what they're drawn into, which alone running out
        // leaves them as drawn
        let only_last = matches!(fits, Ok(Some(_))) && self.renderer.ran_out.iter().rev().skip(1).all(|ran_out| !ran_out);
        if !matches!(fits, Ok(None)) && !only_last {
            self.blurred_keys.clear();
        }
        self.waited = at.elapsed();
        self.stages += &self.renderer.times(renders);
        if let Some(timer) = self.blurrer.as_mut().and_then(|blurrer| blurrer.timer.as_mut()) {
            self.stages += &timer.read(usize::MAX);
        }
        #[cfg(test)]
        if std::env::var_os("LIGMA_NATIVE_VELLO_TIMES").is_some() {
            RENDER_TIMES.lock().unwrap().push(self.stages.clone());
        }
        // Dev tools: what Vello's memory holds
        if let Some(report) = super::switched!("LIGMA_NATIVE_VELLO_MEMORY").then(|| self.device.generate_allocator_report()).flatten() {
            let mut named: HashMap<String, (u64, u32)> = HashMap::default();
            for allocation in &report.allocations {
                let entry = named.entry(allocation.name.clone()).or_default();
                entry.0 += allocation.size;
                entry.1 += 1;
            }
            let mut named: Vec<_> = named.into_iter().collect();
            named.sort_by_key(|(_, (size, _))| std::cmp::Reverse(*size));
            self.stages += &format!(" memory={}/{}MB", report.total_allocated_bytes >> 20, report.total_reserved_bytes >> 20);
            for (name, (size, count)) in named.iter().take(12) {
                self.stages += &format!(" [{name} {}MB x{count}]", size >> 20);
            }
        }
        fits
    }

    /// Draws the sources of `plan`'s blurs and blurs them, the deepest in
    /// other blurs first, each standing in as an image where it's drawn
    fn blur(&mut self, plan: &Plan, antialiasing_method: vello::AaConfig) -> Result<(), String> {
        let _span = super::span::span("vello blurs");
        // Those of a render not yet checked may have run out of room, and one
        // drawn with them again pass its own check
        let checked = self.renderer.unchecked() == 0;
        for (index, depth) in plan.depths.iter().enumerate().rev() {
            if depth.blurs.is_empty() {
                continue;
            }
            let (width, height) = (depth.used.max(1) as u32, (depth.shelf.y + depth.shelf.row).max(1) as u32);
            while self.blurred.len() <= index {
                self.blurred.push(None);
            }
            while self.blurred_keys.len() <= index {
                self.blurred_keys.push(None);
            }
            let key = depth.key.as_ref().map(std::hash::Hasher::finish);
            let has = self.blurred[index].as_ref().map(|(texture, ..)| (texture.width(), texture.height()));
            let mut lately = self.blurred[index].as_ref().map_or_else(Lately::default, |(_, _, lately)| *lately);
            // The same as the last view drew there, which it still holds
            let same = checked && key.is_some() && self.blurred_keys[index] == key && has.is_some_and(|(w, h)| w >= width && h >= height);
            if let Some((width, height)) = vello_blur::remade(has, (width, height), &mut lately).filter(|_| !same) {
                self.blurred_keys[index] = None;
                vello_blur::drop_from_card(&self.device, self.blurred[index].take().map(|(texture, ..)| [texture]), (width, height));
                let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST;
                let texture = vello_blur::on_card(&self.device, "ligma blurred", width, height, wgpu::TextureFormat::Rgba8Unorm, usage);
                self.blurred[index] = Some((texture, std::time::Instant::now(), lately));
            }
            let Some((texture, used, needed)) = self.blurred[index].as_mut() else { return Err("no blur texture".into()) };
            (*used, *needed) = (std::time::Instant::now(), lately);
            let texture = texture.clone();
            for blur in &depth.blurs {
                let [x, y, ..] = blur.job.shown();
                let origin = wgpu::Origin3d { x: x as u32, y: y as u32, z: 0 };
                let base = wgpu::TexelCopyTextureInfoBase { texture: texture.clone(), mip_level: 0, origin, aspect: wgpu::TextureAspect::All };
                self.renderer.override_image(&blur.image, Some(base));
            }
            if same {
                continue;
            }
            self.blurred_keys[index] = None;
            #[cfg(test)]
            {
                BLURRED_PIXELS.fetch_add(width as u64 * height as u64, std::sync::atomic::Ordering::Relaxed);
                BLURRED_MOST.fetch_max(width as u64 * height as u64, std::sync::atomic::Ordering::Relaxed);
            }
            let view = texture.create_view(&Default::default());
            let params = vello::RenderParams { base_color: AlphaColor::<Srgb>::new([0.0, 0.0, 0.0, 0.0]), width, height, antialiasing_method, view: IDENTITY, retain: 0, reuse: false, one_off: false, premultiplied: false, parts: [[0; 4]; 8] };
            self.renderer.render_to_texture(&self.device, &self.queue, &depth.scene, &view, &params).map_err(|error| format!("blur's source: {error}"))?;
            let blurrer = self.blurrer.get_or_insert_with(|| Blurrer::new(&self.device, &self.queue));
            let mut encoder = self.device.create_command_encoder(&Default::default());
            let jobs: Vec<Job> = depth.blurs.iter().map(|blur| blur.job.clone()).collect();
            blurrer.blur(&self.device, &mut encoder, &texture, &jobs, width)?;
            #[cfg(test)]
            BLURS_HELD.fetch_max(blurrer.holds() + self.blurred.iter().flatten().map(|(texture, ..)| texture.width() as u64 * texture.height() as u64 * 4).sum::<u64>(), std::sync::atomic::Ordering::Relaxed);
            #[cfg(test)]
            for _ in 0..REPEATS.load(std::sync::atomic::Ordering::Relaxed) {
                blurrer.blur(&self.device, &mut encoder, &texture, &jobs, width)?;
            }
            // Submitted with what's drawn next, which draws what's blurred,
            // but where it's timed
            match &mut blurrer.timer {
                Some(timer) => {
                    self.queue.submit([encoder.finish()]);
                    timer.submitted();
                }
                None => self.renderer.lead(encoder),
            }
            self.blurred_keys[index] = key;
        }
        // Textures for blurs no view has needed for a while go
        for slot in self.blurred.iter_mut().skip(plan.depths.len()) {
            if slot.as_ref().is_some_and(|(_, used, _)| used.elapsed() > PAGE_KEPT) {
                *slot = None;
            }
        }
        // And those they were blurred in
        if self.blurred.iter().all(Option::is_none) {
            if let Some(blurrer) = &mut self.blurrer {
                (blurrer.work, blurrer.filtered) = (None, None);
            }
        }
        Ok(())
    }

    /// Mipmap level `level` of `img`, image `key`, as Vello draws it, its
    /// texture Skia's. None where Vello can't copy it, or the image has no
    /// such level
    pub fn picture(&mut self, key: &Name, img: &Img, level: u32) -> Option<ImageData> {
        let id = img.id();
        let at = (key.clone(), level);
        if let Some(picture) = self.pictures.get(&at).filter(|picture| picture.id == id) {
            return Some(picture.data.clone());
        }
        if let Some(old) = self.pictures.remove(&at) {
            self.renderer.override_image(&old.data, None);
            // Each of its levels has it, so it's gone with the last
            let last = !self.pictures.values().any(|held| held.id == old.id);
            let_go_aside(old.texture, if last { old.kept.bytes() } else { 0 });
        }
        if let Some(cell) = &img.cell {
            if level >= cell.levels {
                return None;
            }
            let ((x, y), (width, height)) = cell.level(level);
            let texture = self.sheet(cell);
            let data = picture_data(width, height);
            let base = wgpu::TexelCopyTextureInfoBase { texture: texture.clone(), mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All };
            self.renderer.override_image(&data, Some(base));
            self.pictures.insert(at, Held { data: data.clone(), texture, from: (0, (x, y)), kept: Whose::Cell(cell.clone()), id });
            return Some(data);
        }
        let (backend, origin) = skia_safe::gpu::images::get_backend_texture_from_image(&img.image, false)?;
        let info = backend.d3d_texture_resource_info()?;
        if level >= info.level_count.max(1) {
            return None;
        }
        let (full_width, full_height) = (backend.width() as u32, backend.height() as u32);
        let (width, height) = ((full_width >> level).max(1), (full_height >> level).max(1));
        // As Vello's atlas takes them
        if origin != skia_safe::gpu::SurfaceOrigin::TopLeft
            || info.format != windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM
            || info.sample_count > 1
            || width.max(height) > 8192
        {
            return None;
        }
        let texture = wrap_picture(&self.device, info.resource.clone(), (full_width, full_height), info.level_count.max(1));
        let data = picture_data(width, height);
        let base = wgpu::TexelCopyTextureInfoBase { texture: texture.clone(), mip_level: level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All };
        self.renderer.override_image(&data, Some(base));
        self.pictures.insert(at, Held { data: data.clone(), texture, from: (level, (0, 0)), kept: Whose::Alone(backend, info.resource), id });
        Some(data)
    }

    /// The sheet `cell` is in. It's always in the common state, from which
    /// copies take it, so there's nothing for `ready` to do
    fn sheet(&mut self, cell: &super::sheets::Cell) -> wgpu::Texture {
        let device = &self.device;
        let sheet = self.sheets.entry(cell.texture.as_raw() as usize).or_insert_with(|| {
            let desc = unsafe { cell.texture.GetDesc() };
            wrap_picture(device, cell.texture.clone(), (desc.Width as u32, desc.Height), 1)
        });
        sheet.clone()
    }

    /// Lets go of sheets no picture's in
    pub fn drop_sheets(&mut self) {
        if !self.sheets.is_empty() {
            let used: super::fast::HashSet<usize> = self.pictures.values().filter_map(|picture| matches!(&picture.kept, Whose::Cell(_)).then(|| picture.sheet())).collect();
            self.sheets.retain(|at, _| used.contains(at));
        }
    }

    /// Image `key` is in another texture, its pixels the same: what's drawn
    /// with it stays, and what's drawn next copies it from there
    pub fn moved(&mut self, key: &str, img: &Img) {
        let key = Name::from(key);
        if let Some(cell) = &img.cell {
            for level in 0..cell.levels {
                let at = (key.clone(), level);
                if self.pictures.get(&at).is_none_or(|held| held.id != img.id()) {
                    continue;
                }
                let texture = self.sheet(cell);
                let Some(held) = self.pictures.get_mut(&at) else { continue };
                let (x, y) = cell.level(level).0;
                let base = |origin| wgpu::TexelCopyTextureInfoBase { texture: texture.clone(), mip_level: 0, origin, aspect: wgpu::TextureAspect::All };
                self.renderer.override_image(&held.data, Some(base(wgpu::Origin3d { x, y, z: 0 })));
                for part in self.parts.get(&at).into_iter().flatten().filter(|part| part.whole == held.data.data.id()) {
                    self.renderer.override_image(&part.data, Some(base(wgpu::Origin3d { x: x + part.rect[0], y: y + part.rect[1], z: 0 })));
                }
                (held.from, held.kept) = ((0, (x, y)), Whose::Cell(cell.clone()));
                let_go_aside(std::mem::replace(&mut held.texture, texture), 0);
            }
            return;
        }
        let Some((backend, _)) = skia_safe::gpu::images::get_backend_texture_from_image(&img.image, false) else { return };
        let Some(info) = backend.d3d_texture_resource_info() else { return };
        let levels = info.level_count.max(1);
        let mut wrapped = None;
        for level in 0..levels {
            let at = (key.clone(), level);
            let Some(held) = self.pictures.get_mut(&at).filter(|held| held.id == img.id()) else { continue };
            let texture = wrapped.get_or_insert_with(|| wrap_picture(&self.device, info.resource.clone(), (backend.width() as u32, backend.height() as u32), levels)).clone();
            let base = |origin| wgpu::TexelCopyTextureInfoBase { texture: texture.clone(), mip_level: level, origin, aspect: wgpu::TextureAspect::All };
            self.renderer.override_image(&held.data, Some(base(wgpu::Origin3d::ZERO)));
            for part in self.parts.get(&at).into_iter().flatten().filter(|part| part.whole == held.data.data.id()) {
                self.renderer.override_image(&part.data, Some(base(wgpu::Origin3d { x: part.rect[0], y: part.rect[1], z: 0 })));
            }
            held.kept = Whose::Alone(backend.clone(), info.resource.clone());
            let_go_aside(std::mem::replace(&mut held.texture, texture), 0);
        }
    }

    /// Texels `rect` (left, top, width, height) of picture `whole`, image
    /// `key`'s at `level`, or a part kept that holds them, not much bigger,
    /// for Vello's atlas to take alone, and where that part is. Kept while
    /// views draw it, so views drawn again, or zoomed in, copy it once
    pub fn part(&mut self, key: &Name, level: u32, whole: &ImageData, rect: [u32; 4]) -> Option<(ImageData, [u32; 4])> {
        let held = self.pictures.get(&(key.clone(), level)).filter(|held| held.data.data.id() == whole.data.id())?;
        let views = self.views;
        let parts = self.parts.entry((key.clone(), level)).or_default();
        let area = |r: &[u32; 4]| r[2] as u64 * r[3] as u64;
        let holds = |r: &[u32; 4]| r[0] <= rect[0] && r[1] <= rect[1] && r[0] + r[2] >= rect[0] + rect[2] && r[1] + r[3] >= rect[1] + rect[3];
        if let Some(part) = parts.iter_mut().filter(|part| part.whole == whole.data.id() && holds(&part.rect) && area(&part.rect) <= area(&rect) * PART_SLACK).min_by_key(|part| area(&part.rect)) {
            part.view = views;
            return Some((part.data.clone(), part.rect));
        }
        let data = ImageData { data: peniko::Blob::new(Arc::new([0u8; 0])), format: whole.format, alpha_type: whole.alpha_type, width: rect[2], height: rect[3] };
        let base = wgpu::TexelCopyTextureInfoBase { texture: held.texture.clone(), mip_level: held.from.0, origin: wgpu::Origin3d { x: held.from.1 .0 + rect[0], y: held.from.1 .1 + rect[1], z: 0 }, aspect: wgpu::TextureAspect::All };
        self.renderer.override_image(&data, Some(base));
        parts.push(Part { data: data.clone(), rect, whole: whole.data.id(), view: views });
        Some((data, rect))
    }

    /// Pattern's tile `image` as Vello's, the same each time while views
    /// draw it, so it's in the atlas once
    fn pattern(&mut self, image: skia_safe::Image) -> ImageData {
        let views = self.views;
        let (data, view) = self.patterns.entry(image.unique_id()).or_insert_with(|| {
            let (width, height) = (image.width() as u32, image.height() as u32);
            let data = peniko::Blob::new(Arc::new(Texels(image)));
            (ImageData { data, format: peniko::ImageFormat::Rgba8, alpha_type: peniko::ImageAlphaType::AlphaPremultiplied, width, height }, views)
        });
        *view = views;
        data.clone()
    }

    /// Pixels pictures `keys` take in Vello's atlas, with its pages
    pub fn atlas_area(&self, keys: &[(Name, u32)], pages: usize) -> u64 {
        let pictures: u64 = keys.iter().filter_map(|key| self.pictures.get(key)).map(|picture| (picture.data.width as u64 + 2) * (picture.data.height as u64 + 2)).sum();
        let pages: u64 = self.pages.iter().take(pages).map(|page| page.target.tex.width as u64 * page.target.tex.height as u64).sum();
        pictures + pages
    }

    /// And the memory kept to pack the next view's scene into, and pictures
    /// of images let go of since the last view was drawn, as when nothing's
    /// drawn for long
    pub fn release(&mut self, images: &HashMap<String, Img>) {
        self.drop_pictures(images);
        self.barriers.tidy();
        self.trim();
        self.renderer.free_spare();
    }

    /// Gives back the GPU memory kept for drawing the next view, as when
    /// nothing's drawn for a while: the next view takes a few milliseconds
    /// more, to make it again
    pub fn trim(&mut self) {
        let _span = super::span::span("vello trim");
        self.pieces.clear();
        self.pieces_drawn.clear();
        self.patterns.clear();
        self.piece_bytes = 0;
        for part in self.parts.drain().flat_map(|(_, parts)| parts) {
            self.renderer.override_image(&part.data, None);
        }
        let renderer = super::span::span("vello renderer trim");
        self.renderer.trim();
        drop(renderer);
        self.out = None;
        self.drop_kept();
        self.pages.clear();
        self.blurred.clear();
        self.blurred_keys.clear();
        if let Some(blurrer) = &mut self.blurrer {
            blurrer.work = None;
            blurrer.filtered = None;
        }
        self.spare = vello::Scene::new();
        let _waiting = super::span::span("vello trim wait");
        let _ = self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None });
        // Dev tools: what's left
        if let Some(report) = super::switched!("LIGMA_NATIVE_VELLO_MEMORY").then(|| self.device.generate_allocator_report()).flatten() {
            let names: Vec<String> = report.allocations.iter().map(|allocation| format!("{} {}MB", allocation.name, allocation.size >> 20)).collect();
            super::render::trace(|| format!("vello trimmed to {}/{}MB in {} blocks: {names:?}", report.total_allocated_bytes >> 20, report.total_reserved_bytes >> 20, report.blocks.len()));
        }
    }

    /// Whether the piece at `key`, drawn in this view, was in one lately
    fn drawn_again(&mut self, key: &PieceKey) -> bool {
        self.pieces_drawn.insert(key.clone(), self.views).is_some_and(|last| last < self.views)
    }

    fn keep_piece(&mut self, key: PieceKey, piece: Piece) {
        self.piece_bytes += piece_bytes(&piece);
        if let Some(old) = self.pieces.insert(key, piece) {
            self.piece_bytes -= piece_bytes(&old);
        }
    }

    /// A view begins: pieces no view's had for a while go, and the longest
    /// unused past what's kept
    fn begin_view(&mut self) {
        let _span = super::span::span("vello begin view");
        self.views += 1;
        let views = self.views;
        let renderer = &mut self.renderer;
        self.patterns.retain(|_, (_, view)| *view + PATTERN_VIEWS >= views);
        self.parts.retain(|_, parts| {
            parts.retain(|part| {
                let kept = part.view + PART_VIEWS >= views;
                if let Some(gone) = (!kept).then(|| renderer.override_image(&part.data, None)).flatten() {
                    let_go_aside(gone.texture, 0);
                }
                kept
            });
            !parts.is_empty()
        });
        self.pieces.retain(|_, piece| piece.view + PIECE_VIEWS >= views);
        self.pieces_drawn.retain(|_, last| *last + PIECE_VIEWS >= views);
        self.piece_bytes = self.pieces.values().map(piece_bytes).sum();
        if self.piece_bytes > PIECES_KEPT {
            let mut by_age: Vec<(u64, PieceKey)> = self.pieces.iter().map(|(key, piece)| (piece.view, key.clone())).collect();
            by_age.sort_unstable_by_key(|(view, _)| *view);
            for (_, key) in by_age {
                if self.piece_bytes <= PIECES_KEPT {
                    break;
                }
                if let Some(gone) = self.pieces.remove(&key) {
                    self.piece_bytes -= piece_bytes(&gone);
                }
            }
        }
    }

    /// Lets go of pictures of images Skia no longer has as they were, of
    /// which `gone` bytes went since the last time. Whether it did
    pub fn keep_pictures(&mut self, images: &HashMap<String, Img>, gone: usize) -> bool {
        // A few times a second, as looking over them all took a millisecond
        // of each tile with many images. Those of images gone meanwhile are
        // held till then, unless they take as much as `GONE_MOST`
        if gone < GONE_MOST && self.kept_pictures.elapsed() < std::time::Duration::from_millis(250) {
            return false;
        }
        self.drop_pictures(images);
        true
    }

    /// Frees what's been let go of that the GPU's done with
    pub fn collect(&mut self) {
        let _ = self.device.poll(wgpu::PollType::Poll);
        self.barriers.tidy();
    }

    /// How many each of its long-lived maps and lists has
    #[cfg(test)]
    pub fn sizes(&self) -> [(&'static str, usize); 8] {
        [
            ("vello pages", self.pages.len()),
            ("vello pieces", self.pieces.len()),
            ("vello pieces drawn", self.pieces_drawn.len()),
            ("vello pictures", self.pictures.len()),
            ("vello parts", self.parts.values().map(Vec::len).sum()),
            ("vello patterns", self.patterns.len()),
            ("vello blurred", self.blurred.len()),
            ("vello blurred keys", self.blurred_keys.len()),
        ]
    }

    /// Bytes of images Skia no longer has as they were, held by pictures
    #[cfg(test)]
    pub fn pictures_gone(&self, images: &HashMap<String, Img>) -> usize {
        let gone: HashMap<u32, usize> = self
            .pictures
            .iter()
            .filter(|((key, _), picture)| images.get(&**key).is_none_or(|img| img.id() != picture.id))
            .map(|(_, picture)| (picture.id, picture.whole()))
            .collect();
        gone.values().sum()
    }

    fn drop_pictures(&mut self, images: &HashMap<String, Img>) {
        self.kept_pictures = std::time::Instant::now();
        let gone: Vec<(Name, u32)> =
            self.pictures.iter().filter(|((key, _), picture)| images.get(&**key).is_none_or(|img| img.id() != picture.id)).map(|(key, _)| key.clone()).collect();
        let mut counted = crate::native_renderer::fast::HashSet::default();
        for key in gone {
            if let Some(picture) = self.pictures.remove(&key) {
                self.renderer.override_image(&picture.data, None);
                let bytes = if counted.insert(picture.id) { picture.kept.bytes() } else { 0 };
                let_go_aside(picture.texture, bytes);
            }
        }
        self.drop_sheets();
    }

    /// Puts the textures of pictures `keys` in the copy source state on
    /// Skia's queue, where Vello's copies take them, and has Skia know
    fn ready(&mut self, skia_queue: &ID3D12CommandQueue, keys: &[(Name, u32)], value: u64) -> Result<(), String> {
        let _span = super::span::span("vello ready");
        use windows::Win32::Graphics::Direct3D12::*;
        let (mut barriers, mut held) = (Vec::new(), Vec::new());
        for key in keys {
            let Some(picture) = self.pictures.get_mut(key) else { continue };
            let Whose::Alone(backend, resource) = &mut picture.kept else { continue };
            let Some(info) = backend.d3d_texture_resource_info() else { continue };
            if info.resource_state != D3D12_RESOURCE_STATE_COPY_SOURCE {
                barriers.push(unsafe { super::committed::transition(resource, info.resource_state, D3D12_RESOURCE_STATE_COPY_SOURCE) });
                backend.set_d3d_resource_state(D3D12_RESOURCE_STATE_COPY_SOURCE.0);
                held.push(resource.clone());
            }
        }
        if barriers.is_empty() {
            return Ok(());
        }
        let done = unsafe { self.atlas_drawn.skia.GetCompletedValue() };
        let allocator = match self.barriers.allocators.iter_mut().find(|(_, sent)| *sent <= done) {
            Some((allocator, sent)) => {
                unsafe { allocator.Reset() }.map_err(|error| format!("allocator: {error}"))?;
                *sent = value;
                allocator.clone()
            }
            None => {
                let allocator: ID3D12CommandAllocator = unsafe { self.skia.0.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }.map_err(|error| format!("allocator: {error}"))?;
                self.barriers.allocators.push((allocator.clone(), value));
                allocator
            }
        };
        let list = match &self.barriers.list {
            Some(list) => {
                unsafe { list.Reset(&allocator, None) }.map_err(|error| format!("list: {error}"))?;
                list.clone()
            }
            None => {
                let list: ID3D12GraphicsCommandList = unsafe { self.skia.0.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None) }.map_err(|error| format!("list: {error}"))?;
                self.barriers.list = Some(list.clone());
                list
            }
        };
        unsafe {
            list.ResourceBarrier(&barriers);
            list.Close().map_err(|error| format!("list: {error}"))?;
            skia_queue.ExecuteCommandLists(&[Some(list.cast::<ID3D12CommandList>().map_err(|error| error.to_string())?)]);
        }
        // The barriers hold no references of their own
        for barrier in barriers {
            let transition = std::mem::ManuallyDrop::into_inner(unsafe { barrier.Anonymous.Transition });
            std::mem::forget(transition.pResource);
        }
        self.barriers.held.push((value, held));
        Ok(())
    }

    /// What Vello takes of `img`'s texture, where it can draw it: its
    /// mipmap levels and size
    pub fn drawable(img: &Img) -> Option<Drawable> {
        if let Some(cell) = &img.cell {
            return Some(Drawable { levels: cell.levels, width: cell.size.0, height: cell.size.1 });
        }
        let (backend, origin) = skia_safe::gpu::images::get_backend_texture_from_image(&img.image, false)?;
        let info = backend.d3d_texture_resource_info()?;
        if origin != skia_safe::gpu::SurfaceOrigin::TopLeft || info.format != windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM || info.sample_count > 1 {
            return None;
        }
        Some(Drawable { levels: info.level_count.max(1), width: backend.width() as u32, height: backend.height() as u32 })
    }
}

/// The tree's paths as Vello takes them, made once, shared by the threads
/// encoding units. The tree's are held weakly, which still keeps their
/// addresses from being used again
#[derive(Default)]
pub struct Paths(std::sync::Mutex<HashMap<usize, (std::sync::Weak<rt::Path>, Arc<Outline>)>>);

impl Paths {
    /// Vello's copy of `path`
    pub fn path(&self, path: &Arc<rt::Path>) -> Arc<Outline> {
        let key = Arc::as_ptr(path) as usize;
        if let Some((_, made)) = self.0.lock().unwrap().get(&key) {
            return made.clone();
        }
        let made = Arc::new(Outline::of(path.outline.clone()));
        self.0.lock().unwrap().insert(key, (Arc::downgrade(path), made.clone()));
        made
    }

    /// Lets go of what they were simplified by, worked out again in a
    /// fraction of what drawing them takes
    pub fn rest(&self) {
        self.0.lock().unwrap().values().for_each(|(_, outline)| *outline.contours.lock().unwrap() = None);
    }

    /// Dev tools: the copies and what they take, and the same of the
    /// simplified paths
    pub fn bytes(&self) -> ((usize, usize), (usize, usize)) {
        let paths = self.0.lock().unwrap();
        let copies = (paths.len(), paths.values().map(|(_, outline)| outline.bytes()).sum());
        drop(paths);
        let mut simple = (0, 0);
        for shard in SIMPLE.iter() {
            for (_, made, _) in shard.lock().unwrap().values() {
                simple.0 += 1;
                simple.1 += made.as_ref().map_or(0, |made| std::mem::size_of_val(made.0.own()));
            }
        }
        (copies, simple)
    }

    /// Lets go of copies of paths the tree no longer has, and what was
    /// simplified of them, every few seconds
    pub fn prune(&self) {
        // A few times a second, as looking over them all took a millisecond
        // or more of each tile
        static SWEPT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
        let mut swept = SWEPT.lock().unwrap();
        if swept.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(250)) {
            return;
        }
        *swept = Some(std::time::Instant::now());
        self.0.lock().unwrap().retain(|_, (path, _)| path.strong_count() > 0);
        static PRUNED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
        let mut pruned = PRUNED.lock().unwrap();
        if pruned.is_none_or(|at| at.elapsed() > std::time::Duration::from_secs(2)) {
            *pruned = Some(std::time::Instant::now());
            prune_simple();
        }
    }
}

/// An image's texture as Vello can take it (see `Vello::drawable`)
#[derive(Clone, Copy)]
pub struct Drawable {
    levels: u32,
    width: u32,
    height: u32,
}

/// Skia's `path` as Vello's
pub fn bez(path: &Path) -> BezPath {
    // Sized to the path, as grown a verb at a time up to a quarter of the
    // path cache's memory went unused
    let mut out = Vec::with_capacity(path.count_verbs());
    elements(path, |element| out.push(element));
    out.shrink_to_fit();
    BezPath::from_vec(out)
}

/// Skia's `path` as Vello reads it where it is, for what it's only drawn once
fn read(path: &Path) -> Outline {
    Outline::of(rt::Outline::new(path.clone()))
}

/// The parts of Skia's `path` as Vello takes them, its conics as quads
fn elements(path: &Path, mut f: impl FnMut(kurbo::PathEl)) {
    use kurbo::PathEl;
    let p = |point: Point| kurbo::Point::new(point.x as f64, point.y as f64);
    let mut quads = [Point::default(); 9];
    for rec in path.iter() {
        let points = rec.points();
        match rec.verb() {
            PathVerb::Move => f(PathEl::MoveTo(p(points[0]))),
            PathVerb::Line => f(PathEl::LineTo(p(points[1]))),
            PathVerb::Quad => f(PathEl::QuadTo(p(points[1]), p(points[2]))),
            PathVerb::Conic => match Path::convert_conic_to_quads(points[0], points[1], points[2], rec.conic_weight(), &mut quads, 2) {
                Some(count) => {
                    for quad in 0..count {
                        f(PathEl::QuadTo(p(quads[1 + quad * 2]), p(quads[2 + quad * 2])));
                    }
                }
                None => f(PathEl::LineTo(p(points[2]))),
            },
            PathVerb::Cubic => f(PathEl::CurveTo(p(points[1]), p(points[2]), p(points[3]))),
            PathVerb::Close => f(PathEl::ClosePath),
        }
    }
}

/// A path as Vello takes it, read straight from Skia's, the same parts as
/// `bez` makes
pub struct Outline {
    path: rt::Outline,
    /// Its parts, where Skia's has conics, which are quads here
    quads: Option<(Box<[PathVerb]>, Box<[Point]>)>,
    /// Its contours, from when `simplified` goes by them till at rest
    contours: std::sync::Mutex<Option<Arc<[Contour]>>>,
}

impl Outline {
    pub fn of(path: rt::Outline) -> Self {
        use kurbo::PathEl;
        if path.conic_weights().is_empty() {
            return Self { path, quads: None, contours: Default::default() };
        }
        let (mut verbs, mut points) = (Vec::new(), Vec::new());
        // Back from the f64s made of the f32s, as they were
        let mut put = |at: kurbo::Point| points.push(Point::new(at.x as f32, at.y as f32));
        elements(&path, |element| {
            verbs.push(match element {
                PathEl::MoveTo(p) => {
                    put(p);
                    PathVerb::Move
                }
                PathEl::LineTo(p) => {
                    put(p);
                    PathVerb::Line
                }
                PathEl::QuadTo(c, p) => {
                    put(c);
                    put(p);
                    PathVerb::Quad
                }
                PathEl::CurveTo(c1, c2, p) => {
                    put(c1);
                    put(c2);
                    put(p);
                    PathVerb::Cubic
                }
                PathEl::ClosePath => PathVerb::Close,
            })
        });
        Self { path, quads: Some((verbs.into(), points.into())), contours: Default::default() }
    }

    fn parts(&self) -> (&[PathVerb], &[Point]) {
        match &self.quads {
            Some((verbs, points)) => (verbs, points),
            None => (self.path.verbs(), self.path.points()),
        }
    }

    /// How many parts it has, as `bez`'s elements
    pub fn len(&self) -> usize {
        self.parts().0.len()
    }

    /// Dev tools: what it takes besides Skia's
    pub fn bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.quads.as_ref().map_or(0, |(verbs, points)| std::mem::size_of_val(&**verbs) + std::mem::size_of_val(&**points)) + self.contours.lock().unwrap().as_ref().map_or(0, |contours| std::mem::size_of_val(&**contours))
    }
}

pub struct OutlineElements<'a> {
    verbs: std::slice::Iter<'a, PathVerb>,
    points: &'a [Point],
}

impl Iterator for OutlineElements<'_> {
    type Item = kurbo::PathEl;

    fn next(&mut self) -> Option<kurbo::PathEl> {
        use kurbo::PathEl;
        let p = |at: Point| kurbo::Point::new(at.x as f64, at.y as f64);
        let points = self.points;
        let (element, used) = match *self.verbs.next()? {
            PathVerb::Move => (PathEl::MoveTo(p(points[0])), 1),
            PathVerb::Line => (PathEl::LineTo(p(points[0])), 1),
            PathVerb::Quad => (PathEl::QuadTo(p(points[0]), p(points[1])), 2),
            PathVerb::Cubic => (PathEl::CurveTo(p(points[0]), p(points[1]), p(points[2])), 3),
            PathVerb::Close => (PathEl::ClosePath, 0),
            PathVerb::Conic => unreachable!("made quads"),
        };
        self.points = &points[used..];
        Some(element)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.verbs.size_hint()
    }
}

impl kurbo::Shape for Outline {
    type PathElementsIter<'iter> = OutlineElements<'iter>;

    fn path_elements(&self, _tolerance: f64) -> OutlineElements<'_> {
        let (verbs, points) = self.parts();
        OutlineElements { verbs: verbs.iter(), points }
    }

    fn area(&self) -> f64 {
        kurbo::segments(self.path_elements(0.1)).map(|segment| kurbo::ParamCurveArea::signed_area(&segment)).sum()
    }

    fn perimeter(&self, accuracy: f64) -> f64 {
        kurbo::segments(self.path_elements(0.1)).map(|segment| kurbo::ParamCurveArclen::arclen(&segment, accuracy)).sum()
    }

    fn winding(&self, point: kurbo::Point) -> i32 {
        self.to_path(0.1).winding(point)
    }

    fn bounding_box(&self) -> kurbo::Rect {
        kurbo::segments(self.path_elements(0.1)).map(|segment| kurbo::ParamCurveExtrema::bounding_box(&segment)).reduce(|all, one| all.union(one)).unwrap_or_default()
    }
}

/// Clips what's drawn in `scene` from now on, till its layer's popped, to
/// `outline` placed by `transform` in the scene's space
pub fn push_clip(scene: &mut vello::Scene, outline: &Path, transform: Affine) {
    count_layer();
    scene.push_clip_layer(fill_of(outline), transform, &read(outline));
}

pub fn affine(m: &Matrix) -> Affine {
    Affine::new([m.scale_x() as f64, m.skew_y() as f64, m.skew_x() as f64, m.scale_y() as f64, m.translate_x() as f64, m.translate_y() as f64])
}

fn fill_of(path: &Path) -> Fill {
    match path.fill_type() {
        PathFillType::EvenOdd | PathFillType::InverseEvenOdd => Fill::EvenOdd,
        _ => Fill::NonZero,
    }
}

fn color(c: Color4f) -> AlphaColor<Srgb> {
    AlphaColor::new([c.r, c.g, c.b, c.a])
}

/// How many pixels past what a mask keeps of it a color under it goes. Ending
/// in the 4 pixels a thread of fine.wgsl draws, or in the next few, it'd have
/// those kept in parts, for which there's room in only so many layers
const PAST_MASK: f64 = 6.0;

/// In place of what's under it, where the layer's shape is. Ligma's Vello
/// shaders take the shape alone for this, where Vello's leave what's just
/// outside it clear too
const REPLACE: BlendMode = BlendMode { mix: Mix::Normal, compose: Compose::Copy };

/// The same, for a layer that starts as a copy of what's under it
pub(super) const REPLACE_COPY: BlendMode = BlendMode { mix: Mix::Normal, compose: Compose::Dest };

/// A mask over a layer that started as a copy of what's under it: the copy as
/// it was where the mask isn't, for `REPLACE_COPY` to put in place. Ligma's
/// Vello shaders take this compose mode, otherwise unused, for that
pub(super) const KEEP_COPY: BlendMode = BlendMode { mix: Mix::Normal, compose: Compose::SrcOut };

/// Whether a layer put down by `mode` starts as a copy of what's under it
fn copies(mode: BlendMode) -> bool {
    mode == REPLACE_COPY
}

/// `mode` as Vello's, where Ligma's shaders take Figma's soft light for the
/// W3C's, and compose modes otherwise unused for its linear burn and dodge
fn mix(mode: Option<rt::BlendMode>) -> Option<BlendMode> {
    use rt::BlendMode::*;
    let mix = match mode {
        Option::None | Some(None) | Some(PassThrough) | Some(Normal) | Some(Unknown(_)) => return Option::None,
        Some(LinearBurn) => return Some(BlendMode { mix: Mix::Normal, compose: Compose::Xor }),
        Some(LinearDodge) => return Some(BlendMode { mix: Mix::Normal, compose: Compose::DestAtop }),
        Some(SoftLight) => Mix::SoftLight,
        Some(Darken) => Mix::Darken,
        Some(Multiply) => Mix::Multiply,
        Some(ColorBurn) => Mix::ColorBurn,
        Some(Lighten) => Mix::Lighten,
        Some(Screen) => Mix::Screen,
        Some(ColorDodge) => Mix::ColorDodge,
        Some(Overlay) => Mix::Overlay,
        Some(HardLight) => Mix::HardLight,
        Some(Difference) => Mix::Difference,
        Some(Exclusion) => Mix::Exclusion,
        Some(Hue) => Mix::Hue,
        Some(Saturation) => Mix::Saturation,
        Some(Color) => Mix::Color,
        Some(Luminosity) => Mix::Luminosity,
    };
    Some(BlendMode::new(mix, Compose::SrcOver))
}

/// What Skia draws of what's in perspective
const PERSPECTIVE: &str = "3D";

/// How far in what's in perspective is drawn on a surface of its own at most,
/// then copied to its place in the atlas. Where on it a pixel is rounds where in
/// the layer that pixel is, and so which texels of a photo it takes and what's
/// seen at the edge of glass, so it's in the same place each time, whatever
/// else is drawn along with it and however much of it
const ASIDE: i32 = 512;

/// How far across the first of what Skia draws is put on each page
#[cfg(test)]
pub static SHELF_FROM: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// Places rectangles on a page of the atlas in rows
struct Shelf {
    width: i32,
    height: i32,
    x: i32,
    y: i32,
    row: i32,
}

impl Shelf {
    fn place(&mut self, width: i32, height: i32) -> Option<(i32, i32)> {
        if width > self.width || height > self.height {
            return None;
        }
        if self.x + width > self.width {
            self.x = 0;
            self.y += self.row;
            self.row = 0;
        }
        if self.y + height > self.height {
            return None;
        }
        let at = (self.x, self.y);
        self.x += width + 1;
        self.row = self.row.max(height + 1);
        Some(at)
    }
}

/// `images`, a drawer's, as `Asked` has them
fn named(images: &mut Vec<(String, f64)>) -> Vec<(Name, f64)> {
    std::mem::take(images).into_iter().map(|(key, width)| (key.into(), width)).collect()
}

/// What drawing a unit asked about images, as a drawer's lists
#[derive(Default, Clone)]
pub struct Asked {
    pub missing: Vec<(Name, f64)>,
    pub sharper: Vec<(Name, f64)>,
    pub used: Vec<(Name, f64)>,
    /// Images that would be drawn otherwise if they came any bigger: with
    /// under 2 texels a pixel, short of the mipmap level drawn then
    pub finer: Vec<Name>,
    /// Where images are drawn, in units, for those nearest the middle of
    /// the view to be had first, and those out of it to be let go
    pub places: Vec<(Name, Rect)>,
    /// Those yet to come that Skia draws, which doesn't say where
    pub anywhere: Vec<Name>,
}

/// A unit encoded once for every zoom from `2^level` up to twice that,
/// placed in a view by `Fragment::at`
pub struct Fragment {
    pub scene: vello::Scene,
    pub level: i32,
    /// The unit's corner, in units, which the scene's origin is
    pub origin: (f32, f32),
    pub asked: Arc<Asked>,
    pub counts: Counts,
    /// Image fills' textures it draws, by key, mipmap level and Vello's id
    /// for them
    pub pictures: Vec<(Name, u32, u64)>,
    /// Its blurs, which each view draws and puts in place
    pub effects: Vec<Effect>,
    /// The clips it's drawn in that cut what it draws, by where they are
    /// in its unit's, which aren't in it: the view clips it, and those
    /// beside it in the same clips, as one, as the unit they'd be of would
    pub cuts: Vec<usize>,
    /// Whether its unit blends, so the clips it's in that cut it are drawn
    /// in it, softly, not by the view
    pub soft: bool,
    /// Where it's all in one layer, or blurred, what it draws but for by how
    /// much (see `Tree::worn`), and for a layer, where its opacity is in the
    /// scene's draw data
    pub worn: Option<(u64, Option<usize>)>,
    /// Bytes of path data it takes, where it has a progressive blur, whose
    /// steps are for its level's zoom and show at another's
    pub stepped: Option<usize>,
}

/// Bytes of path data of `scene` and of all that's in its `effects`
fn paths_of(scene: &vello::Scene, effects: &[Effect]) -> usize {
    let within = effects.iter().map(|effect| if let Kind::Blur { source, effects, .. } = &effect.kind { paths_of(source, effects) } else { 0 });
    scene.encoding().path_data.len() * 4 + within.sum::<usize>()
}

/// An opacity from which what's in a layer is drawn without one
const OPAQUE: f32 = 0.999;

impl Fragment {
    /// Makes it as opaque, or blurred as far, as `worn` says, over `bounds`
    /// of that node's, which its unit's encoded again for otherwise. False
    /// where that would draw it in another way
    pub fn wear(&mut self, worn: &tree::Worn, bounds: Option<Rect>) -> bool {
        match (&worn.by, self.worn) {
            (tree::Wear::Opacity(opacity), Some((_, Some(at)))) if *opacity > 0.0 && *opacity < OPAQUE => {
                self.scene.encoding_mut().draw_data[at] = opacity.to_bits();
                true
            }
            (tree::Wear::Blur(radius), Some((_, None))) => {
                let scale = 2f32.powi(self.level);
                let mut m = Matrix::scale((scale, scale));
                m.pre_translate((-self.origin.0, -self.origin.1));
                m.pre_concat(&worn.at);
                let blur = draw::tent_sigma(radius.max(0.0) as f64);
                let ([Effect { kind: Kind::Blur { sigma, clamp: None, turn, area, from, filter: Filter::Blur, .. }, bounds: shown, square, .. }], Some(bounds)) = (&mut self.effects[..], bounds) else { return false };
                let transforms = &mut self.scene.encoding_mut().transforms;
                if !(blur > 0.0 && blur.is_finite()) || *square >= transforms.len() {
                    return false;
                }
                // As `Encoder::blur_of` has them
                let (turned, sx, sy, _) = blur_frame(&m);
                let mapped = |by: &Matrix| {
                    let rect = by.map_rect(bounds).0;
                    kurbo::Rect::new(rect.left as f64, rect.top as f64, rect.right as f64, rect.bottom as f64)
                };
                (*turn, *sigma) = (turned, ((blur * sx) as f64, (blur * sy) as f64));
                (*area, *shown) = (mapped(&Matrix::concat(&to_matrix(turned.inverse()), &m)), mapped(&m));
                *from = area.origin();
                transforms[*square] = Transform::from_kurbo(&Affine::new([shown.width(), 0.0, 0.0, shown.height(), shown.x0, shown.y0]));
                true
            }
            _ => false,
        }
    }

    /// What places it in a view at `px` whose corner is at (`left`, `top`)
    /// in device pixels
    pub fn at(&self, px: f32, left: f64, top: f64) -> Affine {
        let ratio = px as f64 / 2f64.powi(self.level);
        Affine::translate((self.origin.0 as f64 * px as f64 - left, self.origin.1 as f64 * px as f64 - top)) * Affine::scale(ratio)
    }

    /// Whether views can still draw all of it from `tree`. What's sent again
    /// as it was, under new ids, draws the same, but what's drawn for each
    /// view would be of nodes that are gone
    pub fn there(&self, tree: &Tree) -> bool {
        self.effects.iter().all(|effect| effect.there(tree))
    }

    /// Whether leaving it out moves nothing others in a view draw from, as a
    /// blur's place among theirs
    pub fn placed_apart(&self) -> bool {
        self.effects.iter().all(|effect| matches!(effect.kind, Kind::Image { .. }))
    }
}

/// Whether node `id` is one paint drawn once, solid or any gradient but a
/// diamond, that doesn't blend, whose brush takes an opacity as a layer over
/// it would
fn fades(tree: &Tree, id: u32) -> bool {
    fn one(paints: &[Arc<rt::Paint>]) -> bool {
        matches!(paints, [paint] if matches!(paint.kind.unwrap_or(PaintType::Solid), PaintType::Solid | PaintType::GradientLinear | PaintType::GradientRadial | PaintType::GradientAngular) && !tree::blends(paint.blend_mode))
    }
    tree::alone(tree, id).is_some_and(|node| match node.op {
        Op::Fill => node.geometry.as_ref().is_some_and(|g| g.path.is_some() && one(&g.paints)),
        Op::FillGlyphs => node.ext().painted_glyph_geometry.as_ref().is_some_and(|g| one(&g.paints)),
        Op::FillStroke if node.ext().instance_transforms.is_empty() => {
            let mut painted = node.fill_geometries.iter().chain(&node.stroke_geometries).filter(|g| g.path.is_some() && !g.paints.is_empty());
            match (painted.next(), painted.next()) {
                (Some(g), None) => one(&g.paints),
                _ => false,
            }
        }
        _ => false,
    })
}

/// What a node covers, as paths in device pixels
enum Cover {
    /// Where any of them is
    Any(Vec<Path>),
    /// Where all of them are, each a path or where it isn't
    All(Vec<(Path, bool)>),
}

/// Where `shape` isn't, inside `device`, as one path: `device` and
/// `shape` filled even-odd, where `shape`'s filled even-odd or is one
/// convex contour, so covers nothing twice. Skia's simplifying it to that
/// otherwise moves its edges
fn outside(shape: &Path, device: IRect) -> Option<Path> {
    let simple = shape.fill_type() == PathFillType::EvenOdd || (shape.is_convex() && shape.iter().filter(|v| v.verb() == skia_safe::PathVerb::Move).count() <= 1);
    if !simple {
        return None;
    }
    let mut out = skia_safe::PathBuilder::new();
    out.add_path(shape, None);
    out.add_rect(Rect::from(device), None, None);
    let mut out = out.detach();
    out.set_fill_type(PathFillType::EvenOdd);
    Some(out)
}

/// How far from a shape, in device pixels, the lines simplifying it are at
/// most, which shown twice as big in a fragment is what Vello flattens
/// curves to. Finer took text far out several times the lines, and looked
/// the same
const KEPT_TOLERANCE: f64 = 1.0 / 8.0;

/// The same for a brush's stamps, made of hundreds of specks, most of which
/// are far smaller than that
const STAMP_TOLERANCE: f64 = 1.0 / 64.0;

/// Parts of a shape past which `simplified` leaves it as it is
const SIMPLIFY_MOST: usize = 4096;
/// The same for a path simplified once for every place it's drawn, as a
/// text's is, whose thousands of glyph contours come to a few pixels far out
const SIMPLIFY_KEPT_MOST: usize = 1 << 17;

/// Of how an image is sampled, as encoded: Ligma's shaders smooth its texels
/// into each other, as Figma does those of patterns and what effects drew
const SMOOTHED: u32 = 1 << 17;
/// Of how a layer blends, as encoded: it covers all that's drawn in it, so
/// Ligma's shaders may blend an image that's all there is by itself, and
/// needn't work out where one that goes over what's under it as it is covers
pub(super) const COVERS: u32 = 1 << 17;
/// Points of one of its lines, flattened, past which it's left as it is
const SIMPLIFY_POINTS: usize = 16384;
/// Parts of a shape past which `simplified` goes by how thick each contour
/// of it is, rather than all of it
const THIN_MOST: usize = 64;

/// Times the tolerance a contour's across at most to be drawn as a box of
/// its area, of which more can't be told
const SPECK: f64 = 4.0;

/// A contour as it's gone around
struct Around {
    first: kurbo::Point,
    last: kurbo::Point,
    low: kurbo::Point,
    high: kurbo::Point,
    /// Twice its area by its control points, wound one way or the other,
    /// how far those are around, and twice its area exactly
    area: f64,
    around: f64,
    filled: f64,
}

impl Around {
    fn from(first: kurbo::Point) -> Self {
        Self { first, last: first, low: first, high: first, area: 0.0, around: 0.0, filled: 0.0 }
    }

    /// `controls` and what's after them, as a line, a quad or a cubic
    fn by<const N: usize>(&mut self, to: [kurbo::Point; N]) {
        // From where it starts, as the area's a small part of what it'd be
        // from far off
        let cross = |a: kurbo::Point, b: kurbo::Point| (a - self.first).cross(b - self.first);
        let mut from = self.last;
        for point in to {
            self.area += cross(from, point);
            self.around += (point - from).hypot();
            self.low = kurbo::Point::new(self.low.x.min(point.x), self.low.y.min(point.y));
            self.high = kurbo::Point::new(self.high.x.max(point.x), self.high.y.max(point.y));
            from = point;
        }
        self.filled += match to[..] {
            [p] => cross(self.last, p),
            [c, p] => (2.0 * (cross(self.last, c) + cross(c, p)) + cross(self.last, p)) / 3.0,
            [c1, c2, p] => (6.0 * (cross(self.last, c1) + cross(c2, p)) + 3.0 * (cross(self.last, c2) + cross(c1, c2) + cross(c1, p)) + cross(self.last, p)) / 10.0,
            _ => unreachable!("three at most"),
        };
        self.last = from;
    }

    fn add(&mut self, element: kurbo::PathEl) {
        match element {
            kurbo::PathEl::LineTo(p) => self.by([p]),
            kurbo::PathEl::QuadTo(c, p) => self.by([c, p]),
            kurbo::PathEl::CurveTo(c1, c2, p) => self.by([c1, c2, p]),
            kurbo::PathEl::MoveTo(_) | kurbo::PathEl::ClosePath => {}
        }
    }

    fn closed(&self) -> f64 {
        self.around + (self.first - self.last).hypot()
    }
}

/// What `simplified` goes by of a contour of an outline of many: the same
/// at every zoom but for its size, so worked out once
#[derive(Clone, Copy)]
struct Contour {
    /// Its middle, and how far it's across
    at: [f32; 2],
    size: [f32; 2],
    /// How much of `size` a box of its area is each way, below nothing where
    /// it's wound the other way
    part: f32,
    /// About how thick it is, from its area and how far it is around
    thick: f32,
    /// Where it ends among the outline's parts, and among their points
    end: (u32, u32),
}

impl Contour {
    fn of(around: &Around, end: (u32, u32)) -> Self {
        let (size, at) = (around.high - around.low, around.low.midpoint(around.high));
        let part = (around.filled.abs() / 2.0 / (size.x * size.y).max(1e-30)).min(1.0).sqrt().copysign(around.filled);
        Self { at: [at.x as f32, at.y as f32], size: [size.x as f32, size.y as f32], part: part as f32, thick: (around.area.abs() / around.closed().max(1e-30)) as f32, end }
    }

    /// Whether it's a speck drawn by `linear`, no further than `most` across
    fn speck(&self, linear: [f64; 4], most: f64) -> bool {
        let ([a, b, c, d], [w, h]) = (linear, self.size.map(f64::from));
        (a.abs() * w + c.abs() * h).max(b.abs() * w + d.abs() * h) <= most
    }

    /// About how thick it is drawn by `linear`: how much bigger it gets by how
    /// much further around
    fn thick(&self, [a, b, c, d]: [f64; 4]) -> f64 {
        let [w, h] = self.size.map(f64::from);
        self.thick as f64 * (a * d - b * c).abs() * (w + h) / (a.hypot(b) * w + c.hypot(d) * h).max(1e-30)
    }

    /// Its middle drawn by `transform`, and the halves of a box of its area,
    /// its way around, from there to its side and to its top
    fn boxed(&self, transform: Affine) -> (kurbo::Point, kurbo::Vec2, kurbo::Vec2) {
        let [a, b, c, d, ..] = transform.as_coeffs();
        let ([w, h], part) = (self.size.map(f64::from), self.part as f64 / 2.0);
        (transform * kurbo::Point::new(self.at[0] as f64, self.at[1] as f64), kurbo::Vec2::new(a, b) * (w * part.abs()), kurbo::Vec2::new(c, d) * (h * part))
    }
}

/// The contours of `elements`
fn contours(elements: impl Iterator<Item = kurbo::PathEl>) -> Vec<Contour> {
    let mut out = Vec::new();
    let mut on: Option<Around> = None;
    let mut end = (0, 0);
    for element in elements {
        if let kurbo::PathEl::MoveTo(p) = element {
            out.extend(on.replace(Around::from(p)).map(|around| Contour::of(&around, end)));
        }
        end.0 += 1;
        element_points(&element, |point| {
            end.1 += 1;
            on.get_or_insert_with(|| Around::from(point));
        });
        match element {
            kurbo::PathEl::ClosePath => out.extend(on.take().map(|around| Contour::of(&around, end))),
            _ => on.iter_mut().for_each(|around| around.add(element)),
        }
    }
    out.extend(on.map(|around| Contour::of(&around, end)));
    out
}

/// What `simplified` reads, a contour at a time
trait Parts {
    type Read<'a>: Iterator<Item = kurbo::PathEl>
    where
        Self: 'a;

    /// How many parts it has
    fn many(&self) -> usize;
    /// Those between two of its contours' ends
    fn read(&self, from: (u32, u32), to: u32) -> Self::Read<'_>;
    fn contours<R>(&self, with: impl FnOnce(&[Contour]) -> R) -> R;
}

impl Parts for [kurbo::PathEl] {
    type Read<'a> = std::iter::Copied<std::slice::Iter<'a, kurbo::PathEl>>;

    fn many(&self) -> usize {
        self.len()
    }

    fn read(&self, from: (u32, u32), to: u32) -> Self::Read<'_> {
        self[from.0 as usize..to as usize].iter().copied()
    }

    fn contours<R>(&self, with: impl FnOnce(&[Contour]) -> R) -> R {
        with(&contours(self.iter().copied()))
    }
}

impl Parts for Outline {
    type Read<'a> = OutlineElements<'a>;

    fn many(&self) -> usize {
        self.len()
    }

    fn read(&self, from: (u32, u32), to: u32) -> Self::Read<'_> {
        let (verbs, points) = self.parts();
        OutlineElements { verbs: verbs[from.0 as usize..to as usize].iter(), points: &points[from.1 as usize..] }
    }

    fn contours<R>(&self, with: impl FnOnce(&[Contour]) -> R) -> R {
        let kept = self.contours.lock().unwrap().clone();
        let kept = kept.unwrap_or_else(|| {
            let made: Arc<[Contour]> = contours(kurbo::Shape::path_elements(self, 0.1)).into();
            *self.contours.lock().unwrap() = Some(made.clone());
            made
        });
        with(&kept)
    }
}

/// How near its lines keep to a contour, half of it flattening and half
/// leaving points out: half the tolerance, but no more than an eighth of how
/// thick it is, as a line or a ring thinner than the tolerance would
/// otherwise be thinned to nothing in places, and shows broken where Figma's
/// is whole
fn nearness(tolerance: f64, thick: f64, around: f64) -> f64 {
    (tolerance / 2.0).min(thick / 8.0).max((tolerance / 16.0).min(around / 64.0))
}

/// `shape` drawn by `transform`, as lines no further than `tolerance` from
/// it, where it's small enough that's fewer than it has, with how many parts
/// it had. What's thinner than the tolerance, unless it's a `glyph`, keeps
/// its thickness
fn simplified<S: Parts + ?Sized>(shape: &S, transform: Affine, tolerance: f64, most: usize, glyph: bool) -> Option<(Lines, usize)> {
    let had = shape.many();
    // One of very many parts, as a traced or scanned vector is, takes far
    // longer to make fewer of than Vello takes to draw as it is
    if had == 0 || had > most {
        return None;
    }
    let whole = |low: kurbo::Point, high: kurbo::Point| (high.x - low.x).max(high.y - low.y) <= 64.0;
    MAKING.with_borrow_mut(|making| {
        making.start();
        if glyph || had <= THIN_MOST {
            let parts = || shape.read((0, 0), had as u32).map(|element| transform * element);
            // Its control points' bounds, which hold it, and about how thick
            // it is
            let (mut low, mut high) = (kurbo::Point::new(f64::MAX, f64::MAX), kurbo::Point::new(f64::MIN, f64::MIN));
            let (mut area, mut around) = (0.0, 0.0);
            if glyph {
                parts().for_each(|element| {
                    element_points(&element, |point| (low.x, low.y, high.x, high.y) = (low.x.min(point.x), low.y.min(point.y), high.x.max(point.x), high.y.max(point.y)));
                });
            } else {
                let mut on: Option<Around> = None;
                let mut ended = |on: Around| {
                    (area, around) = (area + on.area, around + on.closed());
                    (low.x, low.y, high.x, high.y) = (low.x.min(on.low.x), low.y.min(on.low.y), high.x.max(on.high.x), high.y.max(on.high.y));
                };
                for element in parts() {
                    if let kurbo::PathEl::MoveTo(p) = element {
                        on.replace(Around::from(p)).into_iter().for_each(&mut ended);
                    }
                    element_points(&element, |point| {
                        on.get_or_insert_with(|| Around::from(point));
                    });
                    match element {
                        kurbo::PathEl::ClosePath => on.take().into_iter().for_each(&mut ended),
                        _ => on.iter_mut().for_each(|on| on.add(element)),
                    }
                }
                on.into_iter().for_each(&mut ended);
            }
            // Text that small is thinned however thin it is, which is nearer
            // how faint Figma draws it far out
            let near = if glyph { tolerance / 2.0 } else { nearness(tolerance, f64::abs(area) / around.max(1e-12), around) };
            return (whole(low, high) && making.go(parts(), near, glyph)).then(|| (making.lines(), had));
        }
        // Of many parts, as grain, halftones and text made a vector are, each
        // contour goes by its own, as all of those smaller than the tolerance
        // would be gone
        shape.contours(|contours| {
            let [a, b, c, d, ..] = transform.as_coeffs();
            let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
            for contour in contours {
                for side in 0..2 {
                    low[side] = low[side].min(contour.at[side] - contour.size[side] / 2.0);
                    high[side] = high[side].max(contour.at[side] + contour.size[side] / 2.0);
                }
            }
            let [w, h] = [0, 1].map(|side| (high[side] - low[side]) as f64);
            if (a.abs() * w + c.abs() * h).max(b.abs() * w + d.abs() * h) > 64.0 {
                return None;
            }
            let mut from = (0, 0);
            for contour in contours {
                if contour.speck([a, b, c, d], tolerance * SPECK) {
                    if contour.part != 0.0 {
                        making.speck(contour.boxed(transform));
                    }
                } else {
                    let near = nearness(tolerance, contour.thick([a, b, c, d]), f64::MAX);
                    if !making.go(shape.read(from, contour.end.0).map(|element| transform * element), near, false) {
                        return None;
                    }
                }
                from = contour.end;
            }
            Some((making.lines(), had))
        })
    })
}

/// What `simplified` works in, kept for the next
#[derive(Default)]
struct Making {
    line: Vec<kurbo::Point>,
    keep: Vec<usize>,
    kept: Vec<bool>,
    spans: Vec<(usize, usize)>,
    /// The lines so far, each contour's end among their points, and boxes, by
    /// two corners across
    points: Vec<[f32; 2]>,
    ends: Vec<u32>,
    boxes: Vec<[[f32; 2]; 2]>,
}

impl Making {
    fn start(&mut self) {
        self.line.clear();
        self.points.clear();
        self.ends.clear();
        self.boxes.clear();
    }

    /// A box more, by its middle and from there to its side and to its top
    fn speck(&mut self, (at, x, y): (kurbo::Point, kurbo::Vec2, kurbo::Vec2)) {
        if x.y == 0.0 && y.x == 0.0 {
            self.boxes.push([[at.x - x.x, at.y - y.y], [at.x + x.x, at.y + y.y]].map(|corner| corner.map(|at| at as f32)));
        } else if x.x == 0.0 && y.y == 0.0 {
            self.boxes.push([[at.x - y.x, at.y + x.y], [at.x + y.x, at.y - x.y]].map(|corner| corner.map(|at| at as f32)));
        } else {
            self.points.extend([at - x - y, at + x - y, at + x + y, at - x + y].map(|point| [point.x as f32, point.y as f32]));
            self.ends.push(self.points.len() as u32);
        }
    }

    /// The lines of `elements`, flattened as `near` as that and those points
    /// left out that are. Not where one's of too many, as making fewer of a
    /// line takes up to the square of its points
    fn go(&mut self, elements: impl Iterator<Item = kurbo::PathEl>, near: f64, glyph: bool) -> bool {
        let mut last = kurbo::Point::ZERO;
        for element in elements {
            if self.line.len() > SIMPLIFY_POINTS {
                return false;
            }
            let (controls, to): (&[kurbo::Point], _) = match &element {
                kurbo::PathEl::MoveTo(p) => {
                    self.close(near, glyph);
                    (&[], *p)
                }
                kurbo::PathEl::LineTo(p) => (&[], *p),
                kurbo::PathEl::QuadTo(c, p) => (std::slice::from_ref(c), *p),
                kurbo::PathEl::CurveTo(c1, c2, p) => (&[*c1, *c2], *p),
                kurbo::PathEl::ClosePath => {
                    self.close(near, glyph);
                    continue;
                }
            };
            // Mostly far under a pixel, so as near as its chord
            if !controls.is_empty() && !flat(last, controls, to, near) {
                kurbo::flatten([kurbo::PathEl::MoveTo(last), element], near, |part| {
                    if let kurbo::PathEl::LineTo(q) = part {
                        self.line.push(q);
                    }
                });
            }
            self.line.push(to);
            last = to;
        }
        self.close(near, glyph);
        true
    }

    fn close(&mut self, near: f64, glyph: bool) {
        let Self { line, keep, kept, spans, points, ends, .. } = self;
        if line.len() >= 3 {
            let first = line[0];
            if line.last() != Some(&first) {
                line.push(first);
            }
            fewer(line, near, keep, kept, spans);
            // A thin line or a speck of as few points as can be
            if keep.len() < 4 && !glyph && (4..=5).contains(&line.len()) {
                keep.clear();
                keep.extend(0..line.len());
            }
            if keep.len() >= 4 {
                points.extend(keep[..keep.len() - 1].iter().map(|&index| [line[index].x as f32, line[index].y as f32]));
                ends.push(points.len() as u32);
            }
        }
        line.clear();
    }

    fn lines(&self) -> Lines {
        let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
        for point in self.points.iter().chain(self.boxes.as_flattened()) {
            for side in 0..2 {
                low[side] = low[side].min(point[side]);
                high[side] = high[side].max(point[side]);
            }
        }
        if self.points.is_empty() && self.boxes.is_empty() {
            (low, high) = ([0.0; 2], [0.0; 2]);
        }
        let steps = [0, 1].map(|side| STEPS / (high[side] - low[side]).max(f32::MIN_POSITIVE) as f64);
        let step = |point: &[f32; 2]| {
            let [x, y] = [0, 1].map(|side| ((point[side] - low[side]) as f64 * steps[side] + 0.5) as u32);
            x | y << 16
        };
        let mut all = Vec::with_capacity(self.points.len() + self.ends.len() + self.boxes.len() * 2);
        all.extend(self.points.iter().map(step));
        all.extend(&self.ends);
        all.extend(self.boxes.as_flattened().iter().map(step));
        let bounds = kurbo::Rect::new(low[0] as f64, low[1] as f64, high[0] as f64, high[1] as f64);
        Lines { all: all.into(), from: 0, points: self.points.len() as u32, ends: self.ends.len() as u32, boxes: self.boxes.len() as u32, bounds }
    }
}

/// Paths of the tree's made fewer lines by `simplified`, each at a size and
/// turn, without where it's put, as that changes nothing of it: made once
/// for every place a path's drawn the same, as a glyph is in every text of
/// its font and size, and each instance of a component draws its shapes
type SimpleKey = (usize, [u32; 4], u32, bool);

/// Its lines, and how many parts the path had, unless it's too big to be
/// made fewer
type Simple = Option<(Lines, usize)>;

/// How many steps across its bounds a point of `Lines` is kept in
const STEPS: f64 = u16::MAX as f64;

/// Closed contours of lines alone, in a twelfth or less of the memory kurbo's
/// path of them takes, as thousands are kept. They're 64 pixels big at most,
/// so where they're drawn is kept to under a thousandth of one
#[derive(Clone)]
struct Lines {
    /// Its points, each side's steps in 16 bits, then where in them each
    /// contour ends, then those that are upright boxes, by two corners
    /// across, from `from` on, with others' around them once packed (see
    /// `pack_simple`)
    all: Arc<[u32]>,
    from: usize,
    points: u32,
    ends: u32,
    boxes: u32,
    bounds: kurbo::Rect,
}

impl Lines {
    /// Those of `path`, of closed contours of lines alone
    #[cfg(test)]
    fn of(path: &BezPath) -> Self {
        let mut making = Making::default();
        for element in path.elements() {
            match *element {
                kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => making.points.push([p.x as f32, p.y as f32]),
                kurbo::PathEl::ClosePath => making.ends.push(making.points.len() as u32),
                kurbo::PathEl::QuadTo(..) | kurbo::PathEl::CurveTo(..) => unreachable!("lines alone"),
            }
        }
        making.lines()
    }

    /// How many parts the path of them has
    fn len(&self) -> usize {
        self.points as usize + self.ends as usize + self.boxes as usize * 5
    }

    /// Its own of `all`
    fn own(&self) -> &[u32] {
        &self.all[self.from..][..self.points as usize + self.ends as usize + self.boxes as usize * 2]
    }

    /// The path of them, moved by `by`
    fn elements(&self, by: kurbo::Vec2) -> LineElements<'_> {
        let (contours, boxes) = self.apart(by);
        LineElements { boxes, ..contours }
    }

    /// The same without the boxes, and those as they are
    fn apart(&self, by: kurbo::Vec2) -> (LineElements<'_>, &[[u32; 2]]) {
        let (points, rest) = self.own().split_at(self.points as usize);
        let (ends, boxes) = rest.split_at(self.ends as usize);
        let place = Spot { from: self.bounds.origin() + by, step: self.bounds.size().to_vec2() / STEPS };
        (LineElements { points, ends: ends.iter(), at: 0, end: None, boxes: &[], corner: 0, place }, bytemuck::cast_slice(boxes))
    }

    fn path(&self, by: kurbo::Vec2) -> BezPath {
        let mut path = Vec::with_capacity(self.len());
        path.extend(self.elements(by));
        BezPath::from_vec(path)
    }
}

/// Where a point kept in steps is
#[derive(Clone, Copy)]
struct Spot {
    from: kurbo::Point,
    step: kurbo::Vec2,
}

impl Spot {
    const NONE: Self = Self { from: kurbo::Point::ZERO, step: kurbo::Vec2::ZERO };

    #[inline(always)]
    fn of(self, point: u32) -> kurbo::Point {
        kurbo::Point::new(self.from.x + (point & 0xffff) as f64 * self.step.x, self.from.y + (point >> 16) as f64 * self.step.y)
    }
}

#[derive(Clone)]
struct LineElements<'a> {
    points: &'a [u32],
    ends: std::slice::Iter<'a, u32>,
    at: usize,
    /// Where the contour it's in ends, none between two
    end: Option<usize>,
    /// The boxes after those, and the corner it's at of the first
    boxes: &'a [[u32; 2]],
    corner: usize,
    place: Spot,
}

impl LineElements<'_> {
    /// The box `corners`, around from the first
    fn around(&self, corners: [u32; 2]) -> [kurbo::PathEl; 5] {
        let [a, c] = corners.map(|corner| self.place.of(corner));
        [kurbo::PathEl::MoveTo(a), kurbo::PathEl::LineTo((c.x, a.y).into()), kurbo::PathEl::LineTo(c), kurbo::PathEl::LineTo((a.x, c.y).into()), kurbo::PathEl::ClosePath]
    }
}

impl Iterator for LineElements<'_> {
    type Item = kurbo::PathEl;

    fn next(&mut self) -> Option<kurbo::PathEl> {
        let starts = self.end.is_none();
        if starts {
            let Some(&end) = self.ends.next() else {
                let element = self.around(*self.boxes.first()?)[self.corner];
                self.corner = (self.corner + 1) % 5;
                if self.corner == 0 {
                    self.boxes = &self.boxes[1..];
                }
                return Some(element);
            };
            self.end = Some(end as usize);
        } else if self.end == Some(self.at) {
            self.end = None;
            return Some(kurbo::PathEl::ClosePath);
        }
        let p = self.place.of(self.points[self.at]);
        self.at += 1;
        Some(if starts { kurbo::PathEl::MoveTo(p) } else { kurbo::PathEl::LineTo(p) })
    }

    /// As `next` would, without finding where it is at each
    fn fold<B, F: FnMut(B, kurbo::PathEl) -> B>(mut self, mut to: B, mut f: F) -> B {
        while self.end.is_some() || self.corner > 0 {
            let Some(element) = self.next() else { return to };
            to = f(to, element);
        }
        for &end in self.ends.clone() {
            for (index, &point) in self.points[self.at..end as usize].iter().enumerate() {
                let p = self.place.of(point);
                to = f(to, if index == 0 { kurbo::PathEl::MoveTo(p) } else { kurbo::PathEl::LineTo(p) });
            }
            self.at = end as usize;
            to = f(to, kurbo::PathEl::ClosePath);
        }
        self.boxes.iter().fold(to, |to, &corners| self.around(corners).into_iter().fold(to, &mut f))
    }
}

impl kurbo::Shape for Lines {
    type PathElementsIter<'iter> = LineElements<'iter>;

    fn path_elements(&self, _tolerance: f64) -> LineElements<'_> {
        self.elements(kurbo::Vec2::ZERO)
    }

    fn area(&self) -> f64 {
        self.path(kurbo::Vec2::ZERO).area()
    }

    fn perimeter(&self, accuracy: f64) -> f64 {
        self.path(kurbo::Vec2::ZERO).perimeter(accuracy)
    }

    fn winding(&self, point: kurbo::Point) -> i32 {
        self.path(kurbo::Vec2::ZERO).winding(point)
    }

    fn bounding_box(&self) -> kurbo::Rect {
        self.bounds
    }
}

/// Shards of the paths simplified, by their key, with the path they're of
/// held weakly, so one let go of isn't taken for another made where it was,
/// and the sweep they were last used by (see `prune_simple`)
#[allow(clippy::type_complexity)]
static SIMPLE: std::sync::LazyLock<[std::sync::Mutex<HashMap<SimpleKey, (std::sync::Weak<rt::Path>, Simple, u32)>>; 16]> =
    std::sync::LazyLock::new(|| std::array::from_fn(|_| std::sync::Mutex::new(HashMap::default())));

/// Sweeps of the paths simplified so far, one every 2 s while anything's
/// drawn and none while nothing is
static SWEEPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Sweeps one's kept unused for, half a minute of drawing: each zoom has its
/// own, so those of every zoom the view's been at would pile up
const SIMPLE_KEPT: u32 = 15;

/// Tests: paths simplified each time they're encoded, as none are kept of
/// what's not a path of the tree's
#[cfg(test)]
pub static MADE_EACH_TIME: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Simplified paths kept in a shard at most, past which it starts over
const SIMPLE_MOST: usize = 1 << 16;

/// `path`, Vello's copy `bez`, drawn by `linear`, a transform that doesn't
/// move it, made fewer lines no further than `tolerance` from it, as a
/// `glyph` or not
fn simple<S: Parts + ?Sized>(path: &Arc<rt::Path>, bez: &S, linear: Affine, tolerance: f64, glyph: bool) -> Simple {
    let c = linear.as_coeffs();
    let key: SimpleKey = (Arc::as_ptr(path) as usize, [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32].map(f32::to_bits), (tolerance as f32).to_bits(), glyph);
    let shard = &SIMPLE[((key.0 >> 4) ^ key.1[0] as usize ^ (key.1[3] as usize >> 3)) % SIMPLE.len()];
    let sweep = SWEEPS.load(std::sync::atomic::Ordering::Relaxed);
    if let Some((held, simple, used)) = shard.lock().unwrap().get_mut(&key) {
        if held.strong_count() > 0 {
            *used = sweep;
            return simple.clone();
        }
    }
    let made = simplified(bez, linear, tolerance, SIMPLIFY_KEPT_MOST, glyph);
    let mut shard = shard.lock().unwrap();
    if shard.len() >= SIMPLE_MOST {
        shard.clear();
    }
    shard.insert(key, (Arc::downgrade(path), made.clone(), sweep));
    made
}

/// Lets go of simplified paths of paths the tree no longer has, and of
/// those not used for a while
fn prune_simple() {
    let sweep = SWEEPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    for shard in SIMPLE.iter() {
        let mut shard = shard.lock().unwrap();
        shard.retain(|_, (path, _, used)| path.strong_count() > 0 && sweep.wrapping_sub(*used) <= SIMPLE_KEPT);
        if shard.capacity() > 1024 && shard.len() < shard.capacity() / 4 {
            shard.shrink_to_fit();
        }
    }
}

/// Puts the simplified paths there are in one block a shard. Each was made
/// amid what was encoded with it, thousands of small blocks let go of at
/// rest, and one left between them is enough for Windows to keep the memory
/// all around it
pub(super) fn pack_simple() {
    for shard in SIMPLE.iter() {
        let mut shard = shard.lock().unwrap();
        shard.retain(|_, (path, ..)| path.strong_count() > 0);
        let lines = || shard.values().filter_map(|(_, simple, _)| simple.as_ref()).map(|(lines, _)| lines);
        let length = lines().map(|lines| lines.own().len()).sum();
        // Packed already, with nothing let go of since
        if lines().next().is_none_or(|first| first.all.len() == length && lines().all(|lines| Arc::ptr_eq(&lines.all, &first.all))) {
            continue;
        }
        let mut all = Vec::with_capacity(length);
        lines().for_each(|lines| all.extend(lines.own()));
        let all: Arc<[u32]> = all.into();
        let mut from = 0;
        for (lines, _) in shard.values_mut().filter_map(|(_, simple, _)| simple.as_mut()) {
            let long = lines.own().len();
            (lines.all, lines.from) = (all.clone(), from);
            from += long;
        }
    }
}

/// How many simplified paths there are, and in how many blocks
#[cfg(test)]
pub fn simple_blocks() -> (usize, usize) {
    let (mut kept, mut blocks) = (0, crate::native_renderer::fast::HashSet::default());
    for shard in SIMPLE.iter() {
        for (lines, _) in shard.lock().unwrap().values().filter_map(|(_, simple, _)| simple.as_ref()) {
            kept += 1;
            blocks.insert(lines.all.as_ptr());
        }
    }
    (kept, blocks.len())
}

/// Lines past which a small shape's drawn as the cells it covers
const RUNS_FROM: usize = 96;

/// `lines`, closed contours of lines alone in device pixels, and `boxes`, their
/// corners at `place`, `many` parts within `bounds`, as the cells of the grid `cells` to a pixel they cover
/// where that's small with many contours and they're fewer
fn small_runs(lines: impl Iterator<Item = kurbo::PathEl>, boxes: &[[u32; 2]], place: Spot, many: usize, bounds: kurbo::Rect, style: Fill, cells: f64) -> Option<BezPath> {
    if many <= RUNS_FROM || bounds.size().max_side() > RUNS_MOST {
        return None;
    }
    runs(lines, boxes, place, bounds, style, cells, many.div_ceil(5))
}

/// Pixels across a shape's at most to be drawn as the cells it covers
const RUNS_MOST: f64 = 8.0;

/// What `lines`, closed contours of lines alone, and `boxes`, their corners at
/// `place`, cover filled by `style`, as the outline of the cells of a grid `cells` to a pixel whose centres
/// it covers, as Vello's samples take them. Not where they'd be `most` boxes
/// or more, with rows alike merged, as then it's not worth it
fn runs(lines: impl Iterator<Item = kurbo::PathEl>, boxes: &[[u32; 2]], place: Spot, bounds: kurbo::Rect, style: Fill, cells: f64, most: usize) -> Option<BezPath> {
    let (x0, y0) = ((bounds.x0 * cells).floor(), (bounds.y0 * cells).floor());
    let rows = (bounds.y1 * cells - y0).ceil().max(1.0) as usize;
    let columns = (bounds.x1 * cells - x0).ceil().max(1.0);
    if rows > 256 || columns >= CELLS_ACROSS as f64 {
        return None;
    }
    CROSSINGS.with_borrow_mut(|(turns, crossed)| {
        turns.resize(turns.len().max(rows * CELLS_ACROSS), 0);
        crossed.clear();
        crossed.resize(rows, 0u128);
        // Where each edge crosses each row's centre, as the first cell whose
        // centre's past it, and which way. Most are of specks and cross none
        let mut edge = |a: (kurbo::Point, usize), b: (kurbo::Point, usize)| {
            let ((low, first), (high, last), way) = match a.1.cmp(&b.1) {
                std::cmp::Ordering::Equal => return,
                std::cmp::Ordering::Less => (a, b, 1),
                std::cmp::Ordering::Greater => (b, a, -1),
            };
            let slope = (high.x - low.x) / (high.y - low.y);
            for row in first..last {
                let cell = centre_past(low.x + (row as f64 + 0.5 - low.y) * slope).min(columns as usize);
                turns[row * CELLS_ACROSS + cell] += way;
                crossed[row] |= 1 << cell;
            }
        };
        let mut start = (kurbo::Point::ZERO, 0);
        let mut last = start;
        lines.for_each(|element| match element {
            kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => {
                let p = kurbo::Point::new(p.x * cells - x0, p.y * cells - y0);
                let to = (p, centre_past(p.y).min(rows));
                if let kurbo::PathEl::MoveTo(_) = element {
                    edge(last, start);
                    start = to;
                } else {
                    edge(last, to);
                }
                last = to;
            }
            kurbo::PathEl::ClosePath => {
                edge(last, start);
                last = start;
            }
            _ => unreachable!("lines alone"),
        });
        edge(last, start);
        // Of a box only its sides count, each from its top row to its bottom
        let place = Spot { from: ((place.from.to_vec2() * cells) - kurbo::Vec2::new(x0, y0)).to_point(), step: place.step * cells };
        for &corners in boxes {
            let [a, c] = corners.map(|corner| place.of(corner));
            let [left, right] = [a.x, c.x].map(|x| centre_past(x).min(columns as usize));
            let [top, bottom] = [a.y, c.y].map(|y| centre_past(y).min(rows));
            if left != right {
                let way = if top < bottom { 1 } else { -1 };
                for row in top.min(bottom)..top.max(bottom) {
                    turns[row * CELLS_ACROSS + left] -= way;
                    turns[row * CELLS_ACROSS + right] += way;
                    crossed[row] |= 1 << left | 1 << right;
                }
            }
        }
        // Each row's covered cells, from where they start or end to the next
        let (mut boxes, mut above) = (0, 0u128);
        for (row, crossed) in crossed.iter_mut().enumerate() {
            let (mut left, mut edges, mut winding, mut inside) = (std::mem::take(crossed), 0u128, 0, false);
            while left != 0 {
                let cell = left.trailing_zeros() as usize;
                left &= left - 1;
                winding += std::mem::take(&mut turns[row * CELLS_ACROSS + cell]);
                let now = match style {
                    Fill::NonZero => winding != 0,
                    Fill::EvenOdd => winding % 2 != 0,
                };
                if now != inside {
                    edges |= 1 << cell;
                    inside = now;
                }
            }
            if edges != above {
                boxes += edges.count_ones() as usize / 2;
                above = edges;
            }
            *crossed = edges;
        }
        if boxes >= most {
            return None;
        }
        let mut outline = Outlined::default();
        let (mut above, mut spans) = (0, Vec::new());
        for (row, &edges) in crossed.iter().enumerate() {
            if edges != above {
                spans.clear();
                let mut left = edges;
                while left != 0 {
                    let from = left.trailing_zeros() as i32;
                    left &= left - 1;
                    spans.push((from, left.trailing_zeros() as i32));
                    left &= left - 1;
                }
                outline.row(row as i32, &spans);
                above = edges;
            }
        }
        outline.row(rows as i32, &[]);
        Some(outline.path(|x, y| kurbo::Point::new((x0 + x as f64) / cells, (y0 + y as f64) / cells)))
    })
}

/// The first cell whose centre's at or past `at`, none before the first.
/// `ceil` would be a call, as not every processor has it
#[inline(always)]
fn centre_past(at: f64) -> usize {
    let past = at + 0.5;
    let cell = past as i32;
    (cell - (cell as f64 == past) as i32).max(0) as usize
}

/// Cells across a shape `runs` takes, fewer than the bits its rows are of
const CELLS_ACROSS: usize = 128;

/// The outline of cells covered row by row, down: wound one way around
/// what's covered and the other around holes
#[derive(Default)]
struct Outlined {
    /// Its upright edges, by where they are, from the row they start above to
    /// the one they end above, and whether they're what's covered's left
    edges: Vec<(i32, i32, i32, bool)>,
    /// The edges either end of each meets, by its top and bottom
    meets: Vec<[usize; 2]>,
    /// Those down to the row it's at, left to right
    open: Vec<usize>,
}

impl Outlined {
    /// From `row` on, `spans` are covered
    fn row(&mut self, row: i32, spans: &[(i32, i32)]) {
        // A right edge before a left one where they meet at a corner, as each
        // is an end of what's to that side of it
        let order = |x: i32, left: bool| x * 2 + left as i32;
        let (mut was, mut now) = (std::mem::take(&mut self.open).into_iter().peekable(), spans.iter().flat_map(|&(from, to)| [(from, true), (to, false)]).peekable());
        // What's covered above or below it but not both starts and ends at
        // those that end or start here, one after the other
        let mut before: Option<(usize, usize)> = None;
        loop {
            let above = was.peek().map(|&at| order(self.edges[at].0, self.edges[at].3));
            let below = now.peek().map(|&(x, left)| order(x, left));
            if above.is_some() && above == below {
                self.open.extend(was.next());
                now.next();
                continue;
            }
            let end = match (above, below) {
                (None, None) => break,
                (Some(above), below) if below.is_none_or(|below| above < below) => {
                    let at = was.next().unwrap();
                    self.edges[at].2 = row;
                    (at, 1)
                }
                _ => {
                    let (x, left) = now.next().unwrap();
                    self.edges.push((x, row, row, left));
                    self.meets.push([usize::MAX; 2]);
                    self.open.push(self.edges.len() - 1);
                    (self.edges.len() - 1, 0)
                }
            };
            match before.take() {
                None => before = Some(end),
                Some(other) => {
                    self.meets[end.0][end.1] = other.0;
                    self.meets[other.0][other.1] = end.0;
                }
            }
        }
    }

    /// Up its left edges and down its right ones
    fn path(&self, place: impl Fn(i32, i32) -> kurbo::Point) -> BezPath {
        let mut out = BezPath::new();
        let mut done = vec![false; self.edges.len()];
        for first in 0..self.edges.len() {
            let mut at = first;
            while !done[at] {
                done[at] = true;
                let (x, top, bottom, left) = self.edges[at];
                let (from, to) = if left { (bottom, top) } else { (top, bottom) };
                match at == first {
                    true => out.move_to(place(x, from)),
                    false => out.line_to(place(x, from)),
                }
                out.line_to(place(x, to));
                at = self.meets[at][if left { 0 } else { 1 }];
                if at == first {
                    out.close_path();
                }
            }
        }
        out
    }
}

thread_local! {
    static MAKING: std::cell::RefCell<Making> = std::cell::RefCell::default();
    /// What `runs` works in, kept for the next: how much the winding turns at
    /// each cell, none between two, and at which of a row's it does
    static CROSSINGS: std::cell::RefCell<(Vec<i32>, Vec<u128>)> = const { std::cell::RefCell::new((Vec::new(), Vec::new())) };
}

fn element_points(element: &kurbo::PathEl, mut f: impl FnMut(kurbo::Point)) {
    match *element {
        kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => f(p),
        kurbo::PathEl::QuadTo(a, b) => {
            f(a);
            f(b);
        }
        kurbo::PathEl::CurveTo(a, b, c) => {
            f(a);
            f(b);
            f(c);
        }
        kurbo::PathEl::ClosePath => {}
    }
}

/// Whether the curve from `from` to `to` by `controls` is no further than
/// `tolerance` from its chord, its controls being so, alongside it
fn flat(from: kurbo::Point, controls: &[kurbo::Point], to: kurbo::Point, tolerance: f64) -> bool {
    let d = to - from;
    let length2 = d.hypot2();
    controls.iter().all(|&c| {
        let off = c - from;
        if length2 <= 1e-18 {
            return off.hypot2() <= tolerance * tolerance;
        }
        let cross = off.x * d.y - off.y * d.x;
        let along = off.x * d.x + off.y * d.y;
        let length = length2.sqrt();
        cross * cross <= tolerance * tolerance * length2 && along >= -tolerance * length && along <= length2 + tolerance * length
    })
}

/// The indices of the points of the closed `line` that keep it within
/// `tolerance` of itself, by Douglas and Peucker's way
fn fewer(line: &[kurbo::Point], tolerance: f64, keep: &mut Vec<usize>, kept: &mut Vec<bool>, spans: &mut Vec<(usize, usize)>) {
    keep.clear();
    let last = line.len() - 1;
    // A closed line splits at the point furthest from its start first
    let far = (1..last).max_by(|&a, &b| (line[a] - line[0]).hypot2().total_cmp(&(line[b] - line[0]).hypot2())).unwrap_or(0);
    kept.clear();
    kept.resize(line.len(), false);
    kept[0] = true;
    kept[last] = true;
    if (line[far] - line[0]).hypot() <= tolerance {
        return;
    }
    kept[far] = true;
    spans.clear();
    spans.extend([(0, far), (far, last)]);
    while let Some((a, b)) = spans.pop() {
        if b <= a + 1 {
            continue;
        }
        let (p, q) = (line[a], line[b]);
        let d = q - p;
        let length = d.hypot();
        let (mut worst, mut at) = (0.0, a);
        for (index, &point) in line.iter().enumerate().take(b).skip(a + 1) {
            let off = point - p;
            let distance = if length > 0.0 { (off.x * d.y - off.y * d.x).abs() / length } else { off.hypot() };
            if distance > worst {
                worst = distance;
                at = index;
            }
        }
        if worst > tolerance {
            kept[at] = true;
            spans.push((a, at));
            spans.push((at, b));
        }
    }
    keep.extend(kept.iter().enumerate().filter(|(_, &k)| k).map(|(index, _)| index));
}

    /// Dev tools: what node `id` is, a few levels down
pub(super) fn shape_of(tree: &Tree, id: u32, depth: u32) -> String {
        let Some(node) = tree.node(id) else { return "?".into() };
        let mut out = format!("{:?}", node.op);
        if let Some(geometry) = &node.geometry {
            out += &format!("[{}]", geometry.paints.iter().map(|p| format!("{:?}{:?}", p.kind.unwrap_or(PaintType::Solid), p.color.map(|c| (c.a * 100.0) as i32))).collect::<Vec<_>>().join(","));
        }
        if !node.fill_geometries.is_empty() || !node.stroke_geometries.is_empty() {
            out += &format!("[fills {} strokes {} {:?}]", node.fill_geometries.iter().map(|g| g.paints.len()).sum::<usize>(), node.stroke_geometries.iter().map(|g| g.paints.len()).sum::<usize>(), node.stroke_mode);
        }
        out += &format!("#{}n", tree.info(id).count);
        if depth < 3 {
            let ext = node.ext();
            let kids: Vec<u32> = node.children.iter().copied().chain(node.child).chain(node.alpha_node).chain(node.color_node).chain(ext.spatial_plane_content_id).chain(ext.spatial_transform_child_id).chain(ext.spatial_composition_child_ids.iter().copied()).collect();
            if !kids.is_empty() {
                out += &format!("({})", kids.iter().take(4).map(|&k| shape_of(tree, k, depth + 1)).collect::<Vec<_>>().join(" "));
                if kids.len() > 4 {
                    out += &format!("+{}", kids.len() - 4);
                }
            }
        }
        out
    }

/// What leaves a scene where it is
const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// How a render keeps its scene on the GPU, or draws the one kept again
#[derive(Clone, Copy)]
pub struct Kept {
    /// What it's kept as, or 0 for it not to be
    pub id: u64,
    /// The kept scene drawn again, rather than the one passed
    pub again: bool,
    /// Where the scene's put in the target
    pub view: [f32; 6],
    /// Takes far more of Vello's buffers than the view, see
    /// `vello::RenderParams::one_off`
    pub one_off: bool,
    /// See `vello::RenderParams::parts`
    pub parts: [[u8; 4]; 8],
}

impl Kept {
    /// Neither kept nor drawn again
    pub const NOT: Kept = Kept { id: 0, again: false, view: IDENTITY, one_off: false, parts: [[0; 4]; 8] };
}

/// Dev tools: layers and clips encoded, by the line that made them
pub static LAYERS: std::sync::Mutex<Option<HashMap<u32, u64>>> = std::sync::Mutex::new(None);

#[track_caller]
fn count_layer() {
    if super::switched!("LIGMA_NATIVE_VELLO_SIZES") {
        *LAYERS.lock().unwrap().get_or_insert_with(HashMap::default).entry(std::panic::Location::caller().line()).or_default() += 1;
    }
}

/// Dev tools: fills and their segments by size in device pixels, under
/// 1/4, 1, 4, 16, 64, 256 and over, then layers pushed by what for
pub static SIZES: [std::sync::atomic::AtomicU64; 20] = [const { std::sync::atomic::AtomicU64::new(0) }; 20];
/// Dev tools: paths filled and the lines Vello takes them as, by how
/// `fill` drew them, in `Encoder::kind`'s order
pub static KINDS: [std::sync::atomic::AtomicU64; 20] = [const { std::sync::atomic::AtomicU64::new(0) }; 20];
pub static TIMES: [std::sync::atomic::AtomicU64; 12] = [const { std::sync::atomic::AtomicU64::new(0) }; 12];
pub struct Timer(usize, std::time::Instant);
impl Drop for Timer {
    fn drop(&mut self) {
        TIMES[self.0].fetch_add(self.1.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
    }
}
pub fn timer(i: usize) -> Timer {
    Timer(i, std::time::Instant::now())
}

/// The level of fragments drawn at `px`
pub fn level(px: f32) -> i32 {
    px.log2().floor().clamp(-16.0, 16.0) as i32
}

/// What's drawn in a scene for each view, in the scene's space: an image
/// of the view's pixels, which the view puts in place by changing the image
/// and its transform in the scene
pub struct Effect {
    kind: Kind,
    /// Where it shows
    bounds: kurbo::Rect,
    /// Its image's transform and patch in the scene's encoding
    transform: usize,
    patch: usize,
    /// The transform of the square its image's drawn in, `bounds`, which
    /// views make whole pixels of, if it's its own
    square: usize,
}


impl Effect {
    /// Whether the nodes it has yet to draw from are still in `tree`
    fn there(&self, tree: &Tree) -> bool {
        match &self.kind {
            Kind::Blur { effects, .. } => effects.iter().all(|effect| effect.there(tree)),
            Kind::Pattern { laid, .. } => tree.node(laid.source).is_some(),
            Kind::Skia { node, .. } => node.is_none_or(|id| tree.node(id).is_some()),
            Kind::Image { .. } | Kind::Page { .. } => true,
        }
    }
}

/// What's done to a blur's source besides blurring it, in the scene's space
enum Filter {
    Blur,
    /// Figma's noise over it, `space` the effect's own (see `Encoder::filter`)
    Noise { space: Affine, frequency: [f32; 2], center: [f32; 2], kind: u32, density: f32, color: [f32; 4], secondary: [f32; 4], octaves: [f32; 36] },
    /// Moved by grain's fields, by `push` in the effect's own `space` for
    /// each 1 they are, kept to its outline if it's `clipped`, which is soft
    /// where it's `blurred`
    Grain { space: Affine, frequency: [f32; 2], center: [f32; 2], push: f64, clipped: bool, blurred: bool, octaves: [f32; 36] },
    /// Seen through glass, with light from `angle` as the canvas is turned.
    /// `space` is the glass's layer's, and `shape` what it's the shape of,
    /// where that's no rectangle, with all of where that is as `Kind::Blur`
    /// has its `area`. Where that's paths alone, `plain` is its node and the
    /// matrix it's drawn by. It's `past` its edge too where its mask may show
    /// that
    Glass { space: Affine, look: GlassLook, angle: f64, shape: Option<(vello::Scene, Vec<Effect>)>, whole: kurbo::Rect, plain: Option<(Matrix, u32)>, past: bool, layer: bool },
}

/// The most `t` makes of a distance of 1, along either axis
fn stretch(t: Affine) -> f64 {
    let c = t.as_coeffs();
    c[0].hypot(c[1]).max(c[2].hypot(c[3]))
}

impl Filter {
    /// Pixels away from where it shows that it draws from, besides what's
    /// blurred into it, where `t` takes the scene's space to a view's
    fn reach(&self, t: Affine) -> f64 {
        let stretch = |space: &Affine| stretch(t * *space);
        match self {
            Self::Blur => 0.0,
            Self::Noise { .. } => 1.0,
            // As far as grain moves what's drawn, any way
            Self::Grain { space, push, .. } => (tree::GRAIN_REACH as f64 * *push * stretch(space) * std::f64::consts::SQRT_2).ceil() + 2.0,
            Self::Glass { space, look, shape, .. } => {
                // Its shape's height is taken from around too
                let height = if shape.is_some() { look.distance * 0.5 + look.slope_step() } else { 0.0 };
                self.bent(t).max((height as f64 * stretch(space)).ceil() + 2.0)
            }
        }
    }

    /// For glass, pixels away from where it shows that what's under it is
    /// bent in from
    fn bent(&self, t: Affine) -> f64 {
        let Self::Glass { space, look, shape, .. } = self else { return self.reach(t) };
        // A shape's bent as far as its depth each way at once, so further
        // than that across
        let bent = match shape {
            Some(_) => look.distance * std::f32::consts::SQRT_2,
            None => look.distance * look.intensity.abs().min(1.0),
        } * (1.0 + look.dispersion);
        (bent as f64 * stretch(t * *space)).ceil() + 2.0
    }
}

enum Kind {
    /// A blur of `source`, a scene of its own, which each view draws at the
    /// zoom it's at and blurs
    Blur {
        source: vello::Scene,
        /// Blurs and what Skia draws in the source
        effects: Vec<Effect>,
        /// Where its source is
        reach: kurbo::Rect,
        sigma: (f64, f64),
        /// The area it's clamped to, if it is
        clamp: Option<kurbo::Rect>,
        /// Turns the frame it's blurred in, along whose axes the blur is,
        /// to the scene's space, which `reach`, `clamp`, `sigma` and
        /// `area` are in
        turn: Affine,
        /// Where it shows
        area: kurbo::Rect,
        /// The corner of all it's a part of, which its pixels are counted from
        from: kurbo::Point,
        /// What's done to it besides blurring it
        filter: Filter,
        /// Its source's content, where it's paths alone, once worked out
        hash: Option<u64>,
        /// Its source is what's under a background blur, so the page's color
        /// goes under that
        on_page: bool,
    },
    /// An image fill, `width` device pixels wide in the scene's space, which
    /// each view has drawn from the mipmap level for the zoom it's at
    Image {
        key: Name,
        width: f32,
        /// From 0 to 1 across the image to the scene's space, as encoded at
        /// `Effect::transform`, for views to draw only the part they show
        /// from the atlas. None where it repeats, drawn whole
        brush: Option<Affine>,
        /// Whether it's the silhouette of one that's see-through
        casts: bool,
    },
    /// A pattern fill, whose tile each view has drawn into an image for the
    /// zoom it's at. Drawn `px` pixels a unit of its source in the scene's
    /// space
    Pattern { laid: tree::Pattern, px: f32 },
    /// What Skia draws, with `m` from what's drawn to the scene's space,
    /// which each view has it draw onto the atlas at the zoom it's at
    Skia {
        name: &'static str,
        /// Which of what Skia draws it is, unique to it
        id: u64,
        m: Matrix,
        cast: Option<Color4f>,
        /// The node it's drawn from, where it's not all in `draw`
        node: Option<u32>,
        draw: SkiaDraw,
    },
    /// The page's color as a fill, where the scene's encoding has it
    Page { at: usize },
}

/// What Skia draws for a view
type SkiaDraw = Box<dyn for<'d> Fn(&mut Drawer<'d>) + Send>;

/// Times all that's drawn was waited for
#[cfg(test)]
pub static WAITS_FOR_GPU: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// What each render's stages took the GPU, for `visual::speed`
#[cfg(test)]
pub static RENDER_TIMES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
/// `LIGMA_NATIVE_VELLO_ABLATE`s drawn in turn, for `visual::gpu_times`
#[cfg(test)]
pub static WAYS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
/// How many more times each is drawn than it takes, for `visual::speed`
#[cfg(test)]
pub static REPEATS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Pixels drawn for blurs, and most at once, for `visual::close`
#[cfg(test)]
pub static BLURRED_PIXELS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(test)]
pub static BLURRED_MOST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The most bytes Vello's own GPU memory came to and what it last did, while
/// `visual::memory` asks
#[cfg(test)]
pub static HELD: std::sync::Mutex<Option<(u64, u64)>> = std::sync::Mutex::new(None);

/// The most bytes blurs' textures took, for `visual::close`
#[cfg(test)]
pub static BLURS_HELD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many times smaller a blur of `sigma` pixels has its source drawn:
/// half what the blur averages it down by (see vello_blur.rs)
fn shrink(sigma: f64) -> i32 {
    let level = if sigma <= 4.0 { 0 } else { (sigma / 4.0).log2().ceil().clamp(0.0, 12.0) as i32 };
    1 << (level - 1).max(0)
}

/// The part of `bounds` between two places along from `p0` to `p1`, 0 there
/// and 1 there, and a little past them, or to its edges where there's none
fn strip(bounds: Rect, (p0, p1): ((f64, f64), (f64, f64)), ends: [Option<f32>; 2]) -> Rect {
    let along = (p1.0 - p0.0, p1.1 - p0.1);
    let length = along.0 * along.0 + along.1 * along.1;
    if !(length > 0.0 && length.is_finite()) {
        return bounds;
    }
    let mut corners = vec![(bounds.left as f64, bounds.top as f64), (bounds.right as f64, bounds.top as f64), (bounds.right as f64, bounds.bottom as f64), (bounds.left as f64, bounds.bottom as f64)];
    for (end, side) in ends.into_iter().zip([1.0, -1.0]) {
        let Some(end) = end else { continue };
        // Gradients' colors are in 512 steps, of which one can reach over it
        let end = end as f64 - side / 256.0;
        let past = |p: (f64, f64)| (((p.0 - p0.0) * along.0 + (p.1 - p0.1) * along.1) / length - end) * side;
        let mut kept = Vec::with_capacity(corners.len() + 1);
        for (index, &to) in corners.iter().enumerate() {
            let from = corners[(index + corners.len() - 1) % corners.len()];
            let (a, b) = (past(from), past(to));
            if (a < 0.0) != (b < 0.0) {
                let t = a / (a - b);
                kept.push((from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t));
            }
            if b >= 0.0 {
                kept.push(to);
            }
        }
        corners = kept;
    }
    let Some(&first) = corners.first() else { return Rect::new_empty() };
    let (low, high) = corners.iter().fold((first, first), |(low, high), p| ((low.0.min(p.0), low.1.min(p.1)), (high.0.max(p.0), high.1.max(p.1))));
    Rect::new(low.0 as f32, low.1 as f32, high.0 as f32, high.1 as f32)
}

/// How far Figma's blurs reach, each way, for how wide they are (see
/// `draw::tent_sigma`)
const REACH: f64 = 2.449489742783178;

/// What's under glass drawn as far around as it could be bent from, for
/// `visual::close`
#[cfg(test)]
pub static LOOSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// All glass this deep if not 0, as clear and as spread out as Figma has it,
/// for `visual::close`
#[cfg(test)]
pub static DEEP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn loose() -> bool {
    #[cfg(test)]
    return LOOSE.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(test))]
    false
}

/// Most blurs inside each other, each a texture, past which they're left out.
/// Background blurs stacked on each other each have the ones under them inside
const BLUR_DEPTH: usize = 16;

/// A blur placed in a view, and what stands for it in scenes
struct Placed {
    job: Job,
    image: ImageData,
}

/// Blurs at one depth inside others
struct Depth {
    scene: vello::Scene,
    shelf: Shelf,
    blurs: Vec<Placed>,
    /// How wide what's placed reaches
    used: i32,
    /// What it draws, where that's blurs of sources alone
    key: Option<std::collections::hash_map::DefaultHasher>,
}

/// How wide blurs' rows are, the same for every view, so how many rows a
/// view's blurs take says the same of tiles and whole views, and their
/// texture keeps its shape from one to the next
const BLUR_ROW: i32 = 2048;

/// How tall the texture blurs are drawn from is at most
#[cfg(not(test))]
pub fn blur_room() -> i32 {
    8192
}
#[cfg(test)]
pub static BLUR_ROOM_IN_TEST: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(8192);
#[cfg(test)]
pub fn blur_room() -> i32 {
    BLUR_ROOM_IN_TEST.load(std::sync::atomic::Ordering::Relaxed)
}

impl Depth {
    /// Room for `width` by `height`, in rows `BLUR_ROW` wide, or wider for
    /// one that is
    fn room(&mut self, width: i32, height: i32) -> Option<(i32, i32)> {
        let shelf = &mut self.shelf;
        if shelf.x > 0 && shelf.x + width > BLUR_ROW {
            shelf.x = 0;
            shelf.y += shelf.row;
            shelf.row = 0;
        }
        if shelf.y + height > blur_room() {
            return None;
        }
        let at = (shelf.x, shelf.y);
        shelf.x += width + 1;
        shelf.row = shelf.row.max(height + 1);
        self.used = self.used.max(at.0 + width);
        Some(at)
    }
}

/// What a view draws for scenes' effects: blurs' sources, each depth's
/// drawn into a texture of their own, and what Skia drew onto the atlas
#[derive(Default)]
pub struct Plan {
    /// The page's color, where it's opaque
    pub page: Option<Color4f>,
    /// What's drawn over, if anything: the page's color where something
    /// blends with it
    pub under: Option<Color4f>,
    /// Times blurs' sources are drawn at half again, where they wouldn't
    /// fit their textures otherwise
    pub coarser: u32,
    /// Whether what's under deep glass is drawn as fine as Figma's far out,
    /// and whether any was
    pub fine: bool,
    pub drew_fine: bool,
    depths: Vec<Depth>,
    /// Patterns' tiles it draws, and the pixels they take in Vello's atlas
    patterns: HashSet<u64>,
    pub patterns_area: u64,
    /// What stands for what Skia drew, by page of the atlas and where
    skia: Vec<(ImageData, usize, i32, i32)>,
    /// Where blurs are drawn from, of the view this draws part of, so a
    /// blur drawn for it is the same for each part, to draw once
    pub blur_view: Option<kurbo::Rect>,
    /// From the view's pixels counted from the page's origin, as Figma's tiles
    /// are, to those of what's drawn into
    pub from_page: Affine,
    /// The only parts of the view shown of it, the rest of which is drawn as
    /// it takes least. All of it if there are none
    pub parts: Vec<kurbo::Rect>,
}

/// What Skia drew for one of `Kind::Skia`, placed in a view by `placed`,
/// its coefficients to a 1024th, as a slot of `width` by `height`
#[derive(Clone, PartialEq, Eq, Hash)]
struct PieceKey {
    id: u64,
    placed: [i64; 6],
    width: i32,
    height: i32,
    /// The page's color, which is under what blurs what's behind it
    page: u32,
}

impl PieceKey {
    fn new(id: u64, placed: Affine, width: i32, height: i32, page: Option<Color4f>) -> Self {
        Self { id, placed: placed.as_coeffs().map(|c| (c * 1024.0).round() as i64), width, height, page: page.map_or(0, packed) }
    }
}

/// What Skia drew onto the atlas, as it was drawn: its pixels, its
/// counts, the images it drew with and which copies of them, and the last
/// view it was in
struct Piece {
    image: skia_safe::Image,
    counts: Counts,
    used: Vec<(Name, f64)>,
    images: Vec<(Name, u32)>,
    view: u64,
}

fn piece_bytes(piece: &Piece) -> usize {
    piece.image.width() as usize * piece.image.height() as usize * 4
}

/// Bytes of what Skia drew kept for later views
const PIECES_KEPT: usize = 96 << 20;
/// Views a piece no view's had is kept for
const PIECE_VIEWS: u64 = 8;

/// A transparent pixel, which effects not in a view stand in as
fn nothing() -> ImageData {
    static NOTHING: std::sync::OnceLock<ImageData> = std::sync::OnceLock::new();
    NOTHING
        .get_or_init(|| ImageData {
            data: peniko::Blob::new(Arc::new([0u8; 4])),
            format: peniko::ImageFormat::Rgba8,
            alpha_type: peniko::ImageAlphaType::AlphaPremultiplied,
            width: 1,
            height: 1,
        })
        .clone()
}

/// What stands for a `width` by `height` part of a texture in scenes
/// `kept`, what `Vello::keep` kept, from (`x`, `y`) in it, over what's
/// drawn so far, `width` by `height`. Exactly as kept, a pixel to a pixel
pub fn put_kept(scene: &mut vello::Scene, kept: &ImageData, x: u32, y: u32, width: u32, height: u32) {
    let brush = ImageBrush { image: kept.clone(), sampler: ImageSampler { x_extend: Extend::Pad, y_extend: Extend::Pad, quality: ImageQuality::Low, alpha: 1.0 } };
    let at = Affine::translate((-(x as f64), -(y as f64)));
    scene.fill(Fill::NonZero, Affine::IDENTITY, &brush, Some(at), &kurbo::Rect::new(0.0, 0.0, width as f64, height as f64));
}

/// `color` as Vello's draw data has it
fn packed(color: Color4f) -> u32 {
    vello::low_level::vello_encoding::DrawColor::from(self::color(color)).rgba
}

fn slot_image(width: i32, height: i32) -> ImageData {
    ImageData {
        data: peniko::Blob::new(Arc::new([0u8; 0])),
        format: peniko::ImageFormat::Rgba8,
        alpha_type: peniko::ImageAlphaType::AlphaPremultiplied,
        width: width as u32,
        height: height as u32,
    }
}

fn to_matrix(t: Affine) -> Matrix {
    let c = t.as_coeffs();
    Matrix::new_all(c[0] as f32, c[2] as f32, c[4] as f32, c[1] as f32, c[3] as f32, c[5] as f32, 0.0, 0.0, 1.0)
}

impl Plan {
    /// Effects in a view
    pub fn new() -> Self {
        Self::default()
    }

    /// How tall the tallest of its blurs' textures is
    pub fn blur_rows(&self) -> i32 {
        self.depths.iter().map(|depth| depth.shelf.y + depth.shelf.row).max().unwrap_or(0)
    }

    /// How many blurs it has
    pub fn len(&self) -> usize {
        self.depths.iter().map(|depth| depth.blurs.len()).sum()
    }

    /// Has `effect` draw `image`, with `transform` from its pixels to the
    /// scene's space
    fn patch_image(encoding: &mut Encoding, effect: &Effect, image: ImageData) {
        if let Some(Patch::Image { image: was, draw_data_offset }) = encoding.resources.patches.get_mut(effect.patch) {
            encoding.draw_data[*draw_data_offset + 1] = (image.width << 16) | (image.height & 0xFFFF);
            *was = image;
        }
    }

    fn patch(encoding: &mut Encoding, effect: &Effect, image: ImageData, transform: Affine) {
        encoding.transforms[effect.transform] = Transform::from_kurbo(&transform);
        if let Some(Patch::Image { image: was, draw_data_offset }) = encoding.resources.patches.get_mut(effect.patch) {
            encoding.draw_data[*draw_data_offset + 1] = (image.width << 16) | (image.height & 0xFFFF);
            *was = image;
        }
    }
}

/// Opaque black, as silhouettes only masks take are drawn
const BLACK: Color4f = Color4f::new(0.0, 0.0, 0.0, 1.0);
const WHITE: Color4f = Color4f::new(1.0, 1.0, 1.0, 1.0);

/// A path of the tree's being painted
struct Source {
    path: Arc<rt::Path>,
    bez: Arc<Outline>,
    /// What's filled in its place, and by what it's that moved, for a
    /// brush's stamp put where it is on the stroke its paint's laid over
    moved: Option<(*const (), Affine)>,
}

/// Builds a Vello scene of units of the tree, in device pixels of the view
pub struct Encoder<'a> {
    pub tree: &'a Tree,
    pub images: &'a HashMap<String, Img>,
    /// What only a view's drawn with, which threads encoding units don't
    /// have
    kit: Option<&'a Kit>,
    pub vello: Option<&'a mut Vello>,
    pub scene: vello::Scene,
    /// What the next fragment is encoded into
    scratch: vello::Scene,
    /// Levels coarser than the view needs images are drawn at, so they fit
    /// Vello's atlas where there are too many at the size the view needs
    pub coarser: u32,
    skia: Option<&'a ID3D12Device>,
    context: Option<&'a mut skia_safe::gpu::DirectContext>,
    paths: &'a Paths,
    /// Whether Vello draws images' own textures, see `Vello::drawable`
    drawable: bool,
    /// Skia's surfaces over the pages of the atlas used
    pages: Vec<skia_safe::Surface>,
    /// What's in perspective is drawn on first, see `ASIDE`
    aside: Option<skia_safe::Surface>,
    shelf: Shelf,
    /// The view's pixels
    view: IRect,
    m: Matrix,
    /// From what the unit's drawn to back to units
    from_post: Matrix,
    pub counts: Counts,
    pub asked: Asked,
    /// Where what it drew came out coarser for that, in the view's pixels
    pub coarse: Vec<kurbo::Rect>,
    /// The images it drew and where, in the view's pixels, by id
    #[cfg(test)]
    pub drew: Vec<(kurbo::Rect, String, u32)>,
    /// Within a blur not drawn, which takes its place among the others all
    /// the same: what's sampled from another place comes out rounded
    /// otherwise
    leaving: bool,
    /// Images views have drawn, at the levels they drew them
    pub drawn: Vec<(Name, u32)>,
    /// And how wide they showed, in device pixels
    pub shown: Vec<(Name, f32)>,
    /// Pictures found for images at a level, and the widest each was
    /// shown, for those drawn many times over, as thousands of times a tile
    /// a lookup and two copies of their keys each took milliseconds. Each
    /// is in `drawn` once
    picked: HashMap<(&'a str, u32), Option<(ImageData, u32)>>,
    widest: HashMap<&'a str, f32>,
    /// Why the view can't be drawn this way, if it can't
    pub failed: Option<String>,
    /// Pixels Skia drew into the atlas
    pub fell_back: i64,
    /// Dev tools: masks drawn as if what's in them didn't blend
    pub inexact: usize,
    /// Time Skia took drawing onto the atlas
    pub skia_took: std::time::Duration,
    /// Dev tools: what Skia drew, how many and their pixels
    pub kinds: std::collections::BTreeMap<&'static str, (u32, i64, u32)>,
    /// Cuts each thing drawn, in device pixels (see `soften`)
    soft: Option<Path>,
    /// The outline a stroke kept inside it is cut to, in the node's space
    inside: Option<Rect>,
    /// Where the stamp of a brush being painted is on its stroke
    stamp: Option<Matrix>,
    /// The soft clip to put back as each layer's popped
    /// The clip before each layer or clip, and whether Vello has a layer
    /// for it
    saved: Vec<(Option<Path>, bool, bool)>,
    /// Whether the layer it draws in started with nothing in it, so what
    /// blurs what's under it has to put the page there itself, as in a mask
    /// Figma draws in a layer (see `Tree::clips_as_box`)
    fresh: bool,
    /// Whether it draws in a layer of Figma's, see `Tree::solid_mask`
    layered: bool,
    /// How the layer that's drawn blends, where that has the only paint in it
    blended: Option<BlendMode>,
    /// Whether it draws in a see-through layer, see `Tree::idle`
    faint: bool,
    /// The node of the layer all of the unit encoded is in, and where its
    /// opacity's encoded, see `Fragment::worn`
    layer: Option<(u32, Option<usize>)>,
    /// While a fragment's encoded, the clips its unit's in that cut it,
    /// left to the view, see `Fragment::cuts`
    cuts: Option<Vec<usize>>,
    depth: u8,
    /// Encoding a fragment, for any view: nothing's cut by the view
    retained: bool,
    /// Whether it's come to a progressive blur, see `Fragment::stepped`
    stepped: bool,
    /// Set while what a background blur blurs is come to, see `Kind::Blur`
    on_page: bool,
    /// Where the glass whose node's come to shows, by its mask, and that,
    /// and whether it's in a layer of Figma's, not straight on the page
    glass: Option<(Rect, u32, bool)>,
    /// The view's pixels a unit, which images fragments draw are asked for
    /// as shown at, not as big as the fragment's ever shown
    pub px: Option<f32>,
    /// How much bigger than encoded the fragment being encoded shows
    shows: f32,
    /// Image fills' textures drawn, by key, mipmap level and Vello's id
    /// for them
    pub pictures: Vec<(Name, u32, u64)>,
    /// Drawing what casts a silhouette, in this color: every paint solid
    /// wherever it's at all, as Figma casts shadows
    cast: Option<Color4f>,
    /// Whether only the silhouette's alpha is taken, not its color
    alpha_only: bool,
    /// Whether what casts a silhouette is a luminance mask, see `paint`
    lit: bool,
    /// Whether what casts a silhouette does wherever its shape is, see
    /// `Tree::boxed_shadow`
    whole: bool,
    /// Where the blur drawn next shows, past the box it's clamped to, see
    /// `past`
    past: Option<Rect>,
    /// How see-through what's painted is made besides its paints' own, where
    /// one draw takes a layer's opacity in place of the layer
    fade: f32,
    /// Blurs in the scene, to be put in place
    pub effects: Vec<Effect>,
    /// The tree's path being painted, and Vello's copy, which `fill`
    /// simplifies once for every place it's drawn alike
    source: Option<Source>,
    /// The text being painted: where its outline is, which `fill` draws as
    /// these lines instead, its glyphs each simplified, in device pixels,
    /// and how many parts the outline had
    glyph_lines: Option<(usize, BezPath, usize)>,
    /// Where what's drawn can show, in device pixels: inside the masks
    /// it's in, so what's masked away isn't encoded at all
    within: Option<Rect>,
    /// Dev tools: how `fill` is drawing what it fills, glyphs' lines 1,
    /// their cells 2, a path's cells 3, its lines 4, as it is 5, others'
    /// lines 6, as they are 7, anything else 9
    kind: usize,
    /// What tells which way a plane faces, see `spatial::faces_away`
    facing: spatial::M4,
    /// In a plane of a composition, the planes drawn before it
    behind: Option<spatial::Behind>,
}

impl<'a> Encoder<'a> {
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tree: &'a Tree,
        images: &'a HashMap<String, Img>,
        kit: &'a Kit,
        vello: &'a mut Vello,
        paths: &'a Paths,
        drawable: bool,
        skia: &'a ID3D12Device,
        context: &'a mut skia_safe::gpu::DirectContext,
        width: i32,
        height: i32,
    ) -> Self {
        vello.begin_view();
        let scene = {
            let mut scene = std::mem::take(&mut vello.spare);
            scene.reset();
            scene
        };
        let mut encoder = Self::worker(tree, images, paths, drawable, width, height);
        (encoder.scene, encoder.kit, encoder.vello, encoder.skia, encoder.context) = (scene, Some(kit), Some(vello), Some(skia), Some(context));
        encoder
    }

    /// One for a thread encoding units, which can't draw views
    pub fn worker(tree: &'a Tree, images: &'a HashMap<String, Img>, paths: &'a Paths, drawable: bool, width: i32, height: i32) -> Self {
        Self {
            tree,
            images,
            kit: None,
            scene: vello::Scene::new(),
            scratch: vello::Scene::new(),
            coarser: 0,
            vello: None,
            skia: None,
            context: None,
            paths,
            drawable,
            pages: Vec::new(),
            aside: None,
            shelf: Shelf { width: 0, height: 0, x: 0, y: 0, row: 0 },
            view: IRect::from_wh(width, height),
            m: Matrix::default(),
            from_post: Matrix::default(),
            counts: Counts::default(),
            asked: Asked::default(),
            failed: None,
            fell_back: 0,
            soft: None,
            inside: None,
            stamp: None,
            saved: Vec::new(),
            fresh: false,
            layered: false,
            blended: None,
            faint: false,
            layer: None,
            cuts: None,
            inexact: 0,
            skia_took: std::time::Duration::ZERO,
            kinds: Default::default(),
            depth: 0,
            retained: false,
            stepped: false,
            on_page: false,
            glass: None,
            px: None,
            shows: 2.0,
            pictures: Vec::new(),
            coarse: Vec::new(),
            #[cfg(test)]
            drew: Vec::new(),
            leaving: false,
            drawn: Vec::new(),
            shown: Vec::new(),
            picked: HashMap::default(),
            widest: HashMap::default(),
            cast: None,
            alpha_only: false,
            lit: false,
            whole: false,
            past: None,
            fade: 1.0,
            effects: Vec::new(),
            source: None,
            glyph_lines: None,
            within: None,
            kind: 9,
            facing: spatial::IDENTITY,
            behind: None,
        }
    }

    /// Skia's surfaces over the pages of the atlas used, to submit
    pub fn take_pages(&mut self) -> Vec<skia_safe::Surface> {
        std::mem::take(&mut self.pages)
    }

    /// Room on the atlas for `width` by `height`, on a page and where on it
    fn room(&mut self, width: i32, height: i32) -> Option<(usize, i32, i32)> {
        loop {
            if let Some((x, y)) = self.shelf.place(width, height) {
                return Some((self.pages.len() - 1, x, y));
            }
            if self.pages.len() >= PAGES {
                return None;
            }
            let (Some(vello), Some(skia)) = (self.vello.as_deref_mut(), self.skia) else { return None };
            let tex = vello.page(skia, self.pages.len(), self.view.width(), self.view.height()).map_err(|error| log::warn!("native renderer: Vello's atlas: {error}")).ok()?;
            let mut surface = skia_safe::gpu::surfaces::wrap_backend_texture(
                self.context.as_deref_mut()?,
                &tex.backend(),
                skia_safe::gpu::SurfaceOrigin::TopLeft,
                1,
                skia_safe::ColorType::RGBA8888,
                None,
                None,
            )?;
            surface.canvas().clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
            self.pages.push(surface);
            self.shelf = Shelf { width: tex.width, height: tex.height, x: 0, y: 0, row: 0 };
            #[cfg(test)]
            if let from @ 1.. = SHELF_FROM.load(std::sync::atomic::Ordering::Relaxed) {
                self.shelf.place(from, 1);
            }
        }
    }

    /// Clear and at least `width` by `height`, see `ASIDE`
    fn aside(&mut self, width: i32, height: i32) -> Option<skia_safe::Surface> {
        let had = self.aside.as_ref().map_or((0, 0), |aside| (aside.width(), aside.height()));
        if had.0 < width || had.1 < height {
            let info = skia_safe::ImageInfo::new((width.max(had.0), height.max(had.1)), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
            self.aside = skia_safe::gpu::surfaces::render_target(self.context.as_deref_mut()?, skia_safe::gpu::Budgeted::Yes, &info, 1, skia_safe::gpu::SurfaceOrigin::TopLeft, None, false, false);
        }
        let mut aside = self.aside.clone()?;
        aside.canvas().clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
        Some(aside)
    }

    fn fail(&mut self, why: impl Into<String>) {
        if self.failed.is_none() {
            self.failed = Some(why.into());
        }
    }

    fn scale(&self) -> f32 {
        let m = &self.m;
        m.scale_x().hypot(m.skew_y()).max(m.skew_x().hypot(m.scale_y()))
    }

    /// `bounds`, in the current space, as whole device pixels inside the view
    fn device(&self, bounds: Rect) -> Option<IRect> {
        let device: IRect = self.m.map_rect(bounds).0.round_out();
        let device = device.with_outset((1, 1));
        if self.retained {
            return (!device.is_empty()).then_some(device);
        }
        IRect::intersect(&device, &self.view)
    }

    /// A layer over `bounds`, which only bound what's in it, so are whole
    /// pixels, not an edge that's smoothed. Under a soft clip, the layer's
    /// cut by that too, as what's in it is drawn alone
    #[track_caller]
    fn push(&mut self, mode: BlendMode, alpha: f32, bounds: Rect) -> bool {
        count_layer();
        let Some(device) = self.device(bounds) else { return false };
        SIZES[14].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        SIZES[if mode == BlendMode::default() { 18 } else { 19 }].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        match self.soft.take() {
            Some(soft) => {
                // A mask's DestIn layer only clears inside its own bounds, so
                // what's outside them is cut here
                let rect = Path::rect(Rect::from(device), None);
                let shape = Path::op(&soft, &rect, skia_safe::PathOp::Intersect).unwrap_or(rect);
                self.scene.push_layer(fill_of(&shape), mode, alpha, Affine::IDENTITY, &read(&shape));
                self.saved.push((Some(soft), true, self.fresh));
            }
            None => {
                let rect = kurbo::Rect::new(device.left as f64, device.top as f64, device.right as f64, device.bottom as f64);
                self.scene.push_layer(Fill::NonZero, mode, alpha, Affine::IDENTITY, &rect);
                if mode.mix != Mix::Normal {
                    self.covers();
                }
                self.saved.push((None, true, self.fresh));
            }
        }
        self.fresh |= !copies(mode);
        true
    }

    /// Has it known that the layer just begun covers all that's drawn in it
    fn covers(&mut self) {
        if let [.., blend, _] = self.scene.encoding_mut().draw_data.as_mut_slice() {
            *blend |= COVERS;
        }
    }

    /// A layer over `bounds` that goes over what's under it as it is, for
    /// something that draws no further than `reach`
    #[track_caller]
    fn push_over(&mut self, bounds: Rect, reach: Option<Rect>) -> bool {
        let covers = self.soft.is_none() && reach.and_then(|reach| self.device(reach)).is_some_and(|reach| self.device(bounds).is_some_and(|bounds| skia_safe::Contains::contains(&bounds, reach)));
        let pushed = self.push(BlendMode::default(), 1.0, bounds);
        if pushed && covers {
            self.covers();
        }
        pushed
    }

    /// How far node `id` draws at most, where that's known: blurs in it draw
    /// a little further than they're told to
    fn reach(&self, id: u32) -> Option<Rect> {
        let info = Some(self.tree.info(id)).filter(|info| !info.spreads)?;
        info.bounds.into_iter().chain(info.reach).reduce(Rect::join2)
    }

    /// A layer over `shape`, a path in device pixels, whose edge is smoothed
    /// as a fill's, and cut by the soft clip too as `push`'s is
    #[track_caller]
    fn push_shaped(&mut self, mode: BlendMode, shape: Path) -> bool {
        count_layer();
        SIZES[14].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        SIZES[if mode == BlendMode::default() { 18 } else { 19 }].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let soft = self.soft.take();
        let shape = match &soft {
            Some(soft) => Path::op(soft, &shape, skia_safe::PathOp::Intersect).unwrap_or(shape),
            None => shape,
        };
        self.scene.push_layer(fill_of(&shape), mode, 1.0, Affine::IDENTITY, &read(&shape));
        self.saved.push((soft, true, self.fresh));
        self.fresh |= !copies(mode);
        true
    }

    /// Clipped to where `shape`, in device pixels, isn't inside `device`,
    /// where there's no soft clip. False where there is
    #[track_caller]
    fn clip_outside(&mut self, shape: &Path, device: IRect) -> bool {
        count_layer();
        if self.soft.is_some() {
            return false;
        }
        let around = kurbo::Rect::new(device.left as f64, device.top as f64, device.right as f64, device.bottom as f64);
        self.scene.push_clip_layer_outside(fill_of(shape), Affine::IDENTITY, &read(shape), around);
        SIZES[15].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.saved.push((None, true, self.fresh));
        true
    }

    /// Clipped to `device`, a path in device pixels, and any soft clip
    #[track_caller]
    fn clip(&mut self, device: Path) {
        count_layer();
        let _t = timer(10);
        let saved = self.soft.take();
        let shape = match &saved {
            Some(soft) => Path::op(soft, &device, skia_safe::PathOp::Intersect).unwrap_or(device),
            None => device,
        };
        self.scene.push_clip_layer(fill_of(&shape), Affine::IDENTITY, &read(&shape));
        SIZES[15].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.saved.push((saved, true, self.fresh));
    }

    fn pop(&mut self) {
        let Some((soft, layer, fresh)) = self.saved.pop() else { return };
        self.fresh = fresh;
        if layer {
            self.scene.pop_layer();
        }
        self.soft = soft;
    }

    /// What's drawn from now on is cut by `device` too, a path in device
    /// pixels, each thing on its own, as a clip of Vello's would draw what's
    /// in it alone, where what blends wouldn't reach what's under it.
    /// Returns the soft clip before, to put back
    fn soften(&mut self, device: Path) -> Option<Path> {
        let was = self.soft.clone();
        self.soft = Some(match &was {
            Some(soft) => Path::op(soft, &device, skia_safe::PathOp::Intersect).unwrap_or(device),
            None => device,
        });
        was
    }

    /// A fill, cut by the soft clip if there is one
    fn fill<'b>(&mut self, style: Fill, transform: Affine, brush: impl Into<peniko::BrushRef<'b>>, brush_transform: Option<Affine>, shape: &impl kurbo::Shape) {
        // Small, it's drawn with fewer lines no further than this from it,
        // in device pixels for fragments' largest zoom
        let tolerance = if self.stamp.is_some() { STAMP_TOLERANCE } else { KEPT_TOLERANCE };
        let simple_timer = timer(2);
        // Cells a quarter of a pixel as it's shown, as Vello's samples are
        let cells = if self.retained { 8.0 } else { 4.0 };
        let shape_at = shape as *const _ as *const ();
        let brush: peniko::BrushRef<'b> = brush.into();
        // What the brush is drawn by stays as it was, wherever the shape's
        // drawn from
        let brush_at = |at: Affine| match brush {
            peniko::BrushRef::Solid(_) => None,
            _ => Some(at.inverse() * transform * brush_transform.unwrap_or(Affine::IDENTITY)),
        };
        // A text's glyphs, each simplified for its size alone, in device
        // pixels
        if let Some((outline, lines, had)) = self.glyph_lines.take() {
            if outline == shape_at as usize {
                let many = lines.elements().len();
                let bounds = if many > RUNS_FROM { kurbo::Shape::bounding_box(&lines) } else { kurbo::Rect::ZERO };
                let small = small_runs(lines.elements().iter().copied(), &[], Spot::NONE, many, bounds, style, cells);
                drop(simple_timer);
                self.kind = if small.is_some() { 2 } else { 1 };
                self.fill_shape(style, Affine::IDENTITY, brush, brush_at(Affine::IDENTITY), small.as_ref().unwrap_or(&lines));
                self.kind = 9;
                self.glyph_lines = Some((outline, lines, had));
                return;
            }
            self.glyph_lines = Some((outline, lines, had));
        }
        // A path of the tree's, simplified once for every place it's drawn
        // at this size and turn
        let source = self.source.as_ref().filter(|source| source.moved.map_or(std::ptr::addr_eq(Arc::as_ptr(&source.bez), shape_at), |(at, _)| at == shape_at));
        let (made, moved, kinds) = match source {
            Some(source) => {
                let c = (transform * source.moved.map_or(Affine::IDENTITY, |(_, by)| by)).as_coeffs();
                (simple(&source.path, &*source.bez, Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0]), tolerance, false), kurbo::Vec2::new(c[4], c[5]), [3, 4, 5])
            }
            None => {
                #[cfg(test)]
                // More than a box, which is no work
                if shape.path_elements(0.1).nth(5).is_some() {
                    MADE_EACH_TIME.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                let made = match shape.as_path_slice() {
                    Some(parts) => simplified(parts, transform, tolerance, SIMPLIFY_MOST, false),
                    None => simplified(shape.to_path(0.1).elements(), transform, tolerance, SIMPLIFY_MOST, false),
                };
                (made, kurbo::Vec2::ZERO, [6, 6, 7])
            }
        };
        let small = made.as_ref().and_then(|(lines, had)| {
            let (contours, boxes) = lines.apart(moved);
            small_runs(contours.clone(), boxes, contours.place, lines.len(), lines.bounds + moved, style, cells).filter(|small| small.elements().len() < *had)
        });
        drop(simple_timer);
        match (small, made) {
            (Some(small), _) => {
                self.kind = kinds[0];
                self.fill_shape(style, Affine::IDENTITY, brush, brush_at(Affine::IDENTITY), &small)
            }
            (None, Some((lines, had))) if lines.len() < had => {
                self.kind = kinds[1];
                let moved = Affine::translate(moved);
                self.fill_shape(style, moved, brush, brush_at(moved), &lines)
            }
            _ => {
                self.kind = kinds[2];
                self.fill_shape(style, transform, brush, brush_transform, shape)
            }
        }
        self.kind = 9;
    }

    /// A text's glyphs, each simplified for its size as `fill` does, in
    /// device pixels, with how many parts they had. None where they're too
    /// big on screen to be made fewer
    fn small_glyphs(&self, glyphs: &rt::GlyphGeometry) -> Option<(BezPath, usize)> {
        let text = affine(&self.m);
        let scale = text.determinant().abs().sqrt();
        let biggest = glyphs.glyphs.iter().filter(|glyph| glyph.path.is_some()).map(|glyph| glyph.font_size.unwrap_or(1.0)).fold(0.0f32, f32::max) as f64;
        // Glyphs reach a little past their size
        if biggest <= 0.0 || biggest * scale * 1.5 > 64.0 {
            return None;
        }
        let tolerance = KEPT_TOLERANCE;
        let (mut out, mut had) = (BezPath::new(), 0);
        for glyph in &glyphs.glyphs {
            let Some(path) = &glyph.path else { continue };
            let at = text * affine(&glyph.matrix());
            let c = at.as_coeffs();
            let (linear, moved) = (Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0]), kurbo::Vec2::new(c[4], c[5]));
            let bez = self.paths.path(path);
            let parts = bez.len();
            had += parts;
            match simple(path, &*bez, linear, tolerance, true) {
                Some(made) if made.0.len() < parts => out.extend(made.0.elements(moved)),
                _ => out.extend(kurbo::Shape::path_elements(&*bez, 0.1).map(|element| at * element)),
            }
        }
        Some((out, had))
    }

    fn fill_shape<'b>(&mut self, style: Fill, transform: Affine, brush: impl Into<peniko::BrushRef<'b>>, brush_transform: Option<Affine>, shape: &impl kurbo::Shape) {
        let _t = timer(3);
        if super::switched!("LIGMA_NATIVE_VELLO_SIZES") {
            let b = transform.transform_rect_bbox(shape.bounding_box());
            let size = b.width().max(b.height());
            let bucket = [0.25, 1.0, 4.0, 16.0, 64.0, 256.0].iter().position(|&edge| size < edge).unwrap_or(6);
            let segments = shape.path_elements(0.1).count() as u64;
            SIZES[bucket * 2].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            SIZES[bucket * 2 + 1].fetch_add(segments, std::sync::atomic::Ordering::Relaxed);
            let mut lines = 0u64;
            kurbo::flatten(shape.path_elements(0.1).map(|element| transform * element), 0.25, |element| {
                if !matches!(element, kurbo::PathEl::MoveTo(_)) {
                    lines += 1;
                }
            });
            KINDS[self.kind * 2].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            KINDS[self.kind * 2 + 1].fetch_add(lines, std::sync::atomic::Ordering::Relaxed);
        }
        match &self.soft {
            Some(soft) => {
                SIZES[16].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.scene.push_clip_layer(fill_of(soft), Affine::IDENTITY, &read(soft));
                self.scene.fill(style, transform, brush, brush_transform, shape);
                self.scene.pop_layer();
            }
            None => self.scene.fill(style, transform, brush, brush_transform, shape),
        }
    }

    /// Unit `place`, whose corner is at `origin`, as a fragment of `level`
    pub fn fragment(&mut self, place: &Place, origin: (f32, f32), level: i32) -> Fragment {
        let scale = 2f32.powi(level);
        self.shows = self.px.map_or(2.0, |px| (px / scale).clamp(1.0, 2.0));
        let mut post = Matrix::scale((scale, scale));
        post.pre_translate((-origin.0, -origin.1));
        let scene = std::mem::replace(&mut self.scene, std::mem::take(&mut self.scratch));
        let (asked, counts, pictures) = (std::mem::take(&mut self.asked), std::mem::take(&mut self.counts), std::mem::take(&mut self.pictures));
        let effects = std::mem::take(&mut self.effects);
        self.retained = true;
        self.stepped = false;
        self.cuts = Some(Vec::new());
        let worn = self.tree.worn(place);
        self.layer = worn.as_ref().map(|worn| (worn.node, None));
        self.place(place, &post);
        let at = self.layer.take().and_then(|(_, at)| at);
        let worn = worn.filter(|worn| at.is_some() || matches!(worn.by, tree::Wear::Blur(_))).map(|worn| (worn.what, at));
        let cuts = self.cuts.take().unwrap_or_default();
        let soft = self.tree.info(place.id).blends;
        self.retained = false;
        let mut made = std::mem::replace(&mut self.scene, scene);
        // Most have one, in room for four
        self.effects.shrink_to_fit();
        let fragment = Fragment {
            // Kept for as long as the view shows it, so a copy with no room
            // left in it, the room it grew to for the next
            scene: made.fitted(),
            level,
            origin,
            asked: Arc::new(std::mem::replace(&mut self.asked, asked)),
            counts: std::mem::replace(&mut self.counts, counts),
            pictures: std::mem::replace(&mut self.pictures, pictures),
            effects: std::mem::replace(&mut self.effects, effects),
            cuts,
            soft,
            worn,
            stepped: None,
        };
        let fragment = Fragment { stepped: self.stepped.then(|| paths_of(&fragment.scene, &fragment.effects)), ..fragment };
        made.reset();
        self.scratch = made;
        fragment
    }

    /// Unit `place`, drawn with `post` after its own matrix
    pub fn place(&mut self, place: &Place, post: &Matrix) {
        self.m = *post;
        self.from_post = post.invert().unwrap_or_default();
        let info = self.tree.info(place.id);
        let soft = info.blends;
        // Where it draws, a pixel out for its edges' antialiasing
        let drawn = info.bounds.map(|bounds| Matrix::concat(post, &place.at).map_rect(bounds).0.with_outset((1.0, 1.0)));
        let was = self.soft.clone();
        let fresh = self.fresh;
        self.fresh |= place.clips.iter().any(|(.., alone)| *alone);
        let mut clips = 0;
        for (index, (fill, at, alone)) in place.clips.iter().enumerate() {
            if let Some(outline) = self.tree.outline(*fill) {
                let device = outline.with_transform(&Matrix::concat(post, at));
                // One around all it draws cuts nothing, and each clip takes
                // Vello a layer, but under glass or a background blur in a
                // mask Figma draws in a layer of its own is only what's in it
                if !(*alone && info.on_page) && drawn.is_some_and(|drawn| device.conservatively_contains_rect(drawn)) {
                    continue;
                }
                if soft {
                    self.soften(device);
                } else if let Some(cuts) = &mut self.cuts {
                    cuts.push(index);
                } else {
                    self.clip(device);
                    clips += 1;
                }
            }
        }
        self.m = Matrix::concat(post, &place.at);
        self.draw(place.id);
        for _ in 0..clips {
            self.pop();
        }
        self.soft = was;
        self.fresh = fresh;
    }

    fn draw(&mut self, id: u32) {
        if self.depth >= tree::DEPTH || self.failed.is_some() {
            return;
        }
        let _all = (self.depth == 0).then(|| timer(0));
        let clone = timer(1);
        let Some(node) = self.tree.node(id).cloned() else { return };
        drop(clone);
        let info = self.tree.info(id);
        let Some(bounds) = self.past.take().or(info.bounds) else { return };
        // A fragment's shown up to twice as big as it's encoded
        let least = if self.retained { 0.25 } else { 0.5 };
        if bounds.width().max(bounds.height()) * self.scale() < least {
            return;
        }
        if !self.retained && !Rect::intersects2(&self.m.map_rect(bounds).0, &Rect::from(self.view)) {
            return;
        }
        if self.within.is_some_and(|within| !Rect::intersects2(&self.m.map_rect(bounds).0, &within)) {
            return;
        }
        // What blends under a perspective, which Skia draws, blends with
        // what's under it as far as this, so Skia draws all of this
        if info.alone && self.cast.is_none() {
            let facing = self.facing;
            return self.fall_back(
                PERSPECTIVE,
                info.blends,
                bounds,
                Some(id),
                Box::new(move |drawer| {
                    drawer.facing = facing;
                    drawer.draw(id);
                }),
            );
        }
        // What moves or repeats what's in it shows it outside where it is
        let within = self.within;
        if !tree::keeps_place(node.op) {
            self.within = None;
        }
        self.depth += 1;
        self.op(&node, id, bounds);
        self.depth -= 1;
        self.within = within;
    }

    fn with(&mut self, transform: Option<&rt::Transform>, f: impl FnOnce(&mut Self)) {
        let was = self.m;
        if let Some(transform) = transform {
            self.m = Matrix::concat(&self.m, &rt::to_matrix(transform));
        }
        f(self);
        self.m = was;
    }

    fn op(&mut self, node: &Node, id: u32, bounds: Rect) {
        let ext = node.ext();
        match node.op {
            Op::Group => {
                for &child in &node.children {
                    self.draw(child);
                }
            }
            Op::StaticTransformBinding => {
                let Some(child) = node.child else { return };
                self.with(Some(&node.transform.unwrap_or(rt::IDENTITY)), |this| this.draw(child));
            }
            Op::Fill => {
                self.counts.native += 1;
                let Some(geometry) = &node.geometry else { return };
                let Some(path) = &geometry.path else { return };
                let (skia, bez) = (self.tree.skia_path(path), self.paths.path(path));
                let was = self.source.replace(Source { path: path.clone(), bez: bez.clone(), moved: None });
                self.with(Some(&node.transform.unwrap_or(rt::IDENTITY)), |this| this.paints(node, &geometry.paints, &skia, &*bez));
                self.source = was;
            }
            Op::FillStroke | Op::ScatterBrushFill | Op::ScatterBrushFillStroke => {
                self.counts.native += 1;
                let instances: Vec<Matrix> =
                    if ext.instance_transforms.is_empty() { vec![Matrix::default()] } else { ext.instance_transforms.iter().map(rt::to_matrix).collect() };
                if let Some(geometry) = tree::stamped_as_one(self.images, node).filter(|_| self.cast.is_none()) {
                    return self.with(Some(&node.transform.unwrap_or(rt::IDENTITY)), |this| this.stamped(node, geometry, &instances));
                }
                for instance in instances {
                    self.with(Some(&node.transform.unwrap_or(rt::IDENTITY)), |this| {
                        this.m = Matrix::concat(&this.m, &instance);
                        let was = std::mem::replace(&mut this.stamp, (node.op != Op::FillStroke).then_some(instance));
                        this.fill_stroke(node);
                        this.stamp = was;
                    });
                }
            }
            Op::FillGlyphs => {
                self.counts.native += 1;
                let Some(glyphs) = &ext.painted_glyph_geometry else { return };
                let glyph_timer = timer(6);
                let mut outline = skia_safe::PathBuilder::new();
                for glyph in &glyphs.glyphs {
                    let Some(path) = &glyph.path else { continue };
                    outline.add_path(&self.tree.skia_path(path).with_transform(&glyph.matrix()), None);
                }
                let outline = outline.detach();
                let shape = bez(&outline);
                drop(glyph_timer);
                self.with(Some(&node.transform.unwrap_or(rt::IDENTITY)), |this| {
                    let was = this.glyph_lines.take();
                    this.glyph_lines = this.small_glyphs(glyphs).map(|(lines, had)| (&shape as *const BezPath as usize, lines, had));
                    this.paints(node, &glyphs.paints, &outline, &shape);
                    this.glyph_lines = was;
                });
            }
            Op::Blend => {
                let Some(child) = node.child else { return };
                // A silhouette is solid however see-through what casts it
                if self.cast.is_some() {
                    return self.draw(child);
                }
                let opacity = node.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
                if opacity <= 0.0 {
                    return;
                }
                let within = self.tree.info(child);
                let through = tree::pass_through(node.blend_mode);
                // Where nothing in it blends, a layer of its own keeps it as
                // it's drawn without one, and one draw in it is as see-through
                // with the layer's opacity taken by its paint
                let alone = !tree::blends(node.blend_mode) && !within.blends;
                if (alone || through) && opacity >= OPAQUE {
                    self.draw(child);
                    return;
                }
                if alone && fades(self.tree, child) {
                    let faded = self.fade * opacity;
                    let was = std::mem::replace(&mut self.fade, faded);
                    self.draw(child);
                    self.fade = was;
                    return;
                }
                SIZES[6].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if mix(node.blend_mode).is_none() && through && !within.blends && tree::single_draw(self.tree, child) {
                    SIZES[7].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                if mix(node.blend_mode).is_some() {
                    SIZES[8].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                let mode = match mix(node.blend_mode) {
                    Some(mode) => mode,
                    // What's in a layer that passes through blends with
                    // what's under that, and is in place of it as a
                    // background blur is, by as much of it as the layer's
                    // opaque
                    None if through && (within.on_page || within.blends) => REPLACE_COPY,
                    None => BlendMode::default(),
                };
                let was = (std::mem::replace(&mut self.layered, true), self.faint);
                self.faint |= through;
                let before = self.scene.encoding().draw_data.len();
                if self.push(mode, opacity, bounds) {
                    let after = self.scene.encoding().draw_data.len();
                    // A layer is its blend mode, then its opacity
                    if let Some((_, at)) = self.layer.as_mut().filter(|(layer, _)| *layer == id && after == before + 2 && opacity < OPAQUE) {
                        *at = Some(after - 1);
                    }
                    // Figma has a fill's only paint blend by its layer and by
                    // itself, where nothing's under it to blend with
                    self.blended = mix(node.blend_mode).filter(|_| tree::single_draw(self.tree, child));
                    self.draw(child);
                    self.blended = None;
                    self.pop();
                }
                (self.layered, self.faint) = was;
            }
            Op::Mask => self.mask(node, id, bounds),
            Op::Blur => self.blur(node, id, bounds),
            Op::HardMaskWithColor => {
                let Some(alpha) = node.alpha_node else { return };
                if self.cast.is_some() {
                    return self.draw(alpha);
                }
                let shade = draw::solid_color(tree::rgba(node.color.unwrap_or_default()), 1.0);
                // A silhouette drawn at once comes out the same colored as
                // it's drawn, as a text's shadow is, without a layer each
                if tree::single_draw(self.tree, alpha) {
                    self.cast = Some(shade);
                    self.draw(alpha);
                    self.cast = None;
                    return;
                }
                SIZES[10].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if !self.push_over(bounds, self.reach(alpha)) {
                    return;
                }
                self.cast = Some(BLACK);
                self.alpha_only = true;
                self.draw(alpha);
                (self.cast, self.alpha_only) = (None, false);
                if self.push(BlendMode::new(Mix::Normal, Compose::SrcIn), 1.0, bounds) {
                    self.tint(bounds, shade);
                    self.pop();
                }
                self.pop();
            }
            // What makes noise or grain, which silhouettes don't take
            Op::Noise | Op::Grain if self.cast.is_some() => {
                if let Some(child) = node.child {
                    self.draw(child);
                }
            }
            Op::CustomEffect if self.cast.is_none() && self.custom_effect(id) => {}
            Op::Glass if self.cast.is_none() => self.glass(node, id, bounds),
            // Effects that haven't run, drawn as what's in them, as Skia
            // draws them
            Op::CustomEffect | Op::CustomEffectFill | Op::Glass => {
                self.counts.approximate += 1;
                for child in node.child.into_iter().chain(node.children.iter().copied()) {
                    self.draw(child);
                }
            }
            // A plane in flat content is that content, and where facing's
            // told from if it says so
            Op::SpatialPlane => {
                let Some(content) = ext.spatial_plane_content_id else { return };
                let was = self.facing;
                if ext.spatial_plane_resets_facing {
                    self.facing = spatial::IDENTITY;
                }
                self.plane(content, ext.spatial_plane_blend_mode);
                self.facing = was;
            }
            Op::SpatialTransform | Op::SpatialComposition => self.spatial(id, bounds),
            Op::Metadata if spatial::hides_back(node) && spatial::faces_away(&self.facing) => {}
            Op::Noise | Op::Grain => self.filter(node, id, bounds),
            _ => {
                for child in node.child.into_iter().chain(node.children.iter().copied()) {
                    self.draw(child);
                }
            }
        }
    }

    /// A plane's `content`, alone where something in it blends, so that
    /// reaches no further than the plane, which is put down with `blend`
    fn plane(&mut self, content: u32, blend: Option<rt::BlendMode>) {
        let info = self.tree.info(content);
        let Some(bounds) = info.bounds else { return };
        if self.cast.is_some() || !(info.blends || tree::blends(blend)) {
            return self.draw(content);
        }
        if self.push(mix(blend).unwrap_or_default(), 1.0, bounds) {
            self.draw(content);
            self.pop();
        }
    }

    /// 3D node `id`, reached from flat content: its planes back to front,
    /// each its content drawn through the plane's matrix, inside the lines
    /// other planes cut it along. With a perspective, which Vello has no
    /// matrix for, Skia draws it
    fn spatial(&mut self, id: u32, bounds: Rect) {
        let plan = self.tree.plan(id);
        if !plan.affine {
            let blends = self.cast.is_none() && self.tree.info(id).blends;
            return self.fall_back(PERSPECTIVE, blends, bounds, Some(id), Box::new(move |drawer| drawer.draw(id)));
        }
        let apart = plan.apart && self.cast.is_none();
        if apart && !self.push(BlendMode::default(), 1.0, bounds) {
            return;
        }
        let m = Matrix::concat(&self.m, &Matrix::translate(plan.origin));
        let was = self.behind.take();
        for (drawn, layer) in plan.layers.iter().enumerate() {
            self.behind = spatial::Behind::under(&plan, drawn, m, was.as_ref());
            self.plan_layer(layer, &m);
        }
        self.behind = was;
        if apart {
            self.pop();
        }
    }

    /// `layer` of a plan that `m` places
    fn plan_layer(&mut self, layer: &spatial::Layer, m: &Matrix) {
        let (was, facing) = (self.m, self.facing);
        self.m = *m;
        let mut cut = false;
        if !layer.cuts.is_empty() {
            let pixel = 1.0 / self.scale().max(1e-6);
            let Some(points) = spatial::cut(layer.bounds.with_outset((2.0 * pixel, 2.0 * pixel)), &layer.cuts, pixel as f64) else {
                self.m = was;
                return;
            };
            let points: Vec<skia_safe::Point> = points.into_iter().map(skia_safe::Point::from).collect();
            self.clip(Path::polygon(&points, true, None, None).with_transform(m));
            cut = true;
        }
        self.m = Matrix::concat(m, &layer.to);
        self.facing = layer.facing;
        self.plane(layer.content, layer.blend);
        (self.m, self.facing) = (was, facing);
        if cut {
            self.pop();
        }
    }

    /// The planes under `node`, as `Drawer::composited` in tree.rs
    fn composited(&self, node: &Node) -> Option<spatial::Behind> {
        self.behind.as_ref().filter(|_| self.cast.is_none()).and_then(|behind| behind.of(node))
    }

    /// `geometry` of `node` with its paints
    fn painted(&mut self, node: &Node, geometry: &rt::Geometry) {
        let Some(path) = &geometry.path else { return };
        let (skia, bez) = (self.tree.skia_path(path), self.paths.path(path));
        let laid = self.stamp.filter(|_| tree::laid(&geometry.paints)).and_then(|stamp| Some((stamp, stamp.invert()?)));
        if let Some((stamp, back)) = laid {
            let mut moved = kurbo::Shape::to_path(&*bez, 0.1);
            let by = affine(&stamp);
            moved.apply_affine(by);
            let inside = self.inside;
            self.inside = inside.map(|inside| stamp.map_rect(inside).0);
            let laid = Matrix::concat(&self.m, &back);
            let was = self.source.replace(Source { path: path.clone(), bez: bez.clone(), moved: Some((std::ptr::from_ref(&moved).cast(), by)) });
            let m = std::mem::replace(&mut self.m, laid);
            self.paints(node, &geometry.paints, &skia.with_transform(&stamp), &moved);
            (self.m, self.source, self.inside) = (m, was, inside);
            return;
        }
        let was = self.source.replace(Source { path: path.clone(), bez: bez.clone(), moved: None });
        self.paints(node, &geometry.paints, &skia, &*bez);
        self.source = was;
    }

    /// The paints of brush stroke `node` over all its stamps at once
    fn stamped(&mut self, node: &Node, geometry: &rt::Geometry, stamps: &[Matrix]) {
        let Some(path) = &geometry.path else { return };
        let (stamp, bez) = (self.tree.skia_path(path), self.paths.path(path));
        let bounds = stamps.iter().map(|by| by.map_rect(*stamp.bounds()).0).reduce(Rect::join2).unwrap_or_default();
        let Some((cover_skia, cover)) = self.covering(&bounds) else { return };
        for paints in tree::sharing_an_edge(&geometry.paints) {
            if !self.push(mix(paints[0].blend_mode).unwrap_or_default(), 1.0, bounds) {
                continue;
            }
            let was = (self.stamp.replace(Matrix::default()), self.source.replace(Source { path: path.clone(), bez: bez.clone(), moved: None }));
            for by in stamps {
                self.fill(fill_of(&stamp), affine(&Matrix::concat(&self.m, by)), color(Color4f::new(0.0, 0.0, 0.0, 1.0)), None, &*bez);
            }
            (self.stamp, self.source) = was;
            if self.push(BlendMode::new(Mix::Normal, Compose::SrcIn), 1.0, bounds) {
                for paint in paints {
                    let plain = rt::Paint { blend_mode: None, ..paint.as_ref().clone() };
                    self.paint(node, &plain, &cover_skia, &cover);
                }
                self.pop();
            }
            self.pop();
        }
    }

    fn fill_stroke(&mut self, node: &Node) {
        let fills = |this: &mut Self| {
            for geometry in &node.fill_geometries {
                this.painted(node, geometry);
            }
        };
        let strokes = |this: &mut Self| {
            for geometry in &node.stroke_geometries {
                this.painted(node, geometry);
            }
        };
        let stroked = node.stroke_geometries.iter().any(|g| !g.paints.is_empty());
        // An outside stroke under fills that hide all of what's inside it
        // needs no clip, whose edge would meet the fill's and leave a seam
        // of what's beneath where both cover part of a pixel
        if stroked && node.stroke_mode == Some(rt::StrokeMask::Outside) && self.fills_hide(node) {
            strokes(self);
            return fills(self);
        }
        fills(self);
        if !stroked {
            return;
        }
        let outline_timer = timer(7);
        let outlines: Vec<Path> = node.fill_geometries.iter().filter_map(|g| g.path.as_ref()).map(|path| self.tree.skia_path(path)).collect();
        let outline = match outlines.as_slice() {
            [] => None,
            [one] => Some(one.clone()),
            [first, rest @ ..] => Some(rest.iter().fold(first.clone(), |all, path| all.op(path, skia_safe::PathOp::Union).unwrap_or(all))),
        };
        drop(outline_timer);
        match (node.stroke_mode, outline) {
            (Some(rt::StrokeMask::Inside), Some(outline)) => {
                let device = outline.with_transform(&self.m);
                let inside = self.inside.replace(*outline.bounds());
                if self.cast.is_none() && node.stroke_geometries.iter().any(|g| g.paints.iter().any(|paint| tree::blends(paint.blend_mode))) {
                    let was = self.soften(device);
                    strokes(self);
                    self.soft = was;
                } else {
                    self.clip(device);
                    strokes(self);
                    self.pop();
                }
                self.inside = inside;
            }
            (Some(rt::StrokeMask::Outside), Some(outline)) => {
                // Kept where the outline isn't, as a clip to its outside
                let bounds = node.stroke_geometries.iter().filter_map(|g| g.path.as_ref()).map(|path| self.tree.skia_path(path).bounds().with_outset((1.0, 1.0))).fold(Rect::new_empty(), |all, b| {
                    let mut all = all;
                    all.join(b);
                    all
                });
                SIZES[12].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let blends = self.cast.is_none() && node.stroke_geometries.iter().any(|g| g.paints.iter().any(|paint| tree::blends(paint.blend_mode)));
                if let Some(device) = self.device(bounds) {
                    let shape = outline.with_transform(&self.m);
                    if blends {
                        // What blends is cut each on its own, as Skia's clip
                        // cuts it, where in a layer it'd blend with nothing
                        if let Some(out) = outside(&shape, device) {
                            let was = self.soften(out);
                            strokes(self);
                            self.soft = was;
                            return;
                        }
                    } else if let Some(n) = self.push_clips(vec![(shape, true)], device) {
                        SIZES[13].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        strokes(self);
                        for _ in 0..n {
                            self.pop();
                        }
                        return;
                    }
                }
                if !self.push(BlendMode::default(), 1.0, bounds) {
                    return;
                }
                strokes(self);
                if self.push(BlendMode::new(Mix::Normal, Compose::DestOut), 1.0, bounds) {
                    let shape = read(&outline);
                    self.fill(fill_of(&outline), affine(&self.m), AlphaColor::<Srgb>::new([0.0, 0.0, 0.0, 1.0]), None, &shape);
                    self.pop();
                }
                self.pop();
            }
            _ => strokes(self),
        }
    }

    /// Whether `node`'s fills hide anything drawn under them inside its
    /// outline: each of its shapes has a paint that's opaque all over, or
    /// solid in a silhouette drawn opaque, and its strokes don't blend
    fn fills_hide(&mut self, node: &Node) -> bool {
        if node.fill_geometries.is_empty() {
            return false;
        }
        match self.cast {
            Some(cast) if cast.a >= 1.0 => {}
            Some(_) => return false,
            None if node.stroke_geometries.iter().any(|g| g.paints.iter().any(|paint| tree::blends(paint.blend_mode))) => return false,
            None => {}
        }
        let cast = self.cast.is_some();
        node.fill_geometries.iter().all(|g| {
            g.path.is_some()
                && g.paints.iter().any(|paint| {
                    let kind = paint.kind.unwrap_or(PaintType::Solid);
                    let opacity = paint.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
                    if cast {
                        return g.path.as_ref().is_some_and(|path| self.silhouette(node, paint, kind, opacity, self.tree.skia_path(path).bounds()) == Some(true));
                    }
                    self.hides(paint)
                })
        })
    }

    /// Custom effect node `id` as its effects drew it, as tree.rs draws
    /// it: what they drew covers the box they ran over. Till they've run
    /// again, what they drew for it before stands in. False where they
    /// haven't drawn it
    fn custom_effect(&mut self, id: u32) -> bool {
        let Some(effect) = self.tree.custom_effect(id) else { return false };
        let m = Matrix::concat(&self.m, &effect.to);
        let was = std::mem::replace(&mut self.m, m);
        let Picture::Drawn(brush, local, key, width) = self.effect_drawn(&effect, 1.0) else {
            self.m = was;
            return false;
        };
        let at = local.transform_rect_bbox(kurbo::Rect::new(0.0, 0.0, 1.0, 1.0));
        let patches = self.scene.encoding().resources.patches.len();
        let transforms = self.scene.encoding().transforms.len();
        self.fill(Fill::NonZero, affine(&self.m), &peniko::Brush::Image(brush), Some(local), &at);
        let skia = Path::rect(Rect::new(at.x0 as f32, at.y0 as f32, at.x1 as f32, at.y1 as f32), None);
        if let Some(at) = self.image_drawn(patches, transforms, Some(affine(&self.m) * local), Kind::Image { key, width, brush: None, casts: false }, &skia) {
            self.scene.encoding_mut().draw_data[at] |= SMOOTHED;
        }
        self.m = was;
        self.counts.native += 1;
        true
    }

    /// What `effect` drew, as an image over the box it covers in the space
    /// drawn in now, or till it's run again, what it drew before. Asks for
    /// it to run where it hasn't, or for a sharper copy
    fn effect_drawn(&mut self, effect: &tree::CustomEffect, alpha: f32) -> Picture {
        let m = self.m;
        let shows = if self.retained { self.shows } else { 1.0 };
        let scale = m.scale_x().hypot(m.skew_y()).max(m.skew_x().hypot(m.scale_y())) * shows;
        let shown = (effect.area.width().max(effect.area.height()) * scale) as f64 * ASKED;
        let effect_key = Name::from(&*effect.key);
        let own = self.images.get(&effect.key);
        let stand_in_key = if own.is_none() && !self.images.contains_key(&effect.stand_in) { effect.last_drawn.clone() } else { effect.stand_in.clone() };
        let stand_in = if own.is_none() { self.images.get(&stand_in_key) } else { None };
        let Some((key, img)) = own.map(|img| (effect_key.clone(), img)).or(stand_in.map(|img| (Name::from(&*stand_in_key), img))) else {
            self.asked.missing.push((effect_key.clone(), shown));
            return Picture::Nothing;
        };
        let Some(area) = img.area else { return Picture::Nothing };
        let drawable = self.drawable.then(|| Vello::drawable(img)).flatten();
        if drawable.is_none_or(|d| (d.width.max(d.height)) > 8192) {
            return Picture::Skia;
        }
        if stand_in.is_some() {
            self.asked.missing.push((effect_key.clone(), shown));
            self.asked.used.push((key.clone(), shown));
        } else if img.stale {
            self.asked.missing.push((effect_key.clone(), shown));
        } else {
            self.asked.used.push((effect_key.clone(), shown));
            // Kept about as big as it shows, in steps of halves of what the
            // effects drew, as the effects thread sizes it
            let (fw, fh) = img.original;
            let longest = fw.max(fh);
            let fits = longest >> super::run::halvings(longest, longest as f64 * shown * 1.25 / fw.max(1) as f64);
            if (img.image.width().max(img.image.height()) as u32) < fits {
                self.asked.sharper.push((effect_key.clone(), shown));
            }
        }
        let at = Rect::from_xywh(effect.area.left, effect.area.top, area.width(), area.height());
        let local = Affine::new([at.width() as f64, 0.0, 0.0, at.height() as f64, at.left as f64, at.top as f64]);
        let brush = ImageBrush { image: nothing(), sampler: ImageSampler { x_extend: Extend::Pad, y_extend: Extend::Pad, quality: ImageQuality::High, alpha } };
        // How wide the image shows, in device pixels as it's encoded
        let width = m.scale_x().hypot(m.skew_y()) * at.width();
        self.pictures.push((key.clone(), 0, img.id() as u64));
        Picture::Drawn(brush, local, key, width)
    }

    /// Shader fill `paint` of `node` as the effect host drew it
    fn custom_fill(&mut self, node: &Node, paint: &rt::Paint, alpha: f32) -> Picture {
        let Some(index) = tree::custom_fills(node).position(|fill| std::ptr::eq(&**fill, paint)) else { return Picture::Nothing };
        let Some(effect) = self.tree.custom_fill(node.id, index) else { return Picture::Nothing };
        self.effect_drawn(&effect, alpha)
    }

    /// `paints` in turn over one shape, `skia` and `path` alike. Each drawn
    /// with its own smoothed edge, where that covers part of a pixel what's
    /// under them shows through each paint as much as the one under it
    /// does: under a gradient over white, a light line along the edge. Each
    /// of Figma's samples is in the shape or not, so its paints share one
    /// edge. Here those a paint hides aren't drawn, and two or more left
    /// are drawn over all of a layer the shape cuts once
    fn paints(&mut self, node: &Node, paints: &[Arc<rt::Paint>], skia: &Path, path: &impl kurbo::Shape) {
        let from = if self.cast.is_some() { 0 } else { paints.iter().rposition(|paint| self.hides(paint)).unwrap_or(0) };
        let shown = &paints[from..];
        // Each blends with what's under the shape, not just the paints
        // under it
        let together = shown.len() > 1 && self.cast.is_none() && shown.iter().all(|paint| mix(paint.blend_mode).is_none() && !tree::blends(paint.blend_mode));
        if let Some((cover_skia, cover)) = together.then(|| self.covering(skia.bounds())).flatten() {
            self.clip_shape(skia, path);
            for paint in shown {
                self.paint(node, paint, &cover_skia, &cover);
            }
            self.pop();
            return;
        }
        for paint in shown {
            self.paint(node, paint, skia, path);
        }
    }

    /// Whether `paint` hides all of what's under it in its shape
    fn hides(&self, paint: &rt::Paint) -> bool {
        if mix(paint.blend_mode).is_some() || tree::blends(paint.blend_mode) || paint.opacity.unwrap_or(1.0).clamp(0.0, 1.0) * self.fade < 1.0 {
            return false;
        }
        match paint.kind.unwrap_or(PaintType::Solid) {
            PaintType::Solid => tree::rgba(paint.color.unwrap_or_default()).a >= 1.0,
            // Where Skia has no shader for one, it's drawn as nothing (see
            // `gradient`)
            PaintType::GradientLinear | PaintType::GradientRadial | PaintType::GradientAngular => {
                rt::to_matrix(&paint.transform.unwrap_or(rt::IDENTITY)).invert().is_some()
                    && paint.gradient.as_ref().is_some_and(|ramp| !ramp.stops.is_empty() && ramp.stops.iter().all(|stop| tree::rgba(stop.color).a >= 1.0))
            }
            _ => false,
        }
    }

    /// A quad in the current space over the device pixels `bounds` touch and
    /// one more all around, so it covers each of them whole
    fn covering(&self, bounds: &Rect) -> Option<(Path, BezPath)> {
        let inverse = self.m.invert()?;
        let device: IRect = self.m.map_rect(bounds).0.round_out();
        let device = device.with_outset((1, 1));
        let corners = [(device.left, device.top), (device.right, device.top), (device.right, device.bottom), (device.left, device.bottom)].map(|(x, y)| inverse.map_point((x as f32, y as f32)));
        let mut quad = skia_safe::PathBuilder::new();
        quad.move_to(corners[0]).line_to(corners[1]).line_to(corners[2]).line_to(corners[3]).close();
        let mut bez = BezPath::new();
        bez.move_to((corners[0].x as f64, corners[0].y as f64));
        for corner in &corners[1..] {
            bez.line_to((corner.x as f64, corner.y as f64));
        }
        bez.close_path();
        Some((quad.detach(), bez))
    }

    /// Clipped to `skia`, `path` alike, in the current space, and any soft
    /// clip
    #[track_caller]
    fn clip_shape(&mut self, skia: &Path, path: &impl kurbo::Shape) {
        if self.soft.is_some() {
            return self.clip(skia.with_transform(&self.m));
        }
        count_layer();
        self.scene.push_clip_layer(fill_of(skia), affine(&self.m), path);
        SIZES[15].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.saved.push((None, true, self.fresh));
    }

    /// Where of `skia` shows, as far as its own box and an outline a stroke's
    /// kept inside of go, in the node's space
    fn shown(&self, skia: &Path) -> Rect {
        let mut shown = *skia.bounds();
        if let Some(inside) = self.inside {
            if !shown.intersect(inside) {
                return inside;
            }
        }
        shown
    }

    /// One paint over `path`, in the node's own coordinates
    fn paint(&mut self, node: &Node, paint: &rt::Paint, skia: &Path, path: &impl kurbo::Shape) {
        let kind = paint.kind.unwrap_or(PaintType::Solid);
        let opacity = paint.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
        // The silhouette of a solid fill is black in Figma, and so is a
        // luminance mask that keeps nothing, but any other's as light as can
        // be
        if self.lit && kind != PaintType::Solid && self.cast.is_some_and(|cast| cast != WHITE) {
            let was = self.cast.replace(WHITE);
            self.paint(node, paint, skia, path);
            self.cast = was;
            return;
        }
        if let Some(cast) = self.cast {
            return match self.silhouette(node, paint, kind, opacity, &self.shown(skia)) {
                Some(true) => self.fill(fill_of(skia), affine(&self.m), color(cast), None, path),
                Some(false) => {}
                None if kind == PaintType::Image && self.image_silhouette(node, paint, skia, path, cast, opacity) => {}
                None if kind == PaintType::GradientDiamond && self.diamond(node, paint, skia, path) => {}
                None if matches!(kind, PaintType::GradientLinear | PaintType::GradientRadial | PaintType::GradientAngular) => {
                    if let Some((brush, at)) = cast_gradient(paint, kind, node.paint_size.unwrap_or([1.0, 1.0]), cast, self.lit) {
                        self.fill(fill_of(skia), affine(&self.m), &brush, at, path);
                    }
                }
                None => {
                    let bounds = skia.bounds().with_outset((1.0, 1.0));
                    let (node, paint, skia) = (node.clone(), paint.clone(), skia.clone());
                    self.fall_back(paint_name(kind), false, bounds, paint.pattern_source_node_id, Box::new(move |drawer| drawer.paint(&node, &paint, &skia)))
                }
            };
        }
        if kind == PaintType::GradientDiamond && self.diamond(node, paint, skia, path) {
            return;
        }
        let opacity = opacity * self.fade;
        let (mut image, mut pattern) = (None, None);
        let brush: Option<(peniko::Brush, Option<Affine>)> = match kind {
            PaintType::Pattern => self.pattern(paint, skia, opacity).map(|(brush, at, laid, px)| {
                pattern = Some((laid, px));
                (peniko::Brush::Image(brush), Some(at))
            }),
            PaintType::Image => match self.image(paint, node.paint_size.unwrap_or([1.0, 1.0]), opacity, Some(self.shown(skia))) {
                Picture::Drawn(brush, at, key, width) => {
                    image = Some((key, width));
                    Some((peniko::Brush::Image(brush), Some(at)))
                }
                Picture::Nothing => return,
                Picture::Skia => None,
            },
            PaintType::CustomEffect => match self.custom_fill(node, paint, opacity) {
                Picture::Drawn(brush, at, key, width) => {
                    image = Some((key, width));
                    Some((peniko::Brush::Image(brush), Some(at)))
                }
                Picture::Nothing => return,
                Picture::Skia => None,
            },
            PaintType::Solid => Some((peniko::Brush::Solid(color(draw::solid_color(tree::rgba(paint.color.unwrap_or_default()), opacity))), None)),
            PaintType::GradientLinear | PaintType::GradientRadial | PaintType::GradientAngular => gradient(paint, kind, node.paint_size.unwrap_or([1.0, 1.0])).map(|(brush, at)| (brush.multiply_alpha(self.fade), at)),
            _ => None,
        };
        let Some((brush, brush_transform)) = brush else {
            // Images, patterns and the rest, as Skia draws them
            let bounds = skia.bounds().with_outset((1.0, 1.0));
            // Skia draws it alone and it's blended here as it's put in place
            let blended = match mix(paint.blend_mode) {
                Some(mode) => self.push(mode, 1.0, bounds),
                None => false,
            };
            let blends = !blended && tree::blends(paint.blend_mode);
            let (node, mut paint, skia) = (node.clone(), paint.clone(), skia.clone());
            if blended {
                paint.blend_mode = Some(rt::BlendMode::Normal);
            }
            self.fall_back(paint_name(kind), blends, bounds, paint.pattern_source_node_id, Box::new(move |drawer| drawer.paint(&node, &paint, &skia)));
            if blended {
                self.pop();
            }
            return;
        };
        if mix(paint.blend_mode).is_some() {
            SIZES[11].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let blended = match mix(paint.blend_mode).filter(|mode| self.blended.take().as_ref() != Some(mode)) {
            Some(mode) => self.push(mode, 1.0, skia.bounds().with_outset((1.0, 1.0))),
            None => false,
        };
        let patches = self.scene.encoding().resources.patches.len();
        let transforms = self.scene.encoding().transforms.len();
        let repeats = matches!(&brush, peniko::Brush::Image(image) if image.sampler.x_extend == Extend::Repeat || image.sampler.y_extend == Extend::Repeat);
        self.fill(fill_of(skia), affine(&self.m), &brush, brush_transform, path);
        if let Some((key, width)) = image {
            let placed = brush_transform.filter(|_| !repeats).map(|at| affine(&self.m) * at);
            if let Some(at) = self.image_drawn(patches, transforms, placed, Kind::Image { key, width, brush: None, casts: false }, skia) {
                if kind == PaintType::CustomEffect {
                    self.scene.encoding_mut().draw_data[at] |= SMOOTHED;
                }
            }
        }
        if let Some((laid, px)) = pattern {
            let (moved, past) = (laid.moved(), laid.past);
            if let Some(at) = self.image_drawn(patches, transforms, None, Kind::Pattern { laid, px }, skia) {
                let kept = &mut self.scene.encoding_mut().draw_data[at];
                // Figma takes those that reach past their cells as it does
                // images, whose texels aren't
                if !past {
                    *kept |= SMOOTHED;
                }
                // And move every other row or column of it
                if moved[0] || moved[1] {
                    *kept = *kept & !(3 << 12) | (moved[1] as u32) << 12;
                }
            }
        }
        if blended {
            self.pop();
        }
    }

    /// A diamond gradient over `path`, as draw.rs's shader draws it: its
    /// ramp at twice the distance from the middle across and down added
    /// up, which in each quarter around the middle is a linear gradient,
    /// each cut to its quarter and added to the rest in a layer of their
    /// own, so where they meet what each covers of a pixel adds up to it
    /// all, without a seam. False where Skia's to draw it
    fn diamond(&mut self, node: &Node, paint: &rt::Paint, skia: &Path, path: &impl kurbo::Shape) -> bool {
        let size = node.paint_size.unwrap_or([1.0, 1.0]);
        let ramp = match self.cast {
            Some(cast) => cast_gradient(paint, PaintType::GradientLinear, size, cast, self.lit),
            None => gradient(paint, PaintType::GradientLinear, size),
        };
        let Some((peniko::Brush::Gradient(ramp), Some(local))) = ramp else { return false };
        if local.determinant().abs() < 1e-12 {
            return false;
        }
        let bounds = skia.bounds().with_outset((1.0, 1.0));
        // Where the path is in the gradient's own space, which its quarters
        // are cut to
        let area = local.inverse().transform_rect_bbox(kurbo::Rect::new(bounds.left as f64, bounds.top as f64, bounds.right as f64, bounds.bottom as f64));
        let blended = match mix(paint.blend_mode).filter(|_| self.cast.is_none()) {
            Some(mode) => self.push(mode, 1.0, bounds),
            None => false,
        };
        if self.push(BlendMode::default(), 1.0, bounds) {
            let to_device = affine(&self.m) * local;
            for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
                let quarter = kurbo::Rect::new(
                    if sx > 0.0 { 0.5 } else { area.x0.min(0.5) },
                    if sy > 0.0 { 0.5 } else { area.y0.min(0.5) },
                    if sx > 0.0 { area.x1.max(0.5) } else { 0.5 },
                    if sy > 0.0 { area.y1.max(0.5) } else { 0.5 },
                );
                if quarter.width() <= 0.0 || quarter.height() <= 0.0 {
                    continue;
                }
                let mut brush = ramp.clone();
                brush.kind = peniko::GradientKind::Linear(peniko::LinearGradientPosition::new((0.5, 0.5), (0.5 + 0.25 * sx, 0.5 + 0.25 * sy)));
                self.scene.push_layer(Fill::NonZero, BlendMode::new(Mix::Normal, Compose::Plus), 1.0, to_device, &quarter);
                self.fill(fill_of(skia), affine(&self.m), &peniko::Brush::Gradient(brush), Some(local), path);
                self.scene.pop_layer();
            }
            self.pop();
        }
        if blended {
            self.pop();
        }
        true
    }

    /// An image just drawn over `skia`, whose patches and transforms were
    /// `patches` and `transforms` before, placed by `placed` unless it
    /// repeats, with its level picked for each view (see `Kind::Image`):
    /// where its sampling's encoded, if it was drawn
    fn image_drawn(&mut self, patches: usize, transforms: usize, placed: Option<Affine>, mut kind: Kind, skia: &Path) -> Option<usize> {
        let path = Transform::from_kurbo(&affine(&self.m));
        let encoding = self.scene.encoding_mut();
        if encoding.resources.patches.len() <= patches {
            return None;
        }
        let patch = encoding.resources.patches.len() - 1;
        let Some(Patch::Image { draw_data_offset, .. }) = encoding.resources.patches.last() else { return None };
        let at = *draw_data_offset + 2;
        encoding.draw_data[at] |= 1 << 16;
        // The brush's own transform, last encoded, unless it came to the
        // path's and is shared with it, or was drawn otherwise
        let brush = placed.filter(|placed| {
            let brush = Transform::from_kurbo(placed);
            encoding.transforms.len() > transforms && encoding.transforms.last() == Some(&brush) && brush != path
        });
        let transform = if brush.is_some() {
            // So nothing drawn after takes it as its own
            encoding.flags |= Encoding::FORCE_NEXT_TRANSFORM;
            encoding.transforms.len() - 1
        } else {
            usize::MAX
        };
        let bounds = self.m.map_rect(skia.bounds()).0;
        let bounds = kurbo::Rect::new(bounds.left as f64, bounds.top as f64, bounds.right as f64, bounds.bottom as f64);
        if let Kind::Image { brush: placed, .. } = &mut kind {
            *placed = brush;
        }
        self.effects.push(Effect { kind, bounds, transform, patch, square: usize::MAX });
        Some(at)
    }

    /// Image fill `paint`'s silhouette in `cast`, as Skia casts it: each of
    /// its texels that shows through `opacity` solid, then sampled as the
    /// image is. False where Vello can't draw the image
    fn image_silhouette(&mut self, node: &Node, paint: &rt::Paint, skia: &Path, path: &impl kurbo::Shape, cast: Color4f, opacity: f32) -> bool {
        // Ligma's shaders take a silhouette's alpha for the least that casts
        let least = draw::casts_from(opacity) as f32 / 255.0;
        let (brush, key, width) = match self.image(paint, node.paint_size.unwrap_or([1.0, 1.0]), least, Some(self.shown(skia))) {
            Picture::Drawn(brush, at, key, width) => ((peniko::Brush::Image(brush), at), key, width),
            Picture::Nothing => return true,
            Picture::Skia => return false,
        };
        let casts = self.images.get(&*key).is_some_and(|img| !img.opaque);
        let bounds = skia.bounds().with_outset((1.0, 1.0));
        SIZES[9].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Where only its alpha's taken, it's drawn white without a layer
        let tinted = !self.alpha_only;
        if tinted && !self.push_over(bounds, Some(bounds)) {
            return true;
        }
        let patches = self.scene.encoding().resources.patches.len();
        let transforms = self.scene.encoding().transforms.len();
        let repeats = matches!(&brush.0, peniko::Brush::Image(image) if image.sampler.x_extend == Extend::Repeat || image.sampler.y_extend == Extend::Repeat);
        self.fill(fill_of(skia), affine(&self.m), &brush.0, Some(brush.1), path);
        let placed = (!repeats).then(|| affine(&self.m) * brush.1);
        if let Some(at) = self.image_drawn(patches, transforms, placed, Kind::Image { key, width, brush: None, casts }, skia) {
            // Ligma's shaders take the quality otherwise unused for it
            self.scene.encoding_mut().draw_data[at] |= 3 << 12;
        }
        if !tinted {
            return true;
        }
        if self.push(BlendMode::new(Mix::Normal, Compose::SrcIn), 1.0, bounds) {
            self.tint(*skia.bounds(), cast);
            self.pop();
        }
        self.pop();
        true
    }

    /// `shade` over all of each pixel `bounds` are in, in place of what's in
    /// the layer drawn into: over a part of one, along an edge, that edge
    /// would count twice
    fn tint(&mut self, bounds: Rect, shade: Color4f) {
        if let Some((_, cover)) = self.covering(&bounds) {
            self.fill(Fill::NonZero, affine(&self.m), color(shade), None, &cover);
        }
    }

    /// What node `id` covers, drawn solid, or as a silhouette where
    /// `casting`, as paths in device pixels: one solid path, a fill and a
    /// stroke, or a stroke kept inside or outside its outline. None where
    /// it's more
    fn cover(&mut self, id: u32, casting: bool) -> Option<Cover> {
        let _t = timer(5);
        let tree = self.tree;
        let mut m = self.m;
        let mut id = id;
        for _ in 0..8 {
            let node = tree.node(id)?;
            match node.op {
                Op::StaticTransformBinding => {
                    m = Matrix::concat(&m, &rt::to_matrix(&node.transform?));
                    id = node.child?;
                }
                Op::Group if node.children.len() == 1 => id = node.children[0],
                Op::Blend if casting || (node.opacity.unwrap_or(1.0) >= 0.999 && !tree::blends(node.blend_mode) && tree::pass_through(node.blend_mode)) => id = node.child?,
                Op::Fill | Op::FillStroke => break,
                _ => return None,
            }
        }
        let node = tree.node(id)?;
        // Too small to be drawn, it covers nothing
        let bounds = tree.info(id).bounds?;
        let scale = m.scale_x().hypot(m.skew_y()).max(m.skew_x().hypot(m.scale_y()));
        if bounds.width().max(bounds.height()) * scale < if self.retained { 0.25 } else { 0.5 } {
            return Some(Cover::Any(Vec::new()));
        }
        let at = Matrix::concat(&m, &rt::to_matrix(&node.transform.unwrap_or(rt::IDENTITY)));
        // Whether paints draw their path solid, or none of it
        let mut drawn = |geometry: &rt::Geometry, inside: Option<Rect>| -> Option<bool> {
            let mut any = false;
            let mut reach = geometry.path.as_ref().map(|path| *tree.skia_path(path).bounds()).unwrap_or_default();
            if inside.is_some_and(|inside| !reach.intersect(inside)) {
                return Some(false);
            }
            for paint in &geometry.paints {
                let kind = paint.kind.unwrap_or(PaintType::Solid);
                let opacity = paint.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
                let solid = if casting {
                    self.silhouette(node, paint, kind, opacity, &reach)?
                } else {
                    if kind != PaintType::Solid || tree::blends(paint.blend_mode) {
                        return None;
                    }
                    let alpha = tree::rgba(paint.color.unwrap_or_default()).a * opacity;
                    if alpha >= 0.999 {
                        true
                    } else if alpha * 255.0 < 0.5 {
                        false
                    } else {
                        return None;
                    }
                };
                any |= solid;
            }
            Some(any)
        };
        let device = |path: &std::sync::Arc<rt::Path>| tree.skia_path(path).with_transform(&at);
        match node.op {
            Op::Fill => {
                let geometry = node.geometry.as_ref()?;
                let path = geometry.path.as_ref()?;
                Some(Cover::Any(if drawn(geometry, None)? { vec![device(path)] } else { Vec::new() }))
            }
            Op::FillStroke if node.ext().instance_transforms.is_empty() => {
                let mut fills = Vec::new();
                for geometry in &node.fill_geometries {
                    if drawn(geometry, None)? {
                        fills.push(geometry.path.as_ref()?);
                    }
                }
                let mut strokes = Vec::new();
                let outline = node.fill_geometries.iter().filter_map(|g| g.path.as_ref()).map(|path| *tree.skia_path(path).bounds()).reduce(Rect::join2);
                let inside = outline.filter(|_| node.stroke_mode == Some(rt::StrokeMask::Inside));
                for geometry in &node.stroke_geometries {
                    if drawn(geometry, inside)? {
                        strokes.push(geometry.path.as_ref()?);
                    }
                }
                let outlines: Vec<&std::sync::Arc<rt::Path>> = node.fill_geometries.iter().filter_map(|g| g.path.as_ref()).collect();
                let kept = node.stroke_mode.filter(|_| !outlines.is_empty());
                match (fills.as_slice(), strokes.as_slice(), kept, outlines.as_slice()) {
                    (_, [], ..) => Some(Cover::Any(fills.iter().map(|path| device(path)).collect())),
                    ([], [stroke], None | Some(rt::StrokeMask::Unknown(_)), _) => Some(Cover::Any(vec![device(stroke)])),
                    ([], [stroke], Some(rt::StrokeMask::Inside), [outline]) => Some(Cover::All(vec![(device(stroke), false), (device(outline), false)])),
                    ([], [stroke], Some(rt::StrokeMask::Outside), [outline]) => Some(Cover::All(vec![(device(stroke), false), (device(outline), true)])),
                    // The fill's the outline, which the stroke's kept inside
                    // of or not
                    ([fill], [_], Some(rt::StrokeMask::Inside), [_]) => Some(Cover::Any(vec![device(fill)])),
                    ([fill], [stroke], None | Some(rt::StrokeMask::Unknown(_) | rt::StrokeMask::Outside), [_]) => Some(Cover::Any(vec![device(fill), device(stroke)])),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Where node `id` covers, drawn solid or `casting`, as one path in device pixels
    /// inside `device`, or Some(None) where it covers nothing. None where
    /// it's more than one path or Skia can't make it one
    fn cover_path(&mut self, id: u32, casting: bool, device: IRect) -> Option<Option<Path>> {
        let rect = Rect::from(device);
        let shape = match self.cover(id, casting)? {
            Cover::Any(mut paths) if paths.len() <= 1 => match paths.pop() {
                None => return Some(None),
                Some(path) if skia_safe::Contains::contains(&rect, *path.bounds()) => path,
                Some(path) => Path::op(&path, &Path::rect(rect, None), skia_safe::PathOp::Intersect)?,
            },
            Cover::Any(_) => return None,
            // Its edges are where they are, where clips nested take what each
            // covers of a pixel times the other's, which differ only where a
            // stroke thinner than a pixel crosses the outline's edge
            Cover::All(clips) => clips.iter().try_fold(Path::rect(rect, None), |all, (path, outside)| {
                Path::op(&all, path, if *outside { skia_safe::PathOp::Difference } else { skia_safe::PathOp::Intersect })
            })?,
        };
        Some((!shape.is_empty()).then_some(shape))
    }

    /// Clips to all of `clips`, each a path or where it isn't inside
    /// `device`, and how many there are to pop. None where that's not to be
    /// had, with nothing pushed
    fn push_clips(&mut self, clips: Vec<(Path, bool)>, device: IRect) -> Option<usize> {
        if self.soft.is_some() && clips.iter().any(|(path, outside)| *outside && self::outside(path, device).is_none()) {
            return None;
        }
        let n = clips.len();
        for (path, outside) in clips {
            if !outside {
                self.clip(path);
            } else if !self.clip_outside(&path, device) {
                self.clip(self::outside(&path, device)?);
            }
        }
        Some(n)
    }

    /// Whether `paint` casts a silhouette over all its path, which is in
    /// `reach`, or none of it, or None where only Skia knows
    fn silhouette(&mut self, node: &Node, paint: &rt::Paint, kind: PaintType, opacity: f32, reach: &Rect) -> Option<bool> {
        if self.whole {
            return Some(true);
        }
        // Pixels any of it covers are solid, those it doesn't, clear
        let seen = |alpha: f32| alpha * opacity * 255.0 >= 0.5;
        match kind {
            PaintType::Solid => Some(seen(tree::rgba(paint.color.unwrap_or_default()).a)),
            PaintType::GradientLinear | PaintType::GradientRadial | PaintType::GradientAngular | PaintType::GradientDiamond => {
                let stops = &paint.gradient.as_ref()?.stops;
                if stops.iter().all(|stop| seen(tree::rgba(stop.color).a)) {
                    Some(true)
                } else if stops.iter().all(|stop| !seen(tree::rgba(stop.color).a)) {
                    Some(false)
                } else {
                    None
                }
            }
            PaintType::Image => {
                let Some(key) = tree::image_key(paint) else { return Some(false) };
                if draw::casts_from(opacity) > 255 {
                    return Some(false);
                }
                let size = node.paint_size.unwrap_or([1.0, 1.0]);
                // Asked for as `image` asks, so a unit casting it before
                // it's here is drawn again once it is
                let Some(img) = self.images.get(&key) else {
                    let _ = self.image(paint, size, 1.0, None);
                    return Some(false);
                };
                let (w, h) = (size[0].max(1e-3), size[1].max(1e-3));
                let (to_node, tile) = tree::image_layout(paint, w, h, img.original)?;
                let covered = to_node.map_rect(Rect::from_wh(img.original.0 as f32, img.original.1 as f32)).0;
                // A brush's stamps go past the box it's laid over, where
                // there's none of it
                let near = 0.01 * w.min(h);
                let covers = tile == skia_safe::TileMode::Repeat || skia_safe::Contains::contains(&covered, Rect::from_wh(w, h)) && skia_safe::Contains::contains(&covered.with_outset((near, near)), *reach);
                (img.opaque && covers).then_some(true)
            }
            _ => None,
        }
    }

    /// Where image `key`, drawn at `place` of a node, is, in units
    fn place_asked(&mut self, key: &Name, place: Rect) {
        let drawn = self.m.map_rect(place).0;
        self.asked.places.push((key.clone(), self.from_post.map_rect(drawn).0));
    }

    /// Image fill `paint` of a node `size` big, as `Drawer::image` draws it,
    /// with what it asked about the image
    fn image(&mut self, paint: &rt::Paint, size: [f32; 2], opacity: f32, shape: Option<Rect>) -> Picture {
        let _t = timer(9);
        let Some(key) = tree::image_key(paint).map(Name::from) else { return Picture::Nothing };
        let (w, h) = (size[0].max(1e-3), size[1].max(1e-3));
        // A fragment's shown up to twice as big as it's encoded, asked
        // for as it shows now, and for bigger as it's drawn bigger (see
        // `Kind::Image`)
        let shows = if self.retained { self.shows } else { 1.0 };
        let node_scale = self.m.scale_x().hypot(self.m.skew_y()) * shows;
        let place = tree::image_place(paint, w, h);
        // Each place it's seen, as a tile that shows any of them lacks it
        self.place_asked(&key, place);
        let Some(img) = self.images.get(&*key) else {
            let asks = (tree::image_width(paint, w, h) * node_scale * ASKED as f32) as f64;
            match self.asked.missing.iter_mut().find(|(missing, _)| *missing == key) {
                Some((_, wide)) => *wide = wide.max(asks),
                None => self.asked.missing.push((key, asks)),
            }
            return Picture::Nothing;
        };
        let Some((to_node, tile)) = tree::image_layout(paint, w, h, img.original) else { return Picture::Nothing };
        let (iw, ih) = (img.original.0 as f32, img.original.1 as f32);
        let shown = draw::image_scale(&to_node) * node_scale * iw;
        let kept = img.image.width() as f32;
        let casts = self.cast.is_some() && !img.opaque;
        let asks = (shown * ASKED as f32).max(if casts { casting(img.original, shown as f64) as f32 } else { 0.0 });
        self.asked.used.push((key.clone(), asks as f64));
        if kept < asks && iw > kept && kept < 4096.0 {
            self.asked.sharper.push((key.clone(), asks as f64));
        }
        // Up to 4 texels a pixel where it's shown biggest, which Figma's
        // sampling takes as they are. More, and a mipmap level with 2 to 4
        // of its texels a pixel there, as each of its texels is the average
        // of those under it, so Vello's atlas holds no more than that
        let texels = kept / shown.max(1e-6);
        let level = level_of(img, texels, casts);
        let drawable = self.drawable.then(|| Vello::drawable(img)).flatten();
        let fits = |level: u32| drawable.is_some_and(|d| level < d.levels && (d.width >> level).max(d.height >> level).max(1) <= 8192);
        let Some(level) = (0..=level).rev().find(|&level| fits(level)) else {
            return Picture::Skia;
        };
        // Each view puts in the texture of the level it draws (see `put`)
        let data = nothing();
        let mut local = to_node;
        local.pre_scale((iw, ih), None);
        let width = shown / shows;
        // Ligma's shaders take reflect for transparent outside the image,
        // and high quality for Figma's sampling
        let extend = if tile == skia_safe::TileMode::Repeat { Extend::Repeat } else { Extend::Reflect };
        // Across an axis of its own it covers all of its shape on, past its
        // edge is as at its edge, so the shape's edge there is smoothed once,
        // as Figma's is, not again by the image's own
        let covers = |axis: Point| {
            let Some(shape) = shape.filter(|_| extend == Extend::Reflect) else { return false };
            let (from, to) = (local.map_point((0.0, 0.0)), local.map_point(axis));
            let near = 1e-3 * shape.width().max(shape.height()).max(1.0);
            let spans = |a: f32, b: f32, low: f32, high: f32| a.min(b) <= low + near && a.max(b) >= high - near;
            if (to.y - from.y).abs() <= near {
                spans(from.x, to.x, shape.left, shape.right)
            } else if (to.x - from.x).abs() <= near {
                spans(from.y, to.y, shape.top, shape.bottom)
            } else {
                false
            }
        };
        let (x_extend, y_extend) = (if covers(Point::new(1.0, 0.0)) { Extend::Pad } else { extend }, if covers(Point::new(0.0, 1.0)) { Extend::Pad } else { extend });
        self.pictures.push((key.clone(), level, img.id() as u64));
        let brush = ImageBrush { image: data, sampler: ImageSampler { x_extend, y_extend, quality: ImageQuality::High, alpha: opacity } };
        Picture::Drawn(brush, affine(&local), key, width)
    }

    /// Pattern fill `paint` of `path`'s brush, placed from 0 to 1 across its tile, its
    /// tile, and how many pixels a unit of its source is. None where Skia's
    /// to draw it: it has images, which are on the GPU, or up close its
    /// tile's too big for an image
    fn pattern(&mut self, paint: &rt::Paint, path: &Path, opacity: f32) -> Option<(ImageBrush, Affine, tree::Pattern, f32)> {
        let laid = tree::Pattern::laid(paint, self.tree)?;
        let px = self.m.scale_x().hypot(self.m.skew_y()) * laid.factor;
        // A fragment's shown up to twice as big as it's encoded
        let most = if self.retained { px * 2.0 } else { px };
        // No side longer than Vello's atlas takes
        let fits = laid.texels(most).is_some_and(|scale| laid.tile.width().max(laid.tile.height()) * scale <= 4096.0);
        if !px.is_finite() || px <= 0.0 || self.tree.info(laid.source).images || !fits {
            return None;
        }
        let mut local = laid.local(paint, tree::painted_box(path));
        local.pre_scale((laid.tile.width(), laid.tile.height()), None);
        let sampler = ImageSampler { x_extend: Extend::Repeat, y_extend: Extend::Repeat, quality: ImageQuality::High, alpha: opacity };
        Some((ImageBrush { image: nothing(), sampler }, affine(&local), laid, px))
    }

    fn mask(&mut self, node: &Node, id: u32, bounds: Rect) {
        let _t = timer(11);
        let (Some(alpha), Some(color)) = (node.alpha_node, node.color_node) else {
            return;
        };
        let op = node.mask_op.unwrap_or(MaskOpType::Normal);
        let ext = node.ext();
        match op {
            MaskOpType::KnockoutShadow => {
                SIZES[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                // Where the shape's paths, the shadow's kept where none of
                // them is
                let blends = self.cast.is_none() && self.tree.info(color).blends;
                // One that blends does with what's under it once the shape's
                // taken out
                let (mode, opacity, color) = match self.tree.node(color).filter(|_| blends).map(Arc::as_ref) {
                    Some(Node { op: Op::Blend, blend_mode, opacity, child: Some(child), .. }) => (mix(*blend_mode).unwrap_or_default(), opacity.unwrap_or(1.0).clamp(0.0, 1.0), *child),
                    _ => (BlendMode::default(), 1.0, color),
                };
                if let (false, Some(Cover::Any(paths)), Some(device)) = (blends, self.cover(alpha, true), self.device(bounds)) {
                    if let Some(n) = self.push_clips(paths.into_iter().map(|path| (path, true)).collect(), device) {
                        SIZES[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        self.draw(color);
                        for _ in 0..n {
                            self.pop();
                        }
                        return;
                    }
                }
                let pushed = match mode == BlendMode::default() && opacity == 1.0 {
                    true => self.push_over(bounds, self.reach(color)),
                    false => self.push(mode, opacity, bounds),
                };
                if !pushed {
                    return;
                }
                self.draw(color);
                if self.push(BlendMode::new(Mix::Normal, Compose::DestOut), 1.0, bounds) {
                    self.casting(alpha);
                    self.pop();
                }
                self.pop();
                return;
            }
            MaskOpType::InnerShadow => {
                SIZES[2].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if self.tree.clip_of(alpha, false).is_some() {
                    SIZES[3].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                // The shadow's color where the shape, moved and blurred,
                // isn't, kept inside the shape
                if !self.push(BlendMode::default(), 1.0, bounds) {
                    return;
                }
                let fill = match self.cast {
                    Some(_) => BLACK,
                    None => draw::solid_color(tree::rgba(ext.inner_shadow_fill.unwrap_or_default()), 1.0),
                };
                let pixel = 1.0 / self.scale().max(1e-6);
                let pixels = pixel * PAST_MASK as f32;
                let outset = bounds.with_outset((pixels, pixels));
                let rect = kurbo::Rect::new(outset.left as f64, outset.top as f64, outset.right as f64, outset.bottom as f64);
                self.fill(Fill::NonZero, affine(&self.m), self::color(fill), None, &rect);
                if self.push(BlendMode::new(Mix::Normal, Compose::DestOut), 1.0, bounds) {
                    self.draw(color);
                    self.pop();
                }
                if self.push(BlendMode::new(Mix::Normal, Compose::DestIn), 1.0, bounds) {
                    if ext.inner_shadow_alpha_requires_hard_mask {
                        self.whole = self.tree.boxed_shadow(alpha, color, &self.m);
                        self.casting(alpha);
                        self.whole = false;
                    } else {
                        self.draw(alpha);
                    }
                    self.pop();
                }
                self.pop();
                return;
            }
            _ => {}
        }
        let within = self.within;
        if let Some(shown) = self.tree.info(alpha).bounds {
            let shown = self.m.map_rect(shown).0.with_outset((2.0, 2.0));
            self.within = Some(match within {
                Some(mut within) => {
                    if !within.intersect(shown) {
                        within = Rect::default();
                    }
                    within
                }
                None => shown,
            });
        }
        self.on_page = op == MaskOpType::BackgroundBlur;
        self.glass = (op == MaskOpType::Glass).then_some((bounds, alpha, self.fresh || self.faint));
        let layered = self.layered;
        self.layered |= !matches!(op, MaskOpType::BackgroundBlur | MaskOpType::Glass);
        self.masked(op, alpha, color, bounds);
        self.layered = layered;
        (self.on_page, self.glass) = (false, None);
        self.within = within;
        let _ = id;
    }

    /// What mask `node` keeps of `color`, where `alpha` is, for the masks
    /// that are clips or layers
    fn masked(&mut self, op: MaskOpType, alpha: u32, color: u32, bounds: Rect) {
        // A pattern's as see-through as its shape already, so it's only kept
        // to where that is
        let casting = self.cast.is_some() || op == MaskOpType::Pattern;
        if matches!(op, MaskOpType::BackgroundBlur | MaskOpType::Glass) && self.cast.is_none() {
            return self.replaced(alpha, color, bounds, self.tree.solid_mask(op, color, self.layered));
        }
        let blends = self.cast.is_none() && self.tree.info(color).blends;
        let alone = op == MaskOpType::Normal && self.cast.is_none() && !self.tree.clips_as_box(alpha);
        // A clip cuts what's under it once, as one, as Figma masks, where
        // what's in it doesn't blend with what's under it
        if !blends && matches!(op, MaskOpType::Normal | MaskOpType::Pattern | MaskOpType::BackgroundBlur) {
            if let Some((fill, at)) = self.tree.clip_of(alpha, op == MaskOpType::Pattern) {
                if let Some(outline) = self.tree.outline(fill) {
                    // What's well inside it, as a frame's content mostly
                    // is, it doesn't cut
                    let pixel = (1.0 / self.scale().max(1e-6)).min(2.0);
                    if self.tree.info(color).bounds.is_some_and(|inside| outline.with_transform(&at).conservatively_contains_rect(inside.with_outset((pixel, pixel)))) {
                        let fresh = self.fresh;
                        self.fresh |= alone;
                        self.draw(color);
                        self.fresh = fresh;
                        return;
                    }
                    self.clip(outline.with_transform(&Matrix::concat(&self.m, &at)));
                    self.fresh |= alone;
                    self.draw(color);
                    self.pop();
                    return;
                }
            }
        }
        // A mask of one solid path, or one stroke kept inside or outside its
        // outline, is clips to those, which Vello passes over where a tile's
        // all inside or outside them
        if !blends && matches!(op, MaskOpType::Normal | MaskOpType::Pattern) {
            let clips = match self.cover(alpha, casting) {
                Some(Cover::All(clips)) => Some(clips),
                Some(Cover::Any(paths)) if paths.len() <= 1 => Some(paths.into_iter().map(|path| (path, false)).collect()),
                _ => None,
            };
            if let (Some(clips), Some(device)) = (clips, self.device(bounds)) {
                if let Some(n) = self.push_clips(clips, device) {
                    SIZES[3].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    // Where it covers nothing, nothing's drawn
                    if n == 0 {
                        return;
                    }
                    self.fresh |= alone;
                    self.draw(color);
                    for _ in 0..n {
                        self.pop();
                    }
                    return;
                }
            }
        }
        // What's masked blends with what's under the mask, as masks don't
        // isolate it in Figma: it's drawn over a copy of that, then the copy
        // is kept only where the mask is
        SIZES[4].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if tree::single_draw(self.tree, alpha) {
            SIZES[5].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        // A mask of one solid path takes the copy's layer to be that path,
        // which keeps the copy by as much of each pixel as the path covers,
        // as the mask drawn in a layer of its own would
        if blends && matches!(op, MaskOpType::Normal | MaskOpType::Pattern) {
            if let Some(shape) = self.device(bounds).and_then(|device| self.cover_path(alpha, casting, device)) {
                let Some(shape) = shape else { return };
                if self.push_shaped(REPLACE_COPY, shape) {
                    self.fresh |= alone;
                    self.draw(color);
                    self.pop();
                }
                return;
            }
        }
        if !(if blends { self.push(REPLACE_COPY, 1.0, bounds) } else { self.push_over(bounds, self.reach(color)) }) {
            return;
        }
        self.fresh |= alone;
        self.draw(color);
        // What's under it can be see-through, and would count twice where the
        // copy of it was put over it
        let luminance = op == MaskOpType::Luminance;
        let copied = blends && luminance && self.push(KEEP_COPY, 1.0, bounds);
        if copied {
            self.fill_all(bounds);
        }
        let kept = match (luminance, blends) {
            (true, _) => self.push_luminance(bounds),
            (_, true) => self.push(KEEP_COPY, 1.0, bounds),
            _ => self.push(BlendMode::new(Mix::Normal, Compose::DestIn), 1.0, bounds),
        };
        if kept {
            let lit = std::mem::replace(&mut self.lit, op == MaskOpType::Luminance && self.cast.is_some());
            if matches!(op, MaskOpType::BackgroundBlur | MaskOpType::Pattern) {
                self.casting(alpha);
            } else {
                self.draw(alpha);
            }
            self.lit = lit;
            self.pop();
        }
        if copied {
            self.pop();
        }
        self.pop();
    }

    /// `bounds` all in white
    fn fill_all(&mut self, bounds: Rect) {
        if let Some(device) = self.device(bounds) {
            let rect = kurbo::Rect::new(device.left as f64, device.top as f64, device.right as f64, device.bottom as f64);
            self.scene.fill(Fill::NonZero, Affine::IDENTITY, color(WHITE), None, &rect);
        }
    }

    /// What a background blur or glass shows, `color`, in place of what's
    /// under it, where `alpha` is at all if it's `solid`, or by as much as
    /// that's opaque. It's one image, with what blends in
    /// it blended already. Over that, what's under it'd show sharp where it's
    /// see-through, on a page with no color
    ///
    /// Where nothing's under it, it's the page, which a layer it's alone in
    /// doesn't have yet, and which the pixels its own edge is in need too
    fn replaced(&mut self, alpha: u32, color: u32, mut bounds: Rect, solid: bool) {
        if self.tree.node(color).zip(self.behind.as_ref()).is_some_and(|(node, behind)| behind.clear(node)) {
            return;
        }
        let idle = !self.fresh && self.tree.idle(alpha, color, self.faint, &self.m);
        // A lit box of glass is drawn where nothing's under it too, which it
        // has no bounds of its own for, as its edge is lit there
        let composited = self.tree.node(color).is_some_and(|node| self.composited(node).is_some());
        let past = composited || self.past_clamp(color, bounds) || self.tree.node(color).is_some_and(|node| tree::lit_over_nothing(node));
        let under = self.tree.info(color).bounds;
        if idle && !composited && !under.is_some_and(|under| past || bounds.intersect(under)) {
            return;
        }
        let Some(device) = self.device(bounds) else { return };
        let outline = self.tree.clip_of(alpha, solid).and_then(|(fill, at)| Some(self.tree.outline(fill)?.with_transform(&Matrix::concat(&self.m, &at))));
        let shape = match outline {
            Some(outline) => Some(Some(outline)),
            None => self.covered(alpha, device, solid),
        };
        if let Some(shape) = shape {
            let Some(shape) = shape else { return };
            // Only where it's within `bounds`, as past those it has nothing
            // to put there
            let rect = Rect::from(device);
            let shape = match skia_safe::Contains::contains(&rect, *shape.bounds()) {
                true => shape,
                false => Path::op(&shape, &Path::rect(rect, None), skia_safe::PathOp::Intersect).unwrap_or(shape),
            };
            if self.push_shaped(REPLACE, shape) {
                self.page(bounds);
                self.past = past.then_some(bounds);
                self.draw(color);
                self.pop();
            }
            return;
        }
        // What `color` is told of itself isn't for the masks in `alpha`
        let (on_page, glass) = (std::mem::take(&mut self.on_page), self.glass.take());
        // Cut out of what's under it, then added
        let (out, plus, within) = (Compose::DestOut, Compose::Plus, Compose::DestIn);
        let mask = if solid { Self::casting } else { Self::draw };
        if self.push(BlendMode::new(Mix::Normal, out), 1.0, bounds) {
            mask(self, alpha);
            self.pop();
        }
        if self.push(BlendMode::new(Mix::Normal, plus), 1.0, bounds) {
            self.page(bounds);
            (self.on_page, self.glass) = (on_page, glass);
            self.past = past.then_some(bounds);
            self.draw(color);
            if self.push(BlendMode::new(Mix::Normal, within), 1.0, bounds) {
                mask(self, alpha);
                self.pop();
            }
            self.pop();
        }
    }

    /// Whether blur `color` shows in `bounds` past the box it's clamped to,
    /// as an arrow's head reaches past its line's: what the box has at its
    /// edge goes on there
    fn past_clamp(&self, color: u32, bounds: Rect) -> bool {
        let Some(node) = self.tree.node(color).filter(|node| node.op == Op::Blur) else { return false };
        Self::clamp_of(node).is_some_and(|(area, space)| !skia_safe::Contains::contains(&space.map_rect(area).0.with_outset((0.5, 0.5)), bounds))
    }

    /// The page's color over `bounds`, whichever it is when it's drawn, or
    /// nothing where it has none
    fn page(&mut self, bounds: Rect) {
        let Some(device) = self.device(bounds) else { return };
        let rect = kurbo::Rect::new(device.left as f64, device.top as f64, device.right as f64, device.bottom as f64).inflate(PAST_MASK, PAST_MASK);
        self.scene.fill(Fill::NonZero, Affine::IDENTITY, color(BLACK), None, &rect);
        let at = self.scene.encoding().draw_data.len() - 1;
        self.effects.push(Effect { kind: Kind::Page { at }, bounds: rect, transform: usize::MAX, patch: usize::MAX, square: usize::MAX });
    }

    /// Where node `id` covers at all if it's `solid`, or where it's opaque,
    /// as one path in device pixels, or Some(None) where it covers nothing.
    /// None where that's not to be had
    fn covered(&mut self, id: u32, device: IRect, solid: bool) -> Option<Option<Path>> {
        let union = |all: Option<Path>, path: Path| match all {
            Some(all) => Path::op(&all, &path, skia_safe::PathOp::Union).map(Some),
            None => Some(Some(path)),
        };
        match self.cover(id, solid) {
            Some(Cover::Any(paths)) => paths.into_iter().try_fold(None, union),
            Some(Cover::All(_)) => self.cover_path(id, solid, device),
            // As a fill and its stroke are
            None => {
                let node = self.tree.node(id)?.clone();
                match node.op {
                    Op::Group if (2..=8).contains(&node.children.len()) => {
                        let mut all = None;
                        for &child in &node.children {
                            if let Some(path) = self.covered(child, device, solid)? {
                                all = union(all, path)?;
                            }
                        }
                        Some(all)
                    }
                    _ => None,
                }
            }
        }
    }

    /// A layer over `bounds` whose luminance, as Figma takes it, masks
    /// what's under it in the layer it's in
    fn push_luminance(&mut self, bounds: Rect) -> bool {
        let Some(device) = self.device(bounds) else { return false };
        let rect = kurbo::Rect::new(device.left as f64, device.top as f64, device.right as f64, device.bottom as f64);
        self.scene.push_luminance_mask_layer(Fill::NonZero, 1.0, Affine::IDENTITY, &rect);
        SIZES[17].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.saved.push((self.soft.take(), true, self.fresh));
        self.fresh = true;
        true
    }

    /// `id` drawn as what casts a silhouette, where only its shape matters
    fn casting(&mut self, id: u32) {
        let (was, alpha_only) = (self.cast, self.alpha_only);
        self.cast = Some(was.unwrap_or(BLACK));
        self.alpha_only = true;
        self.draw(id);
        (self.cast, self.alpha_only) = (was, alpha_only);
    }

    /// A blur of `node`'s child: its source drawn in a scene of its own,
    /// and an image in its place, which each view draws, blurs and puts in
    /// place
    fn blur(&mut self, node: &Node, id: u32, bounds: Rect) {
        let behind = self.composited(node);
        if node.child.is_none() && behind.is_none() {
            return;
        }
        let ext = node.ext();
        let m = self.m;
        let square = |space: &Matrix| blur_frame(&Matrix::concat(&m, space)).3;
        let clamp = Self::clamp_of(node).filter(|(area, space)| !area.is_empty() || square(space));
        // Clamped, it's to the node's box, which its frame has to be square
        // to
        if m.has_perspective() || clamp.is_some_and(|(_, space)| !square(&space)) {
            let Some((behind, back)) = behind.zip(m.invert()) else {
                return self.fall_back("blur", false, bounds, Some(id), Box::new(move |drawer| drawer.draw(id)));
            };
            let to_plan = Matrix::concat(&back, &behind.m);
            return self.fall_back(
                "blur",
                false,
                bounds,
                Some(id),
                Box::new(move |drawer| {
                    let m = Matrix::concat(&drawer.canvas.local_to_device_as_3x3(), &to_plan);
                    drawer.behind = Some(spatial::Behind { m, ..behind.clone() });
                    if let Some(node) = drawer.tree.node(id).cloned() {
                        drawer.op(&node, bounds);
                    }
                }),
            );
        }
        if ext.blur_op_type == Some(rt::BlurOpType::Progressive) {
            return self.progressive(node, bounds);
        }
        let sigma = draw::tent_sigma(node.radius.filter(|radius| radius.is_finite()).unwrap_or(0.0).max(0.0) as f64);
        self.blur_of(node.child, behind, sigma, clamp, tree::leaning(node), bounds, bounds, Filter::Blur);
    }

    /// What's under glass `node`, in its child, blurred and seen through it
    fn glass(&mut self, node: &Node, id: u32, bounds: Rect) {
        let child = node.child;
        let (area, shape, layer) = self.glass.take().map_or((bounds, None, false), |(area, shape, layer)| (area, Some(shape), layer));
        let mask = shape.map(|shape| self.tree.info(shape));
        let whole = mask.and_then(|mask| mask.bounds).unwrap_or(area);
        // Figma draws a shape of it only where something's under some of it,
        // and then all of it, lit and bending what's under it into where
        // nothing is, and a lit box wherever it is
        let behind = self.composited(node);
        if !tree::lit_over_nothing(node) && behind.is_none() && !child.and_then(|child| self.tree.info(child).reach).is_some_and(|under| Rect::intersects2(&area, &under)) {
            return;
        }
        let m = self.m;
        if m.has_perspective() {
            return self.fall_back("glass", false, area, Some(id), Box::new(move |drawer| drawer.draw(id)));
        }
        let ext = node.ext();
        let space = tree::Drawer::effect_space(node);
        let number = |value: Option<f32>| value.filter(|value| value.is_finite()).unwrap_or(0.0);
        let look = GlassLook::of(node);
        #[cfg(test)]
        let look = match DEEP.load(std::sync::atomic::Ordering::Relaxed) {
            0 => look,
            deep => GlassLook { distance: deep as f32, intensity: 1.0, dispersion: 1.0, ..look },
        };
        // A mask that's rough, soft or has a stroke outside shows glass past
        // its edge
        let edge = match ext.fill_index.or(shape).filter(|_| tree::glass_shaped(node)) {
            Some(shape) => self.tree.info(shape).bounds,
            None => Some(space.map_rect(Rect::from_wh(2.0 * look.half_size[0], 2.0 * look.half_size[1])).0),
        };
        let past = mask.is_none_or(|mask| mask.spreads) || !edge.is_some_and(|edge| skia_safe::Contains::contains(&edge.with_outset((0.01, 0.01)), whole));
        // All of the shape near what's shown, however little of it that is,
        // where it isn't a box with those corners
        let plain = shape.filter(|_| tree::glass_shaped(node)).map(|alpha| ext.fill_index.unwrap_or(alpha));
        let shape = plain.map(|shape| {
            let scene = std::mem::replace(&mut self.scene, vello::Scene::new());
            let effects = std::mem::take(&mut self.effects);
            let (soft, within, view) = (self.soft.take(), self.within.take(), self.view);
            if !self.retained {
                let spread = ((look.distance * 0.5 + 6.0) * self.scale()).ceil() as i32 + 2;
                self.view = view.with_outset((spread, spread));
            }
            self.casting(shape);
            (self.soft, self.within, self.view) = (soft, within, view);
            (std::mem::replace(&mut self.scene, scene), std::mem::replace(&mut self.effects, effects))
        });
        // Unclamped, it's blurred in the frame its space is drawn in
        let turn = to_matrix(blur_frame(&m).0.inverse());
        let in_frame = |rect: &Rect| {
            let rect = Matrix::concat(&turn, &m).map_rect(rect).0;
            kurbo::Rect::new(rect.left as f64, rect.top as f64, rect.right as f64, rect.bottom as f64)
        };
        let plain = plain.filter(|_| shape.as_ref().is_some_and(|(_, effects): &(_, Vec<Effect>)| effects.is_empty())).map(|shape| (m, shape));
        let filter = Filter::Glass { space: affine(&Matrix::concat(&m, &space)), look, angle: number(ext.light_angle) as f64, shape, whole: in_frame(&whole), plain, past, layer };
        self.on_page = true;
        let radius = number(ext.blur_radius).max(0.0);
        #[cfg(test)]
        let radius = if DEEP.load(std::sync::atomic::Ordering::Relaxed) > 0 { 0.0 } else { radius };
        self.blur_of(child, behind, draw::tent_sigma(radius as f64), None, None, area, area, filter);
    }

    /// The box `node`'s blur is clamped to, as background blurs are to their
    /// layer's, and the layer's own space, which Figma gives it in. A flat
    /// one, as a level line's is, is only where it's all blurred for
    fn clamp_of(node: &Node) -> Option<(Rect, Matrix)> {
        let area = node.ext().clamp?.to_skia();
        (area.left <= area.right && area.top <= area.bottom && area.width().is_finite() && area.height().is_finite()).then(|| (area, tree::Drawer::effect_space(node)))
    }

    /// Whether all `id` draws is out of a blur
    fn blurred(&self, id: u32) -> bool {
        let Some(node) = self.tree.node(id) else { return false };
        match node.op {
            Op::Blur => node.radius.is_some_and(|radius| radius > 0.0),
            Op::Group | Op::StaticTransformBinding => match (node.child, &node.children[..]) {
                (Some(child), []) | (None, &[child]) => self.blurred(child),
                _ => false,
            },
            _ => false,
        }
    }

    /// Noise or grain over what's in `node`, as tree.rs draws them, in a
    /// slot as a blur is (see `Kind::Blur`), so what blends in it stays in
    /// it
    fn filter(&mut self, node: &Node, id: u32, bounds: Rect) {
        let Some(child) = node.child else { return };
        let m = self.m;
        if m.has_perspective() {
            return self.fall_back(op_name(node.op), false, bounds, Some(id), Box::new(move |drawer| drawer.draw(id)));
        }
        let ext = node.ext();
        let space = tree::Drawer::effect_space(node);
        // Where the effect's space is flat, what's in it as it is, as Skia
        // draws it
        if space.invert().is_none() {
            if self.push(BlendMode::default(), 1.0, bounds) {
                self.draw(child);
                self.pop();
            }
            return;
        }
        let size = ext.noise_size.unwrap_or([1.0, 1.0]);
        let frequency = [1.0 / size[0].max(1e-3), 1.0 / size[1].max(1e-3)];
        let center = ext.center_point.unwrap_or([0.0, 0.0]);
        let in_space = affine(&Matrix::concat(&m, &space));
        let octaves = self.tree.octaves_of(ext.seed.unwrap_or(0) as i32);
        let filter = if node.op == Op::Noise {
            let color = ext.noise_color.unwrap_or(rt::Color { r: 0.0, g: 0.0, b: 0.0, a: 0.25 });
            let secondary = ext.secondary_noise_color.unwrap_or(rt::Color { r: 1.0, g: 1.0, b: 1.0, a: 0.25 });
            let kind = match ext.noise_type {
                Some(rt::NoiseType::Multitone) => 0,
                Some(rt::NoiseType::Duotone) => 2,
                _ => 1,
            };
            Filter::Noise {
                space: in_space,
                frequency,
                center,
                kind,
                density: ext.density.unwrap_or(0.5).clamp(0.0, 1.0),
                color: [color.r, color.g, color.b, color.a],
                secondary: [secondary.r, secondary.g, secondary.b, secondary.a],
                octaves,
            }
        } else {
            let push = node.radius.filter(|radius| radius.is_finite()).unwrap_or(0.0);
            Filter::Grain { space: in_space, frequency, center, push: push as f64, clipped: ext.clip_to_shape, blurred: self.blurred(child), octaves }
        };
        let Some(reach) = self.tree.info(child).bounds else { return };
        let krect = |rect: Rect| {
            let rect = m.map_rect(rect).0;
            kurbo::Rect::new(rect.left as f64, rect.top as f64, rect.right as f64, rect.bottom as f64)
        };
        // Drawn for one view, what grain moves into it from just outside
        // it is drawn too
        let view = self.view;
        if !self.retained {
            let spread = filter.reach(Affine::IDENTITY) as i32;
            self.view = view.with_outset((spread, spread));
        }
        let scene = std::mem::replace(&mut self.scene, vello::Scene::new());
        let effects = std::mem::take(&mut self.effects);
        let soft = self.soft.take();
        let was = (std::mem::replace(&mut self.fresh, true), std::mem::replace(&mut self.layered, true));
        self.draw(child);
        (self.fresh, self.layered) = was;
        self.soft = soft;
        self.view = view;
        let source = std::mem::replace(&mut self.scene, scene);
        let nested = std::mem::replace(&mut self.effects, effects);
        let shown = krect(bounds);
        let Some((transform, patch, square)) = self.stand_in(shown) else { return };
        self.effects.push(Effect {
            kind: Kind::Blur { source, effects: nested, reach: krect(reach), sigma: (0.0, 0.0), clamp: None, turn: Affine::IDENTITY, area: shown, from: shown.origin(), filter, hash: None, on_page: false },
            bounds: shown,
            transform,
            patch,
            square,
        });
    }

    /// A progressive blur, more from its start to its end, as Skia draws it
    /// (see tree.rs): blurs of radii evenly apart, each shown about where
    /// the radius is its own, added up
    fn progressive(&mut self, node: &Node, bounds: Rect) {
        let ext = node.ext();
        let space = tree::Drawer::effect_space(node);
        let point = |offset: Option<rt::Vector>, default: [f32; 2]| {
            // Figma sends them in the space the layer's drawn in already
            let p = match offset.filter(|p| p[0].is_finite() && p[1].is_finite()) {
                Some([x, y]) => skia_safe::Point::new(x, y),
                None => space.map_point((default[0], default[1])),
            };
            p
        };
        let (p0, p1) = tree::faded_along(node, point(ext.start_offset, [0.0, 0.0]), point(ext.end_offset, [0.0, 1.0]));
        let (p0, p1) = ((p0.x as f64, p0.y as f64), (p1.x as f64, p1.y as f64));
        let finite = |value: Option<f32>| value.filter(|value| value.is_finite()).unwrap_or(0.0).max(0.0);
        let (start, end) = (finite(ext.start_radius), finite(node.radius));
        let levels = tree::progressive_levels(start, end, self.scale());
        self.stepped |= levels.len() > 2;
        let rect = kurbo::Rect::new(bounds.left as f64, bounds.top as f64, bounds.right as f64, bounds.bottom as f64);
        if !self.push(BlendMode::default(), 1.0, bounds) {
            return;
        }
        let on_page = std::mem::take(&mut self.on_page);
        for (level, &(at, radius)) in levels.iter().enumerate() {
            let stops: Vec<ColorStop> = tree::progressive_ramp(&levels, level, at)
                .into_iter()
                .map(|(position, alpha)| ColorStop { offset: position, color: DynamicColor::from_alpha_color(AlphaColor::<Srgb>::new([0.0, 0.0, 0.0, alpha])) })
                .collect();
            // Drawn only where any of it shows, between those next to it, as
            // each of a dozen over all of the layer took nearly twice as much
            let ends = [level.checked_sub(1), Some(level + 1)].map(|next| Some(levels.get(next?)?.0));
            let part = strip(bounds, (p0, p1), ends);
            if !self.push(BlendMode::new(Mix::Normal, Compose::Plus), 1.0, part) {
                continue;
            }
            self.on_page = on_page;
            self.blur_of(node.child, self.composited(node), draw::tent_sigma(radius as f64), Self::clamp_of(node), tree::leaning(node), bounds, part, Filter::Blur);
            if self.push(BlendMode::new(Mix::Normal, Compose::DestIn), 1.0, part) {
                let ramp = peniko::Gradient::new_linear(p0, p1).with_extend(Extend::Pad).with_stops(stops.as_slice());
                self.fill(Fill::NonZero, affine(&self.m), &peniko::Brush::Gradient(ramp), None, &rect);
                self.pop();
            }
            self.pop();
        }
        self.pop();
    }

    /// `child` blurred by `sigma`, with the planes `behind` that are over it,
    /// in the current space or the `leaning` one of its layer, clamped to `clamp` if it is, a box in a space of its
    /// own, then seen through glass if that's the `filter`. Shown in `part` of
    /// `bounds` alone
    #[allow(clippy::too_many_arguments)]
    fn blur_of(&mut self, child: Option<u32>, behind: Option<spatial::Behind>, sigma: f32, clamp: Option<(Rect, Matrix)>, leaning: Option<Matrix>, bounds: Rect, part: Rect, filter: Filter) {
        let glass = matches!(filter, Filter::Glass { .. });
        // A background blur shows none of what it's over as it is, so where
        // what it blurs is see-through, it's the page. That's put under it
        // once it's blurred, as glass does itself, so nothing in it blends
        // with the page
        let on_page = std::mem::take(&mut self.on_page) && !glass;
        let m = self.m;
        if sigma <= 0.0 && !glass && !on_page {
            return self.blurs(child, behind);
        }
        // Glass lights its edge over nothing too
        let reach = child.and_then(|child| self.tree.info(child).bounds).or(glass.then(Rect::new_empty));
        if reach.is_none() && behind.is_none() {
            return;
        }
        // Square to what it's clamped to
        let (turn, sx, sy, _) = blur_frame(&clamp.map(|(_, space)| space).or(leaning).map_or(m, |space| Matrix::concat(&m, &space)));
        let in_frame = Matrix::concat(&to_matrix(turn.inverse()), &m);
        let mapped = |by: &Matrix, rect: Rect| {
            let rect = by.map_rect(rect).0;
            kurbo::Rect::new(rect.left as f64, rect.top as f64, rect.right as f64, rect.bottom as f64)
        };
        let frect = |rect: Rect| mapped(&in_frame, rect);
        // Drawn for one view, what's just outside it is blurred into it too
        let view = self.view;
        let reaches = filter.reach(Affine::IDENTITY) as f32;
        if !self.retained {
            let spread = (3.0 * sigma * sx.max(sy) + reaches).ceil() as i32 + 2;
            self.view = view.with_outset((spread, spread));
        }
        // As what's just outside where it shows is blurred into it
        let within = self.within;
        let spread = 3.0 * sigma * sx.max(sy) + reaches + 2.0;
        self.within = within.map(|within| within.with_outset((spread, spread)));
        let scene = std::mem::replace(&mut self.scene, vello::Scene::new());
        let effects = std::mem::take(&mut self.effects);
        let soft = self.soft.take();
        // What's under glass or a background blur gets the page under it
        // once it's blurred, and what's in a layer's blur is alone
        let alone = !glass && !on_page;
        let was = (std::mem::replace(&mut self.fresh, alone), std::mem::replace(&mut self.layered, alone));
        let layers = behind.as_ref().map(|behind| (Matrix::concat(&to_matrix(turn.inverse()), &behind.m), behind.layers().iter().map(|layer| layer.bounds).reduce(Rect::join2)));
        let layers = layers.and_then(|(to_frame, bounds)| Some(mapped(&to_frame, bounds?)));
        let local = behind.as_ref().and_then(|behind| self.tree.info(behind.local?).bounds);
        let reach = reach.or(local).map(|reach| local.map_or(reach, |local| Rect::join2(reach, local))).map(frect).into_iter().chain(layers).reduce(|all, rect| all.union(rect)).unwrap_or_default();
        // Under what a composition's drawn so far Figma has the page already,
        // so glass splits its colors there too. Nothing in it blends with it
        let room = spread / self.scale().max(1e-6);
        let under = Some(bounds.with_outset((room, room))).filter(|_| glass && behind.is_some());
        if let Some(under) = under {
            self.page(under);
        }
        let reach = under.map(frect).into_iter().fold(reach, |all, rect| all.union(rect));
        let layer = under.is_some_and(|under| self.push(BlendMode::default(), 1.0, under));
        self.blurs(child, behind);
        if layer {
            self.pop();
        }
        (self.fresh, self.layered) = was;
        self.soft = soft;
        self.view = view;
        self.within = within;
        let source = std::mem::replace(&mut self.scene, scene);
        let nested = std::mem::replace(&mut self.effects, effects);
        let shown = mapped(&m, part);
        let Some((transform, patch, square)) = self.stand_in(shown) else { return };
        self.effects.push(Effect {
            kind: Kind::Blur {
                source,
                effects: nested,
                reach,
                sigma: ((sigma * sx) as f64, (sigma * sy) as f64),
                clamp: clamp.map(|(area, space)| mapped(&Matrix::concat(&in_frame, &space), area)),
                turn,
                area: frect(part),
                from: frect(bounds).origin(),
                filter,
                hash: None,
                on_page,
            },
            bounds: shown,
            transform,
            patch,
            square,
        });
    }

    /// What's blurred: `child`, then the planes `behind` over it
    fn blurs(&mut self, child: Option<u32>, behind: Option<spatial::Behind>) {
        if let Some(child) = child {
            self.draw(child);
        }
        let Some(behind) = behind else { return };
        let local = behind.local.and_then(|local| Some(Matrix::concat(&behind.m.invert()?, &self.m).map_rect(self.tree.info(local).bounds?).0));
        let reach = behind.layers().iter().map(|layer| layer.bounds).chain(local).reduce(Rect::join2).unwrap_or_default();
        let m = std::mem::replace(&mut self.m, behind.m);
        let apart = behind.plan.apart;
        if !apart || self.push(BlendMode::default(), 1.0, reach) {
            let was = self.behind.take();
            for (drawn, layer) in behind.layers().iter().enumerate() {
                self.behind = behind.further(drawn);
                self.plan_layer(layer, &behind.m);
            }
            self.behind = was;
            self.m = m;
            if let Some(local) = behind.local {
                self.draw(local);
            }
            if apart {
                self.pop();
            }
        }
        self.m = m;
    }

    /// An image that stands in for an effect over `rect`, in the scene's
    /// space, which views put in place: its transform and patch in the
    /// scene's encoding, and the transform of the square it's drawn in,
    /// `usize::MAX` if that's shared
    fn stand_in(&mut self, rect: kurbo::Rect) -> Option<(usize, usize, usize)> {
        let brush = ImageBrush { image: nothing(), sampler: ImageSampler { x_extend: Extend::Reflect, y_extend: Extend::Reflect, quality: ImageQuality::Low, alpha: 1.0 } };
        // A square of its own, which a view makes whole pixels of
        let square = Affine::new([rect.width(), 0.0, 0.0, rect.height(), rect.x0, rect.y0]);
        let before = self.scene.encoding().transforms.len();
        if self.soft.is_none() {
            self.scene.encoding_mut().flags |= Encoding::FORCE_NEXT_TRANSFORM;
        }
        // Its own transform, which a view sets, unlike any other
        self.fill_shape(Fill::NonZero, square, &brush, Some(Affine::scale(0.123456789)), &kurbo::Rect::new(0.0, 0.0, 1.0, 1.0));
        let encoding = self.scene.encoding();
        if !matches!(encoding.resources.patches.last(), Some(Patch::Image { .. })) {
            self.fail("effect's image");
            return None;
        }
        let n = encoding.transforms.len();
        let own = n >= before + 2 && encoding.transforms[n - 2] == Transform::from_kurbo(&square) && square != Affine::IDENTITY;
        Some((n - 1, encoding.resources.patches.len() - 1, if own { n - 2 } else { usize::MAX }))
    }

    /// What Skia draws with `draw`, from `node` where that has it by its id,
    /// over `bounds` in the current space, which each view has it draw onto
    /// the atlas at the zoom it's at
    fn fall_back(&mut self, kind: &'static str, blends: bool, bounds: Rect, node: Option<u32>, draw: SkiaDraw) {
        let _t = timer(8);
        // Drawn alone, it can't mix with what's under it
        if blends {
            return self.fail(format!("blends in what Skia draws: {kind}"));
        }
        let device = self.m.map_rect(bounds).0;
        // Pixels more each way, where it's smoothed at the edges, as what's
        // drawn there is transparent
        let pixel = 2.0;
        let rect = kurbo::Rect::new((device.left - pixel) as f64, (device.top - pixel) as f64, (device.right + pixel) as f64, (device.bottom + pixel) as f64);
        let Some((transform, patch, square)) = self.stand_in(rect) else { return };
        static IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = IDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.effects.push(Effect { kind: Kind::Skia { name: kind, id, m: self.m, cast: self.cast, node, draw }, bounds: rect, transform, patch, square });
    }

    /// Puts `effects`, of a scene with `encoding` that `t` places over
    /// `view` of a texture, in place, `depth` blurs deep
    pub fn put(&mut self, plan: &mut Plan, effects: &mut [Effect], encoding: &mut Encoding, t: Affine, view: kurbo::Rect, depth: usize) -> Result<(), String> {
        let c = t.as_coeffs();
        let scale = c[0].hypot(c[1]);
        for effect in effects {
            if self.leaving && !matches!(effect.kind, Kind::Blur { .. } | Kind::Image { .. }) {
                continue;
            }
            // What its image covers part of a pixel of it has as see-through
            // as that already, so it's drawn over whole pixels, or that's
            // taken twice, as where its bounds are a shape's own edge
            if effect.square < encoding.transforms.len() {
                let b = effect.bounds;
                let square = |r: kurbo::Rect| Affine::new([r.width(), 0.0, 0.0, r.height(), r.x0, r.y0]);
                let shown = t.transform_rect_bbox(b);
                let whole = kurbo::Rect::new(shown.x0.floor(), shown.y0.floor(), shown.x1.ceil(), shown.y1.ceil());
                let placed = match t.determinant() != 0.0 && c[1] == 0.0 && c[2] == 0.0 && b.area() > 0.0 {
                    true => t.inverse() * square(whole),
                    false => square(b),
                };
                encoding.transforms[effect.square] = Transform::from_kurbo(&placed);
            }
            match &mut effect.kind {
                Kind::Blur { source, effects, reach, sigma, clamp, turn, area, from, filter, hash, on_page } => {
                    let sigma = (sigma.0 * scale, sigma.1 * scale);
                    let blurs = matches!(filter, Filter::Blur | Filter::Glass { .. });
                    let blurred = REACH * sigma.0.max(sigma.1);
                    let blur_margin = if blurs { (blurred + past_reach(blurred as f32) as f64).ceil() + 1.0 } else { 0.0 };
                    // Glass's shape has a slot of its own, with room of its own
                    let margin = blur_margin + filter.bent(t);
                    // Blurred in its frame as `t` turns it, from which `tf`
                    // only scales and moves
                    let k = scale.max(1e-12);
                    let frame = Affine::new([c[0] / k, c[1] / k, c[2] / k, c[3] / k, 0.0, 0.0]) * *turn;
                    let tf = frame.inverse() * t * *turn;
                    let view_f = frame.inverse().transform_rect_bbox(view);
                    let boxed = clamp.map(|clamp| tf.transform_rect_bbox(clamp));
                    // Past the box it's clamped to, it's as at its edge, from
                    // the nearest of it
                    let nearest = |shown: kurbo::Rect| {
                        let boxed = boxed.filter(|boxed| !boxed.inflate(1.0, 1.0).contains_rect(shown))?;
                        Some(kurbo::Rect::new(shown.x0.clamp(boxed.x0, boxed.x1), shown.y0.clamp(boxed.y0, boxed.y1), shown.x1.clamp(boxed.x0, boxed.x1), shown.y1.clamp(boxed.y0, boxed.y1)))
                    };
                    let reached = tf.transform_rect_bbox(*reach).inflate(margin, margin);
                    // Glass is drawn all over, as it lights its edge where
                    // nothing's under it too
                    let all_over = matches!(filter, Filter::Glass { .. });
                    let shows = |view: kurbo::Rect| {
                        let shown = tf.transform_rect_bbox(*area).intersect(view);
                        match nearest(shown) {
                            Some(near) if near.overlaps(reached) => shown,
                            Some(_) => kurbo::Rect::ZERO,
                            None if all_over => shown,
                            None => shown.intersect(reached),
                        }
                    };
                    let hidden = self.leaving || depth == 0 && !plan.parts.is_empty() && plan.parts.iter().all(|part| {
                        let shown = shows(frame.inverse().transform_rect_bbox(*part));
                        shown.width() <= 0.0 || shown.height() <= 0.0
                    });
                    let shown = shows(view_f);
                    if shown.width() <= 0.0 || shown.height() <= 0.0 {
                        Plan::patch(encoding, effect, nothing(), Affine::IDENTITY);
                        continue;
                    }
                    // From all of the view this draws part of, the same for
                    // each part
                    let shown = match plan.blur_view.filter(|_| depth == 0) {
                        Some(whole) => shows(frame.inverse().transform_rect_bbox(whole)),
                        None => shown,
                    };
                    // Further in from a box of glass's edge than it bends
                    // what's under it, it shows what's under it there alone,
                    // as up close in tiles
                    let margin = match filter {
                        Filter::Glass { space, look, shape: None, .. } => {
                            let corner = look.radii.iter().zip(&look.smoothings).map(|(r, s)| r * (1.0 + s)).fold(0.0, f32::max);
                            let inset = ((look.distance + look.bevel + corner) as f64 * stretch(t * *space)).ceil() + 2.0;
                            let core = tf.transform_rect_bbox(*area).inflate(-inset, -inset);
                            match core.width() > 0.0 && core.height() > 0.0 && core.contains_rect(shown) {
                                true => blur_margin + 2.0,
                                false => margin,
                            }
                        }
                        _ => margin,
                    };
                    let mut region = match nearest(shown) {
                        Some(near) => shown.union(near.inflate(margin, margin)),
                        None => shown.inflate(margin, margin),
                    };
                    // Glass bends what's under it in from its edge alone, but a
                    // shape's slope is from how high it is around there too
                    if let Filter::Glass { space, look, shape, whole, plain, .. } = filter {
                        let (area, past) = match shape {
                            Some(_) => (*whole, blur_margin.max((look.slope_step() as f64 * stretch(t * *space)).ceil() + 2.0)),
                            None => (*area, blur_margin),
                        };
                        region = region.intersect(tf.transform_rect_bbox(area).inflate(past, past));
                        // Only what's seen through it where it shows, where
                        // it's bent from so far that's worth working out
                        if margin > 0.25 * shown.width().max(shown.height()) && !loose() {
                            let to_layer = (tf * turn.inverse() * *space).inverse();
                            let shown = shown.inflate(3.0, 3.0);
                            let high = plain.as_ref().zip(self.kit).and_then(|((m, shape), kit)| {
                                vello_glass::High::of(look, shown, to_layer, tf * turn.inverse(), |canvas| {
                                    canvas.concat(m);
                                    let mut drawer = Drawer::new(self.tree, self.images, kit, canvas, 1.0);
                                    drawer.casting(Some(BLACK));
                                    drawer.draw(*shape);
                                })
                            });
                            if shape.is_none() || high.is_some() {
                                let seen = vello_glass::seen(look, shown, to_layer, high.as_ref());
                                let seen = region.intersect(seen.inflate(blur_margin + 2.0, blur_margin + 2.0));
                                if seen.width() > 0.0 && seen.height() > 0.0 {
                                    region = seen;
                                }
                            }
                        }
                    }
                    // A wide blur's source is drawn smaller, which the blur
                    // would average it down to anyway, as Skia does, by
                    // half as much, for each of its pixels to be of 16
                    // samples still. What's under glass too, as glass is
                    // worked out at the view's pixels in a slot of its own,
                    // though it's blurred at a finer level than other blurs
                    // are, see `glass_level`
                    let shrink = if blurs { shrink(sigma.0.max(sigma.1)) } else { 1 } << plan.coarser;
                    let off_grid = frame.as_coeffs()[..4].iter().any(|v| (v - v.round()).abs() > 1e-6);
                    // What's under glass is in pixels as big as Figma has it
                    // in, which it's seen from between
                    let (pixel, fine) = match filter {
                        Filter::Glass { space, look, .. } if shrink == 1 => {
                            // Of what's drawn into, for each of the view's
                            let own = stretch(plan.from_page);
                            let stretch = stretch(t * *space) / own;
                            // Nor where the texture isn't as wide
                            let fine = look.fine(stretch) && region.width().max(region.height()) < 4000.0;
                            let pixel = (!look.deep() || fine && plan.fine).then(|| own * look.pixel(stretch, blurred / own));
                            (pixel, fine)
                        }
                        _ => (None, false),
                    };
                    let s = pixel.unwrap_or(shrink as f64);
                    // Blurred at a level, averaged in blocks of the slot's
                    // pixels from its corner, so its corner's put on a grid of
                    // them from the effect's, the same for every tile and
                    // piece, or each blurs other pixels together. In a frame
                    // turned off the view's pixels, that corner's at a fraction
                    // of the frame's, which a tile's would be too
                    let level = match filter {
                        _ if !blurs => 0,
                        Filter::Glass { .. } => glass_level((blurred / s) as f32),
                        _ => blur_level((blurred / s) as f32),
                    };
                    let g = s * (1u32 << level) as f64;
                    let corner = tf * *from;
                    let corner = if off_grid { corner } else { kurbo::Point::new(corner.x.floor(), corner.y.floor()) };
                    // `rect` from a corner on a grid of `g` from the effect's,
                    // in pixels `s` of the view's each
                    let from = |corner: kurbo::Point, rect: kurbo::Rect, g: f64, s: f64| {
                        let (gx, gy) = (corner.x.rem_euclid(g), corner.y.rem_euclid(g));
                        let (left, top) = (((rect.x0 - gx) / g).floor() * g + gx, ((rect.y0 - gy) / g).floor() * g + gy);
                        (left, top, ((rect.x1 - left) / s).ceil() as i32, ((rect.y1 - top) / s).ceil() as i32)
                    };
                    let on_grid = |rect: kurbo::Rect, g: f64, s: f64| from(corner, rect, g, s);
                    // As big as Figma's, they're from the middle of the tile
                    // of its the effect's middle is in, and its next ones are
                    // on the same grid or half of one off it
                    let (left, top, width, height) = match pixel.filter(|_| !off_grid) {
                        Some(_) => {
                            let middle = (plan.from_page.inverse() * frame * tf * area.center()).to_vec2() / FIGMA_TILE;
                            let middle = (middle.floor() + kurbo::Vec2::new(0.5, 0.5)) * FIGMA_TILE;
                            from(frame.inverse() * plan.from_page * middle.to_point(), region, g, s)
                        }
                        None => on_grid(region, g, s),
                    };
                    // Glass, at the view's pixels where it shows and a little
                    // around, for its image to be taken from between them,
                    // and its shape for how high it is and for its bevel, each
                    // as much smaller as it's blurred and as far around as
                    // that takes from
                    let lens = match filter {
                        Filter::Glass { space, look, shape, whole, .. } => {
                            // Smaller only once what's under it has been
                            let o = (1u32 << plan.coarser.saturating_sub(1)) as f64;
                            let out = on_grid(shown.inflate(2.0, 2.0), o, o);
                            let shape = shape.as_ref().map(|_| {
                                let stretch = stretch(t * *space);
                                let (ol, ot) = (out.0, out.1);
                                let shown = kurbo::Rect::new(ol, ot, ol + out.2 as f64 * o, ot + out.3 as f64 * o);
                                [0, 1].map(|part| {
                                    // Drawn at the level it's blurred at, not at
                                    // half that and averaged, as it's blurred
                                    // over so many of its pixels that the 16
                                    // samples each is of are plenty
                                    let reach = look.shape_reaches(stretch as f32, 1.0)[part];
                                    let ss = if reach > 0.0 { 1u32 << glass_level(reach) } else { 1 } as f64 * o;
                                    // As far as it's blurred in its slot
                                    let reach = look.shape_reaches((stretch / ss) as f32, (1.0 / ss) as f32)[part];
                                    let level = glass_level(reach);
                                    // How high it is is taken a step either side
                                    let step = if part == 0 { look.slope_step() as f64 * stretch } else { 0.0 };
                                    // As far as it's blurred and a pixel and a
                                    // half of its level past that
                                    let past = ss * (reach + 1.5 * (1u32 << level) as f32 + 2.0) as f64 + step;
                                    let region = shown.inflate(past, past).intersect(tf.transform_rect_bbox(*whole).inflate(past, past));
                                    (on_grid(region, ss * (1u32 << level) as f64, ss), ss, reach)
                                })
                            });
                            Some((out, o, shape))
                        }
                        _ => None,
                    };
                    let f = 1.0 / s;
                    let sigma = (sigma.0 * f, sigma.1 * f);
                    // Figma's blur takes nothing from pixels as far as it reaches
                    let sigma = if pixel.is_some() && REACH * sigma.0.max(sigma.1) <= 1.0 { (0.0, 0.0) } else { sigma };
                    if depth >= BLUR_DEPTH {
                        Plan::patch(encoding, effect, nothing(), Affine::IDENTITY);
                        continue;
                    }
                    plan.drew_fine |= fine && plan.fine;
                    let sizes = [(width, height)].into_iter().chain(lens.iter().flat_map(|(out, _, shape)| [(out.2, out.3)].into_iter().chain(shape.iter().flatten().map(|(shape, ..)| (shape.2, shape.3)))));
                    if sizes.into_iter().any(|(width, height)| width > 8192 || height > 8192) {
                        return Err("blur bigger than its texture".into());
                    }
                    while plan.depths.len() <= depth {
                        plan.depths.push(Depth { scene: vello::Scene::new(), shelf: Shelf { width: 8192, height: 8192, x: 0, y: 0, row: 0 }, blurs: Vec::new(), used: 0, key: Some(Default::default()) });
                    }
                    let (x, y) = plan.depths[depth].room(width, height).ok_or("blurs past their texture")?;
                    // As fine as Figma's, it's not to take the room of the rest
                    if fine && plan.fine && y + height > blur_room() / 2 {
                        return Err("blurs past their texture".into());
                    }
                    let in_slot = Affine::translate((x as f64, y as f64)) * Affine::scale(f) * Affine::translate((-left, -top)) * tf;
                    let to_slot = in_slot * turn.inverse();
                    let slot = kurbo::Rect::new(x as f64, y as f64, (x + width) as f64, (y + height) as f64);
                    // Of paths and images alone, the same each time it's
                    // drawn the same: its paths hashed once, and the images
                    // it draws each time
                    let paths = source.encoding();
                    let shape = match filter {
                        Filter::Glass { shape: Some(shape), .. } => Some(shape),
                        _ => None,
                    };
                    let plain = effects.iter().all(|effect| matches!(effect.kind, Kind::Image { .. } | Kind::Page { .. })) && paths.resources.glyphs.is_empty() && shape.as_ref().is_none_or(|(shape, effects)| effects.is_empty() && shape.encoding().resources.glyphs.is_empty());
                    if plain && hash.is_none() {
                        use std::hash::{Hash, Hasher};
                        let mut hasher = std::collections::hash_map::DefaultHasher::new();
                        for paths in std::iter::once(paths).chain(shape.as_ref().map(|(shape, _)| shape.encoding())) {
                            bytemuck::cast_slice::<_, u8>(&paths.path_tags).hash(&mut hasher);
                            paths.path_data.hash(&mut hasher);
                            bytemuck::cast_slice::<_, u8>(&paths.draw_tags).hash(&mut hasher);
                            paths.draw_data.hash(&mut hasher);
                            bytemuck::cast_slice::<_, u8>(&paths.transforms).hash(&mut hasher);
                            bytemuck::cast_slice::<_, u8>(&paths.styles).hash(&mut hasher);
                            for stop in &paths.resources.color_stops {
                                (stop.offset.to_bits(), stop.color.components.map(f32::to_bits)).hash(&mut hasher);
                            }
                        }
                        *hash = Some(hasher.finish());
                    }
                    // Its shape in slots of its own beside it, and from a pixel
                    // of glass's slot to one of each, from their corners
                    let shape = match (shape, lens.as_ref().and_then(|(_, _, shape)| shape.as_ref())) {
                        (Some((shape, effects)), Some(parts)) => {
                            let ((ol, ot, ..), o, _) = *lens.as_ref().unwrap();
                            let mut slots = [([0; 4], [0.0; 3], 0.0); 2];
                            for (at, &((sl, st, sw, sh), ss, reach)) in slots.iter_mut().zip(parts) {
                                let (sx, sy) = plan.depths[depth].room(sw, sh).ok_or("blurs past their texture")?;
                                let to_slot = Affine::translate((sx as f64, sy as f64)) * Affine::scale(1.0 / ss) * Affine::translate((-sl, -st)) * tf * turn.inverse();
                                let slot = kurbo::Rect::new(sx as f64, sy as f64, (sx + sw) as f64, (sy + sh) as f64);
                                let was = std::mem::replace(&mut self.leaving, hidden);
                                self.put(plan, effects, shape.encoding_mut(), to_slot, slot, depth + 1)?;
                                self.leaving = was;
                                if hidden {
                                    continue;
                                }
                                let scene = &mut plan.depths[depth].scene;
                                scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &slot);
                                scene.append(shape, Some(to_slot));
                                scene.pop_layer();
                                *at = ([sx, sy, sw, sh], [(o / ss) as f32, ((ol - sl) / ss) as f32, ((ot - st) / ss) as f32], reach);
                            }
                            Some(slots)
                        }
                        _ => None,
                    };
                    // Glass's own slot, and from a pixel of it to one of what's
                    // under it, from their corners
                    let lens = match &lens {
                        Some(((ol, ot, ow, oh), o, _)) => {
                            let (ox, oy) = plan.depths[depth].room(*ow, *oh).ok_or("blurs past their texture")?;
                            let to_out = Affine::translate((ox as f64, oy as f64)) * Affine::scale(1.0 / o) * Affine::translate((-ol, -ot)) * tf * turn.inverse();
                            let under = [(o / s) as f32, ((ol - left) / s) as f32, ((ot - top) / s) as f32];
                            Some(([ox, oy, *ow, *oh], to_out, under, (*ol, *ot, *o)))
                        }
                        None => None,
                    };
                    // From a pixel of the slot, from its corner, to the
                    // effect's own space
                    let from_slot = |space: &Affine| {
                        let c = (Affine::translate((-(x as f64), -(y as f64))) * to_slot * *space).inverse().as_coeffs();
                        c.map(|c| c as f32)
                    };
                    let done = match filter {
                        Filter::Blur => SlotEffect::Blur { page: plan.page.filter(|_| *on_page).map_or([0.0; 4], |page| *page.as_array()) },
                        Filter::Noise { space, frequency, center, kind, density, color, secondary, octaves } => {
                            SlotEffect::Noise { to_effect: from_slot(space), frequency: *frequency, center: *center, kind: *kind, density: *density, color: *color, secondary: *secondary, octaves: *octaves }
                        }
                        Filter::Grain { space, frequency, center, push, clipped, blurred, octaves } => {
                            let l = (to_slot * *space).as_coeffs();
                            let push = [l[0] * *push, l[1] * *push, l[2] * *push, l[3] * *push].map(|v| v as f32);
                            SlotEffect::Grain { to_effect: from_slot(space), frequency: *frequency, center: *center, push, clipped: *clipped, blurred: *blurred, octaves: *octaves }
                        }
                        Filter::Glass { space, look, angle, past, layer, .. } => {
                            let Some((out, to_out, under, _)) = lens else { return Err("glass with no slot".into()) };
                            let mut to_layer = (Affine::translate((-(out[0] as f64), -(out[1] as f64))) * to_out * *space).inverse().as_coeffs().map(|c| c as f32);
                            to_layer[4] -= look.half_size[0];
                            to_layer[5] -= look.half_size[1];
                            let c = (to_out * *space).as_coeffs();
                            // Lit from the same side of the canvas however
                            // the layer's turned
                            let turned = (t * *space).as_coeffs();
                            let (sin, cos) = (angle.to_radians() - turned[1].atan2(turned[0]) + std::f64::consts::FRAC_PI_2).sin_cos();
                            // Glass shows none of what it's over as it is, so where
                            // what's bent into it is see-through, it's the page
                            let page = plan.page.map_or([0.0; 4], |page| *page.as_array());
                            SlotEffect::Glass(Glass { to_layer, to_slot: [c[0], c[1], c[2], c[3]].map(|v| v as f32), page, shape, look: GlassLook { light: [cos as f32, sin as f32], ..look.clone() }, nested: depth > 0, past: *past, layer: *layer, out, under, exact: pixel.is_some() })
                        }
                    };
                    let drawn_before = self.drawn.len();
                    let coarse_before = self.coarse.len();
                    #[cfg(test)]
                    let drew_before = self.drew.len();
                    let was = std::mem::replace(&mut self.leaving, hidden);
                    let from_page = plan.from_page;
                    plan.from_page = Affine::translate((x as f64, y as f64)) * Affine::scale(f) * Affine::translate((-left, -top)) * frame.inverse() * from_page;
                    self.put(plan, effects, source.encoding_mut(), to_slot, slot, depth + 1)?;
                    plan.from_page = from_page;
                    self.leaving = was;
                    if hidden {
                        Plan::patch(encoding, effect, nothing(), Affine::IDENTITY);
                        continue;
                    }
                    #[cfg(test)]
                    if depth == 0 {
                        let over = t.transform_rect_bbox(effect.bounds).intersect(view);
                        self.drew[drew_before..].iter_mut().for_each(|(at, ..)| *at = over);
                    }
                    // What's in it shows all over it
                    if depth == 0 && (plan.coarser > 0 || fine && !plan.fine || self.coarse.len() > coarse_before) {
                        self.coarse.truncate(coarse_before);
                        self.coarse.push(t.transform_rect_bbox(effect.bounds).intersect(view));
                    }
                    let depth_key = &mut plan.depths[depth].key;
                    match (plain, *hash, depth_key.as_mut()) {
                        (true, Some(hash), Some(key)) => {
                            use std::hash::Hash;
                            // To a 1024th of a pixel, as where it's placed
                            // comes out a little otherwise from each part
                            let round = |v: f64| (v * 1024.0).round() as i64;
                            (hash, to_slot.as_coeffs().map(round), [x, y, width, height], clamp.map(|clamp| [clamp.x0, clamp.y0, clamp.x1, clamp.y1].map(round)), round(sigma.0), round(sigma.1), round(s)).hash(key);
                            lens.map(|(out, to_out, ..)| (out, to_out.as_coeffs().map(round))).hash(key);
                            shape.map(|shapes| shapes.map(|(slot, from, _)| (slot, from.map(|v| round(v as f64))))).hash(key);
                            plan.page.map(packed).filter(|_| effects.iter().any(|effect| matches!(effect.kind, Kind::Page { .. }))).hash(key);
                            done.numbers().for_each(|v| ((v as f64 * 4096.0).round() as i64).hash(key));
                            for (image, level) in &self.drawn[drawn_before..] {
                                (image, level, self.images.get(&**image).map(|img| img.id())).hash(key);
                            }
                        }
                        _ => *depth_key = None,
                    }
                    // Timed, they're drawn each time rather than kept
                    #[cfg(test)]
                    if REPEATS.load(std::sync::atomic::Ordering::Relaxed) > 0 {
                        *depth_key = None;
                    }
                    let scene = &mut plan.depths[depth].scene;
                    scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &slot);
                    let within = clamp.filter(|clamp| clamp.area() > 0.0);
                    if let Some(clamp) = within {
                        scene.push_clip_layer(Fill::NonZero, in_slot, &clamp);
                    }
                    scene.append(source, Some(to_slot));
                    if within.is_some() {
                        scene.pop_layer();
                    }
                    scene.pop_layer();
                    // Glass is drawn from its own slot
                    let (image, back) = match lens {
                        Some((out, _, _, (ol, ot, o))) => (slot_image(out[2], out[3]), *turn * tf.inverse() * Affine::translate((ol, ot)) * Affine::scale(o)),
                        None => (slot_image(width, height), *turn * tf.inverse() * Affine::translate((left, top)) * Affine::scale(s)),
                    };
                    let clamp = clamp.map(|clamp| {
                        let clamp = in_slot.transform_rect_bbox(clamp);
                        [(clamp.x0 - x as f64) as f32, (clamp.y0 - y as f64) as f32, (clamp.x1 - x as f64) as f32, (clamp.y1 - y as f64) as f32]
                    });
                    let job = Job { slot: [x, y, width, height], reach: ((REACH * sigma.0) as f32, (REACH * sigma.1) as f32), clamp, effect: done };
                    Plan::patch(encoding, effect, image.clone(), back);
                    // Drawn bigger or turned, it's sampled smoothly, as Skia
                    // draws a blur back
                    let [a, b, c, d, ..] = (tf * back).as_coeffs();
                    let exact = [a - 1.0, b, c, d - 1.0].iter().all(|off| off.abs() < 1e-5);
                    if let Some(Patch::Image { draw_data_offset, .. }) = encoding.resources.patches.get(effect.patch) {
                        let at = *draw_data_offset + 2;
                        let quality = if exact { ImageQuality::Low } else { ImageQuality::Medium };
                        encoding.draw_data[at] = (encoding.draw_data[at] & !(3 << 12)) | (quality as u32) << 12;
                    }
                    plan.depths[depth].blurs.push(Placed { job, image });
                }
                Kind::Image { key, width, brush, casts } => {
                    let shown = t.transform_rect_bbox(effect.bounds).intersect(view);
                    if let Some(brush) = brush.as_ref().filter(|_| effect.transform < encoding.transforms.len()) {
                        encoding.transforms[effect.transform] = Transform::from_kurbo(brush);
                    }
                    // Out of view, it takes no room in Vello's atlas
                    if shown.width() <= 0.0 || shown.height() <= 0.0 {
                        Plan::patch_image(encoding, effect, nothing());
                        continue;
                    }
                    let images = self.images;
                    let Some((name, img)) = images.get_key_value(&**key) else { return Err("image gone".into()) };
                    // As `image` picks it, for how wide it's shown here
                    let texels = img.image.width() as f32 / (*width * scale as f32).max(1e-6);
                    // A fragment drawn bigger than when it was encoded
                    let wants = (*width * scale as f32 * ASKED as f32).max(if *casts { casting(img.original, *width as f64 * scale) as f32 } else { 0.0 });
                    if (img.image.width() as f32) < wants && (img.original.0 as f32) > img.image.width() as f32 && img.image.width() < 4096 && !super::render::stands_in(key) && !self.asked.sharper.iter().any(|(sharper, _)| sharper == key) {
                        self.asked.sharper.push((key.clone(), wants as f64));
                    }
                    if texels < 2.0 && img.original.0 as f32 > img.image.width() as f32 && !self.asked.finer.contains(key) {
                        self.asked.finer.push(key.clone());
                    }
                    if self.leaving || depth == 0 && !plan.parts.is_empty() && !plan.parts.iter().any(|part| shown.overlaps(*part)) {
                        self.shown.push((key.clone(), *width * scale as f32));
                        Plan::patch_image(encoding, effect, nothing());
                        continue;
                    }
                    let level = level_of(img, texels, *casts);
                    // Of the copies Figma takes at 16 places too
                    let kept = img.image.width().max(img.image.height()) as u32;
                    let casts = *casts;
                    let places = |level: u32| if casts { kept >> level <= smallest(img.original) } else { always_whole(img.original) && level == 0 };
                    if self.coarser > 0 {
                        self.coarse.push(shown);
                    }
                    #[cfg(test)]
                    self.drew.push((shown, key.to_string(), img.id()));
                    let level = (level + self.coarser).min(12);
                    // Blurs' sources note each image they draw, to be drawn
                    // again once one changes
                    let found = match self.picked.get(&(name.as_str(), level)).filter(|_| depth == 0) {
                        Some(found) => found.clone(),
                        None => {
                            let vello = self.vello.as_deref_mut().ok_or("no Vello")?;
                            let found = (0..=level).rev().find_map(|level| vello.picture(key, img, level).map(|data| (data, level)));
                            if let Some((_, level)) = &found {
                                self.drawn.push((key.clone(), *level));
                            }
                            self.picked.insert((name.as_str(), level), found.clone());
                            found
                        }
                    };
                    let Some((data, level)) = found else {
                        return Err("image Vello can't draw".into());
                    };
                    // Only the part of it the view shows, and a few texels
                    // around for sampling, goes in the atlas: zoomed in, a
                    // whole image took it for a corner of it shown
                    let part = brush.as_ref().filter(|_| effect.transform < encoding.transforms.len()).and_then(|brush| {
                        let to_view = t * *brush;
                        if to_view.determinant().abs() < 1e-12 {
                            return None;
                        }
                        let uv = to_view.inverse().transform_rect_bbox(shown.inflate(2.0, 2.0));
                        let (w, h) = (data.width as f64, data.height as f64);
                        // On a grid, so a view moved a little takes the same
                        // part, copied once
                        let down = |v: f64| ((v - CROP_TEXELS) / CROP_GRID).floor() * CROP_GRID;
                        let up = |v: f64| ((v + CROP_TEXELS) / CROP_GRID).ceil() * CROP_GRID;
                        let (x0, y0) = (down(uv.x0 * w).clamp(0.0, w), down(uv.y0 * h).clamp(0.0, h));
                        let (x1, y1) = (up(uv.x1 * w).clamp(0.0, w), up(uv.y1 * h).clamp(0.0, h));
                        // Not worth a copy of its own unless it saves a
                        // good part of it
                        if x1 <= x0 || y1 <= y0 || (x1 - x0) * (y1 - y0) > w * h * CROP_WORTH {
                            return None;
                        }
                        let rect = [x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32];
                        let (part, [x, y, pw, ph]) = self.vello.as_deref_mut()?.part(key, level, &data, rect)?;
                        let (x, y, pw, ph) = (x as f64, y as f64, pw as f64, ph as f64);
                        Some((part, *brush * Affine::new([pw / w, 0.0, 0.0, ph / h, x / w, y / h])))
                    });
                    let data = match part {
                        Some((part, placed)) => {
                            encoding.transforms[effect.transform] = Transform::from_kurbo(&placed);
                            part
                        }
                        None => data,
                    };
                    let shown = *width * scale as f32;
                    let widest = self.widest.entry(name.as_str()).or_insert(-1.0);
                    if shown > *widest {
                        *widest = shown;
                        self.shown.push((key.clone(), shown));
                    }
                    Plan::patch_image(encoding, effect, data);
                    // Taken at 16 places by Ligma's shaders, however many
                    // texels there are, as `gap` tells them
                    if let Some(Patch::Image { draw_data_offset, .. }) = encoding.resources.patches.get(effect.patch) {
                        let kept = &mut encoding.draw_data[*draw_data_offset + 2];
                        if *kept & SMOOTHED == 0 {
                            *kept = *kept & 0x3FFFF | (places(level) as u32) << 18;
                        }
                    }
                }
                Kind::Pattern { laid, px } => {
                    let shown = t.transform_rect_bbox(effect.bounds).intersect(view);
                    if shown.width() <= 0.0 || shown.height() <= 0.0 {
                        Plan::patch_image(encoding, effect, nothing());
                        continue;
                    }
                    let canvas = skia_safe::Canvas::new_null();
                    let mut drawer = Drawer::new(self.tree, self.images, self.kit.ok_or("no Kit")?, &canvas, 1.0);
                    let (_, image) = drawer.pattern_tile(laid, *px * scale as f32).ok_or("pattern")?;
                    let (image, gap) = image.ok_or_else(|| format!("a pattern's tile at {px} by {scale}"))?;
                    // Taken at 16 places, however many texels there are
                    let smooth = laid.past.then(|| laid.fine(*px * scale as f32).is_some_and(|(_, smooth)| smooth));
                    let data = self.vello.as_deref_mut().ok_or("no Vello")?.pattern(image);
                    if plan.patterns.insert(data.data.id()) {
                        plan.patterns_area += (data.width as u64 + 2) * (data.height as u64 + 2);
                    }
                    Plan::patch_image(encoding, effect, data);
                    if let Some(Patch::Image { draw_data_offset, .. }) = encoding.resources.patches.get(effect.patch) {
                        // As Ligma's shaders read it, in 128ths of a texel
                        let gap = gap.map(|gap| (gap * 128.0).round().clamp(-64.0, 63.0) as i32 as u32 & 0x7F);
                        let kept = &mut encoding.draw_data[*draw_data_offset + 2];
                        *kept = *kept & 0x3FFFF | gap[0] << 18 | gap[1] << 25;
                        if let Some(smooth) = smooth {
                            *kept = *kept & !SMOOTHED | if smooth { SMOOTHED } else { 0 };
                        }
                    }
                }
                Kind::Page { at } => encoding.draw_data[*at] = plan.page.map_or(0, packed),
                Kind::Skia { name, id, m, cast, draw, .. } => {
                    let whole = t.transform_rect_bbox(effect.bounds);
                    let shown = whole.intersect(view);
                    if shown.width() <= 0.0 || shown.height() <= 0.0 {
                        Plan::patch(encoding, effect, nothing(), Affine::IDENTITY);
                        continue;
                    }
                    let (left, top) = (shown.x0.floor() as i32, shown.y0.floor() as i32);
                    let (width, height) = (shown.x1.ceil() as i32 - left, shown.y1.ceil() as i32 - top);
                    let (page, x, y) = self.room(width, height).ok_or("atlas full")?;
                    // Drawn whole, where it's placed the same to the pixel, it's
                    // what an earlier view had Skia draw, unless an image it
                    // drew with has come since
                    let placed = Affine::translate((-(left as f64), -(top as f64))) * t;
                    let key = (shown == whole).then(|| PieceKey::new(*id, placed, width, height, plan.page));
                    let images = self.images;
                    let views = self.vello.as_deref().map_or(0, |vello| vello.views);
                    let reused = key.as_ref().and_then(|key| {
                        let vello = self.vello.as_deref_mut()?;
                        let piece = vello.pieces.get_mut(key)?;
                        if !piece.images.iter().all(|(key, id)| images.get(&**key).is_some_and(|img| img.id() == *id)) {
                            return None;
                        }
                        piece.view = views;
                        Some((piece.image.clone(), piece.counts, piece.used.clone()))
                    });
                    if let Some((image, counts, mut used)) = reused {
                        let canvas = self.pages[page].canvas();
                        canvas.draw_image(&image, (x as f32, y as f32), None);
                        self.counts += counts;
                        self.asked.finer.extend(used.iter().map(|(key, _)| key.clone()));
                        self.asked.used.append(&mut used);
                        let entry = self.kinds.entry(name).or_default();
                        entry.0 += 1;
                        let image = slot_image(width, height);
                        Plan::patch(encoding, effect, image.clone(), t.inverse() * Affine::translate((left as f64, top as f64)));
                        plan.skia.push((image, page, x, y));
                        continue;
                    }
                    self.fell_back += width as i64 * height as i64;
                    #[cfg(test)]
                    SKIA_DREW.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let entry = self.kinds.entry(name).or_default();
                    entry.0 += 1;
                    entry.1 += width as i64 * height as i64;
                    let (tree, images, kit) = (self.tree, self.images, self.kit.ok_or("no Kit")?);
                    // How far into all of it that shows
                    let within = |from: i32, whole: f64| (from - whole.floor() as i32) % ASIDE;
                    let (over, down) = (within(left, whole.x0), within(top, whole.y0));
                    let mut aside = match *name == PERSPECTIVE {
                        true => Some(self.aside(over + width, down + height).ok_or("no surface aside")?),
                        false => None,
                    };
                    let canvas = aside.as_mut().unwrap_or(&mut self.pages[page]).canvas();
                    canvas.save();
                    if *name == PERSPECTIVE {
                        canvas.clip_rect(Rect::from_xywh(over as f32, down as f32, width as f32, height as f32), None, false);
                        canvas.concat(&to_matrix(Affine::translate(((over - left) as f64, (down - top) as f64)) * t));
                    } else {
                        canvas.clip_rect(Rect::from_xywh(x as f32, y as f32, width as f32, height as f32), None, false);
                        canvas.translate(((x - left) as f32, (y - top) as f32));
                        canvas.concat(&to_matrix(t));
                    }
                    canvas.concat(m);
                    let at = std::time::Instant::now();
                    let mut drawer = Drawer::new(tree, images, kit, canvas, 1.0);
                    drawer.page = plan.page;
                    if let Some(cast) = cast {
                        drawer.casting(Some(*cast));
                    }
                    draw(&mut drawer);
                    self.skia_took += at.elapsed();
                    if let Some(entry) = self.kinds.get_mut(name) {
                        entry.2 += at.elapsed().as_micros() as u32;
                    }
                    let counts = drawer.counts;
                    let mut asked = Asked {
                        missing: named(&mut drawer.missing_images),
                        sharper: named(&mut drawer.sharper_images),
                        used: named(&mut drawer.used_images),
                        ..Default::default()
                    };
                    drop(drawer);
                    canvas.restore();
                    let aside = aside.map(|mut aside| aside.image_snapshot_with_bounds(IRect::from_xywh(over, down, width, height)).ok_or("nothing drawn aside")).transpose()?;
                    if let Some(image) = &aside {
                        self.pages[page].canvas().draw_image(image, (x as f32, y as f32), None);
                    }
                    let again = |key: &PieceKey| self.vello.as_deref_mut().is_some_and(|vello| vello.drawn_again(key));
                    if let Some(key) = key.filter(|_| asked.missing.is_empty() && asked.sharper.is_empty()).filter(again) {
                        let image = aside.or_else(|| self.pages[page].image_snapshot_with_bounds(IRect::from_xywh(x, y, width, height)));
                        if let (Some(image), Some(vello)) = (image, self.vello.as_deref_mut()) {
                            let images = asked.used.iter().filter_map(|(key, _)| self.images.get(&**key).map(|img| (key.clone(), img.id()))).collect();
                            vello.keep_piece(key, Piece { image, counts, used: asked.used.clone(), images, view: views });
                        }
                    }
                    self.counts += counts;
                    self.asked.anywhere.extend(asked.missing.iter().chain(&asked.sharper).map(|(key, _)| key.clone()));
                    self.asked.missing.append(&mut asked.missing);
                    self.asked.sharper.append(&mut asked.sharper);
                    // Skia samples between mipmap levels
                    self.asked.finer.extend(asked.used.iter().map(|(key, _)| key.clone()));
                    self.asked.used.append(&mut asked.used);
                    let image = slot_image(width, height);
                    Plan::patch(encoding, effect, image.clone(), t.inverse() * Affine::translate((left as f64, top as f64)));
                    plan.skia.push((image, page, x, y));
                }
            }
        }
        Ok(())
    }
}

/// How much wider than it shows an image is asked for: as wide as the
/// mipmap level Figma's sampling draws from (see `Encoder::image`)
pub const ASKED: f64 = 1.42;

/// Texels past what a view shows of an image it puts in Vello's atlas,
/// for sampling at its edge to take as the whole image would
const CROP_TEXELS: f64 = 4.0;

/// Texels the parts of images put in Vello's atlas are snapped to
const CROP_GRID: f64 = 64.0;

/// Part of an image past which it's put in Vello's atlas whole
pub const CROP_WORTH: f64 = 0.75;

/// What stands for an image that's on the GPU
fn picture_data(width: u32, height: u32) -> ImageData {
    ImageData { data: peniko::Blob::new(Arc::new([0u8; 0])), format: peniko::ImageFormat::Rgba8, alpha_type: peniko::ImageAlphaType::AlphaPremultiplied, width, height }
}

/// Skia's texture `resource` with `levels`, for Vello to copy. Always in the
/// copy source state when Vello's GPU work starts, see `ready`
fn wrap_picture(device: &wgpu::Device, resource: ID3D12Resource, (width, height): (u32, u32), levels: u32) -> wgpu::Texture {
    let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let hal = unsafe { <Dx12 as wgpu::hal::Api>::Device::texture_from_raw(resource, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureDimension::D2, size, levels, 1) };
    let desc = wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    };
    unsafe { device.create_texture_from_hal::<Dx12>(hal, &desc, wgpu::TextureUses::COPY_SRC) }
}

/// Lets go of `texture` on a thread of its own, one after another, as this may
/// be all that's left of a photo by now, and the driver takes up to a
/// millisecond to free one, dozens at a time as photos past their room go. As
/// long again passes before the next, for others the driver has wait meanwhile,
/// but for a view that's still, whose sharper photos wait for it.
/// `bytes` are gone with it, see `leaving`
fn let_go_aside(texture: wgpu::Texture, bytes: usize) {
    fn let_go((texture, bytes): (wgpu::Texture, usize)) {
        let began = std::time::Instant::now();
        drop(texture);
        LEAVING.fetch_sub(bytes, std::sync::atomic::Ordering::Relaxed);
        if SPARINGLY.load(std::sync::atomic::Ordering::Relaxed) {
            std::thread::sleep(began.elapsed().min(std::time::Duration::from_millis(5)));
        }
        #[cfg(test)]
        LET_GO_ASIDE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    static GONE: std::sync::OnceLock<Option<std::sync::mpsc::Sender<(wgpu::Texture, usize)>>> = std::sync::OnceLock::new();
    let gone = GONE.get_or_init(|| {
        let (gone, textures) = std::sync::mpsc::channel::<(wgpu::Texture, usize)>();
        std::thread::Builder::new().name("ligma textures".into()).spawn(move || textures.into_iter().for_each(let_go)).ok().map(|_| gone)
    });
    if let Some(gone) = gone {
        LEAVING.fetch_add(bytes, std::sync::atomic::Ordering::Relaxed);
        if gone.send((texture, bytes)).is_err() {
            LEAVING.fetch_sub(bytes, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

static SPARINGLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether photos are freed with time between them, see `let_go_aside`
pub fn free_sparingly(sparingly: bool) {
    SPARINGLY.store(sparingly, std::sync::atomic::Ordering::Relaxed);
}

static LEAVING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Bytes of photos let go of that are yet to be freed
pub fn leaving() -> usize {
    LEAVING.load(std::sync::atomic::Ordering::Relaxed)
}

/// In tests, how many were
#[cfg(test)]
pub static LET_GO_ASIDE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Views a part of an image no view's drawn is kept for, see `Vello::part`
const PART_VIEWS: u64 = 4;

/// Times bigger than a view needs a part of an image kept may be for the
/// view to take it, rather than a new part copied
const PART_SLACK: u64 = 4;

/// Pixels a texture drawn to may grow to for holding the last shape asked for
/// as well as this one: four tiles across and two down
const TARGET_GROWN: i64 = 2048 * 1024;

/// An image Skia drew in memory, as its texels
struct Texels(skia_safe::Image);

impl AsRef<[u8]> for Texels {
    fn as_ref(&self) -> &[u8] {
        let Some(pixels) = self.0.peek_pixels() else { return &[] };
        let bytes = pixels.row_bytes() * pixels.height().max(0) as usize;
        // The image's own, which nothing writes to, as long as it's there
        unsafe { std::slice::from_raw_parts(pixels.addr().cast::<u8>(), bytes) }
    }
}

/// Textures made that Skia and Vello share, and what Skia drew for Vello
#[cfg(test)]
pub static SHARED_MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
pub static SKIA_DREW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Views a pattern's tile is kept as Vello's after the last that drew it
const PATTERN_VIEWS: u64 = 60;

/// Part of a picture in Vello's atlas, see `Vello::part`
struct Part {
    data: ImageData,
    /// Its texels, left, top, width and height
    rect: [u32; 4],
    /// The whole picture's, so a new one makes new parts
    whole: u64,
    /// The last view that drew it
    view: u64,
}

/// An image fill as Vello draws it, or not
enum Picture {
    /// Its brush, placed from 0 to 1 across the image, with the level
    /// encoded for now, and the image's key and how wide it's shown, in
    /// device pixels (see `Kind::Image`)
    Drawn(ImageBrush, Affine, Name, f32),
    /// Nothing, as there's no image yet or it has no layout
    Nothing,
    /// As Skia draws it
    Skia,
}

/// `paint`'s gradient as Vello's, and how it's placed, where Vello draws it
/// as Skia does
fn gradient(paint: &rt::Paint, kind: PaintType, size: [f32; 2]) -> Option<(peniko::Brush, Option<Affine>)> {
    let (w, h) = (size[0].max(1e-3), size[1].max(1e-3));
    let t = rt::to_matrix(&paint.transform.unwrap_or(rt::IDENTITY));
    // Where Skia has no shader for it, it draws nothing
    let nothing = Some((peniko::Brush::Solid(AlphaColor::<Srgb>::TRANSPARENT), None));
    let (Some(inverse), Some(ramp)) = (t.invert(), paint.gradient.as_ref()) else { return nothing };
    if ramp.stops.is_empty() {
        return nothing;
    }
    let mut local = Matrix::scale((w, h));
    local.pre_concat(&inverse);
    let opacity = paint.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
    // Each stop no earlier than the one before, as Skia takes them
    let mut last = 0.0f32;
    let stops: Vec<ColorStop> = ramp
        .stops
        .iter()
        .map(|stop| {
            last = stop.position.clamp(0.0, 1.0).max(last);
            ColorStop { offset: last, color: DynamicColor::from_alpha_color(color(draw::color(tree::rgba(stop.color), opacity))) }
        })
        .collect();
    let extend = if ramp.kind == Some(rt::GradientType::Wrap) { Extend::Repeat } else { Extend::Pad };
    let mut gradient = match kind {
        PaintType::GradientLinear => peniko::Gradient::new_linear((0.0, 0.5), (1.0, 0.5)),
        PaintType::GradientAngular => peniko::Gradient::new_sweep((0.5, 0.5), 0.0, std::f32::consts::TAU),
        _ => peniko::Gradient::new_radial((0.5, 0.5), 0.5),
    }
    .with_extend(extend)
    .with_stops(stops.as_slice());
    gradient.interpolation_alpha_space = peniko::InterpolationAlphaSpace::Unpremultiplied;
    (gradient.interpolation_cs, gradient.hue_direction) = interpolation(paint);
    Some((peniko::Brush::Gradient(gradient), Some(affine(&local))))
}

/// Which mipmap level of `img`, kept `texels` to a pixel, is drawn: with 2 to
/// 4 a pixel, or where it `casts` a silhouette, none smaller than `casting` has
/// it asked for
fn level_of(img: &Img, texels: f32, casts: bool) -> u32 {
    if texels <= 4.0 || always_whole(img.original) {
        return 0;
    }
    let level = (texels / 2.0).log2().floor().clamp(0.0, 12.0) as u32;
    if !casts {
        return level;
    }
    let kept = img.image.width().max(img.image.height()) as u32;
    let figmas = (kept / smallest(img.original).max(1)).max(1).ilog2();
    level.min(figmas.max((texels / CASTING_TEXELS as f32).max(1.0).log2() as u32))
}

/// A gradient fill's silhouette in `cast`: solid where any of it shows, clear
/// where none does, and in between as much as Figma's noise, up to a step of
/// 8 bits either way, has its pixels there where it's all but clear. `lit`, as
/// a luminance mask is, it's the darker the less that shows
fn cast_gradient(paint: &rt::Paint, kind: PaintType, size: [f32; 2], cast: Color4f, lit: bool) -> Option<(peniko::Brush, Option<Affine>)> {
    let (peniko::Brush::Gradient(mut ramp), at) = gradient(paint, kind, size)? else { return None };
    // How much shows is linear between these, in steps of 8 bits. A luminance
    // mask shows by its alpha squared and how light it is, from half a step
    let shown: &[(f32, f32)] = if lit { &[(0.5_f32, 0.0), (0.5, 1.0)] } else { &[(0.5, 0.5), (1.5, 1.0)] };
    let levels: Vec<(f32, f32)> = shown.iter().map(|&(step, shows)| (if lit { (step / 255.0).sqrt() } else { step / 255.0 }, shows)).collect();
    let showing = |a: f32| {
        let [low, high] = [levels[0], levels[1]];
        match a {
            a if a >= high.0 => high.1,
            a if a <= low.0 => low.1,
            a => low.1 + (high.1 - low.1) * (a - low.0) / (high.0 - low.0),
        }
    };
    let shows = |color: DynamicColor| {
        let [r, g, b, a] = color.to_alpha_color::<Srgb>().components;
        if lit { a * (0.299 * r * r + 0.587 * g * g + 0.114 * b * b).powf(0.25) } else { a }
    };
    let mut alpha: Vec<(f32, f32)> = Vec::with_capacity(ramp.stops.len());
    for (i, stop) in ramp.stops.iter().enumerate() {
        // How light it is isn't straight between two stops, as its alpha is
        if let Some(before) = ramp.stops[..i].last().filter(|before| lit && stop.offset > before.offset) {
            let mixed = before.color.interpolate_unpremultiplied(stop.color, ramp.interpolation_cs, ramp.hue_direction);
            alpha.extend((1..16).map(|part| part as f32 / 16.0).map(|t| (before.offset + (stop.offset - before.offset) * t, shows(mixed.eval(t)))));
        }
        alpha.push((stop.offset, shows(stop.color)));
    }
    let mut stops: Vec<ColorStop> = Vec::with_capacity(ramp.stops.len() * 4);
    let mut put = |offset: f32, shows: f32| {
        let stop = ColorStop { offset, color: DynamicColor::from_alpha_color(color(Color4f::new(cast.r, cast.g, cast.b, cast.a * shows))) };
        match stops.as_mut_slice() {
            // As long as it stays the same, its ends are enough
            [.., before, last] if before.color.components == stop.color.components && last.color.components == stop.color.components => *last = stop,
            _ => stops.push(stop),
        }
    };
    // Past its ends it's as it is there, where what's clear has no noise
    let end = |a: f32| if a <= 0.0 { 0.0 } else { showing(a) };
    let (first, last) = (*alpha.first()?, *alpha.last()?);
    put(first.0, end(first.1));
    for pair in alpha.windows(2) {
        let [(before, was), (offset, a)] = [pair[0], pair[1]];
        if was <= 0.0 && a <= 0.0 {
            put(before, 0.0);
            put(offset, 0.0);
            continue;
        }
        put(before, showing(was));
        // Alpha's mixed as it is in every color space
        let mut crossed: Vec<(f32, f32)> = levels.iter().filter(|(level, _)| (was < *level) != (a < *level)).map(|&(level, shows)| (before + (offset - before) * ((level - was) / (a - was)).clamp(0.0, 1.0), shows)).collect();
        if a < was {
            crossed.reverse();
        }
        for (at, shows) in crossed {
            put(at, shows);
        }
        put(offset, showing(a));
    }
    put(last.0, end(last.1));
    // At its very end it's taken to be as the first stop there
    if let Some((_, before)) = stops.split_last_mut() {
        before.iter_mut().for_each(|stop| stop.offset = stop.offset.min(0.998));
    }
    ramp.stops = stops.as_slice().into();
    ramp.interpolation_cs = peniko::color::ColorSpaceTag::Srgb;
    Some((peniko::Brush::Gradient(ramp), at))
}

/// The color space a gradient mixes its colors in, as tree.rs's
/// `interpolation` gives Skia
fn interpolation(paint: &rt::Paint) -> (peniko::color::ColorSpaceTag, peniko::color::HueDirection) {
    use peniko::color::{ColorSpaceTag, HueDirection};
    let space = match paint.interpolation_color_space {
        Some(rt::InterpolationColorSpace::Oklab) => ColorSpaceTag::Oklab,
        Some(rt::InterpolationColorSpace::Oklch) => ColorSpaceTag::Oklch,
        Some(rt::InterpolationColorSpace::Hsl) => ColorSpaceTag::Hsl,
        Some(rt::InterpolationColorSpace::SrgbLinear) => ColorSpaceTag::LinearSrgb,
        _ => return (ColorSpaceTag::Srgb, HueDirection::Shorter),
    };
    let hue = match paint.interpolation_hue_method {
        Some(rt::InterpolationHueMethod::Longer) => HueDirection::Longer,
        Some(rt::InterpolationHueMethod::Increasing) => HueDirection::Increasing,
        Some(rt::InterpolationHueMethod::Decreasing) => HueDirection::Decreasing,
        _ => HueDirection::Shorter,
    };
    (space, hue)
}

/// The frame a blur through `m` is blurred in: what turns it to `m`'s
/// space, along whose axes a blur round in the node's own space is
/// stretched, and by how much each way. Its axes are the node's where `m`
/// only scales and turns, so its box is square to them, which the last
/// says
fn blur_frame(m: &Matrix) -> (Affine, f32, f32, bool) {
    let (a, b, c, d) = (m.scale_x() as f64, m.skew_y() as f64, m.skew_x() as f64, m.scale_y() as f64);
    let size = (a * a + b * b + c * c + d * d).max(1e-24);
    let angle = if b.abs() < 1e-9 && c.abs() < 1e-9 {
        0.0
    } else if (a * b + c * d).abs() < 1e-6 * size && (a * a + c * c - b * b - d * d).abs() < 1e-6 * size {
        b.atan2(a)
    } else {
        // Where it stretches most and least, square to each other
        0.5 * (2.0 * (a * b + c * d)).atan2(a * a + c * c - b * b - d * d)
    };
    let (sin, cos) = angle.sin_cos();
    let row = [(cos * a + sin * b, cos * c + sin * d), (cos * b - sin * a, cos * d - sin * c)];
    let square = (row[0].1.abs() + row[1].0.abs()).min(row[0].0.abs() + row[1].1.abs()) < 1e-4 * size.sqrt();
    let turn = if angle == 0.0 { Affine::IDENTITY } else { Affine::rotate(angle) };
    (turn, row[0].0.hypot(row[0].1) as f32, row[1].0.hypot(row[1].1) as f32, square)
}

fn op_name(op: Op) -> &'static str {
    match op {
        Op::Blur => "blur",
        Op::HardMaskWithColor => "silhouette",
        Op::Noise => "noise",
        Op::Grain => "grain",
        _ => "effect",
    }
}

fn paint_name(kind: PaintType) -> &'static str {
    match kind {
        PaintType::Image => "image",
        PaintType::Pattern => "pattern",
        PaintType::CustomEffect => "shader fill",
        PaintType::GradientAngular => "angular",
        PaintType::GradientDiamond => "diamond",
        PaintType::GradientLinear | PaintType::GradientRadial => "gradient space",
        _ => "other paint",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::Shape as _;

    /// A color halfway between two levels is the lower, see-through too
    #[test]
    fn colors_between_levels_are_the_lower() {
        let packed = |r, a| super::packed(draw::solid_color(draw::Rgba { r, g: 0.0, b: 0.0, a }, 1.0)).to_le_bytes();
        let halves = [0.1, 0.3, 0.5, 0.7, 0.9];
        assert_eq!(halves.map(|half| packed(half, 1.0)[0]), [25, 76, 127, 178, 229]);
        assert_eq!(halves.map(|half| packed(0.0, half)[3]), [25, 76, 127, 178, 229]);
        assert_eq!(packed(0.5, 0.2), [25, 0, 0, 51]);
        for level in 0..=255u8 {
            assert_eq!(packed(level as f32 / 255.0, 1.0)[0], level);
            // As see-through as it is, white's as light
            assert_eq!(packed(1.0, level as f32 / 255.0), [level, 0, 0, level]);
        }
    }

    /// The atlas a render's images go in is little bigger than they are, in
    /// whichever order they come and whatever renders before it drew. It's
    /// not made again for each render as they take turns
    #[test]
    fn atlas_fits_its_images() {
        let mut resolver = vello::low_level::vello_encoding::Resolver::new();
        let mut seed = 7u64;
        let mut random = |most: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % most
        };
        let mut scene = |count: usize, most: u64| {
            let mut scene = vello::Scene::new();
            let mut pixels = 0;
            for _ in 0..count {
                let (width, height) = ((40 + random(most)) as u32, (40 + random(most)) as u32);
                pixels += u64::from(width * height);
                let data = ImageData { data: peniko::Blob::new(Arc::new([0u8; 0])), format: peniko::ImageFormat::Rgba8, alpha_type: peniko::ImageAlphaType::AlphaPremultiplied, width, height };
                scene.draw_image(&data, Affine::IDENTITY);
            }
            (scene, pixels)
        };
        let scenes = [scene(60, 900), scene(12, 1500), scene(200, 300), scene(5, 2000)];
        let (mut packed, mut sizes) = (Vec::new(), Vec::new());
        for round in 0..3 {
            for (index, (scene, pixels)) in scenes.iter().enumerate() {
                let (_, _, images) = resolver.resolve(scene.encoding(), &mut packed);
                let area = u64::from(images.width * images.height);
                println!("atlas {}x{} for {} Kpx of images", images.width, images.height, pixels >> 10);
                assert!(area >= *pixels, "images are left out");
                if round == 0 && index == 0 {
                    assert!(area * 10 <= pixels * 16, "an atlas of {area} pixels for {pixels} of images");
                }
                sizes.push((images.width, images.height));
            }
        }
        assert!(sizes[4..].windows(2).all(|two| two[0] == two[1]), "the atlas is made again as renders take turns: {sizes:?}");
    }

    /// The atlas isn't made again for each few images a view gets as it fills in
    #[test]
    fn atlas_has_room_to_grow() {
        let mut resolver = vello::low_level::vello_encoding::Resolver::new();
        let mut scene = vello::Scene::new();
        let mut packed = Vec::new();
        let sizes: Vec<(u32, u32)> = (0..96)
            .map(|index| {
                let (width, height) = (200 + index * 37 % 300, 200 + index * 53 % 300);
                let data = ImageData { data: peniko::Blob::new(Arc::new([0u8; 0])), format: peniko::ImageFormat::Rgba8, alpha_type: peniko::ImageAlphaType::AlphaPremultiplied, width, height };
                scene.draw_image(&data, Affine::IDENTITY);
                let (_, _, images) = resolver.resolve(scene.encoding(), &mut packed);
                (images.width, images.height)
            })
            .collect();
        let made = sizes.windows(2).filter(|two| two[0] != two[1]).count();
        println!("atlas made {made} times");
        assert!(made <= 10, "the atlas is made {made} times as 96 images come: {sizes:?}");
    }

    /// Letters far under a pixel, thinner than what's simplified is off by,
    /// keep their ink and their holes, and are fewer lines than they had
    /// parts where they're specks
    #[test]
    fn specks_keep_their_ink() {
        use kurbo::Shape;
        let mut page = BezPath::new();
        for index in 0..80 {
            let at = (40.0 * (index % 10) as f64, 40.0 * (index / 10) as f64);
            page.extend(kurbo::Circle::new(at, 8.0).path_elements(0.01));
            page.extend(kurbo::Circle::new(at, 6.0).to_path(0.01).reverse_subpaths());
        }
        for scale in [0.005, 0.02, 0.028, 0.05, 0.1] {
            let (made, had) = simplified(page.elements(), Affine::scale(scale), KEPT_TOLERANCE, SIMPLIFY_MOST, false).unwrap();
            let (ink, whole) = (made.area() / scale / scale, page.area());
            assert!((ink / whole - 1.0).abs() < 0.12, "at {scale} it has {ink:.0} of {whole:.0}");
            assert!(scale > 0.03 || made.len() < had, "at {scale} {} lines of {had}", made.len());
        }
    }

    /// Slivers drawn stretched, far thinner than they'd be were they stretched
    /// as much both ways, keep their ink
    #[test]
    fn slivers_drawn_stretched_keep_their_ink() {
        use kurbo::Shape;
        let mut page = BezPath::new();
        for index in 0..40 {
            page.extend(kurbo::Ellipse::new((30.0, 25.0 * index as f64), (30.0, 10.0), 0.0).path_elements(0.01));
        }
        for by in [0.05, 0.02, 0.01] {
            let (made, _) = simplified(page.elements(), Affine::scale_non_uniform(1.0, by), KEPT_TOLERANCE, SIMPLIFY_MOST, false).unwrap();
            let (ink, whole) = (made.area() / by, page.area());
            assert!((ink / whole - 1.0).abs() < 0.2, "at {by} it has {ink:.0} of {whole:.0}");
        }
    }

    /// Specks kept as boxes cover the cells their four sides would, whichever
    /// way the shape's turned, and take less than those would
    #[test]
    fn specks_as_boxes_cover_what_their_sides_do() {
        let mut page = BezPath::new();
        for index in 0..400 {
            let at = (((index * 37) % 101) as f64, ((index * 53) % 97) as f64);
            let speck = kurbo::Ellipse::new(at, (2.0 + (index % 5) as f64, 1.0 + (index % 3) as f64), 0.0).to_path(0.01);
            page.extend(if index % 4 == 0 { speck.reverse_subpaths() } else { speck });
        }
        for turned in [Affine::IDENTITY, Affine::FLIP_Y, Affine::rotate(std::f64::consts::FRAC_PI_2), Affine::new([0.0, 1.0, 1.0, 0.0, 0.0, 0.0]), Affine::rotate(0.3)] {
            let (made, _) = simplified(page.elements(), Affine::scale(0.03) * turned, KEPT_TOLERANCE, SIMPLIFY_MOST, false).unwrap();
            let ink = made.area();
            assert!((ink.abs() / (page.area().abs() * 0.0009) - 1.0).abs() < 1e-3, "{turned:?} has {ink} of {}", page.area() * 0.0009);
            assert_eq!(made.elements(kurbo::Vec2::ZERO).count(), made.len());
            for by in [kurbo::Vec2::ZERO, kurbo::Vec2::new(311.37, -42.61)] {
                let (sides, (contours, boxes)) = (made.path(by), made.apart(by));
                let mut folded = Vec::new();
                made.elements(by).for_each(|element| folded.push(element));
                assert_eq!(folded, sides.elements());
                for style in [Fill::NonZero, Fill::EvenOdd] {
                    let of_sides = runs(sides.elements().iter().copied(), &[], Spot::NONE, made.bounds + by, style, 8.0, usize::MAX).unwrap();
                    let of_boxes = runs(contours.clone(), boxes, contours.place, made.bounds + by, style, 8.0, usize::MAX).unwrap();
                    assert!(of_boxes.elements().len() > 50);
                    assert_eq!(of_boxes.elements(), of_sides.elements(), "{turned:?} moved {by:?}");
                }
            }
        }
    }

    /// What covers some of a grid's cells, whichever they are, is outlined
    /// once around, corners that touch and holes too
    #[test]
    fn covered_cells_are_outlined_once() {
        let mut seed = 7u64;
        let mut random = |most: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % most
        };
        for round in 0..400 {
            let (columns, rows, some) = (1 + random(12) as usize, 1 + random(12) as usize, 1 + random(9));
            let covered: Vec<Vec<bool>> = (0..rows).map(|_| (0..columns).map(|_| random(10) < some).collect()).collect();
            // As boxes, some over others, from a corner that isn't at a cell
            let mut lines = BezPath::new();
            let corner = |x: usize, y: usize| (3.25 + x as f64 / 4.0, -7.5 + y as f64 / 4.0);
            let cell = |lines: &mut BezPath, x: usize, y: usize| {
                lines.move_to(corner(x, y));
                lines.line_to(corner(x + 1, y));
                lines.line_to(corner(x + 1, y + 1));
                lines.line_to(corner(x, y + 1));
                lines.close_path();
            };
            for y in 0..rows {
                for x in (0..columns).filter(|&x| covered[y][x]) {
                    cell(&mut lines, x, y);
                    if random(4) == 0 {
                        cell(&mut lines, x, y);
                    }
                }
            }
            if lines.elements().is_empty() {
                continue;
            }
            // How many boxes they're of, rows alike merged
            let starts = |y: usize| (0..columns).filter(|&x| covered[y][x] && (x == 0 || !covered[y][x - 1])).count();
            let boxes: usize = (0..rows).filter(|&y| y == 0 || covered[y] != covered[y - 1]).map(starts).sum();
            let made = |most| runs(lines.elements().iter().copied(), &[], Spot::NONE, lines.bounding_box(), Fill::NonZero, 4.0, most);
            assert!(made(boxes).is_none(), "{round}: not worth it at {boxes} boxes");
            let outline = made(boxes + 1).unwrap();
            assert!(outline.elements().len() <= boxes * 5, "{round}: {} parts for {boxes} boxes", outline.elements().len());
            for y in 0..rows {
                for x in 0..columns {
                    let at = kurbo::Point::new(3.25 + (x as f64 + 0.5) / 4.0, -7.5 + (y as f64 + 0.5) / 4.0);
                    assert_eq!(outline.winding(at).abs(), covered[y][x] as i32, "{round}: at {x},{y} of {covered:?}");
                }
            }
        }
    }

    #[test]
    fn outlines_have_the_parts_vello_copies_had() {
        let mut builder = skia_safe::PathBuilder::new();
        builder.move_to((0.1, 0.2)).line_to((10.3, 0.7)).quad_to((12.0, 5.0), (8.25, 9.5)).cubic_to((6.0, 12.0), (1.0, 11.0), (0.33, 7.77)).close();
        builder.move_to((20.0, 20.0)).conic_to((30.0, 20.0), (30.0, 30.0), 0.7071).line_to((25.0, 31.0));
        builder.add_oval(Rect::from_xywh(-3.3, 4.4, 17.1, 9.9), None, None);
        builder.add_rrect(skia_safe::RRect::new_rect_xy(Rect::from_xywh(40.0, -2.0, 33.3, 21.7), 4.5, 3.25), None, None);
        let path = builder.detach();
        let (outline, bez) = (Outline::of(rt::Outline::new(path.clone())), bez(&path));
        assert_eq!(outline.path_elements(0.1).collect::<Vec<_>>(), bez.elements());
        assert_eq!(outline.len(), bez.elements().len());
        assert_eq!(outline.bounding_box(), bez.bounding_box());
        assert_eq!(outline.area(), bez.area());
        assert_eq!(outline.winding((5.0, 5.0).into()), bez.winding((5.0, 5.0).into()));
        let empty = Outline::of(rt::Outline::default());
        assert_eq!(empty.path_elements(0.1).count(), 0);
        assert_eq!(empty.bounding_box(), BezPath::new().bounding_box());
    }

    /// Clips and layers are encoded from Skia's paths where they are, as
    /// copied first, twice over for what's clipped outside of, they were a
    /// third of all that was allocated as the view moved
    #[test]
    fn clips_arent_copied() {
        let mut builder = skia_safe::PathBuilder::new();
        builder.move_to((0.0, 0.0));
        for at in 0..5000 {
            builder.line_to((at as f32, (at % 7) as f32)).cubic_to((1.0, 2.0), (3.0, at as f32), (at as f32, 9.0));
        }
        let path = builder.close().detach();
        let (tree, images, paths) = (Tree::new(super::super::rt::Schema::current()), HashMap::default(), Paths::default());
        let mut encoder = Encoder::worker(&tree, &images, &paths, true, 4000, 4000);
        let device = IRect::from_wh(4000, 4000);
        let made = [0, 1].map(|_| {
            encoder.scene.reset();
            let before = super::super::render::made();
            encoder.clip(path.clone());
            assert!(encoder.clip_outside(&path, device));
            assert!(encoder.push_shaped(BlendMode::default(), path.clone()));
            push_clip(&mut encoder.scene, &path, Affine::IDENTITY);
            (0..3).for_each(|_| encoder.pop());
            super::super::render::made() - before
        });
        assert!(made[0] > 0, "nothing was counted");
        assert_eq!(made[1], 0, "allocations to clip to a path in a scene with room for it");
    }

    #[test]
    fn kept_lines_are_as_they_were_made() {
        let mut path = BezPath::new();
        for contour in 0..3 {
            path.move_to((contour as f64, 0.125));
            for step in 1..4 + contour {
                path.line_to((step as f64 / 4.0, contour as f64 * 0.75));
            }
            path.close_path();
        }
        let lines = Lines::of(&path);
        assert_eq!(lines.len(), path.elements().len());
        assert_eq!(lines.bounding_box(), path.bounding_box());
        let points = |path: &BezPath| {
            let mut points = Vec::new();
            path.elements().iter().for_each(|element| element_points(element, |point| points.push(point)));
            points
        };
        for by in [kurbo::Vec2::ZERO, kurbo::Vec2::new(0.3, -7.1)] {
            let (kept, made) = (lines.path(by), Affine::translate(by) * path.clone());
            assert!(kept.elements().iter().zip(made.elements()).all(|(a, b)| std::mem::discriminant(a) == std::mem::discriminant(b)));
            let off = points(&kept).iter().zip(points(&made)).map(|(a, b)| a.distance(b)).fold(0.0, f64::max);
            assert!(off <= path.bounding_box().size().max_side() / STEPS, "off by {off}");
        }
        assert_eq!(Lines::of(&BezPath::new()).elements(kurbo::Vec2::ZERO).count(), 0);
    }

    #[test]
    fn zooms_left_behind_are_let_go() {
        let path = Arc::new(rt::Path::default());
        let mut shape = BezPath::new();
        shape.move_to((0.0, 0.0));
        for step in 0..64 {
            shape.quad_to((step as f64, 40.0), (step as f64 + 0.5, (step % 7) as f64));
        }
        shape.close_path();
        let at = |zoom: f64| simple(&path, shape.elements(), Affine::scale(zoom), 0.1, false);
        let kept = || SIMPLE.iter().map(|shard| shard.lock().unwrap().keys().filter(|key| key.0 == Arc::as_ptr(&path) as usize).count()).sum::<usize>();
        for step in 0..200 {
            at(1.0 + step as f64 * 0.01);
        }
        assert_eq!(kept(), 200);
        // Drawn at one of them for a while
        for _ in 0..=SIMPLE_KEPT {
            at(1.5);
            prune_simple();
        }
        assert_eq!(kept(), 1);
    }
}
