//! How the canvas is shown: Figma's view settings, the screen's scale, the
//! window, tabs, and images that come late

use serde_json::Value;

use super::stage::Fixture;
use super::{approved, check, data, open, Look};

/// `scene` seen from `look` with the header changed by `change`, as approved
fn set(name: &str, scene: &str, look: Look, change: impl Fn(&mut Value)) {
    let shown = open(&format!("scenes/{scene}"), true, |open| {
        let fixture = open.fixture.clone();
        let stage = open.tab();
        stage.send(&fixture.frames[0], |header| {
            look.put(header);
            change(header);
        });
        stage.still()
    });
    approved(&format!("settings::{name}"), &format!("settings/{name}"), &shown);
}

macro_rules! settings {
    ($($name:ident: $scene:literal at $x:literal, $y:literal by $scale:literal, $($field:literal = $value:expr),+;)+) => {
        $(#[test]
        fn $name() {
            set(stringify!($name), $scene, Look::new($x, $y, $scale, (560, 420)), |header| {
                $(header[$field] = serde_json::json!($value);)+
            });
        })+
    };
}

settings! {
    pixel_preview_of_one: "vectors" at 5.0, 5.0 by 6.0, "preview" = 1;
    pixel_preview_of_two: "vectors" at 5.0, 5.0 by 6.0, "preview" = 2;
    pixel_preview_of_text: "text" at 438.0, 8.0 by 5.0, "preview" = 1;
    pixel_preview_from_between_pixels: "corners" at 9.37, 8.61 by 4.7, "preview" = 1;
    pixel_preview_further_out_than_it: "corners" at 0.0, 0.0 by 0.8, "preview" = 1;
    pixel_grid: "corners" at 8.0, 8.0 by 16.0, "grid" = true;
    pixel_grid_from_between_pixels: "gradients" at 8.3, 8.7 by 9.7, "grid" = true;
    pixel_grid_off: "corners" at 8.0, 8.0 by 16.0, "grid" = false;
    pixel_grid_over_a_preview: "corners" at 8.0, 8.0 by 16.0, "grid" = true, "preview" = 1;
    no_background: "fills" at 0.0, 0.0 by 1.0, "bg" = [0.0, 0.0, 0.0, 0.0], "checker" = 1;
    no_background_with_dots: "fills" at 0.0, 0.0 by 1.0, "bg" = [0.0, 0.0, 0.0, 0.0], "checker" = 2;
    no_background_in_dark_mode: "fills" at 0.0, 0.0 by 1.0, "bg" = [0.0, 0.0, 0.0, 0.0], "checker" = 3;
    faint_background: "fills" at 0.0, 0.0 by 2.3, "bg" = [1.0, 0.4, 0.2, 0.4], "checker" = 1;
    black_background: "shadows" at 0.0, 0.0 by 1.0, "bg" = [0.0, 0.0, 0.0, 1.0];
    outlines: "interface" at 0.0, 0.0 by 1.0, "outline" = 0xf5f5f5;
}

/// On a screen scaled this much, where the canvas's edges fall between its
/// pixels, so it's drawn at one size and shown stretched to another
fn scaled(name: &str, dpr: f64, size: (u32, u32)) {
    let look = Look { dpr, ..Look::new(0.0, 0.0, dpr, size) };
    set(name, "interface", look, |header| {
        // As the sidebar's edge puts it
        header["cx"] = (241.3).into();
        header["cy"] = (47.6).into();
    });
}

#[test]
fn screen_at_125() {
    scaled("screen_at_125", 1.25, (801, 603));
}

#[test]
fn screen_at_150() {
    scaled("screen_at_150", 1.5, (803, 601));
}

#[test]
fn screen_at_175() {
    scaled("screen_at_175", 1.75, (802, 605));
}

#[test]
fn screen_at_200() {
    scaled("screen_at_200", 2.0, (801, 603));
}

/// The window made bigger and smaller
#[test]
fn resizing_the_window() {
    open("scenes/interface", true, |open| {
        let look = Look::new(0.0, 0.0, 1.0, (640, 480));
        let sizes = [(640, 480), (900, 480), (900, 700), (1400, 900), (300, 200), (641, 483)];
        let fresh: Vec<_> = sizes.iter().map(|&size| open.fresh(Look { size, ..look })).collect();
        let stage = open.start(look);
        for (index, size) in sizes.into_iter().enumerate() {
            stage.look(Look { size, ..look });
            check(&format!("settings::resizing_the_window step {index}"), &stage.now(), "drawn at that size from nothing", &fresh[index], &super::near("interface"));
        }
    });
}

/// To another file's tab and back, with nothing of one in the other
#[test]
fn switching_tabs() {
    let (first, second) = ("scenes/images", "scenes/masks");
    let other = Fixture::open(&data().join(format!("{second}.zip")));
    let look = Look::new(0.0, 0.0, 1.0, (640, 480));
    let theirs = open(second, true, |open| open.fresh(look));
    open(first, true, |open| {
        open.stage.add_images(&other);
        let ours = open.fresh(look);
        let fixture = open.fixture.clone();
        let stage = &mut open.stage;
        for round in 0..3 {
            for (name, body, picture) in [("one", &fixture.frames[0], &ours), ("another", &other.frames[0], &theirs)] {
                stage.tab(name);
                // Back on a tab, Figma sends its whole scene again
                stage.send(body, |header| look.put(header));
                check(&format!("settings::switching_tabs {name} {round}"), &stage.still(), "drawn alone", picture, &super::near("images"));
            }
        }
    });
}

/// Images that come after the rest is drawn, as the view moves
fn images_come_late(scene: &str) {
    let look = super::scenes::first(scene);
    let name = format!("scenes/{scene}");
    let fresh = open(&name, true, |open| open.fresh(look));
    // So that none of them are there from before
    super::close();
    open(&name, true, |open| {
        open.stage.images.hold(true);
        let stage = open.start(look);
        stage.still();
        stage.look(look.moved(120.0, 60.0));
        stage.now();
        stage.look(look.zoomed(look.scale * 0.6));
        stage.now();
        stage.look(look);
        stage.images.hold(false);
        check(&format!("settings::images_come_late::{scene}"), &stage.still(), "drawn with them", &fresh, &super::near(scene));
    });
}

/// Images that come zoomed out from what was drawn without them, wherever
/// each is seen, are in that too once it's zoomed back to
fn images_come_zoomed_out(scene: &str) {
    let look = super::scenes::first(scene);
    let name = format!("scenes/{scene}");
    let fresh = open(&name, true, |open| open.fresh(look));
    super::close();
    open(&name, true, |open| {
        open.stage.images.hold(true);
        let stage = open.start(look);
        stage.still();
        stage.look(look.zoomed(look.scale * 0.6));
        stage.still();
        stage.images.hold(false);
        stage.still();
        stage.look(look);
        check(&format!("settings::images_come_zoomed_out::{scene}"), &stage.still(), "drawn with them", &fresh, &super::near(scene));
    });
}

/// Zoomed in on, with only the small copies of its images there were for it
/// far out till it's all drawn, then as sharp as drawn there from nothing,
/// `off` of a pixel off the pixels
fn images_sharpen(scene: &str, off: f64) {
    let look = super::scenes::first(scene).moved(off, off);
    let name = format!("scenes/{scene}");
    let fresh = open(&name, true, |open| open.fresh(look));
    super::close();
    open(&name, true, |open| {
        let stage = open.start(look.zoomed(look.scale * 0.1));
        stage.still();
        stage.images.hold(true);
        stage.look(look);
        stage.still();
        stage.images.hold(false);
        check(&format!("settings::images_sharpen::{scene} {off}"), &stage.still(), "drawn there from nothing", &fresh, &super::near(scene));
    });
}

mod images_sharpen {
    #[test]
    fn images() {
        super::images_sharpen("images", 0.0);
    }
    #[test]
    fn images_between_pixels() {
        super::images_sharpen("images", 0.4);
    }
    #[test]
    fn interface() {
        super::images_sharpen("interface", 0.0);
    }
    #[test]
    fn interface_between_pixels() {
        super::images_sharpen("interface", 0.4);
    }
}

mod images_come_zoomed_out {
    #[test]
    fn images() {
        super::images_come_zoomed_out("images");
    }
    #[test]
    fn masks() {
        super::images_come_zoomed_out("masks");
    }
    #[test]
    fn interface() {
        super::images_come_zoomed_out("interface");
    }
    #[test]
    fn pictures() {
        super::images_come_zoomed_out("pictures");
    }
    #[test]
    fn cut() {
        super::images_come_zoomed_out("cut");
    }
    #[test]
    fn silhouettes() {
        super::images_come_zoomed_out("silhouettes");
    }
}

mod images_come_late {
    #[test]
    fn images() {
        super::images_come_late("images");
    }
    #[test]
    fn masks() {
        super::images_come_late("masks");
    }
    #[test]
    fn interface() {
        super::images_come_late("interface");
    }
}
