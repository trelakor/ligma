//! Vello stopping after an error while the renderer draws

use std::sync::atomic::Ordering;

use super::super::super::vello::FAIL_START;
use super::super::{FAIL_VELLO, LOSE_VELLO, STOP_VELLO};
use super::stage::Stage;
use super::{near, Look};

/// How many of its tiles Skia drew
fn by_skia(stage: &Stage) -> usize {
    stage.sizes().iter().find(|(name, _)| *name == "tiles of Skia's").unwrap().1
}

/// Opens `scene` once `trouble` is set off, and once it's still again it has
/// to be as without, by Vello but for `left` tiles
fn troubled(test: &str, scene: &str, left: usize, trouble: impl FnOnce()) {
    let look = Look { size: (900, 700), ..super::scenes::first(scene) }.on_pixels();
    super::open(&format!("scenes/{scene}"), true, |open| {
        let truth = open.fresh(look);
        trouble();
        let stage = open.start(look);
        let shown = stage.still();
        assert_eq!(by_skia(stage), left, "{test}: tiles left as Skia drew them");
        super::check(test, &shown, "drawn without", &truth, &near(scene));
    });
}

/// Vello stops with tiles not yet checked, which Skia draws meanwhile
#[test]
fn vello_stopped() {
    troubled("lost::vello_stopped", "interface", 0, || STOP_VELLO.store(true, Ordering::SeqCst));
    assert!(!STOP_VELLO.load(Ordering::SeqCst), "lost::vello_stopped: it never stopped");
}

/// Vello can't make a buffer or texture anymore as it draws, which it says
/// rather than close Ligma
#[test]
fn vello_lost() {
    for scene in ["blurs", "patterns", "images", "glass_layers", "gradients"] {
        troubled(&format!("lost::vello_lost::{scene}"), scene, 0, || LOSE_VELLO.store(true, Ordering::SeqCst));
        assert!(!LOSE_VELLO.load(Ordering::SeqCst), "lost::vello_lost::{scene}: it never was");
    }
}

/// Vello can't draw a tile, for something that passes
#[test]
fn vello_failed_twice() {
    troubled("lost::vello_failed_twice", "interface", 0, || *FAIL_VELLO.lock().unwrap() = ("shared texture", 2));
    assert_eq!(FAIL_VELLO.lock().unwrap().1, 0, "lost::vello_failed_twice: it never failed");
}

/// A tile Vello never could draw isn't tried again and again
#[test]
fn vello_never_could() {
    troubled("lost::vello_never_could", "interface", 1, || *FAIL_VELLO.lock().unwrap() = ("atlas full", 1));
}

/// Vello doesn't start, and does the next time
#[test]
fn vello_didnt_start() {
    super::close();
    FAIL_START.store(1, Ordering::SeqCst);
    troubled("lost::vello_didnt_start", "interface", 0, || {});
    assert_eq!(FAIL_START.load(Ordering::SeqCst), 0, "lost::vello_didnt_start: it started");
}
