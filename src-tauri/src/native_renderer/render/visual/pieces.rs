//! Each scene drawn in pieces as big files are, the same as drawn whole. A
//! page of more than a few thousand layers is drawn as pieces of it kept
//! apart, which the scenes are too small to be, so they're split here as
//! small as they can be

use super::{super::{SCENES_GREW, SLICE_IN_TEST, VELLO_PACE}, check, near, open, open_split, picture::Allow, scenes, view};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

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

scenes! { fills gradients steps images strokes corners vectors text shadows cut blurs textures seeded glass glass_settings glass_clear glass_groups glass_alone glass_dark glass_checker glass_layers fading photos silhouettes leftovers burns grain invented_light invented_clear invented_dark invented_color mixed skewed masked pictures masks blends clips transforms patterns borders brushes specks tiles seams wide interface dense faraway sections dark clear turned3d frosted ties panes seen_through turned_blends aligned paints noises letters turned_things patterned in_patterns turned_edges striped_glass shaders }

/// Images coming while a view's pieces are encoded a few a pass, as they are
/// where there are many, show in all of them: in those encoded without them
/// and not drawn yet too, which nothing was noted to wait for
#[test]
fn images_between_passes() {
    let scene = "invented_clear";
    let look = view(scene, scenes::TESTED.iter().find(|(name, _)| *name == scene).unwrap().1[0]);
    let name = format!("scenes/{scene}");
    let whole = open(&name, true, |open| open.fresh(look));
    let allow = Allow { some: near(scene).some.max(4000), ..near(scene) };
    let [most, stopped] = &SLICE_IN_TEST;
    open_split(&name, true, Some(0), |open| {
        let mut between = 0;
        // Passes stop for as long as a tile's drawn where the processor does
        let pause = Duration::from_millis(if super::software() { 2500 } else { 200 });
        for after in [1, 2, 3, 5, 8, 14, 22] {
            open.stage.forget();
            open.stage.images.hold(true);
            // One each, by one thread or another
            most.store(1, Ordering::Relaxed);
            let stage = open.start(look);
            let begun = Instant::now();
            while stage.images.requests.queue.lock().unwrap().is_empty() && begun.elapsed() < Duration::from_secs(20) {
                std::thread::yield_now();
            }
            let (from, mut last) = (stopped.load(Ordering::Relaxed), (0, Instant::now()));
            while last.0 < after && last.1.elapsed() < pause {
                let passes = stopped.load(Ordering::Relaxed) - from;
                if passes > last.0 {
                    last = (passes, Instant::now());
                }
            }
            between += (last.0 >= after) as usize;
            stage.images.hold(false);
            let shown = stage.still();
            most.store(usize::MAX, Ordering::Relaxed);
            check(&format!("pieces::images_between_passes::{after}"), &shown, "drawn whole", &whole, &allow);
        }
        println!("pieces::images_between_passes: {between} came between passes");
        assert!(between > 1, "pieces::images_between_passes: images came between passes only {between} times");
    });
}

/// What a pass that stops partway made room for is kept for the next, as
/// it's made again for each of a level's tiles otherwise, MB each
#[test]
fn scenes_kept_between_passes() {
    let test = "pieces::scenes_kept_between_passes";
    let scene = "dense";
    let look = view(scene, scenes::TESTED.iter().find(|(name, _)| *name == scene).unwrap().1[0]);
    let [most, stopped] = &SLICE_IN_TEST;
    open_split(&format!("scenes/{scene}"), true, Some(0), |open| {
        let grew: Vec<(usize, usize)> = (0..5)
            .map(|_| {
                open.stage.forget();
                let before = [&SCENES_GREW, stopped].map(|count| count.load(Ordering::Relaxed));
                most.store(20, Ordering::Relaxed);
                open.start(look).still();
                most.store(usize::MAX, Ordering::Relaxed);
                (SCENES_GREW.load(Ordering::Relaxed) - before[0], stopped.load(Ordering::Relaxed) - before[1])
            })
            .collect();
        println!("{test}: bytes of room made, and passes stopped, each time: {grew:?}");
        assert!(grew.iter().all(|(_, stopped)| *stopped > 1), "{test}: passes weren't stopped: {grew:?}");
        let later: usize = grew[1..].iter().map(|(bytes, _)| bytes).sum();
        assert!(later <= grew[0].0 / 2, "{test}: room made over and over: {grew:?}");
    });
}

/// A tile that took longer to draw than the renderer keeps what it draws with
/// once idle had it all given back partway, and made again, over and over
#[test]
fn slow_drawing_isnt_idle() {
    let test = "pieces::slow_drawing_isnt_idle";
    let scene = "dense";
    let look = view(scene, scenes::TESTED.iter().find(|(name, _)| *name == scene).unwrap().1[0]);
    let [most, stopped] = &SLICE_IN_TEST;
    open_split(&format!("scenes/{scene}"), true, Some(0), |open| {
        open.start(look).still();
        open.stage.forget();
        let before = [&SCENES_GREW, stopped].map(|count| count.load(Ordering::Relaxed));
        most.store(20, Ordering::Relaxed);
        // A pass that stops partway takes half this
        VELLO_PACE.store(2000, Ordering::Relaxed);
        let stage = open.start(look);
        let begun = Instant::now();
        while stopped.load(Ordering::Relaxed) < before[1] + 6 && begun.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(20));
        }
        VELLO_PACE.store(0, Ordering::Relaxed);
        stage.still();
        most.store(usize::MAX, Ordering::Relaxed);
        let [grew, stopped] = [SCENES_GREW.load(Ordering::Relaxed) - before[0], stopped.load(Ordering::Relaxed) - before[1]];
        println!("{test}: {grew} bytes of room made in {stopped} passes that stopped, over {:.1?}", begun.elapsed());
        assert!(stopped >= 6, "{test}: only {stopped} passes were stopped");
        assert_eq!(grew, 0, "{test}: bytes of room made again");
    });
}
