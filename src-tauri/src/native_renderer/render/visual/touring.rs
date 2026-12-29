//! What the GPU's memory is held for as a big page is toured, in and out of
//! places on it, and once the view's still again, as measured in the app. Not
//! a test that fails, as it's for a recording of your own, as `zooming` is:
//! `LIGMA_VISUAL_OWN="path|x|y|scale"`, with `LIGMA_NATIVE_DEV=1` and
//! `LIGMA_NATIVE_CENSUS=1` for what it's for, in a window of 2560x1300 or
//! `LIGMA_VISUAL_SIZE=3840x2160`

use crate::native_renderer::fast::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::super::super::{committed, gpu_census};
use super::super::{Painter, TileKey, HOLDS, PASSES};

use super::stage::{Till, FETCHES};
use super::zooming::{self, Watched, WATCHED};
use super::{open, Look, RAN_OUT};

/// When each tile and image was last in view, what's held by how long ago
/// that was, now, up to 1, 2 and 4 s and longer, and how many came back into
/// view after as long
#[derive(Default)]
pub struct Ages {
    tiles: HashMap<TileKey, Instant>,
    images: HashMap<String, (Instant, i32)>,
    held: [[usize; 5]; 2],
    back: [[usize; 5]; 2],
    rows: Vec<(Instant, [[usize; 5]; 2])>,
}

pub static AGES: Mutex<Option<Ages>> = Mutex::new(None);

fn age(at: Instant) -> usize {
    [0.05, 1.0, 2.0, 4.0].iter().position(|most| at.elapsed().as_secs_f64() < *most).unwrap_or(4)
}

impl Painter {
    pub(in crate::native_renderer::render) fn watch_ages(&self, shown: &crate::native_renderer::fast::HashSet<String>) {
        let mut ages = AGES.lock().unwrap();
        let Some(ages) = ages.as_mut() else { return };
        ages.held = Default::default();
        let on = self.shown_tiles();
        for (key, tile) in &self.tiles {
            if self.is_blank(key) {
                continue;
            }
            let now = tile.used == self.frame || on.contains(key);
            let last = ages.tiles.entry(*key).or_insert_with(Instant::now);
            if now {
                ages.back[0][age(*last)] += 1;
                *last = Instant::now();
            }
            ages.held[0][age(*last)] += (tile.tex.width * tile.tex.height * 4) as usize;
        }
        ages.tiles.retain(|key, _| self.tiles.contains_key(key));
        let mut once = crate::native_renderer::fast::HashSet::default();
        for (key, img) in &self.images {
            let last = ages.images.entry(key.clone()).or_insert_with(|| (Instant::now(), 0));
            if shown.contains(key) {
                ages.back[1][age(last.0)] += 1;
                *last = (Instant::now(), img.image.width());
            }
            if once.insert(img.id()) {
                ages.held[1][age(last.0)] += img.bytes();
            }
        }
        let held = ages.held;
        ages.rows.push((Instant::now(), held));
    }
}

const STEP: Duration = Duration::from_millis(5);
/// How often it's looked at
const EACH: Duration = Duration::from_millis(100);

/// Bytes this process has on the GPU, and of the computer's that it uses,
/// of the GPU it has the most on, as one's listed again
pub(super) fn both() -> [u64; 2] {
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::*;
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1() }.unwrap();
    let mut seen = crate::native_renderer::fast::HashSet::default();
    let mut out = [0; 2];
    for adapter in (0..).map_while(|at| unsafe { factory.EnumAdapters1(at) }.ok()) {
        let luid = unsafe { adapter.GetDesc1() }.unwrap().AdapterLuid;
        let Ok(adapter) = adapter.cast::<IDXGIAdapter3>() else { continue };
        if !seen.insert((luid.HighPart, luid.LowPart)) {
            continue;
        }
        for (sum, group) in out.iter_mut().zip([DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL]) {
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            if unsafe { adapter.QueryVideoMemoryInfo(0, group, &mut info) }.is_ok() {
                *sum = info.CurrentUsage.max(*sum);
            }
        }
    }
    out
}

fn gpu_used() -> u64 {
    both()[0]
}

/// Bytes of each kind of Skia's heaps, and of what's placed in them
fn heaps() -> Vec<(u64, u64)> {
    committed::holds().0.into_iter().map(|(all, used)| (all << 20, used << 20)).collect()
}

/// How big the window is
fn size() -> (u32, u32) {
    let asked = std::env::var("LIGMA_VISUAL_SIZE").ok();
    asked.and_then(|size| size.split_once('x').map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap()))).unwrap_or((2560, 1300))
}

struct Sample {
    at: f64,
    used: u64,
    kinds: HashMap<String, (u64, u64)>,
}

#[test]
#[ignore = "only says what it takes"]
fn touring() {
    let Ok(own) = std::env::var("LIGMA_VISUAL_OWN") else { return };
    let parts: Vec<&str> = own.split('|').collect();
    let number = |index: usize| parts[index].parse::<f64>().unwrap();
    let out = Look::new(number(1), number(2), number(3), size());
    let (wide, high) = (out.size.0 as f64, out.size.1 as f64);
    let set = |name: &str, or: f64| std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(or);
    let rests: Vec<f64> = std::env::var("LIGMA_VISUAL_RESTS").unwrap_or("1 2 4 6 10 12 24 33".into()).split(' ').map(|at| at.parse().unwrap()).collect();
    let stops = set("LIGMA_VISUAL_PLACES", 7.0) as usize;
    let mb = |bytes: u64| bytes as f64 / 1048576.0;
    FETCHES.store(8, Ordering::Relaxed);
    open(parts[0], true, |open| {
        let stage = open.start(out);
        stage.rest(Till::Shown);
        *WATCHED.lock().unwrap() = Some(Watched::default());
        stage.look(out.moved(1.0, 0.0));
        stage.rest(Till::Shown);
        let first = WATCHED.lock().unwrap().take().unwrap();
        let mut places = zooming::places(&first.places, stops);
        // Of a page with no images, the middle of what it began with
        if places.is_empty() {
            places.push((out.x + wide / 2.0 / out.scale, out.y + high / 2.0 / out.scale));
        }
        let all = first.all;
        stage.sleep();
        std::thread::sleep(Duration::from_millis(1500));
        println!("touring: at rest {:.0} MB", mb(gpu_used()));
        PASSES.lock().unwrap().clear();
        println!("touring: at rest {:.0} MB of the computer's", mb(both()[1]));
        *WATCHED.lock().unwrap() = Some(Watched::default());
        *AGES.lock().unwrap() = Some(Ages::default());
        let (asked, ran_out) = (stage.images.asked.load(Ordering::Relaxed), RAN_OUT.load(Ordering::Relaxed));
        let began = Instant::now();
        let stop = AtomicBool::new(false);
        let samples: Mutex<Vec<Sample>> = Mutex::default();
        let peak: Mutex<(u64, f64, String)> = Mutex::default();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let used = gpu_used();
                    let at = began.elapsed().as_secs_f64();
                    let mut kinds = gpu_census::sums();
                    for (name, (all, used)) in ["tiny", "textures", "targets", "mid targets", "big targets", "uploads"].iter().zip(heaps()) {
                        kinds.insert(format!("skia's {name}"), (all, used));
                    }
                    kinds.insert("~textures".into(), (super::super::super::present::HELD.load(Ordering::Relaxed) as u64, 0));
                    for (name, held) in ["images", "skia cache", "skia unused", "images gone"].iter().zip(&HOLDS) {
                        kinds.insert(format!("~{name}"), (held.load(Ordering::Relaxed) as u64, 0));
                    }
                    let mut peak = peak.lock().unwrap();
                    if used > peak.0 + (8 << 20) {
                        *peak = (used, at, gpu_census::report());
                    }
                    drop(peak);
                    samples.lock().unwrap().push(Sample { at, used, kinds });
                    std::thread::sleep(EACH);
                }
            });
            let lasts = set("LIGMA_VISUAL_TOUR", 28.0) / stops as f64;
            let whole = (wide / all.width().max(1.0) as f64).min(high / all.height().max(1.0) as f64).max(0.0156);
            for (index, (x, y)) in places.iter().enumerate() {
                let close = [1.0, 0.5, 2.0, 0.25][index % 4];
                let started = Instant::now();
                let mut next = started;
                loop {
                    // In over a third of it, about for a third, and out
                    let part = started.elapsed().as_secs_f64() / lasts;
                    if part >= 1.0 {
                        break;
                    }
                    let deep = (part * 3.0).min((1.0 - part) * 3.0).clamp(0.0, 1.0);
                    let scale = whole * f64::powf(close / whole, deep);
                    let along = ((part - 1.0 / 3.0) * 3.0).clamp(0.0, 1.0) * 1800.0 / close;
                    let (x, y) = (x + along, y + along * 0.3);
                    stage.look(Look { x: x - wide / 2.0 / scale, y: y - high / 2.0 / scale, scale, ..out }.on_pixels());
                    next += STEP;
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                }
            }
            let stopped = began.elapsed().as_secs_f64();
            let mut passes: Vec<f64> = std::mem::take(&mut *PASSES.lock().unwrap());
            passes.sort_by(f64::total_cmp);
            let at = |part: f64| passes[((passes.len() - 1) as f64 * part) as usize];
            println!("touring: {} passes, half {:.2} ms, 95 of 100 {:.2}, 99 {:.2}, longest {:.1}, {:.0} ms busy", passes.len(), at(0.5), at(0.95), at(0.99), at(1.0), passes.iter().sum::<f64>());
            println!("touring: {} images had, {} drawn again for room", stage.images.asked.load(Ordering::Relaxed) - asked, RAN_OUT.load(Ordering::Relaxed) - ran_out);
            let left = Instant::now();
            for rest in &rests {
                std::thread::sleep(Duration::from_secs_f64(*rest).saturating_sub(left.elapsed()));
                println!("touring: {rest} s after {:.0} MB", mb(gpu_used()));
                if [4.0, 33.0].contains(rest) {
                    println!("{}", gpu_census::report());
                }
            }
            println!("touring: {} images had by then", stage.images.asked.load(Ordering::Relaxed) - asked);
            stop.store(true, Ordering::Relaxed);
            println!("touring: images by why, {:?}:", zooming::WHY);
            let watched = WATCHED.lock().unwrap().take().unwrap();
            let mut next = began;
            for (at, bytes) in watched.passes() {
                if at >= next {
                    next = at + Duration::from_millis(1000);
                    println!("{:6.1} {}", (at - began).as_secs_f64(), bytes.iter().map(|bytes| format!("{:5}", bytes >> 20)).collect::<String>());
                }
            }
            let ages = AGES.lock().unwrap().take().unwrap();
            println!("touring: MB of tiles, then images, by when last in view, now, to 1, 2, 4 s, more; back in view after as long {:?}", ages.back);
            let mut next = began;
            for (at, held) in ages.rows {
                if at >= next {
                    next = at + Duration::from_millis(1000);
                    println!("{:6.1} {} |{}", (at - began).as_secs_f64(), held[0].iter().map(|bytes| format!("{:5}", bytes >> 20)).collect::<String>(), held[1].iter().map(|bytes| format!("{:5}", bytes >> 20)).collect::<String>());
                }
            }
            let samples = samples.lock().unwrap();
            let moving: Vec<&Sample> = samples.iter().filter(|sample| sample.at < stopped).collect();
            let mean = moving.iter().map(|sample| mb(sample.used)).sum::<f64>() / moving.len() as f64;
            let peak = peak.lock().unwrap();
            println!("touring: moving {mean:.0} MB on average, {:.0} at most, at {:.1} s:\n{}", moving.iter().map(|sample| mb(sample.used)).fold(0.0, f64::max), peak.1, peak.2);
            // Biggest by how much of it for how long
            let mut sums: HashMap<&str, (f64, f64, f64)> = HashMap::default();
            for sample in &moving {
                for (kind, (bytes, used)) in &sample.kinds {
                    let sum = sums.entry(kind).or_default();
                    *sum = (sum.0 + mb(*bytes), sum.1 + mb(*used), sum.2.max(mb(*bytes)));
                }
            }
            let mut rows: Vec<_> = sums.into_iter().collect();
            rows.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0));
            println!("touring: MB on average, used of it, at most, then every 2 s till rest and after:");
            for (kind, (bytes, used, most)) in rows.iter().take(40) {
                let over: Vec<String> = samples.iter().step_by(20).map(|sample| sample.kinds.get(*kind).map_or("0".into(), |held| format!("{:.0}", mb(held.0)))).collect();
                println!("{:7.1} {:7.1} {most:7.1}  {kind}: {}", bytes / moving.len() as f64, used / moving.len() as f64, over.join(" "));
            }
            let over: Vec<String> = samples.iter().step_by(20).map(|sample| format!("{:.0}", mb(sample.used))).collect();
            println!("touring: all {}", over.join(" "));
        });
    });
}

/// What a still view takes, then one of nothing at all
#[test]
#[ignore = "only says what it takes"]
fn resting() {
    let Ok(own) = std::env::var("LIGMA_VISUAL_OWN") else { return };
    let parts: Vec<&str> = own.split('|').collect();
    let number = |index: usize| parts[index].parse::<f64>().unwrap();
    let out = Look::new(number(1), number(2), number(3), size());
    open(parts[0], true, |open| {
        let stage = open.start(out);
        for (name, look) in [("all of it", out), ("nothing", Look { scale: 1.0, ..out.moved(1e7, 1e7) })] {
            stage.look(look);
            stage.rest(Till::Shown);
            // Past `FREE_AFTER`
            std::thread::sleep(Duration::from_secs(34));
            println!("resting: {name} takes {} MB, and {} MB of the computer's, {} of it textures", both()[0] >> 20, both()[1] >> 20, super::super::super::present::HELD.load(Ordering::Relaxed) >> 20);
            println!("{}", gpu_census::report());
        }
    });
}
