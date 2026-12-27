//! What's shown while the view moves

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::super::{PRESSED_IN_TEST, TILES_DRAWN};
use super::super::super::clocks::{ASKED, MOVING};
use super::super::super::vello::{SHARED_MADE, SKIA_DREW};
use super::picture::Picture;
use super::stage::{Stage, Till};
use super::{check, fail, near, open, Allow, Look, Open};

fn start(scene: &str) -> Look {
    Look { size: (700, 500), ..super::scenes::first(scene) }.on_pixels()
}

/// Each step of a pan shows what's there, as in a picture of all the pan
/// goes over
fn panning(scene: &str) {
    let look = start(scene);
    let steps = [(0, 0), (90, 41), (231, 120), (260, 333), (410, 300), (333, 77), (12, 7), (0, 0)];
    open(&format!("scenes/{scene}"), true, |open| {
        let all = open.fresh(Look { size: (1110, 833), ..look });
        let stage = open.start(look);
        for (index, (x, y)) in steps.into_iter().enumerate() {
            stage.look(look.moved(x as f64, y as f64));
            check(&format!("moving::{scene}::panning step {index}"), &stage.now(), "a picture of all of it", &all.part((x, y, 700, 500)), &near(scene));
        }
    });
}

/// How far off a square may be: what's fine in it, as noise, averages a
/// little otherwise from another zoom, where what's missing is far more
const SOFTER: u8 = 32;

/// Each step of a zoom in and out shows all that's there, if softer
fn zooming(scene: &str) {
    let look = start(scene);
    open(&format!("scenes/{scene}"), true, |open| {
        let looks: Vec<Look> = [1.0, 1.15, 1.4, 2.1, 1.6, 1.0, 0.7, 0.45, 0.3, 0.6, 1.0].iter().map(|by| look.zoomed(look.scale * by)).collect();
        let fresh: Vec<Picture> = looks.iter().map(|&look| open.fresh(look)).collect();
        let stage = open.start(look);
        stage.still();
        for (index, look) in looks.into_iter().enumerate() {
            stage.look(look);
            let shown = stage.now();
            let test = format!("moving::{scene}::zooming step {index}");
            let apart = shown.coarse().apart(&fresh[index].coarse(), SOFTER);
            println!("{test}: {apart}");
            if apart.pixels > 0 {
                fail(&test, &[("shown", &shown), ("drawn there from nothing", &fresh[index]), ("differences", &shown.differences(&fresh[index]))], &format!("something's missing or elsewhere: {apart}, in squares of 10"));
            }
        }
    });
}

/// Watches the window as the view goes through `looks`, the first where it's
/// been still, one every `every`. Each frame has to show all that was in
/// view at the start, where it is in `truth` at its look, if softer. What's
/// new to the view may show the page's color till it's drawn. The last has
/// to be as the last of `truth`
fn watched(test: &str, stage: &mut Stage, looks: &[Look], truth: &[Picture], page: [u8; 4], every: Duration, allow: &Allow) {
    let squares: Vec<Picture> = truth.iter().map(Picture::coarse).collect();
    let first = stage.sent() + 1;
    let start = looks[0];
    // In the view at the start, with one square less around it
    let had = |look: &Look, x: u32, y: u32| {
        let at = |corner: f64, square: u32, from: f64| (corner + (square as f64 * 10.0 + 5.0) / look.scale - from) * start.scale;
        let (x, y) = (at(look.x, x, start.x), at(look.y, y, start.y));
        let within = |at: f64, size: u32| at > 10.0 && at < size as f64 - 10.0;
        within(x, start.size.0) && within(y, start.size.1)
    };
    let off = |a: &[u8], b: &[u8]| a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > SOFTER);
    let mut shown = std::collections::BTreeSet::new();
    let mut last = None;
    let act = |stage: &mut Stage| {
        for &look in &looks[1..] {
            stage.look(look);
            std::thread::sleep(every);
        }
    };
    let right = stage.watch(act, |frame| {
        let Some((seq, _, frame)) = frame else { fail(test, &[], "the window showed nothing") };
        // One from before it moved
        let at = (seq + 1).saturating_sub(first) as usize;
        shown.insert(at);
        let now = frame.coarse();
        for (index, color) in now.rgba.chunks_exact(4).enumerate() {
            let (x, y) = (index as u32 % now.width, index as u32 / now.width);
            let right = squares[at].at(x, y);
            if off(color, &right) && (had(&looks[at], x, y) || off(color, &page)) {
                fail(test, &[("shown", &frame), ("drawn there from nothing", &truth[at]), ("differences", &frame.differences(&truth[at]))], &format!("at step {at} of {}, {},{} showed {color:?} where there's {right:?}", looks.len() - 1, x * 10, y * 10));
            }
        }
        let done = at + 1 == looks.len() && frame.apart(&truth[at], super::picture::LINE.min(allow.most)).within(allow);
        last = Some(frame);
        done
    });
    println!("{test}: {} of {} steps shown", shown.len(), looks.len());
    let end = truth.last().unwrap();
    // Steps passed over while the GPU was held up may end on what was shown
    // already, which isn't presented again
    let ends_right = |last: &Picture| last.apart(end, super::picture::LINE.min(allow.most)).within(allow);
    if !right && !last.as_ref().is_some_and(ends_right) {
        let last = last.as_ref().unwrap_or(&truth[0]);
        fail(test, &[("shown", last), ("drawn there from nothing", end), ("differences", &last.differences(end))], "the window never showed where the view ended");
    }
    // Far fewer than any computer shows, unless the view's held
    if shown.len() < looks.len() / if super::software() { 20 } else { 5 } {
        fail(test, &[], &format!("the view stood still: {} of {} steps were shown", shown.len(), looks.len()));
    }
}

/// The page's color, as it is around all there is
fn page(open: &mut Open, look: Look) -> [u8; 4] {
    open.fresh(Look { x: look.x - 1e5, size: (20, 20), ..look }).at(5, 5)
}

/// Each frame of a drag of the canvas, down and right, then back past where
/// it was
fn dragging(scene: &str) {
    let look = start(scene);
    open(&format!("scenes/{scene}"), true, |open| {
        let (right, down) = (400, 330);
        let all = open.fresh(Look { size: (700 + right, 500 + down), ..look });
        let page = page(open, look);
        // Squares of 10 pixels stay squares
        let there = (0..=33).map(|step| (step * 10 + step / 3 * 5 / 10 * 10, step * 10));
        let path: Vec<(u32, u32)> = there.clone().chain(there.rev().skip(1)).map(|(x, y)| (x.min(right), y.min(down))).collect();
        let looks: Vec<Look> = path.iter().map(|&(x, y)| look.moved(x as f64, y as f64)).collect();
        let truth: Vec<Picture> = path.iter().map(|&(x, y)| all.part((x, y, 700, 500))).collect();
        let stage = open.start(look);
        stage.still();
        watched(&format!("moving::{scene}::dragging"), stage, &looks, &truth, page, Duration::from_millis(6), &near(scene));
    });
}

/// Each frame of a zoom in and out
fn pinching(scene: &str) {
    let look = start(scene);
    open(&format!("scenes/{scene}"), true, |open| {
        let page = page(open, look);
        let looks: Vec<Look> = [1.0, 1.0, 1.15, 1.4, 2.1, 1.6, 1.0, 0.7, 0.45, 0.3, 0.6, 1.0].iter().map(|by| look.zoomed(look.scale * by)).collect();
        let truth: Vec<Picture> = looks.iter().map(|&look| open.fresh(look)).collect();
        let stage = open.start(look);
        stage.still();
        watched(&format!("moving::{scene}::pinching"), stage, &looks, &truth, page, Duration::from_millis(16), &near(scene));
    });
}

/// Back on a tab, it's there from the first frame, never the other's
fn tabs(scene: &str) {
    let test = format!("moving::{scene}::tabs");
    let look = start(scene);
    open(&format!("scenes/{scene}"), true, |open| {
        let other = look.moved(340.0, 210.0);
        let (one, two) = (open.fresh(look), open.fresh(other));
        let stage = open.start(look);
        stage.still();
        let (tab, at) = stage.here();
        open.start(other).still();
        let stage = &mut open.stage;
        let second = stage.here();
        for (name, (tab, at), truth) in [("the first", (tab, at), &one), ("the second", second, &two)] {
            // What's still to be shown of the other is
            stage.now();
            std::thread::sleep(Duration::from_millis(60));
            let (before, mut switched) = (stage.sent(), false);
            let right = stage.watch(
                |stage| {
                    stage.back(tab, at);
                    // It's a moment till Figma sends a frame of it
                    std::thread::sleep(Duration::from_millis(40));
                    stage.nudge(|_| {});
                },
                |frame| {
                    let Some((seq, _, frame)) = frame else { return false };
                    // The other's may still be shown sharper till this one's is
                    if seq <= before && !switched {
                        return false;
                    }
                    switched = true;
                    if frame.apart(truth, super::picture::LINE).within(&near(scene)) {
                        return true;
                    }
                    fail(&test, &[("shown", &frame), ("should be", truth), ("differences", &frame.differences(truth))], &format!("back on {name}, it isn't as it was"));
                },
            );
            if !right {
                fail(&test, &[], &format!("nothing was shown, back on {name}"));
            }
        }
    });
}

/// Nor has it holes where some of it is drawn again before the window looks,
/// and the rest takes long, as with every core busy: how it was is there still
#[test]
fn back_once_partly_drawn() {
    use super::super::super::present::LOOKS_PARTWAY;
    let look = Look { size: (2400, 1500), ..start("dense") };
    open("scenes/dense", true, |open| {
        let other = look.moved(340.0, 210.0);
        let one = open.fresh(look);
        let stage = open.start(look);
        stage.still();
        let (tab, at) = stage.here();
        open.start(other).still();
        let stage = &mut open.stage;
        stage.now();
        std::thread::sleep(Duration::from_millis(60));
        LOOKS_PARTWAY.lock().unwrap().tab = Some(tab.clone());
        let before = stage.sent();
        let shown = stage.watch(
            |stage| {
                stage.back(tab, at);
                stage.nudge(|_| {});
            },
            |frame| {
                let Some((_, _, frame)) = frame.filter(|(seq, ..)| *seq > before) else { return false };
                if !frame.apart(&one, super::picture::LINE).within(&near("dense")) {
                    fail("moving::back_once_partly_drawn", &[("shown", &frame), ("should be", &one), ("differences", &frame.differences(&one))], "back on a tab partly drawn, it isn't as it was");
                }
                true
            },
        );
        assert!(LOOKS_PARTWAY.lock().unwrap().found.take().is_some(), "it was all drawn at once, so this tests nothing");
        assert!(shown, "nothing was shown");
    });
}

/// Panning back over what was just in view draws none of it again, however
/// much is drawn ahead for a zoom: when that took all the room there was,
/// each pass over a busy tile waited for the GPU to draw it again
#[test]
fn back_and_forth() {
    laps("moving::back_and_forth", (1920, 1200), 3);
}

/// On a screen whose view alone takes nearly all the tiles kept
#[test]
fn back_and_forth_on_a_big_screen() {
    laps("moving::back_and_forth_on_a_big_screen", (3840, 2160), 1);
}

/// Nor while it's past its budget of GPU memory, as it is for as long as
/// it's moved in a big file
#[test]
fn back_and_forth_past_the_budget() {
    PRESSED_IN_TEST.store(true, Ordering::Relaxed);
    laps("moving::back_and_forth_past_the_budget", (1920, 1200), 1);
    PRESSED_IN_TEST.store(false, Ordering::Relaxed);
}

/// Nor does going round in circles, where what's drawn ahead of the pan is
/// soon no longer where it's headed, but is what it comes to next
#[test]
fn round_and_round() {
    if super::software() {
        return;
    }
    let test = "moving::round_and_round";
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    let look = look.zoomed(look.scale * 1.2).on_pixels();
    PRESSED_IN_TEST.store(true, Ordering::Relaxed);
    open("scenes/dense", true, |open| {
        let drawn = || TILES_DRAWN.each_ref().map(|count| count.load(Ordering::Relaxed));
        let stage = open.start(look);
        stage.still();
        let mut laps = Vec::new();
        for _ in 0..4 {
            let before = drawn();
            for step in 0..60 {
                let (sin, cos) = (step as f64 / 60.0 * std::f64::consts::TAU).sin_cos();
                stage.look(look.moved(360.0 * (cos - 1.0), 200.0 * sin));
                std::thread::sleep(Duration::from_millis(8));
            }
            let after = drawn();
            laps.push([after[0] - before[0], after[1] - before[1]]);
        }
        println!("{test}: tiles drawn in each lap, and of those again at the view's level: {laps:?}");
        if laps[0][0] == 0 || laps[1..].iter().any(|lap| lap[1] > 0) {
            fail(test, &[], &format!("tiles drawn in each lap, and of those again at the view's level, which after the first should be none: {laps:?}"));
        }
    });
    PRESSED_IN_TEST.store(false, Ordering::Relaxed);
}

/// Zooming in and out over the same again, tiles are drawn a few at once and
/// into buffers there already, as each render and each buffer made for one
/// takes the CPU a while however little's drawn
#[test]
fn zooms_cheaply() {
    if super::software() {
        return;
    }
    let test = "moving::zooms_cheaply";
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    open("scenes/dense", true, |open| {
        let counts = || [TILES_DRAWN[0].load(Ordering::Relaxed), vello::MADE[0].load(Ordering::Relaxed), vello::MADE[1].load(Ordering::Relaxed)];
        let stage = open.start(look);
        stage.still();
        let mut laps = Vec::new();
        for _ in 0..3 {
            let before = counts();
            for step in 0..90 {
                let out = (step as f64 / 90.0 * std::f64::consts::TAU).cos() * 2.0 - 2.0;
                stage.look(look.zoomed(look.scale * out.exp2()));
                std::thread::sleep(Duration::from_millis(12));
            }
            let after = counts();
            laps.push([0, 1, 2].map(|at| after[at] - before[at]));
        }
        println!("{test}: tiles, renders and buffers made in each lap: {laps:?}");
        if laps[0][0] == 0 || laps[1..].iter().any(|[tiles, renders, made]| *renders > *tiles || *made > *renders * 2) {
            fail(test, &[], &format!("tiles, renders and buffers made in each lap, which after the first should be no more renders than tiles and two buffers each: {laps:?}"));
        }
    });
}

/// Zooming over patterns, Skia draws none of them, each of which took it a
/// tenth of a millisecond at each zoom, and the textures it shares with Vello
/// aren't made again for each shape of the tiles drawn at once
#[test]
fn zooms_over_patterns_cheaply() {
    let test = "moving::zooms_over_patterns_cheaply";
    let look = Look { size: (1600, 1000), ..super::scenes::first("patterns") };
    open("scenes/patterns", true, |open| {
        let counts = || [&SKIA_DREW, &SHARED_MADE].map(|count| count.load(Ordering::Relaxed));
        let before = counts();
        let stage = open.start(look);
        stage.still();
        for step in 0..180 {
            let out = (step as f64 / 90.0 * std::f64::consts::TAU).cos() * 2.0 - 2.0;
            stage.look(look.zoomed(look.scale * out.exp2()));
            std::thread::sleep(Duration::from_millis(12));
        }
        let after = counts();
        let [drew, made] = [0, 1].map(|at| after[at] - before[at]);
        println!("{test}: Skia drew {drew}, shared textures made {made}");
        if drew > 0 || made > 8 {
            fail(test, &[], &format!("Skia drew {drew}, which should be none, and {made} shared textures were made, which should be 8 at most"));
        }
    });
}

/// Three laps of `far` steps there and back. Not without a GPU, where a lap's
/// over before its first tile is, and those are drawn again sharper after
fn laps(test: &str, size: (u32, u32), far: i32) {
    if super::software() {
        return;
    }
    let look = Look { size, ..super::scenes::first("dense") }.on_pixels();
    open("scenes/dense", true, |open| {
        let drawn = || TILES_DRAWN.each_ref().map(|count| count.load(Ordering::Relaxed));
        let opened = drawn();
        let stage = open.start(look);
        stage.still();
        let mut laps = Vec::new();
        for _ in 0..3 {
            let before = drawn();
            for step in (1..=far).chain((0..far).rev()) {
                stage.look(look.moved(step as f64 * 500.0, 0.0));
                stage.now();
            }
            stage.still();
            let after = drawn();
            laps.push([after[0] - before[0], after[1] - before[1]]);
        }
        println!("{test}: tiles drawn in each lap, and of those again at the view's level: {laps:?}");
        // The first lap's may all have been drawn ahead before it began
        if drawn()[0] == opened[0] || laps.iter().any(|lap| lap[1] > 0) {
            fail(test, &[], &format!("tiles drawn in each lap, and of those again at the view's level, which should be none: {laps:?}"));
        }
    });
}

/// The canvas's new size comes a while before the view it's for, as when the
/// computer's busy. Nothing's drawn at the zoom the view before would be at
/// in it, which looks like zooming, so is softer
#[test]
fn resized() {
    let look = start("faraway");
    open("scenes/faraway", true, |open| {
        let truth = open.fresh(look);
        open.start(Look { size: (1110, 833), ..look }).still();
        let fixture = open.fixture.clone();
        let stage = open.tab();
        stage.resize(look.size);
        std::thread::sleep(Duration::from_millis(60));
        stage.send(&fixture.frames[0], |header| look.put(header));
        check("moving::resized", &stage.now(), "drawn at that size", &truth, &near("faraway"));
    });
}

macro_rules! moving {
    ($($scene:ident)+) => {
        $(mod $scene {
            #[test]
            fn dragging() {
                super::dragging(stringify!($scene));
            }
            #[test]
            fn pinching() {
                super::pinching(stringify!($scene));
            }
            #[test]
            fn tabs() {
                super::tabs(stringify!($scene));
            }
            #[test]
            fn panning() {
                super::panning(stringify!($scene));
            }
            #[test]
            fn zooming() {
                super::zooming(stringify!($scene));
            }
        })+
    };
}

moving! { fills gradients images strokes corners vectors text shadows blurs textures seeded glass glass_settings glass_groups glass_dark glass_checker fading photos masks blends clips transforms patterns seams wide interface dense faraway sections dark clear turned3d shaders }

/// The driver's asked to bring the GPU's clocks up from the first frame of a
/// move, and to let them down again once the view's been still a while: not
/// while it's at rest or edited, which would take power all day
#[test]
fn clocks_up_only_while_moving() {
    let look = start("faraway");
    let moving = || MOVING.load(Ordering::SeqCst);
    // Whether it's held up since the view last moved, `since`. Drawing a view
    // can take a second where there's no GPU, by when it may be let down
    let held = |since: Instant| moving() || since.elapsed() > Duration::from_millis(900);
    let rested = |stage: &Stage| {
        let since = Instant::now();
        while moving() {
            assert!(since.elapsed() < Duration::from_secs(4), "still held up {:?} after the view stopped", since.elapsed());
            stage.rest(Till::Drawn);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(ASKED.lock().unwrap().last().is_none_or(|last| *last != (true, 0)), "the driver's still asked for them at rest");
    };
    open("scenes/faraway", true, |open| {
        let edited = open.fixture.frames[0].clone();
        let stage = open.start(look);
        stage.still();
        rested(stage);
        ASKED.lock().unwrap().clear();
        for _ in 0..3 {
            stage.send(&edited, |header| look.put(header));
            stage.now();
            assert!(!moving(), "an edit asked for them");
        }
        for (step, look) in [look.moved(40.0, 10.0), look.zoomed(look.scale * 1.5), look].into_iter().enumerate() {
            let since = Instant::now();
            stage.look(look);
            stage.now();
            // The thread that shows frames sees the move for itself, a moment
            // later where the processor's busy
            while !moving() && since.elapsed() < Duration::from_millis(200) {
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(held(since), "move {step} began without asking for them");
            // A moment's stop within a drag
            std::thread::sleep(Duration::from_millis(400));
            assert!(held(since), "let down within move {step}");
            rested(stage);
        }
        // Dragged slowly for longer than they're held up after
        for step in 1..=25 {
            let since = Instant::now();
            stage.look(look.moved(step as f64, 0.0));
            std::thread::sleep(Duration::from_millis(100));
            assert!(held(since), "let down within a slow drag, at step {step}");
        }
        rested(stage);
        // Hidden or another tab picked as the view moves, with nothing drawn
        stage.look(look.moved(60.0, 0.0));
        stage.nudge(|header| header["visible"] = false.into());
        rested(stage);
        stage.look(look);
        stage.now();
        stage.tab("another");
        rested(stage);
        // Nothing where there's no such driver, or with battery saver on
        let asked = ASKED.lock().unwrap().clone();
        // The move just before it's hidden can come along with that, which
        // leaves nothing moving
        let each_move = |moves| asked == [(true, 0), (false, 0)].repeat(moves);
        assert!(asked.is_empty() || each_move(6) || each_move(5) || asked.len() == 1 && asked[0].1 != 0, "asked {asked:?}");
        println!("moving::clocks_up_only_while_moving: asked {asked:?}");
    });
}
