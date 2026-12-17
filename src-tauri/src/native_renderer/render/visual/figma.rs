//! Each scene as close to Figma's own render of it as it's been. Those Figma
//! draws something over itself, as sections' titles, or that are recorded
//! with another shader than it runs, have no picture of its

use std::collections::HashMap;

use super::picture::Picture;
use super::{data, no_further, open, Look};

/// Where Figma's picture of each view is from, to a part of a pixel
fn looks() -> HashMap<String, (f64, f64, f64, u32, u32)> {
    serde_json::from_slice(&std::fs::read(data().join("figma/looks.json")).unwrap()).unwrap()
}

/// No further from Figma's own render than it's been
fn like_figma(scene: &str, at: &str) {
    let name = format!("{scene}-{at}");
    let (x, y, scale, w, h) = looks()[&name];
    let figma = Picture::read(&data().join(format!("figma/{name}.png"))).unwrap();
    let shown = open(&format!("scenes/{scene}"), true, |open| open.fresh(Look::new(x, y, scale, (w, h))));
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
    images [x1 x2 small]
    strokes [x1 x2 small]
    corners [x1 x2 small]
    vectors [x1 x2 small]
    text [x1 x2 small close]
    shadows [x1 x2 small]
    blurs [x1 x2 small]
    textures [x1 x2 small]
    masks [x1 x2 small]
    blends [x1 x2 small]
    clips [x1 x2 small]
    transforms [x1 x2 small]
    patterns [x1 x2 small]
    seams [x1 between small]
    wide [corner small]
    interface [x1 x2 small]
    dense [x1 small far]
    faraway [near right]
    dark [x1 x2]
    clear [x1 x2]
    turned3d [x1 x2 small]
    glass [x1 x2 small]
}

#[test]
fn every_picture_is_tested() {
    let mut tested: Vec<String> = TESTED.iter().map(|name| name.to_string()).collect();
    let mut there: Vec<String> = looks().into_keys().collect();
    tested.sort();
    there.sort();
    assert_eq!(tested, there, "tests/visual/figma has others than the tests do");
}
