//! What's let go of once it's of no more use, as Ligma's left open all day

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use skia_safe::{Color4f, Paint, PaintStyle, Path, PathBuilder, PictureRecorder, Point, Rect};

use super::super::super::overlay::{self, Decoder, Drawn};
use super::super::super::present::CACHED;
use super::super::super::stats;
use super::super::super::tree::Frame;
use super::super::{PLACEHOLDERS, PLACEHOLDERS_IN_TEST};
use super::{check, data, fail, near, open, Allow, Fixture, Look};

/// Bytes it may keep once nothing's drawn, as its atlases and what it
/// uploads through stay
const LEFT: usize = 8 << 20;

/// The outline of something big with many curves, which Skia draws by the
/// processor into a mask
fn big() -> Path {
    let mut path = PathBuilder::new();
    let at = |step: usize, reach: f32| {
        let angle = step as f32 / 120.0 * std::f32::consts::TAU;
        Point::new(300.0 + angle.cos() * reach, 260.0 + angle.sin() * reach)
    };
    path.move_to(at(0, 250.0));
    for step in 0..120 {
        path.cubic_to(at(step, 180.0), at(step + 1, 270.0), at(step + 1, if step % 2 == 0 { 210.0 } else { 250.0 }));
    }
    path.close();
    path.detach()
}

/// As at another zoom, each of which has outlines of its own
fn zoomed(drawn: Drawn, scale: f32) -> Drawn {
    let mut recorder = PictureRecorder::new();
    let canvas = recorder.begin_recording(Rect::from_wh(1e4, 1e4), false);
    canvas.scale((scale, scale));
    canvas.draw_picture(&drawn.canvas, None, None);
    let mut paint = Paint::new(Color4f::new(0.05, 0.6, 1.0, 1.0), None);
    paint.set_anti_alias(true);
    canvas.draw_path(&big(), &paint);
    paint.set_style(PaintStyle::Stroke).set_stroke_width(1.5);
    canvas.draw_path(&big(), &paint);
    Drawn { canvas: recorder.finish_recording_as_picture(None).expect("a picture"), ..drawn }
}

/// What Skia makes to draw selections, outlines and labels over the scene
/// goes as new ones come, and all of it once there are none
#[test]
fn whats_over_the_scene() {
    let test = "memory::whats_over_the_scene";
    let recorded = Fixture::open(&data().join("overlays/rest.zip"));
    overlay::add_font("Inter", &std::fs::read(data().join("inter.ttf")).unwrap()).unwrap();
    open("scenes/interface", true, |open| {
        let frames: Vec<Frame> = recorded.frames.iter().map(|body| Frame::parse(body.clone()).unwrap()).collect();
        let size = frames[0].place().size;
        let look = Look::new(0.0, 0.0, 1.0, (size.0.round() as u32, size.1.round() as u32));
        let stage = open.start(look);
        stage.still();
        let mut most = 0;
        for round in 0..4 {
            // Read anew each time, as Figma sends it anew each frame
            let mut decoder = Decoder::new().expect("a schema with the overlay's commands");
            for (step, frame) in frames.iter().enumerate() {
                let drawn = decoder.decode(frame.ui(), frame.place(), frame.header.guides.as_deref());
                stage.over = drawn.map(|drawn| zoomed(drawn, 1.0 + (round * frames.len() + step) as f32 * 0.0007));
                stage.look(look.moved(step as f64, round as f64));
                std::thread::sleep(Duration::from_millis(6));
                most = most.max(CACHED.load(Ordering::Relaxed));
            }
            eprintln!("round {round}: {} KB", CACHED.load(Ordering::Relaxed) >> 10);
        }
        let still = Instant::now();
        while CACHED.load(Ordering::Relaxed) > LEFT && still.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let left = CACHED.load(Ordering::Relaxed);
        eprintln!("{} frames, {} KB at most, {} KB left", frames.len(), most >> 10, left >> 10);
        if most == 0 || left > LEFT {
            fail(test, &[], &format!("{} MB at most as the view moved, and {} MB still kept 5 s on", most >> 20, left >> 20));
        }
    });
}

/// Images custom effects ran on go once they've run, as those take them at
/// their full size however far out the view is, and are back before they
/// run again, with what they drew shown meanwhile
#[test]
fn images_shaders_ran_on() {
    if super::software() {
        return;
    }
    let test = "memory::images_shaders_ran_on";
    let size = (1100, 900);
    let (out, near) = (Look::new(-10.0, -10.0, 0.05, size), Look::new(-10.0, -10.0, 1.0, size));
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        let stage = open.start(out);
        stage.still();
        let left = stage.sleep();
        println!("{test}: {} KB of images at rest far out", left >> 10);
        assert!(left <= 3000 << 10, "{test}: {} KB of images are kept, where what the shaders drew takes 2700", left >> 10);
        stage.look(near);
        let shown = stage.still();
        let left = stage.sleep();
        println!("{test}: {} KB of images at rest up close", left >> 10);
        let mut frames = 0;
        let until = Instant::now() + Duration::from_millis(1500);
        stage.watch(|stage| stage.rerun(), |frame| {
            if let Some((_, _, frame)) = frame {
                frames += 1;
                check(test, &frame, "while they run again", &shown, &Allow { most: 1, some: 0, line: 0 });
            }
            Instant::now() > until
        });
        println!("{test}: {frames} frames shown while they ran again");
        check(test, &stage.still(), "once they've run again", &shown, &Allow { most: 1, some: 0, line: 0 });
    });
}

/// Zoomed in on images and back out, what they took close up is let go of
/// at rest, with nothing drawn again for it, and had again closer
#[test]
fn images_zoomed_in_on() {
    let test = "memory::images_zoomed_in_on";
    let size = (820, 720);
    let (out, close) = (Look::new(-10.0, -10.0, 0.25, size), Look::new(20.0, 20.0, 6.0, size));
    open("scenes/images", true, |open| {
        let (far, closer) = (open.fresh(out), open.fresh(close));
        open.stage.forget();
        let stage = open.start(out);
        stage.still();
        let before = stage.sleep();
        for (x, y) in [(20.0, 20.0), (300.0, 20.0), (580.0, 20.0), (20.0, 160.0), (300.0, 160.0), (580.0, 160.0)] {
            stage.look(Look::new(x, y, 6.0, size));
            stage.still();
        }
        stage.look(out);
        let shown = stage.still();
        let after = stage.sleep();
        println!("{test}: {} KB of images at rest, and {} KB after zooming in", before >> 10, after >> 10);
        if after > before * 3 / 2 {
            fail(test, &[], &format!("{} KB of images are kept from zooming in, where the view took {} KB before", after >> 10, before >> 10));
        }
        check(test, &stage.still(), "before resting", &shown, &Allow { most: 1, some: 0, line: 0 });
        let again = stage.sleep();
        assert!(again == after, "{again} bytes of images after resting again, where it had {after}");
        // Drawn again with what's left
        stage.look(Look { x: out.x + 1.0, ..out });
        stage.still();
        stage.look(out);
        check(test, &stage.still(), "drawn from nothing", &far, &near("images"));
        stage.look(close);
        check(test, &stage.still(), "close up drawn from nothing", &closer, &near("images"));
    });
}

/// Far from more images than are kept, the tile of the whole file has each
/// it lets go of once, not over and over, each drawing it again
#[test]
fn images_far_off() {
    let test = "memory::images_far_off";
    let size = (820, 720);
    PLACEHOLDERS_IN_TEST.store(1 << 10, Ordering::Relaxed);
    open("scenes/images", true, |open| {
        open.stage.forget();
        let stage = open.start(Look::new(9000.0, 9000.0, 1.0, size));
        stage.still();
        // Till those kept in case they're needed again are let go
        std::thread::sleep(Duration::from_secs(11));
        let left = stage.sleep();
        let before = stage.images.asked.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_secs(5));
        let after = stage.images.asked.load(Ordering::SeqCst);
        println!("{test}: {before} asked for, {} more at rest, {left} bytes kept", after - before);
        assert!(left <= 1 << 10, "{test}: {left} bytes of images are kept");
        if after != before {
            fail(test, &[], &format!("{} images were asked for again with nothing changing", after - before));
        }
    });
    PLACEHOLDERS_IN_TEST.store(PLACEHOLDERS, Ordering::Relaxed);
}

/// Tiles kept while the view moves, to be soon back over, go once it's rested
#[test]
fn tiles_moved_off() {
    let test = "memory::tiles_moved_off";
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    let look = look.zoomed(look.scale * 1.2).on_pixels();
    open("scenes/dense", true, |open| {
        let stage = open.start(look);
        let rested = |stage: &mut super::Stage| {
            stage.still();
            // Past `IDLE`
            std::thread::sleep(Duration::from_millis(3600));
            stats().lock().unwrap().tile_bytes >> 20
        };
        let before = rested(stage);
        for step in (0..120).chain((0..120).rev()) {
            stage.look(look.moved(step as f64 * 20.0, 0.0));
            std::thread::sleep(Duration::from_millis(8));
        }
        let after = rested(stage);
        println!("{test}: {before} MB of tiles at rest, and {after} MB after a pan away and back");
        // A row of them stays drawn ahead of where it was last headed
        assert!(before > 0 && after <= before + 10, "{test}: {before} MB of tiles at rest, but {after} MB after a pan away and back");
    });
}

/// Views whose blurs or images don't fit are drawn again coarser, once: not
/// each time, as when the tiles between, which fit, had the next as fine as
/// ever
#[test]
fn views_too_big_drawn_once() {
    let test = "memory::views_too_big_drawn_once";
    use crate::native_renderer::vello::BLUR_ROOM_IN_TEST;
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    let look = look.zoomed(look.scale * 0.7).on_pixels();
    let room = BLUR_ROOM_IN_TEST.swap(256, Ordering::Relaxed);
    open("scenes/dense", true, |open| {
        let stage = open.start(look);
        stage.still();
        let drawn = || [0, 1].map(|i| super::super::DRAWN_IN_TEST[i].load(Ordering::Relaxed));
        let before = drawn();
        for step in 1..40 {
            stage.look(look.zoomed(look.scale * (1.0 - (step % 5) as f64 * 0.02)).on_pixels());
            stage.still();
        }
        let after = drawn();
        let (views, again) = (after[1] - before[1], (after[0] - before[0]) - (after[1] - before[1]));
        println!("{test}: {views} views, {again} of them drawn again");
        // 8 to 15 when tiles had it forgotten
        assert!(views > 40 && again <= 3, "{test}: {again} of {views} views drawn again");
    });
    BLUR_ROOM_IN_TEST.store(room, Ordering::Relaxed);
}
