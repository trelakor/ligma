//! Where the units of a page are, a run of them at a time in the order
//! they're drawn, for what draws a part of the page to go through those near
//! it and not every unit there is, tens of thousands on a big one

use skia_safe::Rect;
use std::ops::Range;

/// Most units a run has. What's drawn one after the other is mostly beside
/// each other too
const RUN: usize = 32;

#[derive(Default)]
pub struct Runs {
    /// Each with the first unit in it, up to the first in the next
    runs: Vec<(usize, Rect)>,
    units: usize,
}

impl Runs {
    /// Of as many as `units` at `bounds`. Of those before, the first `start`
    /// and the last `end` are where they were
    pub fn update(&mut self, units: usize, bounds: impl Fn(usize) -> Rect, start: usize, end: usize) {
        // Short ones are left where some come and go
        let (start, end) = if self.runs.len() > 16 + units / RUN * 2 { (0, 0) } else { (start, end) };
        let (from, to) = (self.runs.partition_point(|(first, _)| *first <= start).saturating_sub(1), self.runs.partition_point(|(first, _)| *first < self.units - end));
        let at = |run: usize| self.runs.get(run).map_or(self.units, |(first, _)| *first);
        // The last of those looked at again, as it was and as it is
        let (first, was) = (at(from).min(start), at(to));
        let last = units - (self.units - was);
        let made: Vec<(usize, Rect)> = (first..last).step_by(RUN).map(|first| (first, around((first..last.min(first + RUN)).map(&bounds)))).collect();
        let after = from + made.len();
        self.runs.splice(from..to, made);
        if last != was {
            for (first, _) in &mut self.runs[after..] {
                *first = *first - was + last;
            }
        }
        self.units = units;
    }

    /// The units that may be over `area`, those of each run beside each
    /// other, in order
    pub fn over(&self, area: Rect) -> impl Iterator<Item = usize> + '_ {
        self.runs.iter().enumerate().filter(move |(_, (_, run))| Rect::intersects2(run, &area)).flat_map(|(run, _)| self.of(run))
    }

    fn of(&self, run: usize) -> Range<usize> {
        self.runs[run].0..self.runs.get(run + 1).map_or(self.units, |(first, _)| *first)
    }

    /// What all units are in, if there are any
    pub fn content(&self) -> Option<Rect> {
        let any = self.runs.iter().map(|(_, area)| *area).filter(|area| area.left <= area.right).reduce(join);
        any.or((self.units > 0).then(Rect::default))
    }

    #[cfg(test)]
    pub fn are_of(&self, units: usize, bounds: impl Fn(usize) -> Rect) -> bool {
        let all = (0..self.runs.len()).flat_map(|run| self.of(run));
        self.units == units && all.eq(0..units) && (0..self.runs.len()).all(|run| self.of(run).len() <= RUN && self.runs[run].1 == around(self.of(run).map(&bounds)))
    }
}

fn join(a: Rect, b: Rect) -> Rect {
    Rect::new(a.left.min(b.left), a.top.min(b.top), a.right.max(b.right), a.bottom.max(b.bottom))
}

/// What all of `bounds` that anything can be over are in
fn around(bounds: impl Iterator<Item = Rect>) -> Rect {
    let none = Rect::new(f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    bounds.filter(|at| !(at.left >= at.right || at.top >= at.bottom)).fold(none, |all, at| {
        // An edge that's not a number is past any, as `Rect::intersects2` has it
        let low = |edge: f32| if edge.is_nan() { f32::NEG_INFINITY } else { edge };
        let high = |edge: f32| if edge.is_nan() { f32::INFINITY } else { edge };
        join(all, Rect::new(low(at.left), low(at.top), high(at.right), high(at.bottom)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(runs: &Runs, bounds: &[Rect]) {
        assert!(runs.are_of(bounds.len(), |at| bounds[at]), "not where they are");
        for area in [Rect::from_xywh(100.0, 300.0, 90.0, 50.0), Rect::from_xywh(-50.0, -50.0, 60.0, 60.0), Rect::from_xywh(5000.0, 0.0, 9.0, 9.0), Rect::from_xywh(0.0, 0.0, 1e6, 1e6)] {
            let over = |at: &usize| Rect::intersects2(&bounds[*at], &area);
            assert!(runs.over(area).filter(over).eq((0..bounds.len()).filter(over)), "not all over {area:?}");
        }
    }

    fn grid() -> Vec<Rect> {
        (0..5000).map(|at| Rect::from_xywh((at % 50) as f32 * 20.0, (at / 50) as f32 * 20.0, 15.0, 15.0)).collect()
    }

    /// The same as looking at every one, whichever change, come and go, and
    /// however often
    #[test]
    fn finds_what_is_there() {
        let mut bounds = grid();
        bounds[700] = Rect::new(f32::NAN, 0.0, 5.0, 5.0);
        bounds[900] = Rect::new(3.0, 3.0, 3.0, 9.0);
        let mut runs = Runs::default();
        runs.update(bounds.len(), |at| bounds[at], 0, 0);
        check(&runs, &bounds);
        let mut seed = 7u64;
        let mut below = |most: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % most as u64) as usize
        };
        for _ in 0..600 {
            let start = below(bounds.len() + 1);
            let [gone, come] = [below(3), below(3)].map(|most| below([2, 5, 200][most]));
            let gone = gone.min(bounds.len() - start);
            let come: Vec<Rect> = (0..come).map(|_| Rect::from_xywh(below(1000) as f32, below(2000) as f32, 9.0, 9.0)).collect();
            let end = bounds.len() - start - gone;
            bounds.splice(start..start + gone, come);
            runs.update(bounds.len(), |at| bounds[at], start, end);
            check(&runs, &bounds);
        }
        assert!(runs.runs.len() <= 17 + bounds.len() / RUN * 2, "{} runs of {} units", runs.runs.len(), bounds.len());
        runs.update(0, |at| bounds[at], 0, 0);
        check(&runs, &[]);
        assert_eq!(runs.content(), None);
    }

    /// Every unit was looked at for each edit, and for each tile
    #[test]
    fn looks_at_few() {
        let mut bounds = grid();
        let mut runs = Runs::default();
        runs.update(bounds.len(), |at| bounds[at], 0, 0);
        assert_eq!(runs.content(), Some(Rect::new(0.0, 0.0, 995.0, 1995.0)));
        let near = runs.over(Rect::from_xywh(100.0, 300.0, 90.0, 50.0)).count();
        assert!(near < 300, "{near} looked at for a tile");
        let looked = std::cell::Cell::new(0);
        bounds.insert(1234, Rect::from_xywh(110.0, 310.0, 5.0, 5.0));
        let look = |at: usize| {
            looked.set(looked.get() + 1);
            bounds[at]
        };
        runs.update(bounds.len(), look, 1234, bounds.len() - 1235);
        assert!(looked.get() <= RUN + 1, "{} looked at for one more", looked.get());
        check(&runs, &bounds);
    }
}
