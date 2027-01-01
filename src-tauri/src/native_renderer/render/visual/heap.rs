//! Who holds the process's heaps. Every module's calls to Windows' heap are
//! counted, Rust's, Skia's and the GPU driver's alike, with where one each
//! KB or so came from. Not a test that fails, as it's for a recording of a
//! big file of your own, as `opening` is: `LIGMA_VISUAL_OWN="path|x|y|scale"`,
//! and `LIGMA_VISUAL_WHO=1` for who holds what, which slows it down, less so
//! with `LIGMA_VISUAL_OVER=8192`, of blocks at least that big alone.
//! `LIGMA_VISUAL_AT=4,9` says it that many seconds in too

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use super::super::super::{effects::RAN, rt::IdMap, stats};
use super::super::{HOLDS, PASSES, UPLOADED_HERE};
use super::stage::{Till, FETCHES, PACE};
use super::{open, Look};

type Handle = *mut c_void;

#[link(name = "kernel32")]
extern "system" {
    fn GetProcessHeaps(count: u32, heaps: *mut Handle) -> u32;
    fn GetModuleHandleA(name: *const u8) -> *mut u8;
    fn GetProcAddress(module: *mut u8, name: *const u8) -> usize;
    fn HeapWalk(heap: Handle, entry: *mut Entry) -> i32;
    fn HeapCompact(heap: Handle, flags: u32) -> usize;
    fn HeapSetInformation(heap: Handle, class: i32, info: *const c_void, bytes: usize) -> i32;
    fn HeapLock(heap: Handle) -> i32;
    fn HeapUnlock(heap: Handle) -> i32;
    fn HeapSummary(heap: Handle, flags: u32, summary: *mut Summary) -> i32;
    fn RtlCaptureStackBackTrace(skip: u32, count: u32, frames: *mut usize, hash: *mut u32) -> u16;
    fn GetCurrentProcess() -> Handle;
    fn ReadProcessMemory(process: Handle, at: *const c_void, to: *mut u8, bytes: usize, read: *mut usize) -> i32;
    fn VirtualProtect(at: *mut c_void, size: usize, protect: u32, before: *mut u32) -> i32;
    fn K32EnumProcessModules(process: Handle, modules: *mut *mut u8, bytes: u32, needed: *mut u32) -> i32;
    fn K32GetModuleBaseNameW(process: Handle, module: *mut u8, name: *mut u16, count: u32) -> u32;
    fn K32GetPerformanceInfo(info: *mut usize, bytes: u32) -> i32;
    fn K32GetProcessMemoryInfo(process: Handle, info: *mut usize, bytes: u32) -> i32;
}

#[link(name = "dbghelp")]
extern "system" {
    fn SymSetOptions(options: u32) -> u32;
    fn SymInitializeW(process: Handle, path: *const u16, invade: i32) -> i32;
    fn SymRefreshModuleList(process: Handle) -> i32;
    fn SymAddrIncludeInlineTrace(process: Handle, at: u64) -> u32;
    fn SymQueryInlineTrace(process: Handle, start: u64, context: u32, at: u64, again: u64, first: *mut u32, index: *mut u32) -> i32;
    fn SymFromInlineContextW(process: Handle, at: u64, context: u32, past: *mut u64, symbol: *mut Symbol) -> i32;
    fn SymGetLineFromInlineContextW(process: Handle, at: u64, context: u32, base: u64, past: *mut u32, line: *mut Line) -> i32;
}

#[repr(C)]
#[derive(Default)]
struct Summary {
    size: u32,
    allocated: usize,
    committed: usize,
    reserved: usize,
    most: usize,
}

#[repr(C)]
struct Symbol {
    size: u32,
    kind: u32,
    reserved: [u64; 2],
    index: u32,
    bytes: u32,
    base: u64,
    flags: u32,
    value: u64,
    address: u64,
    register: u32,
    scope: u32,
    tag: u32,
    length: u32,
    most: u32,
    name: [u16; 1024],
}

#[repr(C)]
struct Line {
    size: u32,
    key: *mut c_void,
    number: u32,
    file: *const u16,
    address: u64,
}

/// Only the heaps' blocks at least this big are noted, as LIGMA_VISUAL_OVER
/// says, and nothing of what the GPU's driver takes, as finding that goes
/// over all of the process's memory each time, which made an opening take
/// over three times as long and hold less at once
static OVER: LazyLock<usize> = LazyLock::new(|| std::env::var("LIGMA_VISUAL_OVER").ok().and_then(|over| over.parse().ok()).unwrap_or(0));

/// Of every this many bytes a thread allocates, one place is found, or as
/// many as LIGMA_VISUAL_EVERY says
static EVERY: LazyLock<usize> = LazyLock::new(|| std::env::var("LIGMA_VISUAL_EVERY").ok().and_then(|every| every.parse().ok()).unwrap_or(if *OVER > 0 { 1 << 19 } else { 4096 }));
const DEEP: usize = 48;
/// Past when images are made smaller at rest
const RESTS: Duration = Duration::from_secs(11);
const PLACES: usize = 1 << 16;

struct Place {
    hash: AtomicU64,
    frames: [AtomicUsize; DEEP],
    bytes: AtomicI64,
    count: AtomicI64,
}

static ALL: [Place; PLACES] = [const { Place { hash: AtomicU64::new(0), frames: [const { AtomicUsize::new(0) }; DEEP], bytes: AtomicI64::new(0), count: AtomicI64::new(0) } }; PLACES];

struct Held {
    place: u32,
    count: u32,
    bytes: u64,
}

/// What's held of what had its place found, by where it is
static HELD: LazyLock<[Mutex<IdMap<usize, Held>>; 256]> = LazyLock::new(|| std::array::from_fn(|_| Mutex::default()));
/// What was let go of last where nothing's been since: the place and bytes
static GONE: LazyLock<Mutex<IdMap<usize, (u32, u64)>>> = LazyLock::new(Mutex::default);
static ON: AtomicBool = AtomicBool::new(false);

thread_local! {
    static SINCE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// What's allocated to count isn't itself
    static WITHIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn shard(at: usize) -> &'static Mutex<IdMap<usize, Held>> {
    &HELD[(at >> 4).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 56]
}

/// Bytes of all that's held, as adding up `ALL` goes over 27 MB, which takes
/// what everything else works on out of the processor's caches
static TOTAL: AtomicI64 = AtomicI64::new(0);

/// Whether anything noted has been where these are, by a part of their hash:
/// most of what's let go of wasn't, and needn't be looked for
static NOTED: [AtomicBool; 1 << 18] = [const { AtomicBool::new(false) }; 1 << 18];

fn noted(at: usize) -> &'static AtomicBool {
    &NOTED[(at >> 4).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 46]
}

fn count(place: u32, count: i64, bytes: i64) {
    TOTAL.fetch_add(bytes, Ordering::Relaxed);
    let place = &ALL[place as usize];
    place.count.fetch_add(count, Ordering::Relaxed);
    place.bytes.fetch_add(bytes, Ordering::Relaxed);
}

fn gone(at: usize) {
    if at == 0 || !ON.load(Ordering::Relaxed) || !noted(at).load(Ordering::Relaxed) || WITHIN.replace(true) {
        return;
    }
    if let Some(held) = shard(at).lock().unwrap().remove(&at) {
        count(held.place, -(held.count as i64), -(held.bytes as i64));
        GONE.lock().unwrap().insert(at, (held.place, held.bytes));
    }
    WITHIN.set(false);
}

fn took(at: usize, size: usize) {
    if at == 0 || !ON.load(Ordering::Relaxed) || WITHIN.get() || size < *OVER {
        return;
    }
    // Let go of by what isn't counted
    gone(at);
    if noted(at).load(Ordering::Relaxed) {
        WITHIN.set(true);
        GONE.lock().unwrap().remove(&at);
        WITHIN.set(false);
    }
    let since = SINCE.get() + size;
    if since < *EVERY {
        SINCE.set(since);
        return;
    }
    SINCE.set(0);
    WITHIN.set(true);
    let mut frames = [0usize; DEEP];
    let deep = unsafe { RtlCaptureStackBackTrace(2, DEEP as u32, frames.as_mut_ptr(), std::ptr::null_mut()) } as usize;
    let hash = frames[..deep].iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, &frame| (hash ^ frame as u64).wrapping_mul(0x100_0000_01b3).rotate_left(17)) | 1;
    let mut place = hash as usize % PLACES;
    loop {
        match ALL[place].hash.compare_exchange(0, hash, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => {
                for (kept, frame) in ALL[place].frames.iter().zip(frames) {
                    kept.store(frame, Ordering::Relaxed);
                }
                break;
            }
            Err(other) if other == hash => break,
            Err(_) => place = (place + 1) % PLACES,
        }
    }
    let held = Held { place: place as u32, count: (since / size.max(1)).max(1) as u32, bytes: since as u64 };
    count(held.place, held.count as i64, held.bytes as i64);
    noted(at).store(true, Ordering::Relaxed);
    shard(at).lock().unwrap().insert(at, held);
    WITHIN.set(false);
}

/// Windows' own, as this program's calls to them are replaced as well
struct Real {
    alloc: unsafe extern "system" fn(Handle, u32, usize) -> *mut c_void,
    realloc: unsafe extern "system" fn(Handle, u32, *mut c_void, usize) -> *mut c_void,
    free: unsafe extern "system" fn(Handle, u32, *mut c_void) -> i32,
}

static REAL: LazyLock<Real> = LazyLock::new(|| unsafe {
    let kernel = GetModuleHandleA(c"kernel32.dll".as_ptr().cast());
    let of = |name: &std::ffi::CStr| GetProcAddress(kernel, name.as_ptr().cast());
    Real { alloc: std::mem::transmute(of(c"HeapAlloc")), realloc: std::mem::transmute(of(c"HeapReAlloc")), free: std::mem::transmute(of(c"HeapFree")) }
});

unsafe extern "system" fn alloc(heap: Handle, flags: u32, size: usize) -> *mut c_void {
    let at = unsafe { (REAL.alloc)(heap, flags, size) };
    took(at as usize, size);
    at
}

unsafe extern "system" fn realloc(heap: Handle, flags: u32, from: *mut c_void, size: usize) -> *mut c_void {
    gone(from as usize);
    let at = unsafe { (REAL.realloc)(heap, flags, from, size) };
    took(at as usize, size);
    at
}

unsafe extern "system" fn free(heap: Handle, flags: u32, at: *mut c_void) -> i32 {
    gone(at as usize);
    unsafe { (REAL.free)(heap, flags, at) }
}

type NtAlloc = unsafe extern "system" fn(Handle, *mut usize, usize, *mut usize, u32, u32) -> i32;
type NtFree = unsafe extern "system" fn(Handle, *mut usize, *mut usize, u32) -> i32;

static NT_ALLOC: AtomicUsize = AtomicUsize::new(0);
static NT_FREE: AtomicUsize = AtomicUsize::new(0);

/// Memory taken from Windows itself rather than a heap, as the GPU's driver
/// does: where, how much and the place it's from
static PAGES: Mutex<std::collections::BTreeMap<usize, (usize, u32)>> = Mutex::new(std::collections::BTreeMap::new());

/// The threads that took it, by place
static BY_THREAD: Mutex<std::collections::BTreeMap<u32, String>> = Mutex::new(std::collections::BTreeMap::new());

fn thread_name() -> String {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::System::Threading::{GetCurrentThread, GetThreadDescription};
    let Ok(name) = (unsafe { GetThreadDescription(GetCurrentThread()) }) else { return String::new() };
    let named = unsafe { name.to_string() }.unwrap_or_default();
    unsafe { LocalFree(Some(HLOCAL(name.0.cast()))) };
    named
}

/// Where this is, as one of `ALL`
fn place_of(skip: u32) -> u32 {
    let mut frames = [0usize; DEEP];
    let deep = unsafe { RtlCaptureStackBackTrace(skip, DEEP as u32, frames.as_mut_ptr(), std::ptr::null_mut()) } as usize;
    let hash = frames[..deep].iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, &frame| (hash ^ frame as u64).wrapping_mul(0x100_0000_01b3).rotate_left(17)) | 1;
    let mut place = hash as usize % PLACES;
    loop {
        match ALL[place].hash.compare_exchange(0, hash, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => {
                for (kept, frame) in ALL[place].frames.iter().zip(frames) {
                    kept.store(frame, Ordering::Relaxed);
                }
                return place as u32;
            }
            Err(other) if other == hash => return place as u32,
            Err(_) => place = (place + 1) % PLACES,
        }
    }
}

/// Takes what's in `from..to` out of `PAGES`, but for what's outside it
fn pages_gone(pages: &mut std::collections::BTreeMap<usize, (usize, u32)>, from: usize, to: usize) {
    let inside: Vec<_> = pages.range(..to).rev().take_while(|(at, (size, _))| **at + size > from).map(|(at, held)| (*at, *held)).collect();
    for (at, (size, place)) in inside {
        pages.remove(&at);
        if at < from {
            pages.insert(at, (from - at, place));
        }
        if at + size > to {
            pages.insert(to, (at + size - to, place));
        }
    }
}

unsafe extern "system" fn nt_alloc(process: Handle, at: *mut usize, zero: usize, size: *mut usize, kind: u32, protect: u32) -> i32 {
    let real: NtAlloc = unsafe { std::mem::transmute(NT_ALLOC.load(Ordering::Relaxed)) };
    let result = unsafe { real(process, at, zero, size, kind, protect) };
    if result >= 0 {
        unsafe { reserved(process, *at, *size, kind) };
    }
    // MEM_COMMIT of its own process's
    if result >= 0 && kind & 0x1000 != 0 && process as isize == -1 && ON.load(Ordering::Relaxed) && !WITHIN.replace(true) {
        let (from, size) = unsafe { (*at, *size) };
        let place = place_of(2);
        BY_THREAD.lock().unwrap().entry(place).or_insert_with(thread_name);
        let mut pages = PAGES.lock().unwrap();
        pages_gone(&mut pages, from, from + size);
        pages.insert(from, (size, place));
        drop(pages);
        WITHIN.set(false);
    }
    result
}

type NtAllocEx = unsafe extern "system" fn(Handle, *mut usize, *mut usize, u32, u32, *mut c_void, u32) -> i32;

static NT_ALLOC_EX: AtomicUsize = AtomicUsize::new(0);

/// What's reserved at once of 16 MB or more: where, how much and who by
static RESERVED: Mutex<Vec<(usize, usize, u32)>> = Mutex::new(Vec::new());
static RESERVES: AtomicBool = AtomicBool::new(false);

unsafe fn reserved(process: Handle, at: usize, size: usize, kind: u32) {
    // MEM_RESERVE of its own process's
    if kind & 0x2000 != 0 && size >= 16 << 20 && process as isize == -1 && RESERVES.load(Ordering::Relaxed) && !WITHIN.replace(true) {
        RESERVED.lock().unwrap().push((at, size, place_of(3)));
        WITHIN.set(false);
    }
}

unsafe extern "system" fn nt_alloc_ex(process: Handle, at: *mut usize, size: *mut usize, kind: u32, protect: u32, more: *mut c_void, count: u32) -> i32 {
    let real: NtAllocEx = unsafe { std::mem::transmute(NT_ALLOC_EX.load(Ordering::Relaxed)) };
    let result = unsafe { real(process, at, size, kind, protect, more, count) };
    if result >= 0 {
        unsafe { reserved(process, *at, *size, kind) };
    }
    result
}

/// Has who reserves big blocks from here on kept for `say_blocks`
pub(super) fn watch_blocks() {
    hook();
    RESERVES.store(true, Ordering::SeqCst);
}

/// The big blocks of the process's own that are neither heaps nor for the
/// GPU to read: where, bytes reserved, committed and in memory
pub(super) fn blocks() -> Vec<(usize, [usize; 3])> {
    use windows::Win32::System::Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, MEM_FREE, MEM_PRIVATE, PAGE_WRITECOMBINE};
    #[link(name = "kernel32")]
    extern "system" {
        fn K32QueryWorkingSetEx(process: Handle, pages: *mut [usize; 2], bytes: u32) -> i32;
    }
    let mut found: std::collections::BTreeMap<usize, ([usize; 3], bool)> = Default::default();
    let mut info = MEMORY_BASIC_INFORMATION::default();
    let mut at = 0usize;
    while unsafe { VirtualQuery(Some(at as *const c_void), &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0 {
        let (from, next) = (info.BaseAddress as usize, info.BaseAddress as usize + info.RegionSize);
        if info.State != MEM_FREE && info.Type == MEM_PRIVATE {
            let block = found.entry(info.AllocationBase as usize).or_default();
            block.0[0] += info.RegionSize;
            if info.State == MEM_COMMIT {
                block.0[1] += info.RegionSize;
                block.1 |= info.Protect.0 & PAGE_WRITECOMBINE.0 != 0;
                if info.RegionSize < 1 << 30 {
                    let mut pages: Vec<[usize; 2]> = (from..next).step_by(4096).map(|page| [page, 0]).collect();
                    unsafe { K32QueryWorkingSetEx(GetCurrentProcess(), pages.as_mut_ptr(), (pages.len() * 16) as u32) };
                    block.0[2] += pages.iter().filter(|page| page[1] & 1 != 0).count() * 4096;
                }
            }
        }
        if next <= at {
            break;
        }
        at = next;
    }
    let of_a_heap = |base: usize| {
        let (mut signature, mut read) = ([0u8; 24], 0);
        unsafe { ReadProcessMemory(GetCurrentProcess(), base as *const c_void, signature.as_mut_ptr(), 24, &mut read) };
        matches!(u32::from_le_bytes(signature[16..20].try_into().unwrap()), 0xffee_ffee | 0xddee_ddee)
    };
    found.into_iter().filter(|(base, (sizes, combined))| !combined && sizes[0] >= 16 << 20 && !of_a_heap(*base)).map(|(base, (sizes, _))| (base, sizes)).collect()
}

/// Who reserved the block at `base`, the modules it went through, the last
/// first
pub(super) fn reserved_by(base: usize) -> Vec<String> {
    let by = RESERVED.lock().unwrap().iter().rev().find(|(at, size, _)| (*at..at + size).contains(&base)).map(|(.., place)| *place);
    let mut through: Vec<String> = by.map_or(Vec::new(), |place| ALL[place as usize].frames.iter().map(|frame| frame.load(Ordering::Relaxed)).take_while(|frame| *frame != 0).map(module_of).collect());
    through.dedup();
    through.truncate(8);
    through
}

/// Says who reserved each of those
pub(super) fn say_blocks() {
    for (base, sizes) in blocks() {
        println!("  block of {} MB, {:.1} committed, {:.1} in memory, reserved by {}", sizes[0] >> 20, sizes[1] as f64 / 1048576.0, sizes[2] as f64 / 1048576.0, reserved_by(base).join(" < "));
    }
}

unsafe extern "system" fn nt_free(process: Handle, at: *mut usize, size: *mut usize, kind: u32) -> i32 {
    let real: NtFree = unsafe { std::mem::transmute(NT_FREE.load(Ordering::Relaxed)) };
    let counted = process as isize == -1 && ON.load(Ordering::Relaxed) && !WITHIN.replace(true);
    let result = if counted {
        // Before another's given the same
        let mut pages = PAGES.lock().unwrap();
        let result = unsafe { real(process, at, size, kind) };
        if result >= 0 {
            let (from, size) = unsafe { (*at, *size) };
            pages_gone(&mut pages, from, from + size);
        }
        drop(pages);
        WITHIN.set(false);
        result
    } else {
        unsafe { real(process, at, size, kind) }
    };
    result
}

/// What asks the kernel's side of the graphics driver for memory, which maps
/// it into the process itself
const KERNEL: [&std::ffi::CStr; 12] = [
    c"NtGdiDdDDICreateAllocation",
    c"NtGdiDdDDILock2",
    c"NtGdiDdDDIDestroyAllocation2",
    c"NtGdiDdDDICreateDevice",
    c"NtGdiDdDDICreateContextVirtual",
    c"NtGdiDdDDICreatePagingQueue",
    c"NtGdiDdDDICreateHwQueue",
    c"NtGdiDdDDIMakeResident",
    c"NtGdiDdDDIMapGpuVirtualAddress",
    c"NtGdiDdDDICreateHwContext",
    c"NtGdiDdDDIEscape",
    c"NtGdiDdDDICreateSynchronizationObject",
];

static KERNEL_REAL: [AtomicUsize; 12] = [const { AtomicUsize::new(0) }; 12];

/// What's for the GPU to read, all of it, as of the last of those calls
static COMBINED: Mutex<std::collections::BTreeMap<usize, (usize, u32)>> = Mutex::new(std::collections::BTreeMap::new());

unsafe extern "system" fn kernel<const N: usize>(what: *mut c_void) -> i32 {
    let real: unsafe extern "system" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(KERNEL_REAL[N].load(Ordering::Relaxed)) };
    let result = unsafe { real(what) };
    if ON.load(Ordering::Relaxed) && !WITHIN.replace(true) {
        combined(place_of(2));
        WITHIN.set(false);
    }
    result
}

/// Has what's come to be there for the GPU to read since it was last looked
/// at down as from `place`
fn combined(place: u32) {
    use windows::Win32::System::Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_WRITECOMBINE};
    let mut held = COMBINED.lock().unwrap();
    let mut now = std::collections::BTreeMap::new();
    let mut info = MEMORY_BASIC_INFORMATION::default();
    let mut at = 0usize;
    while unsafe { VirtualQuery(Some(at as *const c_void), &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0 {
        let next = info.BaseAddress as usize + info.RegionSize;
        if info.State == MEM_COMMIT && info.Protect.0 & PAGE_WRITECOMBINE.0 != 0 {
            now.insert(info.BaseAddress as usize, info.RegionSize);
        }
        if next <= at {
            break;
        }
        at = next;
    }
    // Those gone, then those come
    let mut from = 0;
    for (&at, &size) in now.iter().chain([(&usize::MAX, &0)]) {
        pages_gone(&mut held, from, at);
        from = at.saturating_add(size);
    }
    let mut named = false;
    for (&at, &size) in &now {
        let mut from = at;
        let had: Vec<(usize, usize)> = held.range(..at + size).rev().take_while(|(had, (size, _))| **had + size > at).map(|(at, (size, _))| (*at, *size)).collect();
        for (start, length) in had.into_iter().rev().chain([(at + size, 0)]) {
            if start > from {
                held.insert(from, (start - from, place));
                named = true;
            }
            from = from.max(start + length);
        }
    }
    drop(held);
    if named {
        BY_THREAD.lock().unwrap().entry(place).or_insert_with(thread_name);
    }
}

/// `PAGES` and `COMBINED` at once: where, how much, from which place and
/// whether it's for the GPU to read
type Pages = Vec<(usize, u32, bool)>;

fn pages() -> Pages {
    let within = WITHIN.replace(true);
    combined(place_of(1));
    let of = |held: &Mutex<std::collections::BTreeMap<usize, (usize, u32)>>, combined| held.lock().unwrap().values().map(|(size, place)| (*size, *place, combined)).collect::<Vec<_>>();
    let mut all = of(&PAGES, false);
    all.extend(of(&COMBINED, true));
    WITHIN.set(within);
    all
}

/// Who holds what isn't of a heap, by the places it's from, with what of it
/// is for the GPU to read
fn say_pages(when: &str, held: &Pages, known: &mut IdMap<usize, Vec<(String, String)>>) {
    let mut by: crate::native_renderer::fast::HashMap<String, (usize, usize)> = Default::default();
    let mut all = [0; 2];
    for &(size, place, combined) in held {
        all[combined as usize] += size;
        let (mut through, mut ours): (Vec<String>, Vec<String>) = Default::default();
        for frame in ALL[place as usize].frames.iter().map(|frame| frame.load(Ordering::Relaxed)).take_while(|frame| *frame != 0) {
            for (name, file) in known.entry(frame).or_insert_with(|| names(frame)).iter() {
                if let Some((_, file)) = file.split_once("native_renderer/") {
                    if !file.starts_with("spares.rs") && !file.starts_with("render/visual/heap.rs") {
                        ours.push(format!("{} {file}", name.rsplit("::").next().unwrap_or(name)));
                    }
                } else if ["/vendor/", "wgpu", "gpu-allocator"].iter().any(|own| file.contains(own)) {
                    through.push(format!("{} {}", name.rsplit("::").next().unwrap_or(name), file.rsplit('/').next().unwrap()));
                } else if file.is_empty() {
                    through.push(module_of(frame));
                }
            }
        }
        through.retain(|name| !["KERNELBASE.dll", "ntdll.dll", "KERNEL32.DLL", "D3D12Core.dll", "win32u.dll", "dxcore.dll"].contains(&name.as_str()));
        through.dedup();
        through.truncate(5);
        ours.truncate(3);
        let thread = BY_THREAD.lock().unwrap().get(&place).cloned().unwrap_or_default();
        let entry = by.entry(format!("{}{thread}: {} | {}", if combined { "for the GPU, " } else { "" }, through.join(" < "), ours.join(" < "))).or_default();
        *entry = (entry.0 + size, entry.1 + 1);
    }
    let mut by: Vec<_> = by.into_iter().collect();
    by.sort_by_key(|(_, (bytes, _))| std::cmp::Reverse(*bytes));
    println!("\npages: {when}: {:.1} MB, and {:.1} for the GPU to read", all[0] as f64 / 1048576.0, all[1] as f64 / 1048576.0);
    for (what, (bytes, count)) in by.iter().take_while(|(_, (bytes, _))| *bytes > 700 << 10).take(45) {
        println!("  {:7.1} MB {count:>5}  {what}", *bytes as f64 / 1048576.0);
    }
}

fn module_of(at: usize) -> String {
    let module = modules().into_iter().filter(|&module| module as usize <= at).max();
    let mut name = [0u16; 128];
    let length = module.map_or(0, |module| unsafe { K32GetModuleBaseNameW(GetCurrentProcess(), module, name.as_mut_ptr(), 128) });
    String::from_utf16_lossy(&name[..length as usize])
}

fn modules() -> Vec<*mut u8> {
    let mut modules = vec![std::ptr::null_mut(); 1024];
    let mut bytes = 0;
    unsafe { K32EnumProcessModules(GetCurrentProcess(), modules.as_mut_ptr(), 8192, &mut bytes) };
    modules.truncate(bytes as usize / 8);
    modules
}

/// Has the way into the kernel at `at` go to `to` instead, whoever calls it
/// and however they found it, with one like it kept in `real`. False if it
/// isn't one
unsafe fn reroute(at: *mut u8, real: &AtomicUsize, to: usize) -> bool {
    use windows::Win32::System::Memory::{VirtualAlloc, MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE};
    unsafe {
        // mov r10, rcx and mov eax, which one it is
        if at.cast::<u32>().read_unaligned() != 0xb8d1_8b4c {
            return false;
        }
        let own = VirtualAlloc(None, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE).cast::<u8>();
        let mut before = 0;
        if own.is_null() || VirtualProtect(at.cast(), 16, 0x40, &mut before) == 0 {
            return false;
        }
        std::ptr::copy_nonoverlapping(at, own, 8);
        // syscall and ret
        own.add(8).cast::<[u8; 3]>().write([0x0f, 0x05, 0xc3]);
        real.store(own as usize, Ordering::SeqCst);
        // jmp to what follows it
        let mut jump = [0xff, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        jump[6..].copy_from_slice(&to.to_le_bytes());
        std::ptr::copy_nonoverlapping(jump.as_ptr(), at, 14);
        VirtualProtect(at.cast(), 16, before, &mut before) != 0
    }
}

/// Has every module there is by now call the ones above, but for those
/// Windows' own are in
fn hook() {
    LazyLock::force(&EVERY);
    LazyLock::force(&OVER);
    let names = [
        ([c"HeapAlloc", c"RtlAllocateHeap"], alloc as *const () as usize),
        ([c"HeapReAlloc", c"RtlReAllocateHeap"], realloc as *const () as usize),
        ([c"HeapFree", c"RtlFreeHeap"], free as *const () as usize),
    ];
    let own = [c"kernel32.dll", c"kernelbase.dll", c"ntdll.dll"].map(|name| unsafe { GetModuleHandleA(name.as_ptr().cast()) });
    let ours: Vec<(usize, usize)> = names
        .iter()
        .flat_map(|(names, ours)| names.iter().flat_map(|name| own.map(|module| (unsafe { GetProcAddress(module, name.as_ptr().cast()) }, *ours))))
        .filter(|(real, _)| *real != 0)
        .collect();
    // What's asked of Windows itself all goes by way of kernelbase, but for
    // what the heaps ask
    unsafe {
        let of = |name: &std::ffi::CStr| GetProcAddress(own[2], name.as_ptr().cast());
        NT_ALLOC.store(of(c"NtAllocateVirtualMemory"), Ordering::Relaxed);
        NT_FREE.store(of(c"NtFreeVirtualMemory"), Ordering::Relaxed);
        NT_ALLOC_EX.store(of(c"NtAllocateVirtualMemoryEx"), Ordering::Relaxed);
    }
    let kernel: [usize; 12] = [
        kernel::<0> as *const () as usize, kernel::<1> as *const () as usize, kernel::<2> as *const () as usize, kernel::<3> as *const () as usize,
        kernel::<4> as *const () as usize, kernel::<5> as *const () as usize, kernel::<6> as *const () as usize, kernel::<7> as *const () as usize,
        kernel::<8> as *const () as usize, kernel::<9> as *const () as usize, kernel::<10> as *const () as usize, kernel::<11> as *const () as usize,
    ];
    let win32u = unsafe { GetModuleHandleA(c"win32u.dll".as_ptr().cast()) };
    for ((name, real), hooked) in KERNEL.iter().zip(&KERNEL_REAL).zip(kernel).filter(|_| *OVER == 0) {
        let at = if win32u.is_null() { 0 } else { unsafe { GetProcAddress(win32u, name.as_ptr().cast()) } };
        if at != 0 && real.load(Ordering::Relaxed) == 0 && !unsafe { reroute(at as *mut u8, real, hooked) } {
            println!("heap: {name:?} isn't as expected, so what it takes is put down to others");
        }
    }
    let pages = [(NT_ALLOC.load(Ordering::Relaxed), nt_alloc as *const () as usize), (NT_FREE.load(Ordering::Relaxed), nt_free as *const () as usize), (NT_ALLOC_EX.load(Ordering::Relaxed), nt_alloc_ex as *const () as usize)];
    for module in modules().into_iter().filter(|module| *module != own[2]) {
        let ours = match own.contains(&module) {
            true if *OVER > 0 => continue,
            true => &pages[..],
            false => &ours[..],
        };
        unsafe {
            let u32_at = |at: usize| module.add(at).cast::<u32>().read_unaligned() as usize;
            let optional = u32_at(0x3c) + 24;
            // The table of addresses imported
            let (table, size) = (u32_at(optional + 112 + 12 * 8), u32_at(optional + 112 + 12 * 8 + 4));
            for slot in (0..size / 8).map(|index| module.add(table).cast::<usize>().add(index)) {
                if let Some((_, other)) = ours.iter().find(|(real, _)| *real == *slot) {
                    let mut before = 0;
                    if VirtualProtect(slot.cast(), 8, 4, &mut before) != 0 {
                        slot.write_volatile(*other);
                        VirtualProtect(slot.cast(), 8, before, &mut before);
                    }
                }
            }
        }
    }
}

/// Bytes the process has to itself
pub(super) fn private() -> usize {
    let mut info = [0usize; 10];
    info[0] = 80;
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), info.as_mut_ptr(), 80) };
    info[9]
}

/// Bytes every program has committed, whether counted to one of them or not
fn committed_by_all() -> usize {
    let mut info = [0usize; 13];
    info[0] = 104;
    unsafe { K32GetPerformanceInfo(info.as_mut_ptr(), 104) };
    info[1] * info[10]
}

/// Bytes of memory it has now, its own or shared
fn working() -> usize {
    let mut info = [0usize; 10];
    info[0] = 80;
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), info.as_mut_ptr(), 80) };
    info[2]
}

/// Those, and of its heaps in use and committed. Goes over all of them,
/// which nothing's allocated during
pub(super) fn heaps() -> [usize; 3] {
    let mut all = [std::ptr::null_mut(); 256];
    let count = unsafe { GetProcessHeaps(256, all.as_mut_ptr()) } as usize;
    let (mut used, mut free) = (0, 0);
    for &heap in &all[..count.min(256)] {
        let mut summary = Summary { size: size_of::<Summary>() as u32, ..Default::default() };
        if unsafe { HeapSummary(heap, 0, &mut summary) } != 0 {
            used += summary.allocated;
            free += free_of(heap).iter().map(|(_, committed, _)| committed).sum::<usize>();
        }
    }
    [private(), used, used + free]
}

/// Bytes of the `size` at `at` that are committed. The heap gives Windows
/// back the pages in blocks it still has as free, which `HeapSummary`
/// counts as committed all the same, 80 MB of them with a big file open
fn committed(at: usize, size: usize) -> usize {
    use windows::Win32::System::Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT};
    let (mut from, end, mut bytes) = (at, at + size, 0);
    while from < end {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        if unsafe { VirtualQuery(Some(from as *const c_void), &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            break;
        }
        let next = (info.BaseAddress as usize + info.RegionSize).min(end);
        if info.State == MEM_COMMIT {
            bytes += next - from;
        }
        from = next;
    }
    bytes
}

/// What's free of `heap`, by its size, as `FREE_SIZES`: bytes, how many of
/// them are committed, and how many blocks
fn free_of(heap: Handle) -> [(usize, usize, usize); 6] {
    let mut free = [(0, 0, 0); 6];
    let mut entry: Entry = unsafe { std::mem::zeroed() };
    unsafe {
        HeapLock(heap);
        while HeapWalk(heap, &mut entry) != 0 {
            // Neither in use, a region nor uncommitted
            if entry.flags & 0b111 == 0 {
                let size = entry.size as usize;
                let free = &mut free[FREE_SIZES.iter().position(|&most| size < most).unwrap_or(5)];
                *free = (free.0 + size, free.1 + if size < 8 << 10 { size } else { committed(entry.at as usize, size) }, free.2 + 1);
            }
        }
        HeapUnlock(heap);
    }
    free
}

const FREE_SIZES: [usize; 5] = [1 << 10, 4 << 10, 16 << 10, 64 << 10, 512 << 10];

#[repr(C)]
struct Entry {
    at: *mut c_void,
    size: u32,
    overhead: u8,
    region: u8,
    flags: u16,
    rest: [usize; 3],
}

/// Of each heap with much of it free, what's free by size, in KB, but for
/// what the heap keeps for small blocks, which aren't told apart
fn say_free() {
    let mut all = [std::ptr::null_mut(); 256];
    let count = unsafe { GetProcessHeaps(256, all.as_mut_ptr()) } as usize;
    for &heap in &all[..count.min(256)] {
        let mut summary = Summary { size: size_of::<Summary>() as u32, ..Default::default() };
        if unsafe { HeapSummary(heap, 0, &mut summary) } == 0 || summary.committed < 2 << 20 {
            continue;
        }
        let free = free_of(heap).map(|(bytes, committed, count)| (bytes >> 10, committed >> 10, count));
        println!("  heap {heap:?}: {:.1} MB in use of {:.1}, free under 1, 4, 16, 64, 512 KB and over, KB, KB of it committed and how many: {free:?}", summary.allocated as f64 / 1048576.0, summary.committed as f64 / 1048576.0);
    }
}

/// What the process has to itself right now by kind, in MB, told apart by how
/// each allocation starts rather than by walking the heaps, which holds up all
/// that allocates. Blocks too big for a heap's segments are among `apart`,
/// `recording` bytes of which aren't the app's
pub(super) fn kinds(recording: usize) -> String {
    use windows::Win32::System::Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, MEM_IMAGE, MEM_MAPPED, MEM_PRIVATE, PAGE_GUARD, PAGE_WRITECOMBINE};
    let mut found: IdMap<usize, (u32, usize, bool, bool)> = Default::default();
    let mut info = MEMORY_BASIC_INFORMATION::default();
    let mut at = 0usize;
    while unsafe { VirtualQuery(Some(at as *const c_void), &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0 {
        let next = info.BaseAddress as usize + info.RegionSize;
        if info.State == MEM_COMMIT && info.Type != MEM_MAPPED && (info.Type == MEM_PRIVATE || info.Protect.0 & 0xcc != 0) {
            let found = found.entry(info.AllocationBase as usize).or_insert((info.Type.0, 0, false, false));
            *found = (found.0, found.1 + info.RegionSize, found.2 | (info.Protect.0 & PAGE_GUARD.0 != 0), found.3 | (info.Protect.0 & PAGE_WRITECOMBINE.0 != 0));
        }
        if next <= at {
            break;
        }
        at = next;
    }
    let mut sums: std::collections::BTreeMap<&str, usize> = Default::default();
    let mut largest = Vec::new();
    for (&base, &(kind, bytes, guarded, combined)) in &found {
        let starts = || {
            let (mut signature, mut read) = ([0u8; 24], 0);
            // Freed since, it can't be read, and says so
            unsafe { ReadProcessMemory(GetCurrentProcess(), base as *const c_void, signature.as_mut_ptr(), 24, &mut read) };
            u32::from_le_bytes(signature[16..20].try_into().unwrap())
        };
        let what = match () {
            _ if kind == MEM_IMAGE.0 => "programs' data",
            _ if guarded => "stacks",
            _ if combined => "for the GPU to read",
            _ if matches!(starts(), 0xffee_ffee | 0xddee_ddee) => "heaps",
            _ => {
                largest.push(bytes >> 20);
                "apart"
            }
        };
        *sums.entry(what).or_default() += bytes;
    }
    if let Some(apart) = sums.get_mut("apart") {
        *apart = apart.saturating_sub(recording);
    }
    largest.sort_by_key(|bytes| std::cmp::Reverse(*bytes));
    largest.truncate(12);
    format!("private {}, {sums}, apart the largest, the recording's too: {largest:?}", (private() - recording) >> 20, sums = sums.iter().map(|(what, bytes)| format!("{what} {}", bytes >> 20)).collect::<Vec<_>>().join(", "))
}

/// What the process has to itself, by what it's in, in MB: heaps, stacks,
/// what the processor writes for the GPU, programs' own data, the rest, and
/// what Windows holds for it out of sight, as for what's on the GPU
pub(super) fn say_regions(when: &str) {
    use windows::Win32::System::Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, MEM_IMAGE, MEM_MAPPED, MEM_PRIVATE, PAGE_GUARD, PAGE_WRITECOMBINE};
    let mut heaps = crate::native_renderer::fast::HashSet::default();
    let mut all = [std::ptr::null_mut(); 256];
    let count = unsafe { GetProcessHeaps(256, all.as_mut_ptr()) } as usize;
    let info_of = |at: usize| {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        (unsafe { VirtualQuery(Some(at as *const c_void), &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0).then_some(info)
    };
    let mut places = Vec::with_capacity(1 << 16);
    for &heap in &all[..count.min(256)] {
        places.push(heap as usize);
        let mut entry: Entry = unsafe { std::mem::zeroed() };
        unsafe {
            HeapLock(heap);
            while HeapWalk(heap, &mut entry) != 0 {
                if entry.flags & 1 != 0 || entry.size >= 256 << 10 {
                    if places.len() == places.capacity() {
                        break;
                    }
                    places.push(entry.at as usize);
                }
            }
            HeapUnlock(heap);
        }
    }
    heaps.extend(places.iter().filter_map(|&at| info_of(at)).map(|info| info.AllocationBase as usize));
    // Of each allocation: its kind, bytes committed and whether it's a stack
    let mut found: std::collections::BTreeMap<usize, (u32, usize, bool, bool)> = Default::default();
    let mut at = 0usize;
    while let Some(info) = info_of(at) {
        let next = info.BaseAddress as usize + info.RegionSize;
        if info.State == MEM_COMMIT && info.Type != MEM_MAPPED {
            let own = info.Type == MEM_PRIVATE || info.Protect.0 & 0xcc != 0;
            let found = found.entry(info.AllocationBase as usize).or_insert((info.Type.0, 0, false, false));
            found.1 += if own { info.RegionSize } else { 0 };
            found.2 |= info.Protect.0 & PAGE_GUARD.0 != 0;
            found.3 |= info.Protect.0 & PAGE_WRITECOMBINE.0 != 0;
        }
        if next <= at {
            break;
        }
        at = next;
    }
    let mut sums: std::collections::BTreeMap<&str, (usize, usize)> = Default::default();
    let mut apart: Vec<usize> = Vec::new();
    for (&base, &(kind, bytes, guarded, combined)) in &found {
        let what = match () {
            _ if kind == MEM_IMAGE.0 => "programs' data",
            _ if heaps.contains(&base) => "heaps",
            _ if guarded => "stacks",
            _ if combined => "for the GPU to read",
            _ => "apart",
        };
        let sum = sums.entry(what).or_default();
        *sum = (sum.0 + bytes, sum.1 + 1);
        if matches!(what, "apart" | "for the GPU to read") {
            apart.push(bytes);
        }
    }
    let mb = |bytes: usize| (bytes as f64 / 104857.6).round() / 10.0;
    let seen: usize = sums.values().map(|(bytes, _)| bytes).sum();
    let gpu = super::opening::used();
    println!("regions: {when}: private {}, out of sight {:.1}, the GPU's {gpu:?}, {}", mb(private()), private() as f64 / 1048576.0 - seen as f64 / 1048576.0, sums.iter().map(|(what, (bytes, count))| format!("{what} {} in {count}", mb(*bytes))).collect::<Vec<_>>().join(", "));
    if super::super::super::gpu_census::on() {
        println!("{}", super::super::super::gpu_census::report().lines().filter(|line| !line.starts_with("                ")).take(24).collect::<Vec<_>>().join("\n"));
    }
    let mut sizes: std::collections::BTreeMap<usize, usize> = Default::default();
    for bytes in &apart {
        *sizes.entry(*bytes >> 10).or_default() += 1;
    }
    println!("  apart, how many of which KB: {:?}", sizes.iter().rev().take(24).map(|(size, count)| format!("{count}x{size}")).collect::<Vec<_>>().join(" "));
}

/// What's free of the heaps, and what asking Windows for it back gives
fn say_compacted() {
    let mb = |[private, used, committed]: [usize; 3]| [private, used, committed].map(|bytes| (bytes as f64 / 104857.6).round() / 10.0);
    println!("heap: private, in use and committed, MB: {:?}", mb(heaps()));
    say_free();
    let mut all = [std::ptr::null_mut(); 256];
    let count = unsafe { GetProcessHeaps(256, all.as_mut_ptr()) } as usize;
    for &heap in &all[..count.min(256)] {
        unsafe { HeapCompact(heap, 0) };
    }
    println!("heap: compacted: {:?}", mb(heaps()));
    unsafe { HeapSetInformation(std::ptr::null_mut(), 3, [1u32, 0].as_ptr().cast(), 8) };
    println!("heap: optimized: {:?}", mb(heaps()));
    say_free();
}

/// What's at `at`, inlined ones first, as (function, file:line)
fn names(at: usize) -> Vec<(String, String)> {
    let process = unsafe { GetCurrentProcess() };
    // The call, not what comes after it
    let at = at as u64 - 1;
    let mut out = Vec::new();
    unsafe {
        let inlined = SymAddrIncludeInlineTrace(process, at);
        let (mut context, mut index) = (0, 0);
        if inlined == 0 || SymQueryInlineTrace(process, at, 0, at, at, &mut context, &mut index) == 0 {
            context = 0;
        }
        let contexts: Vec<u32> = if context == 0 { vec![0] } else { (0..=inlined).map(|more| context + more).collect() };
        for context in contexts {
            let mut symbol: Box<Symbol> = Box::new(std::mem::zeroed());
            (symbol.size, symbol.most) = (88, 1000);
            let mut past = 0;
            if SymFromInlineContextW(process, at, context, &mut past, &mut *symbol) == 0 {
                continue;
            }
            let name = String::from_utf16_lossy(&symbol.name[..symbol.length.min(1000) as usize]);
            let mut line: Line = std::mem::zeroed();
            line.size = size_of::<Line>() as u32;
            let mut past = 0;
            let place = if SymGetLineFromInlineContextW(process, at, context, 0, &mut past, &mut line) != 0 {
                let mut length = 0;
                while *line.file.add(length) != 0 {
                    length += 1;
                }
                let file = String::from_utf16_lossy(std::slice::from_raw_parts(line.file, length));
                format!("{}:{}", file.replace('\\', "/"), line.number)
            } else {
                String::new()
            };
            out.push((name, place));
        }
    }
    if out.is_empty() {
        let module = modules().into_iter().filter(|&module| module as u64 <= at).max();
        let mut name = [0u16; 128];
        let length = module.map_or(0, |module| unsafe { K32GetModuleBaseNameW(process, module, name.as_mut_ptr(), 128) });
        out.push((String::from_utf16_lossy(&name[..length as usize]), String::new()));
    }
    out
}

/// Bytes and how many of each place now
pub(super) fn now() -> Vec<(usize, i64, i64)> {
    ALL.iter().enumerate().filter(|(_, place)| place.hash.load(Ordering::Relaxed) != 0).map(|(at, place)| (at, place.bytes.load(Ordering::Relaxed), place.count.load(Ordering::Relaxed))).collect()
}

fn held() -> i64 {
    TOTAL.load(Ordering::Relaxed)
}

/// Who had what's free amid the small blocks of the process's heap last, and
/// who has what's left between, which keeps Windows from taking it back
fn holes() -> [Vec<(usize, i64, i64)>; 2] {
    /// What Windows gives back at once, or about it
    const PART: usize = 16 << 10;
    WITHIN.set(true);
    let mut free: Vec<(usize, usize)> = Vec::with_capacity(4 << 20);
    let mut heaps = [std::ptr::null_mut(); 256];
    unsafe { GetProcessHeaps(256, heaps.as_mut_ptr()) };
    let mut entry: Entry = unsafe { std::mem::zeroed() };
    unsafe {
        HeapLock(heaps[0]);
        while HeapWalk(heaps[0], &mut entry) != 0 && free.len() < free.capacity() {
            if entry.flags & 0b111 == 0 && (entry.size as usize) < PART {
                free.push((entry.at as usize, entry.size as usize));
            }
        }
        HeapUnlock(heaps[0]);
    }
    println!("heap: {:.1} MB free in {} blocks under 16 KB", free.iter().map(|(_, size)| size).sum::<usize>() as f64 / 1048576.0, free.len());
    let mut by = [IdMap::<usize, (i64, i64)>::default(), IdMap::default()];
    let mut parts = IdMap::<usize, i64>::default();
    let gone = GONE.lock().unwrap();
    for &(at, size) in &free {
        *parts.entry(at / PART).or_default() += size as i64;
        if let Some(&(place, bytes)) = gone.get(&at) {
            let had = by[0].entry(place as usize).or_default();
            *had = (had.0 + bytes as i64, had.1 + 1);
        }
    }
    drop(gone);
    // What's free of each part, shared by what's left in it
    let mut left = IdMap::<usize, Vec<u32>>::default();
    for shard in HELD.iter() {
        for (at, held) in shard.lock().unwrap().iter().filter(|(_, held)| held.bytes < 2 * PART as u64) {
            left.entry(at / PART).or_default().push(held.place);
        }
    }
    let mut unknown = 0;
    for (part, bytes) in parts {
        match left.get(&part) {
            Some(places) => for &place in places {
                let has = by[1].entry(place as usize).or_default();
                *has = (has.0 + bytes / places.len() as i64, has.1 + 1);
            },
            None => unknown += bytes,
        }
    }
    println!("heap: {:.1} MB of it with no one known beside", unknown as f64 / 1048576.0);
    let all = by.map(|by| by.into_iter().map(|(place, (bytes, count))| (place, bytes, count)).collect());
    WITHIN.set(false);
    all
}

/// The places `held` are from, by the steps of ours that led there, or by
/// what else asked for it
fn who(held: &[(usize, i64, i64)], known: &mut IdMap<usize, Vec<(String, String)>>) -> Vec<(i64, i64, String)> {
    let mut by: crate::native_renderer::fast::HashMap<String, (i64, i64)> = Default::default();
    for &(place, bytes, count) in held.iter().filter(|(_, bytes, _)| *bytes != 0) {
        let mut ours = Vec::new();
        let mut first = String::new();
        for frame in ALL[place].frames.iter().map(|frame| frame.load(Ordering::Relaxed)).take_while(|frame| *frame != 0) {
            for (name, file) in known.entry(frame).or_insert_with(|| names(frame)) {
                let short = |name: &str| name.rsplit("::").take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("::").chars().take(60).collect::<String>();
                if name.contains("Fixture::open") {
                    ours = vec!["the recording".into()];
                } else if let Some((_, file)) = file.split_once("native_renderer/") {
                    if !file.starts_with("render/visual/memory.rs") && !file.starts_with("render/visual/heap.rs") {
                        ours.push(format!("{} {file}", short(name)));
                    }
                } else if first.is_empty() && ours.is_empty() {
                    let rust = ["/library/", "/rustc/", "/hashbrown", "alloc::", "core::", "std::", "hashbrown::"].iter().any(|std| file.contains(std) || name.starts_with(std) || name.contains("alloc::") || name.contains("raw_vec"));
                    let windows = ["malloc", "calloc", "realloc", "operator new", "_malloc", "_calloc", "_realloc", "sk_malloc", "__rust", "ucrtbase"].iter().any(|own| name.starts_with(own));
                    if !rust && !windows {
                        first = short(name);
                    }
                }
            }
        }
        let steps = std::env::var("LIGMA_VISUAL_STEPS").ok().and_then(|steps| steps.parse().ok()).unwrap_or(3);
        ours.truncate(steps);
        if ours.iter().any(|step| step == "the recording") {
            continue;
        }
        let entry = by.entry(format!("{first} | {}", ours.join(" < "))).or_default();
        *entry = (entry.0 + bytes, entry.1 + count);
    }
    let mut by: Vec<_> = by.into_iter().map(|(what, (bytes, count))| (bytes, count, what)).collect();
    by.sort_by_key(|(bytes, ..)| std::cmp::Reverse(*bytes));
    by
}

/// What was let go of on the GPU since `began`, with `LIGMA_NATIVE_CENSUS=1`.
/// NVIDIA's driver holds on to it for 3 s, up to some 250 MB, for what's made
/// next that's as big
fn say_gone(began: Instant) {
    const HELD: Duration = Duration::from_secs(3);
    let gone = super::super::super::gpu_census::GONE.lock().unwrap().take().unwrap_or_default();
    let by = |some: &[(Instant, u64, String, (u64, u32))]| {
        let mut by: crate::native_renderer::fast::HashMap<&str, (u64, usize, u64)> = Default::default();
        for (_, bytes, what, _) in some {
            let sum = by.entry(what).or_default();
            *sum = (sum.0 + bytes, sum.1 + 1, sum.2.max(*bytes));
        }
        let mut by: Vec<_> = by.into_iter().filter(|(_, (bytes, ..))| *bytes >= 4 << 20).collect();
        by.sort_by_key(|(_, (bytes, ..))| std::cmp::Reverse(*bytes));
        by.iter().map(|(what, (bytes, count, most))| format!("{what} {} in {count}, up to {}", bytes >> 20, most >> 20)).collect::<Vec<_>>().join("; ")
    };
    println!("gone: {} MB in all: {}", gone.iter().map(|one| one.1).sum::<u64>() >> 20, by(&gone));
    let mut from = 0;
    let most = (0..gone.len()).map(|to| {
        while gone[to].0 - gone[from].0 > HELD {
            from += 1;
        }
        (gone[from..=to].iter().map(|one| one.1).sum::<u64>(), from, to)
    }).max();
    if let Some((bytes, from, to)) = most {
        println!("gone: most within 3 s, {} MB by {:.1} s: {}", bytes >> 20, (gone[to].0 - began).as_secs_f64(), by(&gone[from..=to]));
    }
    for second in 0..(gone.last().map_or(0, |one| (one.0 - began).as_secs() + 1)) {
        let part: Vec<_> = gone.iter().filter(|one| (one.0 - began).as_secs() == second).cloned().collect();
        println!("gone: in second {second}, {} MB: {}", part.iter().map(|one| one.1).sum::<u64>() >> 20, by(&part));
    }
    let mut big: Vec<_> = gone.iter().filter(|one| one.1 >= 12 << 20).collect();
    big.sort_by_key(|one| one.0);
    for (at, bytes, what, size) in big {
        println!("gone: {:.2} s, {} MB, {size:?}, {what}", (*at - began).as_secs_f64(), bytes >> 20);
    }
}

/// Bytes the graphics driver has committed of the block it takes what it
/// needs from, reserved whole as it starts
pub(super) fn drivers() -> usize {
    blocks().iter().filter(|(_, [reserved, ..])| *reserved >= 1 << 30 && *reserved < 2 << 30).map(|(_, [_, committed, _])| *committed).sum()
}

#[test]
#[ignore = "only says what it takes"]
fn heap() {
    let Ok(own) = std::env::var("LIGMA_VISUAL_OWN") else { return };
    let parts: Vec<&str> = own.split('|').collect();
    let at = |index: usize| parts[index].parse::<f64>().unwrap();
    let look = Look::new(at(1), at(2), at(3), (1920, 1080));
    let counting = std::env::var_os("LIGMA_VISUAL_WHO").is_some();
    FETCHES.store(super::super::FETCHES_LEAST, Ordering::Relaxed);
    PACE.store(std::env::var("LIGMA_VISUAL_PACE").ok().and_then(|pace| pace.parse().ok()).unwrap_or(0), Ordering::Relaxed);
    let asleep = std::env::var("LIGMA_VISUAL_ASLEEP").ok().and_then(|seconds| seconds.parse().ok()).unwrap_or(6);
    let mut seen = Vec::new();
    let held_pages = Mutex::new(Vec::new());
    if counting {
        LazyLock::force(&REAL);
        LazyLock::force(&HELD);
        hook();
        ON.store(true, Ordering::SeqCst);
    }
    // Frames the app recorded with LIGMA_NATIVE_RECORD, of the same page
    let recorded = recorded().map(|mut frames| {
        // Only so many of its whole scenes, the last ones
        match std::env::var("LIGMA_VISUAL_WHOLE").ok().and_then(|whole| whole.parse::<usize>().ok()) {
            Some(most) => {
                let mut whole = 0;
                let from = frames.iter().filter(|body| super::stage::header(body)["mode"] == 0).count().saturating_sub(most);
                frames.retain(|body| {
                    let is = super::stage::header(body)["mode"] == 0;
                    whole += is as usize;
                    !is || whole > from
                });
                frames
            }
            None => frames,
        }
    });
    let empty = heaps();
    open(parts[0], true, |open| {
        let fixture = open.fixture.clone();
        let stage = open.tab();
        std::thread::sleep(Duration::from_secs(2));
        if counting {
            // The GPU driver's there by now
            hook();
        }
        // All but the recording, which the app doesn't have
        let recording = fixture.size();
        let first = empty.map(|bytes| bytes + recording);
        let mb = |bytes: usize, before: usize| (bytes as f64 - before as f64) / 1048576.0;
        let say = |what: &str, most: usize| {
            let now = heaps();
            say_regions(what);
            // A script that looks at the process from outside, given its id
            if let Some(script) = std::env::var_os("LIGMA_VISUAL_WALK") {
                let said = std::process::Command::new("python").arg(script).arg(std::process::id().to_string()).output();
                println!("{}", said.map(|said| String::from_utf8_lossy(&said.stdout).into_owned()).unwrap_or_default());
            }
            if counting {
                held_pages.lock().unwrap().push((what.to_string(), pages()));
            }
            println!("heap: {what}: private {:.1}, heaps {:.1} in use, {:.1} committed, most private {:.1} MB", mb(now[0], first[0]), mb(now[1], first[1]), mb(now[2], first[2]), mb(most, first[0]));
        };
        say("nothing open", 0);
        if counting {
            seen.push(("nothing open".into(), now()));
        }
        // Runs `act` as the most there is meanwhile is looked for
        let images = || stats().lock().unwrap().image_bytes;
        let most_images = AtomicUsize::new(0);
        let watch = |what: &str, seen: &mut Vec<(String, Vec<(usize, i64, i64)>)>, act: &mut dyn FnMut()| {
            let (stop, most) = (AtomicBool::new(false), AtomicUsize::new(0));
            PASSES.lock().unwrap().clear();
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    let mut peak = (0, Vec::new());
                    let mut ats: std::collections::VecDeque<f64> = std::env::var("LIGMA_VISUAL_AT").unwrap_or_default().split(',').filter_map(|at| at.parse().ok()).collect();
                    let mut highest = (0, String::new(), Vec::new());
                    let (mut card, mut on_card) = (0, String::new());
                    let (began, mut said) = (Instant::now(), Instant::now());
                    let each = std::env::var_os("LIGMA_VISUAL_EACH").is_some();
                    while !stop.load(Ordering::Relaxed) {
                        let private = private();
                        most.fetch_max(private, Ordering::Relaxed);
                        most_images.fetch_max(images(), Ordering::Relaxed);
                        if private > highest.0 + (16 << 20) {
                            let at = began.elapsed().as_secs_f64();
                            highest = (private, format!("at {at:.2} s, on the GPU {:?}, {}", super::opening::used(), kinds(recording)), if counting { pages() } else { Vec::new() });
                        }
                        let used = super::opening::used().0;
                        if used > card + 8 {
                            let report = if each { super::super::super::gpu_census::report() } else { String::new() };
                            (card, on_card) = (used, format!("at {:.2} s, {used} MB: {}\n{report}", began.elapsed().as_secs_f64(), super::opening::by_purpose()));
                        }
                        if each && said.elapsed() > Duration::from_millis(200) {
                            said = Instant::now();
                            let images = [&HOLDS[0], &super::zooming::COMING].map(|held| held.load(Ordering::Relaxed) >> 20);
                            println!("  {:.2} s: on the GPU {:?}, images there and not taken in yet {images:?}, {}", began.elapsed().as_secs_f64(), super::opening::used(), kinds(recording).split(", apart the").next().unwrap());
                            println!("      {}", super::opening::by_purpose());
                        }
                        if let Some(at) = ats.pop_front_if(|at| counting && began.elapsed().as_secs_f64() >= *at) {
                            seen.push((format!("{what}, after {at} s"), now()));
                        }
                        if counting && held() > peak.0 + (2 << 20) {
                            peak = (held(), now());
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    println!("heap: most while {what}, MB: {}", highest.1);
                    println!("heap: most on the GPU while {what}, {on_card}");
                    if counting {
                        seen.push((format!("most while {what}"), peak.1));
                        held_pages.lock().unwrap().push((format!("most while {what}"), highest.2));
                    }
                });
                act();
                stop.store(true, Ordering::Relaxed);
            });
            let mut passes: Vec<f64> = PASSES.lock().unwrap().iter().copied().filter(|took| *took >= 0.5).collect();
            passes.sort_by(f64::total_cmp);
            let part = |part: f64| passes.get(((passes.len().max(1) - 1) as f64 * part) as usize).copied().unwrap_or(0.0);
            println!("heap: {what}: {} passes, {:.0} ms in all, p50 {:.2} p95 {:.2} p99 {:.2}", passes.len(), passes.iter().sum::<f64>(), part(0.5), part(0.95), part(0.99));
            most.load(Ordering::Relaxed)
        };
        let (began, busy, here) = (Instant::now(), super::steady::cpu_time(), UPLOADED_HERE.load(Ordering::Relaxed));
        let threads = super::steady::threads();
        let mut shown = Duration::ZERO;
        super::super::super::gpu_census::GONE.lock().unwrap().replace(Vec::new());
        RAN.store(0, Ordering::Relaxed);
        let most = watch("opening", &mut seen, &mut || {
            // What the app was sent as it opened the page, as far apart,
            // but for waits of over a second
            if let Some(recorded) = &recorded {
                let at = |body: &[u8]| super::stage::header(body)["at"].as_f64().unwrap_or(0.0);
                let mut last = at(&recorded[0]);
                for body in recorded {
                    std::thread::sleep(Duration::from_secs_f64(((at(body) - last) / 1000.0).clamp(0.0, 1.0)));
                    last = at(body);
                    stage.send(body, |_| {});
                }
                // An image that wasn't recorded may be waited for for good
                for till in [Till::Drawn, Till::Still] {
                    if stage.ask(till).recv_timeout(Duration::from_secs(40)).is_err() {
                        println!("heap: not at rest after 40 s");
                        break;
                    }
                    if shown.is_zero() {
                        shown = began.elapsed();
                    }
                }
                return;
            } else {
                stage.send(&fixture.frames[0], |header| look.put(header));
            }
            stage.rest(Till::Drawn);
            shown = began.elapsed();
            stage.rest(Till::Still);
        });
        println!(
            "heap: drawn after {:.2} s, still after {:.2} s, {:.2} s of the processor, {} images copied to the GPU as they were drawn",
            shown.as_secs_f64(),
            began.elapsed().as_secs_f64(),
            super::steady::cpu_time() - busy,
            UPLOADED_HERE.load(Ordering::Relaxed) - here
        );
        say_gone(began);
        // In seconds rather than processors
        println!("heap: opening took of each thread: {}", super::steady::busiest(&threads, Duration::from_secs(1)));
        std::thread::sleep(RESTS);
        say("open, at rest", most);
        println!("heap: effects ran {} times, images take {:.1} MB at rest, {:.1} at most", RAN.load(Ordering::Relaxed), images() as f64 / 1048576.0, most_images.load(Ordering::Relaxed) as f64 / 1048576.0);
        if counting {
            seen.push(("open, at rest".into(), now()));
            let [had, beside] = holes();
            seen.push(("at rest, who had what's free last".into(), had));
            seen.push(("at rest, who's beside what's free".into(), beside));
        }
        if std::env::var_os("LIGMA_VISUAL_OPENED").is_some() {
            return;
        }
        let most = watch("on tour", &mut seen, &mut || {
            if recorded.is_some() {
                return;
            }
            let began = Instant::now();
            let mut next = began;
            while next - began < Duration::from_secs(8) {
                if let Some(look) = super::steady::moved(look, (next - began).as_secs_f64()) {
                    stage.look(look);
                }
                next += Duration::from_millis(5);
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
            }
            stage.rest(Till::Still);
        });
        std::thread::sleep(RESTS);
        say("after a tour", most);
        if counting {
            seen.push(("after a tour".into(), now()));
        }
        stage.sleep();
        std::thread::sleep(Duration::from_secs(asleep));
        say("asleep", 0);
        if counting {
            seen.push(("asleep".into(), now()));
            let [had, beside] = holes();
            seen.push(("asleep, who had what's free last".into(), had));
            seen.push(("asleep, who's beside what's free".into(), beside));
        }
        // The same page in another tab, gone over, then closed, as many times
        // as LIGMA_VISUAL_TABS says
        let tabs = std::env::var("LIGMA_VISUAL_TABS").ok().and_then(|tabs| tabs.parse().ok()).unwrap_or(0);
        let (first, last) = stage.here();
        for number in 1..=tabs {
            let other = format!("other {number}");
            stage.tab(&other).send(&fixture.frames[0], |header| look.put(header));
            stage.rest(Till::Still);
            for step in 0..400 {
                if let Some(look) = super::steady::moved(look, step as f64 / 100.0) {
                    stage.look(look);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            stage.rest(Till::Still);
            stage.back(first.clone(), last.clone());
            stage.look(look);
            stage.closed(&other);
            stage.rest(Till::Still);
            std::thread::sleep(RESTS);
            stage.sleep();
            std::thread::sleep(Duration::from_secs(asleep));
            say(&format!("asleep, {number} more tabs closed"), 0);
        }
        ON.store(false, Ordering::SeqCst);
        if std::env::var_os("LIGMA_VISUAL_FREE").is_some() {
            say_compacted();
        }
    });
    if counting {
        say_who(seen);
        let mut known = IdMap::default();
        for (when, held) in held_pages.into_inner().unwrap() {
            say_pages(&when, &held, &mut known);
        }
    }
}

/// What stays of files opened in a tab beside one that rests and closed again:
/// `LIGMA_VISUAL_VISITS` times, or 30, `LIGMA_VISUAL_SCENES="kept other"`, with
/// `LIGMA_VISUAL_WHO=1` for who holds what there's more of and
/// `LIGMA_VISUAL_OWN` as in `heap` for the one that rests
#[test]
#[ignore = "only says what it takes"]
fn visits() {
    let given = |name: &str, or: &str| std::env::var(name).unwrap_or(or.into());
    let count: usize = given("LIGMA_VISUAL_VISITS", "30").parse().unwrap();
    let scenes = given("LIGMA_VISUAL_SCENES", "dense interface");
    let (kept, other) = scenes.split_once(' ').unwrap();
    let file = |name: &str| super::stage::Fixture::open(&super::data().join(format!("scenes/{name}.zip")));
    // The one that rests can be a recording of your own, as `heap` has it
    let own = std::env::var("LIGMA_VISUAL_OWN").ok();
    let own: Option<Vec<&str>> = own.as_ref().map(|own| own.split('|').collect());
    let kept_file = own.as_ref().map_or_else(|| file(kept), |own| super::stage::Fixture::open(&super::data().join(format!("{}.zip", own[0]))));
    let other_file = file(other);
    let look = |name: &str| match &own {
        Some(own) if name == kept => Look::new(own[1].parse().unwrap(), own[2].parse().unwrap(), own[3].parse().unwrap(), (1600, 1000)),
        _ => Look { size: (1600, 1000), ..super::scenes::first(name) },
    };
    super::close();
    let counting = counts();
    let mut stage = super::Stage::open(&kept_file.with(&[other_file.clone()]), true, None);
    stage.tab("kept").send(&kept_file.frames[0], |header| look(kept).put(header));
    stage.still();
    let (tab, last) = stage.here();
    if counting {
        hook();
    }
    let rests = |stage: &super::Stage| {
        for _ in 0..12 {
            stage.later(Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(250));
        }
    };
    let mut before: Option<(usize, Vec<(usize, i64, i64)>, Vec<(&str, usize)>)> = None;
    let mut last_used = 0;
    for visit in 0..=count {
        if visit > 0 {
            let name = format!("other {visit}");
            stage.tab(&name).send(&other_file.frames[0], |header| look(other).put(header));
            stage.still();
            stage.back(tab.clone(), last.clone());
            stage.look(look(kept));
            stage.closed(&name);
            stage.still();
        }
        rests(&stage);
        let [private, used, committed] = heaps();
        last_used = used;
        println!("visits: after {visit}: {} KB of the heap in use, {} KB committed, private {} MB, {:?} MB on the GPU, driver {} MB", used >> 10, committed >> 10, private >> 20, super::opening::used(), drivers() >> 20);
        if visit == count / 3 {
            before = Some((used, if counting { now() } else { Vec::new() }, stage.sizes()));
        }
    }
    let (used, held, sizes) = before.unwrap();
    println!("visits: {} KB more a visit over the last {}", (last_used as f64 - used as f64) / 1024.0 / (count - count / 3) as f64, count - count / 3);
    for ((what, was), (_, is)) in sizes.iter().zip(stage.sizes()).filter(|((_, was), (_, is))| was != is) {
        println!("visits: {what}: {was}, then {is}");
    }
    if counting {
        say_grown(&held);
    }
}

/// What stays of tabs' webviews, opened beside one that rests and closed again
/// as in Ligma itself, on an empty page, in a window that's never shown, with
/// settings and a WebView2 profile of their own: `LIGMA_VISUAL_VISITS` times, or
/// 30, with `LIGMA_VISUAL_WHO=1` for who holds what there's more of, and
/// `LIGMA_VISUAL_PLAIN=1` for webviews with nothing of Ligma's
#[test]
#[ignore = "only says what it takes"]
fn webviews() {
    let count: usize = std::env::var("LIGMA_VISUAL_VISITS").map_or(30, |count| count.parse().unwrap());
    let plain = std::env::var_os("LIGMA_VISUAL_PLAIN").is_some();
    let mut context = tauri::generate_context!();
    context.config_mut().identifier = "dev.ligma.visits".into();
    let app = tauri::Builder::default().runtime(crate::engine()).any_thread().build(context).unwrap();
    let handle = app.handle().clone();
    let settings = crate::settings::load(&handle);
    crate::appearance::init(&handle, &settings);
    tauri::Manager::manage(&handle, crate::tabs::Tabs::new(&settings));
    tauri::window::WindowBuilder::new(&handle, crate::tabs::MAIN).visible(false).inner_size(1200.0, 800.0).build().unwrap();
    std::thread::spawn(move || {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let blank: tauri::Url = "about:blank".parse().unwrap();
            crate::tabs::open(&handle, blank.clone()).unwrap();
            std::thread::sleep(Duration::from_secs(3));
            let counting = counts();
            if counting {
                hook();
            }
            let mut before = None;
            let mut last_used = 0;
            for visit in 0..=count {
                if visit > 0 && plain {
                    let window = tauri::Manager::get_window(&handle, crate::tabs::MAIN).unwrap();
                    let webview = tauri::webview::WebviewBuilder::new(format!("plain-{visit}"), tauri::WebviewUrl::External(blank.clone()));
                    let webview = window.add_child(webview.bounds(tauri::Rect { position: tauri::LogicalPosition::new(0.0, 0.0).into(), size: tauri::LogicalSize::new(1200.0, 760.0).into() })).unwrap();
                    std::thread::sleep(Duration::from_millis(900));
                    webview.close().unwrap();
                    drop(webview);
                    std::thread::sleep(Duration::from_millis(600));
                } else if visit > 0 {
                    crate::tabs::open(&handle, blank.clone()).unwrap();
                    std::thread::sleep(Duration::from_millis(900));
                    crate::tabs::close(&handle, visit as u32).unwrap();
                    std::thread::sleep(Duration::from_millis(600));
                }
                let [private, used, committed] = heaps();
                last_used = used;
                println!("webviews: after {visit}: {} KB of the heap in use, {} KB committed, private {} KB, {} webviews", used >> 10, committed >> 10, private >> 10, tauri::Manager::webviews(&handle).len());
                if visit == count / 3 {
                    before = Some((used, if counting { now() } else { Vec::new() }));
                }
            }
            let (used, held) = before.unwrap();
            println!("webviews: {:.1} KB more a visit over the last {}", (last_used as f64 - used as f64) / 1024.0 / (count - count / 3) as f64, count - count / 3);
            if counting {
                say_grown(&held);
            }
        }));
        println!("webviews: {}", if done.is_ok() { "done" } else { "failed" });
        handle.exit(0);
    });
    app.run_return(|_, _| {});
}

/// With `LIGMA_VISUAL_WHO=1`, what's allocated is counted from here on
pub(super) fn counts() -> bool {
    let counting = std::env::var_os("LIGMA_VISUAL_WHO").is_some();
    if counting {
        LazyLock::force(&REAL);
        LazyLock::force(&HELD);
        hook();
        ON.store(true, Ordering::SeqCst);
    }
    counting
}

/// Says who holds more now than `before`, what `now` said then
pub(super) fn say_grown(before: &[(usize, i64, i64)]) {
    ON.store(false, Ordering::SeqCst);
    let was: IdMap<usize, (i64, i64)> = before.iter().map(|&(place, bytes, count)| (place, (bytes, count))).collect();
    let grown: Vec<_> = now().into_iter().map(|(place, bytes, count)| (place, was.get(&place).copied().unwrap_or_default(), bytes, count)).map(|(place, was, bytes, count)| (place, bytes - was.0, count - was.1)).collect();
    symbols();
    println!("heap: {} KB more", grown.iter().map(|(_, bytes, _)| bytes).sum::<i64>() >> 10);
    for (bytes, count, what) in who(&grown, &mut IdMap::default()).iter().take_while(|(bytes, ..)| *bytes > 12 << 10).take(40) {
        println!("  {:7} KB {count:>8}  {what}", bytes >> 10);
    }
}

pub(super) fn symbols() {
    unsafe {
        // Only what's asked about, with lines and names as they were written
        SymSetOptions(0x2 | 0x4 | 0x10);
        // Beside the program, or where it was built
        let beside = std::env::current_exe().unwrap().parent().unwrap().display().to_string();
        let path: Vec<u16> = format!("{beside};{}/target/debug/deps\0", env!("CARGO_MANIFEST_DIR")).encode_utf16().collect();
        SymInitializeW(GetCurrentProcess(), path.as_ptr(), 1);
        SymRefreshModuleList(GetCurrentProcess());
    }
}

/// Says who holds what of each of `seen`
fn say_who(seen: Vec<(String, Vec<(usize, i64, i64)>)>) {
    symbols();
    let mut known = IdMap::default();
    for (when, held) in seen {
        let by = who(&held, &mut known);
        println!("\nheap: {when}: {:.1} MB", by.iter().map(|(bytes, ..)| bytes).sum::<i64>() as f64 / 1048576.0);
        for (bytes, count, what) in by.iter().take_while(|(bytes, ..)| *bytes > 300 << 10).take(70) {
            println!("  {:7.1} MB {count:>8}  {what}", *bytes as f64 / 1048576.0);
        }
    }
}

/// Of the page's data and what's worked out of it to draw it alone, which
/// needs no GPU
#[test]
#[ignore = "only says what it takes"]
fn scene() {
    use super::super::super::rt::Schema;
    use super::super::super::tree::{Frame, Tree};
    use super::super::super::vello::{Encoder, Paths};
    let Ok(own) = std::env::var("LIGMA_VISUAL_OWN") else { return };
    let fixture = super::Fixture::open(&super::data().join(format!("{}.zip", own.split('|').next().unwrap())));
    LazyLock::force(&REAL);
    LazyLock::force(&HELD);
    if std::env::var_os("LIGMA_VISUAL_WHO").is_some() {
        hook();
        ON.store(true, Ordering::SeqCst);
    }
    let mut before = heaps();
    let mut say = |what: &str| {
        let now = heaps();
        println!("heap: {what}: {:+.1} MB in use, {:+.1} committed", (now[1] as f64 - before[1] as f64) / 1048576.0, (now[2] as f64 - before[2] as f64) / 1048576.0);
        before = now;
    };
    let began = Instant::now();
    let frame = Frame::parse(fixture.frames[0].clone()).unwrap();
    say("the frame");
    let mut tree = Tree::new(Schema::current());
    tree.apply(&frame).unwrap();
    println!("heap: taken in after {:.0} ms", began.elapsed().as_secs_f64() * 1000.0);
    say("the tree");
    drop(frame);
    say("without the frame");
    let began = Instant::now();
    let units = tree.units().0;
    println!("heap: {} units after {:.0} ms", units.len(), began.elapsed().as_secs_f64() * 1000.0);
    say("units");
    let mut seen = vec![("the tree and units".to_string(), now())];
    let (images, paths) = (Default::default(), Paths::default());
    let began = Instant::now();
    let mut encoder = Encoder::worker(&tree, &images, &paths, true, 4000, 4000);
    encoder.px = Some(0.01875);
    let drawn: Vec<_> = units.iter().map(|unit| encoder.fragment(&unit.place, (unit.bounds.left, unit.bounds.top), -5)).collect();
    drop(encoder);
    println!("heap: {} encoded after {:.0} ms", drawn.len(), began.elapsed().as_secs_f64() * 1000.0);
    say("encoded");
    seen.push(("encoded too".into(), now()));
    ON.store(false, Ordering::SeqCst);
    println!("heap: {} bytes a node, {} a paint, {} a path", size_of::<super::super::super::rt::Node>(), size_of::<super::super::super::rt::Paint>(), size_of::<super::super::super::rt::Path>());
    if seen.iter().any(|(_, held)| !held.is_empty()) {
        say_who(seen);
    }
}

/// Images decoded by as many threads as the app does while a scene's taken
/// in and encoded, and what that leaves, which needs no GPU
#[test]
#[ignore = "only says what it takes"]
fn decoding() {
    use super::super::super::run;
    use super::super::super::rt::Schema;
    use super::super::super::tree::{Frame, Tree};
    use super::super::super::vello::{Encoder, Paths};
    let Ok(own) = std::env::var("LIGMA_VISUAL_OWN") else { return };
    let fixture = super::Fixture::open(&super::data().join(format!("{}.zip", own.split('|').next().unwrap())));
    let images = fixture.images();
    let (next, stop, most) = (AtomicUsize::new(0), AtomicBool::new(false), AtomicUsize::new(0));
    let first = heaps();
    let began = Instant::now();
    let (tree, drawn, took) = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                most.fetch_max(private(), Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        let threads: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    let mut took = Duration::ZERO;
                    while let Some(bytes) = images.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let at = Instant::now();
                        for width in [2000.0, 200.0] {
                            let _ = std::hint::black_box(run::ready(bytes, width, None));
                        }
                        took += at.elapsed();
                    }
                    took
                })
            })
            .collect();
        let mut tree = Tree::new(Schema::current());
        tree.apply(&Frame::parse(fixture.frames[0].clone()).unwrap()).unwrap();
        let mut drawn = Vec::new();
        for level in [-6, -5, -4] {
            let (had, paths) = (Default::default(), Paths::default());
            let mut encoder = Encoder::worker(&tree, &had, &paths, true, 4000, 4000);
            encoder.px = Some(2f32.powi(level));
            drawn = tree.units().0.iter().map(|unit| encoder.fragment(&unit.place, (unit.bounds.left, unit.bounds.top), level)).collect::<Vec<_>>();
        }
        let took: Duration = threads.into_iter().map(|thread| thread.join().unwrap()).sum();
        stop.store(true, Ordering::Relaxed);
        (tree, drawn, took)
    });
    let now = heaps();
    let mb = |at: usize| (now[at] as f64 - first[at] as f64) / 1048576.0;
    println!("heap: {} images decoded in {:.2} s, {:.2} s of the processor, private {:.0} MB more at most, then {:.0}, heaps {:.0} in use of {:.0}", images.len(), began.elapsed().as_secs_f64(), took.as_secs_f64(), (most.load(Ordering::Relaxed) as f64 - first[0] as f64) / 1048576.0, mb(0), mb(1), mb(2));
    say_compacted();
    drop((drawn, tree));
}

/// What each part of the renderer takes before anything's drawn
#[test]
#[ignore = "only says what it takes"]
fn starting() {
    use super::super::super::{effect_host::Host, present::Device, uploads::Uploads, vello};
    use super::super::Gpu;
    std::thread::sleep(Duration::from_millis(300));
    say_regions("nothing");
    let device = Device::open().unwrap();
    std::thread::sleep(Duration::from_millis(600));
    say_regions("the GPU's opened");
    let mut gpu = Gpu::new(&device, 64, 64).unwrap();
    std::thread::sleep(Duration::from_millis(600));
    say_regions("Skia's and Vello's devices");
    let opened = gpu.vello.take();
    let at = Instant::now();
    let made = vello::start(&gpu.device, gpu.adapters.vello.clone(), opened).recv().unwrap().unwrap();
    println!("Vello started in {:.0} ms", at.elapsed().as_secs_f64() * 1e3);
    std::thread::sleep(Duration::from_millis(1500));
    say_regions("Vello");
    let uploads = Uploads::default();
    uploads.start(&gpu.device);
    let info = skia_safe::ImageInfo::new((256, 256), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
    let image = skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&vec![9; 256 * 1024]), 1024).unwrap();
    let mut img = super::super::Img { image, original: (256, 256), area: None, opaque: false, stale: false, uploaded: None, known: None, cell: None };
    uploads.upload(&mut img);
    std::thread::sleep(Duration::from_millis(300));
    say_regions("copying images");
    uploads.rest();
    std::thread::sleep(Duration::from_millis(600));
    say_regions("not copying them");
    for _ in 0..2 {
        let host = Host::new(device.adapters.effects.as_ref().unwrap()).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        say_regions("effects");
        drop(host);
        std::thread::sleep(Duration::from_millis(600));
        say_regions("no effects");
    }
    drop((made, img));
}

/// What the process itself takes for 64 MB of the GPU's memory made in each
/// of the ways there are
#[test]
#[ignore = "only says what it takes"]
fn backing() {
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    let device: ID3D12Device = super::super::Device::open().unwrap().device;
    println!("backing: open, {}", kinds(0));
    let texture = |flags: i32, side: u64| D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: side,
        Height: side as u32,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAGS(flags),
        ..Default::default()
    };
    let buffer = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: 64 << 20,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let (target, writable, at_once) = (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET.0, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0, D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS.0);
    let default = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let custom = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_CUSTOM, CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE, MemoryPoolPreference: D3D12_MEMORY_POOL_L1, ..Default::default() };
    let committed = |what: D3D12_RESOURCE_DESC, heap: D3D12_HEAP_PROPERTIES, flags: i32| {
        let mut made: Option<ID3D12Resource> = None;
        unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAGS(flags), &what, D3D12_RESOURCE_STATE_COMMON, None, &mut made) }.ok()?;
        made?.cast::<ID3D12Pageable>().ok()
    };
    let heap = |properties: D3D12_HEAP_PROPERTIES, flags: i32, size: u64| {
        let mut made: Option<ID3D12Heap> = None;
        unsafe { device.CreateHeap(&D3D12_HEAP_DESC { SizeInBytes: size, Properties: properties, Alignment: 0, Flags: D3D12_HEAP_FLAGS(flags) }, &mut made) }.ok()?;
        made?.cast::<ID3D12Pageable>().ok()
    };
    type Make<'a> = Box<dyn Fn() -> Vec<Option<ID3D12Pageable>> + 'a>;
    let ways: Vec<(&str, Make)> = vec![
        ("a texture", Box::new(|| vec![committed(texture(0, 4096), default, 0)])),
        ("a target", Box::new(|| vec![committed(texture(target, 4096), default, 0)])),
        ("a target used at once", Box::new(|| vec![committed(texture(target | at_once, 4096), default, 0)])),
        ("one shared", Box::new(|| vec![committed(texture(target | at_once | writable, 4096), default, D3D12_HEAP_FLAG_SHARED.0)])),
        ("one written", Box::new(|| vec![committed(texture(writable, 4096), default, 0)])),
        ("16 targets", Box::new(|| (0..16).map(|_| committed(texture(target, 1024), default, 0)).collect())),
        ("a texture not zeroed", Box::new(|| vec![committed(texture(0, 4096), default, 0x1000)])),
        ("a target not zeroed", Box::new(|| vec![committed(texture(target, 4096), default, 0x1000)])),
        ("a target made custom", Box::new(|| vec![committed(texture(target, 4096), custom, 0)])),
        ("a target not resident", Box::new(|| vec![committed(texture(target, 4096), default, 0x800)])),
        ("a buffer", Box::new(|| vec![committed(buffer, default, 0)])),
        ("a buffer written", Box::new(|| vec![committed(D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, ..buffer }, default, 0)])),
        ("a heap of buffers", Box::new(|| vec![heap(default, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS.0, 64 << 20)])),
        ("a heap of textures", Box::new(|| vec![heap(default, D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES.0, 64 << 20)])),
        ("a heap of targets", Box::new(|| vec![heap(default, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES.0, 64 << 20)])),
        ("a heap of anything", Box::new(|| vec![heap(default, 0, 64 << 20)])),
        ("a heap of targets, custom", Box::new(|| vec![heap(custom, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES.0, 64 << 20)])),
        ("a heap of targets, not zeroed", Box::new(|| vec![heap(default, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES.0 | 0x1000, 64 << 20)])),
        ("a heap of targets, shared", Box::new(|| vec![heap(default, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES.0 | D3D12_HEAP_FLAG_SHARED.0, 64 << 20)])),
        ("a heap of targets, not resident", Box::new(|| vec![heap(default, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES.0 | 0x800, 64 << 20)])),
        ("a heap the processor may write, on the GPU", Box::new(|| vec![heap(D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE(5), ..Default::default() }, 0, 64 << 20)])),
        ("a heap for tiles", Box::new(|| vec![heap(default, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES.0 | D3D12_HEAP_FLAG_DENY_BUFFERS.0, 64 << 20)])),
        ("64 heaps of targets", Box::new(|| (0..64).map(|_| heap(default, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES.0, 1 << 20)).collect())),
        ("16 heaps of textures", Box::new(|| (0..16).map(|_| heap(default, D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES.0, 4 << 20)).collect())),
    ];
    let mb = |now: usize, before: usize| (now as f64 - before as f64) / 1048576.0;
    let first = private();
    let settle = || std::thread::sleep(Duration::from_millis(100));
    for (what, make) in &ways {
        // The driver lets go of what was made before a while after
        let since = Instant::now();
        while private() > first + (2 << 20) && since.elapsed() < Duration::from_secs(4) {
            settle();
        }
        let (before, gpu, worked) = (private(), super::opening::used(), working());
        let made: Vec<ID3D12Pageable> = make().into_iter().flatten().collect();
        settle();
        let (now, on, works) = (private(), super::opening::used(), working());
        let evicted = unsafe { device.Evict(&made.iter().cloned().map(Some).collect::<Vec<_>>()) }.is_ok();
        settle();
        let (away, off) = (private(), super::opening::used());
        println!("backing: {what}, {}: from {:+.1}, {:+.1} MB of the process's, {:+.1} of them in memory, {:+} on the GPU; evicted {evicted}, {:+.1} and {:+}", made.len(), mb(before, first), mb(now, before), mb(works, worked), on.0 as i64 - gpu.0 as i64, mb(away, before), off.0 as i64 - gpu.0 as i64);
    }
}

/// Whether textures shared between processes, which aren't counted to this
/// one, are committed all the same
#[test]
#[ignore = "measures"]
fn backing_shared() {
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    let device: ID3D12Device = super::super::Device::open().unwrap().device;
    let what = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 4096,
        Height: 8192,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
        ..Default::default()
    };
    let default = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let first = private();
    let mut all: [Vec<[f64; 3]>; 3] = Default::default();
    for round in 0..36 {
        let since = Instant::now();
        while private() > first + (2 << 20) && since.elapsed() < Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let now = || [private(), committed_by_all(), (super::opening::used().0 as usize) << 20];
        let before = now();
        let mut made: Option<ID3D12Resource> = None;
        let way = [0, 1, 2, 2, 1, 0][round % 6];
        if way > 0 {
            let flags = if way == 2 { D3D12_HEAP_FLAG_SHARED } else { D3D12_HEAP_FLAG_NONE };
            unsafe { device.CreateCommittedResource(&default, flags, &what, D3D12_RESOURCE_STATE_COMMON, None, &mut made) }.unwrap();
        }
        std::thread::sleep(Duration::from_millis(60));
        let after = now();
        all[way].push([0, 1, 2].map(|at| (after[at] as f64 - before[at] as f64) / 1048576.0));
    }
    for (way, name) in ["nothing", "its own", "shared"].iter().enumerate() {
        let median = |at: usize| {
            let mut of: Vec<f64> = all[way].iter().map(|one| one[at]).collect();
            of.sort_by(f64::total_cmp);
            (of[of.len() / 4], of[of.len() / 2], of[of.len() * 3 / 4])
        };
        println!("backing_shared: 128 MB, {name}: quartiles of the process's {:.0?}, of all committed {:.0?}, on the GPU {:.0?}", median(0), median(1), median(2));
    }
}

/// The frames of LIGMA_VISUAL_RECORDED, each after its length
fn recorded() -> Option<Vec<Vec<u8>>> {
    let all = std::fs::read(std::env::var_os("LIGMA_VISUAL_RECORDED")?).unwrap();
    let mut left = &all[..];
    let mut frames = Vec::new();
    while let Some((length, rest)) = left.split_first_chunk::<4>() {
        let (body, rest) = rest.split_at(u32::from_le_bytes(*length) as usize);
        frames.push(body.to_vec());
        left = rest;
    }
    Some(frames)
}

/// How long the whole scenes of a recorded opening take to take in, each
/// after the one before
#[test]
#[ignore = "measures"]
fn taken_in() {
    use super::super::super::{rt::Schema, tree::{Frame, Tree}};
    let frames: Vec<_> = recorded().unwrap().into_iter().filter(|body| super::stage::header(body)["mode"] == 0).map(|body| Frame::parse(body.into()).unwrap()).collect();
    let mut took = vec![Vec::new(); frames.len()];
    for _ in 0..15 {
        let mut tree = Tree::new(Schema::current());
        for (frame, took) in frames.iter().zip(&mut took) {
            let began = Instant::now();
            tree.apply(frame).unwrap();
            took.push(began.elapsed().as_secs_f64() * 1000.0);
        }
    }
    for (at, took) in took.iter_mut().enumerate() {
        took.sort_by(f64::total_cmp);
        println!("taken_in: whole scene {at}: median {:.1} ms, least {:.1}, p90 {:.1}", took[7], took[0], took[13]);
    }
}
