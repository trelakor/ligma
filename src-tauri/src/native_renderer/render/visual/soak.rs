//! What people do all day, over and over: files opened, moved over and zoomed
//! into, tabs and pages switched, the window resized, things edited, left
//! alone and come back to, and the renderer turned off and on. What the
//! process and the renderer hold is written down each time it's at rest, and
//! whatever goes on growing is a leak, but for what the driver keeps for
//! each of a few command lists, the most any took, which the census tells
//! apart. Takes minutes, so it's run by name:
//! `renderer-tests soak:: --ignored --nocapture --test-threads=1`, for
//! `LIGMA_VISUAL_SOAK` seconds, and with `LIGMA_VISUAL_OWN` as in
//! `speed::waits`, over a recording of your own. `LIGMA_NATIVE_DEV=1` with
//! `LIGMA_NATIVE_CENSUS=1` says what of the GPU's memory it was, and
//! `LIGMA_VISUAL_WHO=1` who holds more of the heaps

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::super::{committed, gpu_census};
use super::super::{Painter, PASSES};
use super::heap::{self, heaps};
use super::memory::gpu_used;
use super::stage::{Fixture, Stage, Till};
use super::{data, Look, RAN_OUT};

/// The scenes opened each round, and how far out each is seen whole
const FILES: [(&str, f64); 8] = [("dense", 0.05), ("glass_layers", 0.3), ("photos", 0.2), ("shaders", 0.1), ("images", 0.2), ("blurs", 0.2), ("interface", 0.2), ("text", 0.2)];
/// Those edited each round, each at the pace of a hand
const EDITS: [&str; 7] = ["shader-settings", "swap-an-image", "drag-a-shader", "add-and-delete", "type", "move-under-glass", "drag-what-blurs"];
/// Rounds till one's like another, but for where in the files it goes
const CYCLE: usize = 3;
const SIZES: [(u32, u32); CYCLE] = [(1600, 1000), (1100, 900), (1920, 1080)];
const STEP: Duration = Duration::from_millis(5);

type Held = Vec<(&'static str, usize)>;

impl Painter {
    pub(in crate::native_renderer::render) fn sizes(&self) -> Held {
        let kept = self.kept.lock().unwrap();
        let mut sizes = vec![
            ("seeded", self.seeded.len()),
            ("seeds asked", self.seeds_asked.len()),
            ("units", self.units.len()),
            ("pictures", self.pictures.len()),
            ("images", self.images.len()),
            ("images asked", self.asked.len()),
            ("images wanted", self.wanted.len()),
            ("images needed", self.needed.len()),
            ("images grown", self.grown.len()),
            ("images shrunk", self.shrunk.len()),
            ("images' floors", self.floors.len()),
            ("images failed", self.failed.len()),
            ("images lessened", self.lessened.len()),
            ("images for next", self.for_next.len()),
            ("images waited for", self.waiting_areas.len()),
            ("areas waiting", self.waiting_areas.values().map(Vec::len).sum()),
            ("images' units", self.image_units.values().map(|units| units.len()).sum()),
            ("images requested", self.requests.queue.lock().unwrap().len()),
            ("images fetching", self.requests.fetching.lock().unwrap().len()),
            ("tiles", self.tiles.len()),
            ("tiles mismatched", self.mismatched.len()),
            ("rasters", self.rasters.len()),
            ("paths", self.vello_paths.bytes().0 .0),
            ("paths simplified", self.vello_paths.bytes().1 .0),
            ("coarser at", self.coarser_at.len()),
            ("changing", self.changing.len()),
            ("looks", self.looks.len()),
            ("aliases", self.aliases.len()),
            ("regrouped", self.regrouped.len()),
            ("regroups", self.regroups.len()),
            ("unchanged", self.unchanged.len()),
            ("vello can't", self.vello_cant.len()),
            ("tiles of Skia's", self.tiles.values().filter(|tile| !tile.vello).count()),
            ("vello uses", self.vello_uses.len()),
            ("vello shown", self.vello_shown.len() + self.vello_shown_before.len()),
            ("vello in view", self.vello_in_view.len()),
            ("fragments", self.fragments.len()),
            ("spare", self.spare.len()),
            ("thumbs", self.thumbs.len()),
            ("thumb pages", self.thumb_pages.len()),
            ("page images", self.page_images.len()),
            ("trees parked", self.parked.len()),
            ("effects kept", kept.count()),
            ("effects' places", self.effect_at.len()),
            ("effects' runs", kept.runs()),
            ("KB of effects kept", kept.bytes()[0] >> 10),
            ("KB of effects in files", kept.bytes()[1] >> 10),
            ("effects stale", kept.stale.len()),
            ("effects waiting", self.effects_waiting.len() + self.effects_due.len() + self.effects_new.len()),
            ("effects to run later", self.effects_later.len()),
            ("effects running", self.effects_running.len() + self.effects_again.len()),
            ("effects' nodes", self.effect_nodes.len()),
            ("effects' last", self.effect_last.len()),
            ("effects' images", self.effect_images.len()),
            ("versions", self.versions.len()),
            ("sharpened", self.sharpened.len()),
            ("sharper from", self.sharper_from.len()),
            ("checked", self.checked.len() + self.checked_at.len() + self.touched.len()),
            ("graves", self.graves.len()),
            ("between", self.between.len() + self.pyramid.len()),
            ("tree's nodes", self.tree.as_ref().map_or(0, |tree| tree.forest.nodes.len())),
        ];
        sizes.extend(self.vello.iter().flat_map(|vello| vello.sizes()));
        sizes
    }
}

/// The process's handles and threads
pub fn handles() -> (usize, usize) {
    let held = process();
    let of = |what: &str| held.iter().find(|(name, _)| *name == what).map_or(0, |(_, count)| *count);
    (of("handles"), of("threads"))
}

/// What the process holds
fn process() -> Held {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    use windows::Win32::System::Threading::GetCurrentProcess;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetProcessHandleCount(process: HANDLE, count: *mut u32) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetGuiResources(process: HANDLE, kind: u32) -> u32;
    }
    let me = unsafe { GetCurrentProcess() };
    let mut handles = 0;
    unsafe { GetProcessHandleCount(me, &mut handles) };
    let windows = unsafe { GetGuiResources(me, 0) + GetGuiResources(me, 1) };
    let all = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }.unwrap();
    let mut entry = THREADENTRY32 { dwSize: std::mem::size_of::<THREADENTRY32>() as u32, ..Default::default() };
    let mut threads = 0;
    let mut more = unsafe { Thread32First(all, &mut entry) }.is_ok();
    while more {
        threads += (entry.th32OwnerProcessID == std::process::id()) as usize;
        more = unsafe { Thread32Next(all, &mut entry) }.is_ok();
    }
    let _ = unsafe { windows::Win32::Foundation::CloseHandle(all) };
    let [private, used, _] = heaps();
    let slabs = committed::holds().0;
    vec![
        ("KB of the GPU", gpu_used() as usize >> 10),
        ("KB private", private >> 10),
        ("KB in heaps", used >> 10),
        // Of those, what Skia keeps up to a limit
        ("KB of glyphs", skia_safe::graphics::font_cache_used() >> 10),
        ("KB of masks", skia_safe::graphics::resource_cache_total_bytes_used() >> 10),
        ("pipelines made", gpu_census::PIPELINES.load(Ordering::Relaxed)),
        ("MB of slabs", slabs.iter().map(|(all, _)| *all as usize).sum()),
        ("handles", handles as usize),
        ("windows' objects", windows as usize),
        ("threads", threads),
    ]
}

/// What's grown over `rounds`, which come in cycles of `every` that differ:
/// what's held over each of the last of those being more than over each
/// before, once the first have settled. Nothing's said of too few of them
fn growing(rounds: &[Held], every: usize) -> Vec<String> {
    let settled = &rounds[rounds.len() / 3..];
    let cycles: Vec<&[Held]> = settled[settled.len() % every..].chunks(every).collect();
    let (before, after) = cycles.split_at(cycles.len() / 2);
    let Some(last) = rounds.last().filter(|_| before.len() > 1) else { return Vec::new() };
    let of = |cycles: &[&[Held]], name: &str| cycles.iter().map(|cycle| cycle.iter().flatten().filter(|(other, _)| *other == name).map(|(_, count)| count).sum::<usize>() / every).collect::<Vec<usize>>();
    let grown = last.iter().filter_map(|(name, _)| {
        let (before, after) = (of(before, name), of(after, name));
        let (most, least) = (*before.iter().max()?, *after.iter().min()?);
        let room = match *name {
            // Up and down by a third, as heaps give back what's free of them
            "KB private" => most / 3,
            name if name.starts_with("KB") => most / 100 + (1 << 10),
            _ => most / 100 + 2,
        };
        (least > most + room).then(|| format!("{name}: {before:?}, then {after:?}"))
    });
    grown.collect()
}

/// Says what's held after each round, and of what the renderer has only what
/// changes
fn say(rounds: &[Held]) {
    let Some(last) = rounds.last() else { return };
    for (name, _) in last {
        let each: Vec<usize> = rounds.iter().map(|held| held.iter().find(|(other, _)| other == name).map_or(0, |(_, count)| *count)).collect();
        if each.iter().any(|count| *count != each[0]) || each[0] > 0 {
            println!("  {name:20} {}", each.iter().map(usize::to_string).collect::<Vec<_>>().join(" "));
        }
    }
}

struct File {
    name: String,
    fixture: Arc<Fixture>,
    look: Look,
}

/// What's opened, and what's edited
fn files() -> (Vec<File>, Vec<File>) {
    if let Ok(own) = std::env::var("LIGMA_VISUAL_OWN") {
        let parts: Vec<&str> = own.split('|').collect();
        let at = |index: usize| parts[index].parse::<f64>().unwrap();
        let look = Look::new(at(1), at(2), at(3), SIZES[0]);
        return (vec![File { name: "own".into(), fixture: Fixture::open(&data().join(format!("{}.zip", parts[0]))), look }], Vec::new());
    }
    let open = |kind: &str, name: &str, look| File { name: name.into(), fixture: Fixture::open(&data().join(format!("{kind}/{name}.zip"))), look };
    let scenes = FILES.iter().map(|(name, scale)| open("scenes", name, Look::new(-10.0, -10.0, *scale, SIZES[0]))).collect();
    let edits = EDITS.iter().map(|name| open("edits", name, Look::new(0.0, 0.0, 1.0, (780, 680)))).collect();
    (scenes, edits)
}

/// Into a place of `look`, about it and back out, another each `turn`
fn move_about(stage: &mut Stage, look: Look, turn: usize, own: bool) {
    // Spread evenly over the view, never twice the same
    let part = |by: f64| (turn as f64 * by + 0.13).fract();
    let (across, down) = (part(0.618_033_988_75), part(0.754_877_666_25));
    let deep = if own { [16.0, 45.0, 90.0][turn % 3] } else { [4.0, 9.0, 25.0][turn % 3] };
    let at = |zoom: f64, by: f64| {
        let scale = look.scale * zoom;
        let wide = (look.size.0 as f64, look.size.1 as f64);
        // The place is in the middle, once it's zoomed into
        let (x, y) = (look.x + across * wide.0 / look.scale, look.y + down * wide.1 / look.scale);
        let near = 1.0 - 1.0 / zoom;
        let middle = (look.x + wide.0 / 2.0 / look.scale, look.y + wide.1 / 2.0 / look.scale);
        let (x, y) = (middle.0 + (x - middle.0) * near, middle.1 + (y - middle.1) * near);
        Look { x: x - wide.0 / 2.0 / scale, y: y - wide.1 / 2.0 / scale, scale, ..look }.moved(by, by * 0.4)
    };
    let mut go = |look: Look| {
        stage.look(look);
        std::thread::sleep(STEP);
    };
    const STEPS: usize = 36;
    for step in 0..=STEPS {
        go(at(f64::powf(deep, step as f64 / STEPS as f64), 0.0));
    }
    for step in 0..STEPS {
        go(at(deep, step as f64 * 24.0));
    }
    // Looked at a while, which most of the time it is
    stage.rest(Till::Shown);
    let mut go = |look: Look| {
        stage.look(look);
        std::thread::sleep(STEP);
    };
    for step in (0..=STEPS).rev() {
        go(at(f64::powf(deep, step as f64 / STEPS as f64), step as f64 * 24.0));
    }
}

/// A round of it all, and what's held at rest after
fn round(stage: &mut Stage, files: &[File], edits: &[File], round: usize) -> Held {
    let own = edits.is_empty();
    let mut closed = Vec::new();
    for (index, file) in files.iter().enumerate() {
        let look = Look { size: SIZES[(round + index) % CYCLE], dpr: [1.0, 1.0, 1.5][round % CYCLE], ..file.look };
        // Every other one a page of the same file, and the rest tabs of
        // their own, closed after
        let tab = if index % 2 == 0 { "file".to_string() } else { format!("{} {round}", file.name) };
        if index % 2 == 1 {
            closed.push(tab.clone());
        }
        stage.tab(&tab).send(&file.fixture.frames[0], |header| look.put(header));
        for turn in 0..if own { 4 } else { 1 } {
            move_about(stage, look, round * files.len() * 4 + index * 4 + turn, own);
        }
        let resized = Look { size: SIZES[(round + index + 1) % SIZES.len()], ..look };
        stage.look(resized);
        stage.rest(Till::Shown);
        // To another tab and back, its scene still there
        let here = stage.here();
        let other = file.fixture.clone();
        stage.tab("other").send(&other.frames[0], |header| look.zoomed(look.scale * 2.0).put(header));
        stage.rest(Till::Shown);
        stage.back(here.0, here.1);
        stage.look(look);
        stage.rest(Till::Shown);
    }
    for file in edits {
        let tab = format!("{} {round}", file.name);
        stage.tab(&tab);
        for body in &file.fixture.frames {
            stage.send(body, |header| file.look.put(header));
            std::thread::sleep(STEP);
        }
        stage.rest(Till::Shown);
        closed.push(tab);
    }
    stage.rerun();
    if round % CYCLE == CYCLE - 1 {
        stage.forget();
    }
    // The file it's left on, the same each time
    let file = &files[0];
    stage.tab("file").send(&file.fixture.frames[0], |header| file.look.put(header));
    stage.still();
    for tab in closed {
        stage.closed(&tab);
    }
    rested(stage)
}

fn rested(stage: &Stage) -> Held {
    // Past `IDLE`, and when what runs effects goes
    std::thread::sleep(Duration::from_millis(3800));
    stage.sleep();
    stage.still();
    stage.sleep();
    std::thread::sleep(Duration::from_millis(300));
    // The tests' own
    PASSES.lock().unwrap().clear();
    let mut held = process();
    held.extend(stage.sizes());
    held
}

fn lasts(or: u64) -> Duration {
    Duration::from_secs(std::env::var("LIGMA_VISUAL_SOAK").ok().and_then(|seconds| seconds.parse().ok()).unwrap_or(or))
}

/// All the files' images and effects at once, as one renderer has them all
fn opened(files: &[File], edits: &[File]) -> Stage {
    let all: Vec<_> = files.iter().chain(edits).map(|file| file.fixture.clone()).collect();
    Stage::open(&all[0].with(&all[1..]), true, None)
}

#[test]
#[ignore = "takes minutes"]
fn all_day() {
    super::close();
    let (files, edits) = files();
    let mut stage = opened(&files, &edits);
    let (began, ran_out) = (Instant::now(), RAN_OUT.load(Ordering::Relaxed));
    let mut rounds = Vec::new();
    // With LIGMA_VISUAL_WHO=1, who holds more of the heaps at the end than
    // once the first rounds have settled
    let (mut counting, mut settled) = (false, None);
    while rounds.len() < CYCLE * 3 || began.elapsed() < lasts(240) {
        let number = rounds.len();
        rounds.push(round(&mut stage, &files, &edits, number));
        if number == 0 {
            counting = heap::counts();
        } else if counting && settled.is_none() && number % CYCLE == CYCLE - 1 && began.elapsed() > lasts(240) / 3 {
            settled = Some((number, heap::now()));
        }
        // With LIGMA_NATIVE_CENSUS=1, what of the GPU's memory it was
        if gpu_census::on() && number % CYCLE == CYCLE - 1 {
            println!("after round {number}:\n{}", gpu_census::report());
        }
    }
    println!("{} rounds in {:.0} s, {} drawn twice for room", rounds.len(), began.elapsed().as_secs_f64(), RAN_OUT.load(Ordering::Relaxed) - ran_out);
    say(&rounds);
    if let Some((number, settled)) = settled {
        println!("since round {number}:");
        heap::say_grown(&settled);
    }
    let growing = growing(&rounds, CYCLE);
    assert!(growing.is_empty(), "soak::all_day: these go on growing:\n  {}", growing.join("\n  "));
}

/// The renderer turned off and on, as from the settings
#[test]
#[ignore = "takes minutes"]
fn off_and_on() {
    super::close();
    let (files, edits) = files();
    let began = Instant::now();
    let mut rounds = Vec::new();
    while rounds.len() < files.len() * 3 || began.elapsed() < lasts(240) / 3 {
        let mut stage = opened(&files, &edits);
        let file = &files[rounds.len() % files.len()];
        stage.tab("file").send(&file.fixture.frames[0], |header| file.look.put(header));
        move_about(&mut stage, file.look, 0, edits.is_empty());
        stage.rest(Till::Shown);
        drop(stage);
        // What lets go of it on threads of its own is done by then
        std::thread::sleep(Duration::from_millis(1500));
        rounds.push(process());
    }
    println!("{} times off and on in {:.0} s", rounds.len(), began.elapsed().as_secs_f64());
    say(&rounds);
    let growing = growing(&rounds, files.len());
    assert!(growing.is_empty(), "soak::off_and_on: these go on growing:\n  {}", growing.join("\n  "));
}
