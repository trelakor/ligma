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
//! `LIGMA_VISUAL_WHO=1` who holds more of the heaps, with
//! `LIGMA_VISUAL_OVER=1` too over a big file, which it's too slow for
//! otherwise

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::super::super::rt::IdMap;
use super::super::super::{committed, gpu_census};
use super::super::{Painter, OUTDATED, PASSES};
use super::heap::{self, heaps};
use super::memory::gpu_used;
use super::page::Page;
use super::shuffled::{Edited, Random};
use super::stage::{Fixture, Stage, Till, FETCHES};
use super::{data, Look, RAN_OUT};

/// The scenes opened each round, and how far out each is seen whole
const FILES: [(&str, f64); 8] = [("dense", 0.05), ("glass_layers", 0.3), ("photos", 0.2), ("shaders", 0.1), ("images", 0.2), ("blurs", 0.2), ("interface", 0.2), ("text", 0.2)];
/// Those edited each round, each at the pace of a hand
const EDITS: [&str; 7] = ["shader-settings", "swap-an-image", "drag-a-shader", "add-and-delete", "type", "move-under-glass", "drag-what-blurs"];
/// Rounds till one's like another, but for where in the files it goes
const CYCLE: usize = 3;
const SIZES: [(u32, u32); CYCLE] = [(1600, 1000), (1100, 900), (1920, 1080)];
const STEP: Duration = Duration::from_millis(5);

/// Cycles it takes to tell what grows, the first of them to settle
const JUDGED: usize = 4;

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
            ("images yet to come", self.asked.keys().filter(|key| !self.images.contains_key(*key)).count()),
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
            ("tree's paths", self.tree.as_ref().map_or(0, |tree| tree.forest.paths.len())),
            ("tree's nodes", self.tree.as_ref().map_or(0, |tree| tree.forest.nodes.len())),
        ];
        sizes.extend([("scratch", self.scratch.len()), ("tiles being drawn", self.drawn_tiles.len()), ("held", self.held.len() + self.images_later.len())]);
        sizes.extend(self.vello.iter().flat_map(|vello| vello.sizes()));
        sizes
    }

    /// As if nothing had come for `by` longer, for what waits for that
    pub(in crate::native_renderer::render) fn later(&mut self, by: Duration) {
        let mut stamps = vec![&mut self.drawn, &mut self.moved, &mut self.came, &mut self.all_drawn, &mut self.heaps_seen.0, &mut self.edited, &mut self.fitted, &mut self.cleaned, &mut self.swept, &mut self.image_came_at, &mut self.far_redrawn, &mut self.levels_redrawn, &mut self.zoom.1];
        stamps.extend(self.needed.values_mut().map(|(_, at)| at));
        stamps.extend(self.grown.values_mut().chain(self.shrunk.values_mut()));
        stamps.extend(self.effect_images.values_mut().map(|on| &mut on.at));
        stamps.extend(self.unseen.iter_mut().flat_map(|(first, last)| [first, last]));
        stamps.extend(self.opening.as_mut());
        for at in stamps {
            *at = at.checked_sub(by).unwrap_or(*at);
        }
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
        ("KB of the driver's own", heap::drivers() >> 10),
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
/// before, once the first have settled. Too few to tell is as bad
fn growing(rounds: &[Held], every: usize) -> Vec<String> {
    let settled = &rounds[(rounds.len() / 3 / every * every).max(every).min(rounds.len())..];
    let cycles: Vec<&[Held]> = settled[settled.len() % every..].chunks(every).collect();
    let (before, after) = cycles.split_at(cycles.len() / 2);
    let Some(last) = rounds.last().filter(|_| cycles.len() >= 3) else { return vec![format!("{} rounds are too few to tell, it takes {}", rounds.len(), every * JUDGED)] };
    let of = |cycles: &[&[Held]], name: &str| cycles.iter().map(|cycle| cycle.iter().flatten().filter(|(other, _)| *other == name).map(|(_, count)| count).sum::<usize>() / every).collect::<Vec<usize>>();
    let grown = last.iter().filter_map(|(name, _)| {
        let (before, after) = (of(before, name), of(after, name));
        let (most, least) = (*before.iter().max()?, *after.iter().min()?);
        let room = match *name {
            // Up and down by a third, as heaps give back what's free of them
            "KB private" => most / 3,
            // Never much up or down once settled
            "KB of the driver's own" => 6 << 10,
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
    held(stage)
}

fn held(stage: &Stage) -> Held {
    // The tests' own
    PASSES.lock().unwrap().clear();
    *OUTDATED.lock().unwrap() = Vec::new();
    let mut held = process();
    held.extend(stage.sizes());
    held
}

fn lasts(or: u64) -> Duration {
    Duration::from_secs(std::env::var("LIGMA_VISUAL_SOAK").ok().and_then(|seconds| seconds.parse().ok()).unwrap_or(or))
}

/// All the files' images and effects at once, as one renderer has them all,
/// and as many threads as the app has images come on
fn opened(files: &[File], edits: &[File]) -> Stage {
    FETCHES.store(super::super::FETCHES_LEAST, Ordering::Relaxed);
    let all: Vec<_> = files.iter().chain(edits).map(|file| file.fixture.clone()).collect();
    Stage::open(&all[0].with(&all[1..]), true, None)
}

#[test]
#[ignore = "takes minutes"]
fn all_day() {
    let growing = day(&mut || {});
    assert!(growing.is_empty(), "soak::all_day: these go on growing:\n  {}", growing.join("\n  "));
}

/// A little more of each held on to each round is told as growing, in as
/// many rounds as `all_day` takes at least
#[test]
#[ignore = "takes minutes"]
fn leaks_are_told() {
    use windows::Win32::Graphics::Direct3D12::*;
    let device = super::super::Device::open().unwrap().device;
    let mut lists = Vec::new();
    let growing = day(&mut || unsafe {
        std::mem::forget((0..4).map(|_| vec![1u8; 512 << 10]).collect::<Vec<_>>());
        let properties = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut heap: Option<ID3D12Heap> = None;
        device.CreateHeap(&D3D12_HEAP_DESC { SizeInBytes: 8 << 20, Properties: properties, Alignment: 0, Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS }, &mut heap).unwrap();
        std::mem::forget(heap.unwrap());
        for _ in 0..20 {
            let _ = windows::Win32::System::Threading::CreateEventW(None, false, false, None);
        }
        for _ in 0..8 {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            list.Close().unwrap();
            lists.push((allocator, list));
        }
    });
    for what in ["KB in heaps", "KB of the GPU", "handles", "KB of the driver's own"] {
        assert!(growing.iter().any(|grown| grown.starts_with(what)), "soak::leaks_are_told: {what} held on to isn't told, only:\n  {}", growing.join("\n  "));
    }
}

/// What goes on growing, up to where it levels off or not, is told apart
/// from what goes up and down or once, in no more rounds than `all_day` takes
#[test]
fn growing_is_told() {
    let held = |each: &dyn Fn(usize) -> usize, name, rounds| -> Vec<Held> { (0..rounds).map(|round| vec![(name, each(round))]).collect() };
    let told = |name, each: &dyn Fn(usize) -> usize| growing(&held(each, name, CYCLE * JUDGED), CYCLE).len();
    let own = "KB of the driver's own";
    // As measured with what copies images made on 24 threads by turns, and on one
    let climbed = [271, 183, 188, 195, 195, 200, 203, 209, 209, 210, 211, 212].map(|mb| mb << 10);
    let level = [406, 153, 153, 153, 153, 153, 153, 153, 153, 154, 154, 154].map(|mb| mb << 10);
    assert_eq!((told(own, &|round| climbed[round]), told(own, &|round| level[round])), (1, 0));
    assert_eq!(told("handles", &|round| 670 + round * 5), 1);
    assert_eq!(told("handles", &|round| 670 + round % 4 * 5), 0);
    assert_eq!(told("KB of the GPU", &|round| (330 + round * 2) << 10), 1);
    assert_eq!(told("KB in heaps", &|round| (30 << 10) + round * 600), 1);
    assert_eq!(told("KB in heaps", &|round| (30 << 10) + (round > 0) as usize * 4000), 0);
    assert_eq!(growing(&held(&|_| 1, "handles", CYCLE * JUDGED - 1), CYCLE).len(), 1, "too few to tell weren't said to be");
}

/// What goes on growing over the rounds of a day, with `leak` after each
fn day(leak: &mut dyn FnMut()) -> Vec<String> {
    super::close();
    let (files, edits) = files();
    let mut stage = opened(&files, &edits);
    let (began, ran_out) = (Instant::now(), RAN_OUT.load(Ordering::Relaxed));
    let mut rounds = Vec::new();
    // With LIGMA_VISUAL_WHO=1, who holds more of the heaps at the end than
    // once the first rounds have settled
    let (mut counting, mut settled) = (false, None);
    while rounds.len() < CYCLE * JUDGED || began.elapsed() < lasts(240) {
        let number = rounds.len();
        rounds.push(round(&mut stage, &files, &edits, number));
        leak();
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
    growing(&rounds, CYCLE)
}

/// The renderer turned off and on, as from the settings
#[test]
#[ignore = "takes minutes"]
fn off_and_on() {
    super::close();
    let (files, edits) = files();
    let began = Instant::now();
    let mut rounds = Vec::new();
    while rounds.len() < files.len() * JUDGED || began.elapsed() < lasts(240) / 3 {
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

/// Scenes changed at random, those with images and effects among them
const CHURNED: [&str; 10] = ["patterns", "photos", "shaders", "glass_layers", "images", "blurs", "writing", "masks", "emoji", "layouts"];
/// How the scene it's left on is seen each time what's held is noted
const HOME: (f64, f64, f64) = (0.0, 0.0, 1.0);

/// A tab open as things are done at random, and its page as it is by now
struct Tab {
    name: String,
    page: Edited,
    look: Look,
    /// The last frame's header, once it's left
    last: Value,
}

/// Tabs opened, changed and closed at random in one window
struct Churn {
    stage: Stage,
    fixtures: Vec<Arc<Fixture>>,
    /// Each scene's page, and the images in it
    pages: Vec<(Page, Vec<Vec<u8>>)>,
    /// The one shown last. As many as the app parks and the one shown, or
    /// what's sent of one let go of isn't taken in
    tabs: Vec<Tab>,
    random: Random,
    size: (u32, u32),
    opened: usize,
    done: IdMap<usize, usize>,
}

impl Churn {
    fn open(seed: u64) -> Churn {
        let fixtures: Vec<Arc<Fixture>> = CHURNED.iter().map(|name| Fixture::open(&data().join(format!("scenes/{name}.zip")))).collect();
        let bytes = |hash: &String| (0..hash.len() / 2).filter_map(|at| u8::from_str_radix(hash.get(at * 2..at * 2 + 2)?, 16).ok()).collect::<Vec<u8>>();
        let pages = fixtures.iter().map(|fixture| (Page::read(&fixture.frames[0]), fixture.hashes().map(bytes).filter(|hash| hash.len() == 20).collect())).collect();
        let stage = Stage::open(&fixtures[0].with(&fixtures[1..]), true, None);
        Churn { stage, fixtures, pages, tabs: Vec::new(), random: Random::seeded(seed), size: SIZES[0], opened: 0, done: IdMap::default() }
    }

    /// Scene `scene` in a tab of its own, the one shown longest ago closed
    /// for it. Each a file of its own, as those opened all day are
    fn tab(&mut self, scene: usize) {
        while self.tabs.len() > super::super::super::run::PARKED {
            let closed = self.tabs.remove(0);
            self.stage.closed(&closed.name);
        }
        self.leave();
        let name = format!("{} {}", CHURNED[scene], self.opened + 1);
        self.stage.tab(&name);
        self.show(name, scene);
    }

    /// Scene `scene` in tab `name`, the one shown
    fn show(&mut self, name: String, scene: usize) {
        self.opened += 1;
        let look = Look::new(HOME.0, HOME.1, HOME.2, self.size);
        let (mut page, images) = self.pages[scene].clone();
        page.another(&images, self.opened as u32);
        self.stage.send(&page.whole(), |header| look.put(header));
        self.tabs.push(Tab { name, page: Edited::new(page), look, last: Value::Null });
    }

    fn leave(&mut self) {
        if let Some(tab) = self.tabs.last_mut() {
            tab.last = self.stage.here().1;
        }
    }

    /// The tab shown before is again, `size` big
    fn switch(&mut self, size: (u32, u32)) {
        self.leave();
        let mut tab = self.tabs.remove(self.tabs.len().saturating_sub(2));
        tab.look.size = size;
        self.stage.back(tab.name.clone(), tab.last.clone());
        self.stage.look(tab.look);
        self.tabs.push(tab);
    }

    fn look(&mut self, change: impl Fn(Look) -> Look) {
        let tab = self.tabs.last_mut().unwrap();
        tab.look = change(tab.look);
        self.stage.look(tab.look);
        std::thread::sleep(STEP);
    }

    /// One of all there is to do
    fn act(&mut self) {
        let kind = self.random.below(24);
        *self.done.entry(kind).or_default() += 1;
        match kind {
            0..=8 => {
                for _ in 0..1 + self.random.below(8) {
                    let Tab { page, look, .. } = self.tabs.last_mut().unwrap();
                    let other = &self.pages[self.random.below(CHURNED.len())].0;
                    if let Some((_, sent)) = page.change(other, &mut self.random) {
                        self.stage.send(&sent, |header| look.put(header));
                        std::thread::sleep(STEP);
                    }
                }
            }
            9..=12 => {
                let (x, y) = (self.random.unit() as f64 * 40.0 - 20.0, self.random.unit() as f64 * 40.0 - 20.0);
                (0..24).for_each(|_| self.look(|look| look.moved(x, y)));
            }
            13..=15 => {
                let to = [0.1, 0.4, 1.0, 2.5, 8.0, 30.0][self.random.below(6)];
                let by = f64::powf(to / self.tabs.last().unwrap().look.scale, 1.0 / 16.0);
                (0..16).for_each(|_| self.look(|look| look.zoomed(look.scale * by)));
            }
            16 => {
                let scene = self.random.below(CHURNED.len());
                self.tab(scene);
            }
            // Another page of the same file
            17 => {
                let (scene, shown) = (self.random.below(CHURNED.len()), self.tabs.pop().unwrap());
                self.show(shown.name, scene);
            }
            18 => self.switch(self.size),
            // Dragged bigger or smaller by its edge
            19 => {
                let (from, to) = (self.size, SIZES[self.random.below(SIZES.len())]);
                for step in 1..=8 {
                    let along = |from: u32, to: u32| (from as i64 + (to as i64 - from as i64) * step / 8) as u32;
                    self.size = (along(from.0, to.0), along(from.1, to.1));
                    let size = self.size;
                    self.look(|look| Look { size, ..look });
                }
            }
            // Side by side with another, each worked in by turns
            20 => {
                for _ in 0..4 {
                    self.switch((self.size.0 / 2 - 4, self.size.1));
                    (0..6).for_each(|_| self.look(|look| look.moved(9.0, 5.0)));
                }
                let size = self.size;
                self.look(|look| Look { size, ..look });
            }
            21 => self.stage.rerun(),
            22 => match self.random.below(3) {
                0 => self.stage.forget(),
                1 => self.stage.lessen(),
                _ => self.stage.come([64.0, 700.0, 4000.0][self.random.below(3)]),
            },
            _ => self.stage.rest(Till::Shown),
        }
        assert_eq!(self.stage.refused(), 0, "what was sent of {} wasn't taken in", self.tabs.last().unwrap().name);
    }

    /// What's held once all's closed but the first scene, opened again and
    /// seen as each time, and left alone for a minute
    fn left(&mut self, rests: Duration) -> Held {
        self.size = SIZES[0];
        // As many tabs left as each time, of which the window shows the last
        // frames a while
        (0..3).for_each(|scene| {
            self.tab(scene);
            self.stage.still();
        });
        self.tab(0);
        self.stage.still();
        while self.tabs.len() > 1 {
            let closed = self.tabs.remove(0);
            self.stage.closed(&closed.name);
        }
        // Three, ten and thirty seconds on, each of which draws or lets go
        // of something
        for _ in 0..3 {
            self.stage.later(Duration::from_secs(60));
            self.stage.still();
        }
        std::thread::sleep(rests);
        held(&self.stage)
    }

    /// Turned off and on
    fn restarted(self) -> Churn {
        let Churn { stage, fixtures, .. } = self;
        drop(stage);
        let stage = Stage::open(&fixtures[0].with(&fixtures[1..]), true, None);
        Churn { stage, fixtures, tabs: Vec::new(), ..self }
    }
}

/// What's held after each of at least `rounds` of `steps` things done at
/// random, for `lasts`, and what of it goes on growing: over as many again,
/// as what's started late beside other tests, a thread of the system's or its
/// heap, stays once and no more than that
fn churn(rounds: usize, steps: usize, lasts: Duration, rests: Duration) -> Vec<String> {
    super::close();
    let seed = std::env::var("LIGMA_VISUAL_SPEED").ok().and_then(|seed| seed.parse().ok()).unwrap_or(1);
    let mut churn = Churn::open(seed);
    let began = Instant::now();
    let (mut noted, mut settled, mut counting) = (Vec::new(), None, false);
    let mut least = rounds;
    let grown = loop {
        if noted.len() >= least && began.elapsed() >= lasts {
            let grown = growing(&noted, 1);
            if grown.is_empty() || least > rounds {
                break grown;
            }
            println!("gone on for as many again: {}", grown.join(", "));
            least = noted.len() * 2;
        }
        if noted.len() % 3 == 2 {
            churn = churn.restarted();
        }
        churn.tab(0);
        (0..steps).for_each(|_| churn.act());
        noted.push(churn.left(rests));
        if noted.len() == 1 {
            counting = heap::counts();
        } else if counting && settled.is_none() && noted.len() >= rounds / 2 && began.elapsed() > lasts / 3 {
            settled = Some((noted.len(), heap::now()));
        }
        if gpu_census::on() && noted.len() % 3 == 0 {
            println!("after {}:\n{}", noted.len(), gpu_census::report());
        }
    };
    println!("{} rounds in {:.0} s, done {:?}", noted.len(), began.elapsed().as_secs_f64(), churn.done);
    say(&noted);
    if let Some((number, settled)) = settled {
        println!("since round {number}:");
        heap::say_grown(&settled);
    }
    grown
}

/// The same page seen the same takes no more after all sorts done at random
/// than it did before, however long they've gone on
#[test]
fn comes_back_to_the_same() {
    let growing = churn(8, 12, Duration::ZERO, Duration::from_millis(1500));
    assert!(growing.is_empty(), "soak::comes_back_to_the_same: these go on growing:\n  {}", growing.join("\n  "));
}

/// For `LIGMA_VISUAL_SOAK` seconds, from seed `LIGMA_VISUAL_SPEED` on
#[test]
#[ignore = "takes minutes"]
fn at_random() {
    let growing = churn(9, 24, lasts(240), Duration::from_millis(2000));
    assert!(growing.is_empty(), "soak::at_random: these go on growing:\n  {}", growing.join("\n  "));
}
