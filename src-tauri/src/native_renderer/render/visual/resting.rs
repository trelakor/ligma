//! What a view at rest between whole pixels shows

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::super::pace::{self, HELD_TO};
use super::super::{EXACT_DRAWN, FITS, FITS_ALWAYS, NO_SLICE, PAN_STILL, SEEMS_SLOW, SLICES, TILE};
use super::bursts::{Cards, ACROSS, APART, GRAY};
use super::open;
use super::picture::Picture;
use super::resized::Editing;
use super::stage::{Look, Stage, Till, DECODED};
use super::Set;

const SIZE: (u32, u32) = (900, 500);
/// Cards' edges are between whole pixels at it, wherever the view is
const SCALE: f64 = 0.61;

/// Opened at `look`
fn stage(vello: bool, look: Look) -> Stage {
    super::close();
    let mut cards = Cards::new();
    let group = cards.group(300, 0, GRAY, 0);
    cards.show(&[group]);
    let mut stage = Stage::open(&cards.fixture, vello, None);
    stage.tab("resting").send(&cards.page.whole(), |header| look.put(header));
    stage.still();
    stage
}

/// How many exact tiles Skia drew, and slices of them
fn drawn() -> [usize; 2] {
    [&EXACT_DRAWN, &SLICES[0]].map(|count| count.load(Ordering::Relaxed))
}

/// How many of the cards' left edges are over more than the pixel they're in,
/// of how many
fn soft(shown: &Picture, look: Look) -> (usize, usize) {
    let at = |x: f64, y: f64| shown.at(x as u32, y as u32);
    let (mut soft, mut edges) = (0, 0);
    for row in 0..12 {
        for column in 0..ACROSS {
            let [x, y] = [(column as f64 * APART as f64 - look.x) * SCALE, (row as f64 * APART as f64 + 4.0 - look.y) * SCALE];
            if x < 4.0 || y < 4.0 || x > SIZE.0 as f64 - 8.0 || y > SIZE.1 as f64 - 8.0 {
                continue;
            }
            edges += 1;
            let off = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 3);
            soft += (off(at(x - 1.0, y), at(x - 3.0, y)) || off(at(x + 1.0, y), at(x + 2.0, y))) as usize;
        }
    }
    (soft, edges)
}

/// Where Skia draws, it's drawn from there, once each tile in view, and nothing after
#[test]
fn sharp_between_pixels() {
    let whole = Look::new(-20.0, -20.0, SCALE, SIZE).on_pixels();
    let mut stage = stage(false, whole);
    let before = drawn();
    // On whole pixels it's all as it's to stay
    stage.look(whole.moved(3.0, 2.0));
    let shown = stage.still();
    assert_eq!(soft(&shown, whole.moved(3.0, 2.0)).0, 0);
    assert_eq!(drawn(), before, "drawn again on whole pixels");
    let look = whole.moved(3.37, 2.71);
    stage.look(look);
    let (moved, edges) = soft(&stage.now(), look);
    let (rested, _) = soft(&stage.still(), look);
    println!("edges soft: {moved} of {edges} as it's moved, {rested} at rest");
    assert!(edges > 100 && moved > edges / 2, "{moved} of {edges}");
    assert_eq!(rested, 0, "of {edges}");
    let once = drawn()[0] - before[0];
    let most = (SIZE.0 as usize).div_ceil(TILE as usize) + 1;
    assert!(once <= most * most, "{once} tiles drawn again for a view of {most} by {most} at most");
    // Nor after, whatever has it looked at again, nor once it's moved by
    // whole pixels
    for moves in 0..3 {
        std::thread::sleep(Duration::from_millis(500));
        stage.look(look.moved(moves as f64, 0.0));
        let shown = stage.still();
        assert_eq!(soft(&shown, look.moved(moves as f64, 0.0)).0, 0);
    }
    assert_eq!(drawn()[0] - before[0], once, "drawn again once it's sharp");
}

/// Where the view ends just where a tile does, as anywhere else
#[test]
fn sharp_to_the_edge_of_a_tile() {
    // The view's drawn 2 pixels wider than it is
    let [x, y] = [(SIZE.0, 2), (SIZE.1, 1)].map(|(size, tiles)| (tiles * TILE - 2 - size as i32) as f64 / SCALE);
    let whole = Look::new(x, y, SCALE, SIZE);
    let mut stage = stage(true, whole.moved(-9.0, 0.0));
    let look = whole.moved(0.37, 0.41);
    stage.look(look);
    let (soft, edges) = soft(&stage.still(), look);
    println!("edges soft: {soft} of {edges}");
    assert!(edges > 60);
    assert_eq!(soft, 0, "of {edges}");
}

/// Where Skia draws, each slice is drawn before the next is sent, or a pan
/// begun meanwhile would wait for all that's sent
#[test]
fn one_slice_at_a_time() {
    let whole = Look::new(-20.0, -20.0, SCALE, SIZE).on_pixels();
    let mut stage = stage(false, whole);
    let counted = || SLICES.each_ref().map(|count| count.load(Ordering::Relaxed));
    NO_SLICE.store(true, Ordering::Relaxed);
    let before = counted();
    stage.look(whole.zoomed(SCALE * 1.31));
    stage.still();
    NO_SLICE.store(false, Ordering::Relaxed);
    let [slices, ahead] = [0, 1].map(|at| counted()[at] - before[at]);
    println!("{slices} slices, {ahead} sent before the last was drawn");
    assert!(slices > 3, "{slices} slices");
    assert_eq!(ahead, 0, "of {slices}");
}

/// Nor is what a window made wider shows past where it ended
#[test]
fn sharp_in_a_window_made_bigger() {
    let look = Look::new(-20.0, -20.0, SCALE, SIZE).on_pixels().moved(0.37, 0.41);
    // With all its photos there, as any that come have all of it drawn again
    let mut stage = stage(true, look.moved(-9.0, 0.0));
    stage.look(Look { size: (SIZE.0 - 503, SIZE.1 - 277), ..look });
    stage.still();
    stage.look(look);
    let (soft, edges) = soft(&stage.still(), look);
    println!("edges soft: {soft} of {edges}");
    assert!(edges > 60);
    assert_eq!(soft, 0, "of {edges}");
}

/// However long each picture seems to take, as others drawing have them wait,
/// a tile's done in so many slices
#[test]
fn ends_however_slow() {
    let whole = Look::new(-20.0, -20.0, SCALE, SIZE).on_pixels();
    let mut stage = stage(false, whole);
    let counted = || SLICES[0].load(Ordering::Relaxed);
    for held in [&NO_SLICE, &SEEMS_SLOW] {
        held.store(true, Ordering::Relaxed);
    }
    let before = counted();
    stage.look(whole.zoomed(SCALE * 1.31));
    stage.still();
    for held in [&NO_SLICE, &SEEMS_SLOW] {
        held.store(false, Ordering::Relaxed);
    }
    let slices = counted() - before;
    let tiles = (SIZE.0 as usize).div_ceil(TILE as usize) + 1;
    let tiles = tiles * ((SIZE.1 as usize).div_ceil(TILE as usize) + 1);
    println!("{slices} slices of {tiles} tiles at most");
    assert!(slices > 3 && slices <= tiles * (pace::SLICES + 1), "{slices} slices of {tiles} tiles at most");
}

/// More photos in view than images may take aren't had again and again: as one
/// came, those drawn with it were made small till that was recorded again, and
/// asked for again then, for a minute or without end where drawing is slow
#[test]
fn photos_over_the_budget() {
    let whole = Look::new(-20.0, -20.0, SCALE, SIZE).on_pixels();
    // A slow computer has made most of them small by then, as they may take no
    // more, and each is had bigger for the zoom
    zoomed_over_the_budget(stage(false, whole), whole, 300);
}

/// Nor where they're gone over before any of them is drawn at the zoom the
/// view's gone to, when nothing said they're needed there
#[test]
fn photos_over_the_budget_not_drawn_yet() {
    let whole = Look::new(-20.0, -20.0, SCALE, SIZE).on_pixels();
    let mut stage = stage(false, whole.zoomed(SCALE * 0.9));
    // Drawn with all its photos there
    stage.look(whole);
    stage.still();
    let _always = Set::to(&FITS_ALWAYS, true);
    // 14 are at best, and up to 46 were before, though not each time. A slow
    // computer has more of them made small by then, as above
    zoomed_over_the_budget(stage, whole, if super::software() { 300 } else { 20 });
}

fn zoomed_over_the_budget(mut stage: Stage, whole: Look, most: usize) {
    let _slow = [&NO_SLICE, &SEEMS_SLOW].map(|held| Set::to(held, true));
    let asked = stage.images.asked.load(Ordering::SeqCst);
    DECODED.lock().unwrap().replace(Vec::new());
    stage.look(whole.zoomed(SCALE * 1.31));
    stage.rest(Till::Still);
    let asked = stage.images.asked.load(Ordering::SeqCst) - asked;
    let mut times: std::collections::HashMap<String, usize> = Default::default();
    for (key, ..) in DECODED.lock().unwrap().take().unwrap() {
        *times.entry(key).or_default() += 1;
    }
    let again = times.values().max().copied().unwrap_or(0);
    println!("{asked} asked for, one {again} times");
    assert!(asked <= most && again <= 2, "{asked} photos of 300 asked for again, one {again} times");
}

/// Images are gone over for ones to let go of as the view moves, not each
/// second of a drag that leaves it where it is
#[test]
fn images_left_alone_in_a_drag() {
    let look = Look::new(-20.0, -20.0, SCALE, SIZE).on_pixels();
    super::close();
    let mut cards = Cards::new();
    let group = cards.group(60, 0, GRAY, 0);
    cards.show(&[group]);
    let mut stage = Stage::open(&cards.fixture, true, None);
    stage.tab("images in a drag").send(&cards.page.whole(), |header| look.put(header));
    stage.still();
    let page = &mut cards.page;
    let card = page.ids().into_iter().find(|&id| page.node(id).op() == "STATIC_TRANSFORM_BINDING").expect("a card");
    let mut x = 0.0;
    let mut drag = |stage: &mut Stage, look: Look, fits: usize| {
        let (began, before) = (Instant::now(), FITS.load(Ordering::SeqCst));
        while began.elapsed() < Duration::from_millis(3500) {
            x = (x + 5.0) % 90.0;
            stage.send(&page.edit(&[card], |_, _, node| node.put((x, 60.0))), |header| look.put(header));
            stage.now();
            if FITS.load(Ordering::SeqCst) - before > fits {
                break;
            }
        }
        FITS.load(Ordering::SeqCst) - before
    };
    // One for how it was opened
    let still = drag(&mut stage, look, 1);
    let moved = drag(&mut stage, look.moved(30.0, 0.0), 0);
    println!("gone over {still} times with the view still, {moved} once it moved");
    assert!(still <= 1, "gone over {still} times with the view still");
    assert!(moved > 0, "not gone over once the view moved");
}

/// A view drawn a part at a time is begun again where an edit's come since it
/// was, not while one's only said to be going on, as tests do for as long as
/// they take: it was begun again after each part then, and never done. In the
/// app an edit's as long ago as it is, so either comes to the same
#[test]
fn drawn_in_parts_though_still_edited() {
    let look = Look::new(-20.0, -20.0, SCALE, SIZE).on_pixels();
    let between = look.moved(0.37, 0.41);
    super::close();
    let mut cards = Cards::new();
    let group = cards.group(300, 0, GRAY, 0);
    cards.show(&[group]);
    let mut stage = Stage::open(&cards.fixture, true, None);
    // On whole pixels first, where tiles are all there is of it, as edits are
    // drawn into a view drawn whole where there is one
    let mut open = |stage: &mut Stage, name: &str| {
        stage.tab(name).send(&cards.page.whole(), |header| look.put(header));
        stage.still();
    };
    open(&mut stage, "at rest");
    stage.look(between);
    let drawn = stage.still();
    open(&mut stage, "still edited");
    // Opening it isn't an edit, so it's as if the last was before
    let _editing = Editing::since(Instant::now() - Duration::from_secs(60));
    stage.look(between);
    let began = Instant::now();
    while stage.shown().rgba != drawn.rgba {
        assert!(began.elapsed() < Duration::from_secs(10), "never drawn between whole pixels while it's edited");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A pan begun while it's drawn has it wait, and is of the tiles there are
#[test]
fn stops_for_a_pan() {
    let whole = Look::new(-20.0, -20.0, SCALE, SIZE).on_pixels();
    let mut stage = stage(false, whole);
    let look = whole.moved(0.4, 0.6);
    NO_SLICE.store(true, Ordering::Relaxed);
    let before = drawn();
    stage.look(look);
    let since = Instant::now();
    while drawn()[1] < before[1] + 3 && since.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let begun = drawn();
    assert!(begun[1] > before[1], "nothing's drawn at rest");
    let mut looked = Instant::now();
    stage.look(look.moved(0.3, 0.1));
    stage.now();
    let mut stopped = drawn();
    // A slow computer can hold this up for as long as a pan takes to end, and
    // it's then right to draw: only looks that came sooner are of a pan
    let (mut panned, mut held_up, mut steps) = (0, 0, 0);
    while panned < 19 && steps < 200 {
        std::thread::sleep(Duration::from_millis(16));
        steps += 1;
        let next = Instant::now();
        stage.look(look.moved(0.3 + (steps % 20) as f64 * 0.2, 0.1));
        stage.now();
        let now = drawn();
        if looked.elapsed() < PAN_STILL {
            assert_eq!(now, stopped, "drawn while it pans");
            panned += 1;
        } else {
            held_up += 1;
        }
        (looked, stopped) = (next, now);
    }
    stage.look(look.moved(4.1, 0.1));
    let shown = stage.still();
    NO_SLICE.store(false, Ordering::Relaxed);
    println!("slices: {} before the pan, none in {panned} looks of it, {held_up} held up", begun[1] - before[1]);
    assert!(panned >= 19, "only {panned} looks of {steps} came as fast as a pan's");
    assert_eq!(soft(&shown, look.moved(4.1, 0.1)).0, 0);
}

/// However little of it's drawn at once, a strip of a picture at the least,
/// it's the same but for a few levels of a blur, which Skia draws from where
/// it's clipped, as it does in each tile
#[test]
fn strips_are_as_one() {
    for scene in ["photos", "shadows", "blurs", "textures", "masks", "glass", "blends"] {
        open(&format!("scenes/{scene}"), false, |open| {
            let look = Look::new(0.0, 0.0, 0.487, (400, 351));
            let counted = || SLICES[0].load(Ordering::Relaxed);
            let [whole, strips] = [pace::ALL, 1].map(|most| {
                HELD_TO.store(most, Ordering::Relaxed);
                let before = counted();
                open.stage.forget();
                let shown = open.start(look).still();
                HELD_TO.store(0, Ordering::Relaxed);
                (shown, counted() - before)
            });
            let apart = strips.0.apart(&whole.0, 4);
            println!("{scene}: {} slices or {}, {apart}", whole.1, strips.1);
            assert!(strips.1 > whole.1, "{scene}: {} slices or {}", whole.1, strips.1);
            // One of a texture's on the line between two may tip either way
            assert!(apart.pixels <= 5, "{scene}: {apart}");
        });
    }
}
