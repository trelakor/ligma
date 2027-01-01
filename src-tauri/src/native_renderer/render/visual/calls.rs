//! What the renderer asks of D3D12's driver as the view moves, counted by
//! wrapping the functions in its tables, which only tests do. Counts don't
//! vary with what else runs, as times do. `calls` only says: `LIGMA_VISUAL_OWN`
//! as in `speed::waits`, or the public scene in `LIGMA_VISUAL_SPEED`, run with
//! `calls::calls --exact --ignored --nocapture`

use crate::native_renderer::fast::HashMap;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{Interface, GUID, HRESULT};
use windows::Win32::Graphics::Direct3D::{ID3DDestructionNotifier, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;

use super::super::super::present::SHOWN;
use super::super::super::shader_cache::replace;
use super::stage::Till;
use super::{open, Look, Set, BARE};

#[link(name = "kernel32")]
extern "system" {
    fn RtlCaptureStackBackTrace(skip: u32, count: u32, frames: *mut usize, hash: *mut u32) -> u16;
}

/// How a call counts
#[derive(Clone, Copy, PartialEq)]
enum As {
    /// With who made it
    Asked,
    /// Only how often
    Often,
    /// Something for the GPU to do, recorded in a list
    Work,
}

macro_rules! calls {
    ($($table:ident { $($as:ident $name:ident),* $(,)? })*) => {
        /// Each function counted: its name, where in its table it is, and how
        /// it counts
        const CALLS: &[(&str, &str, usize, As)] = &[$($((stringify!($table), stringify!($name), std::mem::offset_of!($table, $name) / 8, As::$as)),*),*];
    };
}

calls! {
    ID3D12Device_Vtbl {
        Asked CreateCommandQueue, Asked CreateCommandAllocator, Asked CreateCommandList, Asked CreateDescriptorHeap, Asked CreateCommittedResource,
        Asked CreateHeap, Asked CreatePlacedResource, Asked CreateFence, Asked CreateQueryHeap, Asked CreateGraphicsPipelineState,
        Asked CreateComputePipelineState, Asked CreateRootSignature, Asked CreateCommandSignature, Often CreateConstantBufferView,
        Often CreateShaderResourceView, Often CreateUnorderedAccessView, Often CreateRenderTargetView, Often CreateDepthStencilView,
        Often CopyDescriptors, Often CopyDescriptorsSimple, Often GetCopyableFootprints, Asked GetDeviceRemovedReason,
        Often GetResourceAllocationInfo, Asked CheckFeatureSupport,
    }
    ID3D12CommandQueue_Vtbl { Asked ExecuteCommandLists, Asked Signal, Asked Wait }
    ID3D12Fence_Vtbl { Asked GetCompletedValue, Asked SetEventOnCompletion }
    ID3D12CommandAllocator_Vtbl { Asked Reset }
    ID3D12GraphicsCommandList_Vtbl {
        Asked Close, Asked Reset, Often ResourceBarrier, Often SetDescriptorHeaps, Work DrawInstanced, Work DrawIndexedInstanced, Work Dispatch,
        Work CopyBufferRegion, Work CopyTextureRegion, Work CopyResource, Work ResolveSubresource, Work ClearRenderTargetView,
        Work ClearDepthStencilView, Work ClearUnorderedAccessViewUint, Work DiscardResource, Work ExecuteIndirect, Work ResolveQueryData,
    }
    ID3D12Resource_Vtbl { Asked Map, Often Unmap, Often GetGPUVirtualAddress }
    IDXGISwapChain3_Vtbl { Often GetCurrentBackBufferIndex }
    IDXGISwapChain_Vtbl { Asked Present, Asked GetBuffer }
    IDXGIAdapter3_Vtbl { Asked QueryVideoMemoryInfo }
}

const MOST: usize = 64;

static REAL: [AtomicUsize; MOST] = [const { AtomicUsize::new(0) }; MOST];
static COUNTING: AtomicBool = AtomicBool::new(false);
static IN_STEPS: AtomicBool = AtomicBool::new(false);

type Args = [usize; 10];

/// Any of them, whose arguments are all numbers or pointers. What's read past
/// those it has is the caller's own stack, and does nothing
unsafe extern "system" fn counted<const N: usize>(a: usize, b: usize, c: usize, d: usize, e: usize, f: usize, g: usize, h: usize, i: usize, j: usize) -> usize {
    let real: unsafe extern "system" fn(usize, usize, usize, usize, usize, usize, usize, usize, usize, usize) -> usize = std::mem::transmute(REAL[N].load(Ordering::Relaxed));
    if !COUNTING.load(Ordering::Relaxed) {
        let _span = (CALLS[N].3 == As::Asked && IN_STEPS.load(Ordering::Relaxed)).then(|| super::super::super::span::span(CALLS[N].1));
        return real(a, b, c, d, e, f, g, h, i, j);
    }
    before(N, &[a, b, c, d, e, f, g, h, i, j]);
    let began = Instant::now();
    let out = real(a, b, c, d, e, f, g, h, i, j);
    let took = began.elapsed();
    after(N, took);
    out
}

macro_rules! each {
    ($($n:literal)*) => { [$(counted::<$n> as *const c_void),*] };
}

fn wrappers() -> [*const c_void; MOST] {
    each!(0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63)
}

/// How often a thread made a call, and how long it was in it
#[derive(Clone, Copy, Default)]
struct Made {
    count: usize,
    took: Duration,
}

#[derive(Default)]
struct Found {
    calls: HashMap<(String, &'static str), Made>,
    /// By who made it
    by: HashMap<(String, &'static str, Vec<u64>), Made>,
}

/// What was recorded in each list since it was reset
static LISTS: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);
static FOUND: Mutex<Option<Found>> = Mutex::new(None);

thread_local! {
    static STACK: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn thread() -> String {
    std::thread::current().name().unwrap_or("unnamed").to_string()
}

unsafe fn before(n: usize, args: &Args) {
    let (table, name, _, how) = CALLS[n];
    let more = |name: &'static str, count: usize| {
        if let Some(found) = FOUND.lock().unwrap().as_mut() {
            found.calls.entry((thread(), name)).or_default().count += count;
        }
    };
    match (table, name) {
        ("ID3D12GraphicsCommandList_Vtbl", "Reset") => drop(LISTS.lock().unwrap().get_or_insert_default().insert(args[0], 0)),
        ("ID3D12GraphicsCommandList_Vtbl", "ResourceBarrier") => more("(barriers)", args[1] as u32 as usize),
        ("ID3D12CommandQueue_Vtbl", "ExecuteCommandLists") => {
            let lists = std::slice::from_raw_parts(args[2] as *const usize, args[1] as u32 as usize);
            let empty = LISTS.lock().unwrap().get_or_insert_default().iter().filter(|(list, work)| lists.contains(list) && **work == 0).count();
            more("(lists)", lists.len());
            more("(lists with nothing to do)", empty);
        }
        _ if how == As::Work => *LISTS.lock().unwrap().get_or_insert_default().entry(args[0]).or_default() += 1,
        _ => {}
    }
    if how == As::Asked {
        let mut frames = [0u64; 60];
        let depth = RtlCaptureStackBackTrace(2, frames.len() as u32, frames.as_mut_ptr().cast(), std::ptr::null_mut()) as usize;
        STACK.with(|stack| *stack.borrow_mut() = frames[..depth].to_vec());
    }
}

fn after(n: usize, took: Duration) {
    let (table, name, _, how) = CALLS[n];
    let name = match (table, name) {
        ("ID3D12GraphicsCommandList_Vtbl", "Reset") => "Reset list",
        ("ID3D12CommandAllocator_Vtbl", "Reset") => "Reset allocator",
        _ => name,
    };
    let mut found = FOUND.lock().unwrap();
    let Some(found) = found.as_mut() else { return };
    let add = |made: &mut Made| *made = Made { count: made.count + 1, took: made.took + took };
    add(found.calls.entry((thread(), name)).or_default());
    if how == As::Asked {
        add(found.by.entry((thread(), name, STACK.with(|stack| std::mem::take(&mut *stack.borrow_mut())))).or_default());
    }
}

/// Has those asked of the driver be steps of the passes they're in
pub fn in_steps() {
    wrap();
    IN_STEPS.store(true, Ordering::Relaxed);
}

/// Wraps them, once: all of a kind share a table
fn wrap() {
    static WRAPPED: std::sync::Once = std::sync::Once::new();
    WRAPPED.call_once(|| unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1().unwrap();
        let mut device: Option<ID3D12Device> = None;
        let adapter = factory.EnumAdapters1(0).unwrap();
        D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut device).unwrap();
        let device = device.unwrap();
        let queue: ID3D12CommandQueue = device.CreateCommandQueue(&Default::default()).unwrap();
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
        let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
        let desc = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: 256, Height: 1, DepthOrArraySize: 1, MipLevels: 1, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ..Default::default() };
        let mut buffer: Option<ID3D12Resource> = None;
        device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() }, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_GENERIC_READ, None, &mut buffer).unwrap();
        let chain = DXGI_SWAP_CHAIN_DESC1 { Width: 8, Height: 8, Format: DXGI_FORMAT_R8G8B8A8_UNORM, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, AlphaMode: DXGI_ALPHA_MODE_IGNORE, ..Default::default() };
        let chain: IDXGISwapChain3 = factory.CreateSwapChainForComposition(&queue, &chain, None).unwrap().cast().unwrap();
        let adapter: IDXGIAdapter3 = adapter.cast().unwrap();
        let tables = [
            ("ID3D12Device_Vtbl", device.as_raw()),
            ("ID3D12CommandQueue_Vtbl", queue.as_raw()),
            ("ID3D12Fence_Vtbl", fence.as_raw()),
            ("ID3D12CommandAllocator_Vtbl", allocator.as_raw()),
            ("ID3D12GraphicsCommandList_Vtbl", list.as_raw()),
            ("ID3D12Resource_Vtbl", buffer.as_ref().unwrap().as_raw()),
            ("IDXGISwapChain3_Vtbl", chain.as_raw()),
            ("IDXGISwapChain_Vtbl", chain.as_raw()),
            ("IDXGIAdapter3_Vtbl", adapter.as_raw()),
        ];
        assert!(CALLS.len() <= MOST);
        for (index, (table, _, slot, _)) in CALLS.iter().enumerate() {
            let object = tables.iter().find(|(name, _)| name == table).unwrap().1;
            let at = (*(object as *const *mut *const c_void)).add(*slot);
            REAL[index].store(at.read() as usize, Ordering::SeqCst);
            replace(at, wrappers()[index]).unwrap();
        }
        list.Close().unwrap();
    });
}

/// Bytes D3D12 was asked for that aren't let go of, and the most there were
static HELD: AtomicI64 = AtomicI64::new(0);
static MOST_HELD: AtomicI64 = AtomicI64::new(0);
/// What makes heaps, and what makes anything with memory of its own
static MAKES: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

unsafe extern "system" fn let_go(bytes: *mut c_void) {
    HELD.fetch_sub(bytes as i64, Ordering::SeqCst);
}

unsafe fn hold(out: *mut *mut c_void, bytes: u64) {
    let Some(made) = (!out.is_null()).then(|| windows::core::IUnknown::from_raw_borrowed(&*out)).flatten() else { return };
    if made.cast::<ID3DDestructionNotifier>().and_then(|made| made.RegisterDestructionCallback(Some(let_go), bytes as *const c_void)).is_ok() {
        MOST_HELD.fetch_max(HELD.fetch_add(bytes as i64, Ordering::SeqCst) + bytes as i64, Ordering::SeqCst);
    }
}

unsafe extern "system" fn heap(device: *mut c_void, desc: *const D3D12_HEAP_DESC, kind: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let real: unsafe extern "system" fn(*mut c_void, *const D3D12_HEAP_DESC, *const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(MAKES[0].load(Ordering::Relaxed));
    let made = real(device, desc, kind, out);
    if made.is_ok() {
        hold(out, (*desc).SizeInBytes);
    }
    made
}

#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn committed(device: *mut c_void, heap: *const c_void, flags: i32, desc: *const D3D12_RESOURCE_DESC, state: i32, clear: *const c_void, kind: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let real: unsafe extern "system" fn(*mut c_void, *const c_void, i32, *const D3D12_RESOURCE_DESC, i32, *const c_void, *const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(MAKES[1].load(Ordering::Relaxed));
    let made = real(device, heap, flags, desc, state, clear, kind, out);
    if let (true, Some(device)) = (made.is_ok(), ID3D12Device::from_raw_borrowed(&device)) {
        hold(out, device.GetResourceAllocationInfo(0, &[*desc]).SizeInBytes);
    }
    made
}

/// Most bytes D3D12 was asked for at once while `goes`, past those from
/// before. Of the renderer's own asking, so the same whatever else runs and
/// whatever the driver keeps
pub fn memory_asked(goes: impl FnOnce()) -> i64 {
    static HOOKED: std::sync::Once = std::sync::Once::new();
    HOOKED.call_once(|| unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1().unwrap();
        let mut device: Option<ID3D12Device> = None;
        D3D12CreateDevice(&factory.EnumAdapters1(0).unwrap(), D3D_FEATURE_LEVEL_11_0, &mut device).unwrap();
        let table = *(device.unwrap().as_raw() as *const *mut *const c_void);
        let slots = [std::mem::offset_of!(ID3D12Device_Vtbl, CreateHeap), std::mem::offset_of!(ID3D12Device_Vtbl, CreateCommittedResource)];
        for ((slot, with), real) in slots.into_iter().zip([heap as *const c_void, committed as *const c_void]).zip(&MAKES) {
            let at = table.add(slot / 8);
            real.store(at.read() as usize, Ordering::SeqCst);
            replace(at, with).unwrap();
        }
    });
    let before = HELD.load(Ordering::SeqCst);
    MOST_HELD.store(before, Ordering::SeqCst);
    goes();
    MOST_HELD.load(Ordering::SeqCst) - before
}

/// How often each thread made each call from here on, till it's `ended`
pub struct Counted(Instant, Set<AtomicBool>);

/// Calls by thread and name, how long it was, and frames shown meanwhile
pub struct Calls {
    found: Found,
    pub took: Duration,
    pub frames: usize,
}

impl Counted {
    pub fn begin() -> Counted {
        wrap();
        *FOUND.lock().unwrap() = Some(Found::default());
        SHOWN.lock().unwrap().replace(Vec::new());
        Counted(Instant::now(), Set::to(&COUNTING, true))
    }

    pub fn end(self) -> Calls {
        drop(self.1);
        let frames = SHOWN.lock().unwrap().take().unwrap_or_default().len();
        Calls { found: FOUND.lock().unwrap().take().unwrap_or_default(), took: self.0.elapsed(), frames }
    }
}

impl Calls {
    fn say(&self, what: &str) {
        let frames = self.frames.max(1) as f64;
        println!("{what}: {} frames in {:.1} s", self.frames, self.took.as_secs_f64());
        let mut threads: BTreeMap<&str, Vec<(&str, Made)>> = BTreeMap::new();
        for ((thread, name), made) in &self.found.calls {
            threads.entry(thread).or_default().push((name, *made));
        }
        let mut names = HashMap::default();
        for (thread, mut calls) in threads {
            let all: Duration = calls.iter().map(|(_, made)| made.took).sum();
            println!("  {thread}: {:.3} ms a frame in them", all.as_secs_f64() * 1000.0 / frames);
            calls.sort_by_key(|(_, made)| std::cmp::Reverse((made.took, made.count)));
            for (name, made) in calls {
                println!("    {:8.3} a frame, {:6} in all, {:7.1} us each  {name}", made.count as f64 / frames, made.count, made.took.as_secs_f64() * 1e6 / made.count.max(1) as f64);
                let mut by: BTreeMap<String, Made> = BTreeMap::new();
                for ((_, _, stack), made) in self.found.by.iter().filter(|((by, called, _), _)| by == thread && *called == name) {
                    let who = by.entry(who(&mut names, stack)).or_default();
                    *who = Made { count: who.count + made.count, took: who.took + made.took };
                }
                let mut by: Vec<_> = by.into_iter().collect();
                by.sort_by_key(|(_, made)| std::cmp::Reverse(made.count));
                for (who, made) in by.into_iter().take(14) {
                    println!("             {:8.3} {:7.1} us  {who}", made.count as f64 / frames, made.took.as_secs_f64() * 1e6 / made.count.max(1) as f64);
                }
            }
        }
    }
}

/// Who made a call: the library it's made in where it isn't this program,
/// else whose code it's in, then Ligma's functions that led to it
fn who(names: &mut HashMap<u64, String>, stack: &[u64]) -> String {
    let own = super::cpu::module_of(who as *const () as u64);
    let others = |at: &&u64| super::cpu::module_of(**at) != own;
    let mut libraries: Vec<String> = stack.iter().take_while(others).filter_map(|&at| super::cpu::module_of(at)).collect();
    libraries.dedup();
    let all: Vec<String> = stack.iter().map(|&at| super::cpu::name_of(names, at - 1)).collect();
    let first = all.iter().find(|name| ["Gr", "Sk", "wgpu", "ligma", "vello"].iter().any(|of| name.trim_start_matches(['<', '&']).starts_with(of))).map(|name| super::cpu::short(name)).unwrap_or_default();
    let mut ours: Vec<String> = all.iter().filter(|name| name.contains("ligma::native_renderer") || name.contains("vello::")).map(|name| super::cpu::short(name)).filter(|name| *name != first).collect();
    ours.dedup();
    libraries.into_iter().chain([first]).chain(ours.into_iter().take(4)).collect::<Vec<_>>().join(" < ")
}

const STEP: Duration = Duration::from_millis(5);

/// Has the view move as `look` says, a frame each `STEP`
fn moving(stage: &mut super::Stage, lasts: Duration, look: impl Fn(f64) -> Look) {
    let began = Instant::now();
    let mut next = began;
    while began.elapsed() < lasts {
        stage.look(look((next - began).as_secs_f64()));
        next += STEP;
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
}

#[test]
#[ignore = "only says what's asked of the driver"]
fn calls() {
    let own = std::env::var("LIGMA_VISUAL_OWN").ok();
    let scene = std::env::var("LIGMA_VISUAL_SPEED").unwrap_or("dense".into());
    let (name, start) = match &own {
        Some(own) => {
            let parts: Vec<&str> = own.split('|').collect();
            let at = |index: usize| parts[index].parse::<f64>().unwrap();
            (parts[0].to_string(), Look::new(at(1), at(2), at(3), (1600, 1000)))
        }
        None => (format!("scenes/{scene}"), super::view(&scene, "x1")),
    };
    BARE.store(true, Ordering::Relaxed);
    open(&name, true, |open| {
        let stage = open.start(start);
        stage.rest(Till::Still);
        let lap = Duration::from_secs(8);
        // As in `cpu::cpu`: 1500 pixels a second round a circle, then four
        // times closer and back each 2 s
        let circle = |at: f64| {
            let (turn, around) = (at / lap.as_secs_f64() * std::f64::consts::TAU, 1500.0 * lap.as_secs_f64() / std::f64::consts::TAU);
            start.moved(around * turn.sin(), around * (1.0 - turn.cos()))
        };
        let zoom = |at: f64| start.zoomed(start.scale * 2f64.powf(1.0 - (at * std::f64::consts::PI).cos()));
        let within = |at: f64| start.moved(20.0 * (at * 6.0).sin(), 0.0);
        let say = |what: &str, stage: &mut super::Stage, lasts: Duration, look: &dyn Fn(f64) -> Look| {
            let counted = Counted::begin();
            moving(stage, lasts, look);
            counted.end().say(what);
            stage.rest(Till::Still);
        };
        say("panning", stage, lap, &circle);
        say("panning over what's drawn", stage, lap / 2, &within);
        say("zooming", stage, lap, &zoom);
    });
}
