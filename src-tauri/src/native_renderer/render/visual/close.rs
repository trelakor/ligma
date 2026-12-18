//! Glass up close, where what's under it is blurred and bent over far more
//! of the view's pixels than the view has

use std::sync::atomic::Ordering;

use super::super::super::vello::BLURRED_PIXELS;
use super::picture::Picture;
use super::{fail, open, Look};

/// How far off a square of 10 pixels may be from the step before scaled up,
/// which is softer
const SOFTER: u8 = 32;

/// Pixels drawn for blurs to draw the view, for each of the view's, at most:
/// glass where it shows, and what's under it and its shape around that for
/// each tile, where it took hundreds while what's under it was drawn at the
/// view's pixels as far as it's blurred
const MOST_BLURRED: f64 = 24.0;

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
