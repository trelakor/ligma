//! Edits and drags played back as Figma sent them, a step at a time. What's
//! shown after each has to be what it'd be had the page been opened like
//! that, with nothing left of how it was

use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use crate::native_renderer::effects::HELD;
use crate::native_renderer::validation::EXPECTED;

use super::super::{whole_along, PATCH_GRID};
use super::picture::Picture;
use super::stage::{Stage, Till, CODE_ASKED};
use super::{approved, check, fail, open, Allow, Look, Open};

/// What's drawn again of a tile has its edges cut otherwise than all of it
/// at once, which puts the odd pixel along them off by one of the samples
/// Vello takes of each, 16 of 255
const REDRAWN: Allow = Allow { most: 16, some: 1000, line: 2 };

/// Where it's slow, what's edited is drawn over what's kept of what's under
/// it till it's left alone. A shadow right under its shape then shows a
/// little around the edges they share
fn redrawn(edit: &str) -> Allow {
    match edit {
        "shadow-radius" => Allow { most: 32, ..REDRAWN },
        // An edge right where two of Vello's squares of 16 pixels meet can
        // have two samples tipped by how floats round, a hundred thousandth
        // of a pixel off as it's drawn from elsewhere
        _ if super::software() => Allow { most: 32, ..REDRAWN },
        _ => REDRAWN,
    }
}

const LOOK: Look = Look { x: 0.0, y: 0.0, scale: 1.0, size: (780, 680), dpr: 1.0 };

/// How many of the frames each step ends with
fn steps(open: &Open) -> Vec<usize> {
    open.fixture.meta["steps"].as_array().unwrap().iter().map(|step| step.as_u64().unwrap() as usize).collect()
}

/// Every step as drawn from nothing, with the frames up to it
fn afresh(open: &mut Open) -> Vec<Picture> {
    let fixture = open.fixture.clone();
    let steps = steps(open);
    let each = steps.into_iter().enumerate().map(|(index, upto)| {
        let key = format!("step {index}");
        if let Some(drawn) = open.fresh.get(&key) {
            return drawn.clone();
        }
        let stage = open.tab();
        for body in &fixture.frames[..upto] {
            stage.send(body, |header| LOOK.put(header));
        }
        let drawn = stage.still();
        open.fresh.insert(key, drawn.clone());
        drawn
    });
    each.collect()
}

/// After each step, as soon as it's drawn
fn each_step(edit: &str) {
    open(&format!("edits/{edit}"), true, |open| {
        let fresh = afresh(open);
        let (fixture, steps) = (open.fixture.clone(), steps(open));
        let stage = open.tab();
        let mut sent = 0;
        for (index, &upto) in steps.iter().enumerate() {
            for body in &fixture.frames[sent..upto] {
                stage.send(body, |header| LOOK.put(header));
            }
            sent = upto;
            check(&format!("edits::{edit}::each_step {index}"), &stage.now(), "drawn from nothing", &fresh[index], &redrawn(edit));
        }
    });
}

/// All of it as fast as a hand does it, then left alone: as the page is once
/// opened like that, sent whole
fn in_one_go(edit: &str) {
    open(&format!("edits/{edit}"), true, |open| {
        let fixture = open.fixture.clone();
        let (last, frames) = fixture.frames.split_last().unwrap();
        let stage = open.tab();
        stage.send(last, |header| LOOK.put(header));
        let opened = stage.still();
        let stage = open.tab();
        for body in frames {
            stage.send(body, |header| LOOK.put(header));
            std::thread::sleep(Duration::from_millis(6));
        }
        check(&format!("edits::{edit}::in_one_go"), &stage.still(), "opened like that", &opened, &REDRAWN);
    });
}

/// How far from what it was and what it is now a square of 10 pixels may be
const BETWEEN: u8 = 32;

/// Each frame the window shows as a step's drawn has all of it as it was or
/// as it is now, or between, never with something gone or elsewhere, and the
/// last is as it is now
fn never_flickers(edit: &str) {
    // Shaders take longer there than an edit waits for them
    if super::software() && edit.contains("shader") {
        return;
    }
    let test = format!("edits::{edit}::never_flickers");
    open(&format!("edits/{edit}"), true, |open| {
        let fresh = afresh(open);
        let (fixture, steps) = (open.fixture.clone(), steps(open));
        // Each step's frames, and the one before, as they look in squares of
        // 10 pixels. A step of a drag is many, as things move out of its way
        let stage = open.tab();
        let mut seen = vec![Vec::new(); steps.len()];
        let mut sent = 0;
        // What a shader drew before stands in for it under the layer's new
        // settings till it's drawn again, which is shown too
        let shaders = edit.contains("shader");
        for (index, &upto) in steps.iter().enumerate() {
            let held = shaders && index > 0;
            HELD.store(held, SeqCst);
            for body in &fixture.frames[sent..upto] {
                stage.send(body, |header| LOOK.put(header));
                if held {
                    stage.rest(Till::Drawn);
                    seen[index].push(stage.shown().coarse());
                }
                if index > 0 && upto - sent > 1 {
                    HELD.store(false, SeqCst);
                    seen[index].push(stage.now().coarse());
                    HELD.store(held, SeqCst);
                }
            }
            HELD.store(false, SeqCst);
            // As the next step's taken once this is shown
            if held {
                stage.now();
            }
            sent = upto;
            seen[index].push(fresh[index].coarse());
            if index > 0 {
                seen[index].push(fresh[index - 1].coarse());
            }
        }
        let stage = open.tab();
        for body in &fixture.frames[..steps[0]] {
            stage.send(body, |header| LOOK.put(header));
        }
        stage.now();
        for (index, step) in steps.windows(2).enumerate() {
            let index = index + 1;
            let (before, after) = (&fresh[index - 1], &fresh[index]);
            let mut looked = 0;
            let mut last = None;
            let act = |stage: &mut Stage| fixture.frames[step[0]..step[1]].iter().for_each(|body| stage.send(body, |header| LOOK.put(header)));
            let right = stage.watch(act, |shown| {
                let Some((_, _, shown)) = shown else {
                    fail(&test, &[("before", before), ("after", after)], &format!("the window showed nothing as step {index} was drawn"));
                };
                looked += 1;
                let squares = shown.coarse();
                for (at, now) in squares.rgba.chunks_exact(4).enumerate() {
                    let (x, y) = (at as u32 % squares.width, at as u32 / squares.width);
                    let (least, most) = seen[index].iter().fold(([255u8; 4], [0u8; 4]), |(least, most), seen| {
                        let one = seen.at(x, y);
                        (std::array::from_fn(|c| least[c].min(one[c])), std::array::from_fn(|c| most[c].max(one[c])))
                    });
                    if (0..4).any(|c| now[c] < least[c].saturating_sub(BETWEEN) || now[c] > most[c].saturating_add(BETWEEN)) {
                        fail(&test, &[("shown", &shown), ("before", before), ("after", after)], &format!("as step {index} was drawn, {},{} showed neither what was there nor what is now: {now:?}, between {least:?} and {most:?}", x * 10, y * 10));
                    }
                }
                let right = shown.apart(after, REDRAWN.most).within(&redrawn(edit));
                last = Some(shown);
                right
            });
            println!("{test} {index}: {looked} frames shown");
            // Nothing new to show where the step changes nothing
            if !right && !(looked == 0 && after.apart(before, REDRAWN.most).within(&REDRAWN)) {
                let last = last.as_ref().unwrap_or(before);
                fail(&test, &[("shown", last), ("after", after), ("differences", &last.differences(after))], &format!("the window never showed step {index}"));
            }
        }
    });
}

/// Another tab's opened while the edits before are still to be drawn, which
/// wait for their shaders, and stays the one shown
fn then_another_tab(edit: &str) {
    open(&format!("edits/{edit}"), true, |open| {
        let first = afresh(open).swap_remove(0);
        let (fixture, upto) = (open.fixture.clone(), steps(open)[0]);
        for edits in (2..=fixture.frames.len() - upto).take(6) {
            let stage = open.tab();
            for body in &fixture.frames[..upto] {
                stage.send(body, |header| LOOK.put(header));
            }
            stage.now();
            for body in &fixture.frames[upto..upto + edits] {
                stage.send(body, |header| LOOK.put(header));
                // Taken in, with its shader still to run
                std::thread::sleep(Duration::from_millis(4));
            }
            let stage = open.tab();
            for body in &fixture.frames[..upto] {
                stage.send(body, |header| LOOK.put(header));
            }
            check(&format!("edits::another_tab_after::{} {edits}", edit.replace('-', "_")), &stage.still(), "the tab opened last", &first, &REDRAWN);
        }
    });
}

mod another_tab_after {
    #[test]
    fn resize_a_shader() {
        super::then_another_tab("resize-a-shader");
    }
    #[test]
    fn shader_fill() {
        super::then_another_tab("shader-fill");
    }
    #[test]
    fn shader_picked() {
        super::then_another_tab("shader-picked");
    }
    #[test]
    fn drag_a_shader() {
        super::then_another_tab("drag-a-shader");
    }
}

/// Every step as approved, side by side at half the size
fn looks_right(edit: &str) {
    let fresh = open(&format!("edits/{edit}"), true, afresh);
    let (w, h) = (LOOK.size.0 / 2, LOOK.size.1 / 2);
    let across = (fresh.len() as u32).min(3);
    let down = (fresh.len() as u32).div_ceil(across);
    let mut sheet = Picture { width: across * w, height: down * h, rgba: vec![0; (across * w * down * h * 4) as usize] };
    for (index, step) in fresh.iter().enumerate() {
        let (left, top) = (index as u32 % across * w, index as u32 / across * h);
        for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
            let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| step.at(x * 2 + dx, y * 2 + dy));
            let at = (((top + y) * sheet.width + left + x) * 4) as usize;
            for c in 0..4 {
                sheet.rgba[at + c] = (four.iter().map(|p| p[c] as u32).sum::<u32>() / 4) as u8;
            }
        }
    }
    approved(&format!("edits::{edit}::looks_right"), &format!("edits/{edit}"), &sheet);
}

macro_rules! edits {
    ($($name:ident $file:literal)+) => {
        $(mod $name {
            #[test]
            fn each_step() {
                super::each_step($file);
            }
            #[test]
            fn in_one_go() {
                super::in_one_go($file);
            }
            #[test]
            fn never_flickers() {
                super::never_flickers($file);
            }
            #[test]
            fn looks_right() {
                super::looks_right($file);
            }
        })+

        #[test]
        fn every_edit_is_tested() {
            let mut tested = vec![$($file),+];
            tested.sort();
            assert_eq!(super::recorded("edits"), tested, "tests/visual/edits has others than the tests do");
        }
    };
}

/// The whole view starts where tiles and patches can, has all of the view,
/// and is as long wherever that is
#[test]
fn whole_view_on_the_grid() {
    for shown in [40, 300, 512, 720, 1000, 1080, 1600, 2560, 3840] {
        let spare = shown / 16;
        let sizes: crate::native_renderer::fast::HashSet<i32> = (-300..300)
            .map(|at| {
                let (start, size) = whole_along(at - spare, at + shown + spare, (at, at + shown));
                assert!(start.rem_euclid(PATCH_GRID) == 0 && start <= at && start + size >= at + shown, "{start} and {size} for {shown} at {at}");
                size
            })
            .collect();
        assert!(sizes.len() == 1 || shown < 512, "{sizes:?} for {shown}");
    }
}

edits! {
    a_component_in_components "a-component-in-components"
    a_components_copies "a-component's-copies"
    a_few_big_things "a-few-big-things"
    a_patterns_source "a-pattern's-source"
    a_slot "a-slot"
    add_and_delete "add-and-delete"
    an_image_under_adjustments "an-image-under-adjustments"
    another_page_and_back "another-page-and-back"
    auto_layout "auto-layout"
    blur_radius "blur-radius"
    component_properties "component-properties"
    constraints "constraints"
    corner_radius "corner-radius"
    delete_all_of_it "delete-all-of-it"
    drag_a_bit_of_everything "drag-a-bit-of-everything"
    drag_a_frame "drag-a-frame"
    drag_a_frame_in_a_frame "drag-a-frame-in-a-frame"
    drag_a_patterns_source "drag-a-pattern's-source"
    drag_a_shader "drag-a-shader"
    drag_a_shape "drag-a-shape"
    drag_behind_something "drag-behind-something"
    drag_in_an_auto_layout "drag-in-an-auto-layout"
    drag_in_masks "drag-in-masks"
    drag_over_everything "drag-over-everything"
    drag_two "drag-two"
    drag_what_blurs "drag-what-blurs"
    edit_a_boolean "edit-a-boolean"
    edit_under_a_shader "edit-under-a-shader"
    edit_under_two_blurs "edit-under-two-blurs"
    from_frame_to_frame "from-frame-to-frame"
    group_and_ungroup "group-and-ungroup"
    hide_and_show "hide-and-show"
    hide_deep_in_groups "hide-deep-in-groups"
    into_a_frame_and_out "into-a-frame-and-out"
    many_at_once "many-at-once"
    mask_and_unmask "mask-and-unmask"
    masks_in_masks "masks-in-masks"
    move_a_bit_of_everything "move-a-bit-of-everything"
    move_a_frame_of_things "move-a-frame-of-things"
    move_a_mask "move-a-mask"
    move_a_shader "move-a-shader"
    move_a_shape "move"
    move_a_vectors_points "move-a-vector's-points"
    move_off_the_view_and_back "move-off-the-view-and-back"
    move_under_a_blend "move-under-a-blend"
    move_under_a_blur "move-under-a-blur"
    move_under_glass "move-under-glass"
    move_what_blurs "move-what-blurs"
    move_with_a_shadow "move-with-a-shadow"
    opacity "opacity"
    page_color "page-color"
    paste_something_big "paste-something-big"
    recolor "recolor"
    reorder "reorder"
    reorder_in_an_auto_layout "reorder-in-an-auto-layout"
    repeat_around "repeat-around"
    resize "resize"
    resize_a_shader "resize-a-shader"
    resize_what_clips "resize-what-clips"
    rotate "rotate"
    scrub_a_gradient "scrub-a-gradient"
    shader_fill "shader-fill"
    shader_picked "shader-picked"
    shader_settings "shader-settings"
    shadow_radius "shadow-radius"
    shared_styles "shared-styles"
    shared_variables "shared-variables"
    squeeze_a_photo "squeeze-a-photo"
    stroke "stroke"
    swap_an_image "swap-an-image"
    swap_an_instance "swap-an-instance"
    switch_a_variant "switch-a-variant"
    text_along_a_path "text-along-a-path"
    text_size "text-size"
    turn_in_3d "turn-in-3d"
    type_emoji "type-emoji"
    type_text "type"
}

/// The whole scene sent again after a frame that couldn't be taken in is
/// taken, though it's the same as the last whole one, as that frame left the
/// tree without what it had
#[test]
fn whole_again_after_a_bad_frame() {
    let test = "edits::whole_again_after_a_bad_frame";
    open("edits/move", true, |open| {
        let fixture = open.fixture.clone();
        let there = Look { x: 60.0, y: 40.0, ..LOOK };
        let expected = open.fresh(there);
        let stage = open.start(LOOK);
        stage.still();
        *EXPECTED.lock().unwrap() = Some(Vec::new());
        stage.nudge(|header| header["root"] = u32::MAX.into());
        stage.send(&fixture.frames[0], |header| LOOK.put(header));
        stage.still();
        let said = EXPECTED.lock().unwrap().take().unwrap();
        assert!(said.len() == 1 && said[0].contains("not applied"), "{test}: {said:?}");
        stage.look(there);
        check(test, &stage.still(), "opened there", &expected, &super::NEAR);
    });
}

/// A page with nothing on it is only its background, whether it's opened or
/// all on it was deleted, and what's put on it then is drawn
#[test]
fn an_empty_page() {
    let test = "edits::an_empty_page";
    open("edits/delete-all-of-it", true, |open| {
        let fixture = open.fixture.clone();
        let (whole, emptied) = (&fixture.frames[0], &fixture.frames[3]);
        let there = open.fresh(LOOK);
        let stage = open.tab();
        stage.send(whole, |header| LOOK.put(header));
        for opened in [true, false, true] {
            stage.send(emptied, |header| {
                LOOK.put(header);
                if opened {
                    (header["mode"], header["released"]) = (0.into(), serde_json::json!([]));
                }
            });
            let empty = stage.still();
            let (w, h) = LOOK.size;
            let other = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).find(|&(x, y)| empty.at(x, y) != empty.at(0, 0));
            assert!(other.is_none(), "{test}: something's drawn at {other:?} with nothing there, opened {opened}");
            stage.send(whole, |header| LOOK.put(header));
            check(test, &stage.still(), "opened with it there", &there, &super::NEAR);
        }
    });
}

/// A shader's code is asked of the page of the tab it's in, though another's
/// drawn by the time it runs, whose page hasn't got it and looks for it for
/// long
#[test]
fn shaders_ask_their_own_tab() {
    super::close();
    CODE_ASKED.lock().unwrap().clear();
    open("scenes/shaders", true, |open| {
        HELD.store(true, SeqCst);
        let stage = open.start(LOOK);
        stage.rest(Till::Drawn);
        let (first, _) = stage.here();
        let stage = open.start(LOOK);
        let (second, _) = stage.here();
        HELD.store(false, SeqCst);
        stage.still();
        let asked = std::mem::take(&mut *CODE_ASKED.lock().unwrap());
        assert!(!asked.is_empty() && first != second);
        assert!(asked.iter().all(|(_, tab)| tab.as_ref() == Some(&first)), "{first} was left for {second}, and asked were {asked:?}");
    });
}
