//! Each scene drawn in pieces as big files are, the same as drawn whole. A
//! page of more than a few thousand layers is drawn as pieces of it kept
//! apart, which the scenes are too small to be, so they're split here as
//! small as they can be

use super::{check, near, open, open_split, picture::Allow, scenes, view};

fn same_in_pieces(scene: &str) {
    let views = scenes::TESTED.iter().find(|(name, _)| *name == scene).unwrap().1;
    let name = format!("scenes/{scene}");
    let whole: Vec<_> = open(&name, true, |open| views.iter().map(|at| open.fresh(view(scene, at))).collect());
    // A piece is kept for zooms up to twice as close, so layers under half
    // a pixel, which a page drawn whole leaves out, are drawn faintly, and
    // far out it's placed from its own corner, where the whole page is
    // rounded to an eighth of a pixel
    let allow = Allow { some: near(scene).some.max(4000), ..near(scene) };
    open_split(&name, true, Some(0), |open| {
        for (at, whole) in views.iter().zip(&whole) {
            check(&format!("pieces::{scene}::{at}"), &open.fresh(view(scene, at)), "drawn whole", whole, &allow);
        }
    });
}

macro_rules! scenes {
    ($($scene:ident)+) => {
        $(#[test]
        fn $scene() {
            same_in_pieces(stringify!($scene));
        })+
    };
}

scenes! { fills gradients steps images strokes corners vectors text shadows cut blurs textures seeded glass glass_settings glass_clear glass_groups glass_alone glass_dark glass_checker glass_layers fading photos silhouettes leftovers burns grain invented_light invented_clear invented_dark invented_color mixed skewed masked pictures masks blends clips transforms patterns borders tiles seams wide interface dense faraway sections dark clear turned3d shaders }
