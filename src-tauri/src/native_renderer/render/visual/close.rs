//! Glass up close, where what's under it is blurred and bent over far more
//! of the view's pixels than the view has

use std::sync::atomic::Ordering;

use super::super::super::vello::{BLURRED_MOST, BLURRED_PIXELS, BLURS_HELD, BLUR_ROOM_IN_TEST, DEEP, LOOSE};
use super::picture::Picture;
use super::{fail, open, view, Look, Set};

/// How far off a square of 10 pixels may be from the step before scaled up,
/// which is softer
const SOFTER: u8 = 32;

/// Pixels drawn for blurs to draw the view, for each of the view's, at most:
/// glass where it shows, and what's under it and its shape around that for
/// each tile, where it took hundreds while what's under it was drawn at the
/// view's pixels as far as it's blurred
const MOST_BLURRED: f64 = 12.0;

/// How far what's seen through deep glass may be from changing evenly over 16
/// pixels, of 255
const EVEN: usize = 10;

/// The middle of `picture`, twice as big, taken from between its pixels
fn closer(picture: &Picture) -> Picture {
    let (w, h) = (picture.width, picture.height);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let at = |v: u32, size: u32| (v as f64 + 0.5) / 2.0 - 0.5 + size as f64 / 4.0;
            let (u, v) = (at(x, w), at(y, h));
            let (x0, y0) = (u.floor(), v.floor());
            let (fx, fy) = (u - x0, v - y0);
            let get = |x: f64, y: f64| picture.at((x as u32).min(w - 1), (y as u32).min(h - 1));
            let (a, b, c, d) = (get(x0, y0), get(x0 + 1.0, y0), get(x0, y0 + 1.0), get(x0 + 1.0, y0 + 1.0));
            for i in 0..4 {
                let top = a[i] as f64 * (1.0 - fx) + b[i] as f64 * fx;
                let bottom = c[i] as f64 * (1.0 - fx) + d[i] as f64 * fx;
                rgba.push((top * (1.0 - fy) + bottom * fy).round() as u8);
            }
        }
    }
    Picture { width: w, height: h, rgba }
}

/// Zoomed in on (`x`, `y`) of `scene` step by step, each shows what the
/// one before did in its middle, only bigger, and takes about as many
/// pixels for its blurs as the view has
fn up_close(scene: &str, x: f64, y: f64) {
    let size = (1200, 800);
    open(&format!("scenes/{scene}"), true, |open| {
        let start = Look::new(x - size.0 as f64 / 16.0, y - size.1 as f64 / 16.0, 8.0, size);
        let stage = open.start(start);
        let mut before = stage.still();
        for scale in [16.0, 32.0, 64.0, 128.0, 256.0] {
            let test = format!("close::{scene}::at {x},{y} zoomed {scale}");
            BLURRED_PIXELS.store(0, Ordering::Relaxed);
            let started = std::time::Instant::now();
            stage.look(start.zoomed(scale));
            let shown = stage.still();
            let took = started.elapsed().as_secs_f64() * 1000.0;
            let blurred = BLURRED_PIXELS.load(Ordering::Relaxed) as f64 / (size.0 * size.1) as f64;
            let expected = closer(&before);
            let apart = shown.coarse().apart(&expected.coarse(), SOFTER);
            println!("{test}: {blurred:.2} of the view's pixels blurred, in {took:.0} ms, {apart} against the step before");
            if blurred > MOST_BLURRED {
                fail(&test, &[("shown", &shown)], &format!("drew {blurred:.1} times the view's pixels for its blurs, where {MOST_BLURRED} is the most"));
            }
            if apart.pixels > 0 {
                fail(&test, &[("shown", &shown), ("the step before, bigger", &expected), ("differences", &shown.differences(&expected))], &format!("something's missing or elsewhere: {apart}, in squares of 10"));
            }
            before = shown;
        }
    });
}

#[test]
fn frosted_box() {
    up_close("glass_settings", 31.0, 210.0);
}

#[test]
fn text() {
    up_close("glass_settings", 505.0, 100.0);
}

#[test]
fn split_colors() {
    up_close("glass_settings", 33.0, 350.0);
}

#[test]
fn clear() {
    up_close("glass_clear", 31.0, 225.0);
}

/// Each step of a progressive blur's drawn only where it shows, as each of a
/// dozen over all of the layer took nearly twice as many pixels: 9.8 of the
/// view's rather than 5.9
#[test]
fn progressive() {
    open("scenes/blurs", true, |open| {
        let look = view("blurs", "x2");
        // The least of a few, as tiles drawn more than once only add to it
        let blurred = (0..3).map(|_| {
            let stage = open.start(look);
            BLURRED_PIXELS.store(0, Ordering::Relaxed);
            stage.still();
            BLURRED_PIXELS.load(Ordering::Relaxed) as f64 / (look.size.0 * look.size.1) as f64
        });
        let blurred: Vec<f64> = blurred.collect();
        println!("close::progressive: {blurred:.2?} of the view's pixels blurred");
        let least = blurred.into_iter().fold(f64::MAX, f64::min);
        assert!(least > 0.0 && least <= 7.0, "drew {least:.2} times the view's pixels for its blurs");
    });
}

/// How far off it may be where edges land elsewhere in a texture, which are
/// rounded otherwise there
const ROUNDED: u8 = 8;

/// Most pixels a view's blurs are drawn over at once, for each of its own
const MOST_AT_ONCE: f64 = 20.0;

/// All over the scenes with glass at any zoom, it's drawn the same whether
/// all that it could be bent from is drawn under it or only what it is, and
/// what it is is few times the view's pixels. A `quarter` of the places
fn seen_through(scene: &str, quarter: usize) {
    let size = (640, 480);
    let mut most = (0.0, String::new());
    let mut all = [0.0; 2];
    open(&format!("scenes/{scene}"), true, |open| {
        let whole = view(scene, "x1");
        for i in (quarter..36).step_by(4) {
            // Spread evenly however many there are
            let at = |step: f64| (i as f64 * step + 0.5).fract();
            let scale = [6.0, 17.3, 40.0, 97.0, 256.0][i % 5];
            let middle = (whole.x + at(0.7548776662466927) * whole.size.0 as f64, whole.y + at(0.5698402909980532) * whole.size.1 as f64);
            let look = Look::new(middle.0 - size.0 as f64 / scale / 2.0, middle.1 - size.1 as f64 / scale / 2.0, scale, size);
            let mut draw = |loose: bool| {
                let _loose = Set::to(&LOOSE, loose);
                BLURRED_MOST.store(0, Ordering::Relaxed);
                // Without Figma's pixel grid, whose lines are light or dark by
                // what's under them, which the least rounding turns over
                let fixture = open.fixture.clone();
                let stage = open.tab();
                stage.send(&fixture.frames[0], |header| {
                    look.put(header);
                    header["grid"] = false.into();
                });
                let shown = stage.still();
                (shown, BLURRED_MOST.load(Ordering::Relaxed) as f64 / (size.0 * size.1) as f64)
            };
            let ((shown, few), (expected, many)) = (draw(false), draw(true));
            let test = format!("close::seen_through_glass::{scene} at {:.1},{:.1} zoomed {scale}", middle.0, middle.1);
            let apart = shown.apart(&expected, ROUNDED);
            println!("{test}: {few:.2} times the view's pixels at once, where all it could be bent from is {many:.2}, {apart}");
            if apart.pixels > 0 {
                fail(&test, &[("shown", &shown), ("with all it could be bent from", &expected), ("differences", &shown.differences(&expected))], &format!("something's missing: {apart}"));
            }
            if few > MOST_AT_ONCE {
                fail(&test, &[("shown", &shown)], &format!("drew {few:.1} times the view's pixels for its blurs at once, where {MOST_AT_ONCE} is the most"));
            }
            if few > most.0 {
                most = (few, test);
            }
            all = [all[0] + few, all[1] + many];
        }
    });
    println!("at most {:.1} times the view's pixels, {}. {:.0} in all rather than {:.0}", most.0, most.1, all[0], all[1]);
}

/// Each scene in four tests of its own, as without a GPU they take many
/// minutes, for more than one computer to share
macro_rules! seen_through {
    ($($scene:ident)*) => {
        mod seen_through_glass {
            $(mod $scene {
                #[test]
                fn first() {
                    super::super::seen_through(stringify!($scene), 0);
                }
                #[test]
                fn second() {
                    super::super::seen_through(stringify!($scene), 1);
                }
                #[test]
                fn third() {
                    super::super::seen_through(stringify!($scene), 2);
                }
                #[test]
                fn fourth() {
                    super::super::seen_through(stringify!($scene), 3);
                }
            })*
        }
    };
}

seen_through!(glass glass_settings glass_clear glass_groups glass_layers glass_checker);

/// Most bytes the blurs' textures take for each of a view's pixels
const MOST_HELD: f64 = 260.0;

/// Clear glass as deep as it gets, and as deep as a card's, over more of it, up
/// close all over it, as text over a card, which took gigabytes and seconds a
/// view while all it could be bent from was drawn under each, and blurred
#[test]
fn deep_glass_over_more() {
    // Windows' own software renderer crashes on glass this deep, where D3D12
    // finds nothing wrong with what it's asked, and has no memory of its own
    if super::software() {
        return;
    }
    let size = (1280, 800);
    let mut most = (0.0, String::new());
    for (deep, scales) in [(100, [36.0, 120.0, 250.0]), (15, [250.0; 3])] {
        let _deep = Set::to(&DEEP, deep);
        for scene in ["glass_clear", "glass_checker", "glass_groups"] {
            open(&format!("scenes/{scene}"), true, |open| {
                let whole = view(scene, "x1");
                for i in 0..16 {
                    let at = |step: f64| (i as f64 * step + 0.5).fract();
                    let scale = scales[i % 3];
                    let middle = (whole.x + at(0.7548776662466927) * whole.size.0 as f64, whole.y + at(0.5698402909980532) * whole.size.1 as f64);
                    let stage = open.start(Look::new(middle.0 - size.0 as f64 / 2.0, middle.1 - size.1 as f64 / 2.0, 1.0, size));
                    stage.still();
                    BLURS_HELD.store(0, Ordering::Relaxed);
                    let started = std::time::Instant::now();
                    stage.look(Look::new(middle.0 - size.0 as f64 / scale / 2.0, middle.1 - size.1 as f64 / scale / 2.0, scale, size));
                    stage.still();
                    let took = started.elapsed().as_secs_f64() * 1000.0;
                    let held = BLURS_HELD.load(Ordering::Relaxed) as f64 / (size.0 * size.1) as f64;
                    let test = format!("close::deep_glass_over_more::{scene} {deep} deep at {:.1},{:.1} zoomed {scale}", middle.0, middle.1);
                    println!("{test}: blurs hold {held:.0} bytes a pixel, in {took:.0} ms");
                    if held > most.0 {
                        most = (held, test);
                    }
                }
            });
        }
    }
    println!("at most {:.0} bytes a pixel, {}", most.0, most.1);
    assert!(most.0 <= MOST_HELD, "{}: blurs held {:.0} bytes a pixel of the view, where {MOST_HELD} is the most", most.1, most.0);
}

/// Far out, what's under deep glass is drawn as fine as Figma's, which takes
/// four times the pixels. Where that'd be over half the room there is, it's
/// drawn no finer than the view, as it is from closer up
#[test]
fn deep_glass_far_out() {
    let test = "close::deep_glass_far_out";
    let look = view("glass_settings", "tiny");
    let room = BLUR_ROOM_IN_TEST.load(Ordering::Relaxed);
    open("scenes/glass_settings", true, |open| {
        let mut draw = |room: i32| {
            let _room = Set::to(&BLUR_ROOM_IN_TEST, room);
            BLURRED_MOST.store(0, Ordering::Relaxed);
            (open.start(look).still(), BLURRED_MOST.load(Ordering::Relaxed))
        };
        let ((fine, most), (coarse, least)) = (draw(room), draw(64));
        println!("{test}: {most} pixels for blurs at once, and {least} where there's little room, {}", fine.apart(&coarse, ROUNDED));
        assert!(least > 0, "{test}: with little room it wasn't drawn as blurs");
        assert!(most > 2 * least, "{test}: what's under it wasn't drawn finer, {most} pixels rather than {least}");
    });
}

/// Whichever way what's under deep glass is drawn for the room there is, the
/// next views of about as much are drawn the same way at once, not finer and
/// then again
#[test]
fn deep_glass_drawn_once() {
    const STEPS: usize = 12;
    let test = "close::deep_glass_drawn_once";
    let look = view("glass_settings", "small");
    let drawn = || [0, 1].map(|at| super::super::DRAWN_IN_TEST[at].load(Ordering::Relaxed));
    let mut most = (0, 0);
    open("scenes/glass_settings", true, |open| {
        for room in [256, 1024, 4096] {
            let _room = Set::to(&BLUR_ROOM_IN_TEST, room);
            let stage = open.start(look);
            stage.still();
            let before = drawn();
            for step in 0..STEPS {
                // Slowly in and out past where it's no longer drawn finer
                let turn = step as f64 / STEPS as f64 * std::f64::consts::TAU;
                stage.look(look.zoomed(0.4 + 0.04 * turn.sin()).moved(step as f64 * 2.0, 0.0));
                stage.still();
            }
            let after = drawn();
            let (views, again) = (after[1] - before[1], (after[0] - before[0]) - (after[1] - before[1]));
            println!("{test}: with {room} rows of room {views} views, {again} of them drawn again");
            assert!(views >= STEPS, "{test}: only {views} drawn");
            most = most.max((again, room));
        }
    });
    assert!(most.0 <= 2, "{test}: {} views drawn again with {} rows of room", most.0, most.1);
}

/// Deep glass that only just reaches what's beside it shows the edge of that
/// so much bigger that any step in how high the glass is shows in it, as
/// smooth as that's drawn. In half floats it was in steps, which came out as
/// blocks
#[test]
fn deep_letters_bend_smoothly() {
    let test = "close::deep_letters_bend_smoothly";
    open("scenes/glass_letters", true, |open| {
        let fixture = open.fixture.clone();
        let stage = open.tab();
        // Down the edge seen through the last letter's stem
        stage.send(&fixture.frames[0], |header| {
            Look::new(335.0, 190.0, 9.37, (300, 900)).put(header);
            header["grid"] = false.into();
        });
        let shown = stage.still();
        // How far each color is from midway between those above and below it,
        // but for the page's own squares
        let mut uneven = [0u32; 256];
        for x in 0..shown.width {
            for y in 8..shown.height - 8 {
                let [above, here, below] = [y - 8, y, y + 8].map(|y| shown.at(x, y));
                if [above, here, below].iter().all(|c| c[2] > 160) {
                    let off = (0..3).map(|i| (above[i] as i32 + below[i] as i32 - 2 * here[i] as i32).unsigned_abs() / 2).max().unwrap();
                    uneven[off as usize] += 1;
                }
            }
        }
        let most = uneven.iter().rposition(|n| *n > 0).unwrap_or(0);
        let edge: u32 = uneven.iter().sum();
        println!("{test}: at most {most} of 255 uneven, over {edge} pixels, {:?}", &uneven[..40]);
        assert!(edge > 20_000, "{test}: the edge isn't where it was, {edge} pixels");
        if most > EVEN {
            fail(test, &[("shown", &shown)], &format!("what's seen through it is in steps, {most} of 255 off even, where {EVEN} is the most"));
        }
    });
}
