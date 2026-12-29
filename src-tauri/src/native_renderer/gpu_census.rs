//! Dev tools: with LIGMA_NATIVE_CENSUS=1, every GPU heap and committed
//! resource D3D12 makes in this process is counted by the thread that made
//! it, and dropped from the count once let go, so `census` can say what
//! holds the process's GPU memory

use crate::native_renderer::fast::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::core::{Interface, GUID, HRESULT};
use windows::Win32::Graphics::Direct3D12::*;

#[link(name = "kernel32")]
extern "system" {
    fn VirtualProtect(address: *mut c_void, size: usize, protect: u32, old: *mut u32) -> i32;
}

const PAGE_READWRITE: u32 = 0x04;

struct Entry {
    bytes: u64,
    /// Width, height and format, for textures
    shape: (u64, u32, i32),
    thread: String,
    kind: &'static str,
    purpose: &'static str,
    /// The heap it's placed in, 0 for what has memory of its own
    heap: usize,
    /// What it was named once made, as wgpu's labels
    name: String,
}

thread_local! {
    static PURPOSE: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
}

/// What this thread's making is for, see `purpose`
pub fn current() -> &'static str {
    PURPOSE.with(|cell| cell.get())
}

/// What this thread makes from now until the guard goes is counted as for
/// `purpose`
pub fn purpose(purpose: &'static str) -> impl Drop {
    struct Restore(&'static str);
    impl Drop for Restore {
        fn drop(&mut self) {
            let old = self.0;
            PURPOSE.with(|cell| cell.set(old));
        }
    }
    Restore(PURPOSE.with(|cell| cell.replace(purpose)))
}

fn live() -> &'static Mutex<HashMap<usize, Entry>> {
    static LIVE: OnceLock<Mutex<HashMap<usize, Entry>>> = OnceLock::new();
    LIVE.get_or_init(Default::default)
}

/// Each object kind's own Release and SetName, by its vtable
fn releases() -> &'static Mutex<HashMap<usize, [usize; 2]>> {
    static RELEASES: OnceLock<Mutex<HashMap<usize, [usize; 2]>>> = OnceLock::new();
    RELEASES.get_or_init(Default::default)
}

/// What had memory of its own and was let go of, while a bench watches: when,
/// its bytes, what it was for and its size
#[cfg(test)]
#[allow(clippy::type_complexity)]
pub static GONE: Mutex<Option<Vec<(std::time::Instant, u64, String, (u64, u32))>>> = Mutex::new(None);

static COMMITTED: AtomicUsize = AtomicUsize::new(0);
static COMMITTED1: AtomicUsize = AtomicUsize::new(0);
static COMMITTED2: AtomicUsize = AtomicUsize::new(0);
static COMMITTED3: AtomicUsize = AtomicUsize::new(0);
static PLACED: AtomicUsize = AtomicUsize::new(0);
static PLACED1: AtomicUsize = AtomicUsize::new(0);
static PLACED2: AtomicUsize = AtomicUsize::new(0);
static HEAP: AtomicUsize = AtomicUsize::new(0);
static HEAP1: AtomicUsize = AtomicUsize::new(0);
static DEVICE: AtomicUsize = AtomicUsize::new(0);
static PIPELINE: AtomicUsize = AtomicUsize::new(0);
static COMPUTE: AtomicUsize = AtomicUsize::new(0);
static ALLOCATOR: AtomicUsize = AtomicUsize::new(0);
static LIST: AtomicUsize = AtomicUsize::new(0);
static DESCRIPTORS: AtomicUsize = AtomicUsize::new(0);
/// Pipelines made, and the ns that took
pub static PIPELINES: AtomicUsize = AtomicUsize::new(0);
pub static PIPELINES_NS: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn pipeline(this: *mut c_void, desc: *const c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    type Real = unsafe extern "system" fn(*mut c_void, *const c_void, *const GUID, *mut *mut c_void) -> HRESULT;
    let real: Real = std::mem::transmute(PIPELINE.load(Ordering::SeqCst));
    let started = std::time::Instant::now();
    let result = real(this, desc, riid, out);
    PIPELINES.fetch_add(1, Ordering::Relaxed);
    PIPELINES_NS.fetch_add(started.elapsed().as_nanos() as usize, Ordering::Relaxed);
    if result.is_ok() && !out.is_null() {
        record(this, *out, 0, "pipeline");
    }
    result
}

unsafe extern "system" fn compute(this: *mut c_void, desc: *const c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    type Real = unsafe extern "system" fn(*mut c_void, *const c_void, *const GUID, *mut *mut c_void) -> HRESULT;
    let real: Real = std::mem::transmute(COMPUTE.load(Ordering::SeqCst));
    let result = real(this, desc, riid, out);
    if result.is_ok() && !out.is_null() {
        record(this, *out, 0, "compute pipeline");
    }
    result
}

// Command allocators and lists hold the driver's memory for what's
// recorded in them, as much as the most ever recorded, till they go
unsafe extern "system" fn allocator(this: *mut c_void, kind: i32, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let real: unsafe extern "system" fn(*mut c_void, i32, *const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(ALLOCATOR.load(Ordering::SeqCst));
    let result = real(this, kind, riid, out);
    if result.is_ok() && !out.is_null() {
        record(this, *out, 0, "command allocator");
    }
    result
}

unsafe extern "system" fn list(this: *mut c_void, mask: u32, kind: i32, allocator: *mut c_void, state: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let real: unsafe extern "system" fn(*mut c_void, u32, i32, *mut c_void, *mut c_void, *const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(LIST.load(Ordering::SeqCst));
    let result = real(this, mask, kind, allocator, state, riid, out);
    if result.is_ok() && !out.is_null() {
        record(this, *out, 0, "command list");
    }
    result
}

// What shaders bind comes through these, in the driver's GPU memory where
// shaders see them
unsafe extern "system" fn descriptors(this: *mut c_void, desc: *const D3D12_DESCRIPTOR_HEAP_DESC, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let real: unsafe extern "system" fn(*mut c_void, *const D3D12_DESCRIPTOR_HEAP_DESC, *const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(DESCRIPTORS.load(Ordering::SeqCst));
    let result = real(this, desc, riid, out);
    if result.is_ok() && !out.is_null() {
        let seen = (*desc).Flags.contains(D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE);
        record(this, *out, if seen { (*desc).NumDescriptors as u64 * 32 } else { 0 }, if seen { "descriptors shaders see" } else { "descriptors" });
    }
    result
}

pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::dev() && std::env::var("LIGMA_NATIVE_CENSUS").is_ok_and(|value| value == "1"))
}

unsafe fn patch(vtable: *const c_void, offset: usize, with: usize) -> usize {
    let slot = (vtable as *mut u8).add(offset) as *mut usize;
    let mut old = 0;
    if VirtualProtect(slot as *mut c_void, 8, PAGE_READWRITE, &mut old) == 0 {
        return 0;
    }
    let real = *slot;
    *slot = with;
    VirtualProtect(slot as *mut c_void, 8, old, &mut old);
    real
}

/// Hooks `device`'s kind of device, once
pub fn install(device: &ID3D12Device) {
    if !on() || DEVICE.swap(1, Ordering::SeqCst) != 0 {
        return;
    }
    unsafe {
        let vtable = device.vtable() as *const _ as *const c_void;
        COMMITTED.store(patch(vtable, std::mem::offset_of!(ID3D12Device_Vtbl, CreateCommittedResource), committed as *const () as usize), Ordering::SeqCst);
        PLACED.store(patch(vtable, std::mem::offset_of!(ID3D12Device_Vtbl, CreatePlacedResource), placed as *const () as usize), Ordering::SeqCst);
        HEAP.store(patch(vtable, std::mem::offset_of!(ID3D12Device_Vtbl, CreateHeap), heap as *const () as usize), Ordering::SeqCst);
        PIPELINE.store(patch(vtable, std::mem::offset_of!(ID3D12Device_Vtbl, CreateGraphicsPipelineState), pipeline as *const () as usize), Ordering::SeqCst);
        COMPUTE.store(patch(vtable, std::mem::offset_of!(ID3D12Device_Vtbl, CreateComputePipelineState), compute as *const () as usize), Ordering::SeqCst);
        ALLOCATOR.store(patch(vtable, std::mem::offset_of!(ID3D12Device_Vtbl, CreateCommandAllocator), allocator as *const () as usize), Ordering::SeqCst);
        LIST.store(patch(vtable, std::mem::offset_of!(ID3D12Device_Vtbl, CreateCommandList), list as *const () as usize), Ordering::SeqCst);
        DESCRIPTORS.store(patch(vtable, std::mem::offset_of!(ID3D12Device_Vtbl, CreateDescriptorHeap), descriptors as *const () as usize), Ordering::SeqCst);
        if let Ok(device4) = device.cast::<ID3D12Device4>() {
            let vtable = device4.vtable() as *const _ as *const c_void;
            COMMITTED1.store(patch(vtable, std::mem::offset_of!(ID3D12Device4_Vtbl, CreateCommittedResource1), committed1 as *const () as usize), Ordering::SeqCst);
            HEAP1.store(patch(vtable, std::mem::offset_of!(ID3D12Device4_Vtbl, CreateHeap1), heap1 as *const () as usize), Ordering::SeqCst);
        }
        if let Ok(device8) = device.cast::<ID3D12Device8>() {
            let vtable = device8.vtable() as *const _ as *const c_void;
            PLACED1.store(patch(vtable, std::mem::offset_of!(ID3D12Device8_Vtbl, CreatePlacedResource1), placed1 as *const () as usize), Ordering::SeqCst);
            COMMITTED2.store(patch(vtable, std::mem::offset_of!(ID3D12Device8_Vtbl, CreateCommittedResource2), committed2 as *const () as usize), Ordering::SeqCst);
        }
        if let Ok(device10) = device.cast::<ID3D12Device10>() {
            let vtable = device10.vtable() as *const _ as *const c_void;
            PLACED2.store(patch(vtable, std::mem::offset_of!(ID3D12Device10_Vtbl, CreatePlacedResource2), placed2 as *const () as usize), Ordering::SeqCst);
            COMMITTED3.store(patch(vtable, std::mem::offset_of!(ID3D12Device10_Vtbl, CreateCommittedResource3), committed3 as *const () as usize), Ordering::SeqCst);
        }
    }
    log::info!("native renderer: GPU census on");
}

unsafe fn record(device: *mut c_void, object: *mut c_void, bytes: u64, kind: &'static str) {
    record_shaped(device, object, bytes, kind, (0, 0, 0));
}

unsafe fn record_shaped(device: *mut c_void, object: *mut c_void, bytes: u64, kind: &'static str, shape: (u64, u32, i32)) {
    record_in(device, object, bytes, kind, shape, 0);
}

unsafe fn record_in(device: *mut c_void, object: *mut c_void, bytes: u64, kind: &'static str, shape: (u64, u32, i32), heap: usize) {
    let _ = device;
    if object.is_null() {
        return;
    }
    let thread = std::thread::current().name().unwrap_or("?").to_string();
    // Hooks the object's Release, once for each kind
    let vtable = *(object as *const *const c_void);
    {
        let mut releases = releases().lock().unwrap();
        if !releases.contains_key(&(vtable as usize)) {
            // Slots of IUnknown and ID3D12Object
            let real = [patch(vtable, 2 * 8, release as *const () as usize), patch(vtable, 6 * 8, set_name as *const () as usize)];
            releases.insert(vtable as usize, real);
        }
    }
    let purpose = PURPOSE.with(|cell| cell.get());
    live().lock().unwrap().insert(object as usize, Entry { bytes, shape, thread, kind, purpose, heap, name: String::new() });
}

unsafe extern "system" fn set_name(this: *mut c_void, name: *const u16) -> HRESULT {
    let vtable = *(this as *const *const c_void);
    let Some([_, real]) = releases().lock().unwrap().get(&(vtable as usize)).copied() else {
        return HRESULT(0);
    };
    if let Some(entry) = live().lock().unwrap().get_mut(&(this as usize)) {
        entry.name = windows::core::PCWSTR(name).to_string().unwrap_or_default();
    }
    let real: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT = std::mem::transmute(real);
    real(this, name)
}

unsafe extern "system" fn release(this: *mut c_void) -> u32 {
    let vtable = *(this as *const *const c_void);
    let real = releases().lock().unwrap().get(&(vtable as usize)).copied();
    let Some([real, _]) = real else {
        return 0;
    };
    let real: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(real);
    let count = real(this);
    if count == 0 {
        let gone = live().lock().unwrap().remove(&(this as usize));
        #[cfg(test)]
        if let (Some(all), Some(entry)) = (GONE.lock().unwrap().as_mut(), gone.filter(|entry| entry.heap == 0 && entry.bytes > 0)) {
            let (width, height, _) = entry.shape;
            all.push((std::time::Instant::now(), entry.bytes, format!("{} {} on {}", entry.kind, entry.purpose, entry.thread), (width, height)));
        }
        #[cfg(not(test))]
        drop(gone);
    }
    count
}

unsafe fn size(device: *mut c_void, desc: &D3D12_RESOURCE_DESC) -> u64 {
    let Some(device) = ID3D12Device::from_raw_borrowed(&device) else {
        return 0;
    };
    device.GetResourceAllocationInfo(0, &[*desc]).SizeInBytes
}

fn heap_kind(properties: *const D3D12_HEAP_PROPERTIES, desc: &D3D12_RESOURCE_DESC) -> &'static str {
    let heap = unsafe { properties.as_ref() }.map_or(D3D12_HEAP_TYPE_DEFAULT, |properties| properties.Type);
    match (heap, desc.Dimension) {
        (D3D12_HEAP_TYPE_UPLOAD, _) => "upload",
        (D3D12_HEAP_TYPE_READBACK, _) => "readback",
        (_, D3D12_RESOURCE_DIMENSION_BUFFER) => "buffer",
        _ => "texture",
    }
}

fn desc_of(desc: &D3D12_RESOURCE_DESC1) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: desc.Dimension,
        Alignment: desc.Alignment,
        Width: desc.Width,
        Height: desc.Height,
        DepthOrArraySize: desc.DepthOrArraySize,
        MipLevels: desc.MipLevels,
        Format: desc.Format,
        SampleDesc: desc.SampleDesc,
        Layout: desc.Layout,
        Flags: desc.Flags,
    }
}

unsafe extern "system" fn committed(
    this: *mut c_void,
    properties: *const D3D12_HEAP_PROPERTIES,
    flags: D3D12_HEAP_FLAGS,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
    clear: *const D3D12_CLEAR_VALUE,
    riid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let real: unsafe extern "system" fn(*mut c_void, *const D3D12_HEAP_PROPERTIES, D3D12_HEAP_FLAGS, *const D3D12_RESOURCE_DESC, D3D12_RESOURCE_STATES, *const D3D12_CLEAR_VALUE, *const GUID, *mut *mut c_void) -> HRESULT =
        std::mem::transmute(COMMITTED.load(Ordering::SeqCst));
    let result = real(this, properties, flags, desc, state, clear, riid, out);
    if result.is_ok() && !out.is_null() {
        record_shaped(this, *out, size(this, &*desc), heap_kind(properties, &*desc), ((*desc).Width, (*desc).Height, (*desc).Format.0));
    }
    result
}

unsafe extern "system" fn committed1(
    this: *mut c_void,
    properties: *const D3D12_HEAP_PROPERTIES,
    flags: D3D12_HEAP_FLAGS,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
    clear: *const D3D12_CLEAR_VALUE,
    session: *mut c_void,
    riid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let real: unsafe extern "system" fn(*mut c_void, *const D3D12_HEAP_PROPERTIES, D3D12_HEAP_FLAGS, *const D3D12_RESOURCE_DESC, D3D12_RESOURCE_STATES, *const D3D12_CLEAR_VALUE, *mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        std::mem::transmute(COMMITTED1.load(Ordering::SeqCst));
    let result = real(this, properties, flags, desc, state, clear, session, riid, out);
    if result.is_ok() && !out.is_null() {
        record_shaped(this, *out, size(this, &*desc), heap_kind(properties, &*desc), ((*desc).Width, (*desc).Height, (*desc).Format.0));
    }
    result
}

unsafe extern "system" fn committed2(
    this: *mut c_void,
    properties: *const D3D12_HEAP_PROPERTIES,
    flags: D3D12_HEAP_FLAGS,
    desc: *const D3D12_RESOURCE_DESC1,
    state: D3D12_RESOURCE_STATES,
    clear: *const D3D12_CLEAR_VALUE,
    session: *mut c_void,
    riid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let real: unsafe extern "system" fn(*mut c_void, *const D3D12_HEAP_PROPERTIES, D3D12_HEAP_FLAGS, *const D3D12_RESOURCE_DESC1, D3D12_RESOURCE_STATES, *const D3D12_CLEAR_VALUE, *mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        std::mem::transmute(COMMITTED2.load(Ordering::SeqCst));
    let result = real(this, properties, flags, desc, state, clear, session, riid, out);
    if result.is_ok() && !out.is_null() {
        let desc = desc_of(&*desc);
        record_shaped(this, *out, size(this, &desc), heap_kind(properties, &desc), (desc.Width, desc.Height, desc.Format.0));
    }
    result
}

#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn committed3(
    this: *mut c_void,
    properties: *const D3D12_HEAP_PROPERTIES,
    flags: D3D12_HEAP_FLAGS,
    desc: *const D3D12_RESOURCE_DESC1,
    layout: D3D12_BARRIER_LAYOUT,
    clear: *const D3D12_CLEAR_VALUE,
    session: *mut c_void,
    formats: u32,
    castable: *const c_void,
    riid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let real: unsafe extern "system" fn(*mut c_void, *const D3D12_HEAP_PROPERTIES, D3D12_HEAP_FLAGS, *const D3D12_RESOURCE_DESC1, D3D12_BARRIER_LAYOUT, *const D3D12_CLEAR_VALUE, *mut c_void, u32, *const c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        std::mem::transmute(COMMITTED3.load(Ordering::SeqCst));
    let result = real(this, properties, flags, desc, layout, clear, session, formats, castable, riid, out);
    if result.is_ok() && !out.is_null() {
        let desc = desc_of(&*desc);
        record_shaped(this, *out, size(this, &desc), heap_kind(properties, &desc), (desc.Width, desc.Height, desc.Format.0));
    }
    result
}

unsafe extern "system" fn placed(
    this: *mut c_void,
    heap: *mut c_void,
    offset: u64,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
    clear: *const D3D12_CLEAR_VALUE,
    riid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let real: unsafe extern "system" fn(*mut c_void, *mut c_void, u64, *const D3D12_RESOURCE_DESC, D3D12_RESOURCE_STATES, *const D3D12_CLEAR_VALUE, *const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(PLACED.load(Ordering::SeqCst));
    let result = real(this, heap, offset, desc, state, clear, riid, out);
    if result.is_ok() && !out.is_null() {
        record_in(this, *out, size(this, &*desc), "placed", ((*desc).Width, (*desc).Height, (*desc).Format.0), heap as usize);
    }
    result
}

unsafe extern "system" fn placed1(
    this: *mut c_void,
    heap: *mut c_void,
    offset: u64,
    desc: *const D3D12_RESOURCE_DESC1,
    state: D3D12_RESOURCE_STATES,
    clear: *const D3D12_CLEAR_VALUE,
    riid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let real: unsafe extern "system" fn(*mut c_void, *mut c_void, u64, *const D3D12_RESOURCE_DESC1, D3D12_RESOURCE_STATES, *const D3D12_CLEAR_VALUE, *const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(PLACED1.load(Ordering::SeqCst));
    let result = real(this, heap, offset, desc, state, clear, riid, out);
    if result.is_ok() && !out.is_null() {
        let desc = desc_of(&*desc);
        record_in(this, *out, size(this, &desc), "placed", (desc.Width, desc.Height, desc.Format.0), heap as usize);
    }
    result
}

#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn placed2(
    this: *mut c_void,
    heap: *mut c_void,
    offset: u64,
    desc: *const D3D12_RESOURCE_DESC1,
    layout: D3D12_BARRIER_LAYOUT,
    clear: *const D3D12_CLEAR_VALUE,
    formats: u32,
    castable: *const c_void,
    riid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let real: unsafe extern "system" fn(*mut c_void, *mut c_void, u64, *const D3D12_RESOURCE_DESC1, D3D12_BARRIER_LAYOUT, *const D3D12_CLEAR_VALUE, u32, *const c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        std::mem::transmute(PLACED2.load(Ordering::SeqCst));
    let result = real(this, heap, offset, desc, layout, clear, formats, castable, riid, out);
    if result.is_ok() && !out.is_null() {
        let desc = desc_of(&*desc);
        record_in(this, *out, size(this, &desc), "placed", (desc.Width, desc.Height, desc.Format.0), heap as usize);
    }
    result
}

fn heap_name(desc: &D3D12_HEAP_DESC) -> &'static str {
    match desc.Properties.Type {
        // As gpu-allocator makes those it uploads through, in system memory
        D3D12_HEAP_TYPE_CUSTOM if desc.Properties.MemoryPoolPreference == D3D12_MEMORY_POOL_L0 && desc.Properties.CPUPageProperty == D3D12_CPU_PAGE_PROPERTY_WRITE_BACK => "readback heap",
        D3D12_HEAP_TYPE_CUSTOM if desc.Properties.MemoryPoolPreference == D3D12_MEMORY_POOL_L0 => "upload heap",
        D3D12_HEAP_TYPE_UPLOAD => "upload heap",
        D3D12_HEAP_TYPE_READBACK => "readback heap",
        _ => "heap",
    }
}

unsafe extern "system" fn heap(this: *mut c_void, desc: *const D3D12_HEAP_DESC, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let real: unsafe extern "system" fn(*mut c_void, *const D3D12_HEAP_DESC, *const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(HEAP.load(Ordering::SeqCst));
    let result = real(this, desc, riid, out);
    if result.is_ok() && !out.is_null() {
        record(this, *out, (*desc).SizeInBytes, heap_name(&*desc));
    }
    result
}

unsafe extern "system" fn heap1(this: *mut c_void, desc: *const D3D12_HEAP_DESC, session: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let real: unsafe extern "system" fn(*mut c_void, *const D3D12_HEAP_DESC, *mut c_void, *const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(HEAP1.load(Ordering::SeqCst));
    let result = real(this, desc, session, riid, out);
    if result.is_ok() && !out.is_null() {
        record(this, *out, (*desc).SizeInBytes, heap_name(&*desc));
    }
    result
}

/// Bytes held on the GPU by thread and kind, and how much of heaps is used,
/// and of what's placed in heaps by name
#[cfg(test)]
pub fn sums() -> HashMap<String, (u64, u64)> {
    let live = live().lock().unwrap();
    let kind = |entry: &Entry| format!("{} {} on {}", entry.kind, entry.purpose, entry.thread);
    let mut sums: HashMap<String, (u64, u64)> = HashMap::default();
    for entry in live.values() {
        if entry.heap == 0 {
            sums.entry(kind(entry)).or_default().0 += entry.bytes;
        } else if let Some(heap) = live.get(&entry.heap) {
            sums.entry(kind(heap)).or_default().1 += entry.bytes;
            let what = if entry.name.is_empty() { format!("unnamed {}", entry.purpose) } else { entry.name.clone() };
            sums.entry(format!("  in {}: {what}", heap.purpose)).or_default().0 += entry.bytes;
        }
    }
    sums
}

/// What's held, by thread and kind, biggest first, with how much of heaps
/// what's placed in them takes, and what that is
pub fn report() -> String {
    let live = live().lock().unwrap();
    let mb = |bytes: u64| bytes as f64 / 1e6;
    let kind = |entry: &Entry| format!("{} {} on {}", entry.kind, entry.purpose, entry.thread);
    let mut used: HashMap<usize, u64> = HashMap::default();
    let mut inside: HashMap<String, HashMap<String, (u64, usize)>> = HashMap::default();
    for entry in live.values().filter(|entry| entry.heap != 0) {
        *used.entry(entry.heap).or_default() += entry.bytes;
        let (width, height, format) = entry.shape;
        let what = match (entry.name.is_empty(), format) {
            (false, _) => entry.name.clone(),
            (true, 0) => format!("buffers {}", entry.purpose),
            (true, _) => format!("{width}x{height} format {format} {}", entry.purpose),
        };
        let sum = live.get(&entry.heap).map(|heap| inside.entry(kind(heap)).or_default().entry(what).or_default());
        if let Some(sum) = sum {
            *sum = (sum.0 + entry.bytes, sum.1 + 1);
        }
    }
    let mut sums: HashMap<String, (u64, usize, u64)> = HashMap::default();
    for (object, entry) in live.iter().filter(|(_, entry)| entry.heap == 0) {
        let sum = sums.entry(kind(entry)).or_default();
        *sum = (sum.0 + entry.bytes, sum.1 + 1, sum.2 + used.get(object).copied().unwrap_or(0));
    }
    let mut rows: Vec<_> = sums.into_iter().collect();
    rows.sort_by_key(|(_, (bytes, ..))| std::cmp::Reverse(*bytes));
    let total: u64 = live.values().filter(|entry| entry.heap == 0 && !entry.kind.starts_with("upload") && !entry.kind.starts_with("readback")).map(|entry| entry.bytes).sum();
    let mut out = format!("{:.1} MB on the GPU\n", mb(total));
    for (kind, (bytes, count, used)) in rows {
        let Some(inside) = inside.remove(&kind) else {
            out += &format!("{:>8.1} MB {count:>5} {kind}\n", mb(bytes));
            continue;
        };
        out += &format!("{:>8.1} MB {count:>5} {kind}, {:.1} MB of it used\n", mb(bytes), mb(used));
        let mut inside: Vec<_> = inside.into_iter().collect();
        inside.sort_by_key(|(_, (bytes, _))| std::cmp::Reverse(*bytes));
        for (what, (bytes, count)) in inside.into_iter().take(12) {
            out += &format!("{:>16.1} MB {count:>5} {what}\n", mb(bytes));
        }
    }
    // The commonest shapes of textures, which says what they're for
    let mut shapes: HashMap<(u64, u32, i32, &'static str), (u64, usize)> = HashMap::default();
    for entry in live.values().filter(|entry| entry.shape.0 > 0 && (entry.kind == "texture" || entry.kind == "buffer")) {
        let sum = shapes.entry((entry.shape.0, entry.shape.1, entry.shape.2, entry.purpose)).or_default();
        sum.0 += entry.bytes;
        sum.1 += 1;
    }
    let mut shapes: Vec<_> = shapes.into_iter().collect();
    shapes.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    for ((width, height, format, purpose), (bytes, count)) in shapes.into_iter().take(12) {
        out += &format!("{:>8.1} MB {count:>5} of {width}x{height} format {format} {purpose}\n", bytes as f64 / 1e6);
    }
    out
}
