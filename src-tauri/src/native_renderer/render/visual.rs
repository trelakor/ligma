//! What the renderer draws, checked for regressions: scenes and edits as
//! Figma sent them (scripts/visual/capture.py records them, into
//! tests/visual) go through the renderer as in the app, with no window, and
//! what it would show is compared with pictures approved before, with
//! Figma's own render, and with the same drawn another way, which has to
//! come out the same. `npm run test:renderer` runs them, see
//! docs/DEVELOPMENT.md. What's off is left in target/visual

mod bursts;
mod editing;
mod edits;
mod calls;
mod checks;
mod close;
mod cpu;
mod crowd;
mod dragging;
mod driver;
mod fallback;
mod figma;
mod gpu_times;
mod heap;
mod late;
mod loading;
mod lost;
mod memory;
mod moving;
mod opening;
mod others;
mod outlined;
mod overlays;
mod page;
mod picture;
mod pieces;
mod programs;
mod redrawn;
mod resized;
mod resting;
mod rounds;
mod scenes;
mod seams;
mod settings;
mod shuffled;
mod skia;
mod soak;
mod speed;
mod stage;
mod steady;
mod touring;
mod zooming;

pub use cpu::{LAYERS_LISTED, MEMORY_LOOKED};
pub use memory::{allocated, made};
pub(super) use stage::Rest;

use crate::native_renderer::fast::HashMap;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::super::shader_cache::MISSING;
use picture::{Allow, Picture};
use stage::{Fixture, Look, Stage};

fn data() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/visual")
}

/// The same thing drawn the same way, by a renderer that may have drawn
/// something else before, whose images and tiles are then elsewhere in its
/// atlas, which rounds the odd pixel otherwise
const SAME: Allow = Allow { most: 24, some: 200, line: 2 };

/// The same with layers turned in three dimensions, which Skia draws: a pixel
/// of a stroke's corner or of a glass's lit edge is smoothed or not by how
/// what's before it in the atlas rounds it
const TURNED: Allow = Allow { most: 90, ..SAME };

/// The same with images or shaders, which are made as big as they were first
/// asked for or a little bigger, whichever comes first
const RESAMPLED: Allow = Allow { most: 48, some: 4000, line: 12 };

/// The same thing drawn another way, as in tiles rather than at once, or
/// once the view's been elsewhere: Vello cuts curves into lines up to a
/// quarter of a pixel off, a little otherwise from elsewhere, so the odd edge
/// is off by as much
const NEAR: Allow = Allow { most: 90, some: 1000, line: 8 };

/// The same with images, sampled from a bigger copy where they were closer
/// up before, which lets what's fine in them through otherwise
const SAMPLED: Allow = Allow { most: 64, some: 40_000, line: 16 };

/// The same drawn by another GPU than the one it's approved from
const ANOTHER: Allow = Allow { most: 255, some: 30_000, line: 8 };

/// How the same scene drawn another way may differ
fn near(scene: &str) -> Allow {
    match scene {
        // Slower, more is drawn coarser first
        "images" | "interface" | "masks" | "transforms" | "photos" | "fading" | "pictures" | "stickers" | "formats" if software() => Allow { most: 128, ..SAMPLED },
        "images" | "interface" | "masks" | "transforms" | "pictures" | "stickers" | "formats" => SAMPLED,
        // Whose photos' fine lines are as fine as those of the images, over
        // what's not sampled
        "photos" | "fading" | "patterned" => Allow { most: NEAR.most, ..SAMPLED },
        // Far out, what's under its deep glass is fine enough to show which
        // copy of the photo it's of, and is the same where both are of one
        "glass_groups" => Allow { some: 4000, ..NEAR },
        // Skia draws nearly all of them, the same from wherever
        "panes" | "seen_through" | "frosted" => SAME,
        _ => NEAR,
    }
}

/// The renderer the last test used, for the next of the same recording, as
/// starting it takes longer than most tests. Each test starts on a tab of
/// its own, of which nothing's been drawn
struct Open {
    name: String,
    vello: bool,
    split: Option<u32>,
    fixture: Arc<Fixture>,
    stage: Stage,
    tabs: u32,
    /// What's been drawn from nothing
    fresh: HashMap<String, Picture>,
}

static OPEN: Mutex<Option<Open>> = Mutex::new(None);

impl Open {
    /// A tab nothing's been drawn of
    fn tab(&mut self) -> &mut Stage {
        self.tabs += 1;
        let name = format!("tab {}", self.tabs);
        self.stage.tab(&name)
    }

    /// The tab that's shown
    fn tab_shown(&mut self) -> &mut Stage {
        &mut self.stage
    }

    /// The whole scene of a recording, seen from `look`
    fn start(&mut self, look: Look) -> &mut Stage {
        let fixture = self.fixture.clone();
        let stage = self.tab();
        stage.send(&fixture.frames[0], |header| look.put(header));
        stage
    }

    /// The scene drawn from nothing, seen from `look`
    fn fresh(&mut self, look: Look) -> Picture {
        let key = format!("{look:?}");
        if let Some(drawn) = self.fresh.get(&key) {
            return drawn.clone();
        }
        self.stage.forget();
        let drawn = self.start(look).still();
        self.fresh.insert(key, drawn.clone());
        drawn
    }

    /// Draws what's seen from `look` as a slow computer does: tiles first, as
    /// it's long since the view came by then, or as soon as the whole view's
    /// been, with its photos there already and as they come, and those after
    /// all's drawn without them
    fn late(&mut self, look: Look) {
        for (late, forget) in [(1, false), (1, true), (2, true)] {
            if forget {
                // At another zoom, for nothing drawn at this one to be used
                self.start(look.zoomed(look.scale * 3.0)).still();
                self.stage.forget();
            }
            let _late = Set::to(&super::LATE_IN_TEST, late);
            self.start(look).still();
        }
        let _late = Set::to(&super::LATE_IN_TEST, 1);
        self.stage.forget();
        self.stage.images.hold(true);
        self.start(look).rest(stage::Till::Drawn);
        self.stage.images.hold(false);
        self.stage.still();
    }
}

fn close() {
    *OPEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

/// Runs `test` with the renderer and recording `name`, such as `scenes/text`
fn open<R>(name: &str, vello: bool, test: impl FnOnce(&mut Open) -> R) -> R {
    open_split(name, vello, None, test)
}

/// `open` where more nodes than `split` are drawn in pieces, as big files are
fn open_split<R>(name: &str, vello: bool, split: Option<u32>, test: impl FnOnce(&mut Open) -> R) -> R {
    let mut slot = OPEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // Not put back by a test that fails, so the next starts over
    let had = slot.take().filter(|had| had.name == name && had.vello == vello && had.split == split);
    let mut had = had.unwrap_or_else(|| {
        let fixture = Fixture::open(&data().join(format!("{name}.zip")));
        Open { name: name.to_string(), vello, split, stage: Stage::open(&fixture, vello, split), fixture, tabs: 0, fresh: HashMap::default() }
    });
    let out = test(&mut had);
    let missing = std::mem::take(&mut *had.stage.images.missing.lock().unwrap());
    // A recording of a file of your own may be without some
    assert!(missing.is_empty() || std::path::Path::new(name).is_absolute(), "images asked for that aren't there: {missing:?}");
    *slot = Some(had);
    out
}

/// Something of the renderer's that tests change
trait Setting: 'static {
    type Is: Copy;
    fn put(&self, to: Self::Is) -> Self::Is;
}

macro_rules! settings {
    ($($kind:ident: $is:ty),*) => {
        $(impl Setting for std::sync::atomic::$kind {
            type Is = $is;
            fn put(&self, to: $is) -> $is {
                self.swap(to, Ordering::SeqCst)
            }
        })*
    };
}

settings!(AtomicBool: bool, AtomicI32: i32, AtomicU32: u32, AtomicU64: u64, AtomicUsize: usize);

/// A setting changed till this goes, however the test ends: left as it was by
/// one that failed, it failed those after it too
struct Set<S: Setting>(&'static S, S::Is);

impl<S: Setting> Set<S> {
    fn to(setting: &'static S, to: S::Is) -> Set<S> {
        Set(setting, setting.put(to))
    }
}

impl<S: Setting> Drop for Set<S> {
    fn drop(&mut self) {
        self.0.put(self.1);
    }
}

/// Fails with the pictures left to look at where `shown` isn't as `expected`
fn check(test: &str, shown: &Picture, what: &str, expected: &Picture, allow: &Allow) {
    if (shown.width, shown.height) != (expected.width, expected.height) {
        fail(test, &[("shown", shown), (what, expected)], &format!("{}x{}, and {what} is {}x{}", shown.width, shown.height, expected.width, expected.height));
    }
    let outdated = std::mem::take(&mut *super::OUTDATED.lock().unwrap()).join("\n  ");
    assert!(outdated.is_empty(), "{test}: {outdated}");
    let apart = shown.apart(expected, picture::LINE.min(allow.most));
    println!("{test} against {what}: {apart}");
    if !apart.within(allow) {
        fail(test, &[("shown", shown), (what, expected), ("differences", &shown.differences(expected))], &format!("{apart}, against {what}"));
    }
}

/// What `draws` gives, which fails where it asks Skia for programs that don't
/// come with the app, compiled already. Not with a GPU, as one of another make
/// may have other text for each. One picture at a time there, as `programs`
/// has them, not by how fast they're drawn
fn all_packed<T>(draws: impl FnOnce() -> T) -> T {
    MISSING.lock().unwrap().clear();
    let one = Set::to(&super::AT_ONCE, software() as usize);
    let drawn = draws();
    drop(one);
    let missing = std::mem::take(&mut *MISSING.lock().unwrap());
    if software() {
        assert!(missing.is_empty(), "{} of Skia's programs don't come with the app, which `npm run programs -- --add` now has them do: {missing:?}", missing.len());
    }
    drawn
}

fn fail(test: &str, pictures: &[(&str, &Picture)], why: &str) -> ! {
    let trouble = TROUBLE.lock().unwrap().join("\n  ");
    let why = if trouble.is_empty() { why.to_string() } else { format!("{why}\n  The renderer said:\n  {trouble}") };
    let why = format!("{why}\n  Shown last was:\n  {}", MADE_OF.lock().unwrap().join("\n  "));
    panic!("{test}: {why}\n  see {}", left(test, pictures, &why).display());
}

/// What the renderer said went wrong in this test's process, the last of it
static TROUBLE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What the picture had last was made of
static MADE_OF: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub(super) fn made_of(pieces: impl Iterator<Item = String>) {
    let mut lines: Vec<String> = pieces.collect();
    lines.sort();
    lines.dedup();
    *MADE_OF.lock().unwrap() = lines;
}

/// Whether Vello's to draw the recording open, for it to be said each time
/// Skia does
static BY_VELLO: AtomicBool = AtomicBool::new(true);

/// How many renders ran out of room, each drawn again
static RAN_OUT: AtomicU64 = AtomicU64::new(0);

/// What the renderer said of each draw it timed, once asked to keep it
static LINES: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// While what the renderer takes of the processor is measured, all that only
/// tests have it do, its trace and frames read back, is left out
static BARE: AtomicBool = AtomicBool::new(false);

pub fn bare() -> bool {
    BARE.load(Ordering::Relaxed)
}

/// Whether what's kept of the page's units is checked after each edit
/// against all of them made again, which takes longer than the edit on a big
/// page: not in the ignored tests, which say how long things take
pub fn units_checked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    !bare() && *ON.get_or_init(|| !std::env::args().any(|arg| arg == "--ignored" || arg == "--include-ignored"))
}

/// Each line of the renderer's trace, traced or not, as it's otherwise only
/// the log that says why Skia draws what Vello should
pub(super) fn heard(line: String) -> impl FnOnce() -> String {
    RAN_OUT.fetch_add(line.contains("ran out of room") as u64, Ordering::Relaxed);
    if let Some(lines) = LINES.lock().unwrap().as_mut().filter(|_| line.contains("each=[")) {
        lines.push(line.clone());
    }
    if ["can't", "didn't start", "error", "stopped", "ran out", "lost"].iter().any(|trouble| line.contains(trouble)) || line.contains("Skia drew") && BY_VELLO.load(Ordering::Relaxed) {
        let mut heard = TROUBLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if heard.len() >= 12 {
            heard.remove(0);
        }
        heard.push(line.trim().chars().take(400).collect());
    }
    move || line
}

/// Leaves `pictures` to look at
fn left(test: &str, pictures: &[(&str, &Picture)], why: &str) -> PathBuf {
    let dir = test.split("::").fold(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("visual"), |dir, part| dir.join(part));
    let _ = std::fs::remove_dir_all(&dir);
    for (index, (name, picture)) in pictures.iter().enumerate() {
        picture.write(&dir.join(format!("{index} {name}.png")));
    }
    let _ = std::fs::write(dir.join("why.txt"), why);
    dir
}

/// Whether the processor draws, as where there's no GPU, see test-renderer.mjs
fn software() -> bool {
    std::env::var_os("LIGMA_VISUAL_SOFTWARE").is_some()
}

/// How long to wait at most for what comes within `seconds` with a GPU: where
/// the processor draws, other tests keep it busy too
fn within(seconds: u64) -> std::time::Duration {
    std::time::Duration::from_secs(if software() { seconds * 10 } else { seconds })
}

fn accepting() -> bool {
    std::env::var_os("LIGMA_VISUAL_ACCEPT").is_some()
}

/// The GPU that draws, as a number, 0 till one has
static GPU: AtomicU64 = AtomicU64::new(0);

/// Checks `shown` against the picture approved before, or makes it that
/// while accepting
fn approved(test: &str, name: &str, shown: &Picture) {
    let by = GPU.load(Ordering::Relaxed);
    let path = data().join("approved").join(format!("{name}.png"));
    let Some(before) = Picture::read(&path) else {
        if accepting() {
            return shown.write_by(&path, by);
        }
        fail(test, &[("shown", shown)], &format!("no picture of {name} is approved yet, look at it and run npm run test:renderer -- --accept"));
    };
    // Each GPU rounds and takes sines a little otherwise
    let allow = match () {
        _ if Picture::drawn_by(&path) != Some(by) => ANOTHER,
        _ if ["images-", "interface-", "shaders-", "settings/screen"].iter().any(|scene| name.starts_with(scene)) => RESAMPLED,
        _ if name.starts_with("turned_things-") => TURNED,
        _ => SAME,
    };
    let same = (shown.width, shown.height) == (before.width, before.height) && shown.apart(&before, picture::LINE.min(allow.most)).within(&allow);
    if accepting() && !same {
        shown.write_by(&path, by);
        left(test, &[("now", shown), ("before", &before)], "accepted");
        return;
    }
    check(test, shown, "approved", &before, &allow);
}

/// How far from something else each view may be: no further than it's been
fn no_further(test: &str, kind: &str, name: &str, shown: &Picture, what: &str, other: &Picture) {
    const BY: u8 = 24;
    let apart = shown.apart(other, BY);
    println!("{test} against {what}: {apart}");
    let path = data().join(format!("{kind}.json"));
    // The tests of other scenes may be accepting too
    let target = data().join("../../target/visual");
    std::fs::create_dir_all(&target).unwrap();
    let lock = std::fs::File::create(target.join(format!("{kind}.lock"))).unwrap();
    lock.lock().unwrap();
    let mut limits: BTreeMap<String, (usize, f64)> = std::fs::read(&path).ok().map(|bytes| serde_json::from_slice(&bytes).unwrap()).unwrap_or_default();
    let limit = limits.get(name).copied();
    // A little room, and more for another GPU than the one it's been on
    let room = match Picture::drawn_by(&data().join(format!("approved/{name}.png"))) == Some(GPU.load(Ordering::Relaxed)) {
        true => (0.1, 12, 0.02),
        // Noise is hashed, and cut off where it passes a level, so of its many
        // specks the odd one is there or not by how a GPU rounds
        false if name.starts_with("noises-") => (0.25, 3000, 0.1),
        false => (0.25, 1500, 0.1),
    };
    let within = limit.is_some_and(|(pixels, mean)| apart.pixels <= pixels + (pixels as f64 * room.0) as usize + room.1 && apart.mean <= mean * (1.0 + room.0) + room.2);
    if accepting() && limit.is_none_or(|(pixels, _)| within && apart.pixels < pixels) {
        limits.insert(name.to_string(), (apart.pixels, (apart.mean * 1000.0).ceil() / 1000.0));
        std::fs::write(&path, serde_json::to_string(&limits).unwrap().replace("],", "],\n") + "\n").unwrap();
        return;
    }
    drop(lock);
    if !within {
        let why = match limit {
            Some((pixels, mean)) => format!("{apart}, against {what}, where it was {pixels} pixels and {mean} on average. If that's meant, take {name} out of tests/visual/{kind}.json and accept"),
            None => format!("{apart}, against {what}, with nothing to say how far it was before. Run npm run test:renderer -- --accept"),
        };
        fail(test, &[("shown", shown), (what, other), ("differences", &shown.differences(other))], &why);
    }
}

/// Every recorded scene's views, from views.json, which capture.py looks at
/// Figma's own render from too
fn views() -> HashMap<String, HashMap<String, Look>> {
    let views: HashMap<String, HashMap<String, (f64, f64, f64, u32, u32)>> = serde_json::from_slice(&std::fs::read(data().join("views.json")).unwrap()).unwrap();
    views.into_iter().map(|(scene, views)| (scene, views.into_iter().map(|(name, (x, y, scale, w, h))| (name, Look::new(x, y, scale, (w, h)))).collect())).collect()
}

fn view(scene: &str, view: &str) -> Look {
    views()[scene][view]
}

/// Recordings there are in `kind`, to check each has its tests
fn recorded(kind: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(data().join(kind)).unwrap().filter_map(|entry| Some(entry.ok()?.path().file_stem()?.to_str()?.to_string())).collect();
    names.sort();
    names
}
