//! What else comes as something's dragged: variables set, photos, and the
//! other half of a split view, which the drag goes into and comes back from.
//! Each frame shows the page as opened like that

use std::sync::Arc;
use std::time::Instant;

use super::super::{SETTLE, STRATA_SHARPER};
use super::page::Page;
use super::picture::{Allow, Picture};
use super::resized::Editing;
use super::stage::{Fixture, Look, Stage};
use super::{check, data, near, scenes, SAME};

/// A tab with a layer that's dragged
struct Dragged {
    scene: String,
    tab: String,
    page: Page,
    id: u32,
    look: Look,
    /// How far each step takes it, in pixels
    by: (f32, f32),
    /// What it's shown, and the page then
    frames: Vec<(String, Page, Look, Picture)>,
}

fn scene(name: &str) -> Arc<Fixture> {
    Fixture::open(&data().join(format!("scenes/{name}.zip")))
}

impl Dragged {
    /// The furthest to the right there
    fn new(name: &str, fixture: &Fixture, look: Look) -> Dragged {
        let page = Page::read(&fixture.frames[0]);
        let shown = |(x, y): (f32, f32)| (0.0..look.size.0 as f64 * 0.95).contains(&((x as f64 - look.x) * look.scale)) && (0.0..look.size.1 as f64).contains(&((y as f64 - look.y) * look.scale));
        let layers = page.within(page.root).into_iter().filter(|&id| page.node(id).place().is_some() && page.count(id) <= 400 && shown(page.origin(id)));
        let id = layers.max_by(|a, b| page.origin(*a).0.total_cmp(&page.origin(*b).0)).unwrap();
        Dragged { scene: name.into(), tab: name.into(), page, id, look, by: (3.0, 1.0), frames: Vec::new() }
    }

    fn open(&mut self, stage: &mut Stage) {
        let look = self.look;
        stage.tab(&self.tab).send(&self.page.whole(), |header| look.put(header));
    }

    /// Dragged on a little, with `also` changed otherwise
    fn step(&mut self, stage: &mut Stage, what: &str, also: &[u32], mut change: impl FnMut(&mut Page, u32, &mut super::page::Fields)) {
        // As each change gives what it's of another id
        let (id, look, by) = (self.page.id(self.id), self.look, self.by);
        let ids: Vec<u32> = [id].into_iter().chain(also.iter().copied().filter(|also| *also != id)).collect();
        let sent = self.page.edit(&ids, |page, at, node| {
            if at == id {
                let (x, y) = node.place().unwrap();
                node.put((x + by.0 / look.scale as f32, y + by.1 / look.scale as f32));
            } else {
                change(page, at, node);
            }
        });
        stage.send(&sent, |header| look.put(header));
        self.frames.push((what.into(), self.page.clone(), look, stage.now()));
    }

    /// Let go of
    fn rest(&mut self, stage: &mut Stage) {
        let look = self.look;
        self.frames.push(("let go of".into(), self.page.clone(), look, stage.still()));
    }

    fn checked(self, stage: &mut Stage, test: &str, allow: &Allow) {
        for (what, mut page, look, shown) in self.frames {
            stage.tab(&format!("{}, {what}, opened", self.tab)).send(&page.whole(), |header| look.put(header));
            check(&format!("dragging::{test}"), &shown, &format!("{} opened as {what}", self.scene), &stage.still(), allow);
        }
    }
}

/// All of a page's colors set to others at once, as a variable of them or
/// their mode is, and back
fn variables(name: &str) {
    super::close();
    let fixture = scene(name);
    let look = scenes::first(name).on_pixels();
    let mut drag = Dragged::new(name, &fixture, look);
    let mut stage = Stage::open(&fixture, true, None);
    drag.open(&mut stage);
    stage.still();
    let editing = Editing::new();
    drag.step(&mut stage, "dragged", &[], |_, _, _| ());
    drag.step(&mut stage, "dragged on", &[], |_, _, _| ());
    let solid = drag.page.solid();
    let paints = [[0.9, 0.2, 0.3], [0.1, 0.5, 0.9]].map(|color| drag.page.paint(*solid.iter().min().unwrap(), color));
    for (mode, paint) in paints.into_iter().enumerate() {
        let held = drag.page.within(drag.page.id(drag.id));
        let filled: Vec<u32> = drag.page.ids().into_iter().filter(|id| !held.contains(id) && drag.page.node(*id).op() == "FILL" && super::editing::paints(&drag.page.node(*id)).first().is_some_and(|paint| solid.contains(paint) || paints.contains(paint))).collect();
        println!("dragging::variables::{name}: {} fills", filled.len());
        assert!(filled.len() > 3);
        drag.step(&mut stage, &format!("mode {mode} set"), &filled, |_, _, node| node.set_paint(paint));
        for on in 0..2 {
            drag.step(&mut stage, &format!("dragged on {on} in mode {mode}"), &[], |_, _, _| ());
        }
    }
    drop(editing);
    drag.rest(&mut stage);
    drag.checked(&mut stage, &format!("variables::{name}"), &SAME);
}

/// Photos come after a drag's begun
fn photos(name: &str) {
    super::close();
    let fixture = scene(name);
    let look = scenes::first(name).on_pixels();
    let mut drag = Dragged::new(name, &fixture, look);
    let mut stage = Stage::open(&fixture, true, None);
    stage.images.hold(true);
    drag.open(&mut stage);
    let without = stage.now();
    let editing = Editing::new();
    drag.step(&mut stage, "without its photos", &[], |_, _, _| ());
    drag.step(&mut stage, "without its photos still", &[], |_, _, _| ());
    // Those have none to be opened with
    drag.frames.clear();
    stage.images.hold(false);
    // Those away from what's dragged may wait till the view's settled, then
    // for what's under it to be drawn again. As the drag doesn't stop, they
    // come during it
    let (most, mut steps) = (SETTLE + STRATA_SHARPER * 2, 0);
    let mut came = Instant::now();
    while came.elapsed() < most {
        if !stage.images.idle() {
            came = Instant::now();
        }
        drag.step(&mut stage, "as they come", &[], |_, _, _| ());
        // To and fro, for it to stay in view
        if steps % 4 == 3 {
            drag.by = (-drag.by.0, -drag.by.1);
        }
        // Each has a picture
        drag.frames.clear();
        steps += 1;
        assert!(steps < 4000, "they never come");
    }
    drag.frames.clear();
    for on in 0..3 {
        drag.step(&mut stage, &format!("dragged on {on} once they're there"), &[], |_, _, _| ());
    }
    let apart = drag.frames[0].3.apart(&without, 8);
    println!("dragging::photos::{name}: {steps} steps till they're there, {apart} from without");
    // The layer dragged alone is some 2,000
    assert!(apart.pixels > 10_000, "no photos show");
    drop(editing);
    drag.rest(&mut stage);
    drag.checked(&mut stage, &format!("photos::{name}"), &near(name));
}

/// Dragged out of one half of a split view into the other and back, as the
/// half it's in is the one Ligma draws
fn split(names: [&str; 2]) {
    super::close();
    let fixtures = names.map(scene);
    let mut halves: [Dragged; 2] = std::array::from_fn(|at| {
        let look = scenes::first(names[at]).on_pixels();
        let mut half = Dragged::new(names[at], &fixtures[at], Look { size: (look.size.0 / 2 + 7 * at as u32, look.size.1), ..look });
        half.tab = format!("half {at}");
        half
    });
    let mut stage = Stage::open(&fixtures[0], true, None);
    stage.add_images(&fixtures[1]);
    for half in &mut halves {
        half.open(&mut stage);
        stage.still();
    }
    let editing = Editing::new();
    for turn in 0..5 {
        let half = &mut halves[turn % 2];
        stage.tab(&half.tab);
        for on in 0..2 {
            half.step(&mut stage, &format!("turn {turn}, dragged {on}"), &[], |_, _, _| ());
        }
        // The window made wider while the other half's drawn
        half.look.size.0 += 40;
    }
    drop(editing);
    for half in halves {
        let allow = near(&half.scene);
        half.checked(&mut stage, &format!("split::{}", names.join("_")), &allow);
    }
}

macro_rules! dragging {
    ($($way:ident [$($scene:ident)+])+) => {
        $(mod $way {
            $(#[test]
            fn $scene() {
                super::$way(stringify!($scene));
            })+
        })+
    };
}

dragging! {
    variables [dense layouts text blends frosted]
    photos [photos masks images]
}

#[test]
fn split_in_two() {
    split(["dense", "photos"]);
}

#[test]
fn split_in_blurs() {
    split(["blurs", "frosted"]);
}

/// A card's fill doesn't show past its border at its rounded corners while
/// what's in it is dragged over most of the view, as what's under and over
/// that are pictures of their own then
#[test]
fn in_a_card_with_a_border() {
    super::close();
    let fixture = scene("layouts");
    let card = (330.0, 570.0);
    let look = Look::new(card.0 as f64 - 4.0, card.1 as f64 - 4.0, 8.0, (820, 320));
    let mut drag = Dragged::new("layouts", &fixture, scenes::first("layouts"));
    drag.look = look;
    let at = |page: &Page, op: &str, place: (f32, f32)| page.ids().into_iter().filter(|&id| page.node(id).op() == op && page.origin(id) == place).collect::<Vec<_>>();
    let blue = drag.page.paint(*drag.page.solid().iter().min().unwrap(), [0.1, 0.5, 0.9]);
    let fills = at(&drag.page, "FILL", card);
    assert_eq!(fills.len(), 2, "its mask and its fill");
    drag.page.edit(&fills, |_, _, node| node.set_paint(blue));
    // The background of its first row
    drag.id = at(&drag.page, "FILL", (card.0 + 1.0, card.1 + 1.0))[0];
    let mut stage = Stage::open(&fixture, true, None);
    drag.open(&mut stage);
    stage.still();
    let editing = Editing::new();
    for on in 0..4 {
        drag.step(&mut stage, &format!("dragged {on}"), &[], |_, _, _| ());
    }
    drop(editing);
    drag.rest(&mut stage);
    drag.checked(&mut stage, "in_a_card_with_a_border", &SAME);
}
