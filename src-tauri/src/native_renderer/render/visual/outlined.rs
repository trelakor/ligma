//! Outline mode: Figma's strokes, as `outlines` keeps and draws them, by those
//! of the recorded overlays

use std::sync::Arc;

use super::super::super::outlines::{tests::drawn, Shown};
use super::super::super::overlay::{Decoder, Place};
use super::super::super::tree::Frame;
use super::super::View;
use super::{data, Fixture, Look};

const STEP: &str = "outlines";

/// The recording up to its step in outline mode, but its last frame
fn recorded() -> (Arc<Fixture>, Decoder, usize) {
    let fixture = Fixture::open(&data().join("overlays/rest.zip"));
    let steps: Vec<(String, usize)> = serde_json::from_value(fixture.meta["steps"].clone()).unwrap();
    let last = steps.iter().find(|(name, _)| name == STEP).unwrap().1 - 1;
    let mut decoder = Decoder::new().unwrap();
    for frame in &fixture.frames[..last] {
        let frame = Frame::parse(frame.clone()).unwrap();
        decoder.decode(frame.ui(), frame.place(), frame.header.guides.as_deref());
    }
    (fixture, decoder, last)
}

fn seen(place: &Place) -> View {
    let (shown, dpr) = (place.shown(), place.dpr);
    View {
        x: shown.left as f64,
        y: shown.top as f64,
        w: shown.width() as f64,
        h: shown.height() as f64,
        zoom: place.scale / dpr,
        cx: 0.0,
        cy: 0.0,
        cw: place.size.0 / dpr,
        ch: place.size.1 / dpr,
        dpr,
        page: String::new(),
        visible: true,
        preview: 0.0,
        grid: false,
        outline: 0.0,
    }
}

/// How far apart two pictures are on average, and of how many of a hundred
/// numbers of theirs by more than 48
fn apart(a: &[u8], b: &[u8]) -> (f64, f64) {
    let off = || a.iter().zip(b).map(|(a, b)| a.abs_diff(*b));
    let all = a.len() as f64;
    (off().map(f64::from).sum::<f64>() / all, off().filter(|off| *off > 48).count() as f64 / all * 100.0)
}

/// `over`, drawn by Skia, on what's drawn already
fn with(drawn: Vec<u8>, over: Option<&skia_safe::Picture>, (width, height): (u32, u32)) -> Vec<u8> {
    let info = skia_safe::ImageInfo::new((width as i32, height as i32), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
    let row = width as usize * 4;
    let mut surface = skia_safe::surfaces::raster(&info, None, None).unwrap();
    surface.canvas().draw_image(skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&drawn), row).unwrap(), (0, 0), None);
    if let Some(over) = over {
        surface.canvas().draw_picture(over, None, None);
    }
    let mut rgba = drawn;
    assert!(surface.read_pixels(&info, &mut rgba, row, (0, 0)));
    rgba
}

#[test]
fn outlines_look_as_skia_draws_them() {
    let ((fixture, mut decoder, last), mut other) = (recorded(), recorded().1);
    let frame = Frame::parse(fixture.frames[last].clone()).unwrap();
    let place = frame.place();
    let size = (place.size.0.round() as u32, place.size.1.round() as u32);
    let black = || [0, 0, 0, 255].repeat((size.0 * size.1) as usize);
    let skia = with(black(), decoder.decode(frame.ui(), place, frame.header.guides.as_deref()).as_ref(), size);
    let (over, set) = other.decode_outlined(frame.ui(), place, frame.header.guides.as_deref());
    let set = set.expect("the frame's outlines");
    // A box round a group, which comes after the others
    assert_eq!(set.shapes.iter().filter(|shape| shape.dashed).count(), 1, "dashed boxes");
    let shown = Shown::of(set);
    let without = with(black(), over.as_ref(), size);
    let (gone, _) = apart(&without, &skia);
    let ours = with(drawn(&shown, &seen(&place), size).0, over.as_ref(), size);
    let (average, far) = apart(&ours, &skia);
    println!("off by {average:.3} on average, {far:.3}% far off, and {gone:.3} with none");
    if let Some(out) = std::env::var_os("LIGMA_OUT") {
        for (name, rgba) in [("ours", &ours), ("skia", &skia)] {
            super::picture::Picture { width: size.0, height: size.1, rgba: rgba.clone() }.write(&std::path::Path::new(&out).join(format!("{name}.png")));
        }
    }
    assert!(average < gone / 5.0 && far < 0.2, "not as Skia has them");
}

/// Edits of layers with effects, which drawing waits for, are taken in with
/// none of it drawn, and shown as outline mode's left
#[test]
fn edits_of_effects_in_outline_mode() {
    if super::software() {
        return;
    }
    let look = Look::new(0.0, 0.0, 1.0, (780, 680));
    super::open("edits/shader-settings", true, |open| {
        let fixture = open.fixture.clone();
        let mut edited = |outline: f64| {
            let stage = open.start(look);
            stage.still();
            stage.nudge(|header| header["outline"] = outline.into());
            stage.still();
            // Edits aren't waited for while the view moves
            stage.later(super::super::PAN_STILL);
            for body in &fixture.frames[1..] {
                stage.send(body, |header| {
                    look.put(header);
                    header["outline"] = outline.into();
                });
                stage.still();
            }
            stage.nudge(|header| header["outline"] = (-1.0).into());
            stage.still()
        };
        let (shown, outlined) = (edited(-1.0), edited(0.0));
        super::check("outlined::edits_of_effects_in_outline_mode", &outlined, "outline mode left", &shown, &super::Allow { most: 1, some: 0, line: 0 });
    });
}
