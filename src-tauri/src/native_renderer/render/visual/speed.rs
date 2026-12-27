//! How long the GPU takes over scenes. Not a test that fails, as each GPU
//! takes its own time: `npm run test:renderer -- --speed` runs it and compares
//! with the last time it ran

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::super::super::vello::{RENDER_TIMES, REPEATS};
use super::stage::Till;
use super::{open, Look};

/// Each time one's drawn, it's again this many times, and it's drawn from
/// nothing for so long. The least any took is how long it takes, as whatever
/// else uses the GPU meanwhile only makes it longer
const AGAIN: usize = 24;
const LASTS: Duration = Duration::from_millis(2500);

/// Views of what's slowest of each kind
pub(super) const VIEWS: &[(&str, f64, f64, f64)] = &[
    ("dense", 0.0, 0.0, 0.6),
    // Far out, where shapes are drawn with fewer lines
    ("dense", 0.0, 0.0, 0.2),
    // So far that thousands of shapes are in one of the GPU's tiles
    ("dense", 0.0, 0.0, 0.02),
    ("text", 0.0, 0.0, 0.3),
    ("dense", 0.0, 0.0, 1.7),
    ("interface", 0.0, 0.0, 2.2),
    ("clips", 0.0, 0.0, 2.0),
    ("masks", 0.0, 0.0, 2.0),
    ("text", 0.0, 0.0, 2.0),
    ("images", 0.0, 0.0, 2.0),
    ("gradients", 0.0, 0.0, 2.0),
    ("shadows", 0.0, 0.0, 2.0),
    ("blurs", 0.0, 0.0, 2.0),
    ("textures", 0.0, 0.0, 2.0),
    ("glass", 0.0, 0.0, 2.0),
    // Up close, on a frosted box's edge
    ("glass_settings", 18.5, 202.2, 64.0),
    ("blends", 0.0, 0.0, 2.0),
];

/// The views asked for: `VIEWS` of scenes with any of the words in
/// `LIGMA_VISUAL_SPEED`, or of a recording of a file of your own, kept out
/// of the repository, `LIGMA_VISUAL_OWN="path|x|y|scale"`, more of them
/// after `;`
fn views() -> Vec<(String, f64, f64, f64)> {
    if let Ok(own) = std::env::var("LIGMA_VISUAL_OWN") {
        return own
            .split(';')
            .map(|view| {
                let parts: Vec<&str> = view.split('|').collect();
                let at = |index: usize| parts[index].parse::<f64>().unwrap();
                (parts[0].to_string(), at(1), at(2), at(3))
            })
            .collect();
    }
    let only = std::env::var("LIGMA_VISUAL_SPEED").unwrap_or_default();
    let asked = |scene: &str| only.is_empty() || only.split_whitespace().any(|what| scene.contains(what));
    VIEWS.iter().filter(|(scene, ..)| asked(scene)).map(|&(scene, x, y, scale)| (format!("scenes/{scene}"), x, y, scale)).collect()
}

/// What `line` says each render took, all of it and its last stage, such as
/// `renders=0.412(fine0.301),0.409(fine0.298),`: Vello's, then the blurs'
fn renders(line: &str) -> Vec<Vec<(f64, f64)>> {
    let one = |text: &str| {
        let (all, fine) = text.strip_suffix(')')?.split_once("(fine")?;
        Some((all.parse().ok()?, fine.parse().ok()?))
    };
    line.split("renders=").skip(1).map(|part| part.split_whitespace().next().unwrap_or("").split(',').filter_map(one).collect()).collect()
}

/// The least of each `AGAIN` and one, added up
fn least(renders: &[(f64, f64)], took: impl Fn(&(f64, f64)) -> f64) -> f64 {
    renders.chunks(AGAIN + 1).map(|same| same.iter().map(&took).fold(f64::MAX, f64::min)).sum()
}

#[test]
#[ignore = "only says how long things take"]
fn speed() {
    std::env::set_var("LIGMA_NATIVE_VELLO_TIMES", "1");
    // At once rather than in tiles
    std::env::set_var("LIGMA_NATIVE_VELLO_WHOLES", "1");
    REPEATS.store(AGAIN, Ordering::Relaxed);
    for (scene, x, y, scale) in views() {
        let took = open(&scene, true, |open| {
            let mut took: BTreeMap<&str, f64> = BTreeMap::new();
            let start = Instant::now();
            while start.elapsed() < LASTS {
                RENDER_TIMES.lock().unwrap().clear();
                open.start(Look::new(x, y, scale, (1600, 1000))).rest(Till::Shown);
                // Of all that was drawn, what took longest is all of the view
                let mut one: BTreeMap<&str, f64> = BTreeMap::new();
                for line in RENDER_TIMES.lock().unwrap().iter() {
                    let renders = renders(line);
                    // The sources of blurs are drawn before it, once each
                    let Some(view) = renders.first().and_then(|all| all.len().checked_sub(AGAIN + 1).map(|from| &all[from..])) else { continue };
                    let (all, fine) = (least(view, |render| render.0), least(view, |render| render.1));
                    let effects = renders.get(1).map_or(0.0, |blurs| least(blurs, |render| render.0));
                    for (stage, ms) in [("paths", all - fine), ("pixels", fine), ("effects", effects)] {
                        let most = one.entry(stage).or_default();
                        *most = most.max(ms);
                    }
                }
                for (stage, ms) in one {
                    let least = took.entry(stage).or_insert(f64::MAX);
                    *least = least.min(ms);
                }
            }
            let all = took.values().sum();
            took.insert("all", all);
            took
        });
        let scene = scene.rsplit(['/', '\\']).next().unwrap_or_default();
        println!("speed {}", serde_json::json!({ "scene": format!("{scene} at {scale}"), "ms": took }));
    }
}

/// How long a frame to show waits for the GPU while busy scenes are drawn:
/// `LIGMA_VISUAL_SPEED="dense" npm run test:renderer -- --waits`. A job as
/// small as they come, on a queue put first as frames to show are, every 5 ms,
/// with busy tiles put down and taken up again (see `PAUSE_NEVER` in Vello's
/// fine.wgsl) and drawn to their end at once
#[test]
#[ignore = "only says how long things take"]
fn waits() {
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
    let device = super::super::super::present::Device::open().expect("a GPU").device;
    let (queue, list, fence) = unsafe {
        let kind = D3D12_COMMAND_LIST_TYPE_DIRECT;
        let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: kind, Priority: D3D12_COMMAND_QUEUE_PRIORITY_HIGH.0, ..Default::default() }).unwrap();
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind).unwrap();
        let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, kind, &allocator, None).unwrap();
        let buffer = |state| {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: 1 << 16,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_UNKNOWN,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let mut made: Option<ID3D12Resource> = None;
            device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made).unwrap();
            // Kept till the test's over, as the GPU may still use it
            std::mem::ManuallyDrop::new(made.unwrap())
        };
        let (from, to) = (buffer(D3D12_RESOURCE_STATE_COMMON), buffer(D3D12_RESOURCE_STATE_COMMON));
        list.CopyBufferRegion(&*to, 0, &*from, 0, 1 << 16);
        list.Close().unwrap();
        std::mem::forget(allocator);
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        (queue, list.cast::<ID3D12CommandList>().unwrap(), fence)
    };
    let mut value = 0;
    for (scene, x, y, scale) in views() {
        for (name, draws) in [("", 200), ("whole", u32::MAX), ("in rounds", 200)] {
            ::vello::PAUSE_DRAWS.store(draws, Ordering::Relaxed);
            let (stop, warm) = (std::sync::atomic::AtomicBool::new(false), std::sync::atomic::AtomicBool::new(false));
            let (mut waits, drawn) = std::thread::scope(|scope| {
                let shown = scope.spawn(|| {
                    let mut waits = Vec::new();
                    // So the processor's never what's waited for
                    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
                    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
                    while !stop.load(Ordering::Relaxed) {
                        let at = Instant::now();
                        value += 1;
                        unsafe {
                            queue.ExecuteCommandLists(&[Some(list.clone())]);
                            queue.Signal(&fence, value).unwrap();
                            // Without an event it waits till it's reached
                            fence.SetEventOnCompletion(value, windows::Win32::Foundation::HANDLE::default()).unwrap();
                        }
                        let took = at.elapsed();
                        if warm.load(Ordering::Relaxed) {
                            waits.push(took.as_secs_f64() * 1000.0);
                            if took.as_millis() >= 8 {
                                super::super::trace(|| format!("waited {:.1}ms for the GPU", took.as_secs_f64() * 1000.0));
                            }
                        }
                        std::thread::sleep(Duration::from_millis(5).saturating_sub(at.elapsed()));
                    }
                    waits
                });
                let drawn = open(&scene, true, |open| {
                    // Not what's only done as it's opened
                    open.start(Look::new(x, y, scale, (1600, 1000))).rest(Till::Shown);
                    warm.store(true, Ordering::Relaxed);
                    let (start, mut drawn) = (Instant::now(), 0);
                    while start.elapsed() < LASTS {
                        open.start(Look::new(x, y, scale, (1600, 1000))).rest(Till::Shown);
                        drawn += 1;
                    }
                    start.elapsed().as_secs_f64() * 1000.0 / drawn as f64
                });
                stop.store(true, Ordering::Relaxed);
                (shown.join().unwrap(), drawn)
            });
            waits.sort_by(f64::total_cmp);
            let at = |part: f64| waits[((waits.len() - 1) as f64 * part) as usize];
            let short = scene.rsplit('/').next().unwrap_or_default();
            // The first only gets ready what the others need
            if name.is_empty() {
                continue;
            }
            println!("waits {short} at {scale} {name}: half {:.2} most of 10 {:.2} of 100 {:.2} longest {:.2} ms, {} of them, drawn in {drawn:.1} ms", at(0.5), at(0.9), at(0.99), at(1.0), waits.len());
        }
    }
    ::vello::PAUSE_DRAWS.store(200, Ordering::Relaxed);
}
