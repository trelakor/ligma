//! What opening a file takes of the GPU's memory. Not a test that fails, as
//! it's for a recording of a big file of your own, kept out of the
//! repository, and where it's looked at: `LIGMA_VISUAL_OWN="path|x|y|scale"`,
//! or only its path for where it was looked at as it was recorded

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::super::super::{committed, gpu_census};
use super::super::{HOLDS, PASSES};
use super::stage::{Till, FETCHES};
use super::{open, Look};

/// Watched for this long, past when all that opening took is let go of
const LASTS: Duration = Duration::from_secs(20);

/// MB on the card and in ordinary memory for it
pub(super) fn used() -> (u64, u64) {
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::*;
    thread_local! {
        static ADAPTERS: Vec<IDXGIAdapter3> = {
            let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1() }.unwrap();
            (0..).map_while(|at| unsafe { factory.EnumAdapters1(at) }.ok()).filter_map(|adapter| adapter.cast().ok()).collect()
        };
    }
    let of = |group| {
        ADAPTERS.with(|adapters| {
            adapters
                .iter()
                .map(|adapter| {
                    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                    let _ = unsafe { adapter.QueryVideoMemoryInfo(0, group, &mut info) };
                    info.CurrentUsage >> 20
                })
                // Windows says the same of its software renderer
                .max()
                .unwrap_or(0)
        })
    };
    (of(DXGI_MEMORY_SEGMENT_GROUP_LOCAL), of(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL))
}

/// MB by what they're for
fn census() -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    for line in gpu_census::report().lines().skip(1).filter(|line| line.contains(" on ")) {
        let Some((mb, rest)) = line.trim().split_once(" MB") else { continue };
        let what = rest.trim_start().split_once(' ').map_or("", |(_, what)| what);
        *out.entry(what.to_string()).or_default() += mb.trim().parse::<f64>().unwrap_or(0.0);
    }
    out
}

/// `census` from the most of them, in a line, with `LIGMA_NATIVE_CENSUS=1`
pub(super) fn by_purpose() -> String {
    let mut by: Vec<_> = census().into_iter().filter(|(_, mb)| *mb >= 2.0).collect();
    by.sort_by(|a, b| b.1.total_cmp(&a.1));
    by.iter().map(|(what, mb)| format!("{what} {mb:.0}")).collect::<Vec<_>>().join(", ")
}

fn census_of(by: &BTreeMap<String, f64>, kind: &str, thread: &str) -> f64 {
    by.iter().filter(|(what, _)| what.starts_with(kind) && what.ends_with(thread)).map(|(_, mb)| mb).sum()
}

#[test]
#[ignore = "only says what it takes"]
fn opening() {
    let Ok(own) = std::env::var("LIGMA_VISUAL_OWN") else { return };
    let parts: Vec<&str> = own.split('|').collect();
    let look = (parts.len() > 3).then(|| {
        let at = |index: usize| parts[index].parse::<f64>().unwrap();
        Look::new(at(1), at(2), at(3), (1920, 1080))
    });
    // As many as the app decodes at once
    FETCHES.store(8, Ordering::Relaxed);
    let moving = std::env::var_os("LIGMA_VISUAL_MOVING").is_some();
    open(parts[0], true, |open| {
        let fixture = open.fixture.clone();
        // The first tab's the first the renderer draws, as in the app
        let stage = open.tab();
        PASSES.lock().unwrap().clear();
        let stop = AtomicBool::new(false);
        let at_peak = std::sync::Mutex::new(String::new());
        let start = Instant::now();
        let (samples, shown, still, waits) = std::thread::scope(|scope| {
            let watched = scope.spawn(|| {
                let mut samples = Vec::new();
                let mut most = 0;
                while !stop.load(Ordering::Relaxed) {
                    let now = used().0;
                    if now > most {
                        most = now;
                        *at_peak.lock().unwrap() = gpu_census::report();
                    }
                    samples.push((start.elapsed().as_secs_f64(), used(), census(), committed::holds(), HOLDS.each_ref().map(|held| held.load(Ordering::Relaxed) >> 20)));
                    std::thread::sleep(Duration::from_millis(20));
                }
                samples
            });
            stage.send(&fixture.frames[0], |header| {
                if let Some(look) = look {
                    look.put(header);
                }
            });
            let mut waits = Vec::new();
            if moving {
                // To and fro by a few pixels, each frame till it's shown
                while start.elapsed() < Duration::from_secs(6) {
                    let at = Instant::now();
                    let step = if waits.len() / 60 % 2 == 0 { 4.0 } else { -4.0 };
                    stage.nudge(|header| header["ox"] = (header["ox"].as_f64().unwrap() + step).into());
                    let sent = stage.sent();
                    while stage.showing() < sent && at.elapsed() < Duration::from_millis(500) {
                        std::thread::sleep(Duration::from_micros(500));
                    }
                    waits.push(at.elapsed().as_secs_f64() * 1000.0);
                    std::thread::sleep(Duration::from_millis(8).saturating_sub(at.elapsed()));
                }
            }
            stage.rest(Till::Drawn);
            let shown = start.elapsed().as_secs_f64();
            stage.rest(Till::Shown);
            let still = start.elapsed().as_secs_f64();
            std::thread::sleep(LASTS.saturating_sub(start.elapsed()));
            stop.store(true, Ordering::Relaxed);
            (watched.join().unwrap(), shown, still, waits)
        });
        let sorted = |mut all: Vec<f64>| {
            all.sort_by(f64::total_cmp);
            all
        };
        let part = |all: &[f64], part: f64| all.get(((all.len().max(1) - 1) as f64 * part) as usize).copied().unwrap_or(0.0);
        let locals = sorted(samples.iter().map(|sample| sample.1 .0 as f64).collect());
        let rest = samples.last().unwrap().1;
        let over = [100, 200, 300].map(|more| samples.windows(2).filter(|two| two[0].1 .0 > rest.0 + more).map(|two| two[1].0 - two[0].0).sum::<f64>());
        let mean = samples.windows(2).map(|two| two[0].1 .0 as f64 * (two[1].0 - two[0].0)).sum::<f64>() / samples.last().unwrap().0;
        let peak = samples.iter().max_by_key(|sample| sample.1 .0).unwrap();
        let both = samples.iter().max_by_key(|sample| sample.1 .0 + sample.1 .1).unwrap();
        let passes = sorted(PASSES.lock().unwrap().iter().copied().filter(|took| *took >= 0.5).collect());
        println!("opening: drawn {shown:.2}s, all {still:.2}s | local peak {} at {:.1}s, mean {mean:.0}, median {:.0}, rest {}, {:.1}s, {:.1}s and {:.1}s over rest + 100, 200 and 300 | both peak {} at {:.1}s, rest {}", peak.1 .0, peak.0, part(&locals, 0.5), rest.0, over[0], over[1], over[2], both.1 .0 + both.1 .1, both.0, rest.0 + rest.1);
        println!("opening: passes {} busy {:.0}ms, p50 {:.1} p95 {:.1} p99 {:.1} max {:.1}, {} over 16ms", passes.len(), passes.iter().sum::<f64>(), part(&passes, 0.5), part(&passes, 0.95), part(&passes, 0.99), part(&passes, 1.0), passes.iter().filter(|took| **took > 16.0).count());
        if moving {
            let waits = sorted(waits);
            println!("opening: moving, {} frames, shown after p50 {:.1} p95 {:.1} p99 {:.1} max {:.1} ms", waits.len(), part(&waits, 0.5), part(&waits, 0.95), part(&waits, 0.99), part(&waits, 1.0));
        }
        println!("opening: images asked for {}, ran out of room {}", stage.images.asked.load(Ordering::Relaxed), super::RAN_OUT.load(Ordering::Relaxed));
        let mut most: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
        for (at, _, by, ..) in &samples {
            for (what, mb) in by {
                let entry = most.entry(what).or_default();
                if *mb > entry.0 {
                    *entry = (*mb, *at);
                }
            }
        }
        let mut most: Vec<_> = most.into_iter().filter(|(_, (mb, _))| *mb >= 6.0).collect();
        most.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0));
        println!("  Skia's heaps at the peak, tiny, textures, targets, mid, big and uploads, MB and MB in them: {:?}", peak.3 .0);
        println!("  in them, KB: {:?}", peak.3 .1);
        println!("  images, Skia's cache, unused of it and images gone that Vello keeps, MB: {:?}", peak.4);
        for shape in at_peak.lock().unwrap().lines().filter(|line| line.contains(" of ")) {
            println!("  {shape}");
        }
        println!("  {:>7} {:>6} {:>7} {:>7}", "most", "at", "at peak", "rest");
        for (what, (mb, at)) in most {
            let of = |by: &BTreeMap<String, f64>| by.get(what).copied().unwrap_or(0.0);
            println!("  {mb:>7.0} {at:>5.1}s {:>7.0} {:>7.0} {what}", of(&peak.2), of(&samples.last().unwrap().2));
        }
        if std::env::var_os("LIGMA_VISUAL_EACH").is_some() {
            let mut next = 0.0;
            for (at, (local, other), by, placed, holds) in &samples {
                if *at >= next {
                    next = at + 0.25;
                    let skia: u64 = placed.0.iter().map(|(heaps, _)| heaps).sum();
                    let vello = census_of(by, "heap", "native-render") - skia as f64;
                    let mut by: Vec<_> = by.iter().filter(|(_, mb)| **mb >= 15.0).collect();
                    by.sort_by(|a, b| b.1.total_cmp(a.1));
                    println!("{at:>5.2}s {local:>4}+{other:<4} {}", by.iter().map(|(what, mb)| format!("{what} {mb:.0}")).collect::<Vec<_>>().join(", "));
                    println!("            vello's heaps {vello:.0}, images {} cache {} unused {}, {:?} {:?}", holds[0], holds[1], holds[2], placed.0, placed.1.iter().take(4).collect::<Vec<_>>());
                }
            }
        }
    });
}
