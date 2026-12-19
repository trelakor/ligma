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
const VIEWS: &[(&str, f64, f64, f64)] = &[
    ("dense", 0.0, 0.0, 0.6),
    // Far out, where shapes are drawn with fewer lines
    ("dense", 0.0, 0.0, 0.2),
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
    let only = std::env::var("LIGMA_VISUAL_SPEED").unwrap_or_default();
    let asked = |scene: &str| only.is_empty() || only.split_whitespace().any(|what| scene.contains(what));
    for &(scene, x, y, scale) in VIEWS.iter().filter(|(scene, ..)| asked(scene)) {
        let took = open(&format!("scenes/{scene}"), true, |open| {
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
        println!("speed {}", serde_json::json!({ "scene": format!("{scene} at {scale}"), "ms": took }));
    }
}
