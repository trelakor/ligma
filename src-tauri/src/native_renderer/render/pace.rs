//! How much of a tile's drawn at once where Skia draws, so that a pan begun
//! meanwhile hasn't long to wait for it

use std::time::Duration;

/// About the longest one takes the GPU, or the processor in its place
pub const LONGEST: Duration = Duration::from_millis(30);

#[derive(Default)]
pub struct Pace {
    /// How many pictures one's drawn of at most
    most: Option<usize>,
    /// How many the last was of, what it took till it was drawn, and how much
    /// of that each of them
    last: Option<(usize, f64, f64)>,
}

impl Pace {
    pub fn most(&self) -> usize {
        self.most.unwrap_or(usize::MAX)
    }

    /// One of `count` pictures was drawn `took` after it was sent. Where
    /// others draw as well, most of that may be waiting for them, which is
    /// what's left of it for none, going by the last, and fewer at once would
    /// only have it wait more often
    pub fn drew(&mut self, count: usize, took: Duration) {
        if count == 0 {
            return;
        }
        let (longest, took) = (LONGEST.as_secs_f64(), took.as_secs_f64());
        let each = match self.last {
            Some((had, before, _)) if had != count => ((took - before) / (count as f64 - had as f64)).max(0.0),
            // Others it's of may take longer than those before
            Some((_, before, each)) => each.max((took - before) / count as f64),
            None => took / count as f64,
        };
        if took > longest && each * count as f64 > longest {
            self.most = Some(((longest / each) as usize).min(count / 2).max(1));
        } else if took > longest || took < longest / 2.0 {
            self.most = self.most.map(|most| most.max(count) * 2).filter(|most| *most < 1000);
        }
        self.last = Some((count, took, each));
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
                let count = pace.most().min(64);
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
        // One can't be cut
        assert_eq!(settles(80.0, 0.0).1, 1);
    }

    #[test]
    fn waiting_doesnt_make_them_small() {
        for wait in [35.0, 80.0, 300.0] {
            let (_, count) = settles(0.05, wait);
            assert!(count >= 32, "{count} at once with {wait} ms to wait");
        }
    }
}
