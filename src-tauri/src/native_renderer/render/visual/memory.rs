//! What's let go of once it's of no more use, as Ligma's left open all day

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use skia_safe::{Color4f, Paint, PaintStyle, Path, PathBuilder, PictureRecorder, Point, Rect};

use super::super::super::overlay::{self, Decoder, Drawn};
use super::super::super::present::CACHED;
use super::super::super::tree::Frame;
use super::{data, fail, open, Fixture, Look};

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
