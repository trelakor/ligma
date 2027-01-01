//! Each scene at each of its views, drawn from nothing

use std::time::{Duration, Instant};

use super::stage::DECODED;
use super::{all_packed, approved, check, near, open, view, views, within, Look};

/// As approved
fn looks_right(scene: &str, at: &str) {
    let shown = all_packed(|| open(&format!("scenes/{scene}"), true, |open| open.fresh(view(scene, at))));
    approved(&format!("scenes::{scene}::{at}::looks_right"), &format!("{scene}-{at}"), &shown);
}

/// The same once the view's gone there from `from`, with nothing of where
/// it was left over
fn same_from(test: &str, scene: &str, from: Look, to: Look) {
    open(&format!("scenes/{scene}"), true, |open| {
        let fresh = open.fresh(to);
        let stage = open.start(from);
        stage.still();
        const STEPS: u32 = 14;
        for step in 1..STEPS {
            let t = step as f64 / STEPS as f64;
            let mix = |a: f64, b: f64| a + (b - a) * t;
            stage.look(Look { x: mix(from.x, to.x), y: mix(from.y, to.y), scale: from.scale * (to.scale / from.scale).powf(t), ..to });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        stage.look(to);
        check(test, &stage.still(), "drawn there from nothing", &fresh, &near(scene));
    });
}

/// Closer than `to`, and further out
pub(super) fn around(to: Look) -> [Look; 2] {
    [to.zoomed(to.scale * 2.6).moved(900.0, 400.0), to.zoomed(to.scale * 0.23).moved(-90.0, 50.0)]
}

fn same_after_zooming_out(scene: &str, at: &str) {
    let to = view(scene, at);
    same_from(&format!("scenes::{scene}::{at}::same_after_zooming_out"), scene, around(to)[0], to);
}

fn same_after_zooming_in(scene: &str, at: &str) {
    let to = view(scene, at);
    same_from(&format!("scenes::{scene}::{at}::same_after_zooming_in"), scene, around(to)[1], to);
}

macro_rules! scenes {
    ($($scene:ident [$($view:ident)+])+) => {
        $(mod $scene {
            $(mod $view {
                const AT: (&str, &str) = (stringify!($scene), stringify!($view));
                #[test]
                fn looks_right() {
                    super::super::looks_right(AT.0, AT.1);
                }
                #[test]
                fn same_after_zooming_out() {
                    super::super::same_after_zooming_out(AT.0, AT.1);
                }
                #[test]
                fn same_after_zooming_in() {
                    super::super::same_after_zooming_in(AT.0, AT.1);
                }
            })+
        })+
        pub const TESTED: &[(&str, &[&str])] = &[$((stringify!($scene), &[$(stringify!($view)),+])),+];
    };
}

scenes! {
    fills [x1 x2 small]
    gradients [x1 x2 small]
    steps [x1 x2 small]
    images [x1 x2 small]
    strokes [x1 x2 small]
    corners [x1 x2 small]
    vectors [x1 x2 small]
    text [x1 x2 small close]
    shadows [x1 x2 small]
    cut [x1 x2 half small]
    blurs [x1 x2 small]
    textures [x1 x2 small]
    seeded [x1 x2 close]
    glass [x1 x2 small]
    glass_settings [x1 x2 close small tiny lit text rim]
    glass_clear [x1 x2 close small]
    glass_groups [x1 x2 far small]
    glass_alone [x1 x2 far small]
    glass_dark [x1 x2 close small tiny text]
    glass_checker [x1 x2 close small tiny text]
    glass_layers [x1 x2 far small]
    glass_letters [x1 close]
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
    masks [x1 x2 small]
    blends [x1 x2 small]
    clips [x1 x2 small]
    transforms [x1 x2 small]
    patterns [x1 x2 small]
    borders [x1 x2 half small]
    past [x1 x2 small]
    outlines [x1 x2 small]
    dashes [x1 x2 small]
    brushes [x1 x2 small]
    specks [x1 x2 half small tiny]
    shapes [x1 x2 small]
    writing [x1 x2 small]
    emoji [x1 x2 small]
    layouts [x1 x2 small]
    tiles [x1 x2 small]
    seams [x1 between small]
    wide [corner small]
    interface [x1 x2 small]
    dense [x1 small far]
    faraway [near right up corner]
    sections [x1 small]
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
    shaders [x1 x2 small]
}

/// The view `scene` is looked at from first
pub fn first(scene: &str) -> Look {
    view(scene, TESTED.iter().find(|(name, _)| *name == scene).unwrap().1[0])
}

/// An emoji's picture is had once however many times it's drawn, and where it
/// can't be had, it's a gap, now and then asked for again till it can
#[test]
fn emoji_had_once() {
    const LOST: &str = "apple-1f680";
    open("scenes/emoji", true, |open| {
        let look = view("emoji", "x1");
        open.fresh.clear();
        DECODED.lock().unwrap().replace(Vec::new());
        let whole = open.fresh(look);
        let mut had: Vec<_> = DECODED.lock().unwrap().take().unwrap().into_iter().map(|(key, ..)| key).filter(|key| key.starts_with("apple-")).collect();
        had.sort();
        let all = had.len();
        had.dedup();
        assert_eq!((all, had.len()), (14, 14), "had more than once, or not at all: {had:?}");

        let recorded = open.fixture.clone();
        let stage = open.tab_shown();
        stage.forget();
        stage.lose_image(LOST);
        let stage = open.start(look);
        let without = stage.still();
        assert!(!without.apart(&whole, 1).within(&near("emoji")), "nothing's gone without {LOST}");
        // Asked for again after 1 s, and then after 2 more
        std::thread::sleep(Duration::from_millis(2500));
        let asked = std::mem::take(&mut *stage.images.missing.lock().unwrap());
        assert!((1..=2).contains(&asked.len()) && asked.iter().all(|key| key.starts_with(LOST)), "asked for: {asked:?}");
        stage.add_images(&recorded);
        let since = Instant::now();
        while !stage.still().apart(&whole, 1).within(&near("emoji")) {
            assert!(since.elapsed() < within(20), "{LOST} isn't drawn though it can be had again");
            std::thread::sleep(Duration::from_millis(100));
        }
        stage.images.missing.lock().unwrap().clear();
    });
}

#[test]
fn every_scene_is_tested() {
    let mut tested: Vec<String> = TESTED.iter().flat_map(|(scene, views)| views.iter().map(move |view| format!("{scene} {view}"))).collect();
    let mut there: Vec<String> = views().into_iter().flat_map(|(scene, views)| views.into_keys().map(move |view| format!("{scene} {view}"))).collect();
    tested.sort();
    there.sort();
    assert_eq!(tested, there, "views.json has others than the tests do");
    let mut scenes: Vec<&str> = TESTED.iter().map(|(scene, _)| *scene).collect();
    scenes.sort();
    assert_eq!(super::recorded("scenes"), scenes, "tests/visual/scenes has others than the tests do");
}

/// A brush scattered along a stroke looks as the stroke's one shape would,
/// painted over the length of it, and as dark from afar, where each of its
/// specks is far smaller than a pixel. The lines of its stamps are kept, as
/// thousands of them made again whenever they're encoded hold up an edit
#[test]
fn brushes_along_strokes() {
    // How far to the right of each stroke it is as one shape, how far apart
    // the rows of them are, and how many there are
    const APART: (usize, usize, usize) = (200, 60, 11);
    open("scenes/brushes", true, |open| {
        let each_time = || super::super::super::vello::MADE_EACH_TIME.load(std::sync::atomic::Ordering::Relaxed);
        let before = each_time();
        let mut rows = |at: &str| -> Vec<(usize, f64)> {
            let look = view("brushes", at);
            let shown = open.fresh(look);
            let to = |units: usize| (units as f64 * look.scale).round() as usize;
            let pixel = |x: usize, y: usize| &shown.rgba[(y * shown.width as usize + x) * 4..][..3];
            let row = |row: usize| {
                let (mut off, mut dark) = (0, 0.0);
                for (x, y) in (to(8 + row * APART.1)..to(66 + row * APART.1)).flat_map(|y| (0..to(195)).map(move |x| (x, y))) {
                    let here = pixel(x, y);
                    off += (here.iter().zip(pixel(x + to(APART.0), y)).any(|(a, b)| a.abs_diff(*b) > 40)) as usize;
                    dark += here.iter().zip(pixel(0, 0)).map(|(a, b)| *b as f64 - *a as f64).sum::<f64>();
                }
                (off, dark / look.scale.powi(2))
            };
            (0..APART.2).map(row).collect()
        };
        let [close, whole, afar] = ["x2", "x1", "small"].map(&mut rows);
        assert_eq!(each_time() - before, 0, "stamps' lines aren't kept");
        for row in 0..APART.2 {
            println!("scenes::brushes_along_strokes: row {row}: {} and {} pixels off, {:.0} dark, {:.0} and {:.0} from afar", close[row].0, whole[row].0, close[row].1, whole[row].1, afar[row].1);
        }
        for row in 0..APART.2 {
            assert!(close[row].0 < 60 && whole[row].0 < 60, "row {row} isn't what one shape is");
            assert!([&whole, &afar].iter().all(|far| (far[row].1 / close[row].1 - 1.0).abs() < 0.15), "row {row} is lighter or darker from afar");
        }
    });
}
