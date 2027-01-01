//! Where Skia draws all of it, as it does where Vello can't start, no
//! further from how Vello does than it's been

use super::{all_packed, data, no_further, open, picture::Picture, scenes, software, view, Look};

fn like_vello(scene: &str) {
    let views = scenes::TESTED.iter().find(|(name, _)| *name == scene).unwrap().1;
    all_packed(|| open(&format!("scenes/{scene}"), false, |open| {
        for (nth, at) in views.iter().enumerate() {
            let name = format!("{scene}-{at}");
            let vello = Picture::read(&data().join(format!("approved/{name}.png"))).unwrap_or_else(|| panic!("no picture of {name} is approved yet"));
            no_further(&format!("skia::{scene}::{at}"), "skia", &name, &open.fresh(view(scene, at)), "Vello", &vello);
            // `npm run programs` draws them all like this
            if software() && nth == 0 {
                open.late(view(scene, at));
            }
        }
    }));
}

macro_rules! scenes {
    ($($scene:ident)+) => {
        $(#[test]
        fn $scene() {
            like_vello(stringify!($scene));
        })+
    };
}

scenes! { fills gradients steps images strokes corners vectors text shadows cut blurs textures seeded glass glass_settings glass_clear glass_groups glass_alone glass_dark glass_checker glass_layers fading photos silhouettes leftovers burns grain invented_light invented_clear invented_dark invented_color mixed skewed masked pictures masks blends clips transforms patterns borders outlines dashes brushes specks shapes writing emoji layouts tiles seams wide interface dense faraway sections dark clear turned3d frosted stickers glass_corners ties formats panes seen_through turned_blends aligned paints noises letters turned_things patterned in_patterns turned_edges striped_glass shaders }

/// It comes to rest on the biggest screens, where the view needs more tiles
/// of the coarse level than are kept: one of them went each time, and was
/// drawn again for good
#[test]
fn rests_on_a_big_screen() {
    if software() {
        return;
    }
    open("scenes/dense", false, |open| {
        open.start(Look { size: (3840, 2160), ..scenes::first("dense") }.on_pixels()).still();
    });
}
