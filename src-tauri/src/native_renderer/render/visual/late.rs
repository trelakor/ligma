//! Frames that come later than the screen's next refresh as the view moves
//! over a file that's long been there, through all that's let go of at rest
//! and after, and what each waited for: Ligma's own work, or the computer's
//! at something else. Not a test that fails, as each computer takes its own
//! time: `renderer-tests late::late --ignored --nocapture --test-threads=1`,
//! `LIGMA_VISUAL_SPEED="sway wheel"` only those moves,
//! `LIGMA_VISUAL_OWN="path"` for a recording of your own, seen as it was
//! recorded, or `path|x|y|scale`, `LIGMA_VISUAL_WAYS="8/400 9999/400"` for each
//! move with Vello's `COARSE_EACH` and `PAUSE_AFTER` at each of those in turn

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ::vello::{COARSE_EACH, PAUSE_AFTER};

use super::super::super::present::SHOWN;
use super::super::super::span::{cycles, Timed, PASSES};
use super::super::super::vello::RENDER_TIMES;
use super::editing::{edits, Scene};
use super::stage::{header, Stage, Till, FETCHES};
use super::{gpu_times, open, Look};

/// Where a hand has the view `at` seconds into each move, none while it rests
type Path = fn(Look, f64) -> Option<Look>;

/// To and fro over what's drawn already
fn sway(start: Look, at: f64) -> Option<Look> {
    Some(start.moved(240.0 * (at * 1.7).sin(), 90.0 * (at * 2.3).sin()))
}

/// Round in a wide circle
fn pan(start: Look, at: f64) -> Option<Look> {
    Some(start.moved(2600.0 * (at * 0.7).sin(), 2600.0 * (1.0 - (at * 0.7).cos())))
}

/// In and out as a wheel that turns freely does, a bit each refresh
fn wheel(start: Look, at: f64) -> Option<Look> {
    const TURN: f64 = 80.0;
    let turned = (at * 100.0) % (TURN * 2.0);
    Some(start.zoomed(start.scale * 1.02f64.powf(turned.min(TURN * 2.0 - turned) - TURN / 2.0)))
}

/// In and out as two fingers do, and a little across
fn pinch(start: Look, at: f64) -> Option<Look> {
    Some(start.moved(200.0 * (at * 0.9).sin(), 0.0).zoomed(start.scale * 2f64.powf(1.5 * (at * 1.9).sin())))
}

/// Out till the page is small, across, and in elsewhere
fn far(start: Look, at: f64) -> Option<Look> {
    let out = 0.5 - 0.5 * (at * 2.1).cos();
    Some(start.moved(900.0 * (at * 0.6).sin(), 0.0).zoomed(start.scale * 0.04f64.powf(out)))
}

/// Set off after rests of each length something's let go of after, to where
/// it wasn't
fn rests(start: Look, at: f64) -> Option<Look> {
    const RESTS: [f64; 9] = [0.3, 1.0, 2.9, 3.0, 3.05, 3.2, 9.95, 10.1, 30.05];
    const MOVES: f64 = 1.2;
    let mut from = 0.0;
    for (count, rest) in RESTS.into_iter().enumerate() {
        if at < from + rest {
            return None;
        }
        from += rest;
        if at < from + MOVES {
            let far = 1500.0 * (count as f64 + (at - from) / MOVES);
            return Some(start.moved(far, 0.0).zoomed(start.scale * 2f64.powf(((at - from) / MOVES * std::f64::consts::TAU).sin())));
        }
        from += MOVES;
    }
    None
}

const MOVES: [(&str, Path, f64); 7] = [("sway", sway, 34.0), ("rests", rests, 75.5), ("pan", pan, 9.0), ("wheel", wheel, 8.0), ("pinch", pinch, 8.0), ("far", far, 9.0), ("sway again", sway, 6.0)];

/// What the computer was like meanwhile: when Windows' own compositor went
/// round, and each time a thread that only sleeps was woken over 2 ms late
#[derive(Default)]
struct Witness {
    composed: Vec<Instant>,
    slept: Vec<(Instant, Duration)>,
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmFlush() -> i32;
    fn DwmGetCompositionTimingInfo(window: isize, info: *mut Timing) -> i32;
}

#[repr(C, packed(1))]
struct Timing {
    size: u32,
    rate: [u32; 2],
    refresh: u64,
    rest: [u8; 272],
}

/// How long the screen shows each frame
fn refresh() -> Duration {
    let mut frequency = 0;
    let _ = unsafe { windows::Win32::System::Performance::QueryPerformanceFrequency(&mut frequency) };
    let mut timing = Timing { size: 0, rate: [0; 2], refresh: 0, rest: [0; 272] };
    timing.size = std::mem::size_of::<Timing>() as u32;
    let said = unsafe { DwmGetCompositionTimingInfo(0, &mut timing) };
    let refresh = { timing.refresh };
    assert!(said == 0 && refresh > 0, "the compositor doesn't say: {said:#x}");
    Duration::from_secs_f64(refresh as f64 / frequency as f64)
}

/// Cycles of the processor a millisecond
fn cycles_a_ms() -> f64 {
    let (began, from) = (Instant::now(), cycles());
    while began.elapsed() < Duration::from_millis(30) {
        std::hint::spin_loop();
    }
    (cycles() - from) as f64 / (began.elapsed().as_secs_f64() * 1e3)
}

fn ms(took: Duration) -> f64 {
    took.as_secs_f64() * 1e3
}

struct Seen {
    passes: Vec<Timed>,
    shown: Vec<Instant>,
    sent: Vec<Instant>,
    witness: Witness,
    /// What was on the GPU from and till when, with `LIGMA_VISUAL_STAMPS`
    stamps: Vec<(Instant, Instant, String)>,
}

/// Runs `drive` till it's done while all that's done meanwhile is noted
fn seen(drive: impl FnOnce(&mut Vec<Instant>)) -> Seen {
    PASSES.lock().unwrap().replace(Vec::new());
    SHOWN.lock().unwrap().replace(Vec::new());
    let (stop, mut sent) = (AtomicBool::new(false), Vec::new());
    gpu_times::timed(true);
    RENDER_TIMES.lock().unwrap().clear();
    ::vello::GPU_PASSES.lock().unwrap().replace(Vec::new());
    let (witness, mut stamps) = std::thread::scope(|scope| {
        let composing = scope.spawn(|| {
            let mut composed = Vec::new();
            while !stop.load(Ordering::Relaxed) {
                unsafe { DwmFlush() };
                composed.push(Instant::now());
            }
            composed
        });
        let sleeping = scope.spawn(|| {
            let mut slept = Vec::new();
            while !stop.load(Ordering::Relaxed) {
                let at = Instant::now();
                super::super::super::run::sleep_fine(Duration::from_millis(1));
                let took = at.elapsed();
                if took > Duration::from_millis(3) {
                    slept.push((at, took));
                }
            }
            slept
        });
        let stamping = scope.spawn(|| {
            let mut stamps = Vec::new();
            while !stop.load(Ordering::Relaxed) {
                stamps.extend(gpu_times::timed(false));
                std::thread::sleep(Duration::from_millis(5));
            }
            stamps
        });
        drive(&mut sent);
        stop.store(true, Ordering::Relaxed);
        (Witness { composed: composing.join().unwrap(), slept: sleeping.join().unwrap() }, stamping.join().unwrap())
    });
    stamps.extend(gpu_times::timed(true));
    if let Some(passes) = ::vello::GPU_PASSES.lock().unwrap().take() {
        let (zero, tick) = gpu_times::clock(&super::super::super::present::Device::open().expect("a GPU").device);
        let at = |stamp: u64| zero + Duration::from_secs_f64(stamp as f64 * tick);
        stamps.extend(passes.into_iter().filter(|(_, [from, to])| *from > 0 && to > from).map(|(what, [from, to])| (at(from), at(to), what.to_string())));
    }
    let passes = PASSES.lock().unwrap().take().unwrap_or_default();
    let shown = SHOWN.lock().unwrap().take().unwrap_or_default().into_iter().map(|(on, ..)| on).collect();
    Seen { passes, shown, sent, witness, stamps }
}

/// Whose a late frame was, by what the thread that shows them waited in the
/// longest past what each frame does
fn blame(from: Instant, to: Instant, seen: &Seen, refresh: Duration, a_ms: f64) -> (String, bool) {
    let within = |began: Instant, ended: Instant| ms(ended.min(to).saturating_duration_since(began.max(from)));
    let of = |pass: &Timed| within(pass.began, pass.began + pass.took);
    let late = ms(to - from) - ms(refresh);
    let sent = seen.sent.windows(2).filter(|two| two[1] > from && two[0] < to).map(|two| ms(two[1] - two[0])).fold(0.0, f64::max);
    let own = seen.passes.iter().filter(|pass| pass.thread == "native-present").max_by(|a, b| of(a).total_cmp(&of(b)));
    let Some((own, step)) = own.and_then(|own| Some((own, (0..own.steps.len()).max_by_key(|&at| own.steps[at].1)?))) else { return ("nothing timed".into(), true) };
    let (name, took) = own.steps[step];
    let ran = own.cycles[step] as f64 / a_ms;
    let gpu = |thread: &str| seen.passes.iter().filter(|pass| pass.thread == thread).map(of).fold(0.0, f64::max);
    let (frames, tiles) = (gpu("GPU, frames"), gpu("GPU, tiles"));
    let composed = seen.witness.composed.windows(2).filter(|two| two[1] > from && two[0] < to).map(|two| ms(two[1] - two[0])).fold(0.0, f64::max);
    let slept = seen.witness.slept.iter().filter(|(at, took)| *at < to && *at + *took > from).map(|(_, took)| ms(*took)).fold(0.0, f64::max);
    let beat = composed > ms(refresh) * 1.6;
    match name {
        "wait for something new" if sent > ms(refresh) + late.min(4.0) * 0.7 => (format!("the hand's own thread woke late ({sent:.1} ms)"), false),
        "wait for something new" => (format!("nothing new to show, though the view moved, compositor {composed:.1}"), !beat),
        "room in the swap chain" if tiles > 1.5 => (format!("room in the swap chain, the GPU at tiles {tiles:.1} and the frame {frames:.1}, compositor {composed:.1}"), true),
        "room in the swap chain" if beat => (format!("room in the swap chain, the compositor itself {composed:.1}, the frame {frames:.1} on the GPU, none of ours beside"), false),
        "room in the swap chain" => (format!("room in the swap chain, the frame {frames:.1} on the GPU, none of ours beside, compositor {composed:.1}"), frames > ms(refresh) * 0.8),
        _ if ran > ms(took) * 0.6 => (format!("{name} {:.1} ms, all of it work", ms(took)), true),
        _ => (format!("{name} {:.1} ms, of which it ran {ran:.1}, a sleeper {slept:.1} late", ms(took)), slept < 4.0),
    }
}

fn spread(what: &str, mut gaps: Vec<f64>, late: usize) {
    gaps.sort_by(f64::total_cmp);
    let at = |part: f64| gaps.get(((gaps.len().max(1) - 1) as f64 * part).ceil() as usize).copied().unwrap_or(0.0);
    println!("frames|{what}|{}|median {:.2}|p99 {:.2}|worst {:.2}|late {late}", gaps.len(), at(0.5), at(0.99), at(1.0));
}

fn say(what: &str, seen: &Seen, refresh: Duration, a_ms: f64) {
    let began = seen.sent[0];
    let moves = |at: Instant| {
        let next = seen.sent.partition_point(|sent| *sent <= at);
        next > 0 && next < seen.sent.len() && seen.sent[next] - seen.sent[next - 1] < Duration::from_millis(60)
    };
    let gaps: Vec<(Instant, Instant)> = seen.shown.windows(2).map(|two| (two[0], two[1])).filter(|(from, to)| moves(*from) && moves(*to)).collect();
    let late: Vec<_> = gaps.iter().filter(|(from, to)| *to - *from > refresh * 3 / 2).copied().collect();
    let beats: Vec<f64> = seen.witness.composed.windows(2).map(|two| ms(two[1] - two[0])).collect();
    spread(what, gaps.iter().map(|(from, to)| ms(*to - *from)).collect(), late.len());
    println!("  of a refresh of {:.2} ms. The compositor missed {} of {} beats, a sleeper was woken late {} times", ms(refresh), beats.iter().filter(|beat| **beat > ms(refresh) * 1.6).count(), beats.len(), seen.witness.slept.len());
    let mut by: BTreeMap<(bool, String), (usize, f64)> = BTreeMap::new();
    for (index, (from, to)) in late.iter().enumerate() {
        let (cause, ours) = blame(*from, *to, seen, refresh, a_ms);
        let took = ms(*to - *from);
        let kind: String = cause.split(|c: char| c == ',' || c == '(' || c.is_ascii_digit()).next().unwrap_or_default().trim().into();
        let row = by.entry((ours, kind)).or_default();
        *row = (row.0 + 1, row.1.max(took));
        if index >= 30 && took < ms(refresh) * 4.0 {
            continue;
        }
        println!("  {} at {:.3} s, {took:.1} ms: {cause}", if ours { "OURS " } else { "other" }, (*from - began).as_secs_f64());
        let since = |at: Instant| if at >= *from { ms(at - *from) } else { -ms(*from - at) };
        let mut beside: Vec<&Timed> = seen.passes.iter().filter(|pass| pass.began < *to && pass.began + pass.took > *from && pass.took > Duration::from_micros(700)).collect();
        beside.sort_by_key(|pass| pass.began);
        for pass in beside.into_iter().take(14) {
            println!("      {:6.1} to {:6.1} {}, ran {:.1}: {}", since(pass.began), since(pass.began + pass.took), pass.thread, pass.cycles.iter().sum::<u64>() as f64 / a_ms, pass.tree.chars().take(300).collect::<String>());
        }
        let mut on: Vec<_> = seen.stamps.iter().filter(|(began, ended, what)| *began < *to && *ended + Duration::from_millis(1) > *from && (*ended - *began > Duration::from_micros(300) || !what.contains('.'))).collect();
        on.sort_by_key(|(began, ..)| *began);
        for (began, ended, what) in on.into_iter().take(40) {
            println!("        on the GPU {:6.2} to {:6.2} {what}", since(*began), since(*ended));
        }
    }
    for ((ours, kind), (count, worst)) in by {
        println!("cause|{what}|{}|{kind}|{count}|worst {worst:.1}", if ours { "ours" } else { "other" });
    }
    // How long the GPU was at each kind of work, what ran side by side once
    let mut on: BTreeMap<&str, Vec<(Instant, Instant)>> = BTreeMap::new();
    for (from, to, what) in &seen.stamps {
        on.entry(what.as_str()).or_default().push((*from, *to));
    }
    for (what_on, mut spans) in on {
        spans.sort();
        let (mut all, mut till) = (Duration::ZERO, spans[0].0);
        for (from, to) in &spans {
            all += to.saturating_duration_since((*from).max(till));
            till = till.max(*to);
        }
        println!("gpu|{what}|{what_on}|{} times|{:.1} ms|{:.3} ms a frame", spans.len(), ms(all), ms(all) / gaps.len().max(1) as f64);
    }
    // Each of Vello's stages, with `LIGMA_NATIVE_VELLO_TIMES`
    let mut stages: BTreeMap<String, (usize, usize, f64, f64)> = BTreeMap::new();
    for line in RENDER_TIMES.lock().unwrap().drain(..) {
        for render in line.split("each=[").skip(1).flat_map(|each| each.split(']').next().unwrap().split('|')) {
            let mut seen: Vec<&str> = Vec::new();
            for (stage, took) in render.split(',').filter_map(|stage| stage.split_once(':')) {
                let took: f64 = took.parse().unwrap();
                let round = seen.iter().filter(|seen| **seen == stage).count();
                seen.push(stage);
                let row = stages.entry(format!("{stage}{}", if round > 0 { ", its next rounds" } else { "" })).or_default();
                *row = (row.0 + 1, row.1 + (took > 1.0) as usize, row.2 + took, row.3.max(took));
            }
        }
    }
    for (stage, (count, over, all, worst)) in stages.into_iter().filter(|(_, row)| row.3 > 0.5) {
        println!("stage|{what}|{stage}|{count}|over 1 ms {over}|mean {:.2}|worst {worst:.2}", all / count as f64);
    }
    // What the thread that draws did longest, late frames or not
    let mut long: Vec<&Timed> = seen.passes.iter().filter(|pass| !pass.thread.starts_with("GPU") && pass.thread != "native-present" && pass.took > Duration::from_millis(12)).collect();
    long.sort_by_key(|pass| std::cmp::Reverse(pass.took));
    for pass in long.into_iter().take(6) {
        println!("  long: {:.3} s {} ran {:.1}: {}", pass.began.saturating_duration_since(began).as_secs_f64(), pass.thread, pass.cycles.iter().sum::<u64>() as f64 / a_ms, pass.tree.chars().take(300).collect::<String>());
    }
}

#[test]
#[ignore = "only says how long things take"]
fn late() {
    let only = std::env::var("LIGMA_VISUAL_SPEED").unwrap_or("sway pan wheel pinch far drag".into());
    let wanted = |what: &str| only.split_whitespace().any(|only| only == what);
    let own = std::env::var("LIGMA_VISUAL_OWN").unwrap_or("scenes/photos|0|0|0.5".into());
    let parts: Vec<&str> = own.split('|').collect();
    let wide = std::env::var("LIGMA_VISUAL_WIDE").ok().and_then(|wide| wide.parse().ok()).unwrap_or(2560u32);
    // As many as the app decodes at once
    FETCHES.store(8, Ordering::Relaxed);
    if std::env::var_os("LIGMA_VISUAL_STAMPS").is_some() {
        gpu_times::hook(&super::super::super::present::Device::open().expect("a GPU").device, 512);
    }
    let (refresh, a_ms) = (refresh(), cycles_a_ms());
    open(parts[0], true, |open| {
        let first = header(&open.fixture.frames[0]);
        let of = |name: &str| first[name].as_f64().unwrap();
        let at = |index: usize| parts.get(index).and_then(|part| part.parse::<f64>().ok());
        let size = (wide, wide * 13 / 25);
        let look = match (at(1), at(2), at(3)) {
            (Some(x), Some(y), Some(scale)) => Look::new(x, y, scale, size),
            _ => Look { dpr: of("dpr"), ..Look::new(-of("ox") / of("scale"), -of("oy") / of("scale"), of("scale"), size) },
        };
        let fixture = open.fixture.clone();
        let stage = open.start(look);
        stage.rest(Till::Still);
        // Once over it all first, for all of it to be there
        for (_, path, lasts) in MOVES.iter().filter(|(what, ..)| wanted(what) && *what != "rests") {
            drive(stage, look, *path, lasts.min(9.0), &mut Vec::new());
        }
        stage.look(look);
        stage.rest(Till::Still);
        let ways = std::env::var("LIGMA_VISUAL_WAYS").unwrap_or_default();
        let ways: Vec<Option<&str>> = if ways.is_empty() { vec![None] } else { ways.split_whitespace().map(Some).collect() };
        for (what, path, lasts) in MOVES {
            if !wanted(what) {
                continue;
            }
            for way in &ways {
                if let Some((each, after)) = way.and_then(|way| way.split_once('/')) {
                    COARSE_EACH.store(each.parse().unwrap(), Ordering::Relaxed);
                    PAUSE_AFTER.store(after.parse().unwrap(), Ordering::Relaxed);
                }
                stage.look(look);
                stage.rest(Till::Shown);
                let seen = seen(|sent| drive(stage, look, path, lasts, sent));
                say(&format!("{what} {}", way.unwrap_or_default()), &seen, refresh, a_ms);
            }
        }
        if !wanted("drag") {
            return;
        }
        let scene = if at(1).is_some() { Scene::big(&fixture, 34, 2500) } else { Scene::own(&fixture, look) };
        let (page, edit) = edits(&scene, "layer", 600).into_iter().find(|(_, edit)| edit.name == "drag a layer").unwrap();
        let mut page = page;
        let near = Look { size, ..edit.near };
        let ready: Vec<_> = edit.steps.iter().map(|body| Stage::ready(body)).collect();
        stage.tab("dragged").send(&page.whole(), |header| near.put(header));
        stage.rest(Till::Still);
        let seen = seen(|sent| {
            for frame in ready {
                unsafe { DwmFlush() };
                stage.send_ready(frame, near);
                sent.push(Instant::now());
            }
        });
        say("drag", &seen, refresh, a_ms);
    });
}

/// Moves the view along `path`, a step as each of the screen's refreshes
/// begins, as the browser has a page draw
fn drive(stage: &mut Stage, start: Look, path: Path, lasts: f64, sent: &mut Vec<Instant>) {
    let (began, mut was) = (Instant::now(), None);
    while began.elapsed().as_secs_f64() < lasts {
        unsafe { DwmFlush() };
        let look = path(start, began.elapsed().as_secs_f64());
        if let Some(look) = look.filter(|look| Some(*look) != was) {
            stage.look(look);
            sent.push(Instant::now());
        }
        was = look;
    }
}
