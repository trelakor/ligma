//! How long edits of a very big page take to be on screen, one every 5 ms as
//! a hand makes them, and undone and redone after. Not a test that fails, as
//! each computer takes its own time: `renderer-tests editing::times
//! --ignored --nocapture --test-threads=1`, `LIGMA_VISUAL_SPEED="drag type"`
//! only those edits, and `LIGMA_VISUAL_OWN` as in `speed::waits`, of a
//! recording of your own

use crate::native_renderer::fast::HashMap;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use skia_safe::Rect;
use windows::core::PCWSTR;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GetModuleHandleExW, GetModuleHandleW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT};
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION};

use super::super::super::clocks::{THREADS, THREADS_BEGUN};
use super::super::super::present::{CHANGES_SHOWN, HANDED_OVER, SHOWN};
use super::super::super::rt::Value;
use super::super::super::span::{Timed, PASSES};
use super::super::super::tree::{HASHED_ALONE, TOLD_APART, UNITS_CHANGED, UNITS_COPIED, UNITS_GONE_THROUGH};
use super::super::super::validation::EXPECTED;
use super::super::{Counted, Painter, COUNTED, EDITS_LAST, FRAGMENTS_KEPT, FRAMES_FOR_DRAWING, MAKING_HELD, TILES_DRAWN, UNITS_LOOKED_AT, WHOLE_AHEAD, WORK};
use super::memory::gpu_used;
use super::page::{Fields, Page};
use super::picture::Picture;
use super::stage::{Fixture, Stage, Till, BUSY};
use super::{check, data, within, Allow, Look, RAN_OUT};

const STEP: Duration = Duration::from_millis(5);
const SIZE: (u32, u32) = (1600, 1000);
/// How often it's undone and redone
const TURN: Duration = Duration::from_millis(60);

/// A big page, and what of it is edited
pub struct Scene {
    pub page: Page,
    /// All of it
    pub look: Look,
    /// The group of all there is
    pub group: u32,
    /// A frame with much in it, one of many
    pub frame: u32,
    pub background: Option<u32>,
    /// A frame with thousands of children, and those
    pub grid: Option<(u32, Vec<u32>)>,
    pub layer: u32,
    pub text: u32,
}

fn close_to(page: &Page, id: u32, scale: f64) -> Look {
    let (x, y) = page.origin(id);
    Look::new(x as f64 - 40.0, y as f64 - 40.0, scale, SIZE).on_pixels()
}

pub(super) fn paints(node: &Fields) -> Vec<u32> {
    let geometry = node.get("geometry");
    geometry.and_then(|geometry| geometry.get("paintIndices")).map_or(&[][..], Value::items).iter().map(|paint| paint.num().unwrap() as u32).collect()
}

pub(super) fn set_geometry(node: &mut Fields, name: &str, value: Value) {
    let Some(Value::Record(fields)) = node.get_mut("geometry") else { panic!("draws no path") };
    // The outline alone
    fields.retain(|(is, _)| name != "pathIndex" || !is.starts_with("glyph"));
    fields.iter_mut().find(|(is, _)| &**is == name).unwrap().1 = value;
}

pub(super) fn path_of(node: &Fields) -> u32 {
    node.get("geometry").unwrap().get("pathIndex").unwrap().num().unwrap() as u32
}

/// A path's bytes for a box
pub(super) fn boxed(w: f32, h: f32) -> Value {
    let mut out = Vec::new();
    for (verb, x, y) in [(1, 0.0, 0.0), (2, w, 0.0), (2, w, h), (2, 0.0, h)] {
        out.push(verb);
        out.extend([x, y].iter().flat_map(|at: &f32| at.to_le_bytes()));
    }
    out.push(0);
    Value::Bytes(out)
}

impl Scene {
    /// Copies of `dense`, in frames beside each other, and one of thousands
    /// of children, over 100,000 nodes
    pub fn big(fixture: &Fixture, copies: usize, children: usize) -> Scene {
        let mut page = Page::read(&fixture.frames[0]);
        let one = page.root;
        let solid = page.solid();
        let ids = page.ids();
        // Text first, for its path to have more to it
        let fills: Vec<u32> = ids.iter().copied().filter(|&id| page.node(id).op() == "FILL" && page.node(id).place().is_some() && paints(&page.node(id)).first().is_some_and(|paint| solid.contains(paint))).collect();
        let text = fills.iter().copied().find(|&id| page.node(id).get("geometry").unwrap().get("glyphBatch").is_some()).unwrap();
        let layer = fills.iter().copied().find(|&id| page.node(id).get("geometry").unwrap().get("glyphBatch").is_none()).unwrap();
        let at = |x: f32, y: f32| {
            let mut fields = Fields::default();
            fields.put((x, y));
            fields.get("transform").unwrap().clone()
        };
        let path = page.path(path_of(&page.node(text)), |path| {
            path.keep(|name| name != "metadata");
            path.set("commands", boxed(4200.0, 2500.0));
        });
        let paint = page.paint(*solid.iter().min().unwrap(), [0.93, 0.94, 0.97]);
        let mut backgrounds = Vec::new();
        let mut frames: Vec<u32> = (0..copies)
            .map(|index| {
                let copy = if index == 0 { one } else { page.copied(one) };
                let mut fill = page.node(layer);
                fill.put((-20.0, -20.0));
                set_geometry(&mut fill, "pathIndex", Value::Uint(path));
                set_geometry(&mut fill, "paintIndices", Value::Array(vec![Value::Uint(paint)]));
                let fill = page.put(fill);
                backgrounds.push(fill);
                let within = page.add("GROUP", vec![("childIndices", Value::Array(vec![Value::Uint(fill), Value::Uint(copy)]))]);
                page.add("STATIC_TRANSFORM_BINDING", vec![("childIndex", Value::Uint(within)), ("transform", at((index % 6) as f32 * 4400.0, (index / 6) as f32 * 2700.0))])
            })
            .collect();
        let cells: Vec<u32> = (0..children)
            .map(|index| {
                let mut cell = page.node(if index % 4 == 0 { text } else { layer });
                cell.put(((index % 60) as f32 * 70.0, (index / 60) as f32 * 55.0));
                page.put(cell)
            })
            .collect();
        let within = page.add("GROUP", vec![("childIndices", Value::Array(cells.iter().map(|&id| Value::Uint(id)).collect()))]);
        let grid = page.add("STATIC_TRANSFORM_BINDING", vec![("childIndex", Value::Uint(within)), ("transform", at(0.0, -2700.0))]);
        frames.push(grid);
        page.root = page.add("GROUP", vec![("childIndices", Value::Array(frames.iter().map(|&id| Value::Uint(id)).collect()))]);
        let look = Look::new(-100.0, -2800.0, 0.055, SIZE).on_pixels();
        Scene { look, group: page.root, frame: frames[0], background: Some(backgrounds[0]), grid: Some((grid, cells)), layer, text, page }
    }

    /// A recording's, whatever it's of
    pub fn own(fixture: &Fixture, look: Look) -> Scene {
        let page = Page::read(&fixture.frames[0]);
        let mut group = page.root;
        while page.node(group).children().len() < 2 {
            group = page.refs(group)[0];
        }
        let frame = page.node(group).children().into_iter().filter(|&id| page.node(id).op() == "STATIC_TRANSFORM_BINDING").max_by_key(|&id| page.count(id)).unwrap();
        let solid = page.solid();
        let inside = page.within(frame);
        let fill = |id: &u32| page.node(*id).op() == "FILL" && page.node(*id).place().is_some() && paints(&page.node(*id)).first().is_some_and(|paint| solid.contains(paint));
        let is_text = |id: &u32| page.node(*id).get("geometry").unwrap().get("glyphBatch").is_some();
        let text = inside.iter().copied().find(|id| fill(id) && is_text(id)).unwrap();
        let layer = inside.iter().copied().find(|id| fill(id) && !is_text(id)).unwrap();
        Scene { look, group, frame, background: None, grid: None, layer, text, page }
    }
}

/// What's sent of an edit, before it and each step, and each time it's undone
/// or done again
pub struct Edit {
    pub name: &'static str,
    /// Closer up than all of the page
    pub near: Look,
    pub first: Vec<Vec<u8>>,
    pub steps: Vec<Vec<u8>>,
    pub turns: Vec<Vec<u8>>,
    /// The page after all of them
    after: Page,
}

const STEPS: usize = 120;
const TURNS: usize = 12;

/// Each edit of `scene`, whose name one of `only` is in, each from the page
/// as it was, in as many steps
pub fn edits(scene: &Scene, only: &str, steps: usize) -> Vec<(Page, Edit)> {
    let near = close_to(&scene.page, scene.frame, 0.35);
    let mut out = Vec::new();
    let mut edit = |name: &'static str, near: Look, make: &mut dyn FnMut(&mut Page, Option<f32>) -> Vec<Vec<u8>>| {
        if !only.is_empty() && !only.split_whitespace().any(|what| name.contains(what)) {
            return;
        }
        let mut page = scene.page.clone();
        // Sent before the edit, so nothing in it is again
        page.whole();
        let mut first = make(&mut page, None);
        if first.is_empty() {
            return;
        }
        first.retain(|frame| !frame.is_empty());
        let steps = (1..=steps).flat_map(|step| make(&mut page, Some(step as f32 / steps as f32))).collect();
        let turns = (0..TURNS).flat_map(|turn| make(&mut page, Some(if turn % 2 == 0 { 0.0 } else { 1.0 }))).collect();
        out.push((scene.page.clone(), Edit { name, near, first, steps, turns, after: page }));
    };
    // Nothing to be sent before it
    let none = || vec![Vec::new()];
    // Moved from where each was
    let moved = |ids: Vec<u32>, far: f32| {
        let was: Vec<(f32, f32)> = ids.iter().map(|&id| scene.page.node(id).place().unwrap()).collect();
        move |page: &mut Page, at: Option<f32>| {
            let Some(at) = at else { return vec![Vec::new()] };
            let to: HashMap<u32, (f32, f32)> = ids.iter().zip(&was).map(|(&id, &(x, y))| (page.id(id), (x + (at * far).round(), y + (at * far * 0.4).round()))).collect();
            vec![page.edit(&ids, |_, id, node| node.put(to[&id]))]
        }
    };
    edit("drag a layer", near, &mut moved(vec![scene.layer], 400.0));
    let siblings: Vec<u32> = scene.page.node(scene.group).children().into_iter().filter(|&id| scene.page.node(id).op() == "STATIC_TRANSFORM_BINDING").collect();
    edit("drag several", near, &mut moved(siblings.iter().copied().take(3).collect(), 900.0));
    let group = scene.group;
    let apart = |id: u32| {
        move |page: &mut Page, at: Option<f32>| {
            let Some(at) = at else { return vec![Vec::new()] };
            vec![page.apart(id, group, ((at * 900.0).round(), (at * 300.0).round()))]
        }
    };
    edit("drag a frame", near, &mut apart(scene.frame));
    if let Some((grid, cells)) = &scene.grid {
        let near = close_to(&scene.page, *grid, 0.35);
        edit("drag thousands", near, &mut apart(*grid));
        let was: Vec<(f32, f32)> = cells.iter().map(|&id| scene.page.node(id).place().unwrap()).collect();
        edit("resize thousands", near, &mut |page, at| {
            let Some(at) = at else { return none() };
            let to: HashMap<u32, (f32, f32)> = cells.iter().zip(&was).map(|(&id, &(x, y))| (page.id(id), (x * (1.0 + at * 0.3), y))).collect();
            vec![page.edit(cells, |_, id, node| node.put(to[&id]))]
        });
    }
    let text = scene.text;
    edit("type", near, &mut |page, at| {
        let Some(at) = at else { return none() };
        let like = path_of(&scene.page.node(text));
        let path = page.path(like, |path| {
            let Some(Value::Bytes(all)) = path.get_mut("commands") else { panic!("no outline") };
            // As many of its contours
            let ends = contours(all);
            all.truncate(ends[((ends.len() - 1) as f32 * at) as usize]);
        });
        vec![page.edit(&[text], |_, _, node| set_geometry(node, "pathIndex", Value::Uint(path)))]
    });
    if let Some(background) = scene.background {
        let like = paints(&scene.page.node(background))[0];
        edit("recolor a background", near, &mut |page, at| {
            let Some(at) = at else { return none() };
            let paint = page.paint(like, [0.9 - at * 0.5, 0.9, 0.7 + at * 0.2]);
            vec![page.edit(&[background], |_, _, node| set_geometry(node, "paintIndices", Value::Array(vec![Value::Uint(paint)])))]
        });
    }
    let frame = scene.frame;
    for (name, op) in [("opacity of a frame", "BLEND"), ("blur of a frame", "BLUR")] {
        let mut around = 0;
        let nothing = || Value::Record(vec![("x".into(), Value::Float(f32::NAN)), ("y".into(), Value::Float(f32::NAN))]);
        edit(name, near, &mut |page, at| {
            if at.is_none() {
                around = match op {
                    "BLEND" => page.add(op, vec![("childIndex", Value::Uint(page.id(frame))), ("opacity", Value::Float(0.99))]),
                    _ => page.add(op, vec![("childIndex", Value::Uint(page.id(frame))), ("radius", Value::Float(2.0)), ("startOffset", nothing()), ("endOffset", nothing()), ("startRadius", Value::Float(2.0))]),
                };
                let (was, now) = (page.id(frame), around);
                return vec![page.edit(&[group], |_, _, node| {
                    let children: Vec<u32> = node.children().into_iter().map(|id| if id == was { now } else { id }).collect();
                    node.set_children(&children);
                })];
            }
            let at = at.unwrap();
            vec![page.edit(&[around], |_, _, node| match op {
                "BLEND" => node.set("opacity", Value::Float(0.99 - at * 0.7)),
                _ => ["radius", "startRadius"].into_iter().for_each(|name| node.set(name, Value::Float(2.0 + at * 30.0))),
            })]
        });
    }
    // All those a component's copies have of one of its shapes, all over
    let mut by_paint: HashMap<u32, Vec<u32>> = HashMap::default();
    let solid = scene.page.solid();
    let mut seen = crate::native_renderer::fast::HashSet::default();
    for &frame in &siblings {
        for id in scene.page.within(frame) {
            let node = scene.page.node(id);
            if node.op() == "FILL" && node.get("geometry").is_some() && seen.insert(id) {
                if let [paint] = paints(&node)[..] {
                    by_paint.entry(paint).or_default().push(id);
                }
            }
        }
    }
    let alike = by_paint.into_iter().filter(|(paint, _)| solid.contains(paint)).max_by_key(|(paint, ids)| (ids.len(), *paint));
    if let Some((paint, ids)) = alike {
        let some: Vec<u32> = ids.iter().copied().step_by((ids.len() / 300).max(1)).take(300).collect();
        edit("a component's copies", near, &mut |page, at| {
            let Some(at) = at else { return none() };
            let paint = page.paint(paint, [at, 0.4, 0.5]);
            vec![page.edit(&some, |_, _, node| set_geometry(node, "paintIndices", Value::Array(vec![Value::Uint(paint)])))]
        });
    }
    edit("reorder", near, &mut |page, at| {
        let Some(at) = at else { return none() };
        let id = page.id(frame);
        vec![page.edit(&[group], |_, _, node| {
            let mut children = node.children();
            children.retain(|child| *child != id);
            children.insert((children.len() as f32 * at) as usize, id);
            node.set_children(&children);
        })]
    });
    // Gone and there again, now and then rather than every step
    let mut now = None;
    let mut step = 0;
    edit("delete and paste", near, &mut |page, at| {
        if at.is_none() {
            now = Some(frame);
            return none();
        }
        step += 1;
        if step % 10 != 0 && step <= steps {
            return Vec::new();
        }
        vec![match now.take() {
            Some(there) => {
                let there = page.id(there);
                page.edit(&[group], |_, _, node| {
                    let left: Vec<u32> = node.children().into_iter().filter(|id| *id != there).collect();
                    node.set_children(&left);
                })
            }
            None => {
                // Of another as it was, as there's none left to copy
                let copy = page.copied(siblings[1]);
                let place = scene.page.node(frame).place().unwrap();
                let mut node = page.node(copy);
                node.put(place);
                let copy = page.put(node);
                now = Some(copy);
                page.edit(&[group], |_, _, node| {
                    let mut children = node.children();
                    children.insert(0, copy);
                    node.set_children(&children);
                })
            }
        }]
    });
    out
}

/// Where each contour of a path's bytes ends
fn contours(bytes: &[u8]) -> Vec<usize> {
    let (mut at, mut ends) = (0, Vec::new());
    while at < bytes.len() {
        let verb = bytes[at] as usize;
        at += 1 + [0, 1, 1, 2, 3][verb] * 8;
        if verb == 0 {
            ends.push(at);
        }
    }
    ends
}

/// Half, most of 20, and the longest
fn spread(mut all: Vec<f64>) -> String {
    all.sort_by(f64::total_cmp);
    let at = |part: f64| all.get(((all.len().max(1) - 1) as f64 * part).ceil() as usize).copied().unwrap_or(0.0);
    format!("{:6.1} {:6.1} {:6.1}", at(0.5), at(0.95), at(1.0))
}

/// Steps that take in a change, rather than draw it
const APPLY: [&str; 16] =
    ["apply frame", "parts let go", "keep tree", "decode tree", "hash nodes", "settle units", "rebuild units", "tree units", "unit looks", "drop looks", "units alone", "let go of units gone", "drop tiles", "check changes", "sharpen", "messages"];

/// Tiles of a view that differ
fn differ(a: &Picture, b: &Picture) -> usize {
    let mut tiles = crate::native_renderer::fast::HashSet::default();
    for (index, (a, b)) in a.rgba.chunks_exact(4).zip(b.rgba.chunks_exact(4)).enumerate() {
        if a != b {
            tiles.insert((index as u32 % SIZE.0 / 512, index as u32 / SIZE.0 / 512));
        }
    }
    tiles.len()
}

/// Keeps when each change is shown from now on
fn watch() {
    SHOWN.lock().unwrap().replace(Vec::new());
    CHANGES_SHOWN.lock().unwrap().replace(Vec::new());
}

/// Waits till all that's drawn is on screen, and takes when each change was:
/// with all of it drawn, the thread that shows it may be about to
fn shown_till_rest(stage: &Stage) -> Vec<(Instant, u64)> {
    stage.rest(Till::Shown);
    let start = Instant::now();
    let last = || CHANGES_SHOWN.lock().unwrap().as_ref().and_then(|shown| shown.last().map(|(.., serial)| *serial));
    while last() != Some(HANDED_OVER.load(Ordering::SeqCst)) {
        assert!(start.elapsed() < within(5), "the last drawn is never shown");
        std::thread::sleep(Duration::from_millis(1));
    }
    SHOWN.lock().unwrap().take();
    CHANGES_SHOWN.lock().unwrap().take().unwrap_or_default().into_iter().map(|(at, seq, _)| (at, seq)).collect()
}

fn played(what: &str, stage: &mut Stage, frames: &[Vec<u8>], every: Duration, look: Look) {
    let counts = || [&TILES_DRAWN[0], &WORK[0], &WORK[1], &WORK[2]].map(|count| count.load(Ordering::Relaxed));
    let (before, ran_out) = (counts(), RAN_OUT.load(Ordering::Relaxed));
    PASSES.lock().unwrap().replace(Vec::new());
    watch();
    let (stop, most) = (AtomicBool::new(false), AtomicU64::new(0));
    let mut sent = Vec::new();
    let mut shown = Vec::new();
    let began = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                most.fetch_max(gpu_used(), Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let mut next = began;
        for frame in frames {
            stage.send(frame, |header| look.put(header));
            sent.push((stage.sent(), Instant::now()));
            next += every;
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
        shown = shown_till_rest(stage);
        stop.store(true, Ordering::Relaxed);
    });
    let took = began.elapsed();
    let edited = counts();
    let passes: Vec<Timed> = PASSES.lock().unwrap().take().unwrap_or_default().into_iter().filter(|pass| pass.thread == "native-render").collect();
    let ms = |took: Duration| took.as_secs_f64() * 1000.0;
    let mut late = Vec::new();
    let mut on = shown.iter().peekable();
    for (seq, at) in &sent {
        while on.next_if(|(_, shown)| shown < seq).is_some() {}
        late.extend(on.peek().map(|(on, ..)| ms(on.saturating_duration_since(*at))));
    }
    let seen: crate::native_renderer::fast::HashSet<u64> = shown.iter().map(|(_, seq)| *seq).filter(|seq| *seq >= sent[0].0).collect();
    let mut steps: BTreeMap<&str, f64> = BTreeMap::new();
    let mut applied = Vec::new();
    for pass in &passes {
        for (name, took) in &pass.steps {
            *steps.entry(name).or_default() += ms(*took);
        }
        if pass.steps.iter().any(|(name, took)| *name == "settle units" && ms(*took) > 0.0) {
            applied.push(pass.steps.iter().filter(|(name, _)| APPLY.contains(name)).map(|(_, took)| ms(*took)).sum());
        }
    }
    if std::env::var_os("LIGMA_VISUAL_TIMELINE").is_some() {
        let since = |at: Instant| ms(at.saturating_duration_since(began));
        let mut lines: Vec<(f64, String)> = shown.iter().map(|(at, seq)| (since(*at), format!("SHOWN {}", *seq as i64 - sent[0].0 as i64))).collect();
        for pass in passes.iter().filter(|pass| ms(pass.took) > 0.2) {
            let mut steps: Vec<_> = pass.steps.iter().collect();
            if ms(pass.took) > 40.0 {
                lines.push((since(pass.began), pass.tree.clone()));
            }
            steps.sort_by(|a, b| b.1.cmp(&a.1));
            let steps: Vec<String> = steps.iter().take(6).map(|(name, took)| format!("{name} {:.1}", ms(*took))).collect();
            lines.push((since(pass.began), format!("pass {:.1}: {}", ms(pass.took), steps.join(", "))));
        }
        lines.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (at, line) in lines {
            println!("    {at:7.1} {line}");
        }
    }
    let settles = applied.len().max(1) as f64;
    let work: [usize; 4] = std::array::from_fn(|at| edited[at] - before[at]);
    println!("{what}");
    println!("  late {} ms, {} of {} shown, all in {:.0} ms, {} passes", spread(late), seen.len(), sent.len(), ms(took), passes.len());
    println!("  apply {} ms of {}, {} MB, {} twice", spread(applied), settles, most.load(Ordering::Relaxed) >> 20, RAN_OUT.load(Ordering::Relaxed) - ran_out);
    println!("  each: {:.0} encoded, {:.0} drawn, {:.2} views, tiles {}", work[1] as f64 / settles, work[2] as f64 / settles, work[3] as f64 / settles / (SIZE.0 * SIZE.1) as f64, work[0]);
    let mut steps: Vec<_> = steps.into_iter().collect();
    steps.sort_by(|a, b| b.1.total_cmp(&a.1));
    println!("  {}", steps.iter().take(14).map(|(name, took)| format!("{name} {:.2}", took / settles)).collect::<Vec<_>>().join(", "));
}

/// Waits till it's this one's turn of two builds timed side by side, each
/// edit by one then the other, then the other way around, and returns what
/// gives it to the next once dropped. `LIGMA_VISUAL_TURN` is a file they
/// share, `|`, and 0 or 1
fn turn() -> Option<impl Drop> {
    struct Turn(String, usize);
    impl Drop for Turn {
        fn drop(&mut self) {
            std::fs::write(&self.0, format!("{}.", self.1 + 1)).unwrap();
        }
    }
    let turn = std::env::var("LIGMA_VISUAL_TURN").ok()?;
    let (file, me) = turn.split_once('|').unwrap();
    let start = Instant::now();
    loop {
        // Whole once it ends in a period
        let now = std::fs::read_to_string(file).ok().and_then(|now| now.strip_suffix('.')?.parse::<usize>().ok());
        if let Some(now) = now.filter(|now| ((now + 1) / 2 % 2).to_string() == me) {
            return Some(Turn(file.into(), now));
        }
        assert!(start.elapsed() < Duration::from_secs(120), "the other build stopped");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "only says how long things take"]
fn times() {
    super::close();
    let only = std::env::var("LIGMA_VISUAL_SPEED").unwrap_or_default();
    let (fixture, scene) = match std::env::var("LIGMA_VISUAL_OWN") {
        Ok(own) => {
            let parts: Vec<&str> = own.split('|').collect();
            let at = |index: usize| parts[index].parse::<f64>().unwrap();
            let fixture = Fixture::open(&data().join(format!("{}.zip", parts[0])));
            let scene = Scene::own(&fixture, Look::new(at(1), at(2), at(3), SIZE).on_pixels());
            (fixture, scene)
        }
        _ => {
            let fixture: Arc<Fixture> = Fixture::open(&data().join("scenes/dense.zip"));
            let scene = Scene::big(&fixture, 34, 2500);
            (fixture, scene)
        }
    };
    println!("{} nodes", scene.page.len());
    let mut stage = Stage::open(&fixture, true, None);
    let views = std::env::var("LIGMA_VISUAL_VIEWS").unwrap_or("far near".into());
    let rounds = std::env::var("LIGMA_VISUAL_ROUNDS").ok().and_then(|rounds| rounds.parse().ok()).unwrap_or(1);
    let edits = edits(&scene, &only, STEPS);
    for (number, (page, edit)) in (0..rounds).flat_map(|_| &edits).enumerate() {
        let mut page = page.clone();
        for (view, look) in [("far", scene.look), ("near", edit.near)] {
            if !views.contains(view) {
                continue;
            }
            let _turn = turn();
            // A fraction of a pixel in, as it is at most displays' scales
            let look = if std::env::var_os("LIGMA_VISUAL_ON_PIXELS").is_some() { look } else { look.moved(0.2, 0.4) };
            stage.tab(&format!("{view} {number}")).send(&page.whole(), |header| look.put(header));
            stage.still();
            for frame in &edit.first {
                stage.send(frame, |header| look.put(header));
            }
            let before = stage.still();
            let tiles = TILES_DRAWN[0].load(Ordering::Relaxed);
            played(&format!("{}, {view}, from {} KB each", edit.name, edit.steps.iter().map(Vec::len).sum::<usize>() / edit.steps.len() >> 10), &mut stage, &edit.steps, if edit.steps.len() < STEPS { TURN } else { STEP }, look);
            let after = stage.still();
            println!("  tiles drawn till it's still {}, of {} that changed in view", TILES_DRAWN[0].load(Ordering::Relaxed) - tiles, differ(&before, &after));
            played(&format!("{}, {view}, undone and redone", edit.name), &mut stage, &edit.turns, TURN, look);
            // Not in what the next takes
            let tab = stage.here().0;
            stage.tab("none").send(&fixture.frames[0], |header| look.put(header));
            stage.rest(Till::Shown);
            stage.closed(&tab);
        }
    }
}

/// How long it takes from an edit being taken in till what it changed is
/// drawn, for layers from all over a page, each dragged a little at some
/// zooms, as one that's quick or slow says nothing of the others.
/// `LIGMA_VISUAL_LAYERS` of them, or 20, `LIGMA_VISUAL_VIEWS="0.1 1"` the
/// zooms, and the rest as in `times`
#[test]
#[ignore = "only says how long things take"]
fn drags() {
    const STEPS: usize = 24;
    super::close();
    let given = |name: &str, or: &str| std::env::var(name).unwrap_or(or.into());
    let layers: usize = given("LIGMA_VISUAL_LAYERS", "20").parse().unwrap();
    let views: Vec<f64> = given("LIGMA_VISUAL_VIEWS", "0.1 1").split_whitespace().map(|scale| scale.parse().unwrap()).collect();
    let fixture = Fixture::open(&data().join(format!("{}.zip", given("LIGMA_VISUAL_OWN", "scenes/dense").split('|').next().unwrap())));
    let mut page = if std::env::var_os("LIGMA_VISUAL_OWN").is_some() { Page::read(&fixture.frames[0]) } else { Scene::big(&fixture, 34, 2500).page };
    // What a hand takes hold of: something put somewhere, of not much, in
    // a frame
    let every: Vec<u32> = page.ids().into_iter().filter(|&id| page.node(id).op() == "STATIC_TRANSFORM_BINDING" && page.node(id).place().is_some() && (2..=400).contains(&page.count(id))).collect();
    let picked: Vec<u32> = (0..layers).map(|index| every[(index * 2 + 1) * every.len() / (layers * 2)]).collect();
    println!("{} nodes, {} layers of {}", page.len(), picked.len(), every.len());
    let mut stage = Stage::open(&fixture, true, None);
    let ms = |took: Duration| took.as_secs_f64() * 1000.0;
    for scale in views {
        let (mut halves, mut all, mut firsts) = (Vec::new(), Vec::new(), Vec::new());
        for (at, &id) in picked.iter().enumerate() {
            let (x, y) = page.origin(page.id(id));
            let look = Look::new(x as f64 - SIZE.0 as f64 / scale / 2.0, y as f64 - SIZE.1 as f64 / scale / 2.0, scale, SIZE).on_pixels();
            if at == 0 {
                stage.tab(&format!("drags at {scale}")).send(&page.whole(), |header| look.put(header));
            } else {
                stage.look(look);
            }
            stage.still();
            let was = page.node(id).place().unwrap();
            let far = (2.0 / scale) as f32;
            let steps: Vec<Vec<u8>> = (1..=STEPS).map(|step| page.edit(&[id], |_, _, node| node.put((was.0 + (step as f32 * far).round(), was.1 + (step as f32 * far * 0.4).round())))).collect();
            let before = WORK.each_ref().map(|count| count.load(Ordering::Relaxed));
            PASSES.lock().unwrap().replace(Vec::new());
            let mut next = Instant::now();
            for step in &steps {
                stage.send(step, |header| look.put(header));
                next += STEP;
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
            }
            stage.rest(Till::Shown);
            let passes: Vec<Timed> = PASSES.lock().unwrap().take().unwrap_or_default().into_iter().filter(|pass| pass.thread == "native-render" && pass.steps.iter().any(|(name, took)| *name == "settle units" && !took.is_zero())).collect();
            let work: [usize; 3] = std::array::from_fn(|index| (WORK[index].load(Ordering::Relaxed) - before[index]) / passes.len().max(1));
            let mut took: Vec<f64> = passes.iter().map(|pass| ms(pass.took)).collect();
            firsts.extend(took.first().copied());
            all.extend(took.iter().skip(1).copied());
            for (step, pass) in passes.iter().enumerate().filter(|(_, pass)| ms(pass.took) > 8.0) {
                println!("    slow {scale} layer {at} edit {step}: {:.1} ms: {}", ms(pass.took), pass.tree.split_whitespace().collect::<Vec<_>>().join(" "));
            }
            took.sort_by(f64::total_cmp);
            let half = took.get(took.len() / 2).copied().unwrap_or(0.0);
            halves.push(half);
            let mut within: BTreeMap<&str, f64> = BTreeMap::new();
            for (name, took) in passes.iter().flat_map(|pass| &pass.steps) {
                *within.entry(name).or_default() += ms(*took) / passes.len() as f64;
            }
            let mut within: Vec<_> = within.into_iter().collect();
            within.sort_by(|a, b| b.1.total_cmp(&a.1));
            println!("  {scale} layer {at} of {} nodes: {half:.1} ms, {:.1} at most, {} passes, each {} encoded, {} drawn, {}k px: {}", page.count(page.id(id)), took.last().copied().unwrap_or(0.0), passes.len(), work[0], work[1], work[2] / 1000, within.iter().take(16).map(|(name, took)| format!("{name} {took:.1}")).collect::<Vec<_>>().join(", "));
        }
        let over = |most: f64| all.iter().filter(|took| **took > most).count();
        println!("drags|at {scale}|half, 95 % and all of layers {} ms|first edits {} ms|of {} after {} ms, {} over 5 and {} over 10 ms", spread(halves), spread(firsts), all.len(), spread(all.clone()), over(5.0), over(10.0));
    }
}

/// Threads of this program's own begun so far, not those of drivers and of
/// Windows
static BEGUN: AtomicUsize = AtomicUsize::new(0);
/// Each one's id, the latest of them
static BEGUN_IDS: [AtomicU32; 256] = [const { AtomicU32::new(0) }; 256];

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationThread(thread: *mut c_void, class: u32, into: *mut c_void, length: u32, needed: *mut u32) -> i32;
}

/// Called by Windows on each thread as it begins and ends
#[used]
#[link_section = ".CRT$XLD"]
static BEGINS: unsafe extern "system" fn(*mut c_void, u32, *mut c_void) = begins;

unsafe extern "system" fn begins(_: *mut c_void, reason: u32, _: *mut c_void) {
    const DLL_THREAD_ATTACH: u32 = 2;
    const WIN32_START_ADDRESS: u32 = 9;
    if reason != DLL_THREAD_ATTACH {
        return;
    }
    let (mut start, mut within) = (0usize, HMODULE::default());
    NtQueryInformationThread(GetCurrentThread().0, WIN32_START_ADDRESS, (&raw mut start).cast(), size_of::<usize>() as u32, std::ptr::null_mut());
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let _ = GetModuleHandleExW(flags, PCWSTR(start as *const u16), &mut within);
    if GetModuleHandleW(None).is_ok_and(|own| own == within) {
        let nth = BEGUN.fetch_add(1, Ordering::SeqCst);
        BEGUN_IDS[nth % BEGUN_IDS.len()].store(GetCurrentThreadId(), Ordering::SeqCst);
    }
}

/// The name of the `nth` of those, where it's still there
fn begun_name(nth: usize) -> String {
    let id = BEGUN_IDS[nth % BEGUN_IDS.len()].load(Ordering::SeqCst);
    let name = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, id).and_then(|thread| GetThreadDescription(thread)) };
    name.ok().and_then(|name| unsafe { name.to_string() }.ok()).unwrap_or_else(|| "one that's ended".into())
}

/// A few copies, for tests to take a moment
fn small() -> (Arc<Fixture>, Scene) {
    let fixture: Arc<Fixture> = Fixture::open(&data().join("scenes/dense.zip"));
    let mut scene = Scene::big(&fixture, 4, 300);
    scene.look = Look::new(-100.0, -2800.0, 0.09, SIZE).on_pixels();
    (fixture, scene)
}

/// Each edit played, then left alone, looks as the page opened like that,
/// whatever was kept of how it was. Every second edit from `first` on, seen
/// from afar or `near`
fn ends_as_opened(near: bool, first: usize) {
    // As `edits::REDRAWN`
    const ALLOW: Allow = Allow { most: 16, some: 1000, line: 2 };
    super::close();
    let (fixture, scene) = small();
    let mut stage = Stage::open(&fixture, true, None);
    for (number, (mut page, mut edit)) in edits(&scene, "", 30).into_iter().enumerate().skip(first).step_by(2) {
        let (view, look) = if near { ("near", edit.near.moved(0.2, 0.4)) } else { ("far", scene.look) };
        stage.tab(&format!("{view} {number}")).send(&page.whole(), |header| look.put(header));
        stage.still();
        for frame in edit.first.iter().chain(&edit.steps).chain(&edit.turns) {
            stage.send(frame, |header| look.put(header));
            std::thread::sleep(Duration::from_millis(1));
        }
        let (now, still) = (stage.now(), stage.still());
        stage.tab(&format!("{view} {number} again")).send(&edit.after.whole(), |header| look.put(header));
        let opened = stage.still();
        for (when, shown) in [("at once", &now), ("still", &still)] {
            check(&format!("editing::ends_as_opened {} {view} {when}", edit.name), shown, "opened like that", &opened, &ALLOW);
        }
    }
}

#[test]
fn ends_as_opened_far_first() {
    ends_as_opened(false, 0);
}

#[test]
fn ends_as_opened_far_second() {
    ends_as_opened(false, 1);
}

#[test]
fn ends_as_opened_near_first() {
    ends_as_opened(true, 0);
}

#[test]
fn ends_as_opened_near_second() {
    ends_as_opened(true, 1);
}

/// Nothing keeps the page's color as it was, though what blended with it, and
/// had it drawn under all of the tiles it's in, no longer does
#[test]
fn page_recolored_once_nothing_blends() {
    super::close();
    let (fixture, scene) = small();
    let mut blending = scene.page.clone();
    let [multiply, normal] = ["MULTIPLY", "NORMAL"].map(|mode| blending.named("BlendMode", mode));
    let was = blending.id(scene.frame);
    let around = blending.add("BLEND", vec![("childIndex", Value::Uint(was)), ("opacity", Value::Float(1.0)), ("blendMode", multiply)]);
    blending.edit(&[scene.group], |_, _, node| {
        let children: Vec<u32> = node.children().into_iter().map(|id| if id == was { around } else { id }).collect();
        node.set_children(&children);
    });
    let mut stage = Stage::open(&fixture, true, None);
    for (view, look) in [("near", close_to(&scene.page, scene.frame, 0.35)), ("far", scene.look)] {
        let mut page = blending.clone();
        stage.tab(view).send(&page.whole(), |header| look.put(header));
        stage.still();
        let edit = page.edit(&[around], |_, _, node| node.set("blendMode", normal.clone()));
        stage.send(&edit, |header| look.put(header));
        stage.still();
        let color = || serde_json::json!([0.9, 0.5, 0.1, 1.0]);
        stage.nudge(|header| header["bg"] = color());
        let shown = stage.still();
        stage.tab(&format!("{view} again")).send(&page.whole(), |header| {
            look.put(header);
            header["bg"] = color();
        });
        check(&format!("editing::page_recolored_once_nothing_blends {view}"), &shown, "opened like that", &stage.still(), &Allow { most: 16, some: 1000, line: 2 });
    }
}

/// What each change of an edit has done, past the first few, which split
/// what's edited: units told apart, matched and looked at for changes, units
/// encoded and tiles drawn
fn work_of(name: &str, steps: usize) -> [usize; 6] {
    super::close();
    let (fixture, scene) = small();
    let mut stage = Stage::open(&fixture, true, None);
    let (mut page, edit) = edits(&scene, name, steps).remove(0);
    stage.tab("edited").send(&page.whole(), |header| scene.look.put(header));
    stage.still();
    let counts = || [&TOLD_APART, &WORK[3], &WORK[4], &WORK[6], &WORK[0], &TILES_DRAWN[0]].map(|count| count.load(Ordering::SeqCst));
    // What's drawn once an edit's over isn't counted, which a slow computer
    // gets to between two
    EDITS_LAST.lock().unwrap().replace(Instant::now());
    let mut before = counts();
    for (index, frame) in edit.first.iter().chain(&edit.steps).take(steps).enumerate() {
        stage.send(frame, |header| scene.look.put(header));
        stage.rest(Till::Shown);
        if index == 5 {
            before = counts();
        }
    }
    let after = counts();
    EDITS_LAST.lock().unwrap().take();
    let work = std::array::from_fn(|at| (after[at] - before[at]).div_ceil(steps - 6));
    println!("{name}: {work:?} each");
    work
}

/// The first edit once the view's rested on tiles drew all of the view
/// again, on a dense page tens of milliseconds late, where each after it
/// draws only what it changed
#[test]
fn the_first_edit_draws_only_what_it_changed() {
    super::close();
    let (fixture, scene) = small();
    let mut stage = Stage::open(&fixture, true, None);
    let look = scene.look.on_pixels();
    let all = (look.size.0 * look.size.1) as usize;
    for (mut page, edit) in ["layer", "type"].into_iter().flat_map(|name| edits(&scene, name, 1)) {
        stage.tab(edit.name).send(&page.whole(), |header| look.put(header));
        stage.still();
        let before = WORK[2].load(Ordering::SeqCst);
        // Still editing till it's looked at, however slow the computer, as
        // once it's over all of the view is drawn again
        EDITS_LAST.lock().unwrap().replace(Instant::now());
        for frame in edit.first.iter().chain(&edit.steps).take(1) {
            stage.send(frame, |header| look.put(header));
        }
        let shown = stage.now();
        let drawn = WORK[2].load(Ordering::SeqCst) - before;
        EDITS_LAST.lock().unwrap().take();
        println!("{}: {drawn} of {all} pixels drawn", edit.name);
        assert!(drawn > 0 && drawn * 4 < all, "{}: {drawn} of {all} pixels drawn for the first edit", edit.name);
        check(&format!("editing::the_first_edit_draws_only_what_it_changed {}", edit.name), &shown, "at rest", &stage.still(), &Allow { most: 16, some: 1000, line: 2 });
    }
}

/// Every unit of the page was told apart, matched and looked at again for
/// each change, whatever changed
#[test]
fn an_edit_goes_through_what_it_changed() {
    for name in ["layer", "type", "background", "opacity", "blur"] {
        let [told_apart, matched, looked_at, ..] = work_of(name, 20);
        assert!(told_apart <= 8 && matched <= 16 && looked_at <= 8, "{name}: {told_apart} units told apart, {matched} matched, {looked_at} looked at");
    }
}

/// What's known of every unit was gone through for each step of a drag, for
/// what's known of the one that moved
#[test]
fn an_edit_lets_go_of_only_what_went() {
    for name in ["layer", "resize", "type"] {
        let [_, _, _, gone_through, ..] = work_of(name, 20);
        assert!(gone_through <= 32, "{name}: {gone_through} gone through");
    }
}

/// All of a frame was encoded again for each step of its opacity, or of how
/// far it's blurred
#[test]
fn a_faded_or_blurred_frame_isnt_encoded_again() {
    for name in ["opacity", "blur"] {
        let [.., encoded, _] = work_of(name, 20);
        assert_eq!(encoded, 0, "units encoded for each step of {name}");
    }
}

/// Every unit of the page was copied three times for each step, and gone
/// through as often, though all but a few stay where they are: those of the
/// frame that's changed are made again, and matched where they're moved
#[test]
fn an_edit_leaves_units_where_they_are() {
    super::close();
    let (fixture, scene) = small();
    let mut stage = Stage::open(&fixture, true, None);
    for (mut page, edit) in edits(&scene, "", 20) {
        stage.tab(edit.name).send(&page.whole(), |header| scene.look.put(header));
        stage.still();
        let units = stage.sizes().iter().find(|(name, _)| *name == "units").unwrap().1;
        for (what, frames) in [("begun", &edit.first), ("steps", &edit.steps), ("undone and redone", &edit.turns)] {
            let before = [&UNITS_COPIED, &UNITS_GONE_THROUGH, &UNITS_CHANGED].map(|count| count.load(Ordering::SeqCst));
            for frame in frames {
                stage.send(frame, |header| scene.look.put(header));
                stage.rest(Till::Shown);
            }
            let after = [&UNITS_COPIED, &UNITS_GONE_THROUGH, &UNITS_CHANGED].map(|count| count.load(Ordering::SeqCst));
            let [copied, through, changed] = std::array::from_fn(|at| (after[at] - before[at]) / frames.len().max(1));
            // Three times over those changed, and those of the frame it's in,
            // or of all it's between where what changes is far apart
            let around = match (edit.name, what) {
                ("a component's copies", _) | ("reorder", "undone and redone") => units * 3,
                ("drag a layer" | "type" | "drag a frame" | "reorder", _) => units / 3,
                _ => 8,
            };
            let most = changed * 3 + around;
            println!("{}, {what}: of {units} units {changed} changed, {copied} copied and {through} gone through each time", edit.name);
            assert!(copied == 0 && through <= most, "{}, {what}: of {units} units {copied} copied and {through} gone through each time", edit.name);
        }
    }
}

/// Every unit of the page was looked at, several times over, for each tile
/// drawn or left blank, to find the few in it
#[test]
fn whats_drawn_looks_at_the_units_near_it() {
    super::close();
    let (fixture, scene) = small();
    let mut stage = Stage::open(&fixture, true, None);
    let near = scene.look.zoomed(0.35);
    stage.tab("moved").send(&scene.page.clone().whole(), |header| near.put(header));
    stage.still();
    let units = stage.sizes().iter().find(|(name, _)| *name == "units").unwrap().1;
    // Of most steps, as one that takes a slow computer long enough for the
    // view to count as still draws other levels too
    let looked = |stage: &mut Stage, from: Look, step: f64| {
        let mut each: Vec<usize> = (1..=20)
            .map(|at| {
                let before = UNITS_LOOKED_AT.load(Ordering::SeqCst);
                stage.look(from.moved(at as f64 * step, 0.0));
                stage.rest(Till::Drawn);
                UNITS_LOOKED_AT.load(Ordering::SeqCst) - before
            })
            .collect();
        println!("{each:?}");
        each.sort_unstable();
        each[each.len() / 2]
    };
    // Over what's drawn already, then onto more
    let (nudged, panned) = (looked(&mut stage, near, 2.0), looked(&mut stage, near, 60.0));
    println!("of {units} units, {nudged} looked at each time it's nudged and {panned} as it's panned");
    // All of it in view and drawn already
    stage.look(scene.look);
    stage.still();
    let whole = looked(&mut stage, scene.look, 2.0);
    println!("{whole} looked at each time all of it's nudged");
    assert!(whole < units / 4, "{whole} of {units} units looked at each time all of it's nudged");
    assert!(nudged < units / 4, "{nudged} of {units} units looked at each time it's nudged");
}

/// Each two of thousands of areas changed were looked at to merge them, a
/// tenth of a second a frame
#[test]
fn thousands_of_areas_are_merged_by_where_they_are() {
    let areas: Vec<Rect> = (0..5000).map(|index| Rect::from_xywh((index % 80) as f32 * 19.0, (index / 80) as f32 * 15.0, 12.0, 9.0)).collect();
    let before = WORK[5].load(Ordering::SeqCst);
    let rects = Painter::patch_rects(&areas, (0, 0, (0.0, 0.0), 1.0), 1600, 1000);
    let merged = WORK[5].load(Ordering::SeqCst) - before;
    assert!(merged <= 64, "{merged} rects merged for 5000 areas");
    for area in &areas {
        let (x, y) = (area.center_x() as i32, area.center_y() as i32);
        assert!(rects.iter().any(|rect| (rect.left..rect.right).contains(&x) && (rect.top..rect.bottom).contains(&y)), "{x}, {y} isn't drawn again");
    }
}

/// One layer brought over others had tiles of all of them drawn again, and
/// none of it shown before they were
#[test]
fn whats_brought_forward_is_shown_as_an_edit() {
    let [.., tiles] = work_of("reorder", 20);
    assert_eq!(tiles, 0, "tiles drawn for each step before it's shown");
}

/// Threads were started to hash many nodes and waited for, and one was to
/// let go of units not drawn lately, which holds a change up for as long as
/// other programs keep the computer busy. The first moves the view too, which
/// starts one nothing waits for, see `Clocks`
#[test]
fn an_edit_starts_no_threads() {
    let began = BEGUN.load(Ordering::SeqCst);
    std::thread::spawn(|| {}).join().unwrap();
    assert!(BEGUN.load(Ordering::SeqCst) > began, "a thread begun isn't counted");
    super::close();
    let (fixture, scene) = small();
    // Of more nodes than one thread hashes alone
    let many = Scene::big(&fixture, 1, HASHED_ALONE + 1000);
    let mut stage = Stage::open(&fixture, true, None);
    let mut started = Vec::new();
    for (index, (mut page, edit)) in edits(&scene, "", 3).into_iter().chain(edits(&many, "resize", 3)).enumerate() {
        let look = if index == 0 { scene.look } else { edit.near };
        stage.tab(&index.to_string()).send(&page.whole(), |header| look.put(header));
        stage.rest(Till::Shown);
        if index == 0 {
            // For units only drawn that far away to be let go of
            std::thread::sleep(FRAGMENTS_KEPT + Duration::from_millis(200));
        }
        // Once all those asked for have begun, or one asked for before is
        // counted as if it was during the edit
        let others = || loop {
            let asked = THREADS.load(Ordering::SeqCst);
            let settled = THREADS_BEGUN.load(Ordering::SeqCst) == asked;
            let begun = BEGUN.load(Ordering::SeqCst);
            if settled && THREADS.load(Ordering::SeqCst) == asked {
                break (begun - asked, begun);
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let (before, first) = others();
        EDITS_LAST.lock().unwrap().replace(Instant::now());
        for frame in edit.first.iter().chain(&edit.steps).chain(edit.turns.iter().take(2)) {
            // Edited on for half a minute without the view moving, by when
            // what's free of the heaps is given back
            stage.later(Duration::from_secs(31));
            stage.send(frame, |header| edit.near.put(header));
            stage.rest(Till::Shown);
        }
        EDITS_LAST.lock().unwrap().take();
        let (after, last) = others();
        started.push((edit.name, after - before));
        if after > before {
            println!("{}: {:?}", edit.name, (first..last).map(begun_name).collect::<Vec<_>>());
        }
    }
    println!("{started:?}");
    assert!(started.iter().all(|(_, threads)| *threads == 0), "threads started during each: {started:?}");
}

/// Changes that took longer to take in than to come were all taken in
/// before any was drawn, so nothing showed till they stopped, and what was
/// drawn between them wasn't shown before more were taken in. As many are
/// as drawing them is worth, so the last isn't held up by it for long
#[test]
fn changes_that_pile_up_are_shown_meanwhile() {
    super::close();
    let (fixture, scene) = small();
    let mut stage = Stage::open(&fixture, true, None);
    let millis = Duration::from_millis;
    // Drawn into part of the view, and as all of it, and where drawing takes
    // so long that as many as it's worth would leave nothing new on screen
    // for half a second
    for (only, change, draw, each) in [("layer", 3, 3, FRAMES_FOR_DRAWING), ("background", 3, 3, FRAMES_FOR_DRAWING), ("thousands", 3, 3, FRAMES_FOR_DRAWING), ("background", 10, 60, 25)] {
        for (mut page, edit) in edits(&scene, only, STEPS) {
            stage.tab(edit.name).send(&page.whole(), |header| edit.near.put(header));
            stage.still();
            for frame in &edit.first {
                stage.send(frame, |header| edit.near.put(header));
            }
            stage.still();
            EDITS_LAST.lock().unwrap().replace(Instant::now());
            watch();
            COUNTED.lock().unwrap().replace(Counted { change: millis(change), draw: millis(draw), hold: true, passes: Vec::new() });
            for frame in &edit.steps {
                stage.send(frame, |header| edit.near.put(header));
            }
            COUNTED.lock().unwrap().as_mut().unwrap().hold = false;
            shown_till_rest(&stage);
            EDITS_LAST.lock().unwrap().take();
            let passes = COUNTED.lock().unwrap().take().unwrap().passes;
            // The first may begin with fewer, on a slow computer
            let steps = edit.steps.len();
            let all = passes.iter().all(|(took, handed)| *took <= each && *handed) && passes.iter().map(|(took, _)| *took as usize).sum::<usize>() == steps;
            assert!(all && passes.len() <= steps.div_ceil(each as usize) + 1, "{}: changes each pass took in, and whether they were handed over before more were: {passes:?}", edit.name);
        }
    }
}

/// A big page sent whole again as it opens held up the thread that draws for
/// over a tenth of a second. It's made elsewhere, with what's sent after it
/// taken in after it, whatever becomes of it
#[test]
fn a_big_page_sent_again_holds_nothing_up() {
    let test = "editing::a_big_page_sent_again_holds_nothing_up";
    super::close();
    let fixture: Arc<Fixture> = Fixture::open(&data().join("scenes/dense.zip"));
    let scene = Scene::big(&fixture, 1, 9000);
    let look = Look::new(-100.0, -2800.0, 0.2, SIZE).on_pixels();
    let there = look.moved(0.1, 0.1);
    let mut stage = Stage::open(&fixture, true, None);
    let (_, cells) = scene.grid.as_ref().unwrap();
    // As it's sent again, and with what's sent after it
    let mut now = scene.page.clone();
    now.edit(&cells[..300], |page, _, node| {
        let paint = page.paint(paints(node)[0], [0.9, 0.2, 0.1]);
        node.set_paint(paint);
    });
    let again = now.whole();
    assert!(again.len() >= WHOLE_AHEAD, "too small to be made elsewhere");
    let after = now.edit(&cells[300..400], |_, _, node| {
        let (x, y) = node.place().unwrap();
        node.put((x + 30.0, y + 20.0));
    });
    let expected = {
        stage.tab("fresh").send(&now.clone().whole(), |header| there.put(header));
        stage.still()
    };
    // Another page of the file, sent whole in the same tab
    let page = &fixture.frames[0];
    let other = {
        stage.tab("fresh page").send(page, |header| there.put(header));
        stage.still()
    };
    // Broken off, it's not taken in, nor is what's sent after
    let broken = &again[..again.len() - 1000];
    for (name, first, then) in [("sent again", None, None), ("sent again broken off first", Some(broken), None), ("sent again, then another page", None, Some(page))] {
        stage.tab(name).send(&scene.page.clone().whole(), |header| look.put(header));
        stage.still();
        *EXPECTED.lock().unwrap() = first.map(|_| Vec::new());
        let held = MAKING_HELD.lock().unwrap();
        let before = stage.sent();
        BUSY.lock().unwrap().clear();
        CHANGES_SHOWN.lock().unwrap().replace(Vec::new());
        for whole in first.into_iter().chain([&again[..]]) {
            stage.send(whole, |header| look.put(header));
        }
        stage.send(&after, |header| look.put(header));
        if let Some(page) = then {
            stage.send(page, |header| look.put(header));
        }
        stage.look(there);
        let began = Instant::now();
        while !BUSY.lock().unwrap().contains("messages held") {
            assert!(began.elapsed() < Duration::from_secs(20), "{test}: nothing's drawn while it's made, {name}");
            let _ = stage.ask(Till::Still).recv_timeout(Duration::from_millis(2));
        }
        // Nor is what a page left has fetched, while the one after waits
        assert!(stage.images.requests.holds.load(Ordering::Relaxed) > 0, "{test}: images fetched while it's made, {name}");
        let early = CHANGES_SHOWN.lock().unwrap().take().unwrap().into_iter().find(|(_, changes, _)| *changes > before);
        assert!(early.is_none(), "{test}: what's sent after it is shown before it, {name}");
        drop(held);
        let shown = stage.still();
        let said = EXPECTED.lock().unwrap().take().unwrap_or_default();
        assert!(said.len() == first.iter().len() && said.iter().all(|said| said.contains("not applied")), "{test}: {said:?}");
        check(test, &shown, name, if then.is_some() { &other } else { &expected }, &super::NEAR);
    }
    // Closed while it's made, it's not waited for
    stage.tab("closed").send(&scene.page.clone().whole(), |header| look.put(header));
    stage.still();
    let held = MAKING_HELD.lock().unwrap();
    stage.send(&again, |header| look.put(header));
    stage.send(&after, |header| look.put(header));
    stage.tab("after").send(page, |header| there.put(header));
    stage.closed("closed");
    check(test, &stage.still(), "the tab after", &other, &super::NEAR);
    // Nor taken in once it's made
    drop(held);
    stage.look(look);
    stage.look(there);
    check(test, &stage.still(), "the tab after, once it's made", &other, &super::NEAR);
}

/// It ends at once while a big page is being made elsewhere, as another
/// can't be started on a GPU that was lost till it has
#[test]
fn ends_while_a_big_page_is_made() {
    let test = "editing::ends_while_a_big_page_is_made";
    super::close();
    let fixture: Arc<Fixture> = Fixture::open(&data().join("scenes/dense.zip"));
    let scene = Scene::big(&fixture, 1, 9000);
    let look = Look::new(-100.0, -2800.0, 0.2, SIZE).on_pixels();
    let mut stage = Stage::open(&fixture, true, None);
    let whole = scene.page.clone().whole();
    assert!(whole.len() >= WHOLE_AHEAD, "too small to be made elsewhere");
    stage.tab("ends").send(&whole, |header| look.put(header));
    stage.still();
    let held = MAKING_HELD.lock().unwrap();
    BUSY.lock().unwrap().clear();
    stage.send(&whole, |header| look.put(header));
    let began = Instant::now();
    while !BUSY.lock().unwrap().contains("messages held") {
        assert!(began.elapsed() < Duration::from_secs(20), "{test}: it's not made elsewhere");
        let _ = stage.ask(Till::Still).recv_timeout(Duration::from_millis(2));
    }
    let ending = std::thread::spawn(move || drop(stage));
    // What was being drawn is finished first, which takes long without a GPU
    let most = Duration::from_secs(if super::software() { 120 } else { 20 });
    let began = Instant::now();
    while !ending.is_finished() && began.elapsed() < most {
        std::thread::sleep(Duration::from_millis(5));
    }
    let ended = ending.is_finished();
    drop(held);
    ending.join().unwrap();
    assert!(ended, "{test}: it waits for the page to be made");
}
