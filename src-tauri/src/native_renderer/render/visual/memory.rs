//! What's let go of once it's of no more use, as Ligma's left open all day

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use crate::native_renderer::fast::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::{Common::*, *}};

use skia_safe::{Color4f, Paint, PaintStyle, Path, PathBuilder, Picture, PictureRecorder, Point, Rect};

use super::super::super::broken_images;
use super::super::super::committed;
use super::super::super::effect_host::{Host, MOST};
use super::super::super::effects::{self, HELD_RUNNING, HELD_TIMES, HOSTS};
use super::super::super::overlay::{self, Decoder};
use super::super::super::present::{Device, CACHED, COARSE_SHOWN, SHOWN};
use super::super::super::rt::{Schema, Value};
use super::super::super::run;
use super::super::super::stats;
use super::super::super::tree::{Frame, Tree};
use super::super::super::vello::{gpus, luid, queue_of, Encoder, Paths, HELD};
use super::super::{Gpu, EFFECTS_RUN, HOLDS, IMAGES_BUDGET, IMAGES_BUDGET_IN_TEST, INPUTS_HELD, LATER_HELD, LEVELS_DRAWN, PLACEHOLDERS_IN_TEST, UNUSED_MOST, UPLOADED_HERE, VELLO_PACE};
use super::page::{Fields, Page};
use super::stage::{Till, BUSY, DECODED};
use super::{check, data, fail, near, open, within, Allow, Fixture, Look, Set, SAMPLED};

/// Bytes it may keep once nothing's drawn, as its atlases and what it
/// uploads through stay
const LEFT: usize = 8 << 20;

/// The outline of something big with many curves, which Skia draws by the
/// processor into a mask
fn big() -> Path {
    let mut path = PathBuilder::new();
    let at = |step: usize, reach: f32| {
        let angle = step as f32 / 120.0 * std::f32::consts::TAU;
        Point::new(300.0 + angle.cos() * reach, 260.0 + angle.sin() * reach)
    };
    path.move_to(at(0, 250.0));
    for step in 0..120 {
        path.cubic_to(at(step, 180.0), at(step + 1, 270.0), at(step + 1, if step % 2 == 0 { 210.0 } else { 250.0 }));
    }
    path.close();
    path.detach()
}

/// As at another zoom, each of which has outlines of its own
fn zoomed(drawn: Picture, scale: f32) -> Picture {
    let mut recorder = PictureRecorder::new();
    let canvas = recorder.begin_recording(Rect::from_wh(1e4, 1e4), false);
    canvas.scale((scale, scale));
    canvas.draw_picture(&drawn, None, None);
    let mut paint = Paint::new(Color4f::new(0.05, 0.6, 1.0, 1.0), None);
    paint.set_anti_alias(true);
    canvas.draw_path(&big(), &paint);
    paint.set_style(PaintStyle::Stroke).set_stroke_width(1.5);
    canvas.draw_path(&big(), &paint);
    recorder.finish_recording_as_picture(None).expect("a picture")
}

/// What Skia makes to draw selections, outlines and labels over the scene
/// goes as new ones come, and all of it once there are none
#[test]
fn whats_over_the_scene() {
    let test = "memory::whats_over_the_scene";
    let recorded = Fixture::open(&data().join("overlays/rest.zip"));
    overlay::add_font("Inter", &std::fs::read(data().join("inter.ttf")).unwrap()).unwrap();
    open("scenes/interface", true, |open| {
        let frames: Vec<Frame> = recorded.frames.iter().map(|body| Frame::parse(body.clone()).unwrap()).collect();
        let size = frames[0].place().size;
        let look = Look::new(0.0, 0.0, 1.0, (size.0.round() as u32, size.1.round() as u32));
        let stage = open.start(look);
        stage.still();
        let mut most = 0;
        for round in 0..4 {
            // Read anew each time, as Figma sends it anew each frame
            let mut decoder = Decoder::new().expect("a schema with the overlay's commands");
            for (step, frame) in frames.iter().enumerate() {
                let drawn = decoder.decode(frame.ui(), frame.place(), frame.header.guides.as_deref());
                stage.over = drawn.map(|drawn| zoomed(drawn, 1.0 + (round * frames.len() + step) as f32 * 0.0007));
                stage.look(look.moved(step as f64, round as f64));
                std::thread::sleep(Duration::from_millis(6));
                most = most.max(CACHED.load(Ordering::Relaxed));
            }
            eprintln!("round {round}: {} KB", CACHED.load(Ordering::Relaxed) >> 10);
        }
        let still = Instant::now();
        while CACHED.load(Ordering::Relaxed) > LEFT && still.elapsed() < within(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let left = CACHED.load(Ordering::Relaxed);
        eprintln!("{} frames, {} KB at most, {} KB left", frames.len(), most >> 10, left >> 10);
        if most == 0 || left > LEFT {
            fail(test, &[], &format!("{} MB at most as the view moved, and {} MB still kept 5 s on", most >> 20, left >> 20));
        }
    });
}

/// Images custom effects ran on go once they've run, as those take them at
/// their full size however far out the view is, and are back before they
/// run again, with what they drew shown meanwhile
#[test]
fn images_shaders_ran_on() {
    if super::software() {
        return;
    }
    let test = "memory::images_shaders_ran_on";
    // One of an edge pixel's 16 samples tips by which tiles are drawn
    // together. With every tile drawn alone rather than in lots, 21 pixels
    // of this view are off by more than 4 levels, the worst by 14
    let same = Allow { most: 16, some: 24, line: 2 };
    let size = (1100, 900);
    let (out, near) = (Look::new(-10.0, -10.0, 0.05, size), Look::new(-10.0, -10.0, 1.0, size));
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        let stage = open.start(out);
        stage.still();
        let left = stage.sleep();
        println!("{test}: {} KB of images at rest far out", left >> 10);
        assert!(left <= 3000 << 10, "{test}: {} KB of images are kept, where what the shaders drew takes 2700", left >> 10);
        stage.look(near);
        let shown = stage.still();
        let left = stage.sleep();
        println!("{test}: {} KB of images at rest up close", left >> 10);
        stage.still();
        let mut frames = 0;
        let until = Instant::now() + Duration::from_millis(1500);
        stage.watch(|stage| stage.rerun(), |frame| {
            if let Some((_, _, frame)) = frame {
                frames += 1;
                check(test, &frame, "while they run again", &shown, &same);
            }
            Instant::now() > until
        });
        println!("{test}: {frames} frames shown while they ran again");
        check(test, &stage.still(), "once they've run again", &shown, &same);
    });
}

/// Nor do they run again as their nodes are sent again as others, as Figma
/// does as a file loads, nor are those drawn for them, with their images had
/// at full size again: a third of what a file decoded was for that
#[test]
fn shaders_of_nodes_sent_again_dont_run() {
    if super::software() {
        return;
    }
    let test = "memory::shaders_of_nodes_sent_again_dont_run";
    open("scenes/shaders", true, |open| {
        let look = Look::new(-10.0, -10.0, 0.05, (1100, 900));
        let mut page = Page::read(&open.fixture.frames[0]);
        let stage = open.tab();
        stage.forget();
        let ran = || [effects::RAN.swap(0, Ordering::SeqCst), EFFECTS_RUN.swap(0, Ordering::SeqCst)];
        ran();
        stage.send(&page.whole(), |header| look.put(header));
        let was = stage.still();
        let first = ran();
        // Till their thread has put what they drew in files, and their images
        // have gone
        std::thread::sleep(Duration::from_millis(1500));
        stage.lessen();
        for time in 0..2 {
            *DECODED.lock().unwrap() = Some(Vec::new());
            page.root = page.copied(page.root);
            stage.send(&page.whole(), |header| look.put(header));
            let now = stage.still();
            let sides: Vec<u32> = DECODED.lock().unwrap().take().unwrap().iter().map(|(_, side, ..)| *side).collect();
            let again = ran();
            println!("{test}: {first:?} ran and were drawn for, {again:?} again, images had again {sides:?} big");
            assert!(first[0] >= 10, "{test}: only {} ran", first[0]);
            // One runs on what others drew, which goes by their node
            assert!(again[0] == 0 && again[1] <= 1, "{test}: {} ran again on the same, and {} nodes were drawn for them", again[0], again[1]);
            assert!(sides.is_empty(), "{test}: images were had again {sides:?} big");
            check(test, &now, &format!("sent again {time}"), &was, &Allow { most: 1, some: 0, line: 0 });
        }
    });
}

/// Nor do they run on smaller copies than before, for one of those having
/// come since they were let go of: what they drew is shown till the images
/// are back
#[test]
fn shaders_run_on_images_as_big_as_before() {
    if super::software() {
        return;
    }
    let test = "memory::shaders_run_on_images_as_big_as_before";
    // As `edits::REDRAWN`
    let same = Allow { most: 16, some: 1000, line: 2 };
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        let stage = open.start(Look::new(-10.0, -10.0, 1.0, (1100, 900)));
        let shown = stage.still();
        stage.sleep();
        stage.come(10.0);
        stage.images.hold(true);
        let mut frames = Vec::new();
        let until = Instant::now() + Duration::from_millis(1000);
        stage.watch(|stage| stage.rerun(), |frame| {
            frames.extend(frame.map(|(_, _, frame)| frame));
            Instant::now() > until
        });
        stage.images.hold(false);
        let back = stage.still();
        assert!(!frames.is_empty(), "{test}: nothing was drawn again");
        for frame in &frames {
            check(test, frame, "before they ran again", &shown, &same);
        }
        check(test, &back, "once they've run again", &shown, &same);
    });
}

/// How many of `what` the renderer has
fn left(stage: &super::Stage, what: &str) -> usize {
    stage.sizes().iter().find(|(name, _)| *name == what).unwrap().1
}

/// Waits for the renderer to have no more than `most` of `what`
fn down_to(stage: &super::Stage, what: &str, most: usize) {
    let until = Instant::now() + within(30);
    while left(stage, what) > most {
        assert!(Instant::now() < until, "{} {what} are left", left(stage, what));
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Zoomed in on as a run of theirs that's kept is followed by another,
/// shaders end as sharp as they show: the size it takes was asked for of what
/// the first drew, and dropped as the next, asked for far out, was to run
#[test]
fn shaders_zoomed_in_on_as_they_run() {
    if super::software() {
        return;
    }
    let test = "memory::shaders_zoomed_in_on_as_they_run";
    let [out, close] = [0.1, 2.0].map(|scale| Look::new(-10.0, -10.0, scale, (1100, 900)));
    let held = |times: usize| {
        let until = Instant::now() + within(30);
        while HELD_TIMES.load(Ordering::SeqCst) < times {
            assert!(Instant::now() < until, "{test}: nothing's run");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        let stage = open.start(out);
        stage.still();
        stage.look(close);
        let shown = stage.still();
        stage.look(out);
        stage.still();
        let times = HELD_TIMES.load(Ordering::SeqCst);
        // One big enough to come halved far out
        HELD_RUNNING.store(128, Ordering::SeqCst);
        stage.rerun();
        held(times + 1);
        stage.rerun();
        // Taken in once this answers
        stage.sizes();
        effects::HELD.store(true, Ordering::SeqCst);
        HELD_RUNNING.store(0, Ordering::SeqCst);
        held(times + 2);
        stage.look(close);
        stage.rest(Till::Drawn);
        effects::HELD.store(false, Ordering::SeqCst);
        // As `edits::REDRAWN`
        check(test, &stage.still(), "before they ran again", &shown, &Allow { most: 16, some: 1000, line: 2 });
    });
}

/// Shaders run again on images that come sharper as they run, also where
/// that has to wait for others: what the first run drew was kept by then,
/// and taken for what the next would
#[test]
fn shaders_run_again_on_images_come_as_they_ran() {
    if super::software() {
        return;
    }
    let test = "memory::shaders_run_again_on_images_come_as_they_ran";
    let look = Look::new(-10.0, -10.0, 1.0, (1100, 900));
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        let shown = open.start(look).still();
        open.stage.forget();
        open.stage.come(10.0);
        open.stage.images.hold(true);
        effects::HELD.store(true, Ordering::SeqCst);
        let stage = open.start(look);
        stage.rest(Till::Drawn);
        down_to(stage, "effects to run later", 0);
        // One on the image, one on what another shader draws
        let waiting = left(stage, "effects waiting");
        assert!(waiting == 2, "{test}: {waiting} shaders wait for what they run on");
        INPUTS_HELD.store(true, Ordering::SeqCst);
        stage.images.hold(false);
        down_to(stage, "effects waiting", 1);
        effects::HELD.store(false, Ordering::SeqCst);
        down_to(stage, "effects' runs", 0);
        INPUTS_HELD.store(false, Ordering::SeqCst);
        // As `edits::REDRAWN`
        check(test, &stage.still(), "run on them at once", &shown, &Allow { most: 16, some: 1000, line: 2 });
    });
}

/// The page's nodes with shaders, and it with all of them a group's: under
/// the first's id
fn grouped(page: &mut Page) -> Vec<u32> {
    let on: Vec<u32> = page.ids().into_iter().filter(|&id| page.node(id).get("customEffectTextures").is_some()).collect();
    let mut id = None;
    page.edit(&on, |_, _, node| {
        let Some(Value::Array(textures)) = node.get_mut("customEffectTextures") else { return };
        let Value::Record(fields) = &mut textures[0] else { return };
        let of = &mut fields.iter_mut().find(|(name, _)| &**name == "nodeGuid").unwrap().1;
        *of = id.get_or_insert_with(|| of.clone()).clone();
    });
    on
}

/// A group's shader runs on each of what's in it, all under the group's id,
/// and none of them waits for another, or is forgotten for the next till the
/// tiles they show in are drawn again, up to seconds later. They only wait
/// for those of the group as it was before an edit
#[test]
fn shaders_of_a_group_run_together() {
    if super::software() {
        return;
    }
    let test = "memory::shaders_of_a_group_run_together";
    let look = Look::new(-10.0, -10.0, 1.0, (1100, 900));
    open("scenes/shaders", true, |open| {
        let mut apart = Page::read(&open.fixture.frames[0]);
        let mut together = Page::read(&open.fixture.frames[0]);
        let on = grouped(&mut together);
        let stage = open.tab();
        // How many run or wait to with none let go on, once there are more
        // than `past` and no more have come for a while
        let come = |stage: &super::Stage, past: usize| {
            let until = Instant::now() + within(10);
            let mut last = (0, Instant::now());
            while (last.0 <= past || last.1.elapsed() < Duration::from_secs(1)) && Instant::now() < until {
                let now = left(stage, "effects running");
                if now != last.0 {
                    last = (now, Instant::now());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            last.0
        };
        let mut run = |page: &mut Page| {
            stage.forget();
            effects::HELD.store(true, Ordering::SeqCst);
            stage.send(&page.whole(), |header| look.put(header));
            let first = come(stage, 0);
            stage.send(&page.edit(&on, |_, _, _| {}), |header| look.put(header));
            let edited = come(stage, first);
            effects::HELD.store(false, Ordering::SeqCst);
            ([first, edited], stage.still())
        };
        let (each, shown) = run(&mut apart);
        assert!(each[0] > 2 && each[1] > each[0] + 2, "{test}: only {each:?} shaders run at once, too few to tell");
        let (all, now) = run(&mut together);
        // One that's to run on what another draws waits for the group's too
        assert!(all[0] == each[0] && all[1] >= each[1], "{test}: {all:?} of a group's shaders ran at once as it opened and was edited, not {each:?}");
        // As `edits::REDRAWN`: tiles are drawn in parts again after an edit
        check(test, &now, "each alone", &shown, &Allow { most: 16, some: 1000, line: 2 });
    });
}

/// Till a group's shader has run again on what's changed in it, each shows
/// what was drawn for it before, not for another of the group as big
#[test]
fn shaders_of_a_group_stand_in_for_themselves() {
    if super::software() {
        return;
    }
    let test = "memory::shaders_of_a_group_stand_in_for_themselves";
    let look = Look::new(-10.0, -10.0, 1.0, (1100, 900));
    open("scenes/shaders", true, |open| {
        let mut page = Page::read(&open.fixture.frames[0]);
        let on = grouped(&mut page);
        let stage = open.tab();
        stage.forget();
        stage.send(&page.whole(), |header| look.put(header));
        let shown = stage.still();
        let edit = nudged(&mut page, &on);
        effects::HELD.store(true, Ordering::SeqCst);
        stage.send(&edit, |header| look.put(header));
        // Past what an edit waits for them
        std::thread::sleep(Duration::from_millis(600));
        stage.rest(Till::Drawn);
        let running = left(stage, "effects running");
        let meanwhile = stage.shown();
        effects::HELD.store(false, Ordering::SeqCst);
        let now = stage.still();
        assert!(running > 2, "{test}: only {running} ran again, too few to tell");
        // As `edits::REDRAWN`, and by another sample for what's moved
        let moved = Allow { most: 32, some: 1000, line: 2 };
        check(test, &meanwhile, "before they ran again", &shown, &moved);
        check(test, &now, "once they had", &shown, &moved);
    });
}

/// Something in each of nodes `on` moved too little to see
fn nudged(page: &mut Page, on: &[u32]) -> Vec<u8> {
    let turned = |node: &Fields| node.get("transform").is_some_and(|transform| transform.get("m01").and_then(Value::num) != Some(0.0) || transform.get("m00").and_then(Value::num) != Some(1.0));
    let moved: Vec<u32> = on.iter().filter_map(|&id| {
        let id = page.id(id);
        page.within(id).into_iter().find(|&within| within != id && page.node(within).get("customEffectTextures").is_none() && page.node(within).place().is_some() && !turned(&page.node(within)))
    }).collect();
    assert!(moved.len() > 2, "only {} changed, too few to tell", moved.len());
    page.edit(&moved, |_, _, node| {
        let (x, y) = node.place().unwrap();
        node.put((x + 0.001, y));
    })
}

/// What's shown for a node till its shaders have run on what's changed in it
/// isn't asked for sharper zoomed in on, as nothing runs for that, and it'd
/// be waited for for good. What they drew is as sharp as the page opens, and
/// memory's given back at rest all the same
#[test]
fn stand_ins_are_not_asked_for() {
    if super::software() {
        return;
    }
    let test = "memory::stand_ins_are_not_asked_for";
    let (out, close) = (Look::new(-10.0, -10.0, 0.13, (1100, 900)), Look::new(-10.0, -10.0, 1.0, (1100, 900)));
    open("scenes/shaders", true, |open| {
        let mut page = Page::read(&open.fixture.frames[0]);
        shown_small(&mut page);
        let on: Vec<u32> = page.ids().into_iter().filter(|&id| page.node(id).get("customEffectTextures").is_some()).collect();
        let stage = open.tab();
        stage.forget();
        stage.send(&page.whole(), |header| out.put(header));
        stage.still();
        effects::HELD.store(true, Ordering::SeqCst);
        stage.send(&nudged(&mut page, &on), |header| close.put(header));
        // Past what an edit waits for them
        std::thread::sleep(Duration::from_millis(600));
        stage.rest(Till::Drawn);
        let running = left(stage, "effects running");
        effects::HELD.store(false, Ordering::SeqCst);
        assert!(running > 2, "{test}: only {running} ran again, too few to tell");
        down_to(stage, "effects running", 0);
        // Tiles ahead begin a second after the last came
        std::thread::sleep(Duration::from_secs(3));
        let shown = stage.shown();
        // As it's rested, and as it sleeps
        let given = || super::super::GIVEN_BACK.load(Ordering::SeqCst);
        let before = given();
        stage.later(Duration::from_secs(31));
        let since = Instant::now();
        while given() < before + 2 && since.elapsed() < within(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let given = given() - before;
        println!("{test}: given back {given} times, with {:?} left", BUSY.lock().unwrap());
        stage.rest(Till::Still);
        let whole = page.whole();
        let stage = open.tab();
        stage.forget();
        stage.send(&whole, |header| close.put(header));
        let opened = stage.still();
        // As `edits::REDRAWN`, and by another sample for what's moved
        check(test, &shown, "as the page opens", &opened, &Allow { most: 32, some: 1000, line: 2 });
        assert!(given >= 2, "{test}: memory was given back {given} times at rest, not 2");
    });
}

/// What runs shaders goes once they've all run, and is back to run them
/// again just the same
#[test]
fn what_runs_shaders() {
    if super::software() {
        return;
    }
    let test = "memory::what_runs_shaders";
    let counts = || HOSTS.each_ref().map(|count| count.load(Ordering::SeqCst));
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        let stage = open.start(Look::new(-10.0, -10.0, 1.0, (1100, 900)));
        let shown = stage.still();
        let gone = |when: &str| {
            let until = Instant::now() + Duration::from_secs(5);
            loop {
                let [made, gone] = counts();
                if gone == made {
                    return made;
                }
                assert!(Instant::now() < until, "{test}: what runs shaders was still there {when}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let made = gone("5 s after they ran");
        assert!(made > 0, "{test}: nothing ran the shaders");
        stage.rerun();
        check(test, &stage.still(), "once they've run again", &shown, &Allow { most: 1, some: 0, line: 0 });
        assert!(gone("5 s after they ran again") > made, "{test}: the shaders didn't run again");
    });
}

/// What shaders drew goes to files once none have run for a while, and is
/// had from there as the view zooms in on them, with none run again
#[test]
fn what_shaders_drew() {
    if super::software() {
        return;
    }
    let test = "memory::what_shaders_drew";
    let size = (1100, 900);
    let (out, close) = (Look::new(-10.0, -10.0, 0.05, size), Look::new(-10.0, -10.0, 1.0, size));
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        let stage = open.start(close);
        let shown = stage.still();
        let kept = |stage: &super::Stage| ["KB of effects kept", "KB of effects in files"].map(|name| stage.sizes().iter().find(|(other, _)| *other == name).unwrap().1);
        let until = Instant::now() + Duration::from_secs(5);
        let [memory, files] = loop {
            let kept = kept(stage);
            if kept[0] == 0 || Instant::now() > until {
                break kept;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        println!("{test}: {memory} KB of what shaders drew in memory, {files} KB in files");
        assert!(memory == 0 && files > 0, "{test}: {memory} KB of what shaders drew is still in memory 5 s after they ran, {files} KB in files");
        stage.look(out);
        stage.still();
        stage.sleep();
        let ran = HOSTS[0].load(Ordering::SeqCst);
        stage.look(close);
        check(test, &stage.still(), "close up again", &shown, &Allow { most: 1, some: 0, line: 0 });
        assert!(HOSTS[0].load(Ordering::SeqCst) == ran, "{test}: they ran again");
    });
}

/// Effects one after the other on a node draw what they do one at a time,
/// in the memory of the biggest, not of all of them
#[test]
fn effects_in_a_chain() {
    // Moves its input a pixel and turns its colors round, six times over,
    // each into a texture of its own
    const CODE: &str = r#"
const WGSL = `
@group(0) @binding(0) var under: texture_2d<f32>;
@vertex fn corner(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
  return vec4f(f32(i32(i) / 2) * 4.0 - 1.0, f32(i32(i) % 2) * 4.0 - 1.0, 0.0, 1.0);
}
@fragment fn pixel(@builtin(position) at: vec4f) -> @location(0) vec4f {
  let size = vec2i(textureDimensions(under));
  return textureLoad(under, (vec2i(at.xy) + vec2i(1, TURN)) % size, 0).gbra;
}`;
exports.setup = (device, frame) => {
  const module = device.createShaderModule({ code: WGSL.replace("TURN", "NAME") });
  const targets = [{ format: "rgba8unorm" }];
  frame.state = device.createRenderPipeline({ layout: "auto", vertex: { module, entryPoint: "corner" }, fragment: { module, entryPoint: "pixel", targets }, primitive: { topology: "triangle-list" } });
};
exports.render = (device, frame) => {
  const { input, output, state: pipeline } = frame;
  let from = input;
  for (let pass = 0; pass < 6; pass++) {
    const usage = GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.RENDER_ATTACHMENT;
    const to = pass === 5 ? output : device.createTexture({ size: [output.width, output.height], format: "rgba8unorm", usage });
    const encoder = device.createCommandEncoder();
    const drawing = encoder.beginRenderPass({ colorAttachments: [{ view: to.createView(), loadOp: "clear", storeOp: "store", clearValue: [0, 0, 0, 0] }] });
    drawing.setPipeline(pipeline);
    drawing.setBindGroup(0, device.createBindGroup({ layout: pipeline.getBindGroupLayout(0), entries: [{ binding: 0, resource: from.createView() }] }));
    drawing.draw(3);
    drawing.end();
    device.queue.submit([encoder.finish()]);
    from = to;
  }
};"#;
    let test = "memory::effects_in_a_chain";
    let device = super::super::super::present::Device::open().unwrap();
    let mut host = Host::new(device.adapters.effects.as_ref().unwrap()).unwrap();
    let names = ["2", "3", "5", "7"];
    for name in names {
        host.load(name, &CODE.replace("NAME", name)).unwrap();
    }
    let side = 1024u32;
    let input: Vec<u8> = (0..side * side).flat_map(|at| [(at % 251) as u8, (at / side % 253) as u8, (at % 7 * 36) as u8, 255]).collect();
    let chain = |names: &[&str]| names.iter().map(|name| (name.to_string(), "{}".to_string())).collect::<Vec<_>>();
    let mut run = |names: &[&str], input: &[u8]| {
        MOST.store(0, Ordering::SeqCst);
        let (input, chain) = (input.to_vec(), chain(names));
        let before = HEAP.get();
        HIGHEST.set(before);
        let drawn = host.run("1:2", &chain, input, side, side, 1.0, 0.0).unwrap();
        // What they ran on makes room for what they drew
        let more = HIGHEST.get() - before;
        assert!(more < drawn.len() as isize / 2, "{test}: {more} bytes more were held than what they ran on, of {}", drawn.len());
        (drawn, MOST.load(Ordering::SeqCst))
    };
    let (mut one_by_one, mut biggest) = (input.clone(), 0);
    for name in names {
        let (drawn, most) = run(&[name], &one_by_one);
        (one_by_one, biggest) = (drawn, biggest.max(most));
    }
    assert!(one_by_one != input, "{test}: the effects drew nothing");
    let (drawn, most) = run(&names, &input);
    println!("{test}: {} KB for one, {} KB for four in a row", biggest >> 10, most >> 10);
    assert!(drawn == one_by_one, "{test}: they draw something else in a row");
    // Its own output, and the last one's still there for it to draw to
    let more = 2 * (side * side * 4) as usize;
    assert!(biggest > 0 && most <= biggest + more, "{test}: {} KB for four in a row, where one takes {} KB", most >> 10, biggest >> 10);
}

/// What one of a node's copies drew with its shaders is the others' too, which
/// run on the same, as copies of a component do: run once, and one image for
/// all of them. They were 83 of the 135 a big file ran as it opened. One
/// that's changed has its own, and the rest are as they were once any goes
#[test]
fn shaders_of_copies_run_once() {
    if super::software() {
        return;
    }
    let test = "memory::shaders_of_copies_run_once";
    let size = (1100, 900);
    let (first, second) = (Look::new(-10.0, -10.0, 1.0, size), Look::new(1190.0, -10.0, 1.0, size));
    let both = Look::new(-10.0, -10.0, 0.45, size);
    let counts = || (EFFECTS_RUN.swap(0, Ordering::Relaxed), effects::RAN.swap(0, Ordering::SeqCst), super::super::SHARED.swap(0, Ordering::Relaxed));
    let held = || stats().lock().unwrap().image_bytes >> 10;
    // As `edits::REDRAWN`: tiles are drawn in parts again after an edit
    let near = Allow { most: 16, some: 1000, line: 2 };
    open("scenes/shaders", true, |open| {
        let mut page = Page::read(&open.fixture.frames[0]);
        let alone = page.whole();
        let shaders = |page: &Page, within: u32| -> Vec<u32> { page.within(within).into_iter().filter(|&id| page.node(id).get("customEffectTextures").is_some()).collect() };
        // The page again beside itself, its shaders on nodes of their own
        let one = page.root;
        let put = |page: &mut Page, of: u32, x: f32| {
            let mut at = Fields::default();
            at.put((x, 0.0));
            let transform = at.get("transform").unwrap().clone();
            page.add("STATIC_TRANSFORM_BINDING", vec![("childIndex", Value::Uint(of)), ("transform", transform)])
        };
        let two = page.copied(one);
        let sides = [put(&mut page, one, 0.0), put(&mut page, two, 1200.0)];
        let group = page.add("GROUP", vec![("childIndices", Value::Array(sides.map(Value::Uint).to_vec()))]);
        page.root = group;
        let copies = shaders(&page, sides[1]);
        change_effects(&mut page, &copies, |name, value| {
            if name == "nodeGuid" {
                let Value::Record(guid) = value else { panic!("{value:?}") };
                let Some((_, Value::Uint(id))) = guid.iter_mut().find(|(name, _)| &**name == "localID") else { panic!("{guid:?}") };
                *id += 1 << 20;
            }
        });

        let all = copies.len();
        counts();
        let stage = open.tab();
        stage.forget();
        stage.send(&alone, |header| both.put(header));
        stage.still();
        let ((asked, once, within), least) = (counts(), held());
        let stage = open.tab();
        stage.forget();
        stage.send(&page.whole(), |header| both.put(header));
        stage.still();
        let ((nodes, ran, shared), most) = (counts(), held());
        println!("{test}: {all} nodes, {once} runs for {asked} drawn for them, {within} images shared, {least} KB, and with a copy of each {ran} for {nodes}, {shared} shared, {most} KB");
        // One whose other's was done by then takes that, with nothing drawn
        // for it to run on, as many do where the renderer's held up
        assert!(all >= 19 && asked <= all && nodes <= all * 2, "{test}: {asked} drawn for {all} nodes, and {nodes} with the copies");
        assert!(ran == once && once + 3 <= all, "{test}: {ran} runs with the copies, {once} without them");
        assert!(within >= all - once && shared >= all * 2 - ran && most <= least + 64, "{test}: {shared} images were shared, {most} KB in all, {least} without the copies");

        // As sharp closer up, from the same runs, and shared again once
        // they've been let go of
        for look in [first, second, both] {
            stage.look(look);
            stage.still();
        }
        stage.lessen();
        stage.still();
        let now = held();
        assert_eq!(counts().1, 0, "{test}: they ran again closer up");
        assert!(now <= least + 64, "{test}: {now} KB of images once they were made small and back, {least} without the copies");

        // One of them set otherwise leaves the first as it was
        stage.look(first);
        let was = stage.still();
        stage.look(second);
        let before = stage.still();
        counts();
        let changed = change_effects(&mut page, &copies[..1], |name, value| {
            let (true, Value::Array(chain)) = (name == "intraLayerChain", value) else { return };
            let Value::Record(entry) = &mut chain[0] else { panic!() };
            let Some((_, Value::String(params))) = entry.iter_mut().find(|(name, _)| &**name == "paramsJson") else { panic!("{entry:?}") };
            let mut settings: serde_json::Value = serde_json::from_str(params).unwrap();
            assert!(turned(&mut settings) > 0, "{test}: nothing to set in {settings}");
            *params = settings.to_string();
        });
        stage.send(&changed, |header| second.put(header));
        let after = stage.still();
        let (_, ran, _) = counts();
        println!("{test}: {ran} runs for one of them set otherwise");
        assert!((1..=2).contains(&ran), "{test}: {ran} runs for one of them set otherwise");
        assert!(after.rgba != before.rgba, "{test}: what was set shows nowhere");
        stage.look(first);
        check(test, &stage.still(), "the first, with its copy set otherwise", &was, &near);

        // And the first deleted leaves the copies, as the page opens then
        let gone = page.edit(&[group], |_, _, node| node.set_children(&node.children()[1..]));
        stage.send(&gone, |header| second.put(header));
        let left = stage.still();
        stage.lessen();
        let back = stage.still();
        assert_eq!(counts().1, 0, "{test}: they ran again as others were deleted");
        let stage = open.tab();
        stage.forget();
        stage.send(&page.whole(), |header| second.put(header));
        let opened = stage.still();
        let same = Allow { most: 1, some: 0, line: 0 };
        check(test, &left, "the copies, with the first deleted", &opened, &same);
        check(test, &back, "the copies made small and back, with the first deleted", &opened, &same);
    });
}

/// Asked for bigger while others' that does for it smaller was let go of, what
/// a shader drew came small last, and stayed blurry till it was zoomed
#[test]
fn shaders_shared_late_stay_sharp() {
    if super::software() {
        return;
    }
    open("scenes/shaders", true, |open| {
        let stage = open.start(Look::new(-10.0, -10.0, 1.0, (1100, 900)));
        let was = stage.still();
        stage.unshare(4.0);
        check("memory::shaders_shared_late_stay_sharp", &stage.still(), "once those others had are gone", &was, &Allow { most: 1, some: 0, line: 0 });
    });
}

/// What shaders drew close up is made smaller as they run again far out. What
/// comes of that is smaller still, and was taken to be as big as it was made,
/// so it stayed blurry and the view never came to rest
#[test]
fn shaders_made_smaller_as_they_run() {
    if super::software() {
        return;
    }
    // Tiles for zooming in are drawn at almost twice this
    let (out, close) = (Look::new(-10.0, -10.0, 0.13, (1100, 900)), Look::new(-10.0, -10.0, 2.0, (1100, 900)));
    open("scenes/shaders", true, |open| {
        let mut page = Page::read(&open.fixture.frames[0]);
        shown_small(&mut page);
        let stage = open.tab();
        stage.forget();
        stage.send(&page.whole(), |header| close.put(header));
        stage.still();
        stage.look(out);
        stage.still();
        effects::HELD.store(true, Ordering::SeqCst);
        stage.rerun();
        stage.rest(Till::Drawn);
        let _budget = Budget::of(256 << 10);
        // Past `IDLE`
        std::thread::sleep(Duration::from_millis(3800));
        effects::HELD.store(false, Ordering::SeqCst);
        stage.rest(Till::Still);
    });
}

/// MB D3D12 is asked for at most as a page of `COUNT` big photos opens far
/// out, with custom effects on each or none, as many of them others as
/// `others` says, each `pace` ms to come and with effects on those before it
/// run by then. What the renderer asks for itself is counted, not what the
/// driver takes, as that varies with what else the computer does
fn opened_at_most(test: &str, effects: bool, others: u32, pace: u64) -> i64 {
    const COUNT: u32 = 16;
    let (w, h) = (1800.0, 1200.0);
    let [shaders, photos] = ["shaders", "images"].map(|name| Fixture::open(&data().join(format!("scenes/{name}.zip"))));
    let bytes = |hash: &String| -> Vec<u8> { (0..hash.len() / 2).map(|at| u8::from_str_radix(&hash[at * 2..at * 2 + 2], 16).unwrap()).collect() };
    let area = |hash: &&String| skia_safe::Image::from_encoded(skia_safe::Data::new_copy(photos.image(hash).unwrap())).map_or(0, |image| image.width() * image.height());
    let big = bytes(photos.hashes().filter(|hash| hash.len() == 40).max_by_key(area).unwrap());
    let theirs: Vec<Vec<u8>> = shaders.hashes().filter(|hash| hash.len() == 40).map(bytes).collect();
    let mut page = Page::read(&shaders.frames[0]);
    let pictures = page.painted("IMAGE");
    let paint_of = |node: &Fields| node.get("geometry")?.get("paintIndices")?.items().first()?.num().map(|paint| paint as u32).filter(|paint| pictures.contains(paint));
    let on_photo = |page: &Page, id: u32| page.node(id).get("customEffectTextures").is_some() && page.refs(id).iter().any(|&of| paint_of(&page.node(of)).is_some());
    let effect = page.within(page.root).into_iter().find(|&id| on_photo(&page, id)).expect("effects on a photo");
    let fill = page.refs(effect)[0];
    let (like, paint) = (*page.node(fill).path().unwrap(), paint_of(&page.node(fill)).unwrap());
    let outline = page.path(like, |path| {
        path.keep(|name| name != "metadata");
        path.set("commands", super::editing::boxed(w, h));
    });
    let record = |fields: &[(&str, f32)]| Value::Record(fields.iter().map(|(name, value)| ((*name).into(), Value::Float(*value))).collect());
    let mut all = Vec::new();
    for number in 0..COUNT {
        let picture = page.pictured(paint, &theirs, &big, number % others + 1);
        let mut node = page.node(fill);
        super::editing::set_geometry(&mut node, "pathIndex", Value::Uint(outline));
        node.set_paint(picture);
        node.put(((number % 4) as f32 * 2000.0, (number / 4) as f32 * 1400.0));
        node.set("paintSize", record(&[("x", w), ("y", h)]));
        let at = node.get("transform").unwrap().clone();
        let mut on_top = page.put(node);
        if effects {
            let mut node = page.node(effect);
            node.set("childIndex", Value::Uint(on_top));
            node.set("nodeToCanvasSpaceTransform", at);
            node.set("customEffectRenderTargetLocalBounds", record(&[("x", 0.0), ("y", 0.0), ("w", w), ("h", h)]));
            on_top = page.put(node);
            change_effects(&mut page, &[on_top], |name, value| {
                let ("nodeGuid", Value::Record(guid)) = (name, value) else { return };
                let Some((_, Value::Uint(id))) = guid.iter_mut().find(|(name, _)| &**name == "localID") else { panic!("{guid:?}") };
                *id += (number + 1) << 20;
            });
            on_top = page.id(on_top);
        }
        all.push(Value::Uint(on_top));
    }
    page.root = page.add("GROUP", vec![("childIndices", Value::Array(all))]);
    super::close();
    // Past which those that have been drawn, or run on, go
    let _budget = Budget::of(32 << 20);
    EFFECTS_RUN.store(0, Ordering::Relaxed);
    let most = super::calls::memory_asked(|| {
        let mut stage = super::Stage::open(&shaders.with(&[photos.clone()]), true, None);
        let slower = (Set::to(&super::stage::PACE, pace), Set::to(&super::stage::AFTER_EFFECTS, effects && others == COUNT));
        stage.images.hold(true);
        stage.send(&page.whole(), |header| Look::new(-10.0, -10.0, 0.15, (1300, 900)).put(header));
        std::thread::sleep(Duration::from_millis(500));
        stage.images.hold(false);
        stage.still();
        drop(slower);
        let missing = stage.images.missing.lock().unwrap().clone();
        assert!(missing.is_empty(), "{test}: images asked for that aren't there: {missing:?}");
    });
    let ran = EFFECTS_RUN.load(Ordering::Relaxed);
    println!("{test}: {} KB asked for at most, effects run on {ran}", most >> 10);
    assert_eq!(ran, if effects { COUNT as usize } else { 0 }, "{test}: photos had their effects run");
    most >> 20
}

/// Photos of a page that opens far out take what the view shows of them, not
/// all there is
#[test]
fn photos_opened_far_out() {
    let test = "memory::photos_opened_far_out";
    let most = opened_at_most(test, false, 16, 0);
    assert!(most <= 500, "{test}: {most} MB were asked for at most");
}

/// Photos custom effects run on, at their full size however far out, go soon
/// after those have, not all there at once
#[test]
fn photos_of_effects_opened() {
    if super::software() {
        return;
    }
    let test = "memory::photos_of_effects_opened";
    let most = opened_at_most(test, true, 16, 300);
    assert!(most <= 550, "{test}: {most} MB were asked for at most");
}

/// Nor is what's drawn for each to run on, however many can at once
#[test]
fn inputs_of_effects_opened() {
    if super::software() {
        return;
    }
    let test = "memory::inputs_of_effects_opened";
    let most = opened_at_most(test, true, 1, 0);
    assert!(most <= 320, "{test}: {most} MB were asked for at most");
}

/// Has shaders of `page` drawn smaller as it's zoomed out
fn shown_small(page: &mut Page) {
    let shaders: Vec<u32> = page.ids().into_iter().filter(|&id| page.node(id).get("customEffectTextures").is_some()).collect();
    // Over more around them, as what's 64 pixels is made no smaller
    page.edit(&shaders, |_, _, node| {
        let Some(Value::Record(bounds)) = node.get_mut("customEffectRenderTargetLocalBounds") else { return };
        for (name, value) in bounds {
            if ["w", "h"].contains(&&**name) {
                *value = Value::Float(value.num().unwrap() as f32 * 8.0);
            }
        }
    });
    // And something far away, or all of the page is drawn close up too,
    // which asks for them bigger again
    let shape = page.ids().into_iter().find(|&id| page.node(id).path().is_some() && page.node(id).place().is_some()).unwrap();
    let mut away = page.node(shape);
    away.put((60000.0, 60000.0));
    let both = vec![Value::Uint(page.root), Value::Uint(page.put(away))];
    page.root = page.add("GROUP", vec![("childIndices", Value::Array(both))]);
}

/// `change` made to each field of what says which effects are on `ids`
fn change_effects(page: &mut Page, ids: &[u32], change: impl Fn(&str, &mut Value)) -> Vec<u8> {
    page.edit(ids, |_, _, node| {
        let Some(Value::Array(textures)) = node.get_mut("customEffectTextures") else { return };
        let Value::Record(fields) = &mut textures[0] else { return };
        fields.iter_mut().for_each(|(name, value)| change(name, value));
    })
}

/// Every number and switch in `settings` a bit different, and how many
fn turned(settings: &mut serde_json::Value) -> usize {
    match settings {
        serde_json::Value::Number(number) => {
            *settings = (number.as_f64().unwrap() * 0.8).into();
            1
        }
        serde_json::Value::Array(all) => all.iter_mut().map(turned).sum(),
        serde_json::Value::Object(all) => all.values_mut().map(turned).sum(),
        _ => 0,
    }
}

/// Unless it draws otherwise each time, which code that asks for a random
/// number or the time may. What it counts outside its functions doesn't go
/// on from one run to the next, which are of any node
#[test]
fn shaders_by_chance_run_each_time() {
    let test = "memory::shaders_by_chance_run_each_time";
    let device = super::super::super::present::Device::open().unwrap();
    let mut host = Host::new(device.adapters.effects.as_ref().unwrap()).unwrap();
    // As gray as `at` says
    let code = |outside: &str, at: &str| format!("{outside}; exports.render = (device, {{ output }}) => {{ const at = {at}; const encoder = device.createCommandEncoder(); encoder.beginRenderPass({{ colorAttachments: [{{ view: output.createView(), loadOp: 'clear', storeOp: 'store', clearValue: [at, at, at, 1] }}] }}).end(); device.queue.submit([encoder.finish()]); }};");
    let asks = [
        ("", "Math.random()", true),
        ("const seed = Math.random()", "seed", true),
        ("", "Date.now() % 256 / 255", true),
        ("", "new Date() % 256 / 255", true),
        ("", "Date().length / 255", true),
        ("", "new (new Date(5).constructor)().getTime() % 256 / 255", true),
        ("", "globalThis.performance ? performance.now() % 1 : Math.random()", true),
        ("", "new Date(5).getTime() / 255", false),
        ("", "new Date(5) instanceof Date ? Math.sin(1) : 0", false),
        ("let count = 0", "(count += 1) / 255", false),
        ("const kept = {}", "(kept.count = (kept.count ?? 0) + 1) / 255", false),
        ("", "(globalThis.count = (globalThis.count ?? 0) + 1) / 255", true),
    ];
    for (outside, at, varies) in asks {
        let what = format!("{outside} {at}");
        host.load(&what, &code(outside, at)).unwrap();
        let mut run = || (host.run("1:2", &[(what.clone(), "{}".to_string())], vec![0; 64], 4, 4, 1.0, 0.0).unwrap(), host.varies);
        let runs = [run(), run(), run()];
        assert!(runs.iter().all(|run| run.1 == varies), "{test}: {what}: {:?}", runs.map(|run| run.1));
        assert!(varies || runs[0].0 == runs[1].0 && runs[1].0 == runs[2].0, "{test}: {what} draws otherwise each time");
        // What's picked at random once is the same as its settings change
        assert!(outside != "const seed = Math.random()" || runs[0].0 == runs[2].0, "{test}: {what} is picked again for each run");
    }
}

/// Once edits of what shaders run on are undone and it's rested, what's kept
/// of their images and noted of them is as it was, rather than one more of
/// each step there's been
#[test]
fn nothing_left_of_edits() {
    let test = "memory::nothing_left_of_edits";
    if super::software() {
        return;
    }
    let look = Look::new(0.0, 0.0, 1.0, (780, 680));
    let mut left = Vec::new();
    // Copies kept in case an edit's undone go at once
    let _placeholders = Set::to(&PLACEHOLDERS_IN_TEST, 0);
    for name in ["shader-settings", "resize-a-shader", "shader-fill", "edit-under-a-shader"] {
        open(&format!("edits/{name}"), true, |open| {
            let fixture = open.fixture.clone();
            let stage = open.tab();
            let mut rested = |frames: &[Vec<u8>]| {
                for body in frames.iter().chain(&fixture.frames[..1]) {
                    stage.send(body, |header| look.put(header));
                    stage.now();
                }
                stage.still();
                stage.sleep();
                (stage.still(), stage.sizes())
            };
            let (shown, before) = rested(&[]);
            let (again, after) = rested(&fixture.frames);
            check(&format!("{test}: {name}"), &again, "before the edits", &shown, &Allow { most: 1, some: 0, line: 0 });
            // Those needed lately are noted for a few seconds, and the others
            // only of images that are kept
            let lately = |what: &str| ["images needed", "images grown", "images shrunk", "images wanted", "images' units"].contains(&what);
            for ((what, before), (_, after)) in before.into_iter().zip(after) {
                if ["effects", "images", "areas waiting"].iter().any(|kind| what.starts_with(kind)) && !lately(what) && after > before {
                    left.push(format!("{name}: {what}: {before}, then {after}"));
                }
            }
        });
    }
    assert!(left.is_empty(), "{test}: once undone, these are left:\n  {}", left.join("\n  "));
}

/// Zoomed in on images and back out, what they took close up is let go of
/// at rest, with nothing drawn again for it, and had again closer
#[test]
fn images_zoomed_in_on() {
    let test = "memory::images_zoomed_in_on";
    let size = (820, 720);
    let (out, close) = (Look::new(-10.0, -10.0, 0.25, size), Look::new(20.0, 20.0, 6.0, size));
    open("scenes/images", true, |open| {
        let (far, closer) = (open.fresh(out), open.fresh(close));
        open.stage.forget();
        let stage = open.start(out);
        stage.still();
        let before = stage.sleep();
        for (x, y) in [(20.0, 20.0), (300.0, 20.0), (580.0, 20.0), (20.0, 160.0), (300.0, 160.0), (580.0, 160.0)] {
            stage.look(Look::new(x, y, 6.0, size));
            stage.still();
        }
        stage.look(out);
        let shown = stage.still();
        let after = stage.sleep();
        println!("{test}: {} KB of images at rest, and {} KB after zooming in", before >> 10, after >> 10);
        if after > before * 3 / 2 {
            fail(test, &[], &format!("{} KB of images are kept from zooming in, where the view took {} KB before", after >> 10, before >> 10));
        }
        check(test, &stage.still(), "before resting", &shown, &Allow { most: 1, some: 0, line: 0 });
        let again = stage.sleep();
        assert!(again == after, "{again} bytes of images after resting again, where it had {after}");
        // Drawn again with what's left
        stage.look(Look { x: out.x + 1.0, ..out });
        stage.still();
        stage.look(out);
        check(test, &stage.still(), "drawn from nothing", &far, &near("images"));
        stage.look(close);
        check(test, &stage.still(), "close up drawn from nothing", &closer, &near("images"));
    });
}

/// The same while edits go on being drawn, as in a file others work in,
/// where it's never at rest
#[test]
fn images_among_edits() {
    let test = "memory::images_among_edits";
    let size = (820, 720);
    let out = Look::new(-10.0, -10.0, 0.25, size);
    open("scenes/images", true, |open| {
        open.stage.forget();
        let fixture = open.fixture.clone();
        let stage = open.start(out);
        stage.still();
        let before = stage.sleep() >> 10;
        for (x, y) in [(20.0, 20.0), (300.0, 20.0), (580.0, 20.0), (20.0, 160.0), (300.0, 160.0), (580.0, 160.0)] {
            stage.look(Look::new(x, y, 6.0, size));
            stage.still();
        }
        stage.look(out);
        let shown = stage.still();
        let asked = stage.images.asked.load(Ordering::SeqCst);
        for _ in 0..13 {
            stage.send(&fixture.frames[0], |header| out.put(header));
            std::thread::sleep(Duration::from_secs(1));
        }
        let after = stats().lock().unwrap().image_bytes >> 10;
        let more = stage.images.asked.load(Ordering::SeqCst) - asked;
        println!("{test}: {before} KB of images at rest, {after} KB among edits after zooming in, {more} asked for");
        assert!(after <= before * 3 / 2, "{test}: {after} KB of images are kept, where {before} KB are needed");
        check(test, &stage.still(), "before", &shown, &near("images"));
    });
}

/// Images have less room while it's held, however the test ends
pub(super) struct Budget;

impl Budget {
    pub(super) fn of(bytes: usize) -> Self {
        IMAGES_BUDGET_IN_TEST.store(bytes, Ordering::Relaxed);
        Self
    }
}

impl Drop for Budget {
    fn drop(&mut self) {
        IMAGES_BUDGET_IN_TEST.store(IMAGES_BUDGET, Ordering::Relaxed);
    }
}

/// KB of images kept once the view's rested a few seconds, not for as long
/// as all but what it needs is let go of after
fn held_soon(stage: &super::Stage) -> usize {
    stage.still();
    // Past `IDLE`
    std::thread::sleep(Duration::from_millis(3800));
    stats().lock().unwrap().image_bytes >> 10
}

/// Zoomed in on what shaders drew and back out, it's not kept as big as it
/// was close up till the view's rested for long, and is sharp close up again
#[test]
fn shaders_zoomed_in_on() {
    if super::software() {
        return;
    }
    let test = "memory::shaders_zoomed_in_on";
    let size = (1100, 900);
    let (out, close) = (Look::new(-10.0, -10.0, 0.05, size), Look::new(-10.0, -10.0, 2.0, size));
    let _budget = Budget::of(256 << 10);
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        let stage = open.start(close);
        let shown = stage.still();
        let near = held_soon(stage);
        stage.look(out);
        // Tiles of all of a file this small are drawn at a pixel a unit, and
        // may have them back once, so the least it comes to
        let mut soon = near;
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            soon = soon.min(stats().lock().unwrap().image_bytes >> 10);
            std::thread::sleep(Duration::from_millis(2));
        }
        let rested = stage.sleep() >> 10;
        println!("{test}: {near} KB of images close up, {soon} KB soon after back out, {rested} KB rested long");
        assert!(soon <= rested * 6 / 5, "{test}: {soon} KB of images are kept back out, where {rested} KB are needed");
        stage.look(close);
        let again = stage.still();
        // One of a pixel's 16 samples on an edge can tip either way by which
        // tiles are drawn together, as from another corner the edge is
        // rounded to another 8000th of a pixel. Each is as right as the
        // other, a few pixels of a million by up to 16 levels in any scene
        println!("{test}: {} pixels are off by more than 1", again.apart(&shown, 1).pixels);
        check(test, &again, "close up again", &shown, &Allow { most: 16, some: 5, line: 1 });
    });
}

/// Nor is the view said to be still while what shaders drew, made small as
/// it was zoomed out of, is on its way back
#[test]
fn still_once_shaders_are_sharp() {
    if super::software() {
        return;
    }
    let test = "memory::still_once_shaders_are_sharp";
    let (out, close) = (Look::new(-10.0, -10.0, 0.05, (1100, 900)), Look::new(-10.0, -10.0, 2.0, (1100, 900)));
    let _budget = Budget::of(256 << 10);
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        let stage = open.start(close);
        let shown = stage.still();
        stage.look(out);
        held_soon(stage);
        effects::HELD.store(true, Ordering::SeqCst);
        stage.look(close);
        let early = stage.ask(Till::Still).recv_timeout(Duration::from_millis(1500));
        effects::HELD.store(false, Ordering::SeqCst);
        assert!(early.is_err(), "{test}: still, with what shaders drew yet to come back");
        // As `edits::REDRAWN`
        check(test, &stage.still(), "close up before", &shown, &Allow { most: 16, some: 1000, line: 2 });
    });
}

/// What shaders drew that's still on its way back once the view's rested is
/// drawn as it comes: taken for no more than another size of it, tiles showed
/// it as small as it was far out till they were next drawn
#[test]
fn shaders_back_after_a_rest() {
    if super::software() {
        return;
    }
    let test = "memory::shaders_back_after_a_rest";
    let (out, close) = (Look::new(-10.0, -10.0, 0.05, (1100, 900)), Look::new(-10.0, -10.0, 2.0, (1100, 900)));
    open("scenes/shaders", true, |open| {
        let mut close_up = |rested: bool| {
            open.stage.forget();
            let stage = open.start(out);
            stage.still();
            stage.sleep();
            effects::HELD.store(rested, Ordering::SeqCst);
            stage.look(close);
            if rested {
                stage.rest(Till::Drawn);
                stage.sleep();
            }
            effects::HELD.store(false, Ordering::SeqCst);
            stage.still()
        };
        let shown = close_up(false);
        check(test, &close_up(true), "with them back at once", &shown, &near("shaders"));
    });
}

/// Shaders put off as others ran, and asked for bigger before their turn came,
/// stay as big as asked for last
#[test]
fn shaders_put_off_zooming_in() {
    if super::software() {
        return;
    }
    let test = "memory::shaders_put_off_zooming_in";
    let (out, close) = (Look::new(-10.0, -10.0, 0.05, (1100, 900)), Look::new(-10.0, -10.0, 2.0, (1100, 900)));
    let _budget = Budget::of(256 << 10);
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        let stage = open.start(close);
        stage.rest(Till::Still);
        // Made small, for them to be asked for bigger close up again
        stage.look(out);
        held_soon(stage);
        INPUTS_HELD.store(true, Ordering::SeqCst);
        stage.rerun();
        LATER_HELD.store(true, Ordering::SeqCst);
        // Answered once the pass that may be running them is over
        let later = left(stage, "effects to run later");
        INPUTS_HELD.store(false, Ordering::SeqCst);
        stage.look(close);
        stage.rest(Till::Drawn);
        down_to(stage, "effects' runs", 0);
        LATER_HELD.store(false, Ordering::SeqCst);
        assert!(later > 0, "{test}: no shader was put off");
        // What was put off is sent at once, and comes a little after
        down_to(stage, "effects to run later", 0);
        std::thread::sleep(Duration::from_millis(500));
        stage.rest(Till::Still);
        let shown = stage.still();
        stage.rerun();
        check(test, &shown, "run again close up", &stage.still(), &Allow { most: 1, some: 0, line: 0 });
    });
}

/// Shaders whose images can't be had, or no sharper than they're here, run
/// without them once, ask for no more of them at rest, and run again on them
/// once they do come
#[test]
fn shaders_on_images_that_never_come() {
    if super::software() {
        return;
    }
    let test = "memory::shaders_on_images_that_never_come";
    let look = Look::new(-10.0, -10.0, 1.0, (1100, 900));
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        let shown = open.start(look).still();
        for small in [false, true] {
            open.stage.forget();
            if small {
                open.stage.come(10.0);
            }
            *open.stage.images.lost.lock().unwrap() = true;
            let stage = open.start(look);
            stage.rest(Till::Still);
            let asked = stage.images.asked.load(Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(1500));
            let more = stage.images.asked.load(Ordering::SeqCst) - asked;
            *stage.images.lost.lock().unwrap() = false;
            assert!(more == 0, "{test}: {more} images asked for again at rest, small copies here: {small}");
            assert!(left(stage, "images failed") > 0, "{test}: no image was missing");
            // Asked for again as more is drawn, once a while has gone by
            let until = Instant::now() + within(20);
            while left(stage, "images failed") > 0 {
                assert!(Instant::now() < until, "{test}: the images weren't asked for again, small copies here: {small}");
                stage.look(Look::new(40.0, 40.0, 1.0, (1100, 900)));
                stage.rest(Till::Drawn);
                stage.look(look);
                stage.rest(Till::Drawn);
            }
            // As `edits::REDRAWN`
            check(test, &stage.still(), "once the images came", &shown, &Allow { most: 16, some: 1000, line: 2 });
        }
    });
}

/// A photo cropped, turned or tiled in what it fills is asked for as big as
/// it's needed the first time. It was asked for as big as what it fills, then
/// again once here, a third of a page's photos twice
#[test]
fn photos_are_asked_for_once() {
    let test = "memory::photos_are_asked_for_once";
    for scene in ["images", "photos", "turned_things", "formats"] {
        open(&format!("scenes/{scene}"), true, |open| {
            open.stage.forget();
            DECODED.lock().unwrap().replace(Vec::new());
            open.start(super::view(scene, "x1")).still();
            let had = DECODED.lock().unwrap().take().unwrap();
            let mut keys: Vec<&str> = had.iter().map(|one| &*one.0).collect();
            keys.sort_unstable();
            keys.dedup();
            println!("{test}: {scene}'s {} images had {} times", keys.len(), had.len());
            assert_eq!(keys.len(), had.len(), "{test}: some of {scene}'s images were had again: {:?}", had.iter().map(|one| (&one.0[..one.0.len().min(6)], one.1, one.2)).collect::<Vec<_>>());
        });
    }
}

/// The size Figma says a photo has, which it's asked for by, is the size it's
/// decoded at, its sides swapped for one its file has turned on its side
#[test]
fn photos_are_as_big_as_figma_says() {
    let test = "memory::photos_are_as_big_as_figma_says";
    let mut turned = 0;
    for scene in ["images", "photos", "formats"] {
        let fixture = Fixture::open(&data().join(format!("scenes/{scene}.zip")));
        let page = Page::read(&fixture.frames[0]);
        for paint in page.painted("IMAGE") {
            let paint = page.painted_with(paint);
            let side = |name: &str| paint.get(name).and_then(Value::num).map(|side| side as u32);
            let Some(Value::Bytes(hash)) = paint.get("image").and_then(|image| image.get("hash")) else { continue };
            let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
            let Some(bytes) = fixture.image(&hash) else { continue };
            let (img, _) = run::ready(bytes, 1e6, None).unwrap();
            let said = side("originalImageWidth").zip(side("originalImageHeight"));
            assert_eq!(said, Some(img.original), "{test}: {scene}'s {hash}");
            turned += (img.original == (36, 48)) as usize;
        }
    }
    assert!(turned > 0, "{test}: none was turned");
}

/// Images made smaller at rest are noted in the tiles that drew them, to be
/// drawn again with what changes over them. A small part of a tile that's
/// drawn again leaves the rest as noted
#[test]
fn images_made_smaller_under_tiles() {
    let test = "memory::images_made_smaller_under_tiles";
    open("scenes/images", true, |open| {
        let look = super::scenes::first("images");
        open.stage.forget();
        // As big as they're shown close up
        let stage = open.start(look.zoomed(look.scale * 4.0));
        stage.still();
        stage.look(look);
        let shown = stage.still();
        let had = stats().lock().unwrap().image_bytes >> 10;
        let left = stage.sleep() >> 10;
        println!("{test}: {left} KB of images at rest, of {had}");
        assert!(left < had, "{test}: no image was made smaller");
        for place in [[2.0, 2.0, 16.0, 16.0], [60.0, 60.0, 80.0, 80.0]] {
            stage.soil(look, &[place]);
            check(test, &stage.still(), "before", &shown, &near("images"));
        }
    });
}

/// Shaders run once the images they wait for come, though the view was found
/// to show those smaller meanwhile, as where something else draws them too
#[test]
fn shaders_on_images_shown_small() {
    if super::software() {
        return;
    }
    let test = "memory::shaders_on_images_shown_small";
    let look = Look::new(-10.0, -10.0, 1.0, (1100, 900));
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        let shown = open.start(look).still();
        open.stage.forget();
        open.stage.come(150.0);
        open.stage.images.hold(true);
        let stage = open.start(look);
        let until = Instant::now() + within(20);
        while left(stage, "effects waiting") == 0 {
            assert!(Instant::now() < until, "{test}: no shader waited");
            std::thread::sleep(Duration::from_millis(5));
        }
        // All of them
        std::thread::sleep(Duration::from_millis(500));
        stage.lessen();
        stage.images.hold(false);
        stage.rest(Till::Still);
        check(test, &stage.still(), "with none here before", &shown, &Allow { most: 1, some: 0, line: 0 });
    });
}

/// Images shaders in view run on are had before the others in it, as those
/// show nothing till they've run
#[test]
fn images_of_shaders_come_first() {
    let test = "memory::images_of_shaders_come_first";
    let look = Look::new(-10.0, -10.0, 1.0, (1100, 900));
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        open.stage.images.hold(true);
        let stage = open.start(look);
        let until = Instant::now() + within(20);
        while left(stage, "effects waiting") == 0 {
            assert!(Instant::now() < until, "{test}: no shader waited");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(200));
        let ranks = stage.images.requests.ranks();
        stage.images.hold(false);
        stage.still();
        assert!(!ranks.is_empty() && ranks.iter().all(|&rank| rank == 0.0), "{test}: they come as {ranks:?}, not first");
    });
}

/// Shaders put off as others run keep the images they're to run on, though
/// there's no room for them. Let go of as they waited their turn, those were
/// fetched, decoded and copied to the GPU again for each few that ran, most of
/// what a file fetched as it opened
#[test]
fn shaders_put_off_keep_their_images() {
    if super::software() {
        return;
    }
    let test = "memory::shaders_put_off_keep_their_images";
    let look = Look::new(-10.0, -10.0, 0.05, (1100, 900));
    let _budget = Budget::of(256 << 10);
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        open.stage.images.hold(true);
        let stage = open.start(look);
        let until = Instant::now() + within(20);
        while left(stage, "effects waiting") == 0 {
            assert!(Instant::now() < until, "{test}: no shader waited");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(500));
        INPUTS_HELD.store(true, Ordering::SeqCst);
        LATER_HELD.store(true, Ordering::SeqCst);
        stage.images.hold(false);
        // Those that run on what others draw wait on
        let until = Instant::now() + within(20);
        while left(stage, "effects to run later") == 0 || !stage.images.idle() {
            assert!(Instant::now() < until, "{test}: no shader was put off");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(1000));
        let (later, asked) = (left(stage, "effects to run later"), stage.images.asked.load(Ordering::SeqCst));
        INPUTS_HELD.store(false, Ordering::SeqCst);
        LATER_HELD.store(false, Ordering::SeqCst);
        down_to(stage, "effects to run later", 0);
        down_to(stage, "effects waiting", 0);
        down_to(stage, "effects' runs", 0);
        let again = stage.images.asked.load(Ordering::SeqCst) - asked;
        println!("{test}: {later} shaders put off, {again} images asked for once their turn came");
        assert_eq!(again, 0, "{test}: images were let go of as {later} shaders waited their turn on them");
    });
}

/// Shaders draw the same whichever copy of their images is here first: none,
/// the smallest, or as big as they come, for something close up. Each runs
/// once, not on a small copy and again on the one it takes
#[test]
fn shaders_on_any_copy_of_images() {
    if super::software() {
        return;
    }
    let test = "memory::shaders_on_any_copy_of_images";
    let look = Look::new(-10.0, -10.0, 1.0, (1100, 900));
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        let runs = || EFFECTS_RUN.swap(0, Ordering::Relaxed);
        runs();
        let shown = open.start(look).still();
        let once = runs();
        for (copy, width) in [("the smallest", 10.0), ("the biggest", 1e6)] {
            open.stage.forget();
            open.stage.come(width);
            // A JPEG's smaller copies are decoded at their size, close to what
            // halving a bigger one makes but not the same
            check(test, &open.start(look).still(), &format!("on {copy} copy"), &shown, &Allow { most: 8, some: 24, line: 0 });
            let ran = runs();
            assert_eq!(ran, once, "{test}: with {copy} copy here shaders ran {ran} times, and {once} with none");
        }
    });
}

/// Zooming in elsewhere, images seen lately are made small once they're far
/// past what images may take, not kept till the zoom's over, and are sharp
/// again back where they are
#[test]
fn images_zoomed_away_from() {
    let test = "memory::images_zoomed_away_from";
    let size = (820, 720);
    let look = Look::new(20.0, 20.0, 3.0, size);
    let _budget = Budget::of(1 << 20);
    open("scenes/images", true, |open| {
        open.stage.forget();
        let stage = open.start(look);
        let shown = stage.still();
        let before = held_soon(stage);
        let mut least = before;
        for step in 0..250 {
            // The processor may not have drawn any of them yet
            if step >= 150 && !(super::software() && least * 3 > before * 2) {
                break;
            }
            let at = 20.0 + (step + 1) as f64 * 60.0;
            stage.look(Look::new(at, at, 3.0 * ((step + 1) as f64 / 75.0).exp2(), size));
            std::thread::sleep(Duration::from_millis(if step < 150 { 8 } else { 100 }));
            least = least.min(stats().lock().unwrap().image_bytes >> 10);
        }
        println!("{test}: {before} KB of images seen, {least} KB kept zooming in elsewhere");
        assert!(least * 3 <= before * 2, "{test}: {least} KB of images are kept zooming in elsewhere, of {before} KB seen");
        stage.look(look);
        check(test, &stage.still(), "back there", &shown, &Allow { most: 1, some: 0, line: 0 });
    });
}

/// Images made small or sharp again while the view moves leave little of what
/// they took behind, in what Skia keeps to use again or in Vello's pictures
/// of them, rather than all of it till nothing's made for a while
#[test]
fn images_let_go_of_moving() {
    let test = "memory::images_let_go_of_moving";
    let size = (1100, 900);
    let _budget = Budget::of(1 << 20);
    open("scenes/images", true, |open| {
        open.stage.forget();
        let fixture = open.fixture.clone();
        open.stage.add_images(&fixture.enlarged(3));
        let stage = open.start(Look::new(0.0, 0.0, 6.0, size));
        stage.still();
        let (mut images, mut unused, mut gone) = ((usize::MAX, 0), 0, 0);
        let mut heard = || {
            let [held, _, skia, vello] = HOLDS.each_ref().map(|held| held.load(Ordering::Relaxed) >> 10);
            images = (images.0.min(held), images.1.max(held));
            (unused, gone) = (unused.max(skia), gone.max(vello));
        };
        // Over each of them and away, a few times
        for step in 0..300 {
            let at = [(0.0, 0.0), (280.0, 0.0), (560.0, 0.0), (0.0, 140.0), (280.0, 140.0), (9000.0, 9000.0)][step / 10 % 6];
            stage.look(Look::new(at.0 + (step % 10) as f64, at.1, 6.0, size));
            for _ in 0..4 {
                std::thread::sleep(Duration::from_millis(2));
                heard();
            }
        }
        println!("{test}: {} to {} KB of images, at most {unused} KB unused in Skia's cache and {gone} KB of images gone kept by Vello", images.0, images.1);
        assert!(unused <= UNUSED_MOST >> 10, "{test}: Skia keeps {unused} KB nothing uses");
        assert!(gone <= 16 << 10, "{test}: Vello keeps {gone} KB of images let go of");
    });
}

/// Images that come bigger zooming in don't leave those they replace held by
/// Vello's pictures of them, though more is held in all than before they came
#[test]
fn images_come_bigger() {
    let test = "memory::images_come_bigger";
    let size = (3000, 2000);
    open("scenes/images", true, |open| {
        open.stage.forget();
        let fixture = open.fixture.clone();
        open.stage.add_images(&fixture.enlarged(3));
        let stage = open.start(Look::new(0.0, 0.0, 0.8, size));
        stage.still();
        let mut gone = 0;
        for scale in [1.7, 3.4, 6.8] {
            stage.look(Look::new(0.0, 0.0, scale, size));
            let since = Instant::now();
            while since.elapsed() < Duration::from_millis(1500) {
                gone = gone.max(HOLDS[3].load(Ordering::Relaxed) >> 10);
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        println!("{test}: at most {gone} KB of images replaced kept by Vello, of {} KB", stats().lock().unwrap().image_bytes >> 10);
        assert!(gone <= 10 << 10, "{test}: Vello keeps {gone} KB of images bigger ones replaced");
    });
}

/// JPEGs whose sides don't halve evenly come as sharp zoomed in on as opened
/// there: a pixel bigger than they're taken in at, they were turned down, and
/// stayed blurry
#[test]
fn odd_jpegs_sharp_zoomed_in() {
    let test = "memory::odd_jpegs_sharp_zoomed_in";
    super::close();
    open("scenes/images", true, |open| {
        let jpegs = open.fixture.jpegs(1023);
        open.stage.add_images(&jpegs);
        let near = super::scenes::first("images");
        let fresh = open.fresh(near);
        let kept = || stats().lock().unwrap().image_bytes >> 10;
        let needs = kept();
        open.stage.forget();
        let stage = open.start(near.zoomed(near.scale * 0.1));
        stage.still();
        stage.look(near);
        let shown = stage.still();
        println!("{test}: {} KB of images, {needs} KB opened there", kept());
        assert!(kept() >= needs, "{test}: {} KB of images zoomed in, where opened there has {needs} KB", kept());
        check(test, &shown, "opened there", &fresh, &SAMPLED);
    });
    super::close();
}

/// Images fetched for a view gone by are turned down once what's here of them
/// is made smaller far out, and come as sharp as they're needed after. One
/// that was still to be fetched came as big as before, was turned down too,
/// and stayed blurry zoomed in on less than that
#[test]
fn images_made_smaller_as_they_come() {
    let test = "memory::images_made_smaller_as_they_come";
    let at = |scale: f64| Look::new(0.0, 0.0, scale, (1100, 900));
    let (out, near, nearer, close) = (at(0.1), at(0.4), at(0.8), at(3.4));
    let bytes = || stats().lock().unwrap().image_bytes;
    // Near, they take four times as much
    const SMALL: usize = 3 << 20;
    open("scenes/images", true, |open| {
        let fixture = open.fixture.clone();
        open.stage.add_images(&fixture.enlarged(3));
        let mut fresh = |look: Look| {
            open.stage.forget();
            open.start(look).still()
        };
        let (small, sharp) = (fresh(out), fresh(nearer));
        // Each time as if fetched before the view was zoomed out, then when
        // it's yet to be
        for width in [Some(1.0), Some(100_000.0), None] {
            open.stage.forget();
            let stage = open.start(near);
            stage.still();
            stage.images.hold(true);
            stage.look(close);
            stage.rest(Till::Shown);
            stage.look(out);
            {
                let _budget = Budget::of(64 << 10);
                let since = Instant::now();
                // Drawn before there was no room, it's only fitted `NEEDED_FOR` later
                while bytes() > SMALL && since.elapsed() < within(30) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            let left = bytes();
            println!("{test}: {} KB of images once made smaller far out", left >> 10);
            assert!(left <= SMALL, "{test}: {left} bytes of images, not made smaller");
            if let Some(width) = width {
                stage.come(width);
                check(test, &stage.still(), "far out, with those from before come", &small, &super::near("images"));
            }
            stage.look(nearer);
            stage.rest(Till::Shown);
            stage.images.hold(false);
            check(test, &stage.still(), "zoomed in on again", &sharp, &super::near("images"));
        }
    });
}

/// Far out, images custom effects ran on go soon after those have, though
/// there's room for them, not once the view's been left alone for long
#[test]
fn images_shaders_ran_on_soon() {
    if super::software() {
        return;
    }
    let test = "memory::images_shaders_ran_on_soon";
    open("scenes/shaders", true, |open| {
        open.stage.forget();
        let stage = open.start(Look::new(-10.0, -10.0, 0.05, (1100, 900)));
        let soon = held_soon(stage);
        let shown = stage.still();
        let left = stage.sleep() >> 10;
        println!("{test}: {soon} KB of images soon after opening, {left} KB left alone for long");
        assert!(soon <= left + 400, "{test}: {soon} KB of images are kept, where {left} KB are needed");
        check(test, &stage.still(), "before that", &shown, &Allow { most: 1, some: 0, line: 0 });
    });
}

/// Images made smaller once the view rests leave what's drawn as it is, for
/// as long as it takes: each drawn again took as much memory as moving, and
/// had the next made smaller only once that was over
#[test]
fn nothing_drawn_at_rest() {
    let test = "memory::nothing_drawn_at_rest";
    let _budget = Budget::of(256 << 10);
    let scenes: &[_] = if super::software() { &["images", "photos"] } else { &["images", "photos", "shaders"] };
    for name in scenes {
        open(&format!("scenes/{name}"), true, |open| {
            // Many times bigger than they're shown, as photos are
            let fixture = open.fixture.clone();
            open.stage.add_images(&fixture.enlarged(4));
            open.stage.forget();
            // Out, in on a place of it, where the rest's let go of, and out
            let first = super::scenes::first(name);
            let out = first.zoomed(first.scale * 0.3);
            let stage = open.start(out);
            stage.still();
            for step in (0..90).chain((0..90).rev()) {
                stage.look(out.zoomed(out.scale * (step as f64 / 14.0).exp2()));
                std::thread::sleep(Duration::from_millis(8));
            }
            stage.look(out);
            let shown = stage.still();
            let drawn = || super::super::DRAWN_IN_TEST[0].load(Ordering::Relaxed) + super::super::TILES_DRAWN[0].load(Ordering::Relaxed);
            let kept = || stats().lock().unwrap().image_bytes >> 10;
            let before = (drawn(), kept());
            // Past `NEEDED_FOR`. Where the processor draws, till none have
            // been made smaller for as long, as it takes a while to get to
            // them, and has them so in a few goes
            let rested = Duration::from_millis(11_500);
            let (began, mut last) = (Instant::now(), (Instant::now(), kept()));
            while last.0.elapsed() < rested && began.elapsed() < 4 * rested {
                std::thread::sleep(Duration::from_millis(100));
                if super::software() && kept() != last.1 {
                    last = (Instant::now(), kept());
                }
            }
            let after = (drawn(), kept());
            let least = stage.sleep() >> 10;
            println!("{test}: {name}: {} drawn at rest, images {} KB, then {} KB, {least} KB rested long", after.0 - before.0, before.1, after.1);
            assert!(after.0 == before.0, "{test}: {name}: {} views and tiles drawn at rest", after.0 - before.0);
            assert!(after.1 <= least * 6 / 5, "{test}: {name}: {} KB of images long after moving, where {least} KB are needed", after.1);
            check(test, &stage.still(), "once rested", &shown, &Allow { most: 1, some: 0, line: 0 });
            stage.add_images(&fixture);
            stage.forget();
        });
    }
}

/// Images that come in sharper up close have nothing further out drawn
/// again that had them big enough
#[test]
fn sharper_up_close() {
    let test = "memory::sharper_up_close";
    for name in ["images", "photos"] {
        open(&format!("scenes/{name}"), true, |open| {
            let fixture = open.fixture.clone();
            open.stage.add_images(&fixture.enlarged(4));
            open.stage.forget();
            let first = super::scenes::first(name);
            let (out, up) = (first.zoomed(first.scale * 0.3), first.zoomed(first.scale * 5.0));
            let stage = open.start(out);
            let shown = stage.still();
            let asked = stage.images.asked.load(Ordering::SeqCst);
            stage.look(up);
            let close = stage.still();
            let asked = stage.images.asked.load(Ordering::SeqCst) - asked;
            assert!(asked > 0, "{test}: {name}: nothing asked for up close");
            let drawn = || [super::super::DRAWN_IN_TEST[0].load(Ordering::Relaxed), super::super::TILES_DRAWN[0].load(Ordering::Relaxed), super::super::TILES_DRAWN[1].load(Ordering::Relaxed)];
            let before = drawn();
            stage.look(out);
            let last = stage.still();
            let after = drawn();
            println!("{test}: {name}: {asked} asked for up close, {} views and {} tiles drawn back out, {} again", after[0] - before[0], after[1] - before[1], after[2] - before[2]);
            assert!(after[2] == before[2], "{test}: {name}: {} tiles drawn again", after[2] - before[2]);
            check(test, &last, "back out", &shown, &Allow { most: 1, some: 0, line: 0 });
            // Up close they show as they came
            stage.forget();
            stage.look(up);
            check(test, &close, "up close", &stage.still(), &Allow { most: 1, some: 0, line: 0 });
            stage.add_images(&fixture);
            stage.forget();
        });
    }
}

/// With far less room than what's in view takes, drawing still comes to an
/// end, rather than images made smaller and had again over and over
#[test]
fn no_room_for_images() {
    let test = "memory::no_room_for_images";
    for (scene, size) in [("scenes/shaders", (1100, 900)), ("scenes/images", (820, 720))] {
        if super::software() && scene.ends_with("shaders") {
            continue;
        }
        for room in [1 << 10, 256 << 10] {
            let _budget = Budget::of(room);
            open(scene, true, |open| {
                open.stage.forget();
                let stage = open.start(Look::new(-10.0, -10.0, 0.05, size));
                for scale in [0.05, 1.0, 0.3, 2.0, 0.05] {
                    stage.look(Look::new(-10.0, -10.0, scale, size));
                    stage.still();
                }
                let before = stage.images.asked.load(Ordering::SeqCst);
                // Images are fitted to the view again meanwhile
                std::thread::sleep(Duration::from_millis(1500));
                stage.still();
                let more = stage.images.asked.load(Ordering::SeqCst) - before;
                assert!(more == 0, "{test}: {more} images of {scene} asked for again at rest with room for {} KB", room >> 10);
            });
        }
    }
}

/// Far from more images than are kept, the tile of the whole file has each
/// it lets go of once, not over and over, each drawing it again
#[test]
fn images_far_off() {
    let test = "memory::images_far_off";
    let size = (820, 720);
    let _placeholders = Set::to(&PLACEHOLDERS_IN_TEST, 1 << 10);
    open("scenes/images", true, |open| {
        open.stage.forget();
        let stage = open.start(Look::new(9000.0, 9000.0, 1.0, size));
        stage.still();
        // Till those kept in case they're needed again are let go
        std::thread::sleep(Duration::from_secs(11));
        let left = stage.sleep();
        let before = stage.images.asked.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_secs(5));
        let after = stage.images.asked.load(Ordering::SeqCst);
        println!("{test}: {before} asked for, {} more at rest, {left} bytes kept", after - before);
        assert!(left <= 1 << 10, "{test}: {left} bytes of images are kept");
        if after != before {
            fail(test, &[], &format!("{} images were asked for again with nothing changing", after - before));
        }
    });
}

/// Tiles kept while the view moves, to be soon back over, go once it's rested
#[test]
fn tiles_moved_off() {
    let test = "memory::tiles_moved_off";
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    let look = look.zoomed(look.scale * 1.2).on_pixels();
    open("scenes/dense", true, |open| {
        let stage = open.start(look);
        let rested = |stage: &mut super::Stage| {
            stage.still();
            // Past `IDLE`
            std::thread::sleep(Duration::from_millis(3600));
            stats().lock().unwrap().tile_bytes >> 20
        };
        let before = rested(stage);
        for step in (0..120).chain((0..120).rev()) {
            stage.look(look.moved(step as f64 * 20.0, 0.0));
            std::thread::sleep(Duration::from_millis(8));
        }
        let mut after = rested(stage);
        // Drawing in software, it may only come to rest a while later
        let since = Instant::now();
        while after > before + 10 && since.elapsed() < within(20) {
            after = rested(stage);
        }
        println!("{test}: {before} MB of tiles at rest, and {after} MB after a pan away and back, {:.1} s later", since.elapsed().as_secs_f64());
        // A row of them stays drawn ahead of where it was last headed
        assert!(before > 0 && after <= before + 10, "{test}: {before} MB of tiles at rest, but {after} MB after a pan away and back");
    });
}

/// A page close up, with images still coming till what's drawn meanwhile is,
/// given to `each` with when Vello drew at which levels. The levels between
/// the view and the furthest are as many as it's close up
fn images_coming(each: impl FnOnce(&mut super::Stage, Look, Vec<(Instant, f32)>)) {
    let look = Look { size: (1600, 1000), ..super::scenes::first("emoji") };
    let look = look.zoomed(look.scale * 24.0).on_pixels();
    open("scenes/emoji", true, |open| {
        // One this page doesn't show, so what it's drawn from stays the same
        let other = Fixture::open(&data().join("scenes/images.zip"));
        open.stage.add_images(&other);
        let other = other.hashes().next().unwrap();
        let drawn = || {
            let levels = LEVELS_DRAWN.lock().unwrap();
            let levels = levels.as_ref().unwrap();
            (levels.len(), levels.iter().map(|(_, px)| px.to_bits()).filter(|px| f32::from_bits(*px) < look.scale as f32).collect::<crate::native_renderer::fast::HashSet<_>>().len())
        };
        // After another file, all of whose levels are drawn
        open.start(look).still();
        open.stage.come_unshown(other);
        LEVELS_DRAWN.lock().unwrap().replace(Vec::new());
        let stage = open.start(look);
        // Till a level is there besides the furthest, however long that takes
        let (began, mut last, mut since) = (Instant::now(), 0, Instant::now());
        while (drawn().1 < 2 || since.elapsed() < Duration::from_secs(2)) && began.elapsed() < within(20) {
            stage.come_unshown(other);
            std::thread::sleep(Duration::from_millis(50));
            if drawn().0 > last {
                (last, since) = (drawn().0, Instant::now());
            }
        }
        let levels = LEVELS_DRAWN.lock().unwrap().take().unwrap();
        each(stage, look, levels);
    });
}

/// While images come, as a file opens, only the nearest of the levels between
/// the view and the furthest is drawn ahead, as each is drawn again as they
/// come, over and over, and what's encoded for all took a hundred MB where
/// opening takes the most. The others are there once no more do
#[test]
fn levels_as_images_come() {
    let test = "memory::levels_as_images_come";
    images_coming(|stage, look, coming| {
        LEVELS_DRAWN.lock().unwrap().replace(Vec::new());
        stage.still();
        let after = LEVELS_DRAWN.lock().unwrap().take().unwrap();
        // Those further out than the view, nearest first
        let further = |drawn: &[(Instant, f32)]| {
            let mut levels: Vec<f32> = drawn.iter().map(|(_, px)| *px).filter(|px| *px < look.scale as f32).collect();
            levels.sort_by(|a, b| b.total_cmp(a));
            levels.dedup();
            levels
        };
        let (first, rest) = (further(&coming), further(&after));
        println!("{test}: at {}, levels {first:?} were drawn ahead as images came, and {rest:?} after", look.scale);
        // The nearest and the furthest, then those between them
        assert!(first.len() == 2, "{test}: levels {first:?} were drawn ahead as images came, and {rest:?} after");
        assert!(rest.len() > 1 && rest.iter().all(|px| *px < first[0] && *px > first[1]), "{test}: only levels {rest:?} are drawn ahead once no more images come, after {first:?}");
    });
}

/// Once they've begun to be drawn, images the view doesn't show, as those
/// each asks for, don't hold the others up. The view's own do
#[test]
fn levels_not_held_by_theirs() {
    let test = "memory::levels_not_held_by_theirs";
    let other = Fixture::open(&data().join("scenes/images.zip"));
    let other = other.hashes().next().unwrap();
    images_coming(|stage, look, _| {
        let further = || {
            let levels = LEVELS_DRAWN.lock().unwrap();
            let further: std::collections::BTreeSet<u32> = levels.as_ref().unwrap().iter().map(|(_, px)| *px).filter(|px| *px < look.scale as f32).map(f32::to_bits).collect();
            further
        };
        LEVELS_DRAWN.lock().unwrap().replace(Vec::new());
        // Quiet for as long as it takes for the first to be drawn
        let began = Instant::now();
        while further().is_empty() && began.elapsed() < within(10) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let first = further().len();
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(2) {
            stage.come_unshown(other);
            std::thread::sleep(Duration::from_millis(20));
        }
        let meanwhile = further();
        stage.still();
        let all = further();
        LEVELS_DRAWN.lock().unwrap().take();
        println!("{test}: {first} levels drawn as more images began to come, {} as they did and {} in all", meanwhile.len(), all.len());
        assert!(all.len() > 1 && meanwhile == all, "{test}: {} of {} levels were drawn while images the view doesn't show came", meanwhile.len(), all.len());
    });
}

/// Zooming out as they come still finds a level as sharp as it needs
#[test]
fn zoomed_as_images_come() {
    let test = "memory::zoomed_as_images_come";
    images_coming(|stage, look, _| {
        SHOWN.lock().unwrap().replace(Vec::new());
        COARSE_SHOWN.lock().unwrap().replace(Vec::new());
        stage.look(look.zoomed(look.scale / 1.9).on_pixels());
        let since = Instant::now();
        while SHOWN.lock().unwrap().as_ref().unwrap().is_empty() && since.elapsed() < within(5) {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(100));
        SHOWN.lock().unwrap().take();
        let shown = COARSE_SHOWN.lock().unwrap().take().unwrap();
        let most = |of: fn(&(Instant, f64, f64)) -> f64| shown.iter().map(of).fold(0.0, f64::max);
        let (coarse, nothing) = (most(|shown| shown.1), most(|shown| shown.2));
        println!("{test}: {} frames, at most {coarse:.2} halvings too coarse, and {nothing:.3} of the view with nothing", shown.len());
        assert!(!shown.is_empty() && coarse < 0.2 && nothing < 0.01, "{test}: of {} frames, {coarse:.2} halvings too coarse at most, and {nothing:.3} of the view with nothing", shown.len());
    });
}

/// What Skia uploads through is little once it's asleep, 8 MB before for the
/// 128 KB it keeps there
#[test]
fn uploads_small_asleep() {
    let test = "memory::uploads_small_asleep";
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    open("scenes/dense", true, |open| {
        let stage = open.start(look);
        for step in 0..30 {
            stage.look(look.zoomed(look.scale * (1.0 + step as f64 / 10.0)).on_pixels());
            std::thread::sleep(Duration::from_millis(8));
        }
        stage.look(look);
        stage.still();
        // Past `IDLE`
        std::thread::sleep(Duration::from_millis(3600));
        stage.sleep();
        let held = committed::uploads();
        println!("{test}: {held} MB to upload through asleep");
        assert!((1..=3).contains(&held), "{test}: {held} MB to upload through asleep");
    });
}

/// Textures kept to use again go once it's asleep, and what's drawn next is
/// as it was
#[test]
fn no_spares_asleep() {
    let test = "memory::no_spares_asleep";
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    let look = look.zoomed(look.scale * 1.2).on_pixels();
    let away = look.moved(300.0, 200.0);
    open("scenes/dense", true, |open| {
        let stage = open.start(look);
        stage.still();
        for step in 0..60 {
            stage.look(look.moved(step as f64 * 20.0, 0.0));
            std::thread::sleep(Duration::from_millis(8));
        }
        stage.look(away);
        let shown = stage.still();
        stage.look(look);
        stage.still();
        // Past `IDLE`, when those only shown moments ago are let go of
        std::thread::sleep(Duration::from_millis(3600));
        stage.sleep();
        let spares = super::super::SPARES_IN_TEST.load(Ordering::Relaxed);
        println!("{test}: {spares} textures to spare asleep");
        assert!(spares <= 1, "{test}: {spares} textures kept to use again asleep");
        stage.look(away);
        check(test, &stage.still(), "after sleeping", &shown, &near("dense"));
    });
}

/// So is it in a file others edit, drawn again every few seconds, which never
/// sleeps for as long as they do
#[test]
fn heap_given_back_edited() {
    let test = "memory::heap_given_back_edited";
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    let free = || {
        let [_, used, committed] = super::heap::heaps();
        committed.saturating_sub(used) >> 10
    };
    open("scenes/dense", true, |open| {
        let stage = open.start(look);
        stage.still();
        let given = || super::super::GIVEN_BACK.load(Ordering::SeqCst);
        // It's done before what's next, however long it takes here
        let settled = |stage: &mut super::Stage| {
            stage.still();
            let since = Instant::now();
            while super::super::GIVING.load(Ordering::SeqCst) > 0 && since.elapsed() < within(20) {
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        // Of edits a second apart, and how many times it was given back
        let edited = |stage: &mut super::Stage, seconds: usize| {
            let before = given();
            for _ in 0..seconds {
                stage.later(Duration::from_secs(1));
                stage.soil(look, &[[2.0, 2.0, 16.0, 16.0]]);
                settled(stage);
            }
            given() - before
        };
        // Not only once after the view's moved, as what's in use just then is
        // let go of later, and nothing tells of that
        let times = edited(stage, 95);
        assert!(times >= 2, "{test}: given back {times} times in a minute and a half of edits");
        // As files being opened let go of, till Windows has kept enough of it
        for _ in 0..60 {
            if free() > 64 << 10 {
                break;
            }
            std::thread::scope(|scope| {
                let made: Vec<_> = (0..8).map(|thread| scope.spawn(move || (0..12000).map(|at| vec![1u8; 200 + (at * 7919 + thread) % 9000]).collect::<Vec<_>>())).collect();
                let made: Vec<_> = made.into_iter().map(|made| made.join().unwrap()).collect();
                drop(made);
            });
        }
        let before = free();
        edited(stage, 35);
        let after = free();
        println!("{test}: given back {times} times, {before} KB of the heap free, then {after} after more edits");
        assert!(after <= before / 2, "{test}: {after} KB of the heap free after half a minute of edits, of {before}");
        // Nor for good once nothing's edited any more
        let mut left = |seconds: u64| {
            let before = given();
            stage.later(Duration::from_secs(seconds));
            settled(stage);
            given() - before
        };
        left(35);
        left(35);
        let more: usize = (0..3).map(|_| left(35)).sum();
        assert!(more == 0, "{test}: given back {more} times more with nothing edited");
    });
}

/// What's drawn for views gone by is let go of asleep a part at a time, with
/// the heap given back between, as whatever's allocated meanwhile waits for
/// all there is to give back
#[test]
fn heap_given_back_in_parts() {
    let test = "memory::heap_given_back_in_parts";
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    // Drawn over longer than those unused are kept, the first would be gone
    let _all = Set::to(&super::super::FRAGMENTS_STAY, true);
    open("scenes/dense", true, |open| {
        let stage = open.start(look);
        stage.still();
        let kept = left(stage, "fragments");
        super::super::LET_GO.lock().unwrap().clear();
        stage.sleep();
        let since = Instant::now();
        while super::super::GIVING.load(Ordering::SeqCst) > 0 && since.elapsed() < within(20) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let parts = super::super::LET_GO.lock().unwrap().clone();
        println!("{test}: {kept} drawn let go of in {} parts, {parts:.1?}", parts.len() + 1);
        assert!(kept > 256, "{test}: only {kept} drawn");
        assert!(parts.first().is_some_and(|(first, _)| *first <= 64) && parts.len() > 2, "{test}: {kept} drawn were let go of in parts of {parts:?}");
    });
}

/// It's no longer asked for once something stirs, as nothing's allocated
/// while it's given back, which a frame drawn just then would wait for, and
/// asked for again at the next rest
#[test]
fn heap_not_given_back_moving() {
    let test = "memory::heap_not_given_back_moving";
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    let asked = || super::super::ASKED.load(Ordering::SeqCst);
    open("scenes/dense", true, |open| {
        let stage = open.start(look);
        for (what, moved) in [("input", false), ("the view", true)] {
            stage.still();
            // As it's skipped for as long as others are at the heap
            let skipped = Set::to(&super::super::SKIPPED_IN_TEST, usize::MAX);
            let before = asked();
            stage.sleep();
            let since = Instant::now();
            while asked() < before + 3 && since.elapsed() < within(5) {
                std::thread::sleep(Duration::from_millis(1));
            }
            let tries = asked() - before;
            if moved {
                stage.look(look.moved(20.0, 0.0));
            } else {
                super::super::stir();
            }
            std::thread::sleep(Duration::from_millis(100));
            let stopped = asked();
            std::thread::sleep(Duration::from_millis(400));
            let after = asked() - stopped;
            drop(skipped);
            stage.still();
            let given = super::super::GIVEN_BACK.load(Ordering::SeqCst);
            stage.later(Duration::from_secs(31));
            let since = Instant::now();
            while super::super::GIVEN_BACK.load(Ordering::SeqCst) == given && since.elapsed() < within(5) {
                std::thread::sleep(Duration::from_millis(5));
            }
            let again = super::super::GIVEN_BACK.load(Ordering::SeqCst) - given;
            println!("{test}: asked for {tries} times, {after} once {what} stirred, and given back {again} times at the next rest");
            assert!(tries >= 3, "{test}: only asked for {tries} times while it's skipped");
            assert!(after == 0, "{test}: asked for {after} times once {what} stirred");
            assert!(again > 0, "{test}: not asked for again after {what} stirred");
        }
    });
}

/// Turned off, what's free of the heap is given back too, as nothing draws
/// that would do so asleep
#[test]
fn heap_given_back_off() {
    let test = "memory::heap_given_back_off";
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    let free = || {
        let [_, used, committed] = super::heap::heaps();
        committed.saturating_sub(used) >> 10
    };
    let mut before = 0;
    let skipped = Set::to(&super::super::SKIPPED_IN_TEST, 0);
    open("scenes/dense", true, |open| {
        let stage = open.start(look);
        stage.still();
        // As a file being opened lets go of
        std::thread::scope(|scope| {
            let made: Vec<_> = (0..8).map(|thread| scope.spawn(move || (0..4000).map(|at| vec![1u8; 200 + (at * 7919 + thread) % 9000]).collect::<Vec<_>>())).collect();
            let made: Vec<_> = made.into_iter().map(|made| made.join().unwrap()).collect();
            drop(made);
        });
        before = free();
        // Which it's done at times, once each is as good as never
        skipped.0.store(2, Ordering::SeqCst);
    });
    super::close();
    let since = std::time::Instant::now();
    let mut after = usize::MAX;
    while since.elapsed() < within(10) && after > before / 2 {
        // Looking holds the heap, and none of it's given back meanwhile
        std::thread::sleep(Duration::from_secs(2));
        after = free();
    }
    println!("{test}: {before} KB of the heap free, then {after} once off");
    assert!(after <= before / 2, "{test}: {after} KB of the heap free once off, of {before}");
}

/// Nor asked for any more once it's on again, which it'd hold up
#[test]
fn heap_not_given_back_on_again() {
    let test = "memory::heap_not_given_back_on_again";
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    let asked = || super::super::ASKED.load(Ordering::SeqCst);
    open("scenes/dense", true, |open| drop(open.start(look).still()));
    let _skipped = Set::to(&super::super::SKIPPED_IN_TEST, usize::MAX);
    let before = asked();
    super::close();
    let since = Instant::now();
    while asked() == before && since.elapsed() < within(10) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let off = asked() - before;
    let on = open("scenes/dense", true, |open| {
        open.start(look).still();
        let before = asked();
        std::thread::sleep(Duration::from_millis(300));
        asked() - before
    });
    println!("{test}: asked for {off} times once off, and {on} once on again");
    assert!(off > 0, "{test}: never asked for once off");
    assert_eq!(on, 0, "{test}: asked for as it draws again");
}

/// Nor as a slow computer's just drawn it, as long after it came as it's else
/// left at rest for, with the view as likely as not moved next
#[test]
fn heap_not_given_back_just_drawn() {
    let test = "memory::heap_not_given_back_just_drawn";
    super::close();
    open("scenes/dense", true, |open| {
        let _skipped = Set::to(&super::super::SKIPPED_IN_TEST, usize::MAX);
        let _slow = Set::to(&VELLO_PACE, 250);
        let stage = open.start(Look { size: (1600, 1000), ..super::scenes::first("dense") });
        stage.later(Duration::from_secs(31));
        stage.still();
        let before = super::super::ASKED.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(300));
        let asked = super::super::ASKED.load(Ordering::SeqCst) - before;
        println!("{test}: asked for {asked} times once drawn");
        assert_eq!(asked, 0, "{test}: asked for just as it's drawn");
    });
}

/// Asleep, the lines paths are simplified to are in a few blocks rather than
/// thousands between what was let go of, what's free of the heap is given
/// back, and what's drawn next is as it was
#[test]
fn heap_given_back_asleep() {
    let test = "memory::heap_given_back_asleep";
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    let away = look.moved(300.0, 200.0);
    open("scenes/dense", true, |open| {
        let stage = open.start(look);
        stage.still();
        stage.look(away);
        let shown = stage.still();
        let free = || {
            let [_, used, committed] = super::heap::heaps();
            committed.saturating_sub(used) >> 10
        };
        // Some of it for good, between what tests before this one left
        let had = free();
        // As a file being opened lets go of, made on many threads and of
        // every size, which Windows keeps some of
        std::thread::scope(|scope| {
            let made: Vec<_> = (0..8).map(|thread| scope.spawn(move || (0..4000).map(|at| vec![1u8; 200 + (at * 7919 + thread) % 9000]).collect::<Vec<_>>())).collect();
            let made: Vec<_> = made.into_iter().map(|made| made.join().unwrap()).collect();
            drop(made);
        });
        let (kept, blocks) = super::super::super::vello::simple_blocks();
        let before = free();
        stage.sleep();
        // It's done once asleep, on another thread, which waits for whatever
        // else a busy computer runs. Windows' software renderer keeps
        // megabytes of the heap free of its own
        let software = super::software();
        let (most, patience) = if software { (before.saturating_sub(1), 60) } else { (had + before.saturating_sub(had) / 2, 5) };
        let since = std::time::Instant::now();
        while since.elapsed() < Duration::from_secs(patience) && (free() > most || super::super::super::vello::simple_blocks().1 > 16) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let (after, (left, packed)) = (free(), super::super::super::vello::simple_blocks());
        println!("{test}: {kept} paths' lines in {blocks} blocks, then {left} in {packed}, {had} KB of the heap free, {before} once more was let go of, then {after}");
        assert!(left > 100 && packed <= 16, "{test}: {left} paths' lines in {packed} blocks asleep");
        assert!(after <= most, "{test}: {after} KB of the heap free asleep, of {before}, and {had} before");
        stage.look(look);
        stage.look(away);
        check(test, &stage.still(), "after sleeping", &shown, &near("dense"));
    });
}

/// Closed, the last tab's scene, images and what shaders drew are let go of
/// as its last render's memory is, down to what's held with nothing opened,
/// and opened again it's drawn as it was. Kept till another was, they stayed
/// for as long as only Home was open
#[test]
fn closed_tab_let_go() {
    let test = "memory::closed_tab_let_go";
    for (scene, size) in [("images", (820, 720)), ("shaders", (1100, 900)), ("dense", (1600, 1000))] {
        if super::software() && scene == "shaders" {
            continue;
        }
        let look = Look { size, ..super::scenes::first(scene) };
        super::close();
        open(&format!("scenes/{scene}"), true, |open| {
            let empty = open.stage.sizes();
            let textures = || super::super::super::present::HELD.load(Ordering::Relaxed) >> 20;
            let mut shown = None;
            for turn in 1..=2 {
                let stage = open.start(look);
                let drawn = stage.still();
                match &shown {
                    None => shown = Some(drawn),
                    Some(first) => check(test, &drawn, "before it was closed", first, &near(scene)),
                }
                let (opened, gpu_opened) = (textures(), super::opening::used().0);
                let (tab, _) = stage.here();
                stage.closed(&tab);
                // One left hidden long ago, closed right after it
                stage.closed("another");
                let left = |stage: &super::Stage| {
                    let had = |what: &str| empty.iter().find(|(other, _)| *other == what).map_or(0, |(_, had)| *had);
                    stage.sizes().into_iter().filter(|(what, left)| *left > had(what)).map(|(what, left)| format!("{what}: {}, then {left}", had(what))).collect::<Vec<_>>()
                };
                // Past `IDLE`, and till the present thread's looked
                let since = Instant::now();
                while since.elapsed() < within(10) && (textures() > 0 || !left(stage).is_empty()) {
                    std::thread::sleep(Duration::from_millis(100));
                }
                println!("{test}: {scene}: {opened} MB of textures, then {}, {gpu_opened} MB on the GPU, then {}, {:.1} s after it's closed", textures(), super::opening::used().0, since.elapsed().as_secs_f64());
                let left = left(stage);
                assert!(left.is_empty(), "{test}: {scene}: closed {turn} times, these are left:\n  {}", left.join("\n  "));
                assert!(opened > 0 && textures() == 0, "{test}: {scene}: closed {turn} times, {} MB of textures are left", textures());
                // What the GPU driver compiles goes on for a while at first
                let rests = (0..20).any(|_| {
                    let busy = super::steady::cpu_time();
                    std::thread::sleep(Duration::from_millis(500));
                    super::steady::cpu_time() - busy < 0.1
                });
                assert!(rests, "{test}: {scene}: it's still busy with no tab left");
            }
        });
        super::close();
    }
}

/// Nor is anything kept once a tab left hidden is closed after the one shown
/// last: its images and what shaders drew stayed till another was opened
#[test]
fn hidden_tab_closed_last() {
    let test = "memory::hidden_tab_closed_last";
    let look = Look { size: (820, 720), ..super::scenes::first("images") };
    super::close();
    open("scenes/images", true, |open| {
        let empty = open.stage.sizes();
        open.start(look).still();
        let (hidden, _) = open.stage.here();
        open.start(look.moved(200.0, 100.0)).still();
        let stage = &mut open.stage;
        let (shown, _) = stage.here();
        stage.closed(&shown);
        // Past `IDLE`, so the one shown is let go of before the other
        std::thread::sleep(Duration::from_millis(4600));
        stage.closed(&hidden);
        let left = |stage: &super::Stage| {
            let had = |what: &str| empty.iter().find(|(other, _)| *other == what).map_or(0, |(_, had)| *had);
            stage.sizes().into_iter().filter(|(what, left)| *left > had(what)).map(|(what, left)| format!("{what}: {}, then {left}", had(what))).collect::<Vec<_>>()
        };
        let since = Instant::now();
        while since.elapsed() < within(10) && !left(stage).is_empty() {
            std::thread::sleep(Duration::from_millis(100));
        }
        let left = left(stage);
        assert!(left.is_empty(), "{test}: these are left:\n  {}", left.join("\n  "));
    });
    super::close();
}

/// A tab closed takes nothing from one left hidden, which comes back with
/// its scene and its images, none of them asked for again
#[test]
fn closed_tab_leaves_hidden() {
    let test = "memory::closed_tab_leaves_hidden";
    open("scenes/images", true, |open| {
        let look = Look { size: (820, 720), ..super::scenes::first("images") };
        let shown = open.start(look).still();
        for late in [false, true] {
            let stage = &mut open.stage;
            let (tab, at) = stage.here();
            open.start(look.moved(200.0, 100.0)).still();
            let stage = &mut open.stage;
            let asked = stage.images.asked.load(Ordering::SeqCst);
            let (other, _) = stage.here();
            stage.closed(&other);
            if late {
                // Home's shown in between, for longer than `IDLE`
                std::thread::sleep(Duration::from_millis(4600));
            }
            let sizes = stage.sizes();
            let parked = sizes.iter().find(|(what, _)| *what == "trees parked").unwrap().1;
            assert!(parked > 0, "{test}: the hidden tab's scene is gone");
            stage.back(tab, at);
            stage.nudge(|_| {});
            check(test, &stage.still(), "before it was hidden", &shown, &near("images"));
            let asked = stage.images.asked.load(Ordering::SeqCst) - asked;
            println!("{test}: {asked} images asked for again");
            assert!(asked == 0, "{test}: {asked} images asked for again");
        }
    });
}

/// What images a tab closed had are let go of with another still open, once
/// it's rested, and none of the other's: small copies of all there had been
/// in any file since stayed, for as long as one was open
#[test]
fn closed_tab_images_let_go() {
    let test = "memory::closed_tab_images_let_go";
    super::close();
    let open = |name: &str| Fixture::open(&data().join(format!("scenes/{name}.zip")));
    let (kept, closed) = (open("photos"), open("images"));
    let mut stage = super::Stage::open(&kept.with(&[closed.clone()]), true, None);
    let look = Look { size: (820, 720), ..super::scenes::first("photos") };
    stage.tab("kept").send(&kept.frames[0], |header| look.put(header));
    let shown = stage.still();
    stage.sleep();
    let (held, at) = (left(&stage, "images"), stage.here());
    stage.tab("closed").send(&closed.frames[0], |header| Look { size: look.size, ..super::scenes::first("images") }.put(header));
    stage.still();
    let both = left(&stage, "images");
    stage.closed("closed");
    stage.back(at.0, at.1);
    stage.look(look);
    stage.still();
    stage.sleep();
    let after = left(&stage, "images");
    println!("{test}: {held} images, {both} with another file open, {after} once it's closed");
    assert!(held > 0 && both > held && after == held, "{test}: {held} images, {both} with another file open, {after} once it's closed");
    check(test, &stage.still(), "before the other", &shown, &near("photos"));
}

/// The interface font each tab opened hands over, the same one as the last's,
/// isn't kept once more for each: what it's drawn with stays in Skia's caches,
/// and it with it
#[test]
fn fonts_of_tabs_closed() {
    let test = "memory::fonts_of_tabs_closed";
    super::close();
    let font = std::fs::read(data().join("inter.ttf")).unwrap();
    let visits = |count: usize| {
        for _ in 0..count {
            overlay::add_font("Inter", &font).unwrap();
            overlay::draw_in("Inter", "A frame's name");
        }
        super::heap::heaps()[1]
    };
    let before = visits(3);
    let after = visits(40);
    let more = after.saturating_sub(before);
    println!("{test}: {} KB more of the heap in use after 40 more tabs, of a font of {} KB", more >> 10, font.len() >> 10);
    assert!(more < 2 * font.len(), "{test}: {} KB more of the heap in use after 40 more tabs, of a font of {} KB", more >> 10, font.len() >> 10);
}

/// A hidden tab closed while the one shown has rested for long already has
/// its images let go of then, not once the one shown is drawn again
#[test]
fn closed_tab_let_go_at_rest() {
    let test = "memory::closed_tab_let_go_at_rest";
    super::close();
    let open = |name: &str| Fixture::open(&data().join(format!("scenes/{name}.zip")));
    let (kept, closed) = (open("photos"), open("images"));
    let mut stage = super::Stage::open(&kept.with(&[closed.clone()]), true, None);
    let size = (820, 720);
    stage.tab("closed").send(&closed.frames[0], |header| Look { size, ..super::scenes::first("images") }.put(header));
    stage.still();
    stage.tab("kept").send(&kept.frames[0], |header| Look { size, ..super::scenes::first("photos") }.put(header));
    stage.still();
    // Rests as long as it takes to let go of all it does, one after another
    let rest = |stage: &super::Stage, enough: &dyn Fn(usize) -> bool| {
        let since = Instant::now();
        loop {
            stage.later(Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(100));
            let images = left(stage, "images");
            if since.elapsed() > Duration::from_secs(2) && enough(images) || since.elapsed() > within(10) {
                return images;
            }
        }
    };
    let both = rest(&stage, &|_| true);
    stage.closed("closed");
    let after = rest(&stage, &|images| images < both);
    println!("{test}: {both} images at rest with the other hidden, {after} once it's closed");
    assert!(after > 0 && after < both, "{test}: {both} images at rest with the other hidden, {after} once it's closed");
}

/// Images still to be fetched for a tab aren't once another's shown, whose page
/// may not have them and whose own would wait behind them, and are again as it's
/// come back to
#[test]
fn images_of_a_tab_left() {
    let test = "memory::images_of_a_tab_left";
    super::close();
    let open = |name: &str| Fixture::open(&data().join(format!("scenes/{name}.zip")));
    let (first, other) = (open("images"), open("photos"));
    let look = |name: &str| Look { size: (820, 720), ..super::scenes::first(name) };
    let mut stage = super::Stage::open(&first.with(&[other.clone()]), true, None);
    let queued = |stage: &super::Stage| {
        let queue = stage.images.requests.queue.lock().unwrap();
        [&first, &other].map(|of| queue.iter().filter(|request| of.image(request.key.split('#').next().unwrap()).is_some()).count())
    };
    stage.images.hold(true);
    stage.tab("left").send(&first.frames[0], |header| look("images").put(header));
    stage.rest(Till::Shown);
    let (before, at) = (queued(&stage), stage.here());
    stage.tab("shown").send(&other.frames[0], |header| look("photos").put(header));
    stage.rest(Till::Shown);
    let after = queued(&stage);
    println!("{test}: {before:?} images to be fetched, {after:?} once another tab's shown");
    assert!(before[0] > 0 && after[1] > 0, "{test}: {before:?} images were to be fetched, then {after:?}");
    assert_eq!(after[0], 0, "{test}: images of the tab left are still to be fetched");
    stage.back(at.0, at.1);
    stage.look(look("images"));
    stage.rest(Till::Shown);
    stage.images.hold(false);
    let shown = stage.still();
    stage.forget();
    stage.tab("again").send(&first.frames[0], |header| look("images").put(header));
    let fresh = stage.still();
    check(test, &shown, "drawn from nothing", &fresh, &near("images"));
    // Left with all of them on their way, given up on, and come back to with
    // nothing drawn since that would ask for them
    stage.forget();
    stage.images.requests.ask_of(Some("briefly"));
    stage.images.hold(true);
    stage.tab("briefly").send(&first.frames[0], |header| look("images").put(header));
    stage.still();
    let away = stage.images_given_up();
    stage.images.requests.ask_of(None);
    stage.images.hold(false);
    std::thread::sleep(Duration::from_millis(300));
    let (waiting, asked) = (queued(&stage)[0], stage.images.asked.load(Ordering::SeqCst));
    std::thread::sleep(Duration::from_millis(100));
    println!("{test}: {away} images given up on, {waiting} waiting for their tab's page");
    assert_eq!(stage.images.asked.load(Ordering::SeqCst), asked, "{test}: images asked for with no page to ask");
    stage.images.requests.ask_of(Some("briefly"));
    check(test, &stage.still(), "come back to with some on their way", &fresh, &near("images"));
    assert!(away > 0 && waiting == away, "{test}: {away} images given up on, {waiting} waited for their tab's page");
}

/// Nor is what's still on its way as the last tab's closed kept as it comes,
/// images or what shaders draw, with nothing to draw them till another's opened
#[test]
fn closed_as_images_come() {
    let test = "memory::closed_as_images_come";
    super::close();
    for name in ["images", "shaders"] {
        if name == "shaders" && super::software() {
            continue;
        }
        let fixture = Fixture::open(&data().join(format!("scenes/{name}.zip")));
        let look = Look { size: (820, 720), ..super::scenes::first(name) };
        let mut stage = super::Stage::open(&fixture, true, None);
        stage.images.hold(name == "images");
        effects::HELD.store(name == "shaders", Ordering::SeqCst);
        stage.tab("closed").send(&fixture.frames[0], |header| look.put(header));
        stage.rest(Till::Drawn);
        let units = left(&stage, "units");
        stage.closed("closed");
        down_to(&stage, "units", 0);
        let queued = stage.images.requests.queue.lock().unwrap().len();
        // As those being fetched as it was closed, and the shaders running
        if name == "images" {
            stage.come(400.0);
        }
        effects::HELD.store(false, Ordering::SeqCst);
        stage.images.hold(false);
        std::thread::sleep(Duration::from_millis(1500));
        let kept = left(&stage, "images");
        println!("{test}: {name}, {units} units, {queued} images to be fetched and {kept} kept once it's closed");
        assert!(units > 0 && queued == 0 && kept == 0, "{test}: {name}, {units} units, {queued} images to be fetched and {kept} kept once it's closed");
        // And all of it's there again as it's opened again
        stage.tab("again").send(&fixture.frames[0], |header| look.put(header));
        let shown = stage.still();
        assert!(left(&stage, "images") > 0, "{test}: {name}, none came as it's opened again");
        stage.forget();
        stage.tab("fresh").send(&fixture.frames[0], |header| look.put(header));
        check(test, &shown, name, &stage.still(), &near(name));
    }
}

/// What the last frames read is let go of once the view's still, though no
/// frame's drawn after them: the tiles of all it had moved over stayed, tens
/// of megabytes, till it moved again
#[test]
fn frames_let_go_still() {
    let test = "memory::frames_let_go_still";
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    let look = look.zoomed(look.scale * 1.2).on_pixels();
    open("scenes/dense", true, |open| {
        let stage = open.start(look);
        let rested = |stage: &mut super::Stage| {
            stage.still();
            // Past `IDLE`, and long enough for the present thread to look
            std::thread::sleep(Duration::from_millis(4600));
            stage.sleep();
            // Those let go of are freed the next time each thread wakes
            std::thread::sleep(Duration::from_millis(2200));
            super::super::super::present::HELD.load(Ordering::Relaxed) >> 20
        };
        let before = rested(stage);
        for step in (0..120).chain((0..120).rev()) {
            stage.look(look.moved(step as f64 * 20.0, 0.0));
            std::thread::sleep(Duration::from_millis(8));
        }
        let after = rested(stage);
        println!("{test}: {before} MB of textures at rest, and {after} MB after a pan away and back");
        assert!(before > 0 && after <= before + 10, "{test}: {before} MB of textures at rest, but {after} MB after a pan away and back");
    });
}

/// Views whose blurs or images don't fit are drawn again coarser, once: not
/// each time, as when the tiles between, which fit, had the next as fine as
/// ever
#[test]
fn views_too_big_drawn_once() {
    let test = "memory::views_too_big_drawn_once";
    use crate::native_renderer::vello::BLUR_ROOM_IN_TEST;
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    let look = look.zoomed(look.scale * 0.7).on_pixels();
    let _room = Set::to(&BLUR_ROOM_IN_TEST, 256);
    open("scenes/dense", true, |open| {
        let stage = open.start(look);
        stage.still();
        let drawn = || [0, 1].map(|i| super::super::DRAWN_IN_TEST[i].load(Ordering::Relaxed));
        let before = drawn();
        for step in 1..40 {
            stage.look(look.zoomed(look.scale * (1.0 - (step % 5) as f64 * 0.02)).on_pixels());
            stage.still();
        }
        let after = drawn();
        let (views, again) = (after[1] - before[1], (after[0] - before[0]) - (after[1] - before[1]));
        println!("{test}: {views} views, {again} of them drawn again");
        // 8 to 15 when tiles had it forgotten
        assert!(views > 40 && again <= 3, "{test}: {again} of {views} views drawn again");
    });
}

/// Skia and Vello draw on one queue, as each takes 15 MB of the process's
/// memory and as much again of the GPU's
#[test]
fn one_queue() {
    let device = Device::open().unwrap();
    let gpu = Gpu::new(&device, 64, 64).unwrap();
    let vello = gpu.vello.as_ref().and_then(queue_of);
    assert!(vello.is_some_and(|queue| queue == gpu.queue), "memory::one_queue: Skia has a queue of its own");
}

/// No GPU but the one that's drawn with is opened, as its driver would keep
/// tens of MB. The same one can be listed twice, for a virtual display
#[test]
fn one_gpu() {
    let device = Device::open().unwrap();
    let ours = unsafe { device.device.GetAdapterLuid() };
    let opened = gpus(ours, vello::wgpu::Dx12Compiler::Fxc);
    assert_eq!(opened.iter().filter_map(luid).collect::<Vec<_>>(), [ours], "memory::one_gpu: others were opened");
    // And DXGI goes on listing them all
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1() }.unwrap();
    let listed = (0..).map_while(|at| unsafe { factory.EnumAdapters1(at) }.ok()).count();
    assert!(listed > 1, "memory::one_gpu: only {listed} listed");
}

/// Small images made smaller on the GPU share its memory, rather than take
/// 64 KiB each however small
#[test]
fn halved_share_memory() {
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let info = skia_safe::ImageInfo::new((256, 256), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
    let pixels: Vec<u8> = (0..256 * 256u32).flat_map(|at| [(at % 256) as u8, (at / 256) as u8, 128, 255]).collect();
    let image = skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&pixels), 256 * 4).unwrap();
    let big = super::super::super::draw::Img { image: super::super::upload(&mut gpu.context, image), original: (256, 256), area: None, opaque: false, stale: false, uploaded: None, known: None, cell: None };
    let heaps = || super::super::super::committed::holds().0.iter().map(|(all, _)| all << 10).sum::<u64>();
    let (mut kept, mut before) = (Vec::new(), (0, 0));
    // The first few have what's made once made
    for pass in 0..41 {
        let mut sheet = None;
        for _ in 0..10 {
            kept.push(super::super::halved(&mut gpu, &mut sheet, &big, 3, false).unwrap().image);
        }
        drop(sheet);
        let _ = gpu.context.flush_submit_and_sync_cpu();
        if pass == 0 {
            before = (gpu.used(), heaps());
        }
    }
    gpu.context.free_gpu_resources();
    super::super::super::committed::trim();
    let (took, held) = (gpu.used().saturating_sub(before.0) >> 10, heaps().saturating_sub(before.1));
    println!("memory::halved_share_memory: 400 images of 4 KiB take {took} KiB, {held} KiB of it in heaps");
    assert!(held < 400 * 12, "400 images of 4 KiB take {held} KiB of heaps");
    // Without a GPU, what draws in its place holds up to 10 MB more or less of
    // its own from a run to the next, with the same in heaps
    let each = if super::software() { 48 } else { 24 };
    assert!(took < 400 * each, "400 images of 4 KiB take {took} KiB");
    // Each is the one it's from, an eighth as big
    let last = kept.pop().unwrap().make_raster_image(&mut gpu.context, None).unwrap();
    assert_eq!((last.width(), last.height()), (32, 32));
    let last = last.peek_pixels().unwrap();
    for (x, y) in [(0, 0), (31, 0), (0, 31), (17, 9), (31, 31)] {
        let got = last.get_color((x, y));
        let near = |got: u8, at: i32| (got as i32 - (at * 8 + 4)).abs() <= 1;
        assert!(near(got.r(), x) && near(got.g(), y) && got.b().abs_diff(128) <= 1 && got.a() == 255, "{got:?} at {x},{y}");
    }
}

/// What copies images goes once none have come for a while, and is back for
/// the next
#[test]
fn what_copies_images() {
    open("scenes/photos", true, |open| {
        open.stage.forget();
        let look = Look::new(0.0, 0.0, 0.5, (1100, 900));
        open.start(look).still();
        let uploads = open.stage.images.requests.uploads.clone();
        // With the view still on the move
        for step in 0..300 {
            open.stage.look(look.moved((step % 20) as f64, 0.0));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(uploads.at_rest(), "what copied images is still held with none to copy");
        let (before, made) = (UPLOADED_HERE.load(Ordering::Relaxed), uploads.buffers_made());
        open.stage.forget();
        open.start(look).still();
        assert!(uploads.buffers_made() > made, "no image was copied");
        assert_eq!(UPLOADED_HERE.load(Ordering::Relaxed), before, "images the render thread copied to the GPU itself");
    });
}

/// MB of Vello's own GPU memory at most while `moves` goes on, and after
fn vello_held(moves: impl FnOnce()) -> (u64, u64) {
    *HELD.lock().unwrap() = Some((0, 0));
    moves();
    let (most, last) = HELD.lock().unwrap().take().unwrap();
    (most >> 20, last >> 20)
}

/// Moving over many blurs takes no more of Vello's memory than they need,
/// 260 MB before, and what they took goes a few seconds after they're
/// passed, while the view still moves
#[test]
fn vello_lets_go_moving() {
    let test = "memory::vello_lets_go_moving";
    let size = (1600, 1000);
    // It reserves memory in bigger steps without a GPU
    let few = if super::software() { 75 } else { 55 };
    open("scenes/blurs", true, |open| {
        let stage = open.start(Look::new(-10.0, -10.0, 2.0, size));
        stage.still();
        let (most, last) = vello_held(|| {
            for step in 0..20 {
                stage.look(Look::new(-10.0 + step as f64 * 20.0, -10.0, 2.0, size));
                stage.now();
            }
            let (passed, mut slowest, mut step) = (Instant::now(), Duration::ZERO, 0.0);
            // What's let go is seen to while drawing, which can take seconds
            // without a GPU, where it only has to go while the view moves
            let late = || super::software() && passed.elapsed() < Duration::from_secs(60) && HELD.lock().unwrap().is_some_and(|(_, last)| last >> 20 > few);
            while passed.elapsed() < Duration::from_millis(4600) + 4 * slowest || late() {
                step += 1.0;
                let began = Instant::now();
                stage.look(Look::new(step * 2.0, step, 24.0, (300, 200)));
                stage.now();
                slowest = slowest.max(began.elapsed());
            }
        });
        println!("{test}: {most} MB at most, {last} MB once passed");
        assert!(most > 0 && most <= 180, "{test}: Vello held {most} MB drawing many blurs");
        assert!(last <= few, "{test}: Vello held {last} MB still, 4.6 s after many blurs");
    });
}

/// Memory this process has that the GPU uses, its own and the processor's,
/// as D3D12 counts it, with what the driver keeps for itself
pub(super) fn gpu_used() -> u64 {
    gpu_used_of().iter().sum()
}

/// `gpu_used`'s own memory, and the processor's
pub(super) fn gpu_used_of() -> [u64; 2] {
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1() }.unwrap();
    let adapters: Vec<_> = (0..).map_while(|at| unsafe { factory.EnumAdapters1(at) }.ok()).filter_map(|adapter| adapter.cast::<IDXGIAdapter3>().ok()).collect();
    [DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL].map(|group| {
        let used = |adapter: &IDXGIAdapter3| {
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            unsafe { adapter.QueryVideoMemoryInfo(0, group, &mut info) }.ok()?;
            Some(info.CurrentUsage)
        };
        // Not all of them added up, as a card can be listed more than once
        adapters.iter().filter_map(used).max().unwrap_or(0)
    })
}

/// Moving goes on for hours without taking more and more of it
#[test]
fn moving_on_and_on() {
    let test = "memory::moving_on_and_on";
    let look = Look { size: (1600, 1000), ..super::scenes::first("dense") };
    let look = look.zoomed(look.scale * 1.2).on_pixels();
    open("scenes/dense", true, |open| {
        let stage = open.start(look);
        let mut used: Vec<u64> = Vec::new();
        for round in 0..10 {
            // Settled by the second, or on a slow computer by the fifth, from
            // where it's to stay as it is for longer
            if round == 5 && used[4] <= used[1] + 16 {
                break;
            }
            for step in 0..400 {
                let (sin, cos) = (step as f64 / 200.0 * std::f64::consts::TAU).sin_cos();
                stage.look(look.moved(1500.0 * (cos - 1.0), 900.0 * sin).zoomed(look.scale * (step as f64 / 200.0 * std::f64::consts::TAU).sin().exp2()));
                std::thread::sleep(Duration::from_millis(5));
            }
            stage.still();
            // Past `IDLE`
            std::thread::sleep(Duration::from_millis(3600));
            used.push(gpu_used() >> 20);
        }
        println!("{test}: MB at rest after each: {used:?}");
        assert!(used.len() == 5 || used[9] <= used[4] + 16, "{test}: more and more memory at rest after moving, in MB: {used:?}");
    });
}

/// Counts what each thread holds, but for Skia, which allocates its own
struct Counted;

#[global_allocator]
static COUNTED: Counted = Counted;

thread_local! {
    static HEAP: Cell<isize> = const { Cell::new(0) };
    static HIGHEST: Cell<isize> = const { Cell::new(0) };
    static MADE: Cell<u64> = const { Cell::new(0) };
}

/// How many this thread has made
pub fn made() -> u64 {
    MADE.get()
}

/// Allocations the threads that draw and show frames have made, as of their
/// last pass
pub static ALLOCATED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Says how many this thread, one of those, has made by now
pub fn allocated(thread: usize) {
    ALLOCATED[thread].store(MADE.get(), Ordering::Relaxed);
}

impl Counted {
    fn count(bytes: isize) {
        let _ = HEAP.try_with(|held| held.set(held.get() + bytes));
        let _ = HIGHEST.try_with(|highest| highest.set(highest.get().max(HEAP.get())));
        if bytes > 0 {
            let _ = MADE.try_with(|made| made.set(made.get() + 1));
        }
    }
}

unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::count(layout.size() as isize);
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        Self::count(layout.size() as isize);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        Self::count(-(layout.size() as isize));
        unsafe { System.dealloc(at, layout) }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        Self::count(size as isize - layout.size() as isize);
        unsafe { System.realloc(at, layout, size) }
    }
}

/// A scene's paths are held by Skia alone, not again by the tree or by what
/// draws them, and glyphs, which nothing draws, not at all, against what
/// Figma sent of it
#[test]
fn paths_held_once() {
    let test = "memory::paths_held_once";
    // All but paths takes more of the second
    for (name, most_held, most) in [("text", 0.4, 1.0), ("interface", 1.1, 1.7)] {
        let fixture = Fixture::open(&data().join(format!("scenes/{name}.zip")));
        let [most_held, most] = [most_held, most].map(|most| (fixture.frames[0].len() as f64 * most) as isize);
        let frame = Frame::parse(fixture.frames[0].clone()).unwrap();
        let (images, paths) = (HashMap::default(), Paths::default());
        let before = HEAP.get();
        let mut tree = Tree::new(Schema::current());
        tree.apply(&frame).unwrap();
        let scene = HEAP.get() - before;
        let units = tree.units().0;
        let before = HEAP.get();
        let mut encoder = Encoder::worker(&tree, &images, &paths, true, 4000, 4000);
        encoder.px = Some(1.0);
        let drawn: Vec<_> = units.iter().map(|unit| encoder.fragment(&unit.place, (unit.bounds.left, unit.bounds.top), 0)).collect();
        drop(encoder);
        let drawing = HEAP.get() - before;
        println!("{test}: {name}: {scene} bytes held of the scene, of {most_held}, {drawing} of drawing {} units, of {most}", drawn.len());
        assert!(scene > 0 && scene < most_held, "{name}: the scene holds {scene} bytes, over {most_held}");
        assert!(drawing > 0 && drawing < most, "{name}: drawing holds {drawing} bytes, over {most}");
    }
}

/// Neither a decoded image nor what effects drew is copied for Skia to make
/// smaller ones of, which are made again as it's copied to the GPU
#[test]
fn decoded_once() {
    let image = image::RgbaImage::from_fn(1024, 700, |x, y| image::Rgba([x as u8, y as u8, (x ^ y) as u8, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let (img, _) = run::ready(png.get_ref(), 1024.0, None).unwrap();
    assert_eq!((img.image.width(), img.image.height()), (1024, 700));
    assert!(!img.image.has_mipmaps(), "Skia made smaller copies of it");
    let drew = effects::shrunk(&vec![255; 640 * 400 * 4], 640, 400, 1.0, 640.0).unwrap();
    assert!(!drew.image.has_mipmaps(), "Skia made smaller copies of what effects drew");
}

/// Nor is one without alpha, most photos, in memory a second time as it gets
/// it: 8 at once are decoded as a file opens, tens of MB each
#[test]
fn photos_decoded_in_place() {
    let photo = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(1600, 1200, |x, y| image::Rgb([(x / 9) as u8, (y / 7) as u8, ((x + y) / 11) as u8])));
    for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg] {
        let mut bytes = std::io::Cursor::new(Vec::new());
        photo.write_to(&mut bytes, format).unwrap();
        let before = HEAP.get();
        HIGHEST.set(before);
        let (img, _) = run::ready(bytes.get_ref(), 1600.0, None).unwrap();
        let (most, whole) = (HIGHEST.get() - before, 1600 * 1200 * 4);
        assert_eq!((img.image.width(), img.image.height()), (1600, 1200));
        assert!(most < whole * 3 / 2, "{format:?}: {most} bytes to decode one of {whole}");
    }
}

/// A broken one saying it's huge takes no memory for that, which there may
/// be too little of, closing the app
#[test]
fn broken_sizes() {
    let mut failed = Vec::new();
    for (name, bytes) in broken_images::files() {
        let mut sizes = vec![(16000, 15000), (15000, 16000)];
        if name.ends_with(".png") {
            sizes.push((80_000_000, 1));
        }
        // As a photo of 8 MB would
        if !name.ends_with(".webp") {
            sizes.push((60000, 60000));
        }
        for (w, h) in sizes {
            let mut bytes = broken_images::sized(&bytes, w, h);
            if w == h {
                bytes.resize(8 << 20, 0);
            }
            for width in [1.0, f64::INFINITY] {
                let before = HEAP.get();
                HIGHEST.set(before);
                let made = run::ready(&bytes, width, None).is_ok();
                let most = HIGHEST.get() - before;
                if made || most > 4 << 20 {
                    failed.push(format!("{name} of {w} by {h} shown {width} wide: {} MB, made: {made}", most >> 20));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Nor is a big PNG whole at any time, or its smaller copies, beside the
/// texture it's copied into as it's decoded
#[test]
fn big_pngs_never_whole() {
    let test = "memory::big_pngs_never_whole";
    let gpu = Gpu::new(&super::super::super::present::Device::open().unwrap(), 64, 64).unwrap();
    let uploads = super::super::super::uploads::Uploads::default();
    uploads.start(&gpu.device);
    let image = image::RgbaImage::from_fn(3000, 2000, |x, y| image::Rgba([(x / 9) as u8, (y / 7) as u8, ((x + y) / 11) as u8, (x / 5) as u8]));
    for (image, name) in [(image::DynamicImage::ImageRgb8(image::DynamicImage::from(image.clone()).into_rgb8()), "opaque"), (image.into(), "clear")] {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        drop(image);
        let before = HEAP.get();
        HIGHEST.set(before);
        let (mut img, _) = run::ready_keeping(bytes.get_ref(), 3000.0, None, None, Some(&uploads)).unwrap();
        uploads.upload(&mut img);
        let (most, whole) = (HIGHEST.get() - before, 3000 * 2000 * 4);
        println!("{test}: {name}: {most} bytes held at most of {whole}");
        assert!(img.uploaded.is_some(), "{test}: it wasn't copied");
        assert!(most < whole / 3, "{test}: {name}: {most} bytes were held to decode and copy one of {whole}");
    }
}

/// A texture let go of before the GPU cleared it keeps its memory till it
/// has, as writing to memory that's freed loses the GPU, and no longer
#[test]
fn let_go_uncleared() {
    let test = "memory::let_go_uncleared";
    let device = super::super::super::present::Device::open().unwrap().device;
    let queue: ID3D12CommandQueue = unsafe { device.CreateCommandQueue(&Default::default()) }.unwrap();
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 256,
        Height: 256,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ..Default::default()
    };
    let (early, after) = committed::leave_in_test(&device, &queue, &desc);
    assert!(!early, "{test}: memory was freed with the GPU yet to clear it");
    assert!(after, "{test}: memory was kept once the GPU had cleared it");
}

/// Heaps are about as big as what's drawn to in them, rather than as the
/// largest there could be, 16 and 32 MB before for a texture of 3 and 13
#[test]
fn heaps_fit_targets() {
    let test = "memory::heaps_fit_targets";
    let device = super::super::super::present::Device::open().unwrap().device;
    let queue: ID3D12CommandQueue = unsafe { device.CreateCommandQueue(&Default::default()) }.unwrap();
    for (width, height, most) in [(1000, 700, 8), (2560, 1300, 16), (2048, 4096, 32)] {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: width,
            Height: height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        let held = committed::heap_in_test(&device, &queue, &desc);
        assert!(held <= most, "{test}: a heap of {held} MB for {width}x{height}");
    }
}

/// Clearing many textures at once, as opening a file does, leaves none of
/// what that took of ours once the next are cleared. The driver keeps some of
/// its own for good, more the further behind the GPU was
#[test]
fn clearing_many() {
    let test = "memory::clearing_many";
    let device = super::super::super::present::Device::open().unwrap().device;
    let queue: ID3D12CommandQueue = unsafe { device.CreateCommandQueue(&Default::default()) }.unwrap();
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 256,
        Height: 256,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ..Default::default()
    };
    let mut texture: Option<ID3D12Resource> = None;
    // Placed, as what's cleared is
    let mut heap: Option<ID3D12Heap> = None;
    let heap_desc = D3D12_HEAP_DESC { SizeInBytes: 1 << 20, Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }, Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, ..Default::default() };
    unsafe { device.CreateHeap(&heap_desc, &mut heap) }.unwrap();
    unsafe { device.CreatePlacedResource(&heap.unwrap(), 0, &desc, D3D12_RESOURCE_STATE_RENDER_TARGET, None, &mut texture) }.unwrap();
    let texture = texture.unwrap();
    let (most, left) = committed::clear_in_test(&device, &queue, &texture, &[1003, 50]);
    println!("{test}: cleared from {most} command allocators at most, {left} once the next were cleared");
    // Two to spare, and what the next are cleared from
    assert!(left <= 8, "{test}: {left} command allocators are kept once the next are cleared, of {most}");
}

/// A heap several things share stays as long as anything placed in it does,
/// though nothing else holds it. Skia gives back the place of what Vello may
/// still be drawing with, which can be the last in its heap
#[test]
fn heaps_stay_with_whats_in_them() {
    use std::sync::atomic::AtomicUsize;
    use windows::Win32::Graphics::Direct3D::ID3DDestructionNotifier;
    unsafe extern "system" fn gone(count: *mut std::ffi::c_void) {
        unsafe { &*count.cast::<AtomicUsize>() }.fetch_add(1, Ordering::SeqCst);
    }
    static GONE: AtomicUsize = AtomicUsize::new(0);
    let device = Device::open().unwrap().device;
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 256,
        Height: 256,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        ..Default::default()
    };
    let heap_desc = D3D12_HEAP_DESC { SizeInBytes: 1 << 20, Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }, Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES, ..Default::default() };
    let (mut heap, mut texture) = (None::<ID3D12Heap>, None::<ID3D12Resource>);
    unsafe { device.CreateHeap(&heap_desc, &mut heap) }.unwrap();
    let heap = heap.unwrap();
    unsafe { device.CreatePlacedResource(&heap, 0, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut texture) }.unwrap();
    unsafe { heap.cast::<ID3DDestructionNotifier>().unwrap().RegisterDestructionCallback(Some(gone), std::ptr::from_ref(&GONE).cast_mut().cast()) }.unwrap();
    drop(heap);
    assert_eq!(GONE.load(Ordering::SeqCst), 0, "memory::heaps_stay_with_whats_in_them: the heap went before what's in it");
    drop(texture);
    assert_eq!(GONE.load(Ordering::SeqCst), 1, "memory::heaps_stay_with_whats_in_them: the heap's never let go of");
}

/// The event the GPU says it's done with stays till the renderer lets go of
/// it, which sets it then: closed as nothing listened any more, another's
/// that had its number since was set instead
#[test]
fn gpu_done_event_stays() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetHandleInformation(handle: windows::Win32::Foundation::HANDLE, flags: *mut u32) -> i32;
    }
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let (wake, messages) = std::sync::mpsc::channel();
    gpu.watch(wake, std::sync::Arc::new(super::super::super::present::Hub::new()));
    let event = gpu.done.as_ref().unwrap().0;
    drop(messages);
    let done = gpu.signal();
    let until = Instant::now() + within(5);
    while gpu.passed() < done && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(1));
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(unsafe { GetHandleInformation(event, &mut 0) } != 0, "memory::gpu_done_event_stays: it's closed with the renderer still to set it");
}

/// The outlines of pages looked at before in the same tab, and of what's
/// been drawn otherwise since, step after step, go with what had them
#[test]
fn outlines_of_whats_gone() {
    let page = |name: &str| Page::read(&Fixture::open(&data().join(format!("scenes/{name}.zip"))).frames[0]);
    let taken = |tree: &mut Tree, body: Vec<u8>| tree.apply(&Frame::parse(body).unwrap()).map(|_| tree.forest.paths.len()).unwrap();
    let (mut dense, mut text) = (page("dense"), page("text"));
    let alone = taken(&mut Tree::new(Schema::current()), text.whole());
    let mut tree = Tree::new(Schema::current());
    taken(&mut tree, dense.whole());
    assert_eq!(taken(&mut tree, text.whole()), alone, "with the page before's");
    let shape = text.ids().into_iter().find(|id| text.node(*id).path().is_some()).expect("a shape");
    let mut most = 0;
    for _ in 0..alone + 2000 {
        let sent = text.edit(&[shape], |page, _, node| {
            let path = node.path().unwrap();
            *path = page.path(*path, |_| {});
        });
        most = most.max(taken(&mut tree, sent));
    }
    assert!(most <= alone * 5 / 4 + 1100, "{most} outlines, of a page of {alone}");
}

/// Should Figma ever send only the hash of an outline let go of, it's turned
/// down once, for the whole scene to come, and none are let go of from then on
#[test]
fn outlines_relied_on_stay() {
    let mut page = Page::read(&Fixture::open(&data().join("scenes/text.zip")).frames[0]);
    let mut tree = Tree::new(Schema::current());
    let mut apply = |body: Vec<u8>, sweep: bool| {
        let applied = tree.apply(&Frame::parse(body).unwrap()).map(|_| ());
        if sweep {
            tree.forest.sweep();
        }
        applied
    };
    let whole = page.whole();
    let shape = page.ids().into_iter().find(|id| page.node(*id).path().is_some()).expect("a shape");
    // The same page twice: what one has let go of, the other still has
    let mut other = page.clone();
    // Whose new nodes aren't named as the other's
    (0..100).for_each(|_| _ = page.add("GROUP", Vec::new()));
    let gone = other.edit(&[shape], |page, _, node| {
        let path = node.path().unwrap();
        *path = page.path(*path, |_| {});
    });
    let bare = page.edit(&[shape], |_, _, node| node.put((3.0, 0.0)));
    assert!(apply(whole.clone(), false).is_ok() && apply(gone.clone(), true).is_ok());
    let refused = apply(bare.clone(), false).expect_err("its outline was kept");
    assert!(refused.contains("isn't cached"), "{refused}");
    assert!(apply(whole, true).is_ok() && apply(gone, true).is_ok());
    apply(bare, false).expect("its outline there from then on");
}
