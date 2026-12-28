//! Lines where there should be none: where tiles meet, and where things of
//! one color that touch do

use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::super::{tiles_from, TILE, WHOLES_IN_TEST};
use super::bursts::{Cards, GRAY};
use super::picture::Picture;
use super::stage::{Fixture, Stage};
use super::{check, fail, near, open, Look};

/// Has Vello draw all of the view at once while it's there, with no tiles
struct Whole;

impl Whole {
    fn new() -> Whole {
        WHOLES_IN_TEST.store(true, Ordering::Relaxed);
        Whole
    }
}

impl Drop for Whole {
    fn drop(&mut self) {
        WHOLES_IN_TEST.store(false, Ordering::Relaxed);
    }
}

/// Drawn in tiles as drawn all at once
fn tiles_join(scene: &str, scale: f64, name: &str) {
    let look = Look { size: (900, 700), ..super::scenes::first(scene).zoomed(scale) }.on_pixels();
    open(&format!("scenes/{scene}"), true, |open| {
        let tiles = open.fresh(look);
        let whole = {
            let _whole = Whole::new();
            open.start(look).still()
        };
        check(&format!("seams::{scene}::{name}"), &tiles, "drawn all at once", &whole, &near(scene));
    });
}

macro_rules! zooms {
    ($($scene:ident)+) => {
        $(mod $scene {
            super::zooms!(@ $scene at_0_21 0.21, at_0_43 0.43, at_0_77 0.77, at_1 1.0, at_1_37 1.37, at_2 2.0, at_3_3 3.3, at_7_9 7.9);
        })+
    };
    (@ $scene:ident $($name:ident $scale:literal),+) => {
        $(#[test]
        fn $name() {
            super::tiles_join(stringify!($scene), $scale, stringify!($name));
        })+
    };
}
use zooms;

zooms! { fills gradients images strokes corners vectors text shadows blurs textures seeded glass glass_settings glass_groups glass_dark glass_checker fading photos masks blends clips transforms patterns seams wide interface dense faraway sections dark clear turned3d shaders }

/// The furthest any pixel inside `part` is from the one at its corner
fn flat(picture: &Picture, part: (u32, u32, u32, u32)) -> (u8, u32, u32) {
    let first = picture.at(part.0, part.1);
    let mut worst = (0, 0, 0);
    for y in part.1..part.1 + part.3 {
        for x in part.0..part.0 + part.2 {
            let off = (0..4).map(|c| picture.at(x, y)[c].abs_diff(first[c])).max().unwrap();
            if off > worst.0 {
                worst = (off, x, y);
            }
        }
    }
    worst
}

/// One rectangle of one color is that color all over, at any zoom short of
/// where the pixel grid shows, from anywhere, at rest and as the view moves
#[test]
fn one_color_is_one_color() {
    open("scenes/wide", true, |open| {
        for (index, scale) in [0.17, 0.25, 0.31, 0.5, 0.68, 0.9, 1.0, 1.1, 1.5, 1.93, 2.0, 2.7, 4.0, 6.1, 7.7].into_iter().enumerate() {
            // Off the pixels by another part of one each time
            let look = Look::new(300.0 + index as f64 * 13.37, 100.0 + index as f64 * 7.77, scale, (900, 600));
            let stage = open.start(look);
            for step in 0..4 {
                stage.look(look.moved(step as f64 * 21.0, step as f64 * 9.5));
                let shown = if step == 0 { stage.still() } else { stage.now() };
                let (off, x, y) = flat(&shown, (0, 0, 900, 600));
                if off > 0 {
                    fail("seams::one_color_is_one_color", &[("shown", &shown)], &format!("at {scale} after {step} steps, the pixel at {x},{y} is off by {off}"));
                }
            }
        }
    });
}

/// A slow gradient has no steps in it
#[test]
fn a_gradient_is_smooth() {
    open("scenes/wide", true, |open| {
        for scale in [0.2, 0.5, 0.83, 1.0, 1.7, 3.1] {
            let look = Look::new(300.3, 4200.7, scale, (900, 500));
            let stage = open.start(look);
            for step in 0..3 {
                stage.look(look.moved(step as f64 * 73.0, step as f64 * 61.0));
                let shown = if step == 0 { stage.still() } else { stage.now() };
                for y in 1..shown.height {
                    for x in 1..shown.width {
                        let (here, left, above) = (shown.at(x, y), shown.at(x - 1, y), shown.at(x, y - 1));
                        let off = (0..3).map(|c| here[c].abs_diff(left[c]).max(here[c].abs_diff(above[c]))).max().unwrap();
                        if off > 2 {
                            fail("seams::a_gradient_is_smooth", &[("shown", &shown)], &format!("at {scale} after {step} steps, it jumps by {off} at {x},{y}"));
                        }
                    }
                }
            }
        }
    });
}

/// Things of one color that touch, where the zoom puts their edges on the
/// pixels, are one color with no line between
#[test]
fn what_touches_on_the_pixels_has_no_line() {
    // Of the scene's cells, five to a row, 160 by 140 apart, those whose
    // things touch at whole units
    let cells = [("rows that touch", 0), ("a fill over a fill", 6), ("a card's separator", 7), ("a stroke inside its edge", 8), ("clips that touch", 12), ("images that touch", 13)];
    open("scenes/seams", true, |open| {
        for scale in [1.0, 2.0, 3.0, 4.0] {
            let look = Look::new(0.0, 0.0, scale, (820 * scale as u32, 430 * scale as u32));
            let shown = open.start(look).still();
            for (name, index) in cells {
                let (x, y) = (10 + index % 5 * 160, 10 + index / 5 * 140);
                // In from the edges, past any round corners
                let inside = [x + 30, y + 2, 80, 116].map(|v| v * scale as u32).into();
                let (off, at, from) = flat(&shown, inside);
                if off > 1 {
                    fail("seams::what_touches_on_the_pixels_has_no_line", &[("shown", &shown), ("cell", &shown.part(inside))], &format!("{name} at {scale} is off by {off} at {at},{from}"));
                }
            }
        }
    });
}

/// The view drawn in parts from half a pixel in shows what's only in the last
/// half pixel of a part: looked for from the whole pixel, a line of it was
/// gone where parts meet
#[test]
fn whats_in_the_last_of_a_part_shows() {
    let test = "seams::whats_in_the_last_of_a_part_shows";
    super::close();
    let mut cards = Cards::new();
    let group = cards.group(1200, 0, GRAY, 0);
    cards.show(&[group]);
    let mut stage = Stage::open(&cards.fixture, true, None);
    let look = Look::new(2.0, 0.0, 0.25, (900, 300));
    // Panned to, with that further into the view than its parts end
    let aside = look.moved(-100.0, 0.0);
    stage.tab("cards").send(&cards.page.whole(), |header| aside.put(header));
    stage.still();
    // Cards from just before where the first part ends, 512 pixels into the
    // view, each a little further. Put there by an edit, which has them drawn
    // on their own
    let ids: Vec<u32> = cards.page.node(group).children().into_iter().take(8).collect();
    let place = |index: usize| ((TILE * 4) as f32 + index as f32 / 4.0, index as f32 * 64.0 + 8.0);
    let edit = cards.page.edit(&ids, |_, id, node| node.put(place(ids.iter().position(|card| *card == id).unwrap())));
    stage.send(&edit, |header| aside.put(header));
    let elsewhere = stage.still();
    stage.look(look);
    let there = stage.still();
    let around = |picture: &Picture, from: u32| picture.part((from + 480, 0, 64, 300));
    let apart = around(&there, 0).apart(&around(&elsewhere, 100), 16);
    println!("{test}: {apart}");
    if apart.pixels > 0 {
        fail(test, &[("where a part ends", &there), ("further in", &elsewhere)], &format!("{apart}"));
    }
}

/// A tiled image starts again at its first row and column, however long it is.
/// A GPU may have a number divided by itself as a little less than 1, which
/// had its last row there again
#[test]
fn a_tiled_image_starts_again_at_its_start() {
    let test = "seams::a_tiled_image_starts_again_at_its_start";
    super::close();
    let fixture = Fixture::open(&super::data().join("scenes/images.zip"));
    let small = |bytes: &[u8]| image::load_from_memory(bytes).is_ok_and(|image| (image.width(), image.height()) == (24, 18));
    let look = Look::new(650.0, 10.0, 1.0, (140, 120));
    let mut wrong = Vec::new();
    for long in [41, 47, 49, 53, 55, 59, 61] {
        let color = |x: u32, y: u32| [(x % long * 2) as u8, (y % long * 2) as u8, 128];
        let mut png = Vec::new();
        image::RgbImage::from_fn(long, long, |x, y| image::Rgb(color(x, y))).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let fixture = Arc::new(fixture.with_image(small, &png));
        let mut stage = Stage::open(&fixture, true, None);
        stage.tab("tiled").send(&fixture.frames[0], |header| look.put(header));
        let shown = stage.still();
        let places = (0..shown.height).flat_map(|y| (0..shown.width).map(move |x| (x, y)));
        let off: Vec<_> = places.filter(|&(x, y)| color(x, y).iter().zip(shown.at(x, y)).any(|(want, got)| want.abs_diff(got) > 1)).collect();
        println!("{test}: {long} long: {} pixels off, first {:?}", off.len(), off.first());
        if !off.is_empty() {
            wrong.push((format!("{long} long"), shown));
        }
    }
    if !wrong.is_empty() {
        let shown: Vec<_> = wrong.iter().map(|(name, picture)| (&name[..], picture)).collect();
        fail(test, &shown, &format!("{} images have other texels than they should where they start again", wrong.len()));
    }
}

/// Units with no end, or nothing in them, are over the tiles they would be
/// by any other count
#[test]
fn units_without_end() {
    for from in [i32::MIN / TILE, -7, 0, 7, i32::MAX / TILE] {
        assert!(tiles_from(f32::NEG_INFINITY, 1.0, from) < -1000 && tiles_from(f32::INFINITY, 1.0, from) > 1000, "from {from}");
        assert!(tiles_from(-1e30, 256.0, from) < -1000 && tiles_from(1e30, 256.0, from) > 1000, "from {from}");
        assert_eq!(tiles_from(f32::NAN, 1.0, from), -from);
    }
    let tile = TILE as f32;
    assert_eq!([tiles_from(-0.5, 1.0, 3), tiles_from(tile, 1.0, 3), tiles_from(tile * 4.0, 0.5, -1)], [-4, -2, 3]);
}
