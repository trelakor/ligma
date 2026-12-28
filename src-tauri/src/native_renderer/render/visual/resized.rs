//! The view made another size while something's dragged, as a window, a side
//! panel or another screen does: each frame shows all of it, as the page
//! opened like that does

use std::time::Instant;

use super::super::super::rt::Value;
use super::super::{EDITS_LAST, PAN_STILL};
use super::editing::{paints, path_of, set_geometry};
use super::page::{Fields, Page};
use super::picture::Picture;
use super::stage::{Fixture, Look, Stage};
use super::{check, data, scenes, NEAR};

/// Still editing till it's dropped, however slow the computer
pub(super) struct Editing;

impl Editing {
    pub fn new() -> Editing {
        Editing::since(Instant::now())
    }

    /// With what's come since `from` the edits
    pub fn since(from: Instant) -> Editing {
        EDITS_LAST.lock().unwrap().replace(from);
        Editing
    }
}

impl Drop for Editing {
    fn drop(&mut self) {
        EDITS_LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    }
}

fn sized(look: Look, right: i32, down: i32) -> Look {
    Look { size: (look.size.0.saturating_add_signed(right), look.size.1.saturating_add_signed(down)), ..look }
}

/// The corner `right` of where it was and the rest where it is, as beside a
/// panel on the left
fn beside(look: Look, right: i32) -> Look {
    sized(look.moved(right as f64, 0.0), -right, 0)
}

/// On a screen with `by` times the pixels
fn on_screen(look: Look, by: f64) -> Look {
    let size = |size: u32| (size as f64 * by).round() as u32;
    Look { scale: look.scale * by, size: (size(look.size.0), size(look.size.1)), dpr: look.dpr * by, ..look }
}

/// Puts all of `page` in one that's dragged, over stripes that stay, past
/// all that's looked at of it. A color alone looks the same drawn on past
/// where it ends
fn over_stripes(page: &mut Page) -> u32 {
    let solid = page.solid();
    let plain = |id: &u32| page.node(*id).op() == "FILL" && page.node(*id).place().is_some() && paints(&page.node(*id)).first().is_some_and(|paint| solid.contains(paint));
    let mut fill = page.node(page.within(page.root).into_iter().find(plain).expect("a layer of one color"));
    let path = page.path(path_of(&fill), |path| {
        path.keep(|name| name != "metadata");
        let mut stripes = Vec::new();
        for left in (0..500).map(|at| at as f32 * 16.0) {
            for (verb, x, y) in [(1, left, 0.0), (2, left + 8.0, 0.0), (2, left + 8.0, 8000.0), (2, left, 8000.0)] {
                stripes.push(verb);
                stripes.extend([x, y].iter().flat_map(|at: &f32| at.to_le_bytes()));
            }
            stripes.push(0);
        }
        path.set("commands", Value::Bytes(stripes));
    });
    let paint = page.paint(*solid.iter().min().unwrap(), [0.8, 0.9, 0.7]);
    fill.put((-2000.0, -2000.0));
    set_geometry(&mut fill, "pathIndex", Value::Uint(path));
    set_geometry(&mut fill, "paintIndices", Value::Array(vec![Value::Uint(paint)]));
    let mut at = Fields::default();
    at.put((0.0, 0.0));
    let all = page.add("STATIC_TRANSFORM_BINDING", vec![("childIndex", Value::Uint(page.root)), ("transform", at.get("transform").unwrap().clone())]);
    let fill = page.put(fill);
    page.root = page.add("GROUP", vec![("childIndices", Value::Array(vec![Value::Uint(fill), Value::Uint(all)]))]);
    all
}

/// A layer of `name`, or `all` of them over what stays, dragged for a few
/// frames at each of `looks` in turn
fn dragged(name: &str, all: bool, looks: impl Fn(Look) -> Vec<Look>) {
    let test = std::thread::current().name().and_then(|name| name.split_once("visual::")).unwrap().1.to_string();
    super::close();
    let fixture = Fixture::open(&data().join(format!("scenes/{name}.zip")));
    let page = Page::read(&fixture.frames[0]);
    let first = scenes::first(name).on_pixels();
    // Short of the grid whole views are on, so there's nothing past its edge
    let first = Look { size: (first.size.0 / 64 * 64 - 61, first.size.1 / 64 * 64 - 61), ..first };
    let looks = looks(first);
    let mut stage = Stage::open(&fixture, true, None);
    // The furthest to the right
    let shown = |(x, y): (f32, f32)| (0.0..first.size.0 as f64 * 0.95).contains(&((x as f64 - first.x) * first.scale)) && (0.0..first.size.1 as f64).contains(&((y as f64 - first.y) * first.scale));
    let mut ids: Vec<u32> = page.within(page.root).into_iter().filter(|&id| page.node(id).place().is_some() && page.count(id) <= 400 && shown(page.origin(id))).collect();
    ids.sort_by(|a, b| page.origin(*a).0.total_cmp(&page.origin(*b).0));
    assert!(ids.len() > 1);
    let mut page = page;
    let id = if all { over_stripes(&mut page) } else { ids[ids.len() - 1] };
    stage.tab("dragged").send(&page.whole(), |header| first.put(header));
    let mut before = stage.still();
    let mut frames: Vec<(String, Page, Look, Picture)> = Vec::new();
    let editing = Editing::new();
    for (index, look) in looks.iter().enumerate() {
        for step in 0..3 {
            let sent = page.edit(&[id], |_, _, node| {
                let (x, y) = node.place().unwrap();
                node.put((x + 3.0 / first.scale as f32, y + 1.0 / first.scale as f32));
            });
            stage.send(&sent, |header| look.put(header));
            let shown = stage.now();
            if index == 0 {
                assert!(shown.apart(&before, 8).pixels > 0, "{test}: {id} doesn't show");
                before = shown.clone();
            }
            // What's edited as the view changes isn't drawn over what's kept
            if all && step == 0 {
                std::thread::sleep(PAN_STILL);
            }
            // What the first edit there makes, and what's gone on from it
            if step != 1 {
                frames.push((format!("dragged at look {index}, step {step}"), page.clone(), *look, shown));
            }
        }
    }
    drop(editing);
    frames.push(("let go of".to_string(), page, *looks.last().unwrap(), stage.still()));
    for (what, mut page, look, shown) in frames {
        stage.tab(&format!("{what}, opened")).send(&page.whole(), |header| look.put(header));
        check(&test, &shown, &format!("opened as {what}"), &stage.still(), &NEAR);
    }
}

fn wider_a_little(first: Look) -> Vec<Look> {
    vec![first, sized(first, 11, 0), sized(first, 22, 0)]
}

fn wider(first: Look) -> Vec<Look> {
    vec![first, sized(first, 128, 0), sized(first, 700, 0)]
}

fn narrower_and_back(first: Look) -> Vec<Look> {
    vec![first, sized(first, -240, 0), first]
}

fn taller(first: Look) -> Vec<Look> {
    vec![first, sized(first, 0, 96), sized(first, 0, 500), sized(first, 64, 0)]
}

fn panel_on_the_left(first: Look) -> Vec<Look> {
    vec![first, beside(first, 241), first]
}

fn another_screen(first: Look) -> Vec<Look> {
    vec![first, on_screen(first, 1.5), first, on_screen(first, 2.0)]
}

macro_rules! dragged {
    ($scene:ident [$($way:ident)+]) => {
        mod $scene {
            $(#[test]
            fn $way() {
                super::dragged(stringify!($scene), false, super::$way);
            })+
        }
    };
}

/// As much of the view as changes with many selected is drawn over what's
/// under them, kept from when they started changing
macro_rules! all_dragged {
    ($($scene:ident)+) => {
        mod all {
            $(mod $scene {
                #[test]
                fn wider_a_little() {
                    super::super::dragged(stringify!($scene), true, super::super::wider_a_little);
                }
                #[test]
                fn taller() {
                    super::super::dragged(stringify!($scene), true, super::super::taller);
                }
            })+
        }
    };
}

dragged!(dense [wider_a_little wider narrower_and_back taller panel_on_the_left another_screen]);
dragged!(frosted [wider_a_little wider narrower_and_back taller panel_on_the_left another_screen]);
dragged!(blurs [wider taller another_screen]);
all_dragged!(dense frosted blurs);
