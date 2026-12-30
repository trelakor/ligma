//! What the renderer takes of the processor as a big file opens, as the view
//! pans and zooms, and at rest, by thread. Not a test that fails:
//! `LIGMA_VISUAL_OWN` as in `speed::waits`, and the renderer's tests run
//! with `cpu::cpu --exact --ignored --nocapture`. Threads' cycles are
//! counted, as their times only are each 16 ms, in which one that wakes for
//! a moment is never seen
//!
//! `LIGMA_VISUAL_SPANS=1` says which steps took the time too, and
//! `LIGMA_VISUAL_PROFILE="native-render images"` which functions on those
//! threads, both of which take some themselves. `LIGMA_NATIVE_CENSUS=1` says
//! what held the GPU's memory when most was

use crate::native_renderer::fast::HashMap;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::super::super::gpu_census;
use super::super::super::present::SHOWN;
use super::super::super::span::PASSES;
use super::memory::{gpu_used, gpu_used_of, made, ALLOCATED};
use super::stage::{Stage, Till};
use super::{check, near, open, view, Look, BARE};

const STEP: Duration = Duration::from_millis(5);

/// Times what the renderer holds was added up, the driver asked too
pub static MEMORY_LOOKED: AtomicU64 = AtomicU64::new(0);
/// Times what's drawn was listed to hand over
pub static LAYERS_LISTED: AtomicU64 = AtomicU64::new(0);

#[link(name = "kernel32")]
extern "system" {
    fn OpenThread(access: u32, inherit: i32, id: u32) -> *mut c_void;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn SuspendThread(thread: *mut c_void) -> u32;
    fn ResumeThread(thread: *mut c_void) -> u32;
    fn GetThreadContext(thread: *mut c_void, context: *mut Context) -> i32;
    fn GetCurrentThreadId() -> u32;
    fn GetCurrentProcess() -> *mut c_void;
    fn QueryThreadCycleTime(thread: *mut c_void, cycles: *mut u64) -> i32;
    fn QueryProcessCycleTime(process: *mut c_void, cycles: *mut u64) -> i32;
    fn RtlLookupFunctionEntry(pc: u64, base: *mut u64, history: *mut c_void) -> *mut c_void;
    fn RtlVirtualUnwind(kind: u32, base: u64, pc: u64, entry: *mut c_void, context: *mut Context, data: *mut *mut c_void, frame: *mut u64, pointers: *mut c_void) -> *mut c_void;
}

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationThread(thread: *mut c_void, class: u32, into: *mut c_void, length: u32, needed: *mut u32) -> i32;
    fn NtQuerySystemInformation(class: u32, into: *mut c_void, length: u32, needed: *mut u32) -> i32;
}

#[link(name = "dbghelp")]
extern "system" {
    fn SymSetOptions(options: u32) -> u32;
    fn SymInitialize(process: *mut c_void, path: *const u8, invade: i32) -> i32;
    fn SymFromAddr(process: *mut c_void, address: u64, off: *mut u64, symbol: *mut Symbol) -> i32;
}

#[repr(C)]
struct Symbol {
    size: u32,
    kind: u32,
    reserved: [u64; 2],
    index: u32,
    bytes: u32,
    module: u64,
    flags: u32,
    value: u64,
    address: u64,
    register: u32,
    scope: u32,
    tag: u32,
    length: u32,
    most: u32,
    name: [u8; 1024],
}

#[repr(C, align(16))]
struct Context([u8; 1232]);

impl Context {
    fn get(&self, at: usize) -> u64 {
        u64::from_le_bytes(self.0[at..at + 8].try_into().unwrap())
    }
    fn set(&mut self, at: usize, value: u64) {
        self.0[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
}

const RSP: usize = 152;
const RIP: usize = 248;

fn cycles_of(thread: *mut c_void) -> u64 {
    let mut cycles = 0;
    unsafe { QueryThreadCycleTime(thread, &mut cycles) };
    cycles
}

fn cycles_of_all() -> u64 {
    let mut cycles = 0;
    unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut cycles) };
    cycles
}

/// How many cycles a millisecond is
pub(super) fn a_ms() -> f64 {
    static RATE: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *RATE.get_or_init(|| {
        let (began, from) = (Instant::now(), unsafe { std::arch::x86_64::_rdtsc() });
        std::thread::sleep(Duration::from_millis(200));
        (unsafe { std::arch::x86_64::_rdtsc() } - from) as f64 / (began.elapsed().as_secs_f64() * 1000.0)
    })
}

/// What runs a thread with no name: the library it began in
fn library_of(thread: *mut c_void) -> Option<String> {
    const BEGAN_AT: u32 = 9;
    let mut at = 0u64;
    if unsafe { NtQueryInformationThread(thread, BEGAN_AT, (&raw mut at).cast(), 8, std::ptr::null_mut()) } < 0 {
        return None;
    }
    Some(format!("a thread of {}", module_of(at)?))
}

/// The library or program with the code `at`
pub(super) fn module_of(at: u64) -> Option<String> {
    use windows::Win32::System::LibraryLoader::*;
    let (mut module, mut path) = (Default::default(), [0u16; 260]);
    unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, windows::core::PCWSTR(at as *const u16), &mut module) }.ok()?;
    let length = unsafe { GetModuleFileNameW(Some(module), &mut path) } as usize;
    String::from_utf16_lossy(&path[..length]).rsplit('\\').next().map(str::to_string)
}

/// This process's threads, opened, by id, with their names
fn opened(access: u32) -> Vec<(u32, *mut c_void, String)> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    use windows::Win32::System::Threading::GetThreadDescription;
    let mut found = Vec::new();
    let all = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }.unwrap();
    let mut entry = THREADENTRY32 { dwSize: std::mem::size_of::<THREADENTRY32>() as u32, ..Default::default() };
    let mut more = unsafe { Thread32First(all, &mut entry) }.is_ok();
    while more {
        if entry.th32OwnerProcessID == std::process::id() {
            let thread = unsafe { OpenThread(access | 0x0840, 0, entry.th32ThreadID) };
            if !thread.is_null() {
                let name = unsafe { GetThreadDescription(windows::Win32::Foundation::HANDLE(thread)) }.ok().and_then(|name| unsafe { name.to_string() }.ok()).filter(|name| !name.is_empty()).or_else(|| library_of(thread)).unwrap_or_default();
                found.push((entry.th32ThreadID, thread, name));
            }
        }
        more = unsafe { Thread32Next(all, &mut entry) }.is_ok();
    }
    let _ = unsafe { windows::Win32::Foundation::CloseHandle(all) };
    found
}

/// Cycles each thread's taken, by id
fn threads() -> HashMap<u32, (String, u64)> {
    let took = |(id, thread, name)| {
        let cycles = cycles_of(thread);
        unsafe { CloseHandle(thread) };
        (id, (name, cycles))
    };
    opened(0).into_iter().map(took).collect()
}

/// How often each of this process's threads has been switched to, by id: at
/// rest, how often it woke
pub fn switches() -> HashMap<u32, u32> {
    const PROCESSES: u32 = 5;
    // Where in SYSTEM_PROCESS_INFORMATION its threads begin, and in each,
    // SYSTEM_THREAD_INFORMATION, its id and count are
    const THREADS: usize = 0x100;
    const THREAD: usize = 80;
    let mut into = vec![0u64; 1 << 18];
    let mut needed = 0;
    while unsafe { NtQuerySystemInformation(PROCESSES, into.as_mut_ptr().cast(), (into.len() * 8) as u32, &mut needed) } < 0 {
        assert!(into.len() < 1 << 24, "the system's processes can't be had");
        into = vec![0; into.len() * 2];
    }
    let base = into.as_ptr().cast::<u8>();
    let number = |at: usize| unsafe { std::ptr::read_unaligned(base.add(at).cast::<u32>()) };
    let mut at = 0;
    loop {
        if number(at + 0x50) == std::process::id() {
            return (0..number(at + 4) as usize).map(|index| at + THREADS + index * THREAD).map(|thread| (number(thread + 48), number(thread + 64))).collect();
        }
        match number(at) {
            0 => return HashMap::default(),
            next => at += next as usize,
        }
    }
}

/// By thread, cycles with these frames, the innermost first
type Stacks = HashMap<(String, Vec<u64>), u64>;

/// Where `thread` is, into `frames`, and how many there are
fn stack_of(thread: *mut c_void, frames: &mut [u64; 64]) -> Option<usize> {
    let mut depth = 0;
    // Nothing's allocated meanwhile, as it may hold the heap's lock
    unsafe {
        if SuspendThread(thread) == u32::MAX {
            return None;
        }
        let mut context = Context([0; 1232]);
        context.0[48..52].copy_from_slice(&0x10000Bu32.to_le_bytes());
        if GetThreadContext(thread, &mut context) != 0 {
            while depth < frames.len() {
                let pc = context.get(RIP);
                if pc == 0 {
                    break;
                }
                let mut base = 0u64;
                let entry = RtlLookupFunctionEntry(pc, &mut base, std::ptr::null_mut());
                frames[depth] = pc;
                depth += 1;
                if entry.is_null() {
                    let rsp = context.get(RSP);
                    if rsp == 0 {
                        break;
                    }
                    context.set(RIP, *(rsp as *const u64));
                    context.set(RSP, rsp + 8);
                } else {
                    let (mut data, mut frame) = (std::ptr::null_mut(), 0u64);
                    RtlVirtualUnwind(0, base, pc, entry, &mut context, &mut data, &mut frame, std::ptr::null_mut());
                }
            }
        }
        ResumeThread(thread);
    }
    Some(depth)
}

/// Where the thread `name` stands a few times a millisecond till `stop`,
/// waiting or not, and when
pub(super) fn standing(name: &str, stop: &AtomicBool) -> Vec<(Instant, Vec<u64>)> {
    let mut found = opened(0x0002 | 0x0008 | 0x0040);
    let at = found.iter().position(|(_, _, named)| named == name).map(|at| found.swap_remove(at).1);
    let (mut out, mut frames) = (Vec::new(), [0u64; 64]);
    while let Some(thread) = at.filter(|_| !stop.load(Ordering::Relaxed)) {
        if let Some(depth) = stack_of(thread, &mut frames) {
            out.push((Instant::now(), frames[..depth].to_vec()));
        }
        let next = Instant::now() + Duration::from_micros(300);
        while Instant::now() < next {
            std::thread::yield_now();
        }
    }
    for thread in found.into_iter().map(|(_, thread, _)| thread).chain(at) {
        unsafe { CloseHandle(thread) };
    }
    out
}

/// Which functions the time went in between those of `stood` that are
/// `within`, only past the outermost one named like `LIGMA_VISUAL_UNDER`
/// where that's set
pub(super) fn stood_in(what: &str, stood: &[(Instant, Vec<u64>)], within: impl Fn(Instant) -> bool) {
    let (mut stacks, mut names) = (Stacks::default(), HashMap::default());
    let under = std::env::var("LIGMA_VISUAL_UNDER").ok();
    for two in stood.windows(2).filter(|two| within(two[0].0)) {
        let mut frames = two[0].1.clone();
        if let Some(under) = &under {
            let Some(at) = frames.iter().rposition(|&frame| name_of(&mut names, frame - 1).contains(under)) else { continue };
            frames.truncate(at + 1);
        }
        *stacks.entry((what.to_string(), frames)).or_default() += (two[1].0 - two[0].0).as_nanos() as u64;
    }
    functions(&stacks, |ns| ns as f64 / 1e6);
}

/// Cycles a thread takes between looks at what it does, at least
const LOOKED_AT: u64 = 100_000;

/// Where each of the threads in `only` is while it runs, each with the
/// cycles it took since it was last looked at, till `stop`. Looked at with no
/// pause, as after one most would have finished what took them, and wait
fn sample(only: &str, stop: &AtomicBool) -> Stacks {
    let mut stacks = Stacks::default();
    let me = unsafe { GetCurrentThreadId() };
    let mut threads: Vec<(u32, *mut c_void, String, u64)> = Vec::new();
    let mut looked: Option<Instant> = None;
    let mut frames = [0u64; 64];
    while !stop.load(Ordering::Relaxed) {
        if looked.is_none_or(|at| at.elapsed() > Duration::from_millis(300)) {
            looked = Some(Instant::now());
            // THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION
            for (id, thread, name) in opened(0x0002 | 0x0008 | 0x0040) {
                if id == me || !only.split_whitespace().any(|only| only == name) || threads.iter().any(|(known, ..)| *known == id) {
                    unsafe { CloseHandle(thread) };
                } else {
                    threads.push((id, thread, name, cycles_of(thread)));
                }
            }
        }
        for (_, thread, name, before) in &mut threads {
            let now = cycles_of(*thread);
            let took = now - *before;
            // Looking at one takes it some too, which would be most of what
            // one that waits is seen to do
            if took < LOOKED_AT {
                continue;
            }
            *before = now;
            let Some(depth) = stack_of(*thread, &mut frames) else { continue };
            *stacks.entry((name.clone(), frames[..depth].to_vec())).or_default() += took;
        }
        std::thread::yield_now();
    }
    for (_, thread, ..) in threads {
        unsafe { CloseHandle(thread) };
    }
    stacks
}

pub(super) fn name_of(names: &mut HashMap<u64, String>, address: u64) -> String {
    static READY: std::sync::Once = std::sync::Once::new();
    READY.call_once(|| unsafe {
        // Undecorated, as they're needed
        SymSetOptions(0x2 | 0x4);
        SymInitialize(GetCurrentProcess(), std::ptr::null(), 1);
    });
    names
        .entry(address)
        .or_insert_with(|| {
            let mut symbol: Box<Symbol> = Box::new(unsafe { std::mem::zeroed() });
            (symbol.size, symbol.most) = (88, 1000);
            let mut off = 0;
            if unsafe { SymFromAddr(GetCurrentProcess(), address, &mut off, &mut *symbol) } == 0 {
                return format!("{address:#x}");
            }
            let end = symbol.name.iter().position(|byte| *byte == 0).unwrap_or(0);
            String::from_utf8_lossy(&symbol.name[..end]).into_owned()
        })
        .clone()
}

/// `name` without what it's generic over
pub(super) fn short(name: &str) -> String {
    let mut deep = 0;
    let kept: String = name
        .chars()
        .filter(|&char| {
            deep += i32::from(char == '<');
            let kept = deep == 0;
            deep -= i32::from(char == '>');
            kept
        })
        .collect();
    let from = kept.rmatch_indices("::").nth(1).map_or(0, |(at, _)| at + 2);
    kept[from..].to_string()
}

/// The functions most of the time went in on each of the busiest threads,
/// with what they called and by themselves
fn functions(stacks: &Stacks, ms: impl Fn(u64) -> f64) {
    let (mut names, mut by) = (HashMap::default(), BTreeMap::<&str, Vec<(&Vec<u64>, u64)>>::new());
    for ((thread, frames), took) in stacks {
        by.entry(thread).or_default().push((frames, *took));
    }
    let mut by: Vec<_> = by.into_iter().map(|(thread, stacks)| (stacks.iter().map(|(_, took)| took).sum::<u64>(), thread, stacks)).collect();
    by.sort_by_key(|(all, ..)| std::cmp::Reverse(*all));
    for (all, thread, stacks) in by.into_iter().take(8) {
        println!("    {thread:?} {:.0} ms", ms(all));
        let (mut within, mut itself) = (HashMap::<String, u64>::default(), HashMap::<String, u64>::default());
        for (frames, took) in stacks {
            let mut seen = crate::native_renderer::fast::HashSet::default();
            for (depth, &frame) in frames.iter().enumerate() {
                let name = name_of(&mut names, frame - u64::from(depth > 0));
                if depth == 0 {
                    let by: Vec<String> = frames.iter().skip(1).map(|frame| name_of(&mut names, frame - 1)).filter(|by| by.contains("::") || by.starts_with("Sk") || by.starts_with("Gr")).take(3).map(|by| short(&by)).collect();
                    *itself.entry(format!("{} < {}", short(&name), by.join(" < "))).or_default() += took;
                }
                if seen.insert(name.clone()) {
                    *within.entry(name).or_default() += took;
                }
            }
        }
        for (what, by, most) in [("with what it calls", within, 60), ("itself", itself, 30)] {
            let mut by: Vec<_> = by.into_iter().filter(|(_, took)| *took * 200 > all).collect();
            by.sort_by_key(|(_, took)| std::cmp::Reverse(*took));
            println!("      {what}");
            for (name, took) in by.into_iter().take(most) {
                println!("      {:8.1} ms {:4.1}%  {}", ms(took), took as f64 * 100.0 / all as f64, name.chars().take(240).collect::<String>());
            }
        }
    }
}

/// Runs `act`, which lasts `lasts`, and says what was taken of the processor
/// meanwhile
fn taken(what: &str, stage: &mut Stage, lasts: Duration, act: impl FnOnce(&mut Stage, Instant)) {
    let on = |name: &str| std::env::var_os(name).is_some();
    let (spans, only) = (on("LIGMA_VISUAL_SPANS"), std::env::var("LIGMA_VISUAL_PROFILE").ok());
    let rate = a_ms();
    let (stop, used, held) = (AtomicBool::new(false), Mutex::new(vec![gpu_used()]), Mutex::new(String::new()));
    SHOWN.lock().unwrap().replace(Vec::new());
    if spans {
        PASSES.lock().unwrap().replace(Vec::new());
    }
    let allocations = || [0, 1].map(|thread: usize| ALLOCATED[thread].load(Ordering::Relaxed));
    let (woken, allocated) = (switches(), allocations());
    let (before, all, began) = (threads(), cycles_of_all(), Instant::now());
    let stacks = std::thread::scope(|scope| {
        let sampling = only.as_ref().map(|only| std::thread::Builder::new().name("bench".into()).spawn_scoped(scope, || sample(only, &stop)).unwrap());
        let _ = std::thread::Builder::new().name("bench".into()).spawn_scoped(scope, || {
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(50));
                let now = gpu_used();
                let most = used.lock().unwrap().iter().all(|used| *used < now);
                used.lock().unwrap().push(now);
                if most && gpu_census::on() {
                    let [own, shared] = gpu_used_of().map(|bytes| bytes >> 20);
                    *held.lock().unwrap() = format!("{own} MB of the GPU's own and {shared} MB of the processor's, of it {}", gpu_census::report());
                }
            }
        });
        act(stage, began);
        std::thread::sleep((began + lasts).saturating_duration_since(Instant::now()));
        stop.store(true, Ordering::Relaxed);
        sampling.map(|sampling| sampling.join().unwrap())
    });
    let (all, after, took) = (cycles_of_all() - all, threads(), began.elapsed().as_secs_f64());
    let mut wakes: BTreeMap<String, u32> = BTreeMap::new();
    for (id, now) in switches() {
        let name = after.get(&id).map_or("ended since", |(name, _)| name.as_str());
        *wakes.entry(name.into()).or_default() += now.wrapping_sub(woken.get(&id).copied().unwrap_or(0));
    }
    let shown = SHOWN.lock().unwrap().take().unwrap_or_default();
    let passes = PASSES.lock().unwrap().take().unwrap_or_default();
    let me = std::thread::current().name().unwrap_or_default().to_string();
    let mut by: BTreeMap<String, u64> = BTreeMap::new();
    for (id, (name, now)) in &after {
        *by.entry(name.clone()).or_default() += now - before.get(id).map_or(0, |(_, was)| *was);
    }
    // Those that ended meanwhile, and what the bench itself took
    let ended = all.saturating_sub(by.values().sum());
    let own: u64 = by.iter().filter(|(name, _)| ["bench", me.as_str()].contains(&name.as_str())).map(|(_, took)| *took).sum();
    by.retain(|name, _| !["bench", me.as_str()].contains(&name.as_str()));
    let ended = if only.is_some() { 0 } else { ended };
    by.insert("ended since".into(), ended);
    let ms = |cycles: u64| cycles as f64 / rate;
    let total = ms(by.values().sum());
    let mut used: Vec<u64> = used.into_inner().unwrap().into_iter().map(|bytes| bytes >> 20).collect();
    let first = used[0];
    used.sort_unstable();
    println!("{what}: {total:.0} ms of the processor in {took:.1} s, {:.1} a second, {} frames, {:.3} a frame, {} MB of the GPU at most, {} mostly, {first} at first (the bench's own {:.0})", total / took, shown.len(), total / shown.len().max(1) as f64, used[used.len() - 1], used[used.len() / 2], ms(own));
    print!("{}", held.into_inner().unwrap());
    let mut by: Vec<_> = by.into_iter().map(|(name, took)| (ms(took), name)).filter(|(took, _)| *took >= 0.5).collect();
    by.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("  {}", by.iter().take(14).map(|(took, name)| format!("{} {:.1}", if name.is_empty() { "unnamed" } else { name }, took)).collect::<Vec<_>>().join(", "));
    wakes.retain(|name, _| !["bench", me.as_str()].contains(&name.as_str()));
    let mut wakes: Vec<(f64, String)> = wakes.into_iter().map(|(name, count)| (count as f64 / took, name)).filter(|(count, _)| *count >= 0.05).collect();
    wakes.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("  woken a second {:.1}: {}", wakes.iter().map(|(count, _)| count).sum::<f64>(), wakes.iter().take(14).map(|(count, name)| format!("{} {count:.1}", if name.is_empty() { "unnamed" } else { name })).collect::<Vec<_>>().join(", "));
    let made = allocations();
    println!("  allocations a frame: drawing {:.0}, showing {:.0}", (made[0] - allocated[0]) as f64 / shown.len().max(1) as f64, (made[1] - allocated[1]) as f64 / shown.len().max(1) as f64);
    let mut gaps: Vec<f64> = shown.windows(2).map(|two| (two[1].0 - two[0].0).as_secs_f64() * 1000.0).collect();
    let mut drawing: Vec<f64> = shown.iter().map(|(.., took)| took.as_secs_f64() * 1000.0).collect();
    let spread = |all: &mut Vec<f64>| {
        all.sort_by(f64::total_cmp);
        let at = |part: f64| all.get(((all.len().max(1) - 1) as f64 * part).ceil() as usize).copied().unwrap_or(0.0);
        format!("p50 {:.2}  p95 {:.2}  p99 {:.2}  worst {:.1}", at(0.5), at(0.95), at(0.99), at(1.0))
    };
    println!("  between frames {}, drawing one {}", spread(&mut gaps), spread(&mut drawing));
    if spans {
        let mut steps: BTreeMap<(&str, &str), (Duration, usize)> = BTreeMap::new();
        for pass in &passes {
            for (name, took) in &pass.steps {
                let step = steps.entry((pass.thread.as_str(), name)).or_default();
                *step = (step.0 + *took, step.1 + 1);
            }
        }
        let mut steps: Vec<_> = steps.into_iter().collect();
        steps.sort_by_key(|(_, (took, _))| std::cmp::Reverse(*took));
        for ((thread, name), (took, count)) in steps.into_iter().take(40) {
            println!("    {:8.1} ms in {count:6}  {thread}: {name}", took.as_secs_f64() * 1000.0);
        }
    }
    if let Some(stacks) = stacks {
        functions(&stacks, ms);
    }
}

/// Where the view is, `at` seconds on
fn moving(stage: &mut Stage, began: Instant, lasts: Duration, look: impl Fn(f64) -> Look) {
    let mut next = began;
    while began.elapsed() < lasts {
        stage.look(look((next - began).as_secs_f64()));
        next += STEP;
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
}

/// With nothing on screen changing, the threads that draw and show frames
/// are woken about once a second each, and show what comes then as before
#[test]
fn rests() {
    let test = "cpu::rests";
    open("scenes/text", true, |open| {
        let look = view("text", "x1");
        let there = look.moved(300.0, 200.0);
        let expected = open.fresh(there);
        let stage = open.start(look);
        stage.rest(Till::Still);
        // What frames took is let go of by then
        std::thread::sleep(Duration::from_secs(8));
        // Being put aside for others on a busy computer counts as being woken,
        // so it's looked at again there: what wakes them on its own still does
        let woken = |last: bool| {
            let (before, began) = (switches(), Instant::now());
            std::thread::sleep(Duration::from_secs(4));
            let (after, took) = (switches(), began.elapsed().as_secs_f64());
            threads().into_iter().filter(|(_, (name, _))| ["native-render", "native-present"].contains(&name.as_str())).all(|(id, (name, _))| {
                let woken = (after[&id] - before[&id]) as f64 / took;
                println!("{test}: {name} woken {woken:.1} times a second");
                assert!(woken < 4.0 || !last, "{name} is woken {woken:.1} times a second at rest");
                woken < 4.0
            })
        };
        let _ = woken(false) || woken(false) || woken(true);
        stage.look(there);
        check(test, &stage.still(), "the same drawn from nothing", &expected, &near("text"));
    });
}

/// Over what's drawn already, frames of a moving view look at what's held,
/// and list what's drawn, far less than once each
#[test]
fn moves() {
    let test = "cpu::moves";
    open("scenes/text", true, |open| {
        let look = view("text", "x1");
        let stage = open.start(look);
        stage.rest(Till::Still);
        SHOWN.lock().unwrap().replace(Vec::new());
        let counted = || [&MEMORY_LOOKED, &LAYERS_LISTED].map(|count| count.load(Ordering::Relaxed));
        let before = counted();
        // Longer where a computer shows few
        for _ in 0..15 {
            moving(stage, Instant::now(), Duration::from_secs(2), |at| look.moved(20.0 * (at * 6.0).sin(), 0.0));
            if SHOWN.lock().unwrap().as_ref().is_some_and(|shown| shown.len() > 50) {
                break;
            }
        }
        let [looked, listed] = std::array::from_fn(|at| counted()[at] - before[at]);
        let shown = SHOWN.lock().unwrap().take().unwrap_or_default().len() as u64;
        println!("{test}: looked at what's held {looked} times, and listed what's drawn {listed}, in {shown} frames");
        assert!(shown > 50 && looked * 4 < shown, "what's held is looked at {looked} times in {shown} frames");
        assert!(listed * 4 < shown, "what's drawn is listed {listed} times in {shown} frames");
    });
}

/// Noting a frame as it's shown takes no memory
#[test]
fn frames_are_noted() {
    let mut stats = super::super::super::Stats::default();
    let mut note = |times: usize| (0..times).for_each(|at| stats.holes(at % 3 == 0));
    note(200);
    let before = made();
    note(1000);
    assert_eq!(made() - before, 0, "noting frames allocates");
}

#[test]
#[ignore = "only says how much of the processor it takes"]
fn cpu() {
    let Ok(own) = std::env::var("LIGMA_VISUAL_OWN") else { return };
    let parts: Vec<&str> = own.split('|').collect();
    let at = |index: usize| parts[index].parse::<f64>().unwrap();
    let start = Look::new(at(1), at(2), at(3), (1600, 1000));
    let seconds = Duration::from_secs;
    BARE.store(true, Ordering::Relaxed);
    open(parts[0], true, |open| {
        // Vello's started, and nothing's drawn or had
        std::thread::sleep(seconds(3));
        let fixture = open.fixture.clone();
        let stage = open.tab();
        taken("opening", stage, seconds(12), |stage, _| stage.send(&fixture.frames[0], |header| start.put(header)));
        stage.rest(Till::Still);
        // A lap of a circle, 1500 pixels a second, back where it was
        let lap = seconds(8);
        let circle = |at: f64| {
            let (turn, around) = (at / lap.as_secs_f64() * std::f64::consts::TAU, 1500.0 * lap.as_secs_f64() / std::f64::consts::TAU);
            start.moved(around * turn.sin(), around * (1.0 - turn.cos()))
        };
        taken("panning", stage, lap, |stage, began| moving(stage, began, lap, circle));
        stage.rest(Till::Still);
        // Four times closer and back each 2 s
        let zoom = |at: f64| start.zoomed(start.scale * 2f64.powf(1.0 - (at * std::f64::consts::PI).cos()));
        taken("zooming", stage, lap, |stage, began| moving(stage, began, lap, zoom));
        taken("just moved", stage, seconds(6), |_, _| {});
        stage.rest(Till::Still);
        std::thread::sleep(seconds(6));
        taken("at rest", stage, seconds(10), |_, _| {});
    });
}

/// What the thread that draws takes over each step of moving over a made-up
/// big page and editing it, one step at a time: `LIGMA_VISUAL_PAGE="34 2500"`
/// says how many frames and layers are in it. `LIGMA_VISUAL_ROUNDS=4` only
/// says what the thread took of each, that many times over
#[test]
#[ignore = "only says how much of the processor it takes"]
fn page() {
    use super::super::{TILES_DRAWN, UNITS_LOOKED_AT, WORK};
    use super::editing::{edits, Scene};
    super::close();
    let given = |name: &str, or: &str| std::env::var(name).unwrap_or(or.into());
    let size: Vec<usize> = given("LIGMA_VISUAL_PAGE", "34 2500").split_whitespace().map(|size| size.parse().unwrap()).collect();
    let only = given("LIGMA_VISUAL_SPEED", "");
    let rounds: usize = given("LIGMA_VISUAL_ROUNDS", "0").parse().unwrap();
    let fixture = super::stage::Fixture::open(&super::data().join("scenes/dense.zip"));
    let scene = Scene::big(&fixture, size[0], size[1]);
    BARE.store(true, Ordering::Relaxed);
    let mut stage = Stage::open(&fixture, true, None);
    let near = scene.look.zoomed(0.35);
    let whole = scene.page.clone().whole();
    let mut run = |name: &str, body: &[u8], from: Look, act: &dyn Fn(&mut Stage) -> usize, ready: &dyn Fn(&mut Stage)| {
        if !only.is_empty() && !only.split('|').any(|only| name.contains(only)) {
            return;
        }
        let begin = |stage: &mut Stage, name: &str| {
            stage.tab(name).send(body, |header| from.put(header));
            stage.rest(Till::Still);
            ready(stage);
        };
        if rounds == 0 {
            begin(&mut stage, name);
            println!("{} nodes, {} units", scene.page.len(), stage.sizes().iter().find(|(name, _)| *name == "units").unwrap().1);
            taken(name, &mut stage, Duration::ZERO, |stage, _| {
                act(stage);
            });
        }
        for round in 0..rounds {
            begin(&mut stage, &format!("{name} {round}"));
            let counts = || {
                let cycles: u64 = threads().into_values().filter(|(name, _)| name == "native-render").map(|(_, cycles)| cycles).sum();
                [cycles as usize, ALLOCATED[0].load(Ordering::Relaxed) as usize, UNITS_LOOKED_AT.load(Ordering::Relaxed), WORK[0].load(Ordering::Relaxed), WORK[1].load(Ordering::Relaxed), TILES_DRAWN[0].load(Ordering::Relaxed)]
            };
            let before = counts();
            let steps = act(&mut stage);
            let after = counts();
            let [cycles, made, looked, encoded, drawn, tiles] = std::array::from_fn(|at| (after[at] - before[at]) as f64 / steps as f64);
            println!("{name}: {:.0} us a step, {made:.0} allocations, {looked:.0} units looked at, {encoded:.1} encoded, {drawn:.0} drawn, {tiles:.2} tiles", cycles / a_ms() * 1000.0);
        }
    };
    let step = |stage: &mut Stage, look: Look| {
        stage.look(look);
        stage.rest(Till::Drawn);
    };
    const STEPS: usize = 20;
    for (name, from, looks) in [
        ("nudged", near, (&|at| near.moved(at * 2.0, 0.0)) as &dyn Fn(f64) -> Look),
        ("panned near", near, &|at| near.moved(at * 60.0, at * 20.0)),
        ("panned far", scene.look, &|at| scene.look.moved(at * 40.0, at * 10.0)),
        ("zoomed", scene.look, &|at| scene.look.zoomed(scene.look.scale * 1.05f64.powf(at))),
    ] {
        let act = |stage: &mut Stage| {
            (1..=STEPS).for_each(|at| step(stage, looks(at as f64)));
            STEPS
        };
        run(name, &whole, from, &act, &|_| {});
    }
    for (mut page, edit) in edits(&scene, "", STEPS) {
        let send = |stage: &mut Stage, frames: &[Vec<u8>]| {
            for frame in frames {
                stage.send(frame, |header| edit.near.put(header));
                stage.rest(Till::Drawn);
            }
            frames.len()
        };
        let whole = page.whole();
        run(edit.name, &whole, edit.near, &|stage| send(stage, &edit.steps), &|stage| {
            send(stage, &edit.first);
        });
        run(&format!("{}, undone and redone", edit.name), &whole, edit.near, &|stage| send(stage, &edit.turns), &|stage| {
            send(stage, &edit.first);
            send(stage, &edit.steps);
        });
    }
}
