//! Ligma: how much of a buffer or texture renders needed lately

use std::time::{Duration, Instant};

/// The most of each of `N` sizes needed in the last 2 to 4 seconds, for what's
/// kept from render to render to be made smaller once it's far bigger. What
/// was needed within 2 seconds is never let go of, so renders that take turns
/// needing more and less don't have it made again each time
#[derive(Clone, Copy, Debug)]
pub struct Lately<const N: usize> {
    now: [u32; N],
    before: [u32; N],
    since: Option<Instant>,
}

const EACH: Duration = Duration::from_secs(2);

impl<const N: usize> Default for Lately<N> {
    fn default() -> Self {
        Self { now: [0; N], before: [0; N], since: None }
    }
}

impl<const N: usize> Lately<N> {
    /// The most of each needed lately, with `needed` now
    pub fn most(&mut self, needed: [u32; N]) -> [u32; N] {
        let age = self.since.map(|since| since.elapsed());
        if age.is_none_or(|age| age >= EACH) {
            // After a rest longer than both, neither's lately
            self.before = if age.is_some_and(|age| age < 2 * EACH) { self.now } else { [0; N] };
            self.now = [0; N];
            self.since = Some(Instant::now());
        }
        for (now, needed) in self.now.iter_mut().zip(needed) {
            *now = (*now).max(needed);
        }
        std::array::from_fn(|index| self.now[index].max(self.before[index]))
    }
}
