//! Each scene as close to Figma's own render of it as it's been. Those Figma
//! draws something over itself, as sections' titles, or that are recorded
//! with another shader than it runs, have no picture of its

use crate::native_renderer::fast::HashMap;

use super::picture::Picture;
use super::{data, no_further, open, open_split, Look, Open};

/// Where Figma's picture of each view is from, to a part of a pixel
fn looks() -> HashMap<String, (f64, f64, f64, u32, u32)> {
    serde_json::from_slice(&std::fs::read(data().join("figma/looks.json")).unwrap()).unwrap()
}

/// Pixels a unit in Figma's pixel preview, on in the views named for it
fn preview(at: &str) -> u32 {
    if at == "previewed" { 2 } else { 0 }
}

/// `look` drawn from nothing
fn drawn(open: &mut Open, look: Look, preview: u32) -> Picture {
    if preview == 0 {
        return open.fresh(look);
    }
    let fixture = open.fixture.clone();
    let stage = open.tab();
    stage.send(&fixture.frames[0], |header| {
        look.put(header);
        header["preview"] = preview.into();
    });
    stage.still()
}

/// No further from Figma's own render than it's been
fn like_figma(scene: &str, at: &str) {
    let name = format!("{scene}-{at}");
    let (x, y, scale, w, h) = looks()[&name];
    let figma = Picture::read(&data().join(format!("figma/{name}.png"))).unwrap();
    let shown = open(&format!("scenes/{scene}"), true, |open| {
        let look = Look { dpr: open.fixture.dpr(), ..Look::new(x, y, scale, (w, h)) };
        drawn(open, look, preview(at))
    });
    no_further(&format!("figma::{scene}::{at}"), "figma", &name, &shown, "Figma", &figma);
}

macro_rules! figma {
    ($($scene:ident [$($view:ident)+])+) => {
        $(mod $scene {
            $(#[test]
            fn $view() {
                super::like_figma(stringify!($scene), stringify!($view));
            })+
        })+
        const TESTED: &[&str] = &[$($(concat!(stringify!($scene), "-", stringify!($view))),+),+];
    };
}

figma! {
    fills [x1 x2 small]
    gradients [x1 x2 small]
    steps [x1 x2 small]
    images [x1 x2 small previewed]
    strokes [x1 x2 small]
    corners [x1 x2 small]
    vectors [x1 x2 small]
    text [x1 x2 small close previewed]
    shadows [x1 x2 small]
    cut [x1 x2 half small]
    blurs [x1 x2 small]
    textures [x1 x2 small]
    seeded [x1 x2 close]
    masks [x1 x2 small]
    blends [x1 x2 small]
    clips [x1 x2 small]
    transforms [x1 x2 small]
    patterns [x1 x2 small]
    borders [x1 x2 half small]
    past [x1 x2 small]
    outlines [x1 x2 small]
    dashes [x1 x2 small]
    specks [x1 x2 half small tiny]
    shapes [x1 x2 small]
    writing [x1 x2 small]
    layouts [x1 x2 small]
    tiles [x1 x2 small]
    seams [x1 between small]
    wide [corner small]
    interface [x1 x2 small]
    dense [x1 small far]
    faraway [near right]
    dark [x1 x2]
    clear [x1 x2]
    turned3d [x1 x2 small]
    frosted [x1 x2 half small]
    stickers [x1 x2 half]
    glass_corners [x1 x2]
    ties [x1 x2 half]
    formats [x1]
    panes [x1 x2 half]
    seen_through [x1 x2 half]
    turned_blends [x1 x2 half small]
    aligned [x1 x2 half small]
    paints [x1 x2 half small]
    noises [x1 x2 half small]
    letters [x1 x2 half small]
    turned_things [x1 x2 half small]
    patterned [x1 x2 half small]
    in_patterns [x1 x2 half small]
    turned_edges [x1 x2 half]
    striped_glass [x1 x2 half small tiny]
    glass [x1 x2 small]
    glass_settings [x1 x2 close small tiny lit text rim]
    glass_clear [x1 x2 close small]
    glass_groups [x1 x2 far small]
    glass_alone [x1 x2 far small]
    glass_dark [x1 x2 close small tiny text]
    glass_checker [x1 x2 close small tiny text]
    glass_layers [x1 x2 far small]
    fading [x1 x2 far small]
    photos [x1 x2 small]
    silhouettes [x1 x2 far]
    leftovers [x1 x2]
    burns [x1 x2 far]
    grain [x1 x2 far]
    invented_light [x1 x2 far]
    invented_clear [x1 x2 far]
    invented_dark [x1 x2 far]
    invented_color [x1 x2 far]
    mixed [x1 x2 small]
    skewed [x1 x2 small]
    masked [x1 x2 small]
    pictures [x1 x2 small]
}

#[test]
fn every_picture_is_tested() {
    let mut tested: Vec<String> = TESTED.iter().map(|name| name.to_string()).collect();
    let mut there: Vec<String> = looks().into_keys().collect();
    tested.sort();
    there.sort();
    assert_eq!(tested, there, "tests/visual/figma has others than the tests do");
}

/// Draws what's asked for, for scripts/visual/compare.py to put next to
/// Figma's
#[test]
#[ignore = "draws what it's asked to"]
fn draws() {
    #[derive(serde::Deserialize)]
    struct Asked {
        /// Where it is, without its .zip
        recording: String,
        look: (f64, f64, f64, u32, u32),
        to: std::path::PathBuf,
        /// See `open_split`
        #[serde(default)]
        split: Option<u32>,
        /// Pixels a unit Figma's pixel preview shows
        #[serde(default)]
        preview: u32,
        /// As where Vello can't start
        #[serde(default)]
        skia: bool,
    }
    let asked: Vec<Asked> = serde_json::from_slice(&std::fs::read(std::env::var_os("LIGMA_VISUAL_DRAW").unwrap()).unwrap()).unwrap();
    for Asked { recording, look: (x, y, scale, w, h), to, split, preview, skia } in asked {
        open_split(&recording, !skia, split, |open| {
            let look = Look { dpr: open.fixture.dpr(), ..Look::new(x, y, scale, (w, h)) };
            drawn(open, look, preview)
        })
        .write(&to);
    }
}

/// Writes the layers of a part of a recording, for scripts/visual/compare.py
/// to show why it's drawn as it is
#[test]
#[ignore = "writes what it's asked to"]
fn layers() {
    use super::super::super::{rt, tree};
    let asked = |name| std::env::var(format!("LIGMA_VISUAL_{name}")).unwrap();
    let area: Vec<f32> = asked("AREA").split(',').map(|v| v.parse().unwrap()).collect();
    let fixture = super::stage::Fixture::open(&std::path::PathBuf::from(asked("RECORDING")));
    let mut tree = tree::Tree::new(rt::Schema::bundled());
    for frame in &fixture.frames {
        tree.apply(&tree::Frame::parse(frame.clone()).unwrap()).unwrap();
    }
    println!("{}", tree.described(skia_safe::Rect::from_ltrb(area[0], area[1], area[2], area[3])));
}
