//! Busy tiles, which are put down partway and taken up again so frames to show
//! needn't wait for them (see `PAUSE_NEVER` in Vello's fine.wgsl), drawn as
//! those drawn to their end at once

use std::sync::atomic::Ordering;

use ::vello::{PAUSE_AFTER, PAUSE_DRAWS};

use super::{fail, open, Look};

/// Tiles put down in scenes of any size, `after` as much work, or never,
/// while it's there
struct Rounds(u32, u32);

impl Rounds {
    fn new(draws: u32, after: u32) -> Rounds {
        Rounds(PAUSE_DRAWS.swap(draws, Ordering::Relaxed), PAUSE_AFTER.swap(after, Ordering::Relaxed))
    }
}

impl Drop for Rounds {
    fn drop(&mut self) {
        PAUSE_DRAWS.store(self.0, Ordering::Relaxed);
        PAUSE_AFTER.store(self.1, Ordering::Relaxed);
    }
}

fn as_at_once(scene: &str) {
    open(&format!("scenes/{scene}"), true, |open| {
        for scale in [0.02, 0.13, 0.6, 2.0] {
            let look = Look { size: (900, 700), ..super::scenes::first(scene).zoomed(scale) }.on_pixels();
            let mut drawn = |draws, after| {
                let _rounds = Rounds::new(draws, after);
                open.stage.forget();
                open.start(look).still()
            };
            let whole = drawn(u32::MAX, 0);
            // At every shape, which more tiles are put down at than there's
            // room for, and at some
            for after in [1, 40] {
                let rounds = drawn(0, after);
                // Where a draw starts depends on how its tiles were
                // grouped, and rounding with it: by a step of 255, and by one
                // of 16 samples of an edge that falls right on it
                let steps = || rounds.rgba.chunks_exact(4).zip(whole.rgba.chunks_exact(4)).map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0));
                let off = rounds.rgba.len() != whole.rgba.len() || steps().any(|step| step > 16) || steps().filter(|step| *step > 1).count() > 8;
                if off {
                    fail(&format!("rounds::{scene}"), &[("rounds", &rounds), ("at once", &whole)], &format!("at {scale}, put down after {after}, it isn't what's drawn at once"));
                }
            }
        }
    });
}

macro_rules! scenes {
    ($($scene:ident)+) => {
        $(#[test]
        fn $scene() {
            as_at_once(stringify!($scene));
        })+
    };
}

scenes! { dense faraway clips masks blends glass glass_groups shadows gradients images interface text }
