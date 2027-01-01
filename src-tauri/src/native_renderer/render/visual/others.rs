//! A file others work in too: every so often something of it changes, in view
//! or not, while the view rests or moves

use crate::native_renderer::fast::HashMap;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::super::super::effects::HELD;
use super::super::super::present::{COARSE_SHOWN, SHOWN};
use super::super::super::rt::Value;
use super::super::super::span::{Timed, PASSES};
use super::super::{ATLAS_IN_TEST, FINER_AGAIN, FINER_TIMES, FIT_LOOKS, HOLDS, MADE_SMALLER, MADE_SMALLER_AT_ONCE, MOST_AT_REST, NO_ROOM_IN_TEST, OPENING_MOST, TILES_DRAWN, UNSEEN_QUIET, VELLO_PACE, WORK};
use super::bursts::{Cards, ACROSS, APART, BLUE, GRAY, GREEN, RED, SQUARES};
use super::editing::{boxed, set_geometry};
use super::memory::gpu_used;
use super::shuffled::Random;
use super::stage::{Look, Stage, Till, DECODED, PACE, STUCK};
use super::steady::{cpu_time, threads};
use super::{check, fail, Allow, Set};

const KINDS: [&str; 5] = ["moved", "typed", "recolored", "added", "deleted"];
const COUNT: usize = 1200;
/// All of the rows above this in view
const ROWS: usize = 12;

struct Others {
    cards: Cards,
    group: u32,
    /// The cards there and where, by the ids they had at first
    at: HashMap<u32, (f32, f32)>,
    random: Random,
    paints: Vec<u32>,
    outlines: Vec<u32>,
}

impl Others {
    fn new() -> Others {
        let mut cards = Cards::new();
        let group = cards.group(COUNT, 0, GRAY, 0);
        cards.show(&[group]);
        let at = cards.page.node(group).children().into_iter().enumerate().map(|(index, id)| (id, ((index % ACROSS) as f32 * APART, (index / ACROSS) as f32 * APART))).collect();
        let paints = [RED, GREEN, BLUE].map(|color| cards.page.paint(cards.solid, color)).to_vec();
        // As text has others once more is typed
        let outlines = [10.0, 16.0, 30.0].map(|wide| {
            cards.page.path(cards.outlines[0], |path| {
                path.keep(|name| name != "metadata");
                path.set("commands", boxed(wide, 12.0));
            })
        });
        Others { cards, group, at, random: Random::seeded(5), paints, outlines: outlines.to_vec() }
    }

    fn look() -> Look {
        Look::new(-10.0, -10.0, 1.0, (1000, (ROWS as f32 * APART) as u32))
    }

    /// Someone's edit of a card in view, or out of it
    fn change(&mut self, kind: &str, seen: bool) -> Vec<u8> {
        let edge = (ROWS + 2) as f32 * APART;
        let mut there: Vec<u32> = self.at.iter().filter(|(_, (_, y))| if seen { *y < edge - APART * 4.0 } else { *y > edge }).map(|(id, _)| *id).collect();
        there.sort_unstable();
        let id = there[self.random.below(there.len())];
        let page = &mut self.cards.page;
        match kind {
            "moved" => {
                let (x, y) = self.at[&id];
                let to = (x + self.random.below(20) as f32 - 10.0, y + self.random.below(20) as f32 - 10.0);
                self.at.insert(id, to);
                page.edit(&[id], |_, _, node| node.put(to))
            }
            "typed" | "recolored" => {
                let fill = page.within(page.id(id)).into_iter().filter(|id| page.node(*id).op() == "FILL").min().unwrap();
                let (paint, outline) = (self.paints[self.random.below(3)], self.outlines[self.random.below(3)]);
                page.edit(&[fill], |_, _, node| if kind == "typed" { set_geometry(node, "pathIndex", Value::Uint(outline)) } else { node.set_paint(paint) })
            }
            "added" => {
                let (x, y) = self.at[&id];
                let to = (x + APART / 2.0, y + APART / 2.0);
                let mut node = page.node(page.id(id));
                node.put(to);
                let copy = page.put(node);
                self.at.insert(copy, to);
                page.edit(&[self.group], |_, _, node| node.set_children(&[node.children(), vec![copy]].concat()))
            }
            _ => {
                self.at.remove(&id);
                let gone = page.id(id);
                page.edit(&[self.group], |_, _, node| node.set_children(&node.children().into_iter().filter(|child| *child != gone).collect::<Vec<_>>()))
            }
        }
    }
}

/// What's been done so far: tiles drawn, units encoded and drawn, pixels
/// Vello drew
fn work() -> [usize; 4] {
    [&TILES_DRAWN[0], &WORK[0], &WORK[1], &WORK[2]].map(|count| count.load(Ordering::SeqCst))
}

/// Edits out of view have the tiles further out, which show them as the view
/// zooms out, drawn again once for all of them, not for each. Zoomed out to,
/// all of them show
#[test]
fn edits_out_of_view_are_drawn_together() {
    let test = "others::edits_out_of_view_are_drawn_together";
    const EDITS: usize = 12;
    super::close();
    let mut others = Others::new();
    let mut stage = Stage::open(&others.cards.fixture, true, None);
    let look = Others::look();
    stage.tab("others").send(&others.cards.page.whole(), |header| look.put(header));
    stage.still();
    let count = || TILES_DRAWN[0].load(Ordering::SeqCst);
    let mut change = |stage: &mut Stage| {
        let kind = KINDS[others.random.below(4)];
        let sent = others.change(kind, false);
        stage.send(&sent, |header| look.put(header));
    };
    let before = count();
    change(&mut stage);
    stage.still();
    let one = count() - before;
    let before = count();
    let mut sent = Instant::now();
    for _ in 0..EDITS {
        std::thread::sleep(Duration::from_millis(150));
        if sent.elapsed() > Duration::from_millis(900) {
            println!("{test}: too slow here to say");
            return;
        }
        change(&mut stage);
        sent = Instant::now();
    }
    let during = count() - before;
    stage.still();
    let all = count() - before;
    println!("{test}: {one} tiles for one, {during} during {EDITS}, {all} in all");
    // Some may be drawn again as images come sharper, all of them where the
    // processor draws, but not two for each edit
    let most = if super::software() { EDITS * 3 / 2 } else { EDITS };
    if one == 0 || during > EDITS / 2 || all > most {
        fail(test, &[], &format!("{one} tiles for one edit out of view, {during} while {EDITS} came and {all} for all of them"));
    }
    let far = look.zoomed(0.25);
    stage.look(far);
    let shown = stage.still();
    stage.tab("opened").send(&others.cards.page.clone().whole(), |header| far.put(header));
    check(test, &shown.coarse(), "opened like that", &stage.still().coarse(), &SQUARES);
}

/// What comes out of view as a page opens is drawn into the levels further
/// out at once, as there's more of the page to come, not others' edits
#[test]
fn whats_out_of_view_is_drawn_as_it_opens() {
    if super::software() {
        return;
    }
    let test = "others::whats_out_of_view_is_drawn_as_it_opens";
    super::close();
    let mut others = Others::new();
    let mut stage = Stage::open(&others.cards.fixture, true, None);
    let look = Others::look();
    let mut took = Vec::new();
    // Drawing it all may take that long by itself where the computer's busy,
    // while none that's waited comes sooner
    for tab in ["cold", "others", "again", "once more"] {
        if took.len() > 1 && took.last() < Some(&UNSEEN_QUIET) {
            break;
        }
        stage.tab(tab).send(&others.cards.page.clone().whole(), |header| look.put(header));
        // As soon as what's in view shows
        stage.now();
        let sent = others.change("moved", false);
        stage.send(&sent, |header| look.put(header));
        let came = Instant::now();
        stage.still();
        took.push(came.elapsed());
    }
    // Once it's been still, another's edit does wait
    let sent = others.change("moved", false);
    stage.send(&sent, |header| look.put(header));
    let came = Instant::now();
    stage.still();
    println!("{test}: {took:?} till all was drawn as it opened, {:?} for an edit since", came.elapsed());
    let opened = *took.last().unwrap();
    if opened >= UNSEEN_QUIET || came.elapsed() < UNSEEN_QUIET {
        fail(test, &[], &format!("{opened:?} till all was drawn as it opened, and {:?} for an edit since", came.elapsed()));
    }
}

/// Not for as long as others edit though, if that keeps it from ever being
/// still
#[test]
fn a_page_opens_only_so_long() {
    if super::software() {
        return;
    }
    let test = "others::a_page_opens_only_so_long";
    super::close();
    let mut others = Others::new();
    let mut stage = Stage::open(&others.cards.fixture, true, None);
    let look = Others::look();
    stage.tab("others").send(&others.cards.page.whole(), |header| look.put(header));
    stage.now();
    stage.later(OPENING_MOST);
    for _ in 0..30 {
        let sent = others.change("moved", false);
        stage.send(&sent, |header| look.put(header));
        std::thread::sleep(Duration::from_millis(30));
    }
    let came = Instant::now();
    stage.still();
    let took = came.elapsed();
    println!("{test}: {took:?} from the last edit till all was drawn");
    if took < UNSEEN_QUIET * 3 / 4 {
        fail(test, &[], &format!("all was drawn {took:?} after the last edit, not once no more had come for {UNSEEN_QUIET:?}"));
    }
}

/// The levels further out are drawn again for photos out of view once they've
/// come, not for each
#[test]
fn levels_wait_for_photos() {
    let test = "others::levels_wait_for_photos";
    super::close();
    let mut others = Others::new();
    let mut stage = Stage::open(&others.cards.fixture, true, None);
    // All of the cards are below
    let look = Others::look().moved(0.0, -700.0);
    let (drawn, came) = (TILES_DRAWN[0].load(Ordering::SeqCst), Instant::now());
    let slower = Set::to(&PACE, 4);
    DECODED.lock().unwrap().replace(Vec::new());
    stage.tab("others").send(&others.cards.page.whole(), |header| look.put(header));
    let shown = stage.still();
    drop(slower);
    let (drawn, photos) = (TILES_DRAWN[0].load(Ordering::SeqCst) - drawn, DECODED.lock().unwrap().take().unwrap().len());
    let took = came.elapsed();
    println!("{test}: {drawn} tiles for {photos} photos in {took:?}");
    // Each level a few times at first and as they've come, and once a second
    // while they do
    let most = 20 + 10 * took.as_secs() as usize;
    if photos < 100 || drawn > most {
        fail(test, &[("shown", &shown)], &format!("{drawn} tiles were drawn, over {most}, as {photos} photos came out of view"));
    }
    let far = look.zoomed(0.25);
    stage.look(far);
    let shown = stage.still();
    stage.tab("opened").send(&others.cards.page.clone().whole(), |header| far.put(header));
    check(test, &shown.coarse(), "opened zoomed out", &stage.still().coarse(), &SQUARES);
}

/// Photos the levels further out draw, more than there's room for, are had
/// once at each size one of those takes: let go of as others came, each was
/// had again as those did, and those as it did
#[test]
fn photos_past_the_room_come_once() {
    let test = "others::photos_past_the_room_come_once";
    super::close();
    let mut cards = Cards::new();
    let group = cards.group(400, 0, GRAY, 0);
    cards.show(&[group]);
    let mut stage = Stage::open(&cards.fixture, true, None);
    let _budget = super::memory::Budget::of(24 << 20);
    // All of the cards are below
    let look = Others::look().moved(0.0, -700.0);
    let slower = Set::to(&PACE, 4);
    DECODED.lock().unwrap().replace(Vec::new());
    stage.tab("others").send(&cards.page.whole(), |header| look.put(header));
    let shown = stage.still();
    drop(slower);
    let decoded = DECODED.lock().unwrap().take().unwrap();
    let mut widest: HashMap<&str, u32> = HashMap::default();
    let again = decoded.iter().filter(|(key, side, ..)| widest.insert(key, (*side).max(widest.get(key.as_str()).copied().unwrap_or(0))).is_some_and(|had| had >= *side)).count();
    println!("{test}: {} photos had {} times, {again} of those no bigger than before", widest.len(), decoded.len());
    if widest.len() < 400 || again > 40 {
        fail(test, &[("shown", &shown)], &format!("{again} of {} photos were had again no bigger than before", widest.len()));
    }
}

/// Opens `count` photos of their own, seen from their corner at `scale`, with
/// `room` MB for them, each as many ms to come and for Vello to draw with as
/// `slow` says. Once that's still, no more are had at all, and none had been
/// over and over
fn settles(test: &str, stage: &mut Stage, cards: &mut Cards, cases: &[(usize, f64, usize, [u64; 2])]) {
    for (at, &(count, scale, room, slow)) in cases.iter().enumerate() {
        let name = format!("{count} at {scale} with {room} MB, {slow:?} ms slower");
        let _budget = super::memory::Budget::of(room << 20);
        let group = cards.group(count, 0, GRAY, at * 1000);
        cards.show(&[group]);
        let slower = (Set::to(&PACE, slow[0]), Set::to(&VELLO_PACE, slow[1]));
        DECODED.lock().unwrap().replace(Vec::new());
        let look = Look::new(-10.0, -10.0, scale, (1600, 1000));
        stage.tab(&name).send(&cards.page.whole(), |header| look.put(header));
        stage.still();
        let had = DECODED.lock().unwrap().clone().unwrap();
        std::thread::sleep(Duration::from_millis(2500) + 2 * Duration::from_millis(slow[0] + slow[1]));
        let since = DECODED.lock().unwrap().take().unwrap().len() - had.len();
        drop(slower);
        let mut times: HashMap<(&str, u32), usize> = HashMap::default();
        had.iter().for_each(|(key, side, ..)| *times.entry((key, *side)).or_default() += 1);
        let most = times.values().copied().max().unwrap_or(0);
        println!("{test}: {name}: {} had, one {most} times as big, and {since} at rest", had.len());
        // Each level drawn takes them all, and where the processor draws,
        // others need the room before a level's done with one
        if since > 0 || most > if super::software() { 5 } else { 3 } {
            fail(test, &[], &format!("{name}: {since} photos were had at rest, and one {most} times as big before that"));
        }
    }
}

/// A view that never comes to rest, as its shaders don't run, fails soon, not
/// once the longest a slow computer may take is over, and rests once they do
#[test]
fn given_up_on_with_nothing_new() {
    let test = "others::given_up_on_with_nothing_new";
    super::close();
    super::open("scenes/shaders", true, |open| {
        let _stuck = Set::to(&STUCK, 3);
        HELD.store(true, Ordering::SeqCst);
        let stage = open.start(Look::new(0.0, 0.0, 1.0, (780, 680)));
        let began = Instant::now();
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| stage.rest(Till::Still))).is_err();
        let took = began.elapsed();
        HELD.store(false, Ordering::SeqCst);
        println!("{test}: given up on {failed} after {took:.1?}");
        assert!(failed && took < Duration::from_secs(120), "{test}: given up on {failed} after {took:.1?}");
        stage.still();
    });
}

/// However many photos there are past the room for them, and wherever they're
/// seen from, all's drawn at some point, and nothing's had again after
#[test]
fn photos_past_the_room_settle() {
    let test = "others::photos_past_the_room_settle";
    super::close();
    let mut cards = Cards::new();
    let mut stage = Stage::open(&cards.fixture, true, None);
    settles(test, &mut stage, &mut cards, &[(400, 8.0, 128, [0, 0]), (400, 2.0, 128, [0, 0]), (400, 4.0, 64, [0, 0]), (150, 8.0, 32, [0, 0]), (150, 0.7, 16, [0, 0])]);
}

/// What a pass has no more time for is left to the next, rather than all it
/// does going on up to its own most: images taken in, then tiles drawn. The
/// next doesn't leave it again, and all of it's still drawn, as it is with
/// time for it
#[test]
fn passes_take_on_only_so_much() {
    struct Back;
    impl Drop for Back {
        fn drop(&mut self) {
            *super::super::PASS_BEGINS_IN_TEST.lock().unwrap_or_else(|held| held.into_inner()) = None;
        }
    }
    let _back = Back;
    let test = "others::passes_take_on_only_so_much";
    let cards = Others::new().cards;
    let look = Others::look();
    let cut = &super::super::PASSES_CUT;
    let mut drawn = Vec::new();
    for begins in [Duration::from_secs(9), Duration::ZERO] {
        super::close();
        *super::super::PASS_BEGINS_IN_TEST.lock().unwrap() = Some(begins);
        let mut stage = Stage::open(&cards.fixture, true, None);
        cut.iter().for_each(|cut| cut.store(0, Ordering::Relaxed));
        stage.tab("others").send(&cards.page.clone().whole(), |header| look.put(header));
        let picture = stage.still();
        let counts = cut.each_ref().map(|cut| cut.load(Ordering::Relaxed));
        println!("{test}: beginning more for {begins:?}, {} passes left some to the next, {} took in images and drew, {} left it once more", counts[0], counts[1], counts[2]);
        drawn.push((counts, picture));
    }
    let [(all, one), (few, other)] = &drawn[..] else { unreachable!() };
    assert!(all[0] == 0 && all[1] > 0 && few[0] > 0 && few[1] == 0 && few[2] == 0, "{test}: {all:?} with time for all, {few:?} with none");
    // The GPU has a few pixels one off from an opening to the next as it is
    check(test, other, "with time for all", one, &Allow { most: 1, some: 0, line: 0 });
}

/// Nor do the levels zooming out goes through take more of them at once than
/// there's room for, however many those show: they're drawn one
/// tile at a time, whose photos are let go of before the next
#[test]
fn photos_of_levels_stay_in_their_room() {
    photos_of_levels("others::photos_of_levels_stay_in_their_room", 1200);
}

#[test]
fn thousands_of_photos_stay_in_their_room() {
    photos_of_levels("others::thousands_of_photos_stay_in_their_room", 3000);
}

fn photos_of_levels(test: &str, count: usize) {
    super::close();
    let mut cards = Cards::new();
    let mut stage = Stage::open(&cards.fixture, true, None);
    let _budget = super::memory::Budget::of(128 << 20);
    let group = cards.group(count, 0, GRAY, 0);
    cards.show(&[group]);
    let look = Look::new(-10.0, -10.0, 8.0, (1600, 1000));
    let (stop, most) = (AtomicBool::new(false), AtomicUsize::new(0));
    let (mut had, mut took) = (0, Duration::ZERO);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                most.fetch_max(HOLDS[0].load(Ordering::Relaxed) >> 20, Ordering::Relaxed);
                std::thread::sleep(Duration::from_micros(500));
            }
        });
        DECODED.lock().unwrap().replace(Vec::new());
        let began = Instant::now();
        stage.tab("many").send(&cards.page.whole(), |header| look.put(header));
        stage.still();
        took = began.elapsed();
        had = DECODED.lock().unwrap().take().unwrap().len();
        stop.store(true, Ordering::Relaxed);
    });
    let most = most.into_inner();
    println!("{test}: {had} had, {most} MB of them at once at most, still after {:.1} s", took.as_secs_f64());
    // Most of it small copies, and what the furthest level shows of all of
    // them. All levels at once took 721 of 1200 and 928 of 3000
    assert!(had > count && most <= 780, "{test}: {most} MB of photos at once, of {had} had, with room for 128");
    // Tiles done with all of theirs aren't drawn again as others have those
    // again, which had 3500 of 1200
    assert!(had <= count * 5 / 2, "{test}: {had} photos were had of {count}");
}

/// Zoomed in on quickly, photos of a page full of them take no more together
/// than a little past their room. Each came at every size on the way, mostly
/// once it had left the view, and with the zoom changing each frame none were
/// made smaller till it was over. All in the view are sharp once it is
#[test]
fn photos_zoomed_in_on_stay_in_their_room() {
    let test = "others::photos_zoomed_in_on_stay_in_their_room";
    super::close();
    let mut cards = Cards::new();
    cards.whole = true;
    let group = cards.group(400, 0, GRAY, 0);
    cards.show(&[group]);
    let mut stage = Stage::open(&cards.fixture, true, None);
    let _budget = super::memory::Budget::of(32 << 20);
    let (from, to, size) = (1.0, 40.0, (1600, 1000));
    let look = |scale: f64| {
        // The middle of the view stays where it is
        let (x, y) = (300.0, 250.0);
        Look::new(x - size.0 as f64 / scale / 2.0, y - size.1 as f64 / scale / 2.0, scale, size)
    };
    stage.tab("photos").send(&cards.page.whole(), |header| look(from).put(header));
    stage.still();
    let mut most = 0;
    for step in 1..=240 {
        stage.look(look(from * f64::powf(to / from, step as f64 / 240.0)));
        for _ in 0..4 {
            std::thread::sleep(Duration::from_millis(2));
            most = most.max(HOLDS[0].load(Ordering::Relaxed) >> 20);
        }
    }
    let zoomed = stage.still();
    println!("{test}: {most} MB of photos at once at most, with room for 32, and 48 seen lately");
    super::close();
    let mut stage = Stage::open(&cards.fixture, true, None);
    stage.tab("photos").send(&cards.page.whole(), |header| look(to).put(header));
    check(test, &zoomed, "opened there", &stage.still(), &Allow { most: 1, some: 0, line: 0 });
    // Up to 64 more as they come back, see `IMAGES_BACK_MOST`, and the last to
    // fit. With no limit 237 were
    assert!(most <= 100, "{test}: {most} MB of photos at once, with room for 32");
}

/// Nor as it stops: what a quick move left behind goes before the sharper
/// ones that waited for it to stop come, a few at a time over what they take
/// the place of
#[test]
fn photos_that_waited_for_the_view_stay_in_their_room() {
    let test = "others::photos_that_waited_for_the_view_stay_in_their_room";
    super::close();
    let mut cards = Cards::new();
    cards.whole = true;
    let group = cards.group(400, 0, GRAY, 0);
    cards.show(&[group]);
    let mut stage = Stage::open(&cards.fixture, true, None);
    let _budget = super::memory::Budget::of(128 << 20);
    let size = (1600, 1000);
    let look = |(x, y): (f64, f64), scale: f64| Look::new(x - size.0 as f64 / scale / 2.0, y - size.1 as f64 / scale / 2.0, scale, size);
    let places = [(120.0, 100.0), (480.0, 100.0), (120.0, 400.0), (480.0, 400.0)];
    stage.tab("photos").send(&cards.page.whole(), |header| look(places[0], 1.0).put(header));
    stage.still();
    MOST_AT_REST.store(0, Ordering::Relaxed);
    for (from, to) in places.iter().zip(&places[1..]) {
        // Out, over and in on what's elsewhere
        for step in 1..=40 {
            let part = step as f64 / 40.0;
            let at = (from.0 + (to.0 - from.0) * part, from.1 + (to.1 - from.1) * part);
            stage.look(look(at, 8.0 - 6.0 * (part * std::f64::consts::PI).sin()));
            std::thread::sleep(Duration::from_millis(8));
        }
        std::thread::sleep(Duration::from_millis(600));
    }
    stage.still();
    let most = MOST_AT_REST.load(Ordering::Relaxed) >> 20;
    println!("{test}: {most} MB of photos at once as the view stopped, with room for 192");
    // All that waited came at once, over what was left behind
    assert!(most <= 215, "{test}: {most} MB of photos at once, with room for 192");
}

/// Nor where the levels take longer to be drawn
#[test]
fn photos_past_the_room_settle_slowly() {
    let test = "others::photos_past_the_room_settle_slowly";
    super::close();
    let mut cards = Cards::new();
    let mut stage = Stage::open(&cards.fixture, true, None);
    settles(test, &mut stage, &mut cards, &[(400, 8.0, 128, [0, 250])]);
}

/// Those past the room are made smaller a few at a time, as hundreds at once
/// held up the view for frames, and all are
#[test]
fn photos_past_the_room_go_a_few_at_a_time() {
    let test = "others::photos_past_the_room_go_a_few_at_a_time";
    super::close();
    let mut cards = Cards::new();
    let group = cards.group(800, 0, GRAY, 0);
    cards.show(&[group]);
    let mut stage = Stage::open(&cards.fixture, true, None);
    let _budget = super::memory::Budget::of(24 << 20);
    let _no_time = Set::to(&MADE_SMALLER.no_time, true);
    MADE_SMALLER.most.store(0, Ordering::Relaxed);
    MADE_SMALLER.all.store(0, Ordering::Relaxed);
    let look = Others::look().moved(0.0, -700.0);
    stage.tab("others").send(&cards.page.whole(), |header| look.put(header));
    stage.still();
    let [most, all] = [&MADE_SMALLER.most, &MADE_SMALLER.all].map(|count| count.load(Ordering::Relaxed));
    println!("{test}: {all} made smaller, {most} at a time at most");
    if all < 100 || most > MADE_SMALLER_AT_ONCE {
        fail(test, &[], &format!("{all} photos were made smaller, {most} at a time at most"));
    }
}

/// Nor where finding them takes long, as with thousands of photos in view,
/// which each look for more began anew before any found by the last were made
/// smaller: they are while the rest still come, and it isn't looked for most
/// of the time
#[test]
fn photos_past_the_room_go_as_others_come() {
    let test = "others::photos_past_the_room_go_as_others_come";
    const COUNT: usize = 1200;
    const TAKES: u64 = 40;
    super::close();
    let mut cards = Cards::new();
    let first = cards.group(60, 0, GRAY, 9000);
    cards.show(&[first]);
    let mut stage = Stage::open(&cards.fixture, true, None);
    let look = Look::new(-10.0, -10.0, 0.4, (1600, 1000));
    // What's made for the first of any isn't waited for below
    stage.tab("first").send(&cards.page.whole(), |header| look.put(header));
    stage.still();
    let group = cards.group(COUNT, 0, GRAY, 0);
    cards.show(&[group]);
    let _budget = super::memory::Budget::of(24 << 20);
    let _slower = (Set::to(&PACE, 4), Set::to(&FIT_LOOKS[0], TAKES));
    MADE_SMALLER.all.store(0, Ordering::Relaxed);
    DECODED.lock().unwrap().replace(Vec::new());
    FIT_LOOKS[1].store(0, Ordering::Relaxed);
    let began = Instant::now();
    // As big as close up, then out to all of them
    stage.tab("others").send(&cards.page.whole(), |header| Look { scale: 3.2, ..look }.put(header));
    std::thread::sleep(Duration::from_millis(700));
    stage.look(look);
    while DECODED.lock().unwrap().as_ref().unwrap().len() < COUNT && began.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let (took, looks, made) = (began.elapsed(), FIT_LOOKS[1].load(Ordering::Relaxed), MADE_SMALLER.all.load(Ordering::Relaxed));
    stage.still();
    DECODED.lock().unwrap().take();
    let looking = looks as f64 * TAKES as f64 / took.as_secs_f64() / 1000.0;
    println!("{test}: {COUNT} came in {:.1} s, {looks} looks took {:.0} % of it, {made} made smaller meanwhile, {} in all", took.as_secs_f64(), looking * 100.0, MADE_SMALLER.all.load(Ordering::Relaxed));
    if looking > 0.3 || made < 50 {
        fail(test, &[], &format!("looking for photos to make smaller took {:.0} % of the time, and {made} were as the rest came", looking * 100.0));
    }
}

/// What's left of those let go of in Vello isn't freed on the render thread,
/// as the driver took up to a millisecond for each
#[test]
fn photos_past_the_room_are_freed_aside() {
    let test = "others::photos_past_the_room_are_freed_aside";
    super::close();
    let mut cards = Cards::new();
    let group = cards.group(400, 0, GRAY, 0);
    cards.show(&[group]);
    let mut stage = Stage::open(&cards.fixture, true, None);
    let _budget = super::memory::Budget::of(128 << 20);
    let aside = &super::super::super::vello::LET_GO_ASIDE;
    aside.store(0, Ordering::Relaxed);
    // Zoomed in, so most are drawn a part at a time
    let look = Look::new(-10.0, -10.0, 8.0, (1600, 1000));
    stage.tab("others").send(&cards.page.whole(), |header| look.put(header));
    stage.still();
    let freed = aside.load(Ordering::Relaxed);
    println!("{test}: {freed} freed aside");
    if freed < 450 {
        fail(test, &[], &format!("{freed} photos were freed aside"));
    }
}

/// More photos than fit Vello's atlas are drawn as fine as the view asks for at
/// rest, a part of it at a time, as where there's room for them all. Those
/// that never fit are left coarser, with nothing drawn for them again
#[test]
fn photos_are_as_fine_as_fits() {
    let test = "others::photos_are_as_fine_as_fits";
    let mut cards = Cards::new();
    let group = cards.group(200, 0, GRAY, 0);
    cards.show(&[group]);
    for (what, part) in [("on whole pixels", 0.0), ("between pixels", 0.4)] {
        // Half of them all over a tile, few enough for a slow processor
        let look = Look::new(-10.0, -10.0, 1.07, (524, 524)).on_pixels().moved(part, part);
        let at = |room: u64| {
            super::close();
            let _room = Set::to(&super::super::ATLAS_IN_TEST[0], room);
            let mut stage = Stage::open(&cards.fixture, true, None);
            stage.tab("photos").send(&cards.page.clone().whole(), |header| look.put(header));
            let shown = stage.still();
            let drawn = || super::super::DRAWN_IN_TEST[0].load(Ordering::Relaxed);
            let before = drawn();
            std::thread::sleep(Duration::from_millis(1500));
            (shown, drawn() - before)
        };
        let (all, tight, past) = (at(8192 * 8192), at(6 << 20), at(1 << 18));
        println!("{test} {what}: with room for a few {}, {} drawn at rest past it", past.0.apart(&all.0, 16), past.1);
        check(test, &tight.0, &format!("with room for all {what}"), &all.0, &SQUARES);
        if past.1 > 0 {
            fail(test, &[], &format!("{} views were drawn at rest {what}", past.1));
        }
    }
}

/// Zoomed out over more photos than there's room for and back in, the view
/// comes to rest, and draws nothing more: let go of as soon as part of a level
/// was drawn with them as fine as fits, they were had again for the next, and
/// all of it drawn again, for good
#[test]
fn photos_past_the_room_rest_zoomed_back() {
    let test = "others::photos_past_the_room_rest_zoomed_back";
    super::close();
    let cards = Others::new().cards;
    let mut stage = Stage::open(&cards.fixture, true, None);
    rests_zoomed_back(test, &mut stage, &cards);
}

/// Nor with thousands
#[test]
fn thousands_of_photos_rest_zoomed_back() {
    let test = "others::thousands_of_photos_rest_zoomed_back";
    super::close();
    let mut cards = Cards::new();
    let group = cards.group(3000, 0, GRAY, 0);
    cards.show(&[group]);
    let mut stage = Stage::open(&cards.fixture, true, None);
    let _budget = super::memory::Budget::of(128 << 20);
    rests_zoomed_back(test, &mut stage, &cards);
}

fn rests_zoomed_back(test: &str, stage: &mut Stage, cards: &Cards) {
    let look = Others::look().moved(0.3, 0.4);
    stage.tab("others").send(&cards.page.clone().whole(), |header| look.put(header));
    stage.still();
    for scale in [0.616, 0.246, 1.724] {
        stage.look(look.zoomed(scale));
        let began = Instant::now();
        stage.still();
        let took = began.elapsed();
        let drawn = || super::super::DRAWN_IN_TEST[0].load(Ordering::SeqCst) + TILES_DRAWN[0].load(Ordering::SeqCst);
        let before = drawn();
        std::thread::sleep(Duration::from_secs(3));
        let more = drawn() - before;
        println!("{test}: at {scale} still after {took:?}, then {more} drawn");
        if more > 0 {
            fail(test, &[], &format!("{more} views and tiles were drawn at rest at {scale}"));
        }
    }
}

/// Small photos left once most of those that came with them are gone take
/// about what they need, not nearly all of the memory they all did, a few in
/// each heap. Moved together, what they draw stays, and draws the same after
#[test]
fn photos_left_share_heaps() {
    share("others::photos_left_share_heaps", usize::MAX, super::super::super::committed::small_images);
}

/// And those in sheets fewer of those
#[test]
fn photos_left_share_sheets() {
    share("others::photos_left_share_sheets", 1 << 20, || {
        let (sheets, images) = super::super::super::sheets::held();
        // KB each takes, of which there's room for 108 in one
        (sheets << 10, images * 1024 / 108)
    });
}

fn share(test: &str, many: usize, small: fn() -> (usize, usize)) {
    let sheets = many < usize::MAX;
    let _many = Set::to(&super::super::MANY_SMALL_IN_TEST, many);
    let _placeholders = Set::to(&super::super::PLACEHOLDERS_IN_TEST, 1 << 10);
    let look = Look::new(-10.0, -10.0, 0.25, (1600, 1000));
    let mut cards = Cards::new();
    let group = cards.group(3000, 0, GRAY, 0);
    cards.show(&[group]);
    let all = cards.page.clone().whole();
    let few = cards.page.edit(&[group], |_, _, node| node.set_children(&node.children().into_iter().step_by(8).collect::<Vec<_>>()));
    let mut held = Vec::new();
    for gathers in [0, 1] {
        super::close();
        let _gathers = Set::to(&super::super::GATHERS, gathers);
        let moved = &super::super::GATHERED;
        moved.store(0, Ordering::SeqCst);
        let mut stage = Stage::open(&cards.fixture, true, None);
        stage.tab("photos").send(&all, |header| look.put(header));
        stage.still();
        let begun = Instant::now();
        while sheets && small().1 < 2700 * 1024 / 108 && begun.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let full = small();
        stage.send(&few, |header| look.put(header));
        let before = stage.still();
        // Till those kept in case they're needed again are let go, and the
        // heaps that leaves empty a second after
        let began = Instant::now();
        while small().1 > full.1 / 4 && began.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(100));
        }
        std::thread::sleep(Duration::from_secs(if sheets { 7 } else { 4 }));
        let left = small();
        let moved = moved.load(Ordering::SeqCst);
        println!("{test}: {} KB of heaps for {} KB of photos, then {} for {}, {moved} moved", full.0, full.1, left.0, left.1);
        check(test, &before, "once moved", &stage.still(), &Allow { most: 1, some: 0, line: 0 });
        let near = look.zoomed(1.3);
        stage.look(near);
        let shown = stage.still();
        stage.tab("opened").send(&cards.page.clone().whole(), |header| near.put(header));
        check(test, &shown.coarse(), "opened there", &stage.still().coarse(), &SQUARES);
        held.push((left, moved));
    }
    let [(apart, _), (together, moved)] = held[..] else { unreachable!() };
    assert!(apart.0 > apart.1 * 3, "{test}: {apart:?} KB as they're left, too little to say");
    // Eight sizes of them, each with a sheet that isn't full, and three more
    // sheets than that are left as they are
    assert!(moved > 0 && together.0 <= together.1 * 4 / 3 + (11 << 10), "{test}: {together:?} KB, {moved} moved");
}

/// Thousands of photos in view, each a few pixels wide, are kept smaller
/// than a few are, with nothing had again for it, and look the same: as they
/// were made smaller, opened anew, and zoomed in on
#[test]
fn thousands_of_photos_are_kept_smaller() {
    let test = "others::thousands_of_photos_are_kept_smaller";
    let look = Look::new(-10.0, -10.0, 0.05, (1600, 1000));
    let near = look.zoomed(30.0);
    let mut cards = Cards::new();
    let group = cards.group(3000, 0, GRAY, 0);
    cards.show(&[group]);
    let (mut held, mut pictures) = (Vec::<(usize, usize, (usize, usize))>::new(), Vec::new());
    for from in [usize::MAX, 16 << 20] {
        super::close();
        let _many = Set::to(&super::super::MANY_SMALL_IN_TEST, from);
        let mut stage = Stage::open(&cards.fixture, true, None);
        stage.tab("photos").send(&cards.page.clone().whole(), |header| look.put(header));
        stage.still();
        DECODED.lock().unwrap().replace(Vec::new());
        // With what's in sheets, KB each
        let small = || {
            let ((all, used), (sheets, _)) = (super::super::super::committed::small_images(), super::super::super::sheets::held());
            (all + (sheets << 10), used + (sheets << 10))
        };
        let full = small();
        // For those that came before there were that many to be made smaller,
        // once they've not been needed bigger for a while
        std::thread::sleep(Duration::from_secs(if from == usize::MAX { 8 } else { 14 }));
        // Longer where drawing's slow
        let began = Instant::now();
        while from != usize::MAX && small().0 * 3 >= held[0].0 * 2 && began.elapsed() < super::within(20) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let again = DECODED.lock().unwrap().take().unwrap().len();
        let left = small();
        println!("{test}: many from {} MB, {} KB for {} KB of photos, then {} for {}, {again} had again", from >> 20, full.0, full.1, left.0, left.1);
        held.push((left.0, again, super::super::super::sheets::held()));
        // Moved a little for all of it to be drawn again
        let moved = look.zoomed(1.1);
        stage.look(moved);
        pictures.push([stage.still(), {
            stage.look(near);
            stage.still()
        }]);
    }
    let [few, many] = &pictures[..] else { unreachable!() };
    for (what, few, many) in [("far out", &few[0], &many[0]), ("zoomed in", &few[1], &many[1])] {
        check(test, few, what, many, &SQUARES);
    }
    assert!(held[1].0 * 3 < held[0].0 * 2 && held[1].1 == 0, "{test}: {held:?} KB, and photos had again");
    // Each half as big, and no more kept for it than there's of it, but for
    // the last sheets, which aren't full
    let (sheets, images) = held[1].2;
    assert!(held[0].2 .1 == 0 && images >= 2000 && (sheets.saturating_sub(2) << 10) < images * 12, "{test}: {images} photos in {sheets} sheets of 1 MB");
}

/// Photos that share textures look as they do in their own, drawn by Vello
/// or by Skia, which has those it draws in their own again, and still do
/// after others came and went in their places
#[test]
fn photos_in_sheets_look_the_same() {
    use super::super::super::sheets;
    let test = "others::photos_in_sheets_look_the_same";
    let far = Look::new(-10.0, -10.0, 0.1, (1200, 800));
    // Few close up, whose own size is had in place of the small
    let looks = [far, far.zoomed(1.3), far.zoomed(20.0)];
    let mut cards = Cards::new();
    let group = cards.group(900, 0, GRAY, 0);
    cards.show(&[group]);
    let _many = Set::to(&super::super::MANY_SMALL_IN_TEST, 1 << 20);
    // How many are depends on the order they came in, fewer on a slow computer,
    // and the last sheets aren't full
    let enough = if super::software() { 400 } else { 500 };
    for vello in [true, false] {
        let mut pictures: Vec<Vec<super::picture::Picture>> = Vec::new();
        for none in [true, false] {
            super::close();
            let _none = Set::to(&sheets::NONE, none);
            let mut stage = Stage::open(&cards.fixture, vello, None);
            stage.tab("photos").send(&cards.page.clone().whole(), |header| far.put(header));
            stage.still();
            // Those that came before there were many are put in them at rest.
            // More than a quarter are small as they are, and always kept whole
            let begun = Instant::now();
            while vello && !none && sheets::held().1 <= enough && begun.elapsed() < super::within(20) {
                std::thread::sleep(Duration::from_millis(100));
            }
            // As a slow computer has it before it's drawn them all
            if !vello && !none {
                stage.sleep();
            }
            let (sheets, images) = sheets::held();
            println!("{test}: Vello {vello}, without {none}: {images} photos in {sheets} sheets");
            assert!(if none { sheets == 0 } else if vello { images > enough && sheets <= images / 40 + 2 } else { images < 200 }, "{test}: Vello {vello}, without {none}: {images} photos in {sheets} sheets");
            let mut drawn = Vec::new();
            // Longer apart than a place is kept for the GPU to be done with it
            for _ in 0..if none { 1 } else { 3 } {
                for look in looks {
                    stage.look(look);
                    drawn.push(stage.still());
                }
                std::thread::sleep(Duration::from_millis(1500));
            }
            pictures.push(drawn);
        }
        // Slower, it's back far out while those seen close up are still as big
        // as that took, of which Skia takes other texels
        let near = if super::software() && !vello { Allow { most: 48, ..SQUARES } } else { SQUARES };
        for (index, drawn) in pictures[1].iter().enumerate() {
            check(test, drawn, &format!("in textures of their own, Vello {vello}, look {}", index % 3), &pictures[0][index % 3], &near);
        }
    }
}

/// Photos seen close up go a few seconds after the view's left them, though
/// there's room and it never stops moving, and are as sharp once it's back
#[test]
fn photos_left_behind_go_on_the_move() {
    let test = "others::photos_left_behind_go_on_the_move";
    super::close();
    let mut cards = Cards::new();
    let group = cards.group(3000, 0, GRAY, 0);
    cards.show(&[group]);
    let mut stage = Stage::open(&cards.fixture, true, None);
    let look = Look::new(-10.0, -10.0, 8.0, (1600, 1000));
    stage.tab("photos").send(&cards.page.whole(), |header| look.put(header));
    let before = stage.still();
    let held = || super::super::stats().lock().unwrap().image_bytes >> 20;
    let one = held();
    // On and on through others, each in view for less than a second
    let (began, mut most, mut least) = (Instant::now(), 0, usize::MAX);
    let mut last = look;
    while began.elapsed() < Duration::from_secs(16) {
        let at = began.elapsed().as_secs_f64();
        last = look.moved(((at * 0.7).sin() + 1.0) * 400.0, (at / 16.0) * 400.0);
        stage.look(last);
        std::thread::sleep(Duration::from_millis(12));
        most = most.max(held());
        // What the first view and those on the way past it took is gone
        if at > 10.0 {
            least = least.min(held());
        }
    }
    stage.look(last);
    stage.still();
    std::thread::sleep(Duration::from_secs(7));
    let after = held();
    stage.look(look);
    let back = stage.still();
    println!("{test}: {one} MB in one view, {least} to {most} MB moving, {after} MB 7 s after");
    check(test, &before, "back", &back, &SQUARES);
    // Most is copies as small as they're kept, which stay, and what one view
    // takes, some of it only just drawn as it began
    assert!(least <= 140 && after <= 140, "{test}: {least} MB of photos are kept moving and {after} MB 7 s after, {one} MB as it began");
}

/// Photos around the view go once the tiles there are drawn, where there's no
/// room for them: they took several times what's in view, for as long as it
/// rested. What's drawn with them stays as sharp as the view moves on to it,
/// and few are had again for it
#[test]
fn photos_around_the_view_go_once_drawn() {
    let test = "others::photos_around_the_view_go_once_drawn";
    let _budget = super::memory::Budget::of(16 << 20);
    let look = Look::new(400.0, 300.0, 6.0, (1600, 1000)).on_pixels();
    let held = || super::super::stats().lock().unwrap().image_bytes >> 20;
    let there = look.moved(150.0, 0.0).on_pixels();
    let fresh = photos(3000, there).1.still();
    let (_cards, mut stage) = photos(3000, look);
    let (began, mut most) = (Instant::now(), 0);
    let done = std::sync::atomic::AtomicBool::new(false);
    let opened = std::thread::scope(|scope| {
        let watch = scope.spawn(|| {
            let mut most = 0;
            while !done.load(Ordering::Relaxed) {
                most = most.max(held());
                std::thread::sleep(Duration::from_millis(5));
            }
            most
        });
        let opened = stage.still();
        done.store(true, Ordering::Relaxed);
        most = most.max(watch.join().unwrap());
        opened
    });
    let took = began.elapsed();
    let rest = Instant::now();
    std::thread::sleep(Duration::from_millis(1500));
    let rested = held();
    DECODED.lock().unwrap().replace(Vec::new());
    for step in 1..=150 {
        stage.look(look.moved(step as f64, 0.0).on_pixels());
        std::thread::sleep(Duration::from_millis(12));
        most = most.max(held());
    }
    stage.look(there);
    let shown = stage.still();
    // Those out of view for long go, and are had again as they're drawn. None
    // are yet, but where a slow computer takes longer
    let most_again = 10 + 40 * (rest.elapsed().as_secs() / super::super::UNSEEN_FOR.as_secs()) as usize;
    let decoded = DECODED.lock().unwrap().take().unwrap();
    let mut widest: HashMap<&str, u32> = HashMap::default();
    let again = decoded.iter().filter(|(key, side, ..)| widest.insert(key, (*side).max(widest.get(key.as_str()).copied().unwrap_or(0))).is_some_and(|had| had >= *side)).count();
    println!("{test}: {rested} MB at rest {took:.1?} after opening, {most} MB at most, {} had moving on and {again} of them again", decoded.len());
    // 840 MB at rest and 917 at most when those around it stayed
    assert!(rested <= 350 && most <= 720 && again <= most_again, "{test}: {rested} MB at rest, {most} MB at most, {again} had again of {most_again} at most");
    check(test, &shown, "moved on to", &fresh, &SQUARES);
    stage.look(look);
    check(test, &stage.still(), "back", &opened, &SQUARES);
}

/// Nor are tiles drawn as fine as fits over and over where their photos are
/// let go of and had again for any other reason, but every few seconds, for
/// them not to stay coarser
#[test]
fn finer_only_so_many_times() {
    let test = "others::finer_only_so_many_times";
    super::close();
    let _room = Set::to(&super::super::ATLAS_IN_TEST[0], 6 << 20);
    let mut cards = Cards::new();
    let group = cards.group(200, 0, GRAY, 0);
    cards.show(&[group]);
    let look = Look::new(-10.0, -10.0, 1.07, (524, 524)).on_pixels();
    let mut stage = Stage::open(&cards.fixture, true, None);
    stage.tab("photos").send(&cards.page.clone().whole(), |header| look.put(header));
    stage.still();
    let begun = &super::super::FINER_BEGUN;
    let first = begun.swap(0, Ordering::Relaxed);
    let mut shown = Vec::new();
    let began = Instant::now();
    for _ in 0..FINER_TIMES + 3 {
        stage.lessen();
        stage.come(f64::INFINITY);
        // For what's drawn with them to be drawn again
        stage.sharpen(look, &[[0.0, 0.0, 524.0, 524.0]]);
        stage.still();
        shown.push(begun.load(Ordering::Relaxed));
    }
    println!("{test}: a tile begun {first} times opened, then {shown:?} as its photos came again and again");
    let most = FINER_TIMES + began.elapsed().as_secs() as u32 / FINER_AGAIN.as_secs() as u32;
    if first == 0 || shown[0] == 0 || !(FINER_TIMES + 1..=most).contains(&begun.load(Ordering::Relaxed)) {
        fail(test, &[], &format!("a tile was begun {first} times opened, then {shown:?}"));
    }
}

/// Vello's atlas has this much room while it's held, however the test ends
struct Room(u64);

impl Room {
    fn of(pixels: u64) -> Room {
        Room(ATLAS_IN_TEST[0].swap(pixels, Ordering::Relaxed))
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        ATLAS_IN_TEST[0].store(self.0, Ordering::Relaxed);
    }
}

/// `count` cards with photos no other has, opened at `look`
fn photos(count: usize, look: Look) -> (Cards, Stage) {
    super::close();
    let mut cards = Cards::new();
    let group = cards.group(count, 0, GRAY, 0);
    cards.show(&[group]);
    let mut stage = Stage::open(&cards.fixture, true, None);
    stage.tab("photos").send(&cards.page.clone().whole(), |header| look.put(header));
    (cards, stage)
}

/// A part of a tile drawn as fine as fits that Vello ran out of room for is
/// drawn again with the room it needs, not left coarse
#[test]
fn as_fine_where_vello_ran_out_of_room() {
    let test = "others::as_fine_where_vello_ran_out_of_room";
    let look = Look::new(-10.0, -10.0, 1.07, (1060, 1060)).on_pixels();
    let all = photos(400, look).1.still();
    let _room = Room::of(12 << 20);
    let (cards, mut stage) = photos(400, look);
    stage.still();
    // With all its photos there, as any that come have it drawn again
    NO_ROOM_IN_TEST.store(6, Ordering::Relaxed);
    stage.tab("again").send(&cards.page.clone().whole(), |header| look.put(header));
    let shown = stage.still();
    assert_eq!(NO_ROOM_IN_TEST.swap(0, Ordering::Relaxed), 0, "{test}: none ran out");
    check(test, &shown, "with room for all", &all, &SQUARES);
}

/// After hundreds of edits here and there, as the view rests, pans and zooms,
/// it's as opened like that, and holds no more than after some
#[test]
fn ends_as_opened_after_hundreds() {
    let test = "others::ends_as_opened_after_hundreds";
    super::close();
    let mut others = Others::new();
    let mut stage = Stage::open(&others.cards.fixture, true, None);
    let look = Others::look();
    stage.tab("others").send(&others.cards.page.whole(), |header| look.put(header));
    stage.still();
    let places = [(look, "in view"), (look.moved(120.0, 700.0), "panned"), (look.zoomed(0.3), "zoomed out"), (look.zoomed(2.0), "zoomed in")];
    let mut held = Vec::new();
    for _ in 0..10 {
        for step in 0..60 {
            // Rests, pans there and back, then zooms there and back
            let way = (step % 20) as f64 / 20.0;
            let there = 1.0 - (2.0 * way - 1.0).abs();
            let at = match step / 20 {
                0 => look,
                1 => look.moved(there * 300.0, there * 900.0),
                _ => look.zoomed(2f64.powf(-2.5 * there)),
            };
            let (kind, seen) = (KINDS[others.random.below(5)], others.random.below(2) == 0);
            let sent = others.change(kind, seen);
            stage.send(&sent, |header| at.put(header));
            std::thread::sleep(Duration::from_millis(12));
        }
        stage.look(look);
        stage.now();
        let mut sizes = stage.sizes();
        sizes.push(("KB of the GPU", gpu_used() as usize >> 10));
        held.push(sizes);
    }
    assert_eq!(stage.refused(), 0);
    let shown = places.map(|(at, _)| {
        stage.look(at);
        stage.still().coarse()
    });
    stage.tab("opened").send(&others.cards.page.clone().whole(), |header| look.put(header));
    for ((at, what), shown) in places.into_iter().zip(shown) {
        stage.look(at);
        check(test, &shown, what, &stage.still().coarse(), &SQUARES);
    }
    for (name, _) in &held[9] {
        let each: Vec<usize> = held.iter().map(|round| round.iter().find(|(other, _)| other == name).map_or(0, |(_, count)| *count)).collect();
        if each.iter().any(|count| *count != each[0]) {
            println!("  {name:20} {each:?}");
        }
    }
}

/// How long the window stands still while the view moves and others edit,
/// against no edits: timings, for `--quiet`
#[test]
#[ignore]
fn moves_beside_edits() {
    super::close();
    let mut others = Others::new();
    let mut stage = Stage::open(&others.cards.fixture, true, None);
    let look = Others::look();
    stage.tab("others").send(&others.cards.page.whole(), |header| look.put(header));
    stage.still();
    for zooms in [false, true] {
        for every in [None, Some(1000), Some(200), None, Some(1000), Some(200)] {
            stage.look(look);
            stage.still();
            SHOWN.lock().unwrap().replace(Vec::new());
            COARSE_SHOWN.lock().unwrap().replace(Vec::new());
            let (began, mut edited) = (Instant::now(), 0);
            let mut frame = 0;
            while began.elapsed() < Duration::from_secs(6) {
                let at = began.elapsed().as_secs_f64();
                let there = (1.0 - (at * std::f64::consts::PI / 3.0).cos()) / 2.0;
                let at_look = if zooms { look.zoomed(2f64.powf(-3.0 * there)) } else { look.moved(200.0 * there, 1800.0 * there) };
                match every {
                    Some(every) if at * 1000.0 > (edited * every) as f64 => {
                        edited += 1;
                        let kind = KINDS[others.random.below(5)];
                        let sent = others.change(kind, edited % 2 == 0);
                        stage.send(&sent, |header| at_look.put(header));
                    }
                    _ => stage.look(at_look),
                }
                frame += 1;
                std::thread::sleep((began + Duration::from_micros(8333) * frame).saturating_duration_since(Instant::now()));
            }
            let shown = SHOWN.lock().unwrap().take().unwrap_or_default();
            let coarse = COARSE_SHOWN.lock().unwrap().take().unwrap_or_default();
            let mut gaps: Vec<f64> = shown.windows(2).map(|two| (two[1].0 - two[0].0).as_secs_f64() * 1000.0).collect();
            gaps.sort_by(f64::total_cmp);
            let of = |share: f64| gaps.get((gaps.len() as f64 * share) as usize).copied().unwrap_or(0.0);
            let mean = |of: fn(&(Instant, f64, f64)) -> f64| coarse.iter().map(of).sum::<f64>() / coarse.len().max(1) as f64;
            println!(
                "{} edits every {every:?} ms: {} frames, apart {:.1} half the time, {:.1} at 99%, {:.1} most; coarser {:.2} halvings, blank {:.3} on average, {:.3} most",
                if zooms { "zooming" } else { "panning" },
                shown.len(),
                of(0.5),
                of(0.99),
                gaps.last().unwrap_or(&0.0),
                mean(|one| one.1),
                mean(|one| one.2),
                coarse.iter().map(|one| one.2).fold(0.0, f64::max)
            );
        }
    }
}

/// What each edit costs, `LIGMA_VISUAL_KINDS="moved typed"` some of them
#[test]
#[ignore]
fn costs() {
    const EDITS: usize = 8;
    let every = Duration::from_millis(std::env::var("LIGMA_VISUAL_EVERY").ok().and_then(|every| every.parse().ok()).unwrap_or(1000));
    let kinds = std::env::var("LIGMA_VISUAL_KINDS").unwrap_or("none moved typed recolored added deleted".into());
    super::close();
    let mut others = Others::new();
    let mut stage = Stage::open(&others.cards.fixture, true, None);
    let look = Others::look();
    stage.tab("others").send(&others.cards.page.whole(), |header| look.put(header));
    stage.still();
    let all = (look.size.0 * look.size.1) as f64;
    for kind in kinds.split(' ') {
        for seen in [false, true] {
            std::thread::sleep(Duration::from_millis(4500));
            PASSES.lock().unwrap().replace(Vec::new());
            SHOWN.lock().unwrap().replace(Vec::new());
            let (before, cpu, by) = (work(), cpu_time(), threads());
            let mut next = Instant::now();
            for _ in 0..EDITS {
                if kind != "none" {
                    let sent = others.change(kind, seen);
                    stage.send(&sent, |header| look.put(header));
                }
                next += every;
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
            }
            let (after, took, now) = (work(), cpu_time() - cpu, threads());
            let passes: Vec<Timed> = PASSES.lock().unwrap().take().unwrap_or_default();
            let shown = SHOWN.lock().unwrap().take().unwrap_or_default().len();
            let each = |count: usize| count as f64 / EDITS as f64;
            let work: [f64; 4] = std::array::from_fn(|at| each(after[at] - before[at]));
            let mut by: Vec<(f64, String)> = now.into_iter().map(|(name, took)| ((took - by.get(&name).unwrap_or(&0.0)) * 1000.0 / EDITS as f64, name)).filter(|(took, _)| *took > 0.1).collect();
            by.sort_by(|a, b| b.0.total_cmp(&a.0));
            println!("== {kind} {}", if seen { "in view" } else { "out of view" });
            println!("  each: {:.1} tiles, {:.0} encoded, {:.0} drawn, {:.2} views' pixels, {:.1} frames, {:.1} ms of the processor, {} MB", work[0], work[1], work[2], work[3] / all, each(shown), took * 1000.0 / EDITS as f64, gpu_used() >> 20);
            println!("  threads: {}", by.iter().take(6).map(|(took, name)| format!("{name} {took:.1}")).collect::<Vec<_>>().join(", "));
            let mut threads: BTreeMap<&str, usize> = BTreeMap::new();
            let mut steps: BTreeMap<&str, f64> = BTreeMap::new();
            for pass in &passes {
                *threads.entry(pass.thread.as_ref()).or_default() += 1;
                pass.steps.iter().filter(|_| pass.thread == "native-render").for_each(|(name, took)| *steps.entry(name).or_default() += took.as_secs_f64() * 1000.0 / EDITS as f64);
            }
            let mut steps: Vec<_> = steps.into_iter().collect();
            steps.sort_by(|a, b| b.1.total_cmp(&a.1));
            println!("  passes each: {}", threads.iter().map(|(name, count)| format!("{name} {:.1}", each(*count))).collect::<Vec<_>>().join(", "));
            println!("  steps: {}", steps.iter().take(8).map(|(name, took)| format!("{name} {took:.2}")).collect::<Vec<_>>().join(", "));
            let sizes: Vec<String> = stage.sizes().iter().filter(|(_, count)| *count > 0).map(|(name, count)| format!("{name} {count}")).collect();
            println!("  holds: {}", sizes.join(", "));
        }
    }
    assert_eq!(stage.refused(), 0);
}

/// Most of the view drawn again at once, with more photos than fit Vello's
/// atlas as fine, is as fine again at rest
#[test]
fn as_fine_once_most_is_drawn_again() {
    let test = "others::as_fine_once_most_is_drawn_again";
    for (what, part) in [("on whole pixels", 0.0), ("between pixels", 0.4)] {
        let look = Look::new(-10.0, -10.0, 1.07, (524, 524)).on_pixels().moved(part, part);
        let _room = Set::to(&super::super::ATLAS_IN_TEST[0], 6 << 20);
        let (_cards, stage) = photos(200, look);
        let before = stage.still();
        stage.soil(look, &[[0.0, 0.0, 524.0, 524.0]]);
        check(test, &stage.still(), &format!("before {what}"), &before, &SQUARES);
    }
}

/// Photos that come sharper while the view's still are drawn again where they
/// are alone, not with all of the view, and it looks as if drawn whole
#[test]
fn photos_that_come_are_drawn_alone() {
    let test = "others::photos_that_come_are_drawn_alone";
    super::close();
    // Off whole pixels, which it's drawn whole at rest for
    let look = Look::new(-10.3, -10.4, 1.0, (1600, 1000));
    let (_cards, stage) = photos(400, look);
    let before = stage.still();
    let parts = || super::super::PARTS_DRAWN.load(Ordering::Relaxed);
    let (was, pixels) = (parts(), super::super::WORK[2].load(Ordering::Relaxed));
    assert!(was > 0, "{test}: never drawn whole at rest");
    const TIMES: usize = 12;
    for time in 0..TIMES {
        let at = [60.0 + 110.0 * time as f64, 300.0];
        stage.sharpen(look, &[[at[0], at[1], 40.0, 40.0]]);
        stage.rest(Till::Still);
    }
    let drawn = (super::super::WORK[2].load(Ordering::Relaxed) - pixels) / TIMES;
    println!("{test}: {was} parts at first, {} more, {drawn} pixels each", parts() - was);
    assert_eq!(parts(), was, "{test}: all of it drawn again");
    assert!(drawn > 0 && drawn < 1600 * 1000 / 4, "{test}: {drawn} pixels drawn for each");
    check(test, &stage.still(), "once they came", &before, &SQUARES);
}
