//! The view made another size while something's dragged, as a window, a side
//! panel or another screen does: each frame shows all of it, as the page
//! opened like that does

use std::time::Instant;

use super::super::EDITS_LAST;
use super::page::Page;
use super::picture::Picture;
use super::stage::{Fixture, Look, Stage};
use super::{check, data, scenes, NEAR};

/// Still editing till it's dropped, however slow the computer
pub(super) struct Editing;

impl Editing {
    pub fn new() -> Editing {
        EDITS_LAST.lock().unwrap().replace(Instant::now());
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

/// A layer of `name` dragged for a few frames at each of `looks` in turn
fn dragged(name: &str, looks: impl Fn(Look) -> Vec<Look>) {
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
    let id = ids[ids.len() - 1];
    let mut page = page;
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
                super::dragged(stringify!($scene), super::$way);
            })+
        }
    };
}

dragged!(dense [wider_a_little wider narrower_and_back taller panel_on_the_left another_screen]);
dragged!(frosted [wider_a_little wider narrower_and_back taller panel_on_the_left another_screen]);
dragged!(blurs [wider taller another_screen]);
