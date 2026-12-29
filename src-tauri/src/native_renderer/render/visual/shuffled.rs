//! Recorded scenes changed at random, a change after another as Figma's main
//! thread sends them: after each, what's shown has to be what the page looks
//! like opened like that. `renderer-tests shuffled::longer --ignored
//! --nocapture` goes on for longer, `LIGMA_VISUAL_SPEED="patterns 7"` with
//! only those scenes, from that seed on, and with another number after it
//! up to that one

use std::{
    collections::{HashMap, HashSet},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use super::super::{super::rt::Value, SLICE_IN_TEST};
use super::page::{Fields, Page};
use super::picture::LINE;
use super::stage::{Fixture, Stage, PACE};
use super::{data, left, within, Allow, Look, Set, MADE_OF};

/// The scenes things are pasted from
const PASTED: [&str; 5] = ["text", "blurs", "photos", "masks", "layouts"];
/// How far off a square of 10 pixels may be. Edges just where pixels meet, as
/// many are close to, go either way as what's beside them is drawn again,
/// which rounding noise in what blends there makes the most of
const ALLOW: Allow = Allow { most: 10, some: 1_000_000, line: usize::MAX };
/// All of a scene, closer to it, and from afar
const LOOKS: [(f64, f64, f64); 3] = [(0.0, 0.0, 1.0), (160.0, 120.0, 2.3), (-60.0, -40.0, 0.45)];

pub(super) struct Random(u64);

impl Random {
    /// As few numbers near each other start alike
    pub(super) fn seeded(seed: u64) -> Random {
        Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(super) fn below(&mut self, most: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % most.max(1) as u64) as usize
    }

    pub(super) fn unit(&mut self) -> f32 {
        self.below(1 << 16) as f32 / (1 << 16) as f32
    }

    fn of<T: Copy>(&mut self, all: &[T]) -> Option<T> {
        (!all.is_empty()).then(|| all[self.below(all.len())])
    }
}

/// A page as it's changed, with what undoing goes back to, and redoing on to
#[derive(Clone)]
pub(super) struct Edited {
    pub page: Page,
    past: Vec<Page>,
    ahead: Vec<Page>,
}

/// Changes that can be undone
const PAST: usize = 6;

impl Edited {
    pub fn new(page: Page) -> Edited {
        Edited { page, past: Vec::new(), ahead: Vec::new() }
    }

    /// One change, undone or redone at times, or something of page `other`
    /// pasted: what it is, and what's sent of it
    pub fn change(&mut self, other: &Page, random: &mut Random) -> Option<(String, Vec<u8>)> {
        let kind = random.below(16);
        if kind < 3 {
            let (from, to) = if kind == 2 { (&mut self.ahead, &mut self.past) } else { (&mut self.past, &mut self.ahead) };
            let steps = 1 + random.below(3).min(from.len().saturating_sub(1));
            let mut now = self.page.clone();
            let sent = now.back_to(from.get(from.len().checked_sub(steps)?)?)?;
            to.push(std::mem::replace(&mut self.page, now));
            for _ in 0..steps {
                to.extend(from.pop());
            }
            // Itself, which it's at now
            to.pop();
            return Some((format!("{steps} {}", ["undone", "undone", "redone"][kind]), sent));
        }
        let before = self.page.clone();
        let sent = if kind == 3 { pasted(&mut self.page, other, random) } else { change(&mut self.page, random) }?;
        self.ahead.clear();
        self.past.push(before);
        if self.past.len() > PAST {
            self.past.remove(0);
        }
        Some(sent)
    }
}

/// Something of page `other` put in a group of `page`
fn pasted(page: &mut Page, other: &Page, random: &mut Random) -> Option<(String, Vec<u8>)> {
    let groups = |page: &Page| page.within(page.root).into_iter().filter(|id| page.node(*id).op() == "GROUP" && !page.node(*id).children().is_empty()).collect::<Vec<u32>>();
    let (from, to) = (random.of(&groups(other))?, random.of(&groups(page))?);
    let id = random.of(&other.node(from).children())?;
    let copy = page.pasted(other, id)?;
    let place = random.below(8);
    let sent = page.edit(&[to], |_, _, node| {
        let mut children = node.children();
        children.insert(place.min(children.len()), copy);
        node.set_children(&children);
    });
    Some((format!("node {id} of another page pasted in {to}"), sent))
}

/// One change of `page`, what it is and what's sent of it. What's dragged
/// stays apart through others till it's let go of
fn change(page: &mut Page, random: &mut Random) -> Option<(String, Vec<u8>)> {
    let mut ids = page.within(page.root);
    for &(part, ..) in &page.parts {
        ids.extend(page.within(part).into_iter().filter(|id| !ids.contains(id)).collect::<Vec<u32>>());
    }
    let mut nodes: Vec<(u32, Fields)> = ids.into_iter().map(|id| (id, page.node(id))).collect();
    // Not dragged, being drawn nowhere themselves
    let sources: HashSet<u32> = nodes.iter().filter_map(|(_, node)| node.get("patternSourceNodeId")?.num()).flat_map(|id| page.within(id as u32)).collect();
    // What's dragged is let be, as others in the scene can be of it too, but
    // for its colors and the like, which someone else can change meanwhile
    let dragged: HashSet<u32> = page.parts.iter().flat_map(|&(id, ..)| page.within(id)).collect();
    // Nor does one ever go without what it's of
    let holds: HashSet<u32> = nodes.iter().filter(|(_, node)| node.get("patternSourceNodeId").is_some()).map(|(id, _)| *id).collect();
    let kind = random.below(13);
    nodes.retain(|(id, _)| matches!(kind, 2..=5 | 12) || !dragged.contains(id));
    let which = |able: &dyn Fn(&Fields) -> bool| -> Vec<u32> { nodes.iter().filter(|(_, node)| able(node)).map(|(id, _)| *id).collect() };
    let solid = page.solid();
    let painted = |node: &Fields| node.get("geometry").and_then(|geometry| geometry.get("paintIndices")).map_or(&[][..], Value::items).first().and_then(Value::num).map(|paint| paint as u32);
    if kind == 12 {
        // Another mode of variables: every color another, all at once
        let filled = which(&|node| node.op() == "FILL" && painted(node).is_some_and(|paint| solid.contains(&paint)));
        let mut now: HashMap<u32, u32> = HashMap::default();
        let sent = page.edit(&filled, |page, _, node| {
            let paint = painted(node).unwrap();
            let paint = *now.entry(paint).or_insert_with(|| page.paint(paint, [random.unit(), random.unit(), random.unit()]));
            node.set_paint(paint);
        });
        return (!filled.is_empty()).then(|| (format!("{} nodes in another mode", filled.len()), sent));
    }
    if kind == 11 && page.parts.is_empty() {
        return Some(("sent again".into(), page.again()));
    }
    let groups = which(&|node| node.op() == "GROUP" && !node.children().is_empty());
    if kind == 7 {
        let by = ((random.unit() * 300.0).round() - 150.0, (random.unit() * 300.0).round() - 150.0);
        let Some(&(part, ..)) = page.parts.first() else {
            let group = random.of(&groups)?;
            let part = random.of(&page.node(group).children()).filter(|part| !sources.contains(part))?;
            return Some((format!("node {part} of {group} dragged by {by:?}"), page.apart(part, group, by)));
        };
        return Some(match random.below(2) {
            0 => (format!("node {part} dragged on by {by:?}"), page.apart(part, page.root, by)),
            _ => {
                let group = random.of(&groups)?;
                (format!("node {part} let go of in {group}"), page.put_back(group))
            }
        });
    }
    let id = random.of(&match kind {
        0 | 1 => which(&|node| node.place().is_some()),
        2 => which(&|node| node.op() == "BLEND" && node.get("opacity").is_some()),
        3 => which(&|node| node.op() == "BLEND" && node.get("blendMode").is_some()),
        4 => which(&|node| node.op() == "BLUR" && node.get("radius").is_some()),
        5 => which(&|node| node.op() == "FILL" && painted(node).is_some_and(|paint| solid.contains(&paint))),
        _ => groups,
    })?;
    let [a, b, c] = [random.unit(), random.unit(), random.unit()];
    let mode = page.named("BlendMode", ["NORMAL", "MULTIPLY", "SCREEN", "DIFFERENCE"][random.below(4)]);
    let mut what = String::new();
    let sent = page.edit(&[id], |page, _, node| match kind {
        0 | 1 => {
            let by = ((a * 160.0 - 80.0) * if kind == 0 { 1.0 } else { 0.05 }, (b * 160.0 - 80.0) * if kind == 0 { 1.0 } else { 0.05 });
            let Some(Value::Record(transform)) = node.get_mut("transform") else { return };
            for (name, value) in transform {
                let by = match &**name {
                    "m02" => by.0,
                    "m12" => by.1,
                    _ => continue,
                };
                if let Value::Float(at) = value {
                    *at += by;
                }
            }
            what = format!("{} moved by {by:?}", node.op());
        }
        2 => {
            what = format!("opacity {a}");
            node.set("opacity", Value::Float(a));
        }
        3 => {
            what = format!("blended {}", mode.str());
            node.set("blendMode", mode.clone());
        }
        4 => {
            what = format!("radius {}", a * 30.0);
            node.set("radius", Value::Float(a * 30.0));
        }
        5 => {
            let paint = page.paint(painted(node).unwrap(), [a, b, c]);
            what = "recolored".into();
            node.set_paint(paint);
        }
        8 | 9 => {
            // Put in a layer, or out of what it's in, as a mask turned off
            let mut children = node.children();
            let at = (a * children.len() as f32) as usize;
            let child = page.node(children[at]);
            let inside = ["childIndex", "colorNodeIndex"].into_iter().find_map(|name| child.get(name)?.num()).filter(|_| kind == 9 && !holds.contains(&children[at]));
            what = format!("child {at} {}", inside.map_or("put in a layer".into(), |_| format!("out of its {}", child.op())));
            children[at] = match inside {
                Some(inside) => inside as u32,
                None => page.add("BLEND", vec![("childIndex", Value::Uint(children[at])), ("opacity", Value::Float(b)), ("blendMode", mode.clone())]),
            };
            node.set_children(&children);
        }
        _ => {
            let mut children = node.children();
            let (from, to) = ((a * children.len() as f32) as usize, (b * children.len() as f32) as usize);
            let child = children.remove(from);
            if c < 0.7 {
                children.insert(to.min(children.len()), child);
            }
            what = if c < 0.7 { format!("child {from} put at {to}") } else { format!("child {from} removed") };
            node.set_children(&children);
        }
    });
    Some((format!("{what}, node {id}"), sent))
}

/// `steps` times scene `name` is changed, up to three times in a row, and
/// which of them were off. In pieces where it's `split`, as in big files, with
/// units encoded a few a pass at times
fn shuffle(name: &str, seed: u64, steps: usize, split: Option<u32>) -> Vec<String> {
    let fixture = Fixture::open(&data().join(format!("scenes/{name}.zip")));
    // What's pasted is of a scene like it, or one that's not at all
    let other = PASTED[seed as usize % PASTED.len()];
    let other = Fixture::open(&data().join(format!("scenes/{other}.zip")));
    let mut edited = Edited::new(Page::read(&fixture.frames[0]));
    let pasted = Page::read(&other.frames[0]);
    let mut random = Random::seeded(seed);
    let (x, y, scale) = LOOKS[seed as usize % LOOKS.len()];
    let mut look = Look::new(x, y, scale, (820, 720)).on_pixels();
    let mut stage = Stage::open(&fixture.with(&[other]), true, split);
    stage.tab("edited").send(&edited.page.whole(), |header| look.put(header));
    stage.still();
    let (mut off, mut done) = (Vec::new(), Vec::new());
    for step in 0..steps {
        let changes: Vec<_> = (0..1 + random.below(3)).filter_map(|_| edited.change(&pasted, &mut random)).collect();
        // None of what was picked is there to change
        if changes.is_empty() {
            continue;
        }
        stage.tab("edited");
        let units = if split.is_some() { [1, 3, usize::MAX][random.below(3)] } else { usize::MAX };
        let slice = Set::to(&SLICE_IN_TEST[0], units);
        for (what, sent) in changes {
            done.push(what);
            stage.send(&sent, |header| look.put(header));
        }
        // Zoomed in the middle of it at times, as which what's shown is drawn
        // for the zoom before till it's still
        let zoomed = random.below(4) == 0;
        if zoomed {
            look = look.zoomed(look.scale * [0.7, 1.6][(look.scale < 1.0) as usize]).on_pixels();
            stage.look(look);
        }
        let now = (!zoomed).then(|| stage.now());
        let still = stage.still();
        drop(slice);
        assert_eq!(stage.refused(), 0, "{name} {seed}: step {step}'s frames weren't taken in, after {done:?}");
        let mut opened = edited.page.clone();
        stage.tab(&format!("opened {step}")).send(&opened.whole(), |header| look.put(header));
        let expected = stage.still();
        for (when, shown) in now.map(|now| ("at once", now)).into_iter().chain([("still", still)]) {
            let apart = shown.coarse().apart(&expected.coarse(), LINE);
            if !apart.within(&ALLOW) {
                let why = format!("step {step} {when} after {:?}: {apart}", &done[done.len().saturating_sub(4)..]);
                let why = format!("{why}\n  Of all: {done:?}\n  Shown last was:\n  {}", MADE_OF.lock().unwrap().join("\n  "));
                let seen = left(&format!("shuffled::{name} {seed} {step} {when}"), &[("shown", &shown), ("opened like that", &expected)], &why);
                off.push(format!("{name} {seed}: {}\n  see {}", why.lines().next().unwrap(), seen.display()));
            }
        }
        // What's off stays so, and would be told of again after each
        if !off.is_empty() {
            break;
        }
    }
    off
}

/// Scene `name` with all of it sent again as it is, which has to show nothing
/// of it, then zoomed in on, for which what was encoded before is drawn again
fn sent_again(name: &str) -> Option<String> {
    let fixture = Fixture::open(&data().join(format!("scenes/{name}.zip")));
    let mut page = Page::read(&fixture.frames[0]);
    let mut look = Look::new(0.0, 0.0, 1.05, (820, 720)).on_pixels();
    let mut stage = Stage::open(&fixture, true, None);
    stage.tab("edited").send(&page.whole(), |header| look.put(header));
    let before = stage.still();
    stage.send(&page.again(), |header| look.put(header));
    let now = stage.now();
    stage.still();
    look = look.zoomed(1.3).on_pixels();
    stage.look(look);
    let shown = stage.still();
    stage.tab("opened").send(&page.whole(), |header| look.put(header));
    let expected = stage.still();
    [("at once", now, before), ("zoomed", shown, expected)].into_iter().find_map(|(when, shown, expected)| {
        let apart = shown.coarse().apart(&expected.coarse(), LINE);
        (!apart.within(&ALLOW)).then(|| {
            let why = format!("{name} sent again, {when}: {apart}");
            let seen = left(&format!("shuffled::{name} again"), &[("shown", &shown), ("opened like that", &expected)], &why);
            format!("{why}\n  see {}", seen.display())
        })
    })
}

#[test]
fn drawn_once_sent_again() {
    super::close();
    let only = std::env::var("LIGMA_VISUAL_SPEED").unwrap_or_default();
    let scenes: Vec<&str> = if only.is_empty() { SCENES.into_iter().chain(["turned3d", "shaders"]).collect() } else { only.split_whitespace().collect() };
    let off: Vec<String> = scenes.into_iter().filter_map(sent_again).collect();
    assert!(off.is_empty(), "{}", off.join("\n"));
}

/// Those that draw things from others, or from what's under them
const SCENES: [&str; 12] = ["patterns", "past", "clips", "transforms", "layouts", "masks", "blends", "blurs", "glass", "shadows", "emoji", "writing"];

fn edited(scenes: &[&str]) {
    super::close();
    let off: Vec<String> = scenes.iter().flat_map(|name| shuffle(name, 1, 6, None)).collect();
    assert!(off.is_empty(), "{}", off.join("\n"));
}

#[test]
fn looks_as_opened_first() {
    edited(&SCENES[..4]);
}

#[test]
fn looks_as_opened_second() {
    edited(&SCENES[4..8]);
}

#[test]
fn looks_as_opened_third() {
    edited(&SCENES[8..]);
}

fn in_pieces(scenes: &[&str]) {
    super::close();
    let off: Vec<String> = scenes.iter().flat_map(|name| shuffle(name, 3, 4, Some(0))).collect();
    assert!(off.is_empty(), "{}", off.join("\n"));
}

#[test]
fn looks_as_opened_in_pieces_first() {
    in_pieces(&SCENES[..4]);
}

#[test]
fn looks_as_opened_in_pieces_second() {
    in_pieces(&SCENES[4..8]);
}

#[test]
fn looks_as_opened_in_pieces_third() {
    in_pieces(&SCENES[8..]);
}

#[test]
#[ignore]
fn longer() {
    super::close();
    let only = std::env::var("LIGMA_VISUAL_SPEED").unwrap_or_default();
    let words = only.split_whitespace();
    let named: Vec<&str> = words.clone().filter(|word| word.parse::<u64>().is_err()).collect();
    let mut seeds = words.filter_map(|word| word.parse().ok());
    let (first, last) = (seeds.next().unwrap_or(2), seeds.next().unwrap_or(u64::MAX));
    let scenes = if named.is_empty() { SCENES.to_vec() } else { named };
    let start = std::time::Instant::now();
    let mut off = Vec::new();
    'all: for seed in first..=last {
        for name in &scenes {
            if start.elapsed().as_secs() > 100 {
                println!("up to seed {seed}");
                break 'all;
            }
            let found = shuffle(name, seed, 12, [None, Some(0)][seed as usize % 2]);
            found.iter().for_each(|found| println!("{found}"));
            off.extend(found);
        }
    }
    assert!(off.is_empty(), "{} were off", off.len());
}

/// `times` scene `name` opened with its images coming at any moment as it's
/// looked around in, and which weren't then as they are with all of them here.
/// Units are encoded a few a pass at times, as in big files, in pieces too
/// where it's `split`
fn arriving(name: &str, seed: u64, times: usize, split: Option<u32>) -> Vec<String> {
    let fixture = Fixture::open(&data().join(format!("scenes/{name}.zip")));
    let mut random = Random::seeded(seed);
    let looks = LOOKS.map(|(x, y, scale)| Look::new(x, y, scale, (820, 720)).on_pixels());
    let mut stage = Stage::open(&fixture, true, split);
    let mut truths: HashMap<_, _> = HashMap::default();
    let mut off = Vec::new();
    // Passes stop for as long as a tile's drawn where the processor does
    let pause = Duration::from_millis(if super::software() { 1500 } else { 40 });
    for time in 0..times {
        stage.forget();
        let units = [1, 1, 3, usize::MAX][random.below(4)];
        let slower = (Set::to(&SLICE_IN_TEST[0], units), Set::to(&PACE, [0, 0, 4, 15][random.below(4)]));
        let mut held = random.below(4) > 0;
        stage.images.hold(held);
        let mut at = random.below(looks.len());
        let mut done = vec![format!("{units} units a pass, look {at}, images {}", if held { "held" } else { "coming" })];
        stage.tab(&format!("arriving {time}")).send(&fixture.frames[0], |header| looks[at].put(header));
        // From once an image is asked for at times, as what draws it first is
        // drawn, which is seconds in where the processor draws
        if held && random.below(4) > 0 {
            let since = Instant::now();
            while stage.images.requests.queue.lock().unwrap().is_empty() && since.elapsed() < within(20) {
                std::thread::sleep(Duration::from_micros(200));
            }
            done.push("one asked for".into());
        }
        for _ in 0..1 + random.below(4) {
            // By what's been done meanwhile rather than how long it's been,
            // which differs from one computer to another
            let (wait, from, mut last) = (random.below(8), SLICE_IN_TEST[1].load(Ordering::Relaxed), (0, Instant::now()));
            while last.0 < wait && last.1.elapsed() < pause {
                let passes = SLICE_IN_TEST[1].load(Ordering::Relaxed) - from;
                if passes > last.0 {
                    last = (passes, Instant::now());
                }
                std::thread::yield_now();
            }
            // Mostly those, as what's drawn wrong isn't seen from elsewhere
            let what = match random.below(11) {
                0..6 => {
                    held = !held;
                    stage.images.hold(held);
                    if held { "held" } else { "coming" }.to_string()
                }
                6 => {
                    at = random.below(looks.len());
                    stage.look(looks[at]);
                    format!("look {at}")
                }
                7 => {
                    let (here, last) = stage.here();
                    let (other, passes) = (random.below(looks.len()), random.below(3) as u64 * 30);
                    stage.tab(&format!("beside {time}")).send(&fixture.frames[0], |header| looks[other].put(header));
                    std::thread::sleep(Duration::from_millis(passes));
                    stage.back(here, last);
                    stage.look(looks[at]);
                    format!("another tab for {passes} ms")
                }
                8 => {
                    stage.lessen();
                    "made smaller".into()
                }
                9 => {
                    stage.sleep();
                    "left alone".into()
                }
                _ => {
                    stage.rerun();
                    "effects run again".into()
                }
            };
            done.push(format!("{} passes, {what}", last.0));
        }
        stage.images.hold(false);
        let shown = stage.still();
        drop(slower);
        // All of them are here by now, and nothing drawn before is
        let expected = truths.entry(at).or_insert_with(|| {
            stage.tab(&format!("opened {time}")).send(&fixture.frames[0], |header| looks[at].put(header));
            stage.still()
        });
        let apart = shown.coarse().apart(&expected.coarse(), LINE);
        println!("shuffled::{name} {seed} {time} arriving: {apart}, after {done:?}");
        if !apart.within(&ALLOW) {
            let why = format!("{apart}, after {done:?}\n  Shown last was:\n  {}", MADE_OF.lock().unwrap().join("\n  "));
            let seen = left(&format!("shuffled::{name} {seed} {time} arriving"), &[("shown", &shown), ("with all here", expected)], &why);
            off.push(format!("{name} {seed} {time} split {split:?}: {}\n  see {}", why.lines().next().unwrap(), seen.display()));
        }
    }
    off
}

/// Each scene with images it's filled with, drawn from or cut by, a test for
/// each, as they take a while where the processor draws
mod images_any_time {
    macro_rules! arriving {
        ($($scene:ident)+) => {
            pub const ALL: &[&str] = &[$(stringify!($scene)),+];
            $(#[test]
            fn $scene() {
                super::super::close();
                let index = ALL.iter().position(|name| *name == stringify!($scene)).unwrap();
                let off = super::arriving(ALL[index], 1 + index as u64, 4, [None, Some(0)][index % 2]);
                assert!(off.is_empty(), "{}", off.join("\n"));
            })+
        };
    }
    arriving! { images photos pictures invented_clear outlines silhouettes masks past fading emoji glass_layers skewed seams mixed shaders grain }
}

/// Something filled with an image filled with another of the page's: what it
/// is, and what's sent of it
fn swapped(page: &mut Page, random: &mut Random) -> Option<(String, Vec<u8>)> {
    let images = page.painted("IMAGE");
    let first = |node: &Fields| Some(node.get("geometry")?.get("paintIndices")?.items().first()?.num()? as u32);
    let filled: Vec<u32> = page.within(page.root).into_iter().filter(|id| first(&page.node(*id)).is_some_and(|paint| images.contains(&paint))).collect();
    let (id, paint) = (random.of(&filled)?, random.of(&images)?);
    Some((format!("node {id} filled with image {paint}"), page.edit(&[id], |_, _, node| node.set_paint(paint))))
}

/// Images come at any moment as what they fill is deleted, changed, undone
/// and filled with others, and what's shown then is as if opened like that
#[test]
fn images_come_as_edited() {
    super::close();
    let mut off = Vec::new();
    for (name, seed) in [("images", 1), ("photos", 2), ("masks", 3), ("pictures", 4)] {
        let fixture = Fixture::open(&data().join(format!("scenes/{name}.zip")));
        let mut random = Random::seeded(seed);
        let look = Look::new(0.0, 0.0, 1.0, (820, 720));
        let mut stage = Stage::open(&fixture, true, None);
        for time in 0..4 {
            stage.forget();
            stage.images.hold(true);
            let slower = Set::to(&PACE, [0, 4, 15][random.below(3)]);
            let mut edited = Edited::new(Page::read(&fixture.frames[0]));
            stage.tab(&format!("edited {time}")).send(&edited.page.whole(), |header| look.put(header));
            let since = Instant::now();
            while stage.images.requests.queue.lock().unwrap().is_empty() && since.elapsed() < within(20) {
                std::thread::sleep(Duration::from_micros(200));
            }
            let (mut done, mut held) = (Vec::new(), true);
            for _ in 0..6 {
                match random.below(5) {
                    0 | 1 => {
                        held = !held;
                        stage.images.hold(held);
                        done.push(if held { "held" } else { "coming" }.to_string());
                    }
                    2 => {
                        stage.lessen();
                        done.push("made smaller".into());
                    }
                    _ => {}
                }
                let before = edited.page.clone();
                let sent = match random.below(2) {
                    0 => swapped(&mut edited.page, &mut random).inspect(|_| edited.past.push(before)),
                    _ => edited.change(&before, &mut random),
                };
                if let Some((what, sent)) = sent {
                    done.push(what);
                    stage.send(&sent, |header| look.put(header));
                }
                std::thread::sleep(Duration::from_millis(random.below(3) as u64 * 15));
            }
            stage.images.hold(false);
            let shown = stage.still();
            drop(slower);
            assert_eq!(stage.refused(), 0, "{name} {time}: frames weren't taken in, after {done:?}");
            stage.tab(&format!("opened {time}")).send(&edited.page.whole(), |header| look.put(header));
            let expected = stage.still();
            let apart = shown.coarse().apart(&expected.coarse(), LINE);
            println!("shuffled::{name} {time} edited as images come: {apart}, after {done:?}");
            if !apart.within(&ALLOW) {
                let seen = left(&format!("shuffled::{name} {time} edited as images come"), &[("shown", &shown), ("opened like that", &expected)], &format!("{apart}, after {done:?}"));
                off.push(format!("{name} {time}: {apart}, after {done:?}\n  see {}", seen.display()));
            }
        }
    }
    assert!(off.is_empty(), "{}", off.join("\n"));
}

#[test]
#[ignore]
fn images_longer() {
    super::close();
    let first = std::env::var("LIGMA_VISUAL_SPEED").ok().and_then(|seed| seed.parse().ok()).unwrap_or(100);
    let (start, mut off, mut opened) = (std::time::Instant::now(), Vec::new(), 0);
    for seed in first.. {
        if start.elapsed().as_secs() > 100 {
            println!("{opened} openings, up to seed {seed}, {} off", off.len());
            break;
        }
        let found = arriving(images_any_time::ALL[seed as usize % images_any_time::ALL.len()], seed, 8, [None, Some(0)][(seed / images_any_time::ALL.len() as u64) as usize % 2]);
        opened += 8;
        found.iter().for_each(|found| println!("{found}"));
        off.extend(found);
    }
    assert!(off.is_empty(), "{} were off", off.len());
}
