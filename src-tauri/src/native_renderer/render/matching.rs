//! Units matched with those before them: new ones with ones gone that draw
//! the same, see `Painter::rebuild_units`, and which are drawn in another
//! order

use skia_safe::Rect;

use super::super::rt::{IdMap, IdSet};
use super::super::tree::Look;

/// Units before that draw one thing, those of them gone, for new units that
/// draw it to go on as. Going through them all for each new one took a tenth
/// of a second a frame as thousands of the same were dragged
#[derive(Default)]
pub(super) struct Gone {
    /// How many draw it, those not gone too
    pub count: usize,
    units: Vec<One>,
    /// Once there are many, of each by its number, where it is in `units`
    at: Vec<usize>,
    /// The number of the one at each place among all that draw it
    placed: IdMap<usize, usize>,
    /// Where each draws all it does, added up, and its number, in order
    spots: Vec<(f64, usize)>,
    /// Looks compared
    #[cfg(test)]
    compared: std::cell::Cell<usize>,
}

struct One {
    /// Its place among all that draw it
    place: usize,
    slot: usize,
    bounds: Rect,
    number: usize,
}

/// Fewer are gone through
const MANY: usize = 16;

/// Where `look` draws all it does, added up, and how far off that can be of
/// one that's the same (see `Look::same`)
fn spot(look: &Look) -> (f64, f64) {
    let (mut sum, mut size) = (0.0, 0.0);
    for value in look.at.iter().flatten() {
        sum += *value as f64;
        size += value.abs().max(1.0) as f64;
    }
    (sum, size * 1.1e-6)
}

impl Gone {
    /// The next unit that draws it, gone or not
    pub fn add(&mut self, gone: Option<(usize, Rect)>) {
        if let Some((slot, bounds)) = gone {
            self.units.push(One { place: self.count, slot, bounds, number: self.units.len() });
        }
        self.count += 1;
    }

    fn index(&mut self, looks: &IdMap<usize, Look>) {
        self.at = (0..self.units.len()).collect();
        self.placed = self.units.iter().map(|one| (one.place, one.number)).collect();
        self.spots = self.units.iter().filter_map(|one| looks.get(&one.slot).map(|look| (spot(look).0, one.number))).collect();
        self.spots.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    }

    /// The one a unit of `look` goes on as, none `taken`: its slot and
    /// bounds, and none, the first that draws the same where it does, or how
    /// far it's moved, one that draws the same elsewhere, unless `still`
    pub fn take(&mut self, look: &Look, looks: &IdMap<usize, Look>, taken: &IdSet<usize>, still: bool) -> Option<(usize, Rect, Option<((f32, f32), bool)>)> {
        if self.at.is_empty() && self.units.len() > MANY {
            self.index(looks);
        }
        let free = |one: &One| (!taken.contains(&one.slot)).then(|| looks.get(&one.slot)).flatten();
        let same = |index: &usize| {
            free(&self.units[*index]).is_some_and(|old| {
                #[cfg(test)]
                self.compared.set(self.compared.get() + 1);
                old.same(look)
            })
        };
        let (sum, off) = spot(look);
        let first = if self.at.is_empty() || !sum.is_finite() {
            (0..self.units.len()).filter(same).min_by_key(|&index| self.units[index].place)
        } else {
            let near = &self.spots[self.spots.partition_point(|(spot, _)| *spot < sum - off)..];
            let near = near.iter().take_while(|(spot, _)| *spot <= sum + off).map(|(_, number)| self.at[*number]);
            near.filter(|index| *index != usize::MAX).filter(same).min_by_key(|&index| self.units[index].place)
        };
        let (index, by) = match first {
            Some(index) => (index, None),
            None if still => return None,
            None => self.units.iter().enumerate().find_map(|(index, one)| {
                #[cfg(test)]
                self.compared.set(self.compared.get() + 1);
                free(one).and_then(|old| look.moved(old)).map(|by| (index, Some(by)))
            })?,
        };
        let one = self.units.swap_remove(index);
        // Taking one from a list of all that draw it moves its last to where
        // that one was
        self.count -= 1;
        if self.at.is_empty() {
            if let Some(last) = self.units.iter_mut().find(|last| last.place == self.count) {
                last.place = one.place;
            }
        } else {
            self.at[one.number] = usize::MAX;
            if let Some(moved) = self.units.get(index) {
                self.at[moved.number] = index;
            }
            self.placed.remove(&one.place);
            if let Some(last) = self.placed.remove(&self.count) {
                self.units[self.at[last]].place = one.place;
                self.placed.insert(one.place, last);
            }
        }
        Some((one.slot, one.bounds, by))
    }
}

/// Of `new`, the same units as `old` in another order, as few as moved for
/// the rest to be in the order they were: any two drawn the other way around
/// have one of them among them, so nothing else is drawn otherwise
pub(super) fn reordered<K: Copy + Eq + std::hash::Hash>(old: &[K], new: &[K]) -> Vec<usize> {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    if start == old.len() && start == new.len() {
        return Vec::new();
    }
    let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (old, middle) = (&old[start..old.len() - end], &new[start..new.len() - end]);
    let was: crate::native_renderer::fast::HashMap<K, usize> = old.iter().enumerate().map(|(index, key)| (*key, index)).collect();
    // The longest run of them, not beside each other, in the order they were:
    // of each length, the one it ends earliest at, and the one before each
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut before = vec![usize::MAX; middle.len()];
    for (index, key) in middle.iter().enumerate() {
        let Some(&at) = was.get(key) else { continue };
        let length = ends.partition_point(|(end, _)| *end < at);
        if length > 0 {
            before[index] = ends[length - 1].1;
        }
        if length == ends.len() {
            ends.push((at, index));
        } else {
            ends[length] = (at, index);
        }
    }
    let mut stays = vec![false; middle.len()];
    let mut next = ends.last().map_or(usize::MAX, |(_, index)| *index);
    while let Some(stay) = stays.get_mut(next) {
        *stay = true;
        next = before[next];
    }
    (0..middle.len()).filter(|&index| !stays[index]).map(|index| start + index).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(x: f32, y: f32) -> Look {
        Look { what: 1, at: vec![[1.0, 0.0, x, 0.0, 1.0, y]], scales: Vec::new(), clips: 0 }
    }

    /// As picked before there was `Gone`, from a list gone through each time
    fn picked(list: &mut (usize, Vec<(usize, usize)>), look: &Look, looks: &IdMap<usize, Look>, taken: &IdSet<usize>) -> Option<(usize, bool)> {
        let (count, gone) = list;
        let same = gone.iter().enumerate().filter(|(_, (_, old))| !taken.contains(old) && looks[old].same(look)).min_by_key(|(_, (at, _))| *at).map(|(index, _)| (index, false));
        let (index, moved) = same.or_else(|| gone.iter().enumerate().filter(|(_, (_, old))| !taken.contains(old)).find_map(|(index, (_, old))| look.moved(&looks[old]).map(|_| (index, true))))?;
        let (at, slot) = gone.swap_remove(index);
        *count -= 1;
        if let Some(last) = gone.iter_mut().find(|(was, _)| was == count) {
            last.0 = at;
        }
        Some((slot, moved))
    }

    /// `count` that draw the same in a grid, every seventh of them still
    /// there and every fifth twice, and as many new ones, some where they
    /// were, some moved
    fn played(count: usize) -> usize {
        let place = |index: usize| (index % 5 * 40 + 1000) as f32 / 3.0 + (index / 5 % 50) as f32 * 700.0;
        let (mut gone, mut list, mut looks, mut taken) = (Gone::default(), (0, Vec::new()), IdMap::default(), IdSet::default());
        for index in 0..count {
            let at = if index % 5 == 1 { index - 1 } else { index };
            looks.insert(index, look(place(at), (at / 250) as f32 * 90.7));
            let went = index % 7 != 0;
            gone.add(went.then(|| (index, Rect::from_xywh(index as f32, 0.0, 1.0, 1.0))));
            if went {
                list.1.push((list.0, index));
            }
            list.0 += 1;
        }
        // Taken otherwise, still in the list
        for index in (3..count).step_by(11) {
            taken.insert(index);
        }
        for index in 0..count {
            let at = index * 17 % count;
            let new = match index % 4 {
                0 => look(place(at) * (1.0 + 3e-7), (at / 250) as f32 * 90.7),
                1 => look(f32::NAN, 0.0),
                _ => look(place(at) + 13.0, (at / 250) as f32 * 90.7 + 5.0),
            };
            let was = picked(&mut list, &new, &looks, &taken);
            let now = gone.take(&new, &looks, &taken, false);
            assert_eq!(now.map(|(slot, _, by)| (slot, by.is_some())), was, "of the {index}th");
            if let Some((slot, bounds, _)) = now {
                assert_eq!(bounds.left, slot as f32);
                taken.insert(slot);
            }
        }
        gone.compared.get()
    }

    #[test]
    fn units_go_on_as_the_same_ones() {
        for count in [3, 15, 40, 700] {
            played(count);
        }
    }

    #[test]
    fn only_what_moved_is_drawn_in_another_order() {
        let old: Vec<u32> = (0..100).collect();
        assert!(reordered(&old, &old).is_empty());
        // One brought forward past fifty others, and back
        let mut new = old.clone();
        let one = new.remove(20);
        new.insert(70, one);
        assert_eq!(reordered(&old, &new), [70]);
        assert_eq!(reordered(&new, &old), [20]);
        let turned: Vec<u32> = (0..100).rev().collect();
        assert_eq!(reordered(&old, &turned).len(), 99);
        // Any two the other way around have one that moved
        let mut seed = 7usize;
        let mut mixed = old.clone();
        for index in 0..100 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            if index % 9 == 0 {
                mixed.swap(index, (seed >> 33) % 100);
            }
        }
        let moved = reordered(&old, &mixed);
        for a in 0..100 {
            for b in a + 1..100 {
                assert!(mixed[a] < mixed[b] || moved.contains(&a) || moved.contains(&b), "{a} and {b}");
            }
        }
        assert!(moved.len() < 40, "{} moved", moved.len());
    }

    /// Dragging thousands of the same took a tenth of a second a frame, each
    /// compared with every other
    #[test]
    fn thousands_of_the_same_arent_all_compared() {
        let compare = |count: usize| {
            let (mut gone, mut looks, mut taken) = (Gone::default(), IdMap::default(), IdSet::default());
            for index in 0..count {
                looks.insert(index, look(index as f32 * 20.0, 0.0));
                gone.add(Some((index, Rect::default())));
            }
            for index in 0..count {
                let (slot, ..) = gone.take(&look(index as f32 * 20.0 + 3.0, 0.0), &looks, &taken, false).unwrap();
                taken.insert(slot);
            }
            gone.compared.get()
        };
        let compared = compare(3000);
        assert!(compared <= 3 * 3000, "{compared} compared for 3000 moved");
    }
}
