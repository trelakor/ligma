//! Where the GPU's time goes as views are jumped to: each queue's
//! submissions, timed by D3D12, and each of Vello's stages. `gpu_times` only
//! says, for scenes with `LIGMA_VISUAL_SPEED="dense"` or a recording with
//! `LIGMA_VISUAL_OWN` as in `speed::waits`: run it from the tests' exe with
//! `--ignored --nocapture`

use crate::native_renderer::fast::HashMap;
use std::collections::{BTreeMap, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

use super::super::super::vello::REPEATS;
use super::stage::Till;
use super::{open, Look, LINES};

/// Submissions of a queue timed between reads. Each takes lists of its own,
/// made while the first of the queue waits, so as few as will do
static MOST: AtomicUsize = AtomicUsize::new(2048);

/// A queue's lists that stamp the time before and after each submission
struct Stamps {
    _allocator: ID3D12CommandAllocator,
    _heap: ID3D12QueryHeap,
    read: ID3D12Resource,
    lists: Vec<Option<ID3D12CommandList>>,
    most: usize,
    period: f64,
    /// What each submission not read yet was for, the first at `first`
    for_what: VecDeque<String>,
    first: usize,
    /// When the queue's clock was at none, by the processor's
    zero: Instant,
}

unsafe impl Send for Stamps {}

static REAL: AtomicUsize = AtomicUsize::new(0);
static STAMPS: Mutex<Option<HashMap<usize, Option<Stamps>>>> = Mutex::new(None);

impl Stamps {
    fn new(queue: &ID3D12CommandQueue) -> Option<Self> {
        let most = MOST.load(Ordering::SeqCst);
        unsafe {
            if queue.GetDesc().Type != D3D12_COMMAND_LIST_TYPE_DIRECT {
                return None;
            }
            let mut device: Option<ID3D12Device> = None;
            queue.GetDevice(&mut device).ok()?;
            let device = device?;
            let mut heap: Option<ID3D12QueryHeap> = None;
            device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: most as u32 * 2, NodeMask: 0 }, &mut heap).ok()?;
            let heap = heap?;
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: most as u64 * 16,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_UNKNOWN,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let mut read: Option<ID3D12Resource> = None;
            device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() }, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut read).ok()?;
            let read = read?;
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).ok()?;
            let lists = (0..most as u32 * 2)
                .map(|at| {
                    let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
                    list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, at);
                    list.ResolveQueryData(&heap, D3D12_QUERY_TYPE_TIMESTAMP, at, 1, &read, at as u64 * 8);
                    list.Close().unwrap();
                    Some(list.cast().unwrap())
                })
                .collect();
            let period = 1e3 / queue.GetTimestampFrequency().ok()? as f64;
            let (mut gpu, mut then, mut now, mut second) = (0, 0, 0, 0);
            queue.GetClockCalibration(&mut gpu, &mut then).ok()?;
            QueryPerformanceCounter(&mut now).ok()?;
            QueryPerformanceFrequency(&mut second).ok()?;
            let zero = Instant::now() - Duration::from_secs_f64((now as u64 - then) as f64 / second as f64 + gpu as f64 * period / 1e3);
            Some(Stamps { _allocator: allocator, _heap: heap, read, lists, most, period, for_what: VecDeque::new(), first: 0, zero })
        }
    }
}

type Execute = unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void);

unsafe extern "system" fn execute(this: *mut c_void, count: u32, lists: *const *mut c_void) {
    let real: Execute = std::mem::transmute(REAL.load(Ordering::SeqCst));
    let mut stamps = STAMPS.lock().unwrap();
    let queue = ID3D12CommandQueue::from_raw_borrowed(&this).unwrap();
    let stamps = stamps.get_or_insert_with(HashMap::default);
    let Some(stamps) = stamps.entry(this as usize).or_insert_with(|| Stamps::new(queue)).as_mut().filter(|stamps| stamps.for_what.len() < stamps.most) else {
        return real(this, count, lists);
    };
    let at = (stamps.first + stamps.for_what.len()) % stamps.most * 2;
    let thread = std::thread::current();
    stamps.for_what.push_back(format!("{} {}", thread.name().unwrap_or("unnamed"), super::super::super::gpu_census::current()));
    // As one with what's submitted, each on its own a list of one
    let stamp = |at: usize| {
        let list = [stamps.lists[at].as_ref().unwrap().as_raw()];
        real(this, 1, list.as_ptr());
    };
    stamp(at);
    real(this, count, lists);
    stamp(at + 1);
}

/// When the clock the GPU stamps with was at none, by the processor's, and how
/// long each of its ticks takes, in seconds
pub(super) fn clock(device: &ID3D12Device) -> (Instant, f64) {
    unsafe {
        let queue: ID3D12CommandQueue = device.CreateCommandQueue(&Default::default()).unwrap();
        let tick = 1.0 / queue.GetTimestampFrequency().unwrap() as f64;
        let (mut gpu, mut then, mut now, mut second) = (0, 0, 0, 0);
        queue.GetClockCalibration(&mut gpu, &mut then).unwrap();
        QueryPerformanceCounter(&mut now).unwrap();
        QueryPerformanceFrequency(&mut second).unwrap();
        (Instant::now() - Duration::from_secs_f64((now as u64 - then) as f64 / second as f64 + gpu as f64 * tick), tick)
    }
}

/// Has the queues of `device` stamp up to `most` submissions between reads
pub(super) fn hook(device: &ID3D12Device, most: usize) {
    MOST.store(most, Ordering::SeqCst);
    extern "system" {
        fn VirtualProtect(address: *mut c_void, size: usize, protect: u32, old: *mut u32) -> i32;
    }
    unsafe {
        let queue: ID3D12CommandQueue = device.CreateCommandQueue(&Default::default()).unwrap();
        let slot = std::ptr::addr_of!(queue.vtable().ExecuteCommandLists) as *mut usize;
        let mut old = 0;
        assert!(VirtualProtect(slot as *mut c_void, 8, 0x04, &mut old) != 0);
        if *slot != execute as *const () as usize {
            REAL.store(*slot, Ordering::SeqCst);
            *slot = execute as *const () as usize;
        }
        VirtualProtect(slot as *mut c_void, 8, old, &mut old);
        std::mem::forget(queue);
    }
}

/// From and to when each submission since last asked took the GPU, in ms,
/// and what it was for, once the GPU's done with them all
fn submissions() -> Vec<(f64, f64, String)> {
    let ms = |at: Instant, zero: Instant| at.duration_since(zero).as_secs_f64() * 1e3;
    let done = timed(true);
    let Some(zero) = done.iter().map(|(from, ..)| *from).min() else { return Vec::new() };
    done.into_iter().map(|(from, to, what)| (ms(from, zero), ms(to, zero), what)).collect()
}

/// The same by the processor's clock, of those the GPU's done with up to the
/// first it isn't, or `all`, past those left out
pub(super) fn timed(all: bool) -> Vec<(Instant, Instant, String)> {
    let mut out = Vec::new();
    for stamps in STAMPS.lock().unwrap().iter_mut().flat_map(|stamps| stamps.values_mut()).flatten() {
        if stamps.for_what.is_empty() {
            continue;
        }
        let mut at = std::ptr::null_mut();
        unsafe { stamps.read.Map(0, None, Some(&mut at)) }.unwrap();
        let times = unsafe { std::slice::from_raw_parts_mut(at as *mut u64, stamps.most * 2) };
        while !stamps.for_what.is_empty() && (all || times[stamps.first * 2 + 1] != 0) {
            // Cleared, so what the GPU isn't done with is left out rather
            // than counted with an older one's
            let [from, to] = [0, 1].map(|end| std::mem::take(&mut times[stamps.first * 2 + end]) as f64 * stamps.period);
            let what = stamps.for_what.pop_front().unwrap();
            stamps.first = (stamps.first + 1) % stamps.most;
            if from > 0.0 && to >= from {
                out.push((stamps.zero + Duration::from_secs_f64(from / 1e3), stamps.zero + Duration::from_secs_f64(to / 1e3), what));
            }
        }
        unsafe { stamps.read.Unmap(0, None) };
    }
    out
}

/// How long the GPU was at any of them
fn busy(submissions: &[(f64, f64, String)]) -> f64 {
    let mut spans: Vec<(f64, f64)> = submissions.iter().map(|(from, to, _)| (*from, *to)).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut took, mut till) = (0.0, 0.0f64);
    for (from, to) in spans {
        took += (to - from.max(till)).max(0.0);
        till = till.max(to);
    }
    took
}

/// One draw: where, what the trace says of it, and each stage's ms
struct Draw {
    place: usize,
    line: String,
    stages: BTreeMap<String, f64>,
    /// The least it took each way it's compared
    ways: Vec<f64>,
    /// Each of its last stage's dispatches
    fines: Vec<f64>,
}

impl Draw {
    fn all(&self) -> f64 {
        self.stages.values().sum()
    }

    /// `each=` and what follows, each render's stages, the last of which
    /// but for the blurs' are the view's, drawn `again` times
    fn of(place: usize, line: &str, again: usize, compared: usize) -> Option<Draw> {
        let (mut ways, mut fines) = (Vec::new(), Vec::new());
        let mut stages: BTreeMap<String, f64> = BTreeMap::new();
        let mut add = |render: &[(String, f64)]| {
            for (stage, ms) in render {
                *stages.entry(stage.clone()).or_default() += ms;
            }
        };
        let read = |render: &str| -> Vec<(String, f64)> { render.split(',').filter_map(|stage| stage.split_once(':')).filter_map(|(stage, ms)| Some((stage.replace("vello.", ""), ms.parse().ok()?))).collect() };
        let total = |render: &Vec<(String, f64)>| render.iter().map(|(_, ms)| ms).sum::<f64>();
        for (part, each) in line.split("each=[").skip(1).enumerate() {
            let renders: Vec<Vec<(String, f64)>> = each.split(']').next()?.split('|').filter(|render| !render.is_empty()).map(read).collect();
            match part {
                0 => {
                    let views = renders.len().checked_sub(again + 1)?;
                    for source in &renders[..views] {
                        add(&source.iter().map(|(stage, ms)| (format!("source {stage}"), *ms)).collect::<Vec<_>>());
                    }
                    ways = (0..compared).map(|way| renders[views + 1..].iter().skip(way).step_by(compared).map(total).fold(f64::MAX, f64::min)).collect();
                    let least = renders[views..].iter().min_by(|a, b| total(a).total_cmp(&total(b)))?;
                    fines = least.iter().filter(|(stage, _)| stage.contains("apart")).map(|(_, ms)| *ms).collect();
                    add(renders[views..].iter().min_by(|a, b| total(a).total_cmp(&total(b)))?);
                }
                // Blurred again as often, the least of each stage
                _ => {
                    for blurs in renders.chunks(again + 1) {
                        add(blurs.iter().min_by(|a, b| total(a).total_cmp(&total(b)))?);
                    }
                }
            }
        }
        (!stages.is_empty()).then(|| Draw { place, line: line.to_string(), stages, ways, fines })
    }
}

/// What's between `from` and the next space
fn field<'a>(line: &'a str, from: &str) -> &'a str {
    line.split(from).nth(1).and_then(|rest| rest.split_whitespace().next()).unwrap_or("")
}

fn table(mut rows: Vec<(String, f64, usize)>, most: usize) {
    let all: f64 = rows.iter().map(|row| row.1).sum();
    rows.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (name, ms, count) in rows.into_iter().take(most) {
        println!("    {ms:9.2} ms {:5.1}% in {count:5}  {name}", ms / all.max(1e-9) * 100.0);
    }
}

/// Draws each a few times in turn as `ways` say, till it's let go of
struct Compared;

impl Compared {
    fn new(again: usize, ways: &[u32]) -> Compared {
        std::env::set_var("LIGMA_NATIVE_VELLO_TIMES", "1");
        REPEATS.store(again, Ordering::Relaxed);
        *super::super::super::vello::WAYS.lock().unwrap() = ways.to_vec();
        Compared
    }
}

impl Drop for Compared {
    fn drop(&mut self) {
        std::env::remove_var("LIGMA_NATIVE_VELLO_TIMES");
        REPEATS.store(0, Ordering::Relaxed);
        super::super::super::vello::WAYS.lock().unwrap().clear();
        *LINES.lock().unwrap() = None;
    }
}

/// Images far out, where a shape's a few pixels of a tile, are only looked up
/// for those, and all of a pixel's texels at once. One after another, for
/// every pixel of the tile, they took most of what a view of a page took. Told
/// by how much longer it takes than without them, as each GPU has its own pace
#[test]
fn images_far_out() {
    const AGAIN: usize = 24;
    // Without a GPU loading a texel is no wait to be shared, so there's less to
    // gain: 2.3 times, where it was 2.5
    let most_longer = if super::software() { 2.42 } else { 1.65 };
    let _compared = Compared::new(AGAIN, &[0, 1]);
    open("scenes/images", true, |open| {
        // All of it in a tile or two
        let look = Look::new(-50000.0, -30000.0, 0.0156, (1600, 1000));
        // Once its images are there
        open.start(look).rest(Till::Still);
        // The middle one of a few, as others drawing on the GPU meanwhile can
        // make any one of them slower
        let mut times = [0; 5].map(|_| {
            *LINES.lock().unwrap() = Some(Vec::new());
            open.start(look).rest(Till::Still);
            let lines = LINES.lock().unwrap().take().unwrap_or_default();
            let draws: Vec<Draw> = lines.iter().filter_map(|line| Draw::of(0, line, AGAIN, 2)).collect();
            assert!(!draws.is_empty(), "nothing drawn");
            let [with, without] = [0, 1].map(|way| draws.iter().map(|draw| draw.ways[way]).sum::<f64>());
            println!("images_far_out {} draws, {with:.3} ms, {without:.3} ms without images, {:.2} times", draws.len(), with / without);
            with / without
        });
        times.sort_by(f64::total_cmp);
        assert!(times[2] < most_longer, "took {times:.2?} times what it does without images, most {most_longer}");
    });
}

#[test]
#[ignore = "only says how long things take"]
fn gpu_times() {
    std::env::set_var("LIGMA_NATIVE_VELLO_TIMES", "1");
    let again = std::env::var("LIGMA_VISUAL_AGAIN").ok().and_then(|n| n.parse().ok()).unwrap_or(4);
    REPEATS.store(again, Ordering::Relaxed);
    // Bits of `LIGMA_NATIVE_VELLO_ABLATE` to compare, such as `0,128`, and
    // 65536 for all shapes dealt out to tiles at once
    let ways: Vec<u32> = std::env::var("LIGMA_VISUAL_WAYS").unwrap_or("0".into()).split(',').filter_map(|way| way.parse().ok()).collect();
    *super::super::super::vello::WAYS.lock().unwrap() = ways.clone();
    hook(&super::super::super::present::Device::open().expect("a GPU").device, 2048);
    let only = std::env::var("LIGMA_VISUAL_SPEED").unwrap_or_default();
    let mut tours: BTreeMap<String, Vec<Look>> = BTreeMap::new();
    for &(scene, x, y, scale) in super::speed::VIEWS.iter().filter(|(scene, ..)| only.is_empty() || only.split_whitespace().any(|what| scene.contains(what))) {
        tours.entry(format!("scenes/{scene}")).or_default().push(Look::new(x, y, scale, (1600, 1000)));
    }
    if let Ok(own) = std::env::var("LIGMA_VISUAL_OWN") {
        let parts: Vec<&str> = own.split('|').collect();
        let at = |index: usize| parts[index].parse::<f64>().unwrap();
        let start = Look::new(at(1), at(2), at(3), (1600, 1000));
        let step = std::env::var("LIGMA_VISUAL_EVERY").ok().and_then(|n| n.parse().ok()).unwrap_or(0.5);
        tours = [(parts[0].to_string(), (0..(7.0 * 2.55 / step) as usize).filter_map(|n| super::steady::toured(start, n as f64 * step)).collect())].into();
    }
    // Part of the places, `1/3` the second of each 3
    let part = std::env::var("LIGMA_VISUAL_PART").unwrap_or("0/1".into());
    let (from, every) = part.split_once('/').map(|(from, every)| (from.parse().unwrap(), every.parse().unwrap())).unwrap();
    for (index, (scene, looks)) in tours.into_iter().enumerate() {
        open(&scene, true, |open| {
            let mut draws: Vec<Draw> = Vec::new();
            let mut by: BTreeMap<String, (f64, usize)> = BTreeMap::new();
            let (mut whole, mut places) = (0.0, Vec::new());
            // Only the first with `LIGMA_VISUAL_FIRST`, for a recording big
            // enough to be drawn by its tiles, which are kept by the second
            let first = std::env::var_os("LIGMA_VISUAL_FIRST").is_some();
            if first {
                *LINES.lock().unwrap() = Some(Vec::new());
            }
            open.start(looks[0]);
            // Twice, the first time to have the images and buffers it needs
            for pass in if first { 1..2 } else { 0..2 } {
                for (place, look) in looks.iter().enumerate().skip(from).step_by(every) {
                    let stage = if std::path::Path::new(&scene).is_absolute() { open.tab_shown() } else { open.start(*look) };
                    stage.look(*look);
                    stage.rest(if first { Till::Still } else { Till::Shown });
                    // What's shown last is still drawn
                    std::thread::sleep(std::time::Duration::from_millis(15));
                    let took = submissions();
                    let lines = LINES.lock().unwrap().replace(Vec::new()).unwrap_or_default();
                    if pass == 0 {
                        continue;
                    }
                    let took_all = busy(&took);
                    whole += took_all;
                    places.push(took_all);
                    for (from, to, what) in took {
                        let row = by.entry(what).or_default();
                        *row = (row.0 + to - from, row.1 + 1);
                    }
                    draws.extend(lines.iter().filter_map(|line| Draw::of(place, line, again, ways.len())));
                }
            }
            let name = if std::path::Path::new(&scene).is_absolute() { format!("recording {index}") } else { scene.clone() };
            let vello: f64 = draws.iter().map(Draw::all).sum();
            println!("gpu {name}: {} places, {} draws, Vello's {vello:.2} ms once each, all with {again} repeats {whole:.1} ms", looks.len(), draws.len());
            println!("  by thread, what it was for, and submissions");
            table(by.into_iter().map(|(what, (ms, count))| (what, ms, count)).collect(), 12);
            let mut stages: BTreeMap<String, (f64, usize)> = BTreeMap::new();
            for (stage, ms) in draws.iter().flat_map(|draw| &draw.stages) {
                let row = stages.entry(stage.clone()).or_default();
                *row = (row.0 + ms, row.1 + 1);
            }
            if ways.len() > 1 {
                for (index, way) in ways.iter().enumerate() {
                    let sum = |draws: &[Draw]| draws.iter().map(|draw| draw.ways.get(index).copied().unwrap_or(0.0)).sum::<f64>();
                    let mut each: Vec<f64> = draws.iter().filter_map(|draw| draw.ways.get(index).copied()).collect();
                    each.sort_by(|a, b| b.total_cmp(a));
                    println!("  way {way}: {:.2} ms, the 5 most {:.1?}, the 20 most {:.2}", sum(&draws), &each[..each.len().min(5)], each.iter().take(20).sum::<f64>());
                }
            }
            println!("  by stage");
            table(stages.into_iter().map(|(stage, (ms, count))| (stage, ms, count)).collect(), 40);
            draws.sort_by(|a, b| b.all().total_cmp(&a.all()));
            println!("  the 20 that took longest");
            for draw in draws.iter().take(20) {
                let mut stages: Vec<_> = draw.stages.iter().collect();
                stages.sort_by(|a, b| b.1.total_cmp(a.1));
                let stages: Vec<String> = stages.iter().take(6).map(|(stage, ms)| format!("{stage} {ms:.2}")).collect();
                let size = draw.line.split_whitespace().find(|word| word.split_once('x').is_some_and(|(w, h)| w.parse::<u32>().is_ok() && h.parse::<u32>().is_ok_and(|h| h > 32))).unwrap_or("");
                println!("    {:6.2} ms at {:3} px={} {size} units={} scene={} paths={} clips={} blurs={} atlas={} | {}", draw.all(), draw.place, field(&draw.line, "px="), field(&draw.line, "units="), field(&draw.line, "scene="), field(&draw.line, "paths="), field(&draw.line, "clips="), field(&draw.line, "blurs="), field(&draw.line, "atlas="), stages.join(", "));
                println!("              dispatches {:.2?}", draw.fines.iter().filter(|ms| **ms >= 0.02).collect::<Vec<_>>());
                println!("              {}", draw.line.split("took=").nth(1).unwrap_or("").chars().take(150).collect::<String>());
            }
        });
        // They keep the closed renderer's device, and all its memory with it
        *STAMPS.lock().unwrap() = None;
    }
    assert!(!super::super::super::hung::HUNG.load(Ordering::SeqCst), "Windows stopped the GPU meanwhile, see D3D12 above");
}

/// What layers with a blur behind them in 3D take the GPU, those of
/// `LIGMA_VISUAL_OWN="scenes/panes"` or another scene: all of it drawn from
/// nothing, and one of them moved a step at a time
#[test]
#[ignore = "only says how long things take"]
fn frosted_in_3d() {
    use super::page::Page;
    const SIZE: (u32, u32) = (1640, 1160);
    let middle = |mut all: Vec<f64>| {
        all.sort_by(f64::total_cmp);
        (all[all.len() / 2], all[0], all[all.len() * 9 / 10])
    };
    hook(&super::super::super::present::Device::open().expect("a GPU").device, 2048);
    let scene = std::env::var("LIGMA_VISUAL_OWN").unwrap_or("scenes/panes".into());
    open(&scene, true, |open| {
        for scale in [1.0, 2.0] {
            let look = Look::new(0.0, 0.0, scale, SIZE);
            let mut took = Vec::new();
            for round in 0..14 {
                submissions();
                open.start(look).rest(Till::Shown);
                std::thread::sleep(Duration::from_millis(20));
                let all = busy(&submissions());
                // The first has what it needs made
                took.extend((round > 1).then_some(all));
            }
            let (half, least, most) = middle(took);
            println!("\n3d|{scene} at {scale}|from nothing {half:.3} ms, {least:.3} at least, {most:.3} at 90 %");
        }
        let mut page = Page::read(&open.fixture.frames[0]);
        let panes: Vec<u32> = page.ids().into_iter().filter(|&id| page.node(id).op() == "STATIC_TRANSFORM_BINDING" && page.node(id).place().is_some() && page.node(id).get("childIndex").and_then(|child| child.num()).is_some_and(|child| page.node(child as u32).op() == "METADATA")).collect();
        let scale = 2.0;
        let mut look = Look::new(0.0, 0.0, scale, SIZE);
        let (mut all, mut worst) = (Vec::new(), Vec::new());
        for index in 0..8 {
            let id = panes[(index * 2 + 1) * panes.len() / 16];
            let (x, y) = page.origin(page.id(id));
            look = Look { x: (x as f64 - 300.0).max(0.0), y: (y as f64 - 200.0).max(0.0), ..look };
            let was = page.node(id).place().unwrap();
            let stage = open.tab();
            stage.send(&page.whole(), |header| look.put(header));
            stage.still();
            let mut took = Vec::new();
            for step in 0..24 {
                let by = step as f32 * 0.5;
                let body = page.edit(&[id], |_, _, node| node.put((was.0 + by, was.1 + by * 0.4)));
                submissions();
                stage.send(&body, |header| look.put(header));
                stage.rest(Till::Shown);
                std::thread::sleep(Duration::from_millis(8));
                took.push(busy(&submissions()));
            }
            let (half, _, most) = middle(took.split_off(4));
            all.push(half);
            worst.push(most);
        }
        println!("3d|{scene} moved at {scale}|a step {:.3} ms, each layer's {all:.2?}, at 90 % {worst:.2?}", all.iter().sum::<f64>() / all.len() as f64);
        *STAMPS.lock().unwrap() = None;
    });
}
