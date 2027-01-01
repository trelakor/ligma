//! What a pan and a zoom take where Skia draws all of it, and how long it is
//! after till what's shown is as it's to stay. Not a test that fails

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::super::super::span::PASSES;
use super::super::{EXACT_DRAWN, LAST_EXACT, SLICES};
use super::bursts::{Cards, GRAY};
use super::cpu::a_ms;
use super::open;
use super::stage::{Look, Stage};

/// What passes took since asked before: how many, then in ms the middle one,
/// the slowest of 10 and the slowest, the same of the processor's time alone,
/// as others may have it meanwhile, and what that one did most
fn passes() -> String {
    let took = PASSES.lock().unwrap().replace(Vec::new()).unwrap_or_default();
    let took: Vec<_> = took.into_iter().filter(|pass| pass.thread == "native-render" && pass.took > Duration::from_micros(200)).collect();
    let ran = |cycles: u64| cycles as f64 / a_ms();
    let sorted = |mut ms: Vec<f64>| {
        ms.sort_by(f64::total_cmp);
        let at = |part: f64| ms.get(((ms.len() as f64 * part) as usize).min(ms.len().saturating_sub(1))).copied().unwrap_or(0.0);
        format!("{:.1} {:.1} {:.1} ms", at(0.5), at(0.9), at(1.0))
    };
    let slowest = took.iter().max_by_key(|pass| pass.cycles.iter().sum::<u64>());
    let most = slowest.and_then(|pass| pass.steps.iter().zip(&pass.cycles).max_by_key(|(_, cycles)| **cycles)).map(|((step, _), cycles)| format!("{step} {:.1}", ran(*cycles)));
    let (clock, own) = (took.iter().map(|pass| pass.took.as_secs_f64() * 1000.0).collect(), took.iter().map(|pass| ran(pass.cycles.iter().sum())).collect());
    format!("{} passes, {}, its own {}, most in {}", took.len(), sorted(clock), sorted(own), most.unwrap_or_default())
}

/// The view moves `count` times, as often as a screen shows
fn moves(stage: &mut Stage, count: u32, to: impl Fn(f64) -> Look) -> Look {
    let mut next = to(0.0);
    for step in 1..=count {
        next = to(step as f64 / count as f64);
        stage.look(next);
        std::thread::sleep(Duration::from_millis(16));
    }
    next
}

/// When the last exact tile was drawn after `began`, and how many since
fn sharp(began: Instant, drawn: usize) -> String {
    let after = LAST_EXACT.lock().unwrap().map_or(0.0, |at| at.saturating_duration_since(began).as_secs_f64());
    format!("sharp after {after:.2} s, {} tiles", EXACT_DRAWN.load(Ordering::Relaxed) - drawn)
}

/// The window it's in, as LIGMA_VISUAL_SIZE=1900x1000 has it
fn size() -> (u32, u32) {
    std::env::var("LIGMA_VISUAL_SIZE").ok().and_then(|size| size.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))).unwrap_or((900, 700))
}

fn gestures(name: &str, stage: &mut Stage, look: Look) {
    stage.look(look);
    stage.still();
    for round in 0..3 {
        let zoom = |part: f64| look.zoomed(look.scale * (1.0 + 0.37 * (part * std::f64::consts::PI).sin() + 0.0313 * (round + 1) as f64 * part));
        for kind in ["zoom", "pan"] {
            let drawn = EXACT_DRAWN.load(Ordering::Relaxed);
            passes();
            let at = moves(stage, 40, |part| if kind == "zoom" { zoom(part) } else { zoom(1.0).moved(97.3 * part, 41.7 * part) });
            let (moving, began) = (passes(), Instant::now());
            stage.still();
            println!("fallback {name} {round} {kind}: moving {moving}; {}; still after {:.2} s, {}", sharp(began, drawn), began.elapsed().as_secs_f64(), passes());
            if kind == "zoom" {
                continue;
            }
            // Another begun while it's drawn from where that ended
            stage.look(at.moved(0.45, 0.35));
            let (slices, since) = (SLICES[0].load(Ordering::Relaxed), Instant::now());
            while SLICES[0].load(Ordering::Relaxed) < slices + 6 && since.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(1));
            }
            passes();
            moves(stage, 40, |part| at.moved(0.45 + 97.3 * part, 0.35 + 41.7 * part));
            println!("fallback {name} {round} pan begun halfway: moving {}", passes());
            stage.look(zoom(1.0));
            stage.still();
        }
    }
}

#[test]
#[ignore = "only says what it takes"]
fn fallback() {
    super::close();
    {
        let mut cards = Cards::new();
        let group = cards.group(800, 0, GRAY, 0);
        cards.show(&[group]);
        let mut stage = Stage::open(&cards.fixture, false, None);
        let look = Look::new(-10.0, -10.0, 0.487, size());
        stage.tab("photos").send(&cards.page.whole(), |header| look.put(header));
        gestures("800 photos", &mut stage, look);
    }
    for name in ["letters", "pictures", "glass"] {
        open(&format!("scenes/{name}"), false, |open| {
            let look = Look::new(0.0, 0.0, 0.487, size());
            open.start(look);
            gestures(name, &mut open.stage, look);
        });
    }
}
