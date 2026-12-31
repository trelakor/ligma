//! Many things coming at once: hundreds of photos pasted and swapped as the
//! view moves, big edits undone over and over, text whose font comes late, and
//! pages of a file switched between before they've loaded

use std::cell::RefCell;
use crate::native_renderer::fast::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::super::present::{SHOWN, WHOLE_BY};
use super::super::super::rt::Value;
use super::super::{SLICE_IN_TEST, VELLO_PACE};
use super::editing::{boxed, path_of, set_geometry};
use super::memory::gpu_used;
use super::page::{record, Fields, Page};
use super::shuffled::Random;
use super::stage::{Fixture, Look, Stage, DECODED, DRAWN_FROM, PACE};
use super::{check, data, fail, Allow, Set};

/// As `edits::REDRAWN`
const REDRAWN: Allow = Allow { most: 16, some: 1000, line: 2 };
/// In squares, photos this small being drawn from copies as big as what was
/// seen of them needed
pub(super) const SQUARES: Allow = Allow { most: 24, some: 100_000, line: 100 };
/// Units a card is wide and high, and from one to the next
const CARD: f32 = 40.0;
pub(super) const APART: f32 = 48.0;
pub(super) const ACROSS: usize = 20;
pub(super) const RED: [f32; 3] = [0.9, 0.1, 0.1];
pub(super) const GREEN: [f32; 3] = [0.1, 0.8, 0.1];
pub(super) const BLUE: [f32; 3] = [0.1, 0.1, 0.9];
pub(super) const GRAY: [f32; 3] = [0.6, 0.6, 0.6];

/// Cards of one color, each with a photo of its own on it
pub(super) struct Cards {
    pub fixture: Arc<Fixture>,
    hashes: Vec<Vec<u8>>,
    pub page: Page,
    /// A node with a photo in it, and a paint of one color
    layer: u32,
    pub solid: u32,
    pub photos: Vec<u32>,
    /// A path of the card's outline, and of the photo's within it
    pub outlines: [u32; 2],
    /// Whether photos are as big as where they're shown, not cropped by it
    pub whole: bool,
}

impl Cards {
    pub(super) fn new() -> Cards {
        let fixture = Fixture::open(&data().join("scenes/images.zip"));
        let hashes: Vec<Vec<u8>> = fixture.hashes().filter(|hash| hash.len() == 40).map(|hash| (0..20).map(|at| u8::from_str_radix(&hash[at * 2..at * 2 + 2], 16).unwrap()).collect()).collect();
        let mut page = Page::read(&fixture.frames[0]);
        let photos = page.painted("IMAGE");
        let first = |node: &Fields| Some(node.get("geometry")?.get("paintIndices")?.items().first()?.num()? as u32);
        let layer = page.within(page.root).into_iter().find(|id| page.node(*id).place().is_some() && first(&page.node(*id)).is_some_and(|paint| photos.contains(&paint))).expect("a photo");
        let path = path_of(&page.node(layer));
        let outlines = [CARD, CARD - 16.0].map(|size| {
            page.path(path, |path| {
                path.keep(|name| name != "metadata");
                path.set("commands", boxed(size, size));
            })
        });
        let solid = *page.solid().iter().min().expect("a color");
        Cards { fixture, hashes, page, layer, solid, photos, outlines, whole: false }
    }

    fn fill(&mut self, outline: usize, paint: u32, at: f32) -> u32 {
        let mut node = self.page.node(self.layer);
        set_geometry(&mut node, "pathIndex", Value::Uint(self.outlines[outline]));
        set_geometry(&mut node, "paintIndices", Value::Array(vec![Value::Uint(paint)]));
        node.put((at, at));
        if self.whole {
            node.set("paintSize", record([("x", CARD - at * 2.0), ("y", CARD - at * 2.0)]));
        }
        self.page.put(node)
    }

    /// Photo `number`, like no other
    fn photo(&mut self, number: usize) -> u32 {
        let like = self.photos[number % self.photos.len()];
        self.page.renamed(like, &self.hashes, number as u32 + 1)
    }

    /// `count` cards in a group, the first in row `row`, with photos numbered
    /// from `number`
    pub(super) fn group(&mut self, count: usize, row: usize, color: [f32; 3], number: usize) -> u32 {
        let cards = self.cards(count, row, color, number, ACROSS).into_iter().map(Value::Uint).collect();
        self.page.add("GROUP", vec![("childIndices", Value::Array(cards))])
    }

    /// As many cards on their own, so many `across`
    pub(super) fn cards(&mut self, count: usize, row: usize, color: [f32; 3], number: usize, across: usize) -> Vec<u32> {
        let paint = self.page.paint(self.solid, color);
        (0..count)
            .map(|index| {
                let photo = self.photo(number + index);
                let fills = [self.fill(0, paint, 0.0), self.fill(1, photo, 8.0)];
                let within = self.page.add("GROUP", vec![("childIndices", Value::Array(fills.map(Value::Uint).into()))]);
                let (x, y) = ((index % across) as f32 * APART, (row + index / across) as f32 * APART);
                let mut at = Fields::default();
                at.put((x, y));
                self.page.add("STATIC_TRANSFORM_BINDING", vec![("childIndex", Value::Uint(within)), ("transform", at.get("transform").unwrap().clone())])
            })
            .collect()
    }

    /// The page with these groups on it
    pub(super) fn show(&mut self, groups: &[u32]) {
        self.page.root = self.page.add("GROUP", vec![("childIndices", Value::Array(groups.iter().map(|&id| Value::Uint(id)).collect()))]);
    }
}

/// The number of the photo with this key, 0 for none of `Cards::photo`
fn number(key: &str) -> usize {
    key.get(32..40).and_then(|number| u32::from_str_radix(number, 16).ok()).map_or(0, |number| number.swap_bytes() as usize)
}

fn bytes([r, g, b]: [f32; 3]) -> [u8; 3] {
    [r, g, b].map(|part| (part * 255.0).round() as u8)
}

fn is(color: [u8; 4], of: [f32; 3]) -> bool {
    bytes(of).iter().zip(color).all(|(a, b)| a.abs_diff(b) < 40)
}

/// Where the edge of card `index`, the first in row `row`, is in the window
fn edge(index: usize, row: usize, look: &super::super::View, size: (u32, u32)) -> Option<(u32, u32)> {
    let scale = size.0 as f64 / look.w;
    let (x, y) = ((index % ACROSS) as f64 * APART as f64 + 4.0, (row + index / ACROSS) as f64 * APART as f64 + 4.0);
    let (x, y) = ((x - look.x) * scale, (y - look.y) * scale);
    (x > 2.0 && y > 2.0 && x < size.0 as f64 - 2.0 && y < size.1 as f64 - 2.0).then_some((x as u32, y as u32))
}

/// 200 photos pasted, then swapped for others on cards of another color, as the
/// view pans: no card shown goes again, all those shown are swapped at once,
/// and where it ends is as if opened like that. Those new to the view come as
/// swapped before the rest, as there's nothing else of them to show, till all
/// the view's drawn like that
#[test]
fn photos_pasted_and_swapped_while_panning() {
    let test = "bursts::photos_pasted_and_swapped_while_panning";
    const PASTED: usize = 200;
    super::close();
    let mut cards = Cards::new();
    let there = cards.group(60, 0, GRAY, 0);
    cards.show(&[there]);
    let look = Look::new(-20.0, -20.0, 1.0, (1000, 700));
    let mut stage = Stage::open(&cards.fixture, true, None);
    let at = |step: usize| look.moved(step as f64 * 2.0, step as f64);
    let first = cards.page.whole();
    let pasted = cards.group(PASTED, 3, GREEN, 1000);
    let root = cards.page.root;
    let paste = cards.page.edit(&[root], |page, _, node| node.set_children(&[node.children(), vec![page.id(pasted)]].concat()));
    // As their colors change with them
    let blue = cards.page.paint(cards.solid, BLUE);
    let photos: Vec<u32> = (0..PASTED).map(|index| cards.photo(2000 + index)).collect();
    let fills: Vec<u32> = cards.page.within(pasted).into_iter().filter(|id| cards.page.node(*id).op() == "FILL").collect();
    let mut next = photos.into_iter();
    let outline = cards.outlines[0];
    let swap = cards.page.edit(&fills, |_, _, node| node.set_paint(if path_of(node) == outline { blue } else { next.next().unwrap() }));
    let slow = [23, 26, 29, 32, 36, 40].map(|step| (format!("drawn slowly, swapped at {step}"), 0, 25, step));
    let rounds = [("as fast as they come".to_string(), 0, 0, 55), ("slowly".to_string(), 10, 0, 55)].into_iter().chain(slow);
    for (name, pace, drawing, swapped_at) in rounds {
        let name = &name[..];
        let _slower = (Set::to(&PACE, pace), Set::to(&VELLO_PACE, drawing));
        stage.forget();
        stage.tab(name).send(&first, |header| look.put(header));
        stage.still();
        let sent = RefCell::new((0, 0));
        let act = |stage: &mut Stage| {
            for step in 1..=90 {
                stage.look(at(step));
                match step {
                    20 => {
                        stage.send(&paste, |header| at(step).put(header));
                        sent.borrow_mut().0 = stage.sent();
                    }
                    _ if step == swapped_at => {
                        stage.send(&swap, |header| at(step).put(header));
                        sent.borrow_mut().1 = stage.sent();
                    }
                    _ => {}
                }
                std::thread::sleep(Duration::from_millis(8));
            }
        };
        let (mut frames, mut late, mut half, mut had, mut wrong) = (0, 0, 0, vec![0; PASTED], Vec::new());
        // Frames with both, by which of those at that frame of Figma's it was
        let (mut nth, mut both, mut behind): (HashMap<u64, usize>, Vec<(u64, usize)>, Vec<(u64, usize)>) = Default::default();
        WHOLE_BY.lock().unwrap().replace(Vec::new());
        stage.watch(act, |shown| {
            let Some((seq, view, picture)) = shown else { fail(test, &[], &format!("{name}: the window showed nothing")) };
            frames += 1;
            let (paste, swap) = *sent.borrow();
            // 0 for none of the card there, 1 as pasted, 2 as swapped
            let cards: Vec<(usize, usize)> = (0..PASTED)
                .filter_map(|index| edge(index, 3, &view, (picture.width, picture.height)).map(|(x, y)| (index, picture.at(x, y))))
                .map(|(index, color)| (index, if is(color, GREEN) { 1 } else { 2 * usize::from(is(color, BLUE)) }))
                .collect();
            let of = |kind| cards.iter().filter(|(_, is)| *is == kind).count();
            let (green, blue) = (of(1), of(2));
            // The paste comes in as it's drawn, where nothing was. What's
            // been shown stays, and what's swapped is, all at once
            half += usize::from(green > 0 && green < cards.len());
            let back = cards.iter().filter(|(index, is)| *is < had[*index]).count();
            let changed = cards.iter().filter(|(index, is)| *is == 2 && had[*index] == 1).count();
            cards.iter().for_each(|&(index, is)| had[index] = is);
            let at = *nth.entry(seq).and_modify(|nth| *nth += 1).or_default();
            if green > 0 && blue > 0 {
                both.push((seq, at));
            }
            if seq >= swap && swap > 0 && (green > 0 || blue == 0) {
                behind.push((seq, at));
            }
            if back > 0 || green > 0 && changed > 0 {
                wrong.push(format!("frame {seq} had {green} pasted and {blue} swapped of {}, {changed} of them shown as pasted before, {back} as they were before", cards.len()));
                if wrong.len() == 1 {
                    super::left(&format!("{test} {name}"), &[("shown", &picture)], &wrong[0]);
                }
            }
            late += usize::from(seq >= paste && green + blue == 0 || seq >= swap && blue == 0);
            false
        });
        let mut whole: HashMap<u64, Vec<(u64, usize)>> = HashMap::default();
        WHOLE_BY.lock().unwrap().take().unwrap_or_default().into_iter().for_each(|(seq, by, tiles)| whole.entry(seq).or_default().push((by, tiles)));
        let of = |(seq, at): &(u64, usize)| whole.get(seq).and_then(|by| by.get(*at)).copied();
        // Whatever photos come meanwhile, which the others waited for
        let tiles: Vec<usize> = behind.iter().filter_map(of).map(|(_, tiles)| tiles).collect();
        let waited = tiles.iter().max().zip(tiles.iter().min()).map_or(0, |(last, first)| last - first);
        let swapped = sent.borrow().1;
        let past: Vec<u64> = both.iter().filter(|one| of(one).is_some_and(|(by, _)| by >= swapped)).map(|(seq, _)| *seq).collect();
        println!("{test} {name}: {frames} frames, {late} of them behind the edits, {half} with part of the paste, {} with what's new to the view swapped before the rest, all swapped after {waited} tiles", both.len());
        if waited > 8 {
            wrong.push(format!("all of it was swapped only {waited} tiles after the first frame that should have been"));
        }
        if !past.is_empty() {
            wrong.push(format!("frames {past:?} had only what's new to the view swapped, though all of it was drawn like that"));
        }
        let shown = stage.still();
        let last = at(90);
        stage.tab(&format!("{name} opened")).send(&cards.page.clone().whole(), |header| last.put(header));
        check(test, &shown.coarse(), "opened like that", &stage.still().coarse(), &SQUARES);
        assert!(wrong.is_empty(), "{test} {name}:\n{}", wrong.join("\n"));
    }
}

/// Photos that come one after another, as a file opens and is zoomed into: one
/// the window showed never goes again as others by it come, nor as something
/// else is edited meanwhile, and each shows as it's drawn, not once all have
#[test]
fn photos_shown_stay_as_others_come() {
    let test = "bursts::photos_shown_stay_as_others_come";
    const COUNT: usize = 240;
    super::close();
    let mut cards = Cards::new();
    // Each row drawn apart, where what a photo shows in is drawn again alone
    // while all of the view is
    let rows: Vec<u32> = (0..COUNT / ACROSS).map(|row| cards.group(ACROSS, row, GREEN, row * ACROSS)).collect();
    cards.show(&rows);
    let apart = cards.page.clone().whole();
    let all = cards.group(COUNT, 0, GREEN, 0);
    cards.show(&[all]);
    let first = cards.page.whole();
    let blue = cards.page.paint(cards.solid, BLUE);
    let outline = cards.outlines[0];
    let edited: Vec<u32> = cards.page.within(all).into_iter().filter(|id| cards.page.node(*id).op() == "FILL" && path_of(&cards.page.node(*id)) == outline).skip(45).take(1).collect();
    let edit = cards.page.edit(&edited, |_, _, node| node.set_paint(blue));
    let mut stage = Stage::open(&cards.fixture, true, None);
    let mut wrong = Vec::new();
    let near = Look::new(20.3, 10.6, 1.0, (900, 520));
    for (name, from, drawing, edits, rows) in [
        ("zoomed into", 0.5, 0, false, false),
        ("zoomed into, drawn slowly", 0.5, 25, false, false),
        ("zoomed out of, drawn slowly", 1.6, 25, false, false),
        ("panned, drawn slowly", 1.0, 25, false, false),
        ("edited, drawn slowly", 0.5, 25, true, false),
        ("rows left alone", 1.0, 0, false, true),
        ("rows left alone, drawn slowly", 1.0, 25, false, true),
        ("rows zoomed into, drawn slowly", 0.5, 25, false, true),
    ] {
        let first = if rows { &apart } else { &first };
        let slower = (Set::to(&PACE, 12), Set::to(&VELLO_PACE, drawing));
        stage.forget();
        stage.tab(name);
        let act = |stage: &mut Stage| {
            let before = if from == 1.0 { near.moved(37.0, 23.0) } else { near.zoomed(from) };
            stage.send(first, |header| before.put(header));
            std::thread::sleep(Duration::from_millis(500));
            if from == 1.0 {
                (1..=37).for_each(|step| {
                    stage.look(near.moved(37.0 - step as f64, 23.0 * (1.0 - step as f64 / 37.0)));
                    std::thread::sleep(Duration::from_millis(5));
                });
            }
            stage.look(near);
            std::thread::sleep(Duration::from_millis(300));
            if edits {
                stage.send(&edit, |header| near.put(header));
            }
        };
        let (mut frames, mut shown_with, mut had, mut back, mut last) = (0, HashSet::default(), HashSet::default(), Vec::new(), None);
        stage.watch(act, |shown| {
            let Some((seq, view, picture)) = shown else { return false };
            frames += 1;
            let scale = picture.width as f64 / view.w;
            // Those all in the view, and whether its photo's there: none of
            // the card's color where that is
            let there: Vec<(usize, bool)> = (0..COUNT)
                .filter_map(|index| {
                    let (x, y) = ((index % ACROSS) as f64 * APART as f64, (index / ACROSS) as f64 * APART as f64);
                    let at = |by: f64, down: f64| (((x + by - view.x) * scale), ((y + down - view.y) * scale));
                    let inside = |(x, y): (f64, f64)| x >= 1.0 && y >= 1.0 && x < picture.width as f64 - 1.0 && y < picture.height as f64 - 1.0;
                    let looked = [(14.0, 14.0), (20.0, 20.0), (26.0, 26.0), (14.0, 26.0), (26.0, 14.0)].map(|(by, down)| at(by, down));
                    let seen = |(x, y): (f64, f64)| picture.at(x as u32, y as u32);
                    // Nor where not all of the card's drawn yet
                    let corners = [(4.0, 4.0), (36.0, 4.0), (4.0, 36.0), (36.0, 36.0)].map(|(by, down)| at(by, down));
                    let drawn = corners.iter().all(|at| inside(*at) && [GREEN, BLUE].iter().any(|color| is(seen(*at), *color)));
                    drawn.then(|| (index, !looked.iter().all(|at| is(seen(*at), GREEN))))
                })
                .collect();
            let gone: Vec<usize> = there.iter().filter(|(index, photo)| !photo && had.contains(index)).map(|(index, _)| *index).collect();
            there.iter().filter(|(_, photo)| *photo).for_each(|(index, _)| {
                had.insert(*index);
            });
            shown_with.insert(there.iter().filter(|(_, photo)| *photo).count());
            if !gone.is_empty() {
                back.push(gone.len());
                super::super::trace(|| format!("photos {gone:?} went in frame {frames}, of change {seq}"));
                if back.len() == 1 {
                    super::left(&format!("{test} {name}"), &[("shown", &picture), ("before", last.as_ref().unwrap_or(&picture))], &format!("photos {gone:?} went in frame {frames}, of change {seq}"));
                }
                // Told once for each time it goes
                gone.iter().for_each(|index| {
                    had.remove(index);
                });
            }
            last = Some(picture);
            false
        });
        println!("{test} {name}: {frames} frames, with {} numbers of photos, up to {}, {} photos went again in {} of them", shown_with.len(), shown_with.iter().max().unwrap(), back.iter().sum::<usize>(), back.len());
        if !back.is_empty() {
            wrong.push(format!("{name}: {} photos shown went again, in {} frames", back.iter().sum::<usize>(), back.len()));
        }
        // A few come between two frames where drawing takes long, and most
        // where the processor draws, which may show no more than a few frames
        if shown_with.len() < if super::software() { if frames < 6 { 1 } else { 2 } } else { 8 } {
            wrong.push(format!("{name}: they came all at once, as {shown_with:?}"));
        }
        let shown = stage.still();
        drop(slower);
        let page = if edits { cards.page.clone().whole() } else { first.clone() };
        stage.tab(&format!("{name} opened")).send(&page, |header| near.put(header));
        check(test, &shown.coarse(), "opened like that", &stage.still().coarse(), &SQUARES);
    }
    assert!(wrong.is_empty(), "{test}:\n{}", wrong.join("\n"));
}

/// How long the window stands still as that's done: timings, for `--quiet`
#[test]
#[ignore]
fn photos_pasted_and_swapped_waits() {
    super::close();
    let mut cards = Cards::new();
    let there = cards.group(60, 0, GRAY, 0);
    cards.show(&[there]);
    let look = Look::new(-20.0, -20.0, 1.0, (1600, 1000));
    let first = cards.page.whole();
    let pasted = cards.group(200, 3, GREEN, 1000);
    let root = cards.page.root;
    let paste = cards.page.edit(&[root], |page, _, node| node.set_children(&[node.children(), vec![page.id(pasted)]].concat()));
    let photos: Vec<u32> = (0..200).map(|index| cards.photo(2000 + index)).collect();
    let outline = cards.outlines[1];
    let fills: Vec<u32> = cards.page.within(pasted).into_iter().filter(|id| cards.page.node(*id).op() == "FILL" && path_of(&cards.page.node(*id)) == outline).collect();
    let mut next = photos.into_iter();
    let swap = cards.page.edit(&fills, |_, _, node| node.set_paint(next.next().unwrap()));
    let mut stage = Stage::open(&cards.fixture, true, None);
    for round in 0..4 {
        stage.forget();
        stage.tab(&format!("{round}")).send(&first, |header| look.put(header));
        stage.still();
        SHOWN.lock().unwrap().replace(Vec::new());
        let began = Instant::now();
        let mut edits = Vec::new();
        for step in 0..500 {
            // There and back
            let by = 250 - (step as i32 - 250).abs();
            let look = look.moved(by as f64 * 2.0, by as f64);
            match step {
                60 | 260 => {
                    edits.push(Instant::now());
                    stage.send(if step == 60 { &paste } else { &swap }, |header| look.put(header));
                }
                _ => stage.look(look),
            }
            std::thread::sleep((began + Duration::from_millis(5) * (step + 1)).saturating_duration_since(Instant::now()));
        }
        let shown = SHOWN.lock().unwrap().take().unwrap();
        let mut gaps: Vec<(f64, f64)> = shown.windows(2).map(|two| ((two[1].0 - two[0].0).as_secs_f64() * 1000.0, (two[1].0 - began).as_secs_f64() * 1000.0)).collect();
        gaps.sort_by(|a, b| b.0.total_cmp(&a.0));
        let of = |at: f64| gaps[(gaps.len() as f64 * at) as usize].0;
        println!("round {round}: {} frames, half {:.1} ms apart, 1 in 100 {:.1}, the longest {:?}, edits at {:?}", shown.len(), of(0.5), of(0.01), gaps.iter().take(4).map(|(took, at)| format!("{took:.0} at {at:.0}")).collect::<Vec<_>>(), edits.iter().map(|at| (*at - began).as_millis()).collect::<Vec<_>>());
    }
}

/// A big edit undone and redone over and over looks right each time, and
/// takes no more memory after 20 times than after a few
#[test]
fn big_edits_undone_over_and_over() {
    let test = "bursts::big_edits_undone_over_and_over";
    super::close();
    let mut cards = Cards::new();
    let all = cards.group(1000, 0, GREEN, 0);
    cards.show(&[all]);
    let look = Look::new(-10.0, -10.0, 0.4, (420, 1000));
    let mut stage = Stage::open(&cards.fixture, true, None);
    stage.tab("edited").send(&cards.page.whole(), |header| look.put(header));
    let before = stage.still().coarse();
    let was = cards.page.clone();
    // All moved, half in another color and with another photo, and one in
    // ten gone
    let blue = cards.page.paint(cards.solid, BLUE);
    let photos: Vec<u32> = (0..1000).map(|index| cards.photo(3000 + index)).collect();
    let outline = cards.outlines[0];
    let ids: Vec<u32> = cards.page.within(all).into_iter().filter(|id| ["FILL", "STATIC_TRANSFORM_BINDING"].contains(&cards.page.node(*id).op())).chain([all]).collect();
    let mut index = 0;
    let edit = cards.page.edit(&ids, |_, _, node| match node.op() {
        "GROUP" => {
            let left: Vec<u32> = node.children().into_iter().enumerate().filter(|(at, _)| at % 10 != 3).map(|(_, id)| id).collect();
            node.set_children(&left);
        }
        "FILL" => {
            index += 1;
            if index % 4 < 2 {
                node.set_paint(if path_of(node) == outline { blue } else { photos[index / 2 % photos.len()] });
            }
        }
        _ => {
            let (x, y) = node.place().unwrap();
            node.put((x + 6.0, y + 3.0));
        }
    });
    let now = cards.page.clone();
    stage.send(&edit, |header| look.put(header));
    let after = stage.still().coarse();
    let mut opened = |page: &Page, name: &str| {
        stage.tab(name).send(&page.clone().whole(), |header| look.put(header));
        stage.still().coarse()
    };
    let (fresh_was, fresh_now) = (opened(&was, "before"), opened(&now, "after"));
    check(test, &before, "opened before", &fresh_was, &SQUARES);
    check(test, &after, "opened after", &fresh_now, &SQUARES);
    let mut page = cards.page;
    stage.tab("over and over").send(&page.whole(), |header| look.put(header));
    stage.still();
    let mut held: Vec<Vec<(&str, usize)>> = Vec::new();
    let grown_by = |held: &[Vec<(&str, usize)>]| -> Vec<String> {
        let after = held.len();
        held[after - 15]
            .iter()
            .filter_map(|(name, early)| {
                let of = |round: usize| held[round].iter().find(|(other, _)| other == name).map_or(0, |(_, count)| *count);
                let late = (after - 3..after).map(of).min().unwrap();
                // Photos out of view are let go in some rounds and not in
                // others, several in a row, so counts are held to the most
                // there had been of each
                let from = if name.starts_with("KB") { after - 16 } else { 0 };
                let early = (from..after - 12).map(of).max().unwrap().max(*early);
                // One of a photo at most, noted as it's had bigger again
                let photos = held[after - 1].iter().find(|(other, _)| *other == "images").map_or(0, |(_, count)| *count);
                if *name == "images' floors" && late <= photos {
                    return None;
                }
                (late > early + early / 20 + if name.starts_with("KB") { 4096 } else { 8 }).then(|| format!("{name}: {early} after {}, {late} after {after}", after - 12))
            })
            .collect()
    };
    // Photos let go of at rest are drawn anew and at more sizes, which on a
    // slow processor may come after the first rounds. What does pile up is
    // more again 12 rounds on, and 12 after that
    for round in 1..=44 {
        if [21, 33].contains(&round) && grown_by(&held).is_empty() {
            break;
        }
        // Quickly at times, as with the keys held down
        let quick = round % 3 == 0;
        for (to, expected, what) in [(&was, &fresh_was, "undone"), (&now, &fresh_now, "redone")] {
            let sent = page.back_to(to).unwrap();
            stage.send(&sent, |header| look.put(header));
            if quick {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            check(test, &stage.now().coarse(), &format!("{what} {round}"), expected, &SQUARES);
        }
        assert_eq!(stage.refused(), 0, "{test}: round {round} wasn't taken in");
        check(test, &stage.still().coarse(), &format!("redone {round}, left alone"), &fresh_now, &SQUARES);
        let mut sizes = stage.sizes();
        sizes.push(("KB of the GPU", gpu_used() as usize >> 10));
        held.push(sizes);
    }
    let grown = grown_by(&held);
    for (name, _) in &held[held.len() - 1] {
        let each: Vec<usize> = held.iter().map(|round| round.iter().find(|(other, _)| other == name).map_or(0, |(_, count)| *count)).collect();
        if each.iter().any(|count| *count != each[0]) {
            println!("  {name:20} {each:?}");
        }
    }
    assert!(grown.is_empty(), "{test}: {}", grown.join("\n"));
}

/// Text Figma sends without its glyphs till its font's there, which changes to
/// other fonts' before it's drawn, ends as if opened like that
#[test]
fn text_whose_font_comes_late() {
    let test = "bursts::text_whose_font_comes_late";
    super::close();
    let mut off = Vec::new();
    for (scene, seed) in [("text", 1), ("writing", 2)] {
        let fixture = Fixture::open(&data().join(format!("scenes/{scene}.zip")));
        let mut random = Random::seeded(seed);
        let look = Look::new(0.0, 0.0, 1.0, (820, 720));
        let mut stage = Stage::open(&fixture, true, None);
        let page = Page::read(&fixture.frames[0]);
        let texts: Vec<u32> = page.within(page.root).into_iter().filter(|id| page.node(*id).get("geometry").is_some_and(|geometry| geometry.get("glyphBatch").is_some())).collect();
        assert!(texts.len() > 1, "{test}: no text in {scene}");
        let geometry: Vec<Value> = texts.iter().map(|id| page.node(*id).get("geometry").unwrap().clone()).collect();
        for time in 0..6 {
            let mut page = page.clone();
            stage.tab(&format!("typed {time}")).send(&page.whole(), |header| look.put(header));
            // While it's still loading at times
            if time % 2 == 0 {
                stage.still();
            }
            let slice = Set::to(&SLICE_IN_TEST[0], [1, 3, usize::MAX][random.below(3)]);
            let changed: Vec<u32> = (0..1 + random.below(texts.len())).map(|_| texts[random.below(texts.len())]).collect::<HashSet<u32>>().into_iter().collect();
            let nothing = page.path(path_of(&page.node(texts[0])), |path| {
                path.keep(|name| name != "metadata");
                path.set("commands", Value::Bytes(vec![0]));
            });
            // Nothing of it, then another's outlines a few times
            for step in 0..2 + random.below(4) {
                let sent = page.edit(&changed, |_, _, node| match step {
                    0 => set_geometry(node, "pathIndex", Value::Uint(nothing)),
                    _ => {
                        let Value::Record(mut geometry) = geometry[random.below(geometry.len())].clone() else { return };
                        // In its own color
                        let own = node.get("geometry").unwrap().get("paintIndices").unwrap().clone();
                        geometry.iter_mut().filter(|(name, _)| &**name == "paintIndices").for_each(|(_, paints)| *paints = own.clone());
                        node.set("geometry", Value::Record(geometry));
                    }
                });
                stage.send(&sent, |header| look.put(header));
                std::thread::sleep(Duration::from_millis([0, 0, 5, 20][random.below(4)]));
            }
            let shown = [("at once", stage.now()), ("still", stage.still())];
            drop(slice);
            assert_eq!(stage.refused(), 0, "{test}: {scene} {time} wasn't taken in");
            stage.tab(&format!("opened {time}")).send(&page.whole(), |header| look.put(header));
            let fresh = stage.still();
            for (when, shown) in shown {
                let apart = shown.apart(&fresh, super::picture::LINE.min(REDRAWN.most));
                println!("{test}: {scene} {time} {when}, {} changed: {apart}", changed.len());
                if !apart.within(&super::near(scene)) {
                    let seen = super::left(&format!("{test} {scene} {time} {when}"), &[("shown", &shown), ("opened like that", &fresh), ("differences", &shown.differences(&fresh))], &apart.to_string());
                    off.push(format!("{scene} {time} {when}: {apart}, see {}", seen.display()));
                }
            }
        }
    }
    assert!(off.is_empty(), "{}", off.join("\n"));
}

/// Pages of a file switched between as the first still loads: nothing of one
/// is drawn on the other, and once it's left, its photos aren't had before
/// those of the one shown
#[test]
fn pages_switched_as_they_load() {
    let test = "bursts::pages_switched_as_they_load";
    const COUNT: usize = 200;
    super::close();
    let mut cards = Cards::new();
    let (red, blue) = (cards.group(COUNT, 0, RED, 0), cards.group(COUNT, 0, BLUE, 1000));
    let library = cards.page.clone();
    let look = Look::new(-10.0, -10.0, 1.0, (1000, 520));
    let mut stage = Stage::open(&cards.fixture, true, None);
    let mut wrong = Vec::new();
    for (name, whole, slow) in [("sent whole", true, 0), ("sent as an edit", false, 0), ("sent as an edit, drawn slowly", false, 1600)] {
        stage.forget();
        cards.page = library.clone();
        cards.show(&[red]);
        let mut page = cards.page.clone();
        let first = page.whole();
        let mut frames = vec![(first, RED)];
        for (group, color) in [(blue, BLUE), (red, RED), (blue, BLUE)] {
            let copy = page.pasted(&library, group).unwrap();
            let root = page.root;
            let edit = page.edit(&[root], |_, _, node| node.set_children(&[copy]));
            frames.push((if whole { page.whole() } else { edit }, color));
        }
        let sent = RefCell::new(Vec::new());
        let slower = (Set::to(&PACE, 12), Set::to(&VELLO_PACE, slow));
        DECODED.lock().unwrap().replace(Vec::new());
        stage.tab(name);
        let had = RefCell::new(0);
        let act = |stage: &mut Stage| {
            for (frame, color) in &frames {
                stage.send(frame, |header| look.put(header));
                sent.borrow_mut().push((stage.sent(), *color));
                std::thread::sleep(Duration::from_millis(180));
            }
            *had.borrow_mut() = DECODED.lock().unwrap().as_ref().unwrap().len();
        };
        let (mut looked, mut there) = (0, 0);
        stage.watch(act, |shown| {
            let Some((seq, view, picture)) = shown else { return false };
            let seq = seq.max(DRAWN_FROM.load(Ordering::Relaxed));
            let Some(&(of, color)) = sent.borrow().iter().rev().find(|(first, _)| *first <= seq) else { return false };
            looked += 1;
            let other = if color == RED { BLUE } else { RED };
            let edges: Vec<[u8; 4]> = (0..COUNT).filter_map(|index| edge(index, 0, &view, (picture.width, picture.height))).map(|(x, y)| picture.at(x, y)).collect();
            let (own, others) = (edges.iter().filter(|edge| is(**edge, color)).count(), edges.iter().filter(|edge| is(**edge, other)).count());
            // The page before may show a frame more, whole, till this one's
            // drawn, or as much of it as there was where that takes long,
            // and not once it has been
            let still = own == 0 && (others == edges.len() || slow > 0) && there < of;
            if own == edges.len() {
                there = of;
            }
            // Drawn slower than a view waits for what's new to it, what there
            // is of the page shows, till all of it has
            let part = (super::software() || slow > 0) && others == 0 && there < of;
            if !still && others > 0 || own > 0 && own < edges.len() && !part {
                wrong.push(format!("{name}: frame {seq} had {own} of its own page's cards and {others} of the other's, of {}", edges.len()));
                super::left(&format!("{test} {name}"), &[("shown", &picture)], wrong.last().unwrap());
            }
            false
        });
        let shown = stage.still();
        drop(slower);
        let decoded: Vec<usize> = DECODED.lock().unwrap().take().unwrap().into_iter().map(|(key, ..)| number(&key)).collect();
        // Since the last page came, but for those on their way as it did
        let after = &decoded[(*had.borrow()).min(decoded.len())..];
        let last_own = after.iter().rposition(|number| *number > 1000).map_or(0, |at| at + 1);
        let others = after[..last_own].iter().filter(|number| **number <= 1000).count();
        println!("{test} {name}: {looked} frames, {} photos had, {} since the last page was shown, {others} of them of the page left", decoded.len(), after.len());
        // More come in a pass where each takes as long as on the processor
        if others > if super::software() { 16 } else { 2 } {
            wrong.push(format!("{name}: {others} photos of the page left were had among those of the one shown"));
        }
        stage.tab(&format!("{name} opened")).send(&page.whole(), |header| look.put(header));
        check(test, &shown, "opened like that", &stage.still(), &REDRAWN);
    }
    assert!(wrong.is_empty(), "{test}:\n{}", wrong.join("\n"));
}
