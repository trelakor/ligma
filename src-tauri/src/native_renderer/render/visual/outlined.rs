//! Outline mode: what `outline_layers` makes of layers, as `outlines` draws it,
//! by the same lines as Skia draws them

use super::super::super::outline_layers::tests::{of, Row};
use super::super::super::outline_layers::{BOOLEAN, COMPONENT, GROUP, HIDDEN, MASK};
use super::super::super::outlines::tests::drawn;
use super::super::View;
use super::Look;

/// Half a turn is a curve twice as wide as it's tall
const ROUND: &str = "M0 20C0 8.954 8.954 0 20 0C31.046 0 40 8.954 40 20C40 31.046 31.046 40 20 40C8.954 40 0 31.046 0 20Z";
const SHARP: &str = "M 0 40 L 8 0 L 16 40 L 24 0 Q 60 0 60 40 Z";
/// A stroke in two parts, one over the other. Each side ends in a whole dot, so
/// it doesn't matter which way round it's drawn
const STROKE: &str = "M -7 -6 L 47 -6 L 47 36 L -7 36 Z M 0 0 L 20 0 L 20 20 L 0 20 Z";

const WHITE: u32 = 0xe5ffffff;
const PURPLE: u32 = 0xff8a38f5;
const GREEN: u32 = 0xff7cd797;
const GREY: u32 = 0xff4f3f45;

/// How far apart two pictures are on average, and of how many of a hundred
/// numbers of theirs by more than 48
fn apart(a: &[u8], b: &[u8]) -> (f64, f64) {
    let off = || a.iter().zip(b).map(|(a, b)| a.abs_diff(*b));
    let all = a.len() as f64;
    (off().map(f64::from).sum::<f64>() / all, off().filter(|off| *off > 48).count() as f64 / all * 100.0)
}

#[test]
fn outlines_look_as_skia_draws_them() {
    const SIZE: (u32, u32) = (400, 300);
    let zoom = 1.5;
    let plain = |id, at, size| Row::new(id, at, size, &[]);
    let boxed = |w, h| format!("M 0 0 L {w} 0 L {w} {h} L 0 {h} Z");
    // As Figma has them, with each side's dashes from its start
    let sides = |l, t, r, b| format!("M {l} {t} L {r} {t} M {r} {t} L {r} {b} M {r} {b} L {l} {b} M {l} {b} L {l} {t}");
    let turned = [0.8, -0.6, 30.0, 0.6, 0.8, 10.0];
    let rows = [
        Row::new(0, [0.0; 2], [0.0; 2], &[1, 2, 4, 5, 7, 9]),
        Row { path: Some(ROUND), ..plain(1, [10.0, 10.0], [40.0, 40.0]) },
        Row::new(2, [70.3, 10.6], [70.0, 60.0], &[3]).with(COMPONENT),
        Row { path: Some(SHARP), to: turned, ..plain(3, [0.0; 2], [60.0, 40.0]) },
        Row { stroke: Some((6.0, STROKE)), ..plain(4, [170.0, 20.0], [40.0, 30.0]) },
        Row::new(5, [10.0, 90.0], [90.0, 60.0], &[6]).with(GROUP),
        plain(6, [10.0, 10.0], [50.0, 30.0]).with(MASK),
        Row::new(7, [120.0, 100.0], [60.0, 60.0], &[8]).with(BOOLEAN),
        Row { path: Some(ROUND), ..plain(8, [10.0, 10.0], [40.0, 40.0]) },
        plain(9, [200.0, 100.0], [30.0, 50.0]).with(HIDDEN),
    ];
    let in_component = [turned[0], turned[1], turned[2] + 70.3, turned[3], turned[4], turned[5] + 10.6];
    let at = |x: f32, y: f32| [1.0, 0.0, x, 0.0, 1.0, y];
    let lines = [
        (at(10.0, 10.0), ROUND.to_string(), WHITE, None),
        (at(70.3, 10.6), boxed(70, 60), PURPLE, None),
        (in_component, SHARP.to_string(), PURPLE, None),
        (at(170.0, 20.0), boxed(40, 30), WHITE, None),
        (at(170.0, 20.0), sides(-7, -6, 47, 36), GREY, Some([2.0 * zoom; 2])),
        (at(20.0, 100.0), boxed(50, 30), GREEN, None),
        (at(130.0, 110.0), ROUND.to_string(), GREY, None),
        (at(120.0, 100.0), boxed(60, 60), WHITE, None),
        (at(200.0, 100.0), boxed(30, 50), GREY, None),
        (at(10.0, 90.0), sides(0, 0, 90, 60), WHITE, Some([8.0, 4.0])),
    ];
    let info = skia_safe::ImageInfo::new((SIZE.0 as i32, SIZE.1 as i32), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
    let skia = |lines: &[([f32; 6], String, u32, Option<[f32; 2]>)]| {
        let mut surface = skia_safe::surfaces::raster(&info, None, None).unwrap();
        surface.canvas().clear(skia_safe::Color::BLACK);
        for ([a, b, c, d, e, f], path, color, dashes) in lines {
            let to = skia_safe::Matrix::new_all(a * zoom, b * zoom, c * zoom, d * zoom, e * zoom, f * zoom, 0.0, 0.0, 1.0);
            let path = skia_safe::utils::parse_path::from_svg(path).unwrap().with_transform(&to);
            let mut paint = skia_safe::Paint::default();
            paint.set_anti_alias(true).set_style(skia_safe::PaintStyle::Stroke).set_stroke_width(1.0).set_color(skia_safe::Color::new(*color));
            if let Some(dashes) = dashes {
                paint.set_path_effect(skia_safe::PathEffect::dash(dashes, 0.0));
            }
            surface.canvas().draw_path(&path, &paint);
        }
        let mut rgba = vec![0; (SIZE.0 * SIZE.1 * 4) as usize];
        assert!(surface.read_pixels(&info, &mut rgba, SIZE.0 as usize * 4, (0, 0)));
        rgba
    };
    let zoom = zoom as f64;
    let (w, h) = (SIZE.0 as f64, SIZE.1 as f64);
    let view = View { x: 0.0, y: 0.0, w: w / zoom, h: h / zoom, zoom, cx: 0.0, cy: 0.0, cw: w, ch: h, dpr: 1.0, page: String::new(), visible: true, preview: 0.0, grid: false, outline: 0.0 };
    let ours = drawn(&of(&rows).shown().unwrap(), &view, SIZE).0;
    let theirs = skia(&lines);
    if let Some(out) = std::env::var_os("LIGMA_OUT") {
        for (name, rgba) in [("ours", &ours), ("skia", &theirs)] {
            super::picture::Picture { width: SIZE.0, height: SIZE.1, rgba: rgba.clone() }.write(&std::path::Path::new(&out).join(format!("{name}.png")));
        }
    }
    let (average, far) = apart(&ours, &theirs);
    println!("off by {average:.3} on average, {far:.3}% far off, and {:.3} with none", apart(&skia(&[]), &theirs).0);
    assert!(average < 0.2 && far < 0.1, "not as Skia has them");
    for n in 0..lines.len() {
        let without = apart(&ours, &skia(&[&lines[..n], &lines[n + 1..]].concat())).0;
        assert!(without > average, "as much like it without {:?}", lines[n]);
    }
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
