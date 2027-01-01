//! How much of a tile's drawn at once where Skia draws, so that a pan begun
//! meanwhile hasn't long to wait for it

use std::collections::VecDeque;
use std::time::Duration;

/// About the longest one takes the GPU, or the processor in its place
pub const LONGEST: Duration = Duration::from_millis(30);
/// A tile's drawn in about this many at most, however long each seems to take,
/// or one whose every slice waits for others drawing would take minutes
pub const SLICES: usize = 16;
/// How many of the last to go by
const LAST: usize = 16;
/// How many parts to begin with, not knowing yet how long they take
pub const FIRST: usize = 128;
/// As good as all there are
pub const ALL: usize = 1 << 14;

/// Has tests draw this many at once, whatever they take, if not 0
#[cfg(test)]
pub static HELD_TO: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub struct Pace {
    /// How many parts of pictures one's drawn of at most
    most: Option<usize>,
    /// How many each of the last was of, and what it took till it was drawn
    last: VecDeque<(f64, f64)>,
    /// What each picture took of them, but for the waiting
    each: Option<f64>,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace { most: Some(FIRST), last: VecDeque::new(), each: None }
    }
}

impl Pace {
    /// Whether it's known to take a while
    pub fn slow(&self) -> bool {
        self.most(1) < FIRST
    }

    /// How many to draw at once of a tile of `all`
    pub fn most(&self, all: usize) -> usize {
        #[cfg(test)]
        if HELD_TO.load(std::sync::atomic::Ordering::Relaxed) > 0 {
            return HELD_TO.load(std::sync::atomic::Ordering::Relaxed).max(all.div_ceil(SLICES));
        }
        self.most.unwrap_or(usize::MAX).max(all.div_ceil(SLICES))
    }

    /// One of `count` parts was drawn `took` after it was sent. Where
    /// others draw as well, most of that may be waiting for them, which is
    /// what it'd take for none, and fewer at once would only have it wait more
    /// often
    pub fn drew(&mut self, count: usize, took: Duration) {
        if count == 0 {
            return;
        }
        let (longest, took, count) = (LONGEST.as_secs_f64(), took.as_secs_f64(), count as f64);
        self.last.truncate(LAST - 1);
        self.last.push_front((count, took));
        self.each = self.longer_each().or(self.each);
        let each = self.each.unwrap_or(took / count);
        if took > longest && each * count > longest {
            self.most = Some(((longest / each) as usize).max(1));
        } else if took > longest || took < longest / 2.0 {
            self.most = self.most.map(|most| most.max(count as usize) * 2).filter(|most| *most < ALL);
        }
    }

    /// How much longer the last few took for each picture more they were of,
    /// by least squares, unless all were of as many
    fn longer_each(&self) -> Option<f64> {
        let mean = |of: fn(&(f64, f64)) -> f64| self.last.iter().map(of).sum::<f64>() / self.last.len() as f64;
        let (count, took) = (mean(|one| one.0), mean(|one| one.1));
        let (across, up) = self.last.iter().fold((0.0, 0.0), |(across, up), one| (across + (one.0 - count).powi(2), up + (one.0 - count) * (one.1 - took)));
        (across > 0.0).then(|| (up / across).clamp(0.0, took / count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the longest of the last few of 60 took, and how many each was of,
    /// where one waits `wait` ms to be drawn, and each picture takes `each` ms
    /// after 30 that took next to nothing
    fn settles(each: f64, wait: f64) -> (f64, usize) {
        let mut pace = Pace::default();
        let took: Vec<(f64, usize)> = (0..60)
            .map(|nth| {
                let count = pace.most(1).min(64);
                let took = wait + if nth < 30 { 0.01 } else { each } * count as f64;
                pace.drew(count, Duration::from_secs_f64(took / 1000.0));
                (took, count)
            })
            .skip(50)
            .collect();
        (took.iter().map(|(took, _)| *took).fold(0.0, f64::max), took.iter().map(|(_, count)| *count).min().unwrap())
    }

    #[test]
    fn slow_ones_are_short() {
        for each in [1.0, 3.0, 7.0, 14.0] {
            let (longest, count) = settles(each, 0.0);
            assert!(longest <= 60.0, "{longest} ms of {each}");
            assert!(count as f64 * each >= 7.0, "{count} of {each} ms");
        }
        // Nor fewer than one
        assert_eq!(settles(80.0, 0.0).1, 1);
    }

    #[test]
    fn waiting_doesnt_make_them_small() {
        for wait in [35.0, 80.0, 300.0] {
            let (_, count) = settles(0.05, wait);
            assert!(count >= 32, "{count} at once with {wait} ms to wait");
        }
    }

    /// How many slices `tiles` of 60 pictures are drawn in, more at once the
    /// further into one, each taking what `took` says of how many it's of
    fn slices(tiles: usize, mut took: impl FnMut(usize) -> f64) -> usize {
        let (mut pace, mut slices) = (Pace::default(), 0);
        for _ in 0..tiles {
            let (mut left, mut group) = (60, 2);
            while left > 0 {
                let count = pace.most(60).min(group).min(left);
                pace.drew(count, Duration::from_secs_f64(took(count) / 1000.0));
                (left, group, slices) = (left - count, group * 2, slices + 1);
            }
        }
        slices
    }

    #[test]
    fn uneven_waits_dont_either() {
        let quick = slices(24, |_| 1.0);
        for seed in 1..40u64 {
            let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let busy = slices(24, |count| {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                20.0 + 280.0 * ((random >> 11) as f64 / (1u64 << 53) as f64).powi(2) + 0.05 * count as f64
            });
            assert!(busy <= quick * 2, "{busy} slices with others drawing, {quick} without");
        }
    }

    #[test]
    fn ends_however_long_each_seems() {
        let slow = slices(24, |count| 1000.0 * count as f64);
        assert!(slow <= 24 * SLICES, "{slow} slices");
    }
}
