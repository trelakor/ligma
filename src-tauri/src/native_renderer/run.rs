//! Runs the native renderer: its window, the threads that keep the scene and
//! viewport in step with the Figma tab, and the dev-only parity harness and
//! benchmark

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::Serialize;
use serde_json::{json, Value};
use skia_safe::Rect;
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, Webview, WebviewBuilder, WebviewUrl, WindowEvent};

use super::adjust::Adjust;
use super::draw::{Img, RENDER, RENDER_LIMIT};
use super::gpu_memory::GpuMemory;
use super::present::{Device, Hub, Output, Screen};
use super::render::{Gpu, Msg, Offscreen, Painter, Request, View};
use super::rest::{Nudge, Resting, LULL, TICKS};
use super::scene::{Batch, Begin, Changes, Scene};
use super::uploads::Uploads;
use super::{percentile, stats, OVERLAY, WINDOW};

const PAGE_JS: &str = include_str!("page.js");

/// Characters per `slice()`
const CHUNK: usize = 8 << 20;

/// Height of the overlay bar, in logical pixels
const BAR: f64 = 34.0;

/// What the threads share
struct Ctx {
    app: AppHandle,
    stop: Arc<AtomicBool>,
    messages: Sender<Msg>,
    /// The tab whose page is mirrored
    webview: Mutex<Option<Webview>>,
    /// Views seen while a benchmark runs
    recorded: Mutex<Option<Vec<View>>>,
    /// Highest GPU memory seen while a benchmark runs
    peak: Mutex<Option<super::gpu_memory::Sample>>,
    /// Asks the sync loop to read the whole page again
    resync: AtomicBool,
    /// The parity harness or benchmark is running
    busy: AtomicBool,
    /// Image fills' original bytes, kept to decode again at a bigger size
    /// when zooming in, without asking Figma again
    encoded: Mutex<Encoded>,
    /// The image a tab's cropping, by the tab's label and the image's key,
    /// once it's read for the overlay to show whole
    cropped: Mutex<Option<(String, String, skia_safe::Image)>>,
    /// Memory the mirrored tab writes its view to every frame, and the tab
    shared: Mutex<Option<(String, crate::webview2::Shared)>>,
    /// What the render and present threads share
    hub: Arc<Hub>,
    /// The tabs whose canvas Ligma draws in place of Figma's renderer, the
    /// one drawn and those it drew left hidden, and tabs opened before the
    /// renderer was on, since made ready for it
    replaced: Mutex<Vec<Webview>>,
    /// Tabs left hidden that hand over frames still, the latest last, whose
    /// scene the render thread keeps, so they're drawn again at once when
    /// they're back, rather than Figma sending its whole scene again
    parked: Mutex<Vec<String>>,
    /// Tabs closed since `sync` last looked
    closed: Mutex<Vec<String>>,
    hooked: Mutex<std::collections::HashSet<String>>,
    /// The tab handing over frames of Figma's render tree, and when it was
    /// asked to
    framing: Mutex<Option<(String, Instant)>>,
    /// The tab whose render tree couldn't be followed, left to Figma's
    /// renderer till its page loads again
    given_up: Mutex<Option<String>>,
    /// The tab that couldn't share memory, not asked again till it loads
    /// again
    unshared: Mutex<Option<String>>,
    /// The size in pixels the render thread was last told to draw at, which
    /// in place of Figma's canvas is the canvas's
    canvas: Mutex<(u32, u32)>,
    /// Frames of the render tree are drawn, rather than the plugin API's
    /// scene
    tree: AtomicBool,
    /// Images the render thread asks for
    requests: Arc<super::render::Requests>,
    /// What `sync`, `poll_view` and `sample_memory` rest on
    tabs: Nudge,
    views: Nudge,
    memory: Nudge,
}

impl Ctx {
    /// Another tab's to be drawn, or none
    fn tab_changed(&self) {
        frames().tell();
        self.views.tell();
    }

    /// Has the threads that rest see that it's stopped
    fn stopped(&self) {
        frames().tell();
        self.requests.stop();
        for nudge in [&self.tabs, &self.views, &self.memory] {
            nudge.tell();
        }
    }
}

/// What page.js read, handed over by the page as each job is done rather
/// than asked for again and again, which while Figma opens a file waits
/// behind it for hundreds of milliseconds a time. The page sends it to an
/// address on its own site that only this run of Ligma knows, which Ligma
/// answers itself (see `webview2::intercept`)
struct Pushed {
    secret: String,
    bodies: Mutex<Bodies>,
    arrived: Condvar,
    /// Tabs whose requests to that address Ligma answers
    tabs: Mutex<std::collections::HashSet<String>>,
}

fn pushed() -> &'static Pushed {
    static PUSHED: std::sync::OnceLock<Pushed> = std::sync::OnceLock::new();
    PUSHED.get_or_init(|| {
        use std::hash::{BuildHasher, Hasher};
        let mut secret = String::new();
        for _ in 0..2 {
            let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
            hasher.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
            secret.push_str(&format!("{:016x}", hasher.finish()));
        }
        Pushed { secret, bodies: Mutex::default(), arrived: Condvar::new(), tabs: Mutex::default() }
    })
}

#[derive(Default)]
struct Bodies {
    waiting: HashMap<String, (Instant, Vec<u8>)>,
    /// Those of which parts have come, with where each that has starts
    partly: HashMap<String, (Instant, Vec<u8>, Vec<usize>)>,
    /// Images Figma's encoding again as they're brought into the page, to
    /// be handed over once they are, and when it last started one
    encoding: (usize, Option<Instant>),
    /// Keys lately taken, as an image can come twice when Figma and the
    /// cache both answer
    taken: std::collections::VecDeque<String>,
}

impl Pushed {
    fn put(&self, key: &str, body: Vec<u8>) {
        self.tidy(Instant::now());
        let mut bodies = self.bodies.lock().unwrap();
        if key == "encoding" {
            bodies.encoding = (bodies.encoding.0 + 1, Some(Instant::now()));
            return;
        }
        if bodies.taken.iter().any(|taken| taken == key) {
            return;
        }
        if let Some(hash) = key.strip_prefix('i') {
            super::mark(|| format!("image {} handed over, {} KB", hash.get(..8).unwrap_or(hash), body.len() / 1000));
            bodies.encoding.0 = bodies.encoding.0.saturating_sub(1);
        }
        bodies.waiting.insert(key.to_string(), (Instant::now(), body));
        self.arrived.notify_all();
    }

    /// Part of a body, which `part` says where it is in `shared`, memory the
    /// page wrote it to: its slot there, where it starts in the body, how
    /// long it and the body are, and the body's key, see `share` in page.js.
    /// Put once all of it's come. False if it isn't there
    fn put_part(&self, part: &str, shared: &[u8]) -> bool {
        let mut fields = part.splitn(5, '-');
        let mut number = || fields.next()?.parse::<usize>().ok();
        let (Some(slot), Some(start), Some(len), Some(total)) = (number(), number(), number(), number()) else { return false };
        let Some(key) = fields.next() else { return false };
        let Some(from) = slot.checked_mul(SLOT_BYTES).and_then(|at| shared.get(at..at.checked_add(len)?)) else { return false };
        if len > SLOT_BYTES || !start.is_multiple_of(SLOT_BYTES) || start.checked_add(len) != Some(total.min(start.saturating_add(SLOT_BYTES))) || len == 0 || total > BODY_MOST {
            return false;
        }
        let whole = {
            let mut bodies = self.bodies.lock().unwrap();
            let (at, body, come) = bodies.partly.entry(key.to_string()).or_insert_with(|| (Instant::now(), vec![0; total], Vec::new()));
            // Let go of only once no more come for a while, as big ones can
            // take long beside others while the main thread's busy
            *at = Instant::now();
            let Some(to) = body.get_mut(start..start + len) else { return false };
            to.copy_from_slice(from);
            if !come.contains(&start) {
                come.push(start);
            }
            match come.len() == body.len().div_ceil(SLOT_BYTES) {
                true => bodies.partly.remove(key).map(|(_, body, _)| body),
                false => None,
            }
        };
        if let Some(body) = whole {
            self.put(key, body);
        }
        true
    }

    /// Lets go of what no one came for as of `now`: a page that went away, or
    /// images in view handed over before they were asked for that weren't
    /// after all, the last of which stayed for good while nothing followed
    fn tidy(&self, now: Instant) {
        let mut bodies = self.bodies.lock().unwrap();
        bodies.partly.retain(|_, (at, ..)| now.saturating_duration_since(*at) < Duration::from_secs(20));
        bodies.waiting.retain(|key, (at, _)| now.saturating_duration_since(*at) < Duration::from_secs(if key.starts_with('i') { 20 } else { 120 }));
    }

    /// Whether Figma's encoding an image brought into the page, so one new
    /// to Ligma may be on its way
    fn encoding(&self) -> bool {
        let bodies = self.bodies.lock().unwrap();
        bodies.encoding.0 > 0 && bodies.encoding.1.is_some_and(|at| at.elapsed() < ENCODING)
    }

    /// The body for `key`, waiting for it until `until`
    fn wait(&self, key: &str, until: Instant) -> Option<Vec<u8>> {
        let mut bodies = self.bodies.lock().unwrap();
        loop {
            if let Some((_, body)) = bodies.waiting.remove(key) {
                if bodies.taken.len() >= 256 {
                    bodies.taken.pop_front();
                }
                bodies.taken.push_back(key.to_string());
                return Some(body);
            }
            let left = until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero())?;
            bodies = self.arrived.wait_timeout(bodies, left).unwrap().0;
        }
    }
}

/// Memory a tab's page hands images over in, in slots of `SLOT_BYTES`, the
/// same as in page.js. Several, as Ligma's told of each through the browser,
/// which takes a few milliseconds
const IMAGE_BYTES: usize = 4 * SLOT_BYTES;
const SLOT_BYTES: usize = 512 << 10;
/// Longer than any image Figma takes
const BODY_MOST: usize = 1 << 30;

/// Has tab `webview` hand over what page.js reads as it's done, from now
/// on and after it loads again. False if it can't
fn start_pushing(webview: &Webview) -> bool {
    let label = webview.label().to_string();
    if !pushed().tabs.lock().unwrap().contains(&label) {
        let Ok(url) = webview.url() else {
            return false;
        };
        let Some(host) = url.host_str() else {
            return false;
        };
        let prefix = format!("{}://{host}/__ligma_native/{}/", url.scheme(), pushed().secret);
        let (send, receive) = mpsc::channel();
        let (tab, added_tab) = (label.clone(), label.clone());
        crate::webview2::intercept(
            webview,
            prefix,
            move |key, body| {
                if let Some(family) = key.strip_prefix("font-") {
                    // Figma's interface font, for the overlay
                    if let Err(error) = super::overlay::add_font(family, &body) {
                        log::warn!("native renderer: Figma's font {family} couldn't be read: {error}");
                    }
                } else if key == "schema" {
                    use_schema(&body);
                } else if key == "sample" {
                    frames().sample(&tab, body);
                } else if key == "wake" {
                    wake_reader(&tab);
                } else if key == "failed" {
                    log::warn!("native renderer: {tab} can't hand over frames: {}", String::from_utf8_lossy(&body[..body.len().min(200)]));
                    frames().failed.lock().unwrap().push(tab.clone());
                    frames().tell();
                } else if key == "octaves" {
                    frames().seeded.lock().unwrap().push(body);
                    frames().tell();
                } else if key.starts_with('f') {
                    static ONCE: std::sync::Once = std::sync::Once::new();
                    ONCE.call_once(|| super::render::trace(|| "frames come over HTTP, not shared memory".into()));
                    frames().put(&tab, body);
                    let_go_if_off();
                } else if let Some((number, part)) = key.strip_prefix("part-").and_then(|part| part.split_once('-')) {
                    // Only what's written to the memory as it was last shared
                    let shared = number.parse().ok().and_then(|number| crate::webview2::shared_with(&tab, IMAGE_BYTES, number));
                    let Some(shared) = shared else { return false };
                    // The page writes nothing more to the slot till this is
                    // answered, and this is the main thread, the only one
                    // that lets go of the memory
                    let put = pushed().put_part(part, unsafe { std::slice::from_raw_parts(shared.ptr, shared.len) });
                    let_go_if_off();
                    return put;
                } else {
                    pushed().put(key, body);
                    let_go_if_off();
                }
                true
            },
            move |added| {
                // Kept as it's set up, not as it's waited for, so one set up
                // after the wait gave up isn't set up again
                if added {
                    pushed().tabs.lock().unwrap().insert(added_tab);
                }
                let _ = send.send(added);
            },
        );
        if !receive.recv_timeout(Duration::from_secs(5)).unwrap_or(false) {
            return false;
        }
    }
    let path = serde_json::to_string(&format!("/__ligma_native/{}/", pushed().secret)).unwrap();
    eval_value(webview, &format!("window.__ligmaNative.pushTo({path})")).and_then(|value| value.as_bool()) == Some(true)
}

/// Frames of Figma's render tree, as tabs hand them over (see
/// page_hook.js), waiting to be put in order
#[derive(Default)]
struct Frames {
    waiting: Mutex<Vec<(String, Vec<u8>)>>,
    arrived: Condvar,
    /// The pixels a tab's eyedropper last asked for
    sample: Mutex<Option<(String, Vec<u8>)>>,
    /// Seeds of noise the renderer wants the tab to work out octaves for
    seeds: Mutex<Vec<i32>>,
    /// Octaves the tab worked out, by seed, as it sent them
    seeded: Mutex<Vec<Vec<u8>>>,
    /// Tabs whose page gave up on handing them over, as Figma sent what's not
    /// as expected (see `giveUp` in page_hook.js): Figma's renderer draws them
    failed: Mutex<Vec<String>>,
    /// There's something else for the thread that takes them
    told: AtomicBool,
}

/// Has the tab drawn work out the octaves of noise and grain of `seeds`, as
/// its GPU hashes them, see `seeds` in page_hook.js
pub(super) fn want_seeds(seeds: &[i32]) {
    frames().seeds.lock().unwrap().extend_from_slice(seeds);
    frames().tell();
}

/// A frame couldn't be applied, so the whole scene's to be asked for
pub(super) fn frame_failed() {
    frames().tell();
}

fn frames() -> &'static Frames {
    static FRAMES: std::sync::OnceLock<Frames> = std::sync::OnceLock::new();
    FRAMES.get_or_init(Frames::default)
}

impl Frames {
    fn put(&self, tab: &str, body: Vec<u8>) {
        let mut waiting = self.waiting.lock().unwrap();
        // Nothing takes them while the renderer is off
        if waiting.len() > 4096 {
            waiting.clear();
        }
        waiting.push((tab.to_string(), body));
        self.arrived.notify_all();
        drop(waiting);
        super::render::stir();
        TICKS.lock().unwrap().frame_came();
    }

    /// Has what waits for frames look at what else there is
    fn tell(&self) {
        let _waiting = self.waiting.lock().unwrap();
        self.told.store(true, Ordering::Relaxed);
        self.arrived.notify_all();
    }

    fn sample(&self, tab: &str, body: Vec<u8>) {
        // Locked so it's not missed between a look and a wait for it
        let _waiting = self.waiting.lock().unwrap();
        *self.sample.lock().unwrap() = Some((tab.to_string(), body));
        self.arrived.notify_all();
    }

    fn take(&self, timeout: Duration) -> Vec<(String, Vec<u8>)> {
        let waiting = self.waiting.lock().unwrap();
        let (mut waiting, _) = self.arrived.wait_timeout_while(waiting, timeout, |waiting| waiting.is_empty() && !self.told.load(Ordering::Relaxed) && self.sample.lock().unwrap().is_none()).unwrap();
        self.told.store(false, Ordering::Relaxed);
        std::mem::take(&mut *waiting)
    }
}

/// The render tree's schema changed since frames were read with the one
/// before, so the scene starts again from a whole one read with it
static RESCHEMA: AtomicBool = AtomicBool::new(false);

/// `bytes`, the render tree's schema in the Figma build a tab runs (see
/// `sendSchema` in page_hook.js)
fn use_schema(bytes: &[u8]) {
    if super::rt::Schema::use_live(bytes) == Some(true) {
        super::mark(|| format!("reading Figma's render tree with its own schema, {} bytes", bytes.len()));
        RESCHEMA.store(true, Ordering::Relaxed);
        frames().tell();
    }
}

/// Times Figma's whole scene is asked for as a frame couldn't be read or
/// applied, each within `CALM` of the one before, before Figma's renderer is
/// left to draw the tab. Over `FAILING` at least, as the schema of the Figma
/// build running may be yet to come
const TREE_FAILURES: u32 = 4;
const CALM: Duration = Duration::from_secs(30);
const FAILING: Duration = Duration::from_secs(10);

/// How often in a row the scene had to be asked for again
#[derive(Default)]
struct Resyncs {
    failed: bool,
    times: u32,
    /// When the first and the last of them were
    over: Option<(Instant, Instant)>,
}

impl Resyncs {
    /// The whole scene's about to be asked for, `now`. True if Figma's
    /// renderer is to draw the tab instead, as what came since the times
    /// before couldn't be read or applied either
    fn given_up(&mut self, now: Instant) -> bool {
        if !std::mem::take(&mut self.failed) {
            return false;
        }
        let since = match self.over {
            Some((first, last)) if now.duration_since(last) <= CALM => first,
            _ => {
                self.times = 0;
                now
            }
        };
        self.times += 1;
        self.over = Some((since, now));
        self.times > TREE_FAILURES && now.duration_since(since) >= FAILING
    }
}

/// Passes the current tab's frames to the render thread in the order Figma
/// sent them, starting from a whole scene. A frame missing, or one the render
/// thread can't apply, has Figma send the whole scene again
fn take_frames(ctx: Arc<Ctx>) {
    ahead();
    use super::tree::Frame;
    if let Some(replay) = super::replay::Replay::load() {
        return replay_frames(ctx, replay);
    }
    let mut record = super::replay::Recorder::open();
    // Of each tab handing over frames: the one drawn and those parked, whose
    // frames wait till it's drawn again
    #[derive(Default)]
    struct Tab {
        session: Option<String>,
        pending: std::collections::BTreeMap<u64, Frame>,
        // The frame to pass on next, once there's a whole scene to start from
        next: Option<u64>,
        gap: Option<Instant>,
        /// When it was drawn again, in ms since 1970: frames sent before,
        /// waiting while it was parked, aren't timed
        since: f64,
        /// The latest frame whose view's been shown while one before it was
        /// missing (see `show_ahead`)
        ahead: u64,
        /// Its own, as each tab's frames refer back to the ones before
        overlay: Option<super::overlay::Decoder>,
    }
    let new = || Tab { overlay: super::overlay::Decoder::new(), ..Default::default() };
    let give_up = |why: &str| {
        log::warn!("native renderer: {why}, so Figma's renderer draws the tab");
        set_status(why);
        let framing = ctx.framing.lock().unwrap().as_ref().map(|(tab, _)| tab.clone());
        *ctx.given_up.lock().unwrap() = framing;
        stop_framing(&ctx, Stop::GivenUp);
    };
    let mut tabs: HashMap<String, Tab> = HashMap::new();
    let mut drawn: Option<String> = None;
    let mut asked: Option<Instant> = None;
    let mut resyncs = Resyncs::default();
    // Said before the renderer was off, of pages that have loaded again since
    frames().failed.lock().unwrap().clear();
    // Whether something's waited for that isn't told of
    let mut waits = true;
    while !ctx.stop.load(Ordering::Relaxed) {
        let came = frames().take(if waits { Duration::from_millis(100) } else { LULL });
        if came.is_empty() {
            TICKS.lock().unwrap().look();
        }
        waits = false;
        let tab = ctx.framing.lock().unwrap().as_ref().map(|(tab, _)| tab.clone());
        let parked = ctx.parked.lock().unwrap().clone();
        tabs.retain(|label, _| Some(label) == tab.as_ref() || parked.contains(label));
        for (from, body) in came {
            if Some(&from) != tab.as_ref() && !parked.contains(&from) {
                continue;
            }
            if let Some(record) = record.as_mut().filter(|_| Some(&from) == tab.as_ref()) {
                record.write(&body);
            }
            let mut frame = match Frame::parse(body) {
                Ok(frame) => frame,
                Err(error) => {
                    log::warn!("native renderer: a frame couldn't be read: {error}");
                    resyncs.failed |= Some(&from) == tab.as_ref();
                    continue;
                }
            };
            let state = tabs.entry(from.clone()).or_insert_with(new);
            frame.tab = from;
            if state.session.as_deref() != Some(frame.header.session.as_str()) {
                // The tab loaded again
                state.session = Some(frame.header.session.clone());
                state.pending.clear();
                state.next = None;
                state.ahead = 0;
                state.overlay = super::overlay::Decoder::new();
            }
            state.pending.insert(frame.header.seq, frame);
            // Too many waiting while parked: it starts from a whole scene
            if state.pending.len() > 256 {
                state.pending.clear();
                state.next = None;
            }
        }
        if let Some(record) = record.as_mut() {
            record.flush();
        }
        let failed = std::mem::take(&mut *frames().failed.lock().unwrap());
        for label in failed.iter().filter(|label| parked.contains(label)) {
            release_tab(&ctx, label, false);
        }
        let failed = tab.as_ref().is_some_and(|tab| failed.contains(tab));
        if failed {
            give_up("What Figma sends isn't as expected");
        }
        let Some(tab) = tab.filter(|_| !failed) else {
            drawn = None;
            continue;
        };
        let state = tabs.entry(tab.clone()).or_insert_with(new);
        if drawn.as_ref() != Some(&tab) {
            state.since = super::render::since_epoch_ms();
            drawn = Some(tab);
        }
        if ctx.hub.tree_failures.swap(0, Ordering::Relaxed) > 0 {
            state.next = None;
            resyncs.failed = true;
        }
        if RESCHEMA.swap(false, Ordering::Relaxed) {
            state.next = None;
            asked = None;
            resyncs = Resyncs::default();
        }
        if state.next.is_none() {
            // Starts from the first whole scene
            match state.pending.iter().find(|(_, frame)| frame.header.mode == 0).map(|(&seq, _)| seq) {
                Some(seq) => {
                    state.pending.retain(|&at, _| at >= seq);
                    state.next = Some(seq);
                    state.gap = None;
                }
                None => {
                    state.pending.clear();
                    if asked.is_none_or(|at| at.elapsed() > Duration::from_millis(1000)) {
                        asked = Some(Instant::now());
                        if resyncs.given_up(Instant::now()) {
                            // Not as expected, so Figma's renderer keeps
                            // drawing the tab
                            give_up("Figma's render tree couldn't be followed");
                            resyncs = Resyncs::default();
                        } else if let Some(webview) = current(&ctx) {
                            let _ = webview.eval("window.__ligmaHook?.resync(); dispatchEvent(new Event('resize'))");
                        }
                    }
                }
            }
        }
        let sample = frames().sample.lock().unwrap().take().filter(|(from, _)| Some(from) == drawn.as_ref());
        if let Some((_, body)) = sample {
            answer_sample(&ctx, &body);
        }
        let seeds = std::mem::take(&mut *frames().seeds.lock().unwrap());
        if let Some(webview) = current(&ctx).filter(|_| !seeds.is_empty()) {
            let _ = webview.eval(format!("window.__ligmaHook?.seeds?.({})", serde_json::to_string(&seeds).unwrap_or_default()));
        }
        for body in std::mem::take(&mut *frames().seeded.lock().unwrap()) {
            match serde_json::from_slice::<HashMap<i32, Vec<f32>>>(&body) {
                Ok(seeded) => {
                    let _ = ctx.messages.send(Msg::Seeded(seeded));
                }
                Err(error) => log::warn!("native renderer: noise octaves couldn't be read: {error}"),
            }
        }
        // An image the overlay was waiting for, to show as it's cropped
        let came = ctx.cropped.lock().unwrap().take().filter(|(from, ..)| Some(from) == drawn.as_ref());
        if let Some((overlay, (_, key, image))) = state.overlay.as_mut().zip(came) {
            if let Some(again) = overlay.arrived(&key, image) {
                ctx.hub.redrawn(Some(again));
            }
        }
        while let Some(seq) = state.next {
            let Some(frame) = state.pending.remove(&seq) else { break };
            state.next = Some(seq + 1);
            state.gap = None;
            let shown = seq <= state.ahead;
            pass_on(&ctx, &mut state.overlay, frame, state.since, shown);
        }
        waits = state.next.is_none() || !state.pending.is_empty();
        if let Some((key, width)) = state.overlay.as_mut().and_then(super::overlay::Decoder::wanted) {
            if let Some((tab, webview)) = drawn.clone().zip(current(&ctx)) {
                let ctx = ctx.clone();
                std::thread::spawn(move || match fetch_image(&ctx, &webview, None, &key, width as f64, || true) {
                    Ok((fetched, _)) => {
                        *ctx.cropped.lock().unwrap() = Some((tab, key, fetched.image));
                        // Taken now, frames or not
                        frames().tell();
                    }
                    Err(error) => log::warn!("native renderer: the image being cropped couldn't be read: {error}"),
                });
            }
        }
        if state.overlay.as_ref().is_some_and(super::overlay::Decoder::lost) {
            give_up("What Figma draws over the canvas couldn't be read");
            state.overlay = super::overlay::Decoder::new();
            state.next = None;
            waits = true;
            continue;
        }
        // One missing a while is lost, so Figma sends the whole scene again.
        // Meanwhile the view goes on moving with the frames after it, over
        // the scene as drawn, rather than standing still till then
        if let Some(next) = state.next.filter(|_| !state.pending.is_empty()) {
            let from = state.ahead.max(next) + 1;
            for (&seq, frame) in state.pending.range(from..) {
                show_ahead(&ctx, &mut state.overlay, frame);
                state.ahead = seq;
            }
            let since = *state.gap.get_or_insert_with(Instant::now);
            // A whole scene after it starts all over, so there's no waiting
            let whole = state.pending.values().any(|frame| frame.header.mode == 0);
            if whole || since.elapsed() > Duration::from_millis(500) {
                log::info!("native renderer: frame {} didn't come, asking for the whole scene", state.next.unwrap_or(0));
                state.next = None;
                waits = true;
            }
        }
    }
}

/// What the eyedropper asks for, see `sample` in page_hook.js: the pixels
/// around a point of the canvas, `scale` of them a unit
#[derive(serde::Deserialize)]
struct Sample {
    id: u64,
    x: f64,
    y: f64,
    scale: f64,
    size: u32,
}

/// Has the pixels `body` asks for drawn and handed to the tab
fn answer_sample(ctx: &Ctx, body: &[u8]) {
    let Some((sample, webview)) = serde_json::from_slice::<Sample>(body).ok().zip(current(ctx)) else { return };
    let Sample { id, x, y, scale, size } = sample;
    if !(scale > 0.0 && scale.is_finite() && (1..=256).contains(&size)) {
        return;
    }
    // The point is the corner of the pixel in the middle
    let before = (size / 2) as f64 / scale;
    let side = (size as f64 / scale) as f32;
    let bounds = skia_safe::Rect::from_xywh((x - before) as f32, (y - before) as f32, side, side);
    let reply = move |pixels: Option<Vec<u8>>| {
        let size = if pixels.is_some() { size } else { 0 };
        let _ = webview.eval(format!("window.__ligmaHook?.sampled({id}, {size}, {:?})", pixels.unwrap_or_default()));
    };
    let _ = ctx.messages.send(Msg::Sample { bounds, size, reply: Box::new(reply) });
}

/// Hands `frame`, the next in order, to the render and present threads,
/// the present thread unless it's `shown` already (see `show_ahead`).
/// Frames sent before `since`, in ms since 1970, aren't timed
fn pass_on(ctx: &Ctx, overlay: &mut Option<super::overlay::Decoder>, mut frame: super::tree::Frame, since: f64, shown: bool) {
    if !ctx.tree.swap(true, Ordering::Relaxed) {
        super::mark(|| "drawing Figma's render tree".into());
        set_status("Drawing");
        ctx.tabs.tell();
    }
    // Read even where it's shown already, as the next may refer back to it
    let drawn = overlay.as_mut().and_then(|overlay| overlay.decode(frame.ui(), frame.place(), frame.header.guides.as_deref()));
    if !shown {
        show(ctx, drawn, &frame, since);
    }
    frame.hold = ctx.requests.hold(&frame);
    let _ = ctx.messages.send(Msg::Frame(Box::new(frame)));
}

/// Shows frame `frame`'s view and what Figma draws over it, over the scene
/// as drawn so far, while a frame before it hasn't come: its scene waits
/// for that one, or for the whole scene again
fn show_ahead(ctx: &Ctx, overlay: &mut Option<super::overlay::Decoder>, frame: &super::tree::Frame) {
    if ctx.tree.load(Ordering::Relaxed) {
        let drawn = overlay.as_mut().and_then(|overlay| overlay.decode_ahead(frame.ui(), frame.place(), frame.header.guides.as_deref()));
        show(ctx, drawn, frame, f64::INFINITY);
    }
}

fn show(ctx: &Ctx, drawn: super::overlay::Overlay, frame: &super::tree::Frame, since: f64) {
    let view = frame.view();
    follow_canvas(ctx, &view);
    // Figma's part: from the input it answers, or from the start of the
    // page's frame it was made in. Input from long before isn't what it
    // answers, and one made outside a page's frame, as something loaded, has
    // no start to time it from
    let made = frame.header.page.as_ref().map(|page| {
        let since = |key: &str| page[key].as_f64().unwrap_or(0.0);
        let figma = if since("moves") > 0.0 && since("last") <= ANSWERS_MS {
            since("last")
        } else if since("frame") <= PAGE_FRAME_MS {
            since("frame")
        } else {
            0.0
        };
        super::present::Made { at: frame.header.at, figma: figma.max(0.0) as f32 }
    }).filter(|_| frame.header.at >= since);
    ctx.hub.frame_view(frame.header.seq, view, drawn, frame.edits(), made, frame.header.at);
    super::render::trace(|| format!("frame {} came {:.1}ms after Figma sent it ox={:.2} oy={:.2} sent={:.2} page={}", frame.header.seq, super::render::since_epoch_ms() - frame.header.at, frame.header.ox, frame.header.oy, frame.header.at, frame.header.page.as_ref().map_or_else(String::new, |page| page.to_string())));
}

/// Between rounds of a replay played more than once, after the whole scene
/// it starts from is handed over again
const REPLAY_SETTLE: Duration = Duration::from_millis(2000);

/// Plays recorded frames back in place of the tab's, which are let go of as
/// they come: those up to the whole scene the drag starts from at once, then
/// after `replay.wait` the rest one every `replay.every`, numbered on from
/// the first and sent as they're handed over. Each round after the first
/// starts from that whole scene again, which takes the tree back to where
/// the drag started, as Figma sending it again would
fn replay_frames(ctx: Arc<Ctx>, replay: super::replay::Replay) {
    let mut overlay = super::overlay::Decoder::new();
    let framing = || ctx.framing.lock().unwrap().as_ref().map(|(tab, _)| tab.clone());
    // Once the tab hands frames over
    let tab = loop {
        if ctx.stop.load(Ordering::Relaxed) {
            return;
        }
        let came = frames().take(Duration::from_millis(100));
        if let Some(tab) = framing().filter(|tab| came.iter().any(|(from, _)| from == tab)) {
            break tab;
        }
    };
    let idle = |until: Instant| {
        loop {
            drop(frames().take(Duration::ZERO));
            if ctx.stop.load(Ordering::Relaxed) {
                return false;
            }
            match until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) {
                Some(left) => sleep_fine(left.min(Duration::from_millis(50))),
                None => return true,
            }
        }
    };
    let since = super::render::since_epoch_ms();
    let mut seq = 0;
    let mut feed = |body: &Vec<u8>| {
        if framing().as_ref() != Some(&tab) {
            return false;
        }
        if let Ok(mut frame) = super::tree::Frame::parse(body.clone()) {
            seq += 1;
            frame.header.seq = seq;
            frame.header.at = super::render::since_epoch_ms();
            frame.tab.clone_from(&tab);
            pass_on(&ctx, &mut overlay, frame, since, false);
        }
        true
    };
    let said = format!("replay started: {} frames at once, {}ms later {} one every {}ms, {} times", replay.base.len(), replay.wait.as_millis(), replay.deltas.len(), replay.every.as_millis(), replay.loops);
    log::info!("native renderer: {said}");
    super::render::trace(|| said);
    let played = 'played: {
        if !replay.base.iter().all(&mut feed) || !idle(Instant::now() + replay.wait) {
            break 'played None;
        }
        let mut fed = 0;
        let mut took = Duration::ZERO;
        for round in 0..replay.loops {
            if round > 0 && (!replay.base.last().is_some_and(&mut feed) || !idle(Instant::now() + REPLAY_SETTLE)) {
                break 'played None;
            }
            let start = Instant::now();
            for (index, body) in replay.deltas.iter().enumerate() {
                if !idle(start + replay.every * index as u32) || !feed(body) {
                    break 'played None;
                }
                fed += 1;
            }
            took += start.elapsed();
        }
        Some((fed, took))
    };
    let said = match played {
        Some((fed, took)) => format!("replay done n={fed} in {:.1}ms", took.as_secs_f64() * 1000.0),
        None => "replay stopped, as the tab stopped handing frames over or the renderer stopped".into(),
    };
    log::info!("native renderer: {said}");
    super::render::trace(|| said);
    while !ctx.stop.load(Ordering::Relaxed) {
        drop(frames().take(Duration::from_millis(100)));
    }
}

/// Why a tab's to stop handing over frames
#[derive(Clone, Copy, PartialEq)]
enum Stop {
    /// Another's drawn, or none
    Left,
    /// Its frames can't be drawn
    GivenUp,
    /// It loaded again: its page is a new one that hands none over yet
    Loaded,
}

/// Stops the tab handing over frames, and draws the plugin API's scene
/// again. One left hidden is parked instead
fn stop_framing(ctx: &Ctx, why: Stop) {
    let framing = ctx.framing.lock().unwrap().take();
    if let Some((label, _)) = framing {
        let active = crate::tabs::active_file_in(&ctx.app, crate::tabs::MAIN).map(|file| file.webview.label().to_string());
        let hidden = why == Stop::Left && active.as_ref().is_some_and(|active| *active != label) && !shown(ctx, &label);
        let drawn = ctx.replaced.lock().unwrap().iter().any(|replaced| replaced.label() == label);
        if hidden && drawn && ctx.tree.load(Ordering::Relaxed) {
            let gone = {
                let mut parked = ctx.parked.lock().unwrap();
                parked.retain(|tab| *tab != label);
                super::mark(|| format!("{label} parked"));
                parked.push(label);
                // Not counting the tab shown now, drawn from where it was
                // parked as it's started again
                let others = parked.iter().filter(|tab| Some(*tab) != active.as_ref()).count();
                let oldest = parked.iter().position(|tab| Some(tab) != active.as_ref());
                if others > PARKED { oldest.map(|at| parked.remove(at)) } else { None }
            };
            if let Some(gone) = gone {
                release_tab(ctx, &gone, false);
            }
        } else {
            release_tab(ctx, &label, why == Stop::Loaded);
        }
    }
    ctx.tree.store(false, Ordering::Relaxed);
    ctx.tab_changed();
}

/// Tabs parked at most, see `Ctx::parked`. Each keeps its render tree in
/// memory, not video memory, and is shown again at once, where one let go
/// of rests (see `rest`) and is drawn again from the whole scene
pub(super) const PARKED: usize = 2;

/// Has tab `label` stop handing over frames: shown, it draws its canvas
/// again, hidden, it rests (see `rest`). One that's `loaded` again has
/// nothing to stop, and isn't told to: its new page would have Figma's
/// renderer load the whole file too, till Ligma asks for its frames
fn release_tab(ctx: &Ctx, label: &str, loaded: bool) {
    let _ = ctx.messages.send(Msg::Unpark(label.into()));
    ctx.parked.lock().unwrap().retain(|tab| tab != label);
    ctx.tab_changed();
    if let Some(webview) = ctx.app.get_webview(label).filter(|_| !loaded) {
        if shown(ctx, label) {
            super::mark(|| format!("{label} handed back to Figma's renderer"));
            let _ = webview.eval("window.__ligmaHook?.push(null)");
            let replaced: Vec<Webview> = ctx.replaced.lock().unwrap().extract_if(.., |replaced| replaced.label() == label).collect();
            replaced.iter().for_each(give_back);
        } else {
            ctx.replaced.lock().unwrap().retain(|replaced| replaced.label() != label);
            rest(&webview);
        }
    } else {
        ctx.replaced.lock().unwrap().retain(|replaced| replaced.label() != label);
    }
}

/// Tab `label` is closed for good, so nothing's kept of it: the render
/// thread kept what it drew last till another tab was drawn
fn let_go_of_tab(ctx: &Ctx, label: &str) {
    super::mark(|| format!("{label} closed"));
    let hidden = {
        let mut parked = ctx.parked.lock().unwrap();
        parked.retain(|tab| tab != label);
        !parked.is_empty()
    };
    let drawn = {
        let mut framing = ctx.framing.lock().unwrap();
        if framing.as_ref().is_some_and(|(tab, _)| tab == label) {
            *framing = None;
            ctx.tree.store(false, Ordering::Relaxed);
        }
        framing.is_some()
    };
    let _ = ctx.messages.send(Msg::Closed(label.into()));
    // No tab's left that they'd be decoded again for
    if !hidden && !drawn {
        ctx.encoded.lock().unwrap().clear();
    }
    ctx.replaced.lock().unwrap().retain(|replaced| replaced.label() != label);
    ctx.tab_changed();
}

/// Whether tab `label` is shown: the one drawn, the main window's, one of a
/// split, or the one shown in another window, which Ligma doesn't draw in
fn shown(ctx: &Ctx, label: &str) -> bool {
    crate::tabs::is_active_tab(&ctx.app, label) || crate::tabs::in_split(&ctx.app, label)
}

/// Of the tab handing over frames and those `parked`, whose canvases Figma's
/// renderer leaves to Ligma, those that are `shown` though it's `active` that
/// Ligma draws, or none, for Figma to draw again: moved to another window, or
/// in a split whose other half is focused. They'd show no canvas
fn left_showing(framing: Option<&str>, parked: &[String], active: Option<&str>, shown: impl Fn(&str) -> bool) -> Vec<String> {
    framing.into_iter().chain(parked.iter().map(String::as_str)).filter(|tab| Some(*tab) != active && shown(tab)).map(str::to_string).collect()
}

/// Has tab `webview`, left hidden, draw nothing till it's shown and drawn
/// again: Figma's renderer isn't handed it, which would load its whole
/// scene and images again, but let go of what it holds
fn rest(webview: &Webview) {
    super::mark(|| format!("{} rests, drawn by neither renderer while hidden", webview.label()));
    let _ = webview.eval("window.__ligmaHook?.rest()");
}

/// Figma's noise octaves, as the page has them, or null
const OCTAVES: &str = "window.__ligmaHook?.octaves ?? null";

/// Has tab `webview` hand over frames of Figma's render tree, if its page
/// was hooked as it loaded and Figma's threaded renderer runs in it. True
/// while it does
fn start_framing(ctx: &Ctx, webview: &Webview) -> bool {
    let label = webview.label().to_string();
    let framing = ctx.framing.lock().unwrap().as_ref().map(|(tab, _)| tab.clone());
    if framing.as_deref() == Some(label.as_str()) {
        return true;
    }
    // Parked, it hands over frames still, which carry on from its scene
    let was_parked = {
        let mut parked = ctx.parked.lock().unwrap();
        let was = parked.iter().any(|tab| *tab == label);
        parked.retain(|tab| *tab != label);
        was
    };
    if ctx.given_up.lock().unwrap().as_deref() == Some(label.as_str()) {
        return false;
    }
    if was_parked {
        super::mark(|| format!("{label} drawn again from where it was parked"));
        if framing.is_some() {
            stop_framing(ctx, Stop::Left);
        }
        *ctx.framing.lock().unwrap() = Some((label, Instant::now()));
        ctx.tree.store(true, Ordering::Relaxed);
        ctx.tab_changed();
        let _ = webview.eval("dispatchEvent(new Event('resize'))");
        return true;
    }
    let ready = eval_shown(ctx, webview, "window.__ligmaHook ? window.__ligmaHook.ready() : null");
    if ready != Some(Value::Bool(true)) {
        return false;
    }
    // A page loaded again has to be told again where to hand things over
    if !start_pushing(webview) {
        return false;
    }
    if framing.is_some() {
        stop_framing(ctx, Stop::Left);
    }
    let path = serde_json::to_string(&format!("/__ligma_native/{}/", pushed().secret)).unwrap();
    // With Figma's noise octaves, asked for here rather than as the first
    // frame comes, which waited on the page for as long as Figma kept it
    // busy, a second or more as a file opened
    let pushed = eval_value(webview, &format!("window.__ligmaHook.push({path}, {}) ? [{OCTAVES}] : null", super::render::tracing()));
    let Some(Value::Array(pushed)) = pushed else { return false };
    match pushed.into_iter().next().and_then(|octaves| serde_json::from_value::<Vec<f32>>(octaves).ok()) {
        Some(octaves) => {
            let _ = ctx.messages.send(Msg::Octaves(octaves));
        }
        // Worked out on the GPU as the page loads, so asked for again till
        // they're there
        None => {
            let (webview, messages) = (webview.clone(), ctx.messages.clone());
            std::thread::spawn(move || {
                for tries in 1..=20 {
                    sleep(250);
                    if let Some(octaves) = eval_value(&webview, OCTAVES).and_then(|octaves| serde_json::from_value::<Vec<f32>>(octaves).ok()) {
                        super::render::trace(|| format!("noise octaves asked for {tries} more times"));
                        let _ = messages.send(Msg::Octaves(octaves));
                        return;
                    }
                }
            });
        }
    }
    *ctx.framing.lock().unwrap() = Some((label, Instant::now()));
    ctx.tab_changed();
    // Figma draws when something changes, so it's asked to now
    let _ = webview.eval("dispatchEvent(new Event('resize'))");
    true
}

static CTX: Mutex<Option<Arc<Ctx>>> = Mutex::new(None);

/// Empties `slot` if what's in it is `own`, not another put there since, and
/// whether it was
fn take_own<T>(slot: &Mutex<Option<Arc<T>>>, own: &Arc<T>) -> bool {
    slot.lock().unwrap().take_if(|current| Arc::ptr_eq(current, own)).is_some()
}

/// Lets go of what tabs handed over that's not taken yet if the renderer's
/// off, images of megabytes and whole scenes, which nothing would till it's on
/// again. Called once it's off and after each that comes, so none slips by
fn let_go_if_off() {
    if CTX.lock().unwrap().is_some() {
        return;
    }
    frames().waiting.lock().unwrap().clear();
    let mut bodies = pushed().bodies.lock().unwrap();
    bodies.waiting.clear();
    bodies.partly.clear();
}

fn set_status(status: impl Into<String>) {
    stats().lock().unwrap().status = status.into();
}

/// For Show stats: input longer ago than this isn't what a frame of Figma's
/// answers, and a frame made this long after the page's frame started was
/// made outside it
const ANSWERS_MS: f64 = 250.0;
const PAGE_FRAME_MS: f64 = 50.0;

pub fn start(app: &AppHandle) {
    #[cfg(windows)]
    probe_input(app);
    let app = app.clone();
    std::thread::spawn(move || open_at_last(|| open(&app), sleep));
}

/// Opened again for half a minute if it couldn't be: while the GPU's driver is
/// updated there may be none, and Windows may be out of memory for a moment
fn open_at_last(mut open: impl FnMut() -> Result<(), String>, mut wait: impl FnMut(u64)) {
    for ms in [1000, 2000, 4000, 8000, 16000, 0] {
        let Err(error) = open() else { return };
        log::warn!("native renderer: {error}");
        set_status(format!("Couldn't start: {error}"));
        if ms > 0 {
            wait(ms);
        }
    }
}

pub fn stop(app: &AppHandle) {
    // Taken with the lock let go at once, as giving tabs back waits on the
    // main thread, which may be waiting on the lock
    let taken = CTX.lock().unwrap().take();
    if let Some(ctx) = taken {
        // Before the tabs are handed back, for `take_over` to give up on one
        // it's waiting for
        ctx.stop.store(true, Ordering::SeqCst);
        // On a GPU that's gone nothing's shown that Figma's canvas has to be
        // there before, and the next can't start till all have let go of it
        if ctx.hub.lost.load(Ordering::SeqCst) {
            let _ = ctx.messages.send(Msg::Quit);
        }
        let replaced = std::mem::take(&mut *ctx.replaced.lock().unwrap());
        replaced.iter().for_each(give_back);
        // After it's marked stopped, which `open` looks at after asking for
        // them, so they're never left on
        TICKS.lock().unwrap().run(false);
        ctx.hub.stop.store(true, Ordering::Relaxed);
        ctx.hub.poke();
        let _ = ctx.messages.send(Msg::Quit);
        // What was shown last lets go of its GPU memory now, not once
        // every thread holding the hub is done
        *ctx.hub.snapshot.lock().unwrap() = None;
        *ctx.hub.clean.lock().unwrap() = None;
        for (_, nudge) in READING.lock().unwrap().iter() {
            nudge.tell();
        }
        ctx.stopped();
    }
    let_go_if_off();
    if let Some(window) = app.get_window(WINDOW) {
        let _ = window.destroy();
    }
}

/// Starts the renderer over on a GPU that's been removed or reset, as by a
/// driver update, `RESTARTS` times in `RESTARTS_IN` at most, so a GPU that
/// keeps failing leaves Figma drawing its own canvas
fn restart_lost(app: &AppHandle) {
    static RESTARTED: Mutex<Vec<Instant>> = Mutex::new(Vec::new());
    stop(app);
    let mut restarted = RESTARTED.lock().unwrap();
    restarted.retain(|at| at.elapsed() < RESTARTS_IN);
    if restarted.len() >= RESTARTS {
        set_status("Stopped, the GPU kept failing");
        // Hidden ones too, which would go on handing over frames no one takes
        for webview in app.webviews().into_values().filter(|webview| webview.label().starts_with("tab-")) {
            let _ = webview.eval("window.__ligmaHook?.pushTo && window.__ligmaHook.push(null)");
        }
        return;
    }
    restarted.push(Instant::now());
    drop(restarted);
    let app = app.clone();
    std::thread::spawn(move || open_at_last(|| open(&app), sleep));
}

const RESTARTS: usize = 3;
const RESTARTS_IN: Duration = Duration::from_secs(300);

fn open(app: &AppHandle) -> Result<(), String> {
    if CTX.lock().unwrap().is_some() || !super::on() {
        return Ok(());
    }
    *stats().lock().unwrap() = super::Stats { dev: super::dev(), status: "Starting".into(), ..Default::default() };
    // Drawn in place of Figma's canvas, under the tab in the main window, or
    // for comparing the two side by side, in a window of its own
    let window = if separate_window() {
        let window = match app.get_window(WINDOW) {
            Some(window) => window,
            None => tauri::window::WindowBuilder::new(app, WINDOW)
                .title("Native renderer (experimental)")
                .inner_size(1200.0, 800.0)
                .build()
                .map_err(|error| error.to_string())?,
        };
        let overlay = WebviewBuilder::new(OVERLAY, WebviewUrl::App("native.html".into()));
        let scale = window.scale_factor().unwrap_or(1.0);
        let size = window.inner_size().map_err(|error| error.to_string())?;
        window
            .add_child(overlay.bounds(tauri::Rect {
                position: LogicalPosition::new(0.0, 0.0).into(),
                size: LogicalSize::new(size.width as f64 / scale, BAR).into(),
            }))
            .map_err(|error| error.to_string())?;
        Some(window)
    } else {
        None
    };
    let host = match &window {
        Some(window) => window.clone(),
        None => app.get_window(crate::tabs::MAIN).ok_or("no main window")?,
    };
    let size = host.inner_size().map_err(|error| error.to_string())?;
    let hwnd = host.hwnd().map_err(|error| error.to_string())?.0 as isize;
    let output = if window.is_some() { Output::Window(hwnd) } else { Output::Layer(hwnd) };

    let (messages, receive) = mpsc::channel();
    let requests = Arc::new(super::render::Requests::default());
    let (jobs, job_queue) = mpsc::channel();
    let ctx = Arc::new(Ctx {
        app: app.clone(),
        stop: Arc::new(AtomicBool::new(false)),
        messages,
        webview: Mutex::new(None),
        recorded: Mutex::new(None),
        peak: Mutex::new(None),
        resync: AtomicBool::new(false),
        busy: AtomicBool::new(false),
        encoded: Mutex::new(Encoded::default()),
        cropped: Mutex::new(None),
        shared: Mutex::new(None),
        hub: Arc::new(Hub::new((size.width, size.height))),
        replaced: Mutex::new(Vec::new()),
        parked: Mutex::new(Vec::new()),
        closed: Mutex::new(Vec::new()),
        hooked: Mutex::default(),
        framing: Mutex::new(None),
        given_up: Mutex::new(None),
        unshared: Mutex::new(None),
        canvas: Mutex::new((0, 0)),
        tree: AtomicBool::new(false),
        requests: requests.clone(),
        tabs: Nudge::new(),
        views: Nudge::new(),
        memory: Nudge::new(),
    });
    {
        // Turned off as it started, which found nothing to stop, or started
        // twice
        let mut slot = CTX.lock().unwrap();
        if !super::on() || slot.is_some() {
            return Ok(());
        }
        *slot = Some(ctx.clone());
    }

    // Skia's GPU objects stay on the thread that made them: the render
    // thread draws, the present thread shows what it has drawn
    let device = Device::open();
    let code: super::effects::Fetch = {
        let ctx = ctx.clone();
        Box::new(move |id, tab| effect_code(&ctx, id, tab))
    };
    let kept = super::effects::Kept::default();
    super::effects::spawn(job_queue, ctx.messages.clone(), device.as_ref().map_err(String::clone).and_then(|device| device.adapters.effects.clone()), code, kept.clone());
    let (started, start) = mpsc::channel();
    let (hub, render_device, wake, asks) = (ctx.hub.clone(), device.clone(), ctx.messages.clone(), requests.clone());
    let spawned = std::thread::Builder::new()
        .name("native-render".into())
        .spawn(move || match render_device.and_then(|device| Gpu::new(&device, size.width, size.height)) {
            Ok(mut gpu) => {
                behind();
                gpu.watch(wake, hub.clone());
                let _ = started.send(Ok(gpu.adapter.clone()));
                Painter::new(gpu, asks, jobs, kept, hub).run(receive);
            }
            Err(error) => {
                let _ = started.send(Err(error));
            }
        })
        .map_err(|error| error.to_string());
    let adapter = spawned.and_then(|_| start.recv().map_err(|error| error.to_string())).and_then(|started| started);
    let adapter = adapter.and_then(|adapter| {
        let (shown, show) = mpsc::channel();
        let (hub, device) = (ctx.hub.clone(), device.clone());
        std::thread::Builder::new()
            .name("native-present".into())
            .spawn(move || match device.and_then(|device| Screen::new(&device, output, size.width, size.height)) {
                Ok(screen) => {
                    let _ = shown.send(Ok(()));
                    ahead();
                    screen.run(hub);
                }
                Err(error) => {
                    let _ = shown.send(Err(error));
                }
            })
            .map_err(|error| error.to_string())?;
        show.recv().map_err(|error| error.to_string()).and_then(|shown| shown).map(|()| adapter)
    });
    match adapter {
        Ok(adapter) => stats().lock().unwrap().adapter = adapter,
        Err(error) => {
            ctx.stop.store(true, Ordering::Relaxed);
            ctx.hub.stop.store(true, Ordering::Relaxed);
            let _ = ctx.messages.send(Msg::Quit);
            // Turned off and on as it started, another may be running
            take_own(&CTX, &ctx);
            return Err(error);
        }
    }

    // Held weakly, as the window keeps its handlers after the renderer stops
    let weak = Arc::downgrade(&ctx);
    host.on_window_event(move |event| {
        let Some(events) = weak.upgrade() else { return };
        window_event(&events, event);
    });

    TICKS.lock().unwrap().run(true);
    if ctx.stop.load(Ordering::SeqCst) {
        TICKS.lock().unwrap().run(false);
        return Ok(());
    }
    spawn("native-view", ctx.clone(), poll_view);
    spawn("native-frames", ctx.clone(), take_frames);
    spawn("native-memory", ctx.clone(), sample_memory);
    // Images come from the page in parallel, as each mostly waits on it
    for _ in 0..FETCHES {
        let requests = requests.clone();
        spawn("native-fetch", ctx.clone(), move |ctx| fetch(ctx, requests));
    }
    // Not held on to while it runs, as a GPU that's removed is there till
    // all have let go of it
    drop(device);
    sync(ctx);
    Ok(())
}

/// The renderer following the window it draws in
fn window_event(events: &Arc<Ctx>, event: &WindowEvent) {
    match event {
        WindowEvent::Resized(size) if events.app.get_window(WINDOW).is_some() => {
            *events.hub.size.lock().unwrap() = (size.width, size.height);
            events.hub.poke();
            let _ = events.messages.send(Msg::Resize(size.width, size.height));
            if let Some(overlay) = events.app.get_webview(OVERLAY) {
                let scale = events.app.get_window(WINDOW).and_then(|window| window.scale_factor().ok()).unwrap_or(1.0);
                let _ = overlay.set_size(LogicalSize::new(size.width as f64 / scale, BAR));
            }
        }
        // Only the window drawn in has this handler, which may be gone from
        // the app's windows by now
        WindowEvent::Destroyed => {
            events.stop.store(true, Ordering::SeqCst);
            events.hub.stop.store(true, Ordering::Relaxed);
            events.hub.poke();
            let _ = events.messages.send(Msg::Quit);
            events.stopped();
            if take_own(&CTX, events) {
                TICKS.lock().unwrap().run(false);
            }
        }
        _ => {}
    }
}

/// `LIGMA_NATIVE_WINDOW=1` draws in a window of its own, beside Figma's
/// canvas, rather than in its place
pub fn separate_window() -> bool {
    std::env::var("LIGMA_NATIVE_WINDOW").is_ok_and(|value| value == "1")
}

fn spawn(name: &str, ctx: Arc<Ctx>, work: impl FnOnce(Arc<Ctx>) + Send + 'static) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(move || work(ctx));
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// Result of `script` in `webview`, as JSON
fn eval(webview: &Webview, script: &str, timeout: Duration) -> Option<String> {
    eval_while(webview, script, timeout, || true)
}

/// `eval`, given up on once its answer isn't `wanted`
fn eval_while(webview: &Webview, script: &str, timeout: Duration, wanted: impl Fn() -> bool) -> Option<String> {
    let (send, receive) = mpsc::channel();
    webview
        .eval_with_callback(script, move |result| {
            let _ = send.send(result);
        })
        .ok()?;
    answer(&receive, timeout, wanted)
}

/// What comes within `timeout`, looking now and then whether it's `wanted`
/// still, as a page can be busy for seconds
fn answer<T>(receive: &mpsc::Receiver<T>, timeout: Duration, wanted: impl Fn() -> bool) -> Option<T> {
    let until = Instant::now() + timeout;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        match receive.recv_timeout(left.min(Duration::from_millis(50))) {
            Ok(came) => return Some(came),
            Err(mpsc::RecvTimeoutError::Timeout) if !left.is_zero() && wanted() => {}
            Err(_) => return None,
        }
    }
}

pub(super) fn eval_value(webview: &Webview, script: &str) -> Option<Value> {
    serde_json::from_str(&eval(webview, script, Duration::from_secs(30))?).ok()
}

/// `eval_value` of the tab Ligma draws or is to, given up on once another's
/// shown, whose canvas would stand still till this one's page answers
fn eval_shown(ctx: &Ctx, webview: &Webview, script: &str) -> Option<Value> {
    let shown = || !ctx.stop.load(Ordering::Relaxed) && crate::tabs::active_file_in(&ctx.app, crate::tabs::MAIN).is_some_and(|file| file.webview.label() == webview.label());
    serde_json::from_str(&eval_while(webview, script, Duration::from_secs(30), shown)?).ok()
}

/// Waits for the job kept under `key` in the page and reads its result,
/// handed over by the page as it's done where it can be (see `Pushed`),
/// otherwise read from it in pieces
fn read_key(webview: &Webview, key: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    read_key_while(webview, key, timeout, || true)
}

/// `read_key`, given up on once it isn't `wanted`
fn read_key_while(webview: &Webview, key: &str, timeout: Duration, wanted: impl Fn() -> bool) -> Result<Vec<u8>, String> {
    let read = read_kept(webview, key, timeout, wanted);
    // Read or failed, the page needn't keep it
    let _ = webview.eval(format!("window.__ligmaNative.drop({})", serde_json::to_string(key).unwrap()));
    read
}

fn read_kept(webview: &Webview, key: &str, timeout: Duration, wanted: impl Fn() -> bool) -> Result<Vec<u8>, String> {
    let key_json = serde_json::to_string(key).unwrap();
    let start = Instant::now();
    // Closed or resting, a page may not answer at all
    let ask = |script: String, timeout: u64| eval_while(webview, &script, Duration::from_secs(timeout), &wanted).ok_or_else(|| if wanted() { "the tab didn't answer" } else { super::effects::LEFT });
    let mut pushing = pushed().tabs.lock().unwrap().contains(webview.label());
    let (len, binary) = loop {
        if !wanted() {
            return Err(super::effects::LEFT.into());
        }
        if pushing {
            // Asked about now and then all the same, in case it can't be
            // handed over
            if let Some(body) = pushed().wait(key, Instant::now() + Duration::from_millis(250)) {
                return Ok(body);
            }
        }
        let status: Value = serde_json::from_str(&ask(format!("window.__ligmaNative.status({key_json})"), 30)?).map_err(|error| error.to_string())?;
        pushing = status["push"].as_bool() == Some(true);
        match status["state"].as_str() {
            Some("done") if status["pushed"].as_bool() == Some(true) => {
                let body = pushed().wait(key, Instant::now() + Duration::from_secs(2)).ok_or("lost on its way")?;
                return Ok(body);
            }
            Some("done") if status["pushing"].as_bool() == Some(true) => {}
            Some("done") => break (status["len"].as_u64().unwrap_or(0) as usize, status["binary"].as_bool() == Some(true)),
            Some("pending") if start.elapsed() < timeout => {
                if !pushing {
                    sleep(15);
                }
            }
            Some("pending") => return Err("timed out".into()),
            _ => return Err(status["error"].as_str().unwrap_or("failed").to_string()),
        }
    };
    let mut out = String::with_capacity(len);
    let mut at = 0;
    while at < len {
        let end = (at + CHUNK).min(len);
        let piece = ask(format!("window.__ligmaNative.slice({key_json}, {at}, {end})"), 60)?;
        let piece: String = serde_json::from_str(&piece).map_err(|error| error.to_string())?;
        out.push_str(&piece);
        at = end;
    }
    if binary {
        return base64::engine::general_purpose::STANDARD.decode(out).map_err(|error| error.to_string());
    }
    Ok(out.into_bytes())
}

/// Starts job `call` (a `__ligmaNative` method call) and reads its result
fn job(webview: &Webview, call: &str, timeout: Duration) -> Result<String, String> {
    job_while(webview, call, timeout, || true)
}

/// `job`, given up on once it isn't `wanted`
fn job_while(webview: &Webview, call: &str, timeout: Duration, wanted: impl Fn() -> bool) -> Result<String, String> {
    let key = eval_value(webview, &format!("window.__ligmaNative.{call}")).ok_or("the tab didn't answer")?;
    let key = key.as_str().ok_or("no job")?;
    String::from_utf8(read_key_while(webview, key, timeout, wanted)?).map_err(|error| error.to_string())
}

/// The code of custom effect `id`, used in `tab`, as Figma bundles it to run
/// it. Only while that's the tab drawn: another file's page looks for it for
/// 10 s before it says it hasn't got it, with that file's own waiting
fn effect_code(ctx: &Ctx, id: &str, tab: Option<&str>) -> Result<String, String> {
    let webview = current(ctx).ok_or("no file open")?;
    let label = tab.unwrap_or(webview.label());
    let drawn = || !ctx.stop.load(Ordering::Relaxed) && current(ctx).is_some_and(|webview| webview.label() == label);
    if !drawn() {
        return Err(super::effects::LEFT.into());
    }
    let data = job_while(&webview, &format!("effectCode({})", serde_json::to_string(id).unwrap()), Duration::from_secs(60), drawn)?;
    let value: Value = serde_json::from_str(&data).map_err(|error| error.to_string())?;
    value["code"].as_str().map(str::to_string).ok_or_else(|| "no code".into())
}

fn current(ctx: &Ctx) -> Option<Webview> {
    ctx.webview.lock().unwrap().clone()
}

/// What a tab's looked at again for
#[derive(Clone, Copy)]
enum Waits {
    /// What Ligma's told of, as a tab's first frame is through its ring (see
    /// `READY`), looked at now and then all the same
    Told,
    /// A page that isn't there yet
    Loads,
    /// The first frame of a tab that can't share memory, which can't tell
    Untold,
}

/// How long till a tab's looked at again, `told` after Ligma was told of
/// something last
fn look_again(told: Duration, waits: Waits) -> Duration {
    let (often, soon) = match waits {
        Waits::Told => (LULL, 100),
        Waits::Loads => (Duration::from_secs(10), 100),
        Waits::Untold => (Duration::from_secs(60), 50),
    };
    Duration::from_millis(if told < often { soon } else { 500 })
}

/// Keeps the mirrored scene in step with the active tab's page
fn sync(ctx: Arc<Ctx>) {
    let mut mirrored: Option<(String, String)> = None;
    let mut autoran = false;
    let mut told = Instant::now();
    // Looked at often for a moment after it's told of a tab shown, closed,
    // loaded again or with frames to hand over, and seldom else
    let mut pause = |ctx: &Ctx, waits: Waits| {
        if ctx.tabs.wait(look_again(told.elapsed(), waits)) {
            told = Instant::now();
        }
    };
    while !ctx.stop.load(Ordering::Relaxed) {
        // Taken before the loop, which would keep it locked throughout, and a
        // tab closed meanwhile waiting
        let gone = std::mem::take(&mut *ctx.closed.lock().unwrap());
        for tab in gone {
            let_go_of_tab(&ctx, &tab);
        }
        // A tab closed is parked as the one beside it's shown, a moment
        // before it's gone
        let closed: Vec<String> = ctx.parked.lock().unwrap().iter().filter(|tab| ctx.app.get_webview(tab).is_none()).cloned().collect();
        for tab in closed {
            release_tab(&ctx, &tab, false);
        }
        let_go_of_closed(&crate::tabs::open_files(&ctx.app), Instant::now(), CLOSED_MOST);
        pushed().tidy(Instant::now());
        let file = crate::tabs::active_file_in(&ctx.app, crate::tabs::MAIN).filter(|file| file.editor == "design");
        let framing = ctx.framing.lock().unwrap().as_ref().map(|(tab, _)| tab.clone());
        let parked = ctx.parked.lock().unwrap().clone();
        for tab in left_showing(framing.as_deref(), &parked, file.as_ref().map(|file| file.webview.label()), |tab| shown(&ctx, tab)) {
            if framing.as_ref() == Some(&tab) {
                stop_framing(&ctx, Stop::Left);
            } else {
                release_tab(&ctx, &tab, false);
            }
        }
        let Some(file) = file else {
            set_status("Open a Figma Design file");
            *ctx.webview.lock().unwrap() = None;
            ctx.requests.ask_of(None);
            mirrored = None;
            TICKS.lock().unwrap().opens(false);
            pause(&ctx, Waits::Told);
            continue;
        };
        // All of it only where it isn't there, as it's tens of kilobytes,
        // sent through the browser to the page and read by it each time
        let ready = match eval_shown(&ctx, &file.webview, "window.__ligmaNative ? 'ready' : null") {
            Some(Value::Null) => eval_shown(&ctx, &file.webview, &crate::tabs::lean(PAGE_JS)),
            ready => ready,
        };
        match ready.as_ref().and_then(Value::as_str) {
            Some("ready") => {}
            // The tab loaded again, so what was read from it is gone
            Some("installed") => mirrored = None,
            _ => {
                set_status("Waiting for the file to load");
                TICKS.lock().unwrap().opens(false);
                pause(&ctx, Waits::Loads);
                continue;
            }
        }
        *ctx.webview.lock().unwrap() = Some(file.webview.clone());
        ctx.requests.ask_of(Some(file.webview.label()));
        let label = file.webview.label().to_string();
        // Another tab, or this one loaded again, whose page has to be told
        // where frames go and to leave the canvas to Ligma again
        let reloaded = ready.as_ref().and_then(Value::as_str) == Some("installed");
        if reloaded {
            let mut given_up = ctx.given_up.lock().unwrap();
            if given_up.as_deref() == Some(label.as_str()) {
                *given_up = None;
            }
        }
        let framing = ctx.framing.lock().unwrap().as_ref().map(|(tab, _)| tab.clone());
        if framing.as_ref().is_some_and(|tab| *tab != label || reloaded) {
            stop_framing(&ctx, if framing.as_deref() == Some(label.as_str()) { Stop::Loaded } else { Stop::Left });
        }
        // One parked that loaded again starts over
        if reloaded && ctx.parked.lock().unwrap().contains(&label) {
            release_tab(&ctx, &label, true);
        }
        let shared_here = ctx.shared.lock().unwrap().as_ref().is_some_and(|(tab, _)| *tab == label);
        let unshared = ctx.unshared.lock().unwrap().as_deref() == Some(label.as_str());
        if reloaded || (!shared_here && !unshared) {
            *ctx.unshared.lock().unwrap() = None;
            *ctx.shared.lock().unwrap() = None;
            let to = ctx.clone();
            *ctx.hub.shared.lock().unwrap() = None;
            let (app, tab) = (ctx.app.clone(), label.clone());
            crate::webview2::share(&file.webview, RING_BYTES, "ligmaFrames", move |ring| match ring {
                Some(ring) => read_ring(app, tab, ring),
                None => log::info!("native renderer: the tab can't share memory, so frames come as requests"),
            });
            // A tab's for as long as there's the tab, the renderer off or not, as
            // images may still be on their way in it
            crate::webview2::unshare_closed(&ctx.app, IMAGE_BYTES);
            crate::webview2::share(&file.webview, IMAGE_BYTES, "ligmaImages", |_| {});
            crate::webview2::share(&file.webview, SHARED_SLOTS * 8, "ligmaNative", move |shared| match shared {
                Some(shared) => {
                    *to.hub.shared.lock().unwrap() = Some(shared);
                    *to.shared.lock().unwrap() = Some((label, shared));
                }
                None => {
                    log::info!("native renderer: the tab can't share memory, so its view is asked for");
                    *to.unshared.lock().unwrap() = Some(label);
                }
            });
        }
        // Figma's own scene, handed over frame by frame, where the tab was
        // hooked as it loaded. The plugin API's is read only where it can't be
        if !separate_window() && start_framing(&ctx, &file.webview) {
            let since = ctx.framing.lock().unwrap().as_ref().map(|(_, at)| at.elapsed()).unwrap_or_default();
            if ctx.tree.load(Ordering::Relaxed) {
                mirrored = None;
                take_over(&ctx, &file.webview);
                let replaced = ctx.replaced.lock().unwrap().iter().any(|replaced| replaced.label() == file.webview.label());
                TICKS.lock().unwrap().opens(!replaced);
                match replaced {
                    true => pause(&ctx, Waits::Told),
                    false => sleep(100),
                }
                continue;
            }
            if since < Duration::from_secs(5) {
                set_status("Waiting for Figma's scene");
                TICKS.lock().unwrap().opens(true);
                sleep(50);
                continue;
            }
        }
        // A tab hooked as it loaded hands over Figma's own scene once Figma's
        // renderer starts, seconds into a big file. Reading the plugin API's
        // meanwhile took a minute on one, slowing Figma all along, and
        // nothing's drawn from it once there's a tree
        // A tab without it, where hooking Figma failed, is left to Figma's
        // own renderer: reading the plugin API's scene instead froze a big
        // file for seconds at a time, and drew it no better
        if !separate_window() {
            let given_up = ctx.given_up.lock().unwrap().as_deref() == Some(file.webview.label());
            match eval_shown(&ctx, &file.webview, "window.__ligmaHook ? !window.__ligmaHook.error : false") {
                Some(Value::Bool(true)) | None if !given_up => set_status("Waiting for Figma's scene"),
                // Till it loads again
                _ => {
                    set_status("Figma's renderer draws this tab, as Ligma couldn't take over from it");
                    TICKS.lock().unwrap().opens(false);
                    pause(&ctx, Waits::Told);
                    continue;
                }
            }
            // For good in a prototype, or a file with no canvas to show
            TICKS.lock().unwrap().opens(false);
            let tells = ctx.unshared.lock().unwrap().as_deref() != Some(file.webview.label());
            pause(&ctx, if tells { Waits::Told } else { Waits::Untold });
            continue;
        }
        let page = eval_value(&file.webview, "window.__ligmaNative.view()?.page ?? null")
            .and_then(|page| page.as_str().map(str::to_owned));
        let Some(page) = page else {
            set_status("Waiting for the file to load");
            // Checked often, as the page is read the moment Figma has it
            sleep(50);
            continue;
        };
        let key = (file.key.clone(), page);
        if mirrored.as_ref() != Some(&key) || ctx.resync.swap(false, Ordering::Relaxed) {
            if !start_pushing(&file.webview) {
                log::info!("native renderer: the tab can't hand over what it reads, so it's asked for it");
            }
            match snapshot(&ctx, &file.webview) {
                Ok(()) => mirrored = Some(key),
                Err(error) => {
                    set_status(format!("Couldn't read the page: {error}"));
                    sleep(2000);
                    continue;
                }
            }
            if super::autorun() && !autoran {
                autoran = true;
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    // Time to fetch what's in view
                    sleep(20_000);
                    autorun(&ctx);
                });
            }
            continue;
        }
        if !separate_window() {
            take_over(&ctx, &file.webview);
        }
        match changes(&ctx, &file.webview) {
            Ok(true) => ctx.resync.store(true, Ordering::Relaxed),
            Ok(false) => {}
            Err(error) => log::warn!("native renderer changes: {error}"),
        }
        sleep(200);
    }
}

/// Has Figma's renderer in `webview` leave the canvas to Ligma, once Ligma
/// has drawn it, and hands the tab drawn before back to Figma's
fn take_over(ctx: &Ctx, webview: &Webview) {
    let label = webview.label().to_string();
    if ctx.replaced.lock().unwrap().iter().any(|replaced| replaced.label() == label) {
        return;
    }
    // Figma's canvas shows the tab till Ligma's drawn it whole
    if ctx.hub.whole_tab.lock().unwrap().as_deref() != Some(label.as_str()) {
        return;
    }
    let ask = || {
        let answer = eval_while(webview, "window.__ligmaHook ? window.__ligmaHook.replace(true) : null", Duration::from_secs(30), || !ctx.stop.load(Ordering::SeqCst));
        serde_json::from_str(&answer?).ok()
    };
    let (answer, kept) = ask_as_listed(&ctx.replaced, webview.clone(), |tab| tab.label() == label, ask);
    // Handed back while the page was asked, which it may only do after
    let mut gone = if kept { Vec::new() } else { vec![webview.clone()] };
    match answer {
        _ if !kept => {}
        Some(Value::Bool(true)) => {
            super::mark(|| format!("drawing {label}'s canvas in place of Figma's renderer"));
            // Tabs neither parked nor shown draw their canvas themselves,
            // and those hidden rest
            let parked = ctx.parked.lock().unwrap().clone();
            gone.extend(ctx.replaced.lock().unwrap().extract_if(.., |before| before.label() != label && !parked.iter().any(|tab| tab == before.label())));
        }
        // Opened before the renderer was on
        Some(Value::Null) => {
            ctx.replaced.lock().unwrap().retain(|replaced| replaced.label() != label);
            if ctx.hooked.lock().unwrap().insert(label) {
                set_status("Loading the tab again for the native renderer");
                hook(webview);
            }
        }
        // Figma's threaded renderer isn't running in it yet, or its frames
        // aren't as expected, so Figma's renderer keeps drawing
        _ => ctx.replaced.lock().unwrap().retain(|replaced| replaced.label() != label),
    }
    for before in gone {
        if ctx.stop.load(Ordering::SeqCst) || shown(ctx, before.label()) {
            give_back(&before);
        } else {
            rest(&before);
        }
    }
}

/// What `ask` answers with `tab` in `list` meanwhile, and whether it's in it
/// still. The list isn't held as it asks, as a page can take long to answer
/// and the renderer stopping goes through the list
fn ask_as_listed<T, R>(list: &Mutex<Vec<T>>, tab: T, is: impl Fn(&T) -> bool, ask: impl FnOnce() -> R) -> (R, bool) {
    list.lock().unwrap().push(tab);
    let answer = ask();
    let kept = list.lock().unwrap().iter().any(is);
    (answer, kept)
}

/// Webviews whose pages all start with Ligma's hook. WebView2 keeps a script
/// for good, so it's given each once, however often the renderer's switched
static HOOKED: Mutex<std::collections::BTreeSet<String>> = Mutex::new(std::collections::BTreeSet::new());

/// Loads `webview` again with Ligma's hook in it
fn hook(webview: &Webview) {
    let _ = webview.eval("sessionStorage.removeItem('ligmaNativeOff')");
    let new = HOOKED.lock().unwrap().insert(webview.label().into());
    crate::webview2::hook_and_reload(webview, new.then(|| crate::tabs::lean(super::PAGE_HOOK_JS)));
}

/// Loads every Figma tab again as the renderer's switched, so nothing of
/// the other renderer is left in it, with Ligma's hook in it or not
pub fn reload_tabs(app: &AppHandle, on: bool) {
    for webview in app.webviews().into_values() {
        if !webview.url().is_ok_and(|url| url.host_str() == Some("www.figma.com")) {
            continue;
        }
        if on {
            hook(&webview);
        } else {
            let _ = webview.eval("sessionStorage.setItem('ligmaNativeOff', '1'); location.reload()");
        }
    }
    if !on {
        crate::tabs::paint_page_backgrounds(app);
    }
}

fn give_back(webview: &Webview) {
    let _ = eval(webview, "window.__ligmaHook?.replace(false) ?? null", Duration::from_secs(2));
}

/// Reads the current page, streamed in nearest the view first, each part
/// drawn as it comes
fn snapshot(ctx: &Ctx, webview: &Webview) -> Result<(), String> {
    set_status("Reading the page");
    super::mark(|| "reading the page".into());
    let start = Instant::now();
    let begin = eval_value(webview, "window.__ligmaNative.snapshot()").ok_or("the tab didn't answer")?;
    let begin: Begin = serde_json::from_value(begin).map_err(|error| error.to_string())?;
    let page = begin.page.clone();
    let stream = begin.stream.clone();
    let _ = ctx.messages.send(Msg::Begin(Box::new(Scene { tab: Some(webview.label().into()), ..Scene::new(begin) })));
    let (mut transfer, mut parse, mut bytes, mut first) = (Duration::ZERO, Duration::ZERO, 0usize, None);
    let mut next = 0;
    let in_page = loop {
        if ctx.stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let read_start = Instant::now();
        let json = read_key(webview, &format!("{stream}{next}"), Duration::from_secs(120))?;
        next += 1;
        transfer += read_start.elapsed();
        // The one after the last says it's done, or why it stopped
        if json.len() < 256 && !json.starts_with(b"{\"items\"") {
            let end: Value = serde_json::from_slice(&json).map_err(|error| error.to_string())?;
            match end.get("done") {
                Some(_) => {
                    super::mark(|| format!("page read: {:.0} ms working, {:.0} ms waiting for the page", end["work"].as_f64().unwrap_or(0.0), end["waited"].as_f64().unwrap_or(0.0)));
                    break end["ms"].as_f64().unwrap_or(0.0);
                }
                None => return Err(end["error"].as_str().unwrap_or("failed").to_string()),
            }
        }
        bytes += json.len();
        let parse_start = Instant::now();
        let batch: Batch = serde_json::from_slice(&json).map_err(|error| error.to_string())?;
        let prepared = batch.prepare();
        parse += parse_start.elapsed();
        let _ = ctx.messages.send(Msg::Changes(prepared));
        if first.is_none() {
            super::mark(|| "first part of the page read".into());
            first = Some(start.elapsed());
            stats().lock().unwrap().page = page.clone();
            set_status("Drawing, reading the rest of the page");
        }
    };
    let first = first.unwrap_or_default().as_secs_f64() * 1000.0;
    {
        let mut stats = stats().lock().unwrap();
        stats.first_batch_ms = first;
        stats.snapshot_ms = in_page;
        stats.transfer_ms = transfer.as_secs_f64() * 1000.0;
        stats.parse_ms = parse.as_secs_f64() * 1000.0;
        stats.snapshot_bytes = bytes;
        stats.page = page;
        stats.status = "Drawing".into();
    }
    log::info!(
        "native renderer: read the page, {:.1} MB, first part in {first:.0} ms, all in {:.0} ms ({in_page:.0} ms in the page, {:.0} ms moving it, {:.0} ms parsing)",
        bytes as f64 / 1e6,
        start.elapsed().as_secs_f64() * 1000.0,
        transfer.as_secs_f64() * 1000.0,
        parse.as_secs_f64() * 1000.0,
    );
    Ok(())
}

/// Passes on the page's changes. True if it has to be read again
fn changes(ctx: &Ctx, webview: &Webview) -> Result<bool, String> {
    let result = eval_value(webview, "window.__ligmaNative.changes()").ok_or("the tab didn't answer")?;
    let changes: Changes = match result {
        Value::String(key) => serde_json::from_slice(&read_key(webview, &key, Duration::from_secs(60))?).map_err(|error| error.to_string())?,
        Value::Null => return Ok(false),
        value => serde_json::from_value(value).map_err(|error| error.to_string())?,
    };
    if changes.resync {
        return Ok(true);
    }
    if !changes.updates.is_empty() || !changes.removed.is_empty() {
        let _ = ctx.messages.send(Msg::Changes(changes.prepare()));
    }
    Ok(false)
}

/// Memory a tab shares with Ligma to hand it frames of Figma's render tree,
/// in place of requests, which wait behind Figma's own while it loads (see
/// page_hook.js): a header of the bytes written in all and those read, as
/// doubles, then parts of frames one after another, round, each its length,
/// its `RING_MORE` and `RING_REST` flags and its bytes, to 8 bytes. A frame
/// bigger than what's free goes in parts as Ligma reads the ones before. The
/// header's third number says Ligma's to be told of the next (see `Resting`),
/// and its fourth is another once the page has frames to hand over
const RING_BYTES: usize = 8 << 20;
const RING_HEADER: usize = 64;
/// Which of the header's numbers that is
const READY: usize = 3;
/// Where there wasn't room for a part before the end, so the next is at the
/// start
const RING_WRAP: u32 = u32::MAX;
/// The frame goes on in the next part
const RING_MORE: u32 = 1;
/// The part goes on from the one before
const RING_REST: u32 = 2;
/// The part is no frame's: it's the last frame sent the page has moved its
/// own part for, when, in ms since 1970, and whether Chrome's taken that
/// from the page to draw, as three doubles
const RING_DRAWN: u32 = 4;
/// Above its flags, the first part of several says how many KB they are
/// together, so room's made for them once, as the page waits meanwhile
const RING_LENGTH: u32 = 8;
/// More than that at once isn't believed
const RING_LONGEST: usize = 512 << 20;

/// Sleeps about `duration`, within a fraction of a millisecond. A plain
/// sleep lasts till the system timer's next tick, 15.6ms apart unless some
/// app asks for them closer, which held each frame from the page up by as
/// much
pub(super) fn sleep_fine(duration: Duration) {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Threading::{CreateWaitableTimerExW, SetWaitableTimer, WaitForSingleObject, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE, TIMER_ALL_ACCESS};
    struct Timer(HANDLE);
    impl Drop for Timer {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    thread_local! {
        static TIMER: Option<Timer> = unsafe { CreateWaitableTimerExW(None, windows::core::PCWSTR::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0) }.ok().map(Timer);
    }
    let waited = TIMER.with(|timer| {
        let Some(timer) = timer else { return false };
        // Relative, in 100ns ticks
        let due = -((duration.as_nanos() / 100).max(1) as i64);
        unsafe { SetWaitableTimer(timer.0, &due, 0, None, None, false) }.is_ok() && unsafe { WaitForSingleObject(timer.0, INFINITE) }.0 == 0
    });
    if !waited {
        std::thread::sleep(duration);
    }
}

/// Puts this thread, the one that draws, behind the browser's, which Figma's
/// frames wait on
pub(super) fn behind() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// Puts this thread, one each frame goes through, ahead of others: those
/// decoding and fetching images, and other programs' when they keep the
/// processor busy
pub(super) fn ahead() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
}

/// Whether the page at the other end of the ring at `base` has said it has
/// frames to hand over since `before`
fn now_ready(base: *mut u8, before: &mut f64) -> bool {
    let now = unsafe { std::ptr::read_volatile((base as *const f64).add(READY)) };
    std::mem::replace(before, now) != now
}

/// What the page writes to a ring
enum Part {
    Frame(Vec<u8>),
    /// See `RING_DRAWN`
    Drew(u64, f64, bool),
}

/// Takes what's come in the ring at `base` since last time, `partial` being
/// the start of a frame whose rest hasn't. False if nothing has
fn take_parts(base: *mut u8, capacity: u64, partial: &mut Option<Vec<u8>>, mut take: impl FnMut(Part)) -> bool {
    use std::sync::atomic::{fence, Ordering::{Acquire, Release}};
    let data = unsafe { base.add(RING_HEADER) };
    let written = unsafe { std::ptr::read_volatile(base as *const f64) } as u64;
    let mut read = unsafe { std::ptr::read_volatile((base as *const f64).add(1)) } as u64;
    fence(Acquire);
    // The page loaded again and starts from what's been read
    if written < read {
        read = written;
        *partial = None;
    }
    let came = read < written;
    while read < written {
        let at = (read % capacity) as usize;
        let room = capacity as usize - at;
        let len = if room >= 8 { unsafe { std::ptr::read_unaligned(data.add(at) as *const u32) } } else { RING_WRAP };
        if len == RING_WRAP {
            read += room as u64;
            continue;
        }
        let flags = unsafe { std::ptr::read_unaligned(data.add(at + 4) as *const u32) };
        let size = 8 + (len as usize).div_ceil(8) * 8;
        if size > room || read + size as u64 > written {
            log::warn!("native renderer: frames in shared memory aren't as expected");
            read = written;
            *partial = None;
            break;
        }
        let bytes = unsafe { std::slice::from_raw_parts(data.add(at + 8), len as usize) };
        if flags & RING_DRAWN != 0 {
            if let Some(mark) = bytes.get(..24) {
                let double = |at: usize| f64::from_le_bytes(mark[at..at + 8].try_into().unwrap());
                take(Part::Drew(double(0) as u64, double(8), double(16) > 0.0));
            }
            read += size as u64;
            continue;
        }
        // A frame's first part, or the rest of the one begun
        if flags & RING_REST == 0 {
            let mut body = Vec::new();
            let _ = body.try_reserve_exact((len as usize).max(((flags >> RING_LENGTH) as usize) << 10).min(RING_LONGEST));
            *partial = Some(body);
        }
        if let Some(body) = partial.as_mut() {
            body.extend_from_slice(bytes);
        }
        if flags & RING_MORE == 0 {
            if let Some(body) = partial.take() {
                take(Part::Frame(body));
            }
        }
        read += size as u64;
        // Room for the page as soon as there is, for a frame it waits
        // to write the rest of
        fence(Release);
        unsafe { std::ptr::write_volatile((base as *mut f64).add(1), read as f64) };
    }
    if came {
        fence(Release);
        unsafe { std::ptr::write_volatile((base as *mut f64).add(1), read as f64) };
    }
    came
}

/// The tabs whose rings are read, and what each reader rests on
static READING: Mutex<Vec<(String, Arc<Nudge>)>> = Mutex::new(Vec::new());

/// Tab `tab`'s about to write to its ring, or has, which its reader rests on
fn wake_reader(tab: &str) {
    super::render::stir();
    if let Some((_, nudge)) = READING.lock().unwrap().iter().find(|(reading, _)| reading == tab) {
        nudge.tell();
    }
}

/// Takes the frames tab `tab` writes to `ring`, as they're written, till the
/// tab's closed or the renderer stops, and lets go of it then. One reader a
/// tab
fn read_ring(app: AppHandle, tab: String, ring: crate::webview2::Shared) {
    let nudge = Arc::new(Nudge::new());
    {
        let mut reading = READING.lock().unwrap();
        if reading.iter().any(|(reading, _)| *reading == tab) {
            return;
        }
        reading.push((tab.clone(), nudge.clone()));
    }
    crate::thread("native-ring", move || {
        // Figma's main thread waits on this one too when the ring's full
        ahead();
        let ring = ring;
        let base = ring.ptr;
        let capacity = (ring.len - RING_HEADER) as u64;
        let mut partial: Option<Vec<u8>> = None;
        let mut checked = Instant::now();
        let mut ready = 0.0;
        // Whether the tab's the one drawn, which the others' rings are
        // looked at less often for, as only it sends frames
        let mut drawn = true;
        let mut resting = Resting::new(base);
        loop {
            let ctx = CTX.lock().unwrap().clone();
            if ctx.is_none() || checked.elapsed() > Duration::from_millis(500) {
                checked = Instant::now();
                // It's read again by a thread of its own once the tab's made
                // again or the renderer's started, looked for with `READING`
                // held so one made or started since isn't left with none
                let mut reading = READING.lock().unwrap();
                if CTX.lock().unwrap().is_none() || app.get_webview(&tab).is_none() {
                    reading.retain(|(reading, _)| *reading != tab);
                    drop(reading);
                    crate::webview2::unshare_closed(&app, IMAGE_BYTES);
                    crate::webview2::unshare(&app, ring, move || READING.lock().unwrap().iter().any(|(reading, _)| *reading == tab));
                    return;
                }
                drop(reading);
                let framing = ctx.as_ref().and_then(|ctx| ctx.framing.lock().unwrap().clone());
                drawn = framing.is_none_or(|(framing, _)| framing == tab);
            }
            let Some(ctx) = ctx else { continue };
            if now_ready(base, &mut ready) {
                ctx.tabs.tell();
            }
            drop(ctx);
            let came = take_parts(base, capacity, &mut partial, |part| match part {
                Part::Frame(body) => {
                    frames().put(&tab, body);
                    let_go_if_off();
                }
                Part::Drew(seq, at, taken) => page_drew(&tab, seq, at, taken),
            });
            if came {
                resting.came();
                continue;
            }
            resting.wait(&nudge, || match drawn {
                true => sleep_fine(Duration::from_micros(if super::present::awaiting_page() { 100 } else { 500 })),
                false => std::thread::sleep(Duration::from_millis(4)),
            });
        }
    });
}

/// What tab `tab` puts over the canvas is at the view of frame `seq`, moved
/// there by a frame callback that ended at `at`, in ms since 1970, or there
/// already if 0, so the frame can be shown (see `Hub::drawn`)
fn page_drew(tab: &str, seq: u64, at: f64, taken: bool) {
    let Some(ctx) = CTX.lock().unwrap().clone() else { return };
    if ctx.framing.lock().unwrap().as_ref().is_none_or(|(framing, _)| framing != tab) {
        return;
    }
    if taken {
        super::present::page_taken(seq, at);
        super::render::trace(|| format!("page's frame {seq} taken {:.1}ms ago", super::render::since_epoch_ms() - at));
        return;
    }
    ctx.hub.drawn(seq, at);
    super::render::trace(|| if at > 0.0 { format!("page drew frame {seq} {:.1}ms ago", super::render::since_epoch_ms() - at) } else { format!("page at frame {seq} already") });
}

/// Slots of the view the page writes to shared memory (see page.js)
const VIEW_SLOTS: usize = 18;
/// Those and the last frame Ligma has drawn, which Ligma writes (see
/// page_hook.js)
const SHARED_SLOTS: usize = 19;

/// The view the page last wrote to `shared`, with its count of writes and
/// when it was written, in ms since 1970
fn shared_view(shared: crate::webview2::Shared) -> Option<(u64, View, f64)> {
    use std::sync::atomic::{fence, Ordering::Acquire};
    let base = shared.ptr as *const f64;
    for _ in 0..8 {
        // Odd while the page writes it, and different after
        let count = unsafe { std::ptr::read_volatile(base) };
        if count == 0.0 || count % 2.0 == 1.0 {
            std::hint::spin_loop();
            continue;
        }
        fence(Acquire);
        let mut slots = [0.0f64; VIEW_SLOTS];
        for (i, slot) in slots.iter_mut().enumerate() {
            *slot = unsafe { std::ptr::read_volatile(base.add(i)) };
        }
        fence(Acquire);
        if unsafe { std::ptr::read_volatile(base) } != count {
            continue;
        }
        let [_, x, y, w, h, zoom, cx, cy, cw, ch, dpr, visible, a, b, at, preview, grid, outline] = slots;
        let page = format!("{}:{}", a as i64, b as i64);
        return Some((count as u64, View { x, y, w, h, zoom, cx, cy, cw, ch, dpr, page, visible: visible != 0.0, preview, grid: grid != 0.0, outline }, at));
    }
    None
}

/// How often where the tab is in the window is looked at, though it's told of
const PLACED: Duration = Duration::from_millis(500);

/// Follows Figma's viewport: read from memory the tab shares, written every
/// frame it draws, the moment it changes, or else asked for about once a
/// frame
fn poll_view(ctx: Arc<Ctx>) {
    let mut seen = 0;
    let mut changed = Instant::now();
    let mut told = false;
    let mut placed = Instant::now() - Duration::from_secs(1);
    while !ctx.stop.load(Ordering::Relaxed) {
        if ctx.hub.lost.load(Ordering::Relaxed) {
            restart_lost(&ctx.app);
            return;
        }
        let start = Instant::now();
        // Told of as a tab's shown or moved, so this is only in case it
        // isn't
        if std::mem::take(&mut told) || placed.elapsed() > PLACED {
            placed = Instant::now();
            place(&ctx);
        }
        // Frames of Figma's render tree carry the view
        if ctx.tree.load(Ordering::Relaxed) {
            told = ctx.views.wait(PLACED);
            changed = Instant::now();
            continue;
        }
        let shared = ctx.shared.lock().unwrap().as_ref().map(|(_, shared)| *shared);
        if let Some(shared) = shared {
            if let Some((count, view, at)) = shared_view(shared) {
                if count != seen {
                    seen = count;
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64() * 1000.0;
                    super::render::trace(|| format!("view x={:.1} y={:.1} zoom={:.3} {:.1}ms after the page wrote it", view.x, view.y, view.zoom, now - at));
                    changed = Instant::now();
                    send_view(&ctx, view);
                }
                // Only followed closely while it moves: what's drawn moves
                // with Figma's frames, which carry it
                if changed.elapsed() > LULL && !separate_window() {
                    told = ctx.views.wait(Duration::from_millis(50));
                } else {
                    sleep_fine(Duration::from_millis(1));
                }
                continue;
            }
        }
        // Frames carry it in place of Figma's canvas, and there's none to
        // draw without them, so a page with none isn't asked over and over
        if !separate_window() {
            told = ctx.views.wait(Duration::from_millis(50));
            continue;
        }
        if let Some(webview) = current(&ctx) {
            let view = eval_value(&webview, "window.__ligmaNative?.view() ?? null")
                .and_then(|value| serde_json::from_value::<View>(value).ok());
            if let Some(view) = view {
                send_view(&ctx, view);
            }
        }
        // No file's open
        if current(&ctx).is_none() {
            told = ctx.views.wait(Duration::from_millis(100));
            continue;
        }
        let elapsed = start.elapsed();
        std::thread::sleep(Duration::from_millis(8).saturating_sub(elapsed));
    }
}

/// Whether Ligma's renderer draws tab `label` in place of Figma's, or will
/// once it's drawn the frames it's asked it for
pub fn draws(label: &str) -> bool {
    let ctx = CTX.lock().unwrap().clone();
    ctx.is_some_and(|ctx| {
        ctx.replaced.lock().unwrap().iter().any(|replaced| replaced.label() == label)
            || ctx.framing.lock().unwrap().as_ref().is_some_and(|(tab, _)| tab == label)
    })
}

/// What tab `label`'s webview before had set up doesn't carry over to one
/// made again under that label
pub fn webview_made(label: &str, hooked: bool) {
    pushed().tabs.lock().unwrap().remove(label);
    let mut with = HOOKED.lock().unwrap();
    if hooked {
        with.insert(label.into());
    } else {
        with.remove(label);
    }
}

pub fn tab_shown() {
    let ctx = CTX.lock().unwrap().clone();
    if let Some(ctx) = ctx {
        place(&ctx);
        ctx.tabs.tell();
    }
}

/// Tab `label` is closed for good, not asleep, hidden or loading again
pub fn tab_closed(label: &str) {
    if let Some(ctx) = &*CTX.lock().unwrap() {
        ctx.closed.lock().unwrap().push(label.into());
        ctx.tabs.tell();
    }
}

/// Tabs were moved in their windows, looked at by a thread of its own, as
/// what moved them may hold what that takes
pub fn tabs_placed() {
    if let Some(ctx) = &*CTX.lock().unwrap() {
        ctx.views.tell();
    }
}

/// What's shown where tab `label`'s canvas is, which is see-through, if
/// that's Ligma's to show
pub fn canvas_shown(label: &str) -> Option<std::sync::mpsc::Receiver<super::present::Canvas>> {
    CTX.lock().unwrap().as_ref()?.hub.ask(label)
}

/// A tab's page loads, or has
pub fn page_loads() {
    if let Some(ctx) = &*CTX.lock().unwrap() {
        ctx.tabs.tell();
    }
}

/// The GPU's gone, and the renderer's to start over
pub(super) fn gpu_lost() {
    if let Some(ctx) = &*CTX.lock().unwrap() {
        ctx.views.tell();
    }
}

/// The tab shown and where it is in the window, for the layer drawn under
/// it, shown only while it's the tab drawn
fn place(ctx: &Ctx) {
    let shown = crate::tabs::active_file_in(&ctx.app, crate::tabs::MAIN).filter(|file| file.editor == "design").map(|file| file.webview);
    let origin = shown.and_then(|webview| Some((webview.label().to_string(), webview.position().ok().map(|at| (at.x, at.y))?)));
    let mut current = ctx.hub.origin.lock().unwrap();
    if *current != origin {
        *current = origin;
        drop(current);
        ctx.hub.poke();
    }
}

fn send_view(ctx: &Ctx, view: View) {
    // Views come with frames of the render tree, as Figma draws them
    if ctx.tree.load(Ordering::Relaxed) {
        return;
    }
    if let Some(recorded) = ctx.recorded.lock().unwrap().as_mut() {
        recorded.push(view.clone());
    }
    follow_canvas(ctx, &view);
    ctx.hub.set_view(view.clone());
    let _ = ctx.messages.send(Msg::View(view));
}

/// Drawn in place of Figma's canvas, the render thread draws at the
/// canvas's size, as the layer shows it
fn follow_canvas(ctx: &Ctx, view: &View) {
    if separate_window() {
        return;
    }
    let size = view.canvas();
    let mut canvas = ctx.canvas.lock().unwrap();
    if *canvas != size {
        *canvas = size;
        let _ = ctx.messages.send(Msg::Resize(size.0, size.1));
    }
}

fn sample_memory(ctx: Arc<Ctx>) {
    let Some(mut memory) = GpuMemory::new() else {
        return;
    };
    while !ctx.stop.load(Ordering::Relaxed) {
        // Only what shows it or a benchmark reads it, and each sample takes
        // a few percent of a core. The stats panel samples its own
        if !(super::dev() || separate_window() || ctx.peak.lock().unwrap().is_some()) {
            ctx.memory.wait(NEVER);
            continue;
        }
        let sample = memory.sample();
        {
            let mut stats = stats().lock().unwrap();
            stats.vram_ligma = sample.ligma;
            stats.vram_webview = sample.webview;
        }
        if let Some(peak) = ctx.peak.lock().unwrap().as_mut() {
            peak.ligma = peak.ligma.max(sample.ligma);
            peak.webview = peak.webview.max(sample.webview);
        }
        sleep(500);
    }
}

/// Fetches the images the render thread asks for
fn fetch(ctx: Arc<Ctx>, requests: Arc<super::render::Requests>) {
    while !ctx.stop.load(Ordering::Relaxed) {
        let Some(Request { key, width, tab, .. }) = requests.take(NEVER) else {
            continue;
        };
        let Some(webview) = current(&ctx).filter(|webview| tab.as_deref().is_none_or(|tab| tab == webview.label())) else {
            // Asked for again once its tab's there to ask, not at once
            sleep(100);
            requests.fetched(&key, width, None);
            let _ = ctx.messages.send(Msg::Skipped(key));
            continue;
        };
        let here = || !ctx.stop.load(Ordering::Relaxed) && current(&ctx).is_some_and(|shown| shown.label() == webview.label());
        // Figma can take a while to render a node, the first time a custom
        // effect runs most of all, so image fills don't wait behind it
        if let Some(id) = key.strip_prefix(RENDER) {
            let (ctx, id, requests) = (ctx.clone(), id.to_string(), requests.clone());
            std::thread::spawn(move || match fetch_node(&webview, &id, width) {
                Ok(mut img) => {
                    requests.uploads.upload(&mut img);
                    let _ = ctx.messages.send(Msg::Image(key, img, Some(width)));
                }
                Err(error) => {
                    log::warn!("native renderer render {key}: {error}");
                    let _ = ctx.messages.send(Msg::Failed(key));
                }
            });
            continue;
        }
        super::mark(|| format!("image {} asked", key.get(..8).unwrap_or(&key)));
        let fetched = fetch_image(&ctx, &webview, Some(&requests.uploads), &key, width, here);
        requests.fetched(&key, width, fetched.as_ref().ok().map(|(img, _)| img.original));
        match fetched {
            // The next image is decoded only once this one's on the GPU, which
            // they're copied to one at a time, or as many as are fetched
            // would wait for that decoded, at up to 16 MB each
            Ok((mut img, _decoding)) => {
                requests.uploads.upload(&mut img);
                let _ = ctx.messages.send(Msg::Image(key, img, Some(width)));
            }
            // Asked for again once its tab's there again
            Err(error) if error == super::effects::LEFT => {
                let _ = ctx.messages.send(Msg::Skipped(key));
            }
            Err(error) => {
                log::warn!("native renderer image {key}: {error}");
                let _ = ctx.messages.send(Msg::Failed(key));
            }
        }
    }
}

/// Longer than anything's waited for that's told of
const NEVER: Duration = Duration::from_secs(3600);

/// Images read from the page at once. Each waits 0.2 s for the first of it to
/// come, so with 12 half the time went by with nothing coming
pub(super) const FETCHES: usize = 24;
/// Of those, decoded at once, as more would take the cores Figma's page
/// and the renderer need
const DECODES: usize = 8;

/// One of the `DECODES` image decodes at a time, held till it's dropped
pub(super) struct Decoding;

static DECODING: (Mutex<usize>, std::sync::Condvar) = (Mutex::new(0), std::sync::Condvar::new());

impl Decoding {
    pub(super) fn start() -> Decoding {
        let mut running = DECODING.0.lock().unwrap();
        while *running >= DECODES {
            running = DECODING.1.wait(running).unwrap();
        }
        *running += 1;
        Decoding
    }
}

impl Drop for Decoding {
    fn drop(&mut self) {
        *DECODING.0.lock().unwrap() -= 1;
        DECODING.1.notify_one();
    }
}

/// How long Figma encoding an image brought into the page is waited on at
/// most, and how long an image Ligma hasn't got is waited on meanwhile
const ENCODING: Duration = Duration::from_secs(3);
const ENCODED_WAIT: Duration = Duration::from_millis(400);

/// Largest side an image is ever kept at. Below it, images are kept at
/// about the size they show at, and decoded again bigger when zoomed into
const IMAGE_LIMIT: u32 = 4096;

/// Most of image fills' original bytes kept in memory, of those kept
/// smaller than they can be, to decode bigger when zoomed into. Past it
/// those used longest ago are read from disk again (see `originals_dir`)
const ENCODED_MOST: usize = 16 << 20;

/// Where image fills' original bytes go once read, so one needed again, as
/// when zoomed into, is read from disk. Asked of the page again, each read
/// held Figma's frames up some 300 ms, and a file's 546 images were read
/// 13,843 times. Those of closed files stay up to a point (see
/// `let_go_of_closed`), all of them go as Ligma quits, and those of Ligmas
/// that never got to with the next
static ORIGINALS: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();

/// What the folder's named, before the id of the process whose it is
const ORIGINALS_NAME: &str = "ligma-originals-";

fn originals_dir() -> Option<&'static std::path::Path> {
    ORIGINALS
        .get_or_init(|| {
            // Tests aren't to touch those of the Ligma that's running
            #[cfg(test)]
            return None;
            #[cfg(not(test))]
            make_originals(&std::env::temp_dir(), &super::monitor::system_processes(&mut Vec::new(), 0).iter().map(|process| process.pid).collect::<Vec<_>>())
        })
        .as_deref()
}

/// Makes this process's in `root`, without those left by processes other
/// than `running`
fn make_originals(root: &std::path::Path, running: &[u32]) -> Option<PathBuf> {
    let mine = std::process::id();
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let process = entry.file_name().to_str().and_then(|name| name.strip_prefix(ORIGINALS_NAME)?.parse::<u32>().ok());
        if process.is_some_and(|process| process == mine || !running.contains(&process)) {
            remove_folder(&entry.path());
        }
    }
    let dir = root.join(format!("{ORIGINALS_NAME}{mine}"));
    // Not one that's there already, which something else made
    std::fs::create_dir(&dir).ok()?;
    Some(dir)
}

/// Removes the folder at `path` with what's in it, though not what links in
/// it lead to, nor what it leads to where it's one itself
fn remove_folder(path: &std::path::Path) {
    if std::fs::symlink_metadata(path).is_ok_and(|found| found.is_dir()) {
        let _ = std::fs::remove_dir_all(path);
    }
}

/// Removes this process's as it quits, and has none made after
pub(super) fn remove_originals() {
    if let Some(dir) = ORIGINALS.get_or_init(|| None) {
        // Tried again where one was being written
        for _ in 0..5 {
            remove_folder(dir);
            if !dir.exists() {
                break;
            }
            sleep(20);
        }
    }
}

/// The files whose images are on disk by key, with the hashes of those, and
/// since when it's been closed
type Users = HashMap<String, (HashSet<String>, Option<Instant>)>;
static USERS: Mutex<Option<Users>> = Mutex::new(None);

/// Bytes of images kept on disk that only files that are closed have, as
/// one of them opened again would ask its page for them all again
const CLOSED_MOST: u64 = 1 << 30;

/// Notes that `file` has image fill `hash`
fn used_by(hash: &str, file: String) {
    let mut users = USERS.lock().unwrap();
    let (hashes, _) = users.get_or_insert_default().entry(file).or_default();
    if !hashes.contains(hash) {
        hashes.insert(hash.to_string());
    }
}

/// Once a file's closed, removes the images on disk that only files that
/// aren't `open` have past `most` bytes of them, those of the file closed
/// longest ago first
fn let_go_of_closed(open: &HashSet<String>, now: Instant, most: u64) {
    let mut users = USERS.lock().unwrap();
    let Some(users) = users.as_mut() else { return };
    let mut closing = false;
    for (file, (_, closed)) in users.iter_mut() {
        if open.contains(file) {
            *closed = None;
        } else if closed.is_none() {
            *closed = Some(now);
            closing = true;
        }
    }
    if !closing {
        return;
    }
    let mut files: Vec<_> = users.values().collect();
    files.sort_by_key(|(_, closed)| std::cmp::Reverse(closed.map_or((true, now), |at| (false, at))));
    let (mut bytes, mut kept, mut gone) = (0, HashSet::new(), HashSet::new());
    for (hashes, closed) in files {
        for hash in hashes {
            if gone.contains(hash) || !kept.insert(hash.clone()) || closed.is_none() {
                continue;
            }
            bytes += original_bytes(hash);
            if bytes > most {
                kept.remove(hash);
                gone.insert(hash.clone());
            }
        }
    }
    for hash in &gone {
        remove_original(hash);
    }
    users.retain(|_, (hashes, closed)| {
        hashes.retain(|hash| !gone.contains(hash));
        closed.is_none() || !hashes.is_empty()
    });
}

/// About how many bytes image fill `hash` takes on disk, with its small copy
fn original_bytes(hash: &str) -> u64 {
    let original = SPILLED.lock().unwrap().as_ref().and_then(|spilled| *spilled.get(hash)?).unwrap_or(0);
    let small = small_path(hash).and_then(|path| small_at(&path)).map_or(0, |(_, (w, h), level)| (w >> level) as u64 * (h >> level) as u64 * 4);
    original + small
}

/// Removes image fill `hash`'s files, unless they're just being written
fn remove_original(hash: &str) {
    let Some(path) = original_path(hash) else { return };
    let mut spilled = SPILLED.lock().unwrap();
    if let Some(spilled) = spilled.as_mut().filter(|spilled| spilled.get(hash).is_some_and(Option::is_some)) {
        spilled.remove(hash);
        let _ = std::fs::remove_file(&path);
    }
    drop(spilled);
    let mut smalls = SMALLS.lock().unwrap();
    if let Some((file, ..)) = smalls.as_mut().and_then(|smalls| smalls.remove(&path.with_extension("small"))) {
        let _ = std::fs::remove_file(file);
    }
}

fn original_path(hash: &str) -> Option<std::path::PathBuf> {
    (!hash.is_empty() && hash.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then(|| originals_dir().map(|dir| dir.join(hash))).flatten()
}

/// Originals on disk, and how many bytes each is once it's all there. Known
/// here, as looking on disk for each image, and naming its file only once
/// it's whole, took about as much of the processor as decoding it
static SPILLED: Mutex<Option<HashMap<String, Option<u64>>>> = Mutex::new(None);

/// Image fill `hash`'s original bytes put on disk, if they aren't yet
fn spill(hash: &str, bytes: &[u8]) {
    let Some(path) = original_path(hash) else { return };
    match SPILLED.lock().unwrap().get_or_insert_default().entry(hash.to_string()) {
        std::collections::hash_map::Entry::Occupied(_) => return,
        std::collections::hash_map::Entry::Vacant(entry) => entry.insert(None),
    };
    let written = std::fs::write(&path, bytes).is_ok();
    let mut spilled = SPILLED.lock().unwrap();
    let spilled = spilled.get_or_insert_default();
    match written {
        true => spilled.insert(hash.to_string(), Some(bytes.len() as u64)),
        false => spilled.remove(hash),
    };
}

fn unspill(hash: &str) -> Option<Vec<u8>> {
    (*SPILLED.lock().unwrap().as_ref()?.get(hash)?)?;
    std::fs::read(original_path(hash)?).ok()
}

/// Longest side of the copy of an image fill kept on disk beside its
/// original once it's been had as small: the biggest of the sizes it was
/// halved through on the way. Let go far from the view and had again from
/// that in a millisecond, rather than decoded whole again, which panning
/// over a file of 1,900 images did 8,000 times in ten minutes, a CPU core
/// busy the whole time
const SMALL_COPY: u32 = 512;
/// Its width, height, original width and height, and how many times it's
/// been halved, each four bytes, before its texels
const SMALL_HEADER: usize = 20;

fn small_path(hash: &str) -> Option<PathBuf> {
    original_path(hash).map(|path| path.with_extension("small"))
}

fn small_header_of(bytes: &[u8]) -> Option<(u32, u32, (u32, u32), u32)> {
    let n = |i: usize| bytes.get(i * 4..i * 4 + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    Some((n(0)?, n(1)?, (n(2)?, n(3)?), n(4)?))
}

/// The small copies on disk by the path each is asked for at: the file it's
/// in, its original's size and how many times it's been halved
type Smalls = HashMap<PathBuf, (PathBuf, (u32, u32), u32)>;
static SMALLS: Mutex<Option<Smalls>> = Mutex::new(None);

fn small_at(path: &std::path::Path) -> Option<(PathBuf, (u32, u32), u32)> {
    SMALLS.lock().unwrap().as_ref()?.get(path).cloned()
}

/// Keeps `image`, `original` halved `level` times, at `path`, unless
/// what's there is as big
fn keep_small(path: &std::path::Path, image: &image::RgbaImage, original: (u32, u32), level: u32) {
    if small_at(path).is_some_and(|(.., kept)| kept <= level) {
        return;
    }
    static FILES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut bytes = Vec::with_capacity(SMALL_HEADER + image.as_raw().len());
    for n in [image.width(), image.height(), original.0, original.1, level] {
        bytes.extend(n.to_le_bytes());
    }
    bytes.extend_from_slice(image.as_raw());
    // In a file of its own, as others may be written or read at the same time
    let file = path.with_extension(format!("small-{}", FILES.fetch_add(1, Ordering::Relaxed)));
    if std::fs::write(&file, &bytes).is_err() {
        return;
    }
    let mut smalls = SMALLS.lock().unwrap();
    let smalls = smalls.get_or_insert_default();
    let gone = match smalls.get(path) {
        Some((.., kept)) if *kept <= level => Some(file),
        _ => smalls.insert(path.to_path_buf(), (file, original, level)).map(|(gone, ..)| gone),
    };
    if let Some(gone) = gone {
        let _ = std::fs::remove_file(gone);
    }
}

/// Image fills' original bytes that aren't on disk, those used longest ago
/// going past `ENCODED_MOST`
#[derive(Default)]
struct Encoded {
    held: HashMap<String, (Arc<Vec<u8>>, u64)>,
    bytes: usize,
    uses: u64,
}

/// What `Encoded` holds, images and bytes, for the trace
pub(super) static ENCODED_HELD: (std::sync::atomic::AtomicUsize, std::sync::atomic::AtomicUsize) = (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0));

impl Encoded {
    fn get(&mut self, hash: &str) -> Option<Arc<Vec<u8>>> {
        self.uses += 1;
        let (bytes, used) = self.held.get_mut(hash)?;
        *used = self.uses;
        Some(bytes.clone())
    }

    fn remove(&mut self, hash: &str) {
        if let Some((gone, _)) = self.held.remove(hash) {
            self.bytes -= gone.len();
        }
        ENCODED_HELD.0.store(self.held.len(), Ordering::Relaxed);
        ENCODED_HELD.1.store(self.bytes, Ordering::Relaxed);
    }

    fn clear(&mut self) {
        self.held = HashMap::new();
        self.bytes = 0;
        ENCODED_HELD.0.store(0, Ordering::Relaxed);
        ENCODED_HELD.1.store(0, Ordering::Relaxed);
    }

    fn insert(&mut self, hash: &str, bytes: Arc<Vec<u8>>) {
        // Read again from disk in a millisecond or so, where Windows holds it
        // too while there's room
        if SPILLED.lock().unwrap().as_ref().is_some_and(|spilled| spilled.get(hash).is_some_and(Option::is_some)) {
            return;
        }
        self.uses += 1;
        self.bytes += bytes.len();
        if let Some((old, _)) = self.held.insert(hash.to_string(), (bytes, self.uses)) {
            self.bytes -= old.len();
        }
        while self.bytes > ENCODED_MOST && self.held.len() > 1 {
            let Some(oldest) = self.held.iter().min_by_key(|(_, (_, used))| *used).map(|(hash, _)| hash.clone()) else { break };
            if let Some((gone, _)) = self.held.remove(&oldest) {
                self.bytes -= gone.len();
            }
        }
        ENCODED_HELD.0.store(self.held.len(), Ordering::Relaxed);
        ENCODED_HELD.1.store(self.bytes, Ordering::Relaxed);
    }
}

/// Image fill `key` (its hash, then `#` and its adjustments if it has
/// any), decoded at about `width` pixels wide, and its turn at that, held
/// till its pixels are let go of, copied with `uploads` already where it's a
/// big one. The page isn't waited on once its tab isn't
/// `here`: closed or resting it may not answer for minutes, with the images of
/// the tab shown waiting behind it
fn fetch_image(ctx: &Ctx, webview: &Webview, uploads: Option<&Uploads>, key: &str, width: f64, here: impl Fn() -> bool) -> Result<(Img, Option<Decoding>), String> {
    let (hash, adjust) = match key.split_once('#') {
        Some((hash, adjust)) => (hash, Adjust::parse(adjust)),
        None => (key, None),
    };
    let started = Instant::now();
    if let Some(file) = crate::tabs::file_in(&ctx.app, webview.label()) {
        used_by(hash, file);
    }
    let short = hash.get(..8).unwrap_or(hash);
    let small = small_path(hash);
    if let Some((img, _)) = small.as_deref().and_then(|path| from_small(path, width, adjust)) {
        if super::dev() {
            log::info!("native renderer image {hash}: from its small copy for {width:.0} kept {}x{} in {} ms", img.image.width(), img.image.height(), started.elapsed().as_millis());
        }
        return Ok((img, None));
    }
    // In view, so handed over before it was asked for
    let kept = ctx.encoded.lock().unwrap().get(hash);
    let cached = kept
        .or_else(|| {
            let bytes = Arc::new(unspill(hash)?);
            super::mark(|| format!("image {short} read from disk"));
            ctx.encoded.lock().unwrap().insert(hash, bytes.clone());
            Some(bytes)
        })
        .or_else(|| {
            // Figma makes one past 4096 pixels smaller and names it anew,
            // and that's handed over as it's done, about as the node it fills
            // comes. Asked of the page meanwhile, it waits behind Figma's
            // main thread, busy with the import
            let wait = if pushed().encoding() { ENCODED_WAIT } else { Duration::ZERO };
            let bytes = Arc::new(pushed().wait(&format!("i{hash}"), Instant::now() + wait)?);
            super::mark(|| format!("image {short} was handed over"));
            spill(hash, &bytes);
            ctx.encoded.lock().unwrap().insert(hash, bytes.clone());
            Some(bytes)
        });
    let bytes = match cached {
        Some(bytes) => bytes,
        None => {
            let asked = Instant::now();
            let mut started_in_page = Duration::ZERO;
            let mut tries = 0;
            let bytes = loop {
                tries += 1;
                let key = eval_while(webview, &format!("window.__ligmaNative.image({})", serde_json::to_string(hash).unwrap()), Duration::from_secs(30), &here);
                let key: Value = match key.and_then(|key| serde_json::from_str(&key).ok()) {
                    Some(key) => key,
                    None if !here() => return Err(super::effects::LEFT.into()),
                    None => return Err("the tab didn't answer".into()),
                };
                started_in_page = started_in_page.max(asked.elapsed());
                let key = key.as_str().ok_or("no job")?.to_string();
                let bytes = read_key_while(webview, &key, Duration::from_secs(120), &here)?;
                // Handed over under another key while it was asked for
                if !bytes.starts_with(b"{\"under\":") {
                    break bytes;
                }
                let under: Value = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
                let under = under["under"].as_str().ok_or("no key")?;
                // Or taken by another size of it asked for at the same time.
                // Handed over long before it was asked for, it's gone, and
                // the page reads it again
                let found = pushed().wait(under, Instant::now() + Duration::from_secs(5)).or_else(|| ctx.encoded.lock().unwrap().get(hash).map(|bytes| bytes.to_vec()));
                match found {
                    Some(bytes) => break bytes,
                    None if tries < 2 => continue,
                    None => return Err("lost on its way".into()),
                }
            };
            let bytes = Arc::new(bytes);
            super::mark(|| format!("image {short} read, the job started after {} ms, read after {} ms", started_in_page.as_millis(), asked.elapsed().as_millis()));
            spill(hash, &bytes);
            ctx.encoded.lock().unwrap().insert(hash, bytes.clone());
            bytes
        }
    };
    let fetched = started.elapsed();
    let decoding = Decoding::start();
    let (img, whole) = ready_keeping(&bytes, width, adjust, small.as_deref(), uploads)?;
    // As big as it's ever kept, it's never decoded again bigger
    if whole {
        ctx.encoded.lock().unwrap().remove(hash);
    }
    if super::dev() {
        log::info!(
            "native renderer image {hash}: {} KB {}x{} for {width:.0} kept {}x{} fetched {} ms, ready {} ms",
            bytes.len() / 1000,
            img.original.0,
            img.original.1,
            img.image.width(),
            img.image.height(),
            fetched.as_millis(),
            started.elapsed().as_millis()
        );
    }
    Ok((img, Some(decoding)))
}

/// Image `bytes` as it's drawn at about `width` pixels wide, changed by
/// `adjust`, and whether that's as big as it's ever kept
#[cfg(test)]
pub(super) fn ready(bytes: &[u8], width: f64, adjust: Option<Adjust>) -> Result<(Img, bool), String> {
    ready_keeping(bytes, width, adjust, None, None)
}

/// The small copy the app keeps of an image had `width` wide, what's of it
/// in memory rather than on disk, its original's size and its halvings
#[cfg(test)]
pub(super) type Small = (image::RgbaImage, (u32, u32), u32);

#[cfg(test)]
pub(super) fn small_of(bytes: &[u8], width: f64) -> Option<Small> {
    let (mut image, original, halved) = decode(bytes, width).ok()?;
    if halved != 3 && bytes.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    for level in halved..=halvings(original.0.max(original.1), side(original, width)) {
        if image.width().max(image.height()) <= SMALL_COPY {
            return Some((image, original, level));
        }
        image = super::shrink::halve(&image);
    }
    None
}

/// As `from_small`, from a copy in memory
#[cfg(test)]
pub(super) fn ready_from((image, original, level): &Small, width: f64, adjust: Option<Adjust>) -> Option<(Img, bool)> {
    let kept = halvings(original.0.max(original.1), side(*original, width));
    if kept < *level {
        return None;
    }
    let mut image = image.clone();
    for _ in *level..kept {
        image = super::shrink::halve(&image);
    }
    finish(image, *original, kept, adjust).ok()
}

/// As `ready`, keeping at `small` the copy of it `from_small` has it again
/// from, and copied with `uploads` already where it's big
pub(super) fn ready_keeping(bytes: &[u8], width: f64, adjust: Option<Adjust>, small: Option<&std::path::Path>, uploads: Option<&Uploads>) -> Result<(Img, bool), String> {
    let kept = |size: (u32, u32)| halvings(size.0.max(size.1), side(size, width));
    if let Some(img) = uploads.filter(|_| adjust.is_none()).and_then(|uploads| uploads.png(bytes, kept)) {
        let whole = kept(img.original) == halvings(img.original.0.max(img.original.1), f64::INFINITY);
        return Ok((img, whole));
    }
    let (mut image, original, halved) = decode(bytes, width)?;
    let longest = original.0.max(original.1);
    // Kept whole, or halved as many times as it can be and still be big
    // enough, each time by averaging 2 by 2 texels, which is how Figma
    // makes the smaller copies of images it draws from. Any other size
    // would sample differently from Figma
    let kept = halvings(longest, side(original, width));
    // A JPEG only as decoded at an eighth, as it's decoded at an eighth
    // for any size as small, so halving the copy makes what decoding it
    // again would
    let mut small = small.filter(|_| halved == 3 || !bytes.starts_with(&[0xff, 0xd8]));
    for level in halved..=kept {
        if let Some(path) = small.filter(|_| image.width().max(image.height()) <= SMALL_COPY) {
            keep_small(path, &image, original, level);
            small = None;
        }
        if level < kept {
            image = super::shrink::halve(&image);
        }
    }
    finish(image, original, kept, adjust)
}

/// An image fill as `ready` has it, from the copy `ready_keeping` kept at
/// `path`, if that's as big as `width` needs
fn from_small(path: &std::path::Path, width: f64, adjust: Option<Adjust>) -> Option<(Img, bool)> {
    let (file, original, level) = small_at(path)?;
    let kept = halvings(original.0.max(original.1), side(original, width));
    if kept < level {
        return None;
    }
    let bytes = std::fs::read(file).ok()?;
    let (w, h, ..) = small_header_of(&bytes)?;
    let mut image = image::RgbaImage::from_raw(w, h, bytes.get(SMALL_HEADER..)?.to_vec())?;
    for _ in level..kept {
        image = super::shrink::halve(&image);
    }
    finish(image, original, kept, adjust).ok()
}

/// Image `image` made smaller from `original`, as it's drawn, and whether
/// that's as big as it's ever kept
fn finish(mut image: image::RgbaImage, original: (u32, u32), kept: u32, adjust: Option<Adjust>) -> Result<(Img, bool), String> {
    let longest = original.0.max(original.1);
    if let Some(adjust) = adjust {
        adjust.apply(&mut image);
    }
    let opaque = image.as_raw().chunks_exact(4).all(|texel| texel[3] == 255);
    let image = premultiplied(image).ok_or("couldn't make the image")?;
    Ok((Img { image, original, area: None, opaque, stale: false, uploaded: None }, kept == halvings(longest, f64::INFINITY)))
}

/// The longest side an image `original` big needs to show `width` pixels
/// wide
fn side((w, h): (u32, u32), width: f64) -> f64 {
    (w.max(h) as f64 * (width.max(1.0) * 1.25 / w.max(1) as f64)).ceil()
}

/// Image `bytes` decoded, its size, and how many times it's been halved
/// already: a JPEG to be halved is decoded straight at up to an eighth its
/// size, each pixel about the mean of those it stands for, as halving
/// makes it, in a fraction of the time of decoding it whole, which for a
/// big photo shown small was most of it. A PNG's halved as it's decoded, no
/// smaller than the copy of it `ready_keeping` keeps
fn decode(bytes: &[u8], width: f64) -> Result<(image::RgbaImage, (u32, u32), u32), String> {
    if bytes.starts_with(&[0xff, 0xd8]) {
        let mut decoder = jpeg_decoder::Decoder::new(bytes);
        if let Some(info) = decoder.read_info().ok().and_then(|()| decoder.info()) {
            let original = (info.width as u32, info.height as u32);
            if super::shrink::too_big(bytes, original) {
                return Err(format!("{} by {} pixels", original.0, original.1));
            }
            let halved = halvings(original.0.max(original.1), side(original, width)).min(3);
            let gray = matches!(info.pixel_format, jpeg_decoder::PixelFormat::L8);
            if halved > 0 && (gray || matches!(info.pixel_format, jpeg_decoder::PixelFormat::RGB24)) {
                let at = |size: u32| size.div_ceil(1 << halved).min(u16::MAX as u32) as u16;
                // By its longer side alone, as it takes the smallest scale
                // that's enough for either, an eighth for one of 2 by 1000
                let asked = match original.0 >= original.1 {
                    true => (at(original.0), u16::MAX),
                    false => (u16::MAX, at(original.1)),
                };
                if let Ok((w, h)) = decoder.scale(asked.0, asked.1) {
                    let pixels = decoder.decode().map_err(|error| error.to_string())?;
                    // Without the column and row it has of less than a whole
                    // pixel, which halving leaves out
                    let row = w as usize * if gray { 1 } else { 3 };
                    let (w, h) = ((original.0 >> halved).clamp(1, w as u32), (original.1 >> halved).clamp(1, h as u32));
                    // Made as big as it gets, as what's to spare is kept with it
                    let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
                    for row in pixels.chunks_exact(row).take(h as usize) {
                        match gray {
                            true => rgba.extend(row[..w as usize].iter().flat_map(|&l| [l, l, l, 255])),
                            false => rgba.extend(row[..w as usize * 3].chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255])),
                        }
                    }
                    if let Some(image) = image::RgbaImage::from_raw(w, h, rgba) {
                        return Ok((image, original, halved));
                    }
                }
            }
        }
    }
    if bytes.starts_with(b"\x89PNG") {
        let small = |longest: u32| (0..16).find(|k| longest >> k <= SMALL_COPY).unwrap_or(0);
        if let Some(halved) = super::shrink::png(bytes, |size| halvings(size.0.max(size.1), side(size, width)).min(small(size.0.max(size.1)))) {
            return Ok(halved);
        }
    }
    let image = super::shrink::whole(bytes).map_err(|error| error.to_string())?;
    let original = image.dimensions();
    Ok((image, original, 0))
}

/// The longest side an image `original` big is kept at to show `width`
/// pixels wide, as `fetch_image` keeps it
pub(super) fn fitted((w, h): (u32, u32), width: f64) -> u32 {
    w.max(h) >> halvings(w.max(h), side((w, h), width))
}

/// Smallest an image is kept at. Drawn with mipmaps, a copy halved down to
/// it samples as the GPU's own smaller copies of a bigger one would, and
/// far out hundreds of images show at a few pixels each. Figma stops halving
/// earlier, at the first copy of 512 pixels or less, and shown at about half
/// that or more it reads the image whole, so photos shown small are a little
/// crisper there. Kept as big, those of a file of hundreds take 15 times this
const IMAGE_FLOOR: f64 = 64.0;

/// Whether an image `original` big is only ever kept whole, as Figma keeps it
pub(super) fn always_whole(original: (u32, u32)) -> bool {
    halvings(original.0.max(original.1), 0.0) == 0
}

/// The longest side of the copy Figma draws an image `original` big from far
/// out, see `IMAGE_FLOOR`
pub(super) fn smallest((w, h): (u32, u32)) -> u32 {
    let longest = w.max(h);
    (0..16).map(|k| longest >> k).find(|side| *side <= SMALL_COPY).unwrap_or(longest)
}

/// How wide an image `original` big, shown `width` pixels wide, is asked for
/// as to cast a silhouette. It does wherever any of a texel shows, which in a
/// smaller copy than Figma's reaches further than in Figma's, unless that's a
/// small part of a pixel
pub(super) fn casting(original: (u32, u32), width: f64) -> f64 {
    let (w, h) = original;
    // Within what `side` rounds up to it
    let whole = (smallest(original) as f64 - 0.5) * w as f64 / (w.max(h).max(1) as f64 * 1.25);
    whole.min(width * CASTING_TEXELS / 1.25)
}

/// Texels a pixel past which what an image casts reaches no further for them
pub(super) const CASTING_TEXELS: f64 = 8.0;

/// Times an image `longest` pixels on its longer side is halved to still
/// be `side` pixels, no less than `IMAGE_FLOOR`, and no more than
/// `IMAGE_LIMIT`
pub(super) fn halvings(longest: u32, side: f64) -> u32 {
    let mut k = 0;
    while k < 16 && ((longest >> (k + 1)) as f64 >= side.max(IMAGE_FLOOR) || (longest >> k) > IMAGE_LIMIT) {
        k += 1;
    }
    k
}

/// `image` as Skia takes it, its colors premultiplied as Figma's are. Left
/// unpremultiplied, the GPU filters it before premultiplying, so the colors
/// of transparent texels, often white, bleed into the edges next to them
fn premultiplied(image: image::RgbaImage) -> Option<skia_safe::Image> {
    let (iw, ih) = image.dimensions();
    let mut pixels = image.into_raw();
    super::texels::premultiply(&mut pixels);
    let info = skia_safe::ImageInfo::new((iw as i32, ih as i32), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
    skia_safe::images::raster_from_data(&info, skia_safe::Data::new_with_owner(pixels), (iw * 4) as usize)
}

/// Node `id` as Figma renders it, about `width` pixels wide
fn fetch_node(webview: &Webview, id: &str, width: f64) -> Result<Img, String> {
    let call = format!("render({}, {}, {RENDER_LIMIT})", serde_json::to_string(id).unwrap(), width.max(1.0));
    let data = job(webview, &call, Duration::from_secs(180))?;
    let value: Value = serde_json::from_str(&data).map_err(|error| error.to_string())?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value["png"].as_str().ok_or("no image")?)
        .map_err(|error| error.to_string())?;
    let rb: [f32; 4] = serde_json::from_value(value["rb"].clone()).map_err(|_| "no bounds")?;
    let scale = value["scale"].as_f64().ok_or("no scale")? as f32;
    let image = image::load_from_memory(&bytes).map_err(|error| error.to_string())?.into_rgba8();
    let (iw, ih) = image.dimensions();
    let image = premultiplied(image).ok_or("couldn't make the image")?;
    // Figma's export starts at the render bounds and rounds its size up
    let area = Rect::from_xywh(rb[0], rb[1], iw as f32 / scale, ih as f32 / scale);
    Ok(Img { image, original: (iw, ih), area: Some(area), opaque: false, stale: false, uploaded: None })
}

/// Figma's render of node `id` at `scale`, and the bounds it covers
fn fetch_render(webview: &Webview, id: &str, scale: f64) -> Result<(image::RgbaImage, Rect), String> {
    let data = job(webview, &format!("exportNode({}, {scale})", serde_json::to_string(id).unwrap()), Duration::from_secs(120))?;
    let value: Value = serde_json::from_str(&data).map_err(|error| error.to_string())?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value["png"].as_str().ok_or("no image")?)
        .map_err(|error| error.to_string())?;
    let rb: [f32; 4] = serde_json::from_value(value["rb"].clone()).map_err(|_| "no bounds")?;
    let image = image::load_from_memory(&bytes).map_err(|error| error.to_string())?.into_rgba8();
    Ok((image, Rect::from_xywh(rb[0], rb[1], rb[2], rb[3])))
}

/// Node `id` as Figma renders it and as drawn natively, at the same size
struct Pair {
    kind: String,
    figma: image::RgbaImage,
    native: Offscreen,
}

/// Renders node `id` through Figma and natively, at up to `side` pixels
/// on its longer side
/// At `scale`, or so its longest side is `side` pixels
fn render_pair(ctx: &Ctx, webview: &Webview, id: &str, side: f64, scale: Option<f64>) -> Result<Pair, String> {
    let info = eval_value(
        webview,
        &format!(
            "(() => {{ const n = figma.getNodeById({}); const b = n?.absoluteRenderBounds ?? n?.absoluteBoundingBox; return b ? [b.x, b.y, b.width, b.height, n.type, !!n.effects?.some((e) => e.type === 'BACKGROUND_BLUR' && e.visible !== false)] : null }})()",
            serde_json::to_string(id).unwrap()
        ),
    );
    let info = info.and_then(|info| info.as_array().cloned()).ok_or("no such node")?;
    let longest = info[2].as_f64().unwrap_or(1.0).max(info[3].as_f64().unwrap_or(1.0));
    let scale = scale.unwrap_or((side / longest).min(2.0));
    let (figma, bounds) = fetch_render(webview, id, scale)?;
    // Figma's export of a node that blurs what's behind it has what's
    // behind it in it
    let backdrop = info[5].as_bool().unwrap_or(false);
    let (width, height) = figma.dimensions();
    // Figma's export starts at the render bounds and rounds its size up, so
    // it covers a little more than them, at exactly `scale`
    let bounds = Rect::from_xywh(bounds.left, bounds.top, width as f32 / scale as f32, height as f32 / scale as f32);
    // Again until the images it uses have come
    let mut drawn = None;
    for _ in 0..30 {
        let (send, receive) = mpsc::channel();
        let _ = ctx.messages.send(Msg::Offscreen { id: id.to_string(), bounds, width, height, backdrop, reply: send });
        drawn = receive.recv_timeout(Duration::from_secs(60)).ok().flatten();
        if drawn.as_ref().is_none_or(|drawn| drawn.waiting == 0) {
            break;
        }
        sleep(500);
    }
    let native = drawn.ok_or("not drawn")?;
    Ok(Pair { kind: info[4].as_str().unwrap_or("").into(), figma, native })
}

/// Writes node `id` as Figma renders it, as drawn natively, and where they
/// differ, to a folder in Ligma's log folder
/// `id`, or `id@scale`
fn compare_node(ctx: &Ctx, id: &str) -> Result<PathBuf, String> {
    let webview = current(ctx).ok_or("no file")?;
    let (id, scale) = match id.split_once('@') {
        Some((id, scale)) => (id, scale.parse().ok()),
        None => (id, None),
    };
    let pair = render_pair(ctx, &webview, id, 1600.0, scale)?;
    let (width, height) = pair.figma.dimensions();
    let dir = report_dir(ctx, &format!("compare-{}", id.replace([':', ';'], "-")))?;
    let (matched, mean_error, diff) = compare(pair.figma.as_raw(), &pair.native.pixels, width, height, pair.native.under);
    let _ = pair.figma.save(dir.join("figma.png"));
    if let Some(native) = image::RgbaImage::from_raw(width, height, pair.native.pixels) {
        let _ = native.save(dir.join("native.png"));
    }
    if let Some(diff) = image::RgbaImage::from_raw(width, height, diff) {
        let _ = diff.save(dir.join("diff.png"));
    }
    let report = json!({
        "id": id,
        "kind": pair.kind,
        "width": width,
        "height": height,
        "matched": matched,
        "meanError": mean_error,
        "approximateReason": pair.native.approximate_reason,
    });
    std::fs::write(dir.join("report.json"), serde_json::to_string_pretty(&report).unwrap()).map_err(|error| error.to_string())?;
    Ok(dir)
}

pub fn action(app: &AppHandle, action: &str) -> Result<String, String> {
    let ctx = CTX.lock().unwrap().clone().ok_or("not running")?;
    let _ = app;
    match action {
        "tint" | "untint" => {
            let _ = ctx.messages.send(Msg::Tint(action == "tint"));
            Ok(String::new())
        }
        _ if action.starts_with("audit:") && super::dev() => {
            let report = audit(&ctx, &action["audit:".len()..])?;
            Ok(report.to_string())
        }
        "profile" if super::dev() => Ok(super::profile::report()),
        "profile-reset" if super::dev() => {
            super::profile::reset();
            Ok("reset".into())
        }
        "rastercheck" if super::dev() => {
            // The view drawn with units drawn into images of their own and
            // without, which should come out the same
            let view = ctx.hub.view.lock().unwrap().clone().ok_or("no view")?;
            let (width, height) = ((view.cw * view.dpr).round() as u32, (view.ch * view.dpr).round() as u32);
            let render = |on: bool| -> Result<Vec<u8>, String> {
                let _ = ctx.messages.send(Msg::Rasters(on));
                let mut drawn = None;
                for _ in 0..60 {
                    let (send, receive) = mpsc::channel();
                    let _ = ctx.messages.send(Msg::Render { view: view.clone(), width, height, reply: send });
                    drawn = receive.recv_timeout(Duration::from_secs(120)).ok().flatten();
                    if drawn.as_ref().is_none_or(|(_, waiting)| *waiting == 0) {
                        break;
                    }
                    sleep(500);
                }
                drawn.map(|(pixels, _)| pixels).ok_or_else(|| "not drawn".to_string())
            };
            let started = Instant::now();
            let with = render(true)?;
            let with_ms = started.elapsed().as_millis();
            let started = Instant::now();
            let without = render(false)?;
            let without_ms = started.elapsed().as_millis();
            let again = render(true)?;
            let compare = |a: &[u8], b: &[u8]| {
                let (mut differ, mut worst) = (0u64, 0i32);
                for (a, b) in a.chunks(4).zip(b.chunks(4)) {
                    let error = (0..4).map(|c| (a[c] as i32 - b[c] as i32).abs()).max().unwrap_or(0);
                    worst = worst.max(error);
                    if error > 0 {
                        differ += 1;
                    }
                }
                (differ, worst)
            };
            let (differ, worst) = compare(&with, &without);
            // What differs between two draws alone, as Figma's renders of
            // some nodes come at other sizes
            let (noise, noise_worst) = compare(&with, &again);
            let dir = report_dir(&ctx, "rastercheck")?;
            if let (Some(a), Some(b)) = (image::RgbaImage::from_raw(width, height, with), image::RgbaImage::from_raw(width, height, without)) {
                let _ = a.save(dir.join("with.png"));
                let _ = b.save(dir.join("without.png"));
            }
            if let Some(c) = image::RgbaImage::from_raw(width, height, again.clone()) {
                let _ = c.save(dir.join("again.png"));
            }
            Ok(json!({ "differ": differ, "worst": worst, "noise": noise, "noiseWorst": noise_worst, "pixels": width as u64 * height as u64, "withMs": with_ms, "withoutMs": without_ms, "dir": dir }).to_string())
        }
        "live" if super::dev() => {
            let (send, receive) = mpsc::channel();
            let _ = ctx.messages.send(Msg::Live(send));
            let (shown, fresh, width, height) =
                receive.recv_timeout(Duration::from_secs(120)).ok().flatten().ok_or("the renderer didn't answer")?;
            let shown = image::RgbaImage::from_raw(width, height, shown).ok_or("bad size")?;
            let fresh = image::RgbaImage::from_raw(width, height, fresh).ok_or("bad size")?;
            let dir = report_dir(&ctx, "live")?;
            let mut diff = image::RgbaImage::new(width, height);
            let mut differ = 0u64;
            for ((a, b), out) in shown.pixels().zip(fresh.pixels()).zip(diff.pixels_mut()) {
                let error = (0..3).map(|c| (a[c] as i32 - b[c] as i32).abs()).max().unwrap_or(0);
                if error > AUDIT_TOLERANCE {
                    differ += 1;
                }
                *out = if error > AUDIT_TOLERANCE { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([a[0] / 3, a[1] / 3, a[2] / 3, 255]) };
            }
            let _ = shown.save(dir.join("shown.png"));
            let _ = fresh.save(dir.join("fresh.png"));
            let _ = diff.save(dir.join("diff.png"));
            Ok(json!({ "dir": dir, "differ": differ, "pixels": width as u64 * height as u64 }).to_string())
        }
        _ if action.starts_with("profile:") && super::dev() => {
            let parts: Vec<&str> = action["profile:".len()..].split(',').collect();
            let [id, x, y, px, ss] = parts[..] else { return Err("profile:id,x,y,px,ss".into()) };
            let num = |v: &str| v.parse::<f32>().map_err(|e| e.to_string());
            let (send, receive) = mpsc::channel();
            let _ = ctx.messages.send(Msg::Profile { id: id.to_string(), x: num(x)?, y: num(y)?, px: num(px)?, ss: num(ss)? as i32, reply: send });
            receive.recv_timeout(Duration::from_secs(120)).map_err(|_| "the renderer didn't answer".to_string())
        }
        _ if action.starts_with("shown:") && super::dev() => {
            let (send, receive) = mpsc::channel();
            let _ = ctx.messages.send(Msg::Shown(send));
            let (pixels, width, height) = receive.recv_timeout(Duration::from_secs(30)).ok().flatten().ok_or("the renderer didn't answer")?;
            let shown = image::RgbaImage::from_raw(width, height, pixels).ok_or("bad size")?;
            shown.save(&action["shown:".len()..]).map_err(|error| error.to_string())?;
            Ok(String::new())
        }
        // left,top,right,bottom on the canvas
        _ if action.starts_with("describe:") && super::dev() => {
            let v: Vec<f32> = action["describe:".len()..].split(',').filter_map(|value| value.trim().parse().ok()).collect();
            let [left, top, right, bottom] = v[..] else { return Err("describe:left,top,right,bottom".into()) };
            let (send, receive) = mpsc::channel();
            let _ = ctx.messages.send(Msg::Describe { area: skia_safe::Rect::from_ltrb(left, top, right, bottom), reply: send });
            receive.recv_timeout(Duration::from_secs(30)).map_err(|_| "the renderer didn't answer".to_string())
        }
        "purge" if super::dev() => {
            let (send, receive) = mpsc::channel();
            let _ = ctx.messages.send(Msg::Purge(send));
            let [before, purged, freed] = receive.recv_timeout(Duration::from_secs(10)).map_err(|_| "the renderer didn't answer")?;
            Ok(format!("{} MB, {} MB purged, {} MB freed", before / 1_000_000, purged / 1_000_000, freed / 1_000_000))
        }
        "census" if super::dev() => Ok(super::gpu_census::report()),
        "holes" if super::dev() => {
            let mut stats = stats().lock().unwrap();
            let longest = stats.longest_hole_ms;
            stats.longest_hole_ms = 0.0;
            let total = std::mem::take(&mut stats.hole_total_ms);
            Ok(format!("{longest:.0}/{total:.0}"))
        }
        "resync" => {
            ctx.resync.store(true, Ordering::Relaxed);
            Ok(String::new())
        }
        _ if action.starts_with("compare") && super::dev() => {
            let id = match action.strip_prefix("compare:") {
                Some(id) => id.to_string(),
                None => {
                    let webview = current(&ctx).ok_or("no file")?;
                    let id = eval_value(&webview, "figma.currentPage.selection[0]?.id ?? null");
                    id.and_then(|id| id.as_str().map(str::to_owned)).ok_or("select a layer first")?
                }
            };
            let shown = compare_node(&ctx, &id)?.display().to_string();
            stats().lock().unwrap().report = Some(shown.clone());
            Ok(shown)
        }
        _ if super::dev() && action.starts_with("probe:") => {
            let (send, receive) = mpsc::channel();
            let _ = ctx.messages.send(Msg::Probe { spec: action["probe:".len()..].to_string(), reply: send });
            receive.recv_timeout(Duration::from_secs(120)).map_err(|_| "the renderer didn't answer".to_string())
        }
        "parity" | "bench" if super::dev() => {
            if ctx.busy.swap(true, Ordering::Relaxed) {
                return Err("already running".into());
            }
            let result = if action == "parity" { parity(&ctx, 60) } else { bench(&ctx) };
            ctx.busy.store(false, Ordering::Relaxed);
            let path = result?;
            let shown = path.display().to_string();
            stats().lock().unwrap().report = Some(shown.clone());
            Ok(shown)
        }
        // Up to n of each thing Figma draws that the page has
        _ if super::dev() && action.starts_with("features:") => {
            let each: usize = action["features:".len()..].parse().map_err(|_| "features:<how many of each>")?;
            if ctx.busy.swap(true, Ordering::Relaxed) {
                return Err("already running".into());
            }
            let result = parity_by_feature(&ctx, each);
            ctx.busy.store(false, Ordering::Relaxed);
            let path = result?;
            let shown = path.display().to_string();
            stats().lock().unwrap().report = Some(shown.clone());
            Ok(shown)
        }
        _ => Err("unknown action".into()),
    }
}

fn report_dir(ctx: &Ctx, name: &str) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_secs());
    let dir = ctx.app.path().app_log_dir().map_err(|error| error.to_string())?.join("native-renderer").join(format!("{name}-{stamp}"));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(dir)
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct NodeScore {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    feature: Option<String>,
    kind: String,
    width: u32,
    height: u32,
    /// Share of pixels within 16 of 255 on every channel, over white
    matched: f64,
    /// The same after blurring both by a pixel, which forgives how images
    /// and edges are resampled
    matched_soft: f64,
    /// Mean difference per channel, out of 255
    mean_error: f64,
    /// Why something in it is only drawn close to Figma's look, if it is
    approximate_reason: Option<String>,
}

/// Exports `count` nodes through Figma, draws the same nodes natively,
/// and scores each pair. Writes `report.json` and the images to a folder
/// in Ligma's log folder
fn parity(ctx: &Ctx, count: usize) -> Result<PathBuf, String> {
    let webview = current(ctx).ok_or("no file")?;
    set_status("Parity: picking nodes");
    let ids: Vec<String> = serde_json::from_str(&job(&webview, &format!("sample({count})"), Duration::from_secs(120))?)
        .map_err(|error| error.to_string())?;
    let picked = ids.into_iter().map(|id| (id, None)).collect();
    score_nodes(ctx, &webview, picked, "parity")
}

/// Parity for up to `each` nodes with each thing Figma draws that the page
/// has, scored by feature as well
fn parity_by_feature(ctx: &Ctx, each: usize) -> Result<PathBuf, String> {
    let webview = current(ctx).ok_or("no file")?;
    set_status("Parity: finding what the page uses");
    #[derive(serde::Deserialize)]
    struct Picked {
        id: String,
        feature: String,
    }
    let picked: Vec<Picked> = serde_json::from_str(&job(&webview, &format!("features({each})"), Duration::from_secs(300))?)
        .map_err(|error| error.to_string())?;
    score_nodes(ctx, &webview, picked.into_iter().map(|picked| (picked.id, Some(picked.feature))).collect(), "features")
}

fn score_nodes(ctx: &Ctx, webview: &Webview, picked: Vec<(String, Option<String>)>, name: &str) -> Result<PathBuf, String> {
    let dir = report_dir(ctx, name)?;
    let mut scores: Vec<NodeScore> = Vec::new();
    let mut done: HashMap<String, usize> = HashMap::new();
    for (i, (id, feature)) in picked.iter().enumerate() {
        // A node with several features is drawn once
        if let Some(&at) = done.get(id) {
            let mut again: NodeScore = scores[at].clone();
            again.feature = feature.clone();
            scores.push(again);
            continue;
        }
        set_status(format!("Parity: node {} of {}", i + 1, picked.len()));
        let Ok(Pair { kind, figma, native }) = render_pair(ctx, &webview, id, 1024.0, None) else {
            continue;
        };
        let (width, height) = figma.dimensions();
        let Offscreen { pixels: native, approximate_reason, under, .. } = native;
        let (matched, mean_error, diff) = compare(figma.as_raw(), &native, width, height, under);
        let matched_soft = compare(&blur(figma.as_raw(), width, height), &blur(&native, width, height), width, height, under).0;
        let _ = figma.save(dir.join(format!("{i:03}-figma.png")));
        if let Some(native) = image::RgbaImage::from_raw(width, height, native) {
            let _ = native.save(dir.join(format!("{i:03}-native.png")));
        }
        if let Some(diff) = image::RgbaImage::from_raw(width, height, diff) {
            let _ = diff.save(dir.join(format!("{i:03}-diff.png")));
        }
        done.insert(id.clone(), scores.len());
        scores.push(NodeScore { id: id.clone(), feature: feature.clone(), kind, width, height, matched, matched_soft, mean_error, approximate_reason });
    }
    let summarize = |scores: &[&NodeScore]| {
        let mut matched: Vec<f64> = scores.iter().map(|score| score.matched).collect();
        matched.sort_by(f64::total_cmp);
        let mean = matched.iter().sum::<f64>() / matched.len().max(1) as f64;
        let error = scores.iter().map(|score| score.mean_error).sum::<f64>() / scores.len().max(1) as f64;
        let mut soft: Vec<f64> = scores.iter().map(|score| score.matched_soft).collect();
        soft.sort_by(f64::total_cmp);
        json!({
            "nodes": scores.len(),
            "meanMatchedSoft": soft.iter().sum::<f64>() / soft.len().max(1) as f64,
            "medianMatchedSoft": percentile(&soft, 0.5),
            "meanMatched": mean,
            "medianMatched": percentile(&matched, 0.5),
            "atLeast99": matched.iter().filter(|&&m| m >= 0.99).count(),
            "atLeast95": matched.iter().filter(|&&m| m >= 0.95).count(),
            "meanError": error,
        })
    };
    let all: Vec<&NodeScore> = scores.iter().collect();
    let exact: Vec<&NodeScore> = scores.iter().filter(|score| score.approximate_reason.is_none()).collect();
    let mut features: Vec<&str> = scores.iter().filter_map(|score| score.feature.as_deref()).collect();
    features.sort_unstable();
    features.dedup();
    let by_feature: serde_json::Map<String, Value> = features
        .iter()
        .map(|&feature| {
            let these: Vec<&NodeScore> = scores.iter().filter(|score| score.feature.as_deref() == Some(feature)).collect();
            (feature.to_string(), summarize(&these))
        })
        .collect();
    let report = json!({
        "all": summarize(&all),
        "noApproximations": summarize(&exact),
        "byFeature": by_feature,
        "nodes": scores,
    });
    std::fs::write(dir.join("report.json"), serde_json::to_string_pretty(&report).unwrap()).map_err(|error| error.to_string())?;
    log::info!("native renderer parity: {}", report["all"]);
    set_status("Drawing");
    Ok(dir)
}

#[derive(serde::Deserialize)]
struct AuditSpec {
    view: View,
    /// A screenshot of Figma's page, a PNG at device pixels, and where its
    /// canvas is in it
    figma: String,
    crop: [u32; 4],
    name: String,
}


/// A difference found by `audit`, in pixels of the view
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Region {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    /// Absolute bounds of the same area
    world: [f32; 4],
    /// Pixels in it differing by more than `AUDIT_TOLERANCE`
    pixels: usize,
    mean_error: f64,
    max_error: i32,
    /// The nodes under its middle, from the top-level one down
    nodes: Vec<String>,
    image: String,
}

/// A pixel differs when a channel is off by more than this
const AUDIT_TOLERANCE: i32 = 6;

/// Draws the view a screenshot of Figma's canvas shows, at the same size,
/// compares the two, and writes both, where they differ, and each region
/// that differs, side by side, to a folder in Ligma's log folder. Returns
/// the report
fn audit(ctx: &Ctx, spec: &str) -> Result<Value, String> {
    let spec: AuditSpec = serde_json::from_str(spec).map_err(|error| error.to_string())?;
    let page = image::open(&spec.figma).map_err(|error| error.to_string())?.to_rgba8();
    let [cx, cy, cw, ch] = spec.crop;
    let cw = cw.min(page.width().saturating_sub(cx));
    let ch = ch.min(page.height().saturating_sub(cy));
    let figma = image::imageops::crop_imm(&page, cx, cy, cw, ch).to_image();
    let (width, height) = figma.dimensions();
    let mut view = spec.view;
    let px = view.zoom * view.dpr;
    view.w = width as f64 / px;
    view.h = height as f64 / px;
    let mut drawn = None;
    for _ in 0..120 {
        let (send, receive) = mpsc::channel();
        let _ = ctx.messages.send(Msg::Render { view: view.clone(), width, height, reply: send });
        drawn = receive.recv_timeout(Duration::from_secs(120)).ok().flatten();
        if drawn.as_ref().is_none_or(|(_, waiting)| *waiting == 0) {
            break;
        }
        sleep(500);
    }
    let (native, waiting) = drawn.ok_or("not drawn")?;
    let native = image::RgbaImage::from_raw(width, height, native).ok_or("bad size")?;
    let dir = report_dir(ctx, &format!("audit-{}", spec.name))?;
    let _ = figma.save(dir.join("figma.png"));
    let _ = native.save(dir.join("native.png"));

    // Worst channel difference per pixel
    let error: Vec<i32> = figma
        .pixels()
        .zip(native.pixels())
        .map(|(a, b)| (0..3).map(|c| (a[c] as i32 - b[c] as i32).abs()).max().unwrap_or(0))
        .collect();
    let mut diff = image::RgbaImage::new(width, height);
    for (i, pixel) in diff.pixels_mut().enumerate() {
        let (x, y) = (i as u32 % width, i as u32 / width);
        let grey = (figma.get_pixel(x, y).0.iter().take(3).map(|&v| v as u32).sum::<u32>() / 9 + 170) as u8;
        *pixel = if error[i] > AUDIT_TOLERANCE { image::Rgba([255, (255 - error[i].min(255)) as u8 / 2, 0, 255]) } else { image::Rgba([grey, grey, grey, 255]) };
    }
    let _ = diff.save(dir.join("diff.png"));

    // Blocks of 8 pixels with differences, joined into regions
    const BLOCK: u32 = 8;
    let (bw, bh) = (width.div_ceil(BLOCK), height.div_ceil(BLOCK));
    let mut bad = vec![false; (bw * bh) as usize];
    for by in 0..bh {
        for bx in 0..bw {
            let mut count = 0;
            for y in by * BLOCK..((by + 1) * BLOCK).min(height) {
                for x in bx * BLOCK..((bx + 1) * BLOCK).min(width) {
                    if error[(y * width + x) as usize] > AUDIT_TOLERANCE {
                        count += 1;
                    }
                }
            }
            bad[(by * bw + bx) as usize] = count >= 2;
        }
    }
    let mut seen = vec![false; bad.len()];
    let mut regions = Vec::new();
    for start in 0..bad.len() {
        if !bad[start] || seen[start] {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(block) = stack.pop() {
            let (bx, by) = (block as u32 % bw, block as u32 / bw);
            (x0, y0, x1, y1) = (x0.min(bx), y0.min(by), x1.max(bx), y1.max(by));
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let (nx, ny) = (bx as i32 + dx, by as i32 + dy);
                    if nx < 0 || ny < 0 || nx >= bw as i32 || ny >= bh as i32 {
                        continue;
                    }
                    let next = (ny as u32 * bw + nx as u32) as usize;
                    if bad[next] && !seen[next] {
                        seen[next] = true;
                        stack.push(next);
                    }
                }
            }
        }
        let (x, y) = (x0 * BLOCK, y0 * BLOCK);
        let (w, h) = (((x1 + 1) * BLOCK).min(width) - x, ((y1 + 1) * BLOCK).min(height) - y);
        let mut pixels = 0;
        let (mut sum, mut max) = (0i64, 0);
        for yy in y..y + h {
            for xx in x..x + w {
                let e = error[(yy * width + xx) as usize];
                if e > AUDIT_TOLERANCE {
                    pixels += 1;
                    sum += e as i64;
                    max = max.max(e);
                }
            }
        }
        regions.push((x, y, w, h, pixels, sum as f64 / pixels.max(1) as f64, max));
    }
    regions.sort_by_key(|region| std::cmp::Reverse(region.4));
    let world = |x: u32, y: u32| ((view.x + x as f64 / px) as f32, (view.y + y as f64 / px) as f32);
    let middles: Vec<(f32, f32)> = regions.iter().map(|&(x, y, w, h, ..)| world(x + w / 2, y + h / 2)).collect();
    let (send, receive) = mpsc::channel();
    let _ = ctx.messages.send(Msg::HitTest { points: middles, reply: send });
    let hits = receive.recv_timeout(Duration::from_secs(10)).unwrap_or_default();
    let mut found = Vec::new();
    for (i, &(x, y, w, h, pixels, mean_error, max_error)) in regions.iter().enumerate() {
        let image = if i < 40 {
            let name = format!("region-{i:02}.png");
            let pad = 24;
            let (cx, cy) = (x.saturating_sub(pad), y.saturating_sub(pad));
            let (cw, ch) = ((w + pad * 2).min(width - cx), (h + pad * 2).min(height - cy));
            let zoom = (480 / cw.max(ch)).clamp(1, 8);
            let mut strip = image::RgbaImage::from_pixel((cw * 3 + 8) * zoom, ch * zoom, image::Rgba([255, 0, 255, 255]));
            for (k, source) in [&figma, &native, &diff].into_iter().enumerate() {
                let crop = image::imageops::crop_imm(source, cx, cy, cw, ch).to_image();
                let crop = image::imageops::resize(&crop, cw * zoom, ch * zoom, image::imageops::FilterType::Nearest);
                image::imageops::replace(&mut strip, &crop, (k as u32 * (cw + 4) * zoom) as i64, 0);
            }
            let _ = strip.save(dir.join(&name));
            name
        } else {
            String::new()
        };
        let (wx, wy) = world(x, y);
        found.push(Region {
            x,
            y,
            width: w,
            height: h,
            world: [wx, wy, (w as f64 / px) as f32, (h as f64 / px) as f32],
            pixels,
            mean_error,
            max_error,
            nodes: hits.get(i).cloned().unwrap_or_default(),
            image,
        });
    }
    let total = (width * height) as f64;
    let differing = error.iter().filter(|&&e| e > AUDIT_TOLERANCE).count();
    let report = json!({
        "name": spec.name,
        "dir": dir.display().to_string(),
        "view": view,
        "width": width,
        "height": height,
        "matched": 1.0 - differing as f64 / total,
        "meanError": error.iter().map(|&e| e as f64).sum::<f64>() / total,
        "exact": error.iter().filter(|&&e| e == 0).count() as f64 / total,
        "imagesWaiting": waiting,
        "regions": found,
    });
    std::fs::write(dir.join("report.json"), serde_json::to_string_pretty(&report).unwrap()).map_err(|error| error.to_string())?;
    Ok(report)
}

/// `rgba` blurred by a 3 by 3 box
fn blur(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as i64, height as i64);
    let mut out = vec![0u8; rgba.len()];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            let mut n = 0;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (sx, sy) = (x + dx, y + dy);
                    if sx < 0 || sy < 0 || sx >= w || sy >= h {
                        continue;
                    }
                    let i = ((sy * w + sx) * 4) as usize;
                    for c in 0..4 {
                        sum[c] += rgba[i + c] as u32;
                    }
                    n += 1;
                }
            }
            let i = ((y * w + x) * 4) as usize;
            for c in 0..4 {
                out[i + c] = (sum[c] / n) as u8;
            }
        }
    }
    out
}

/// Pixels within this of each other on every channel count as matching
const TOLERANCE: i32 = 16;

/// Share of matching pixels, mean error per channel, and a difference image.
/// With `covered`, only pixels `a` covers count, left white in the image
fn compare(a: &[u8], b: &[u8], width: u32, height: u32, covered: bool) -> (f64, f64, Vec<u8>) {
    let pixels = (width * height) as usize;
    let mut counted = 0usize;
    let mut matched = 0usize;
    let mut total = 0u64;
    let mut diff = Vec::with_capacity(pixels * 4);
    // Over white, so transparency differences count as color differences
    let over_white = |p: &[u8], i: usize| -> [i32; 3] {
        let alpha = p[i + 3] as i32;
        [0, 1, 2].map(|c| (p[i + c] as i32 * alpha + 255 * (255 - alpha)) / 255)
    };
    for i in (0..pixels * 4).step_by(4) {
        if covered && a[i + 3] < 255 {
            diff.extend_from_slice(&[255, 255, 255, 255]);
            continue;
        }
        counted += 1;
        let (x, y) = (over_white(a, i), over_white(b, i));
        let d = [0, 1, 2].map(|c| (x[c] - y[c]).abs());
        let worst = d[0].max(d[1]).max(d[2]);
        if worst <= TOLERANCE {
            matched += 1;
        }
        total += (d[0] + d[1] + d[2]) as u64;
        let grey = ((x[0] + x[1] + x[2]) / 3 / 3 + 170) as u8;
        if worst <= TOLERANCE {
            diff.extend_from_slice(&[grey, grey, grey, 255]);
        } else {
            diff.extend_from_slice(&[255, (255 - worst.min(255)) as u8 / 2, 0, 255]);
        }
    }
    (matched as f64 / counted.max(1) as f64, total as f64 / (counted.max(1) * 3) as f64, diff)
}

/// Pans and zooms Figma's canvas for 6 seconds, timing Figma's frames and
/// GPU memory, then draws the same views natively as fast as it can
fn bench(ctx: &Ctx) -> Result<PathBuf, String> {
    let webview = current(ctx).ok_or("no file")?;
    set_status("Benchmark: Figma");
    let mut memory = GpuMemory::new();
    let before = memory.as_mut().map(GpuMemory::sample).unwrap_or_default();
    *ctx.recorded.lock().unwrap() = Some(Vec::new());
    *ctx.peak.lock().unwrap() = Some(before);
    ctx.memory.tell();
    stats().lock().unwrap().log = Some(Vec::new());
    let figma = job(&webview, "bench(6000)", Duration::from_secs(60));
    let views = ctx.recorded.lock().unwrap().take().unwrap_or_default();
    let peak = ctx.peak.lock().unwrap().take().unwrap_or_default();
    let following = stats().lock().unwrap().log.take().unwrap_or_default();
    let figma: Value = serde_json::from_str(&figma?).map_err(|error| error.to_string())?;
    let mut intervals: Vec<f64> = serde_json::from_value(figma["intervals"].clone()).unwrap_or_default();
    intervals.sort_by(f64::total_cmp);

    set_status("Benchmark: native");
    let (send, receive) = mpsc::channel();
    let _ = ctx.messages.send(Msg::Replay { views: views.clone(), reply: send });
    let replay = receive.recv_timeout(Duration::from_secs(300)).map_err(|_| "the renderer didn't answer")?;
    let mut cold: Vec<f64> = replay.iter().map(|&(cold, _)| cold).collect();
    let mut warm: Vec<f64> = replay.iter().map(|&(_, warm)| warm).collect();
    cold.sort_by(f64::total_cmp);
    warm.sort_by(f64::total_cmp);
    let after = memory.as_mut().map(GpuMemory::sample).unwrap_or_default();
    let mut following_sorted = following.clone();
    following_sorted.sort_by(f64::total_cmp);

    let summary = |sorted: &[f64]| {
        json!({
            "frames": sorted.len(),
            "mean": sorted.iter().sum::<f64>() / sorted.len().max(1) as f64,
            "p50": percentile(sorted, 0.5),
            "p95": percentile(sorted, 0.95),
            "p99": percentile(sorted, 0.99),
            "max": sorted.last().copied().unwrap_or(0.0),
        })
    };
    let s = stats().lock().unwrap().clone();
    let report = json!({
        "figmaFrameIntervalsMs": summary(&intervals),
        "figmaLongFrames": intervals.iter().filter(|&&ms| ms > 25.0).count(),
        "nativeReplayColdFrameMs": summary(&cold),
        "nativeReplayWarmFrameMs": summary(&warm),
        "replaySize": views.first().map(|view| [(view.cw * view.dpr).round(), (view.ch * view.dpr).round()]),
        "nativeFollowingFrameMs": summary(&following_sorted),
        "viewsRecorded": views.len(),
        "vramBytes": {
            "before": before,
            "peakDuringFigmaPan": peak,
            "after": after,
        },
        "scene": {
            "nodes": s.nodes,
            "lastFrame": { "native": s.native, "approximate": s.approximate, "skipped": s.skipped },
            "images": s.images,
            "imageBytes": s.image_bytes,
            "tiles": s.tiles,
            "tileBytes": s.tile_bytes,
            "skiaCacheBytes": s.cache_bytes,
            "firstBatchMs": s.first_batch_ms,
            "snapshotMs": s.snapshot_ms,
            "transferMs": s.transfer_ms,
            "parseMs": s.parse_ms,
            "snapshotBytes": s.snapshot_bytes,
        },
        "adapter": s.adapter,
        "windowViews": views.first(),
    });
    let dir = report_dir(ctx, "bench")?;
    std::fs::write(dir.join("report.json"), serde_json::to_string_pretty(&report).unwrap()).map_err(|error| error.to_string())?;
    log::info!("native renderer bench: {report}");
    set_status("Drawing");
    Ok(dir)
}

fn autorun(ctx: &Arc<Ctx>) {
    ctx.busy.store(true, Ordering::Relaxed);
    let parity = parity(ctx, 60);
    let bench = bench(ctx);
    ctx.busy.store(false, Ordering::Relaxed);
    let summary = json!({
        "parity": parity.map(|path| path.display().to_string()).map_err(|error| error.to_string()),
        "bench": bench.map(|path| path.display().to_string()).map_err(|error| error.to_string()),
    });
    if let Ok(dir) = ctx.app.path().app_log_dir() {
        let _ = std::fs::write(dir.join("native-renderer").join("autorun.json"), summary.to_string());
    }
    log::info!("native renderer autorun: {summary}");
}

/// Traced: where the pointer is as Windows has it, each time it moves, and
/// how long the main thread takes to answer when it's slow, which holds up
/// input to the tab, to tell where input that comes late is held up
#[cfg(windows)]
fn probe_input(app: &AppHandle) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    static STARTED: AtomicBool = AtomicBool::new(false);
    if !super::render::tracing() || STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let _ = std::thread::Builder::new().name("native-input-probe".into()).spawn(|| {
        let mut last = POINT::default();
        loop {
            let mut at = POINT::default();
            if unsafe { GetCursorPos(&mut at) }.is_ok() && (at.x, at.y) != (last.x, last.y) {
                last = at;
                super::render::trace(|| format!("cursor {},{} at={:.2}", at.x, at.y, super::render::since_epoch_ms()));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    let app = app.clone();
    let _ = std::thread::Builder::new().name("native-main-probe".into()).spawn(move || loop {
        let asked = Instant::now();
        let (answer, answered) = std::sync::mpsc::channel();
        if app.run_on_main_thread(move || { let _ = answer.send(()); }).is_err() {
            return;
        }
        let _ = answered.recv();
        let took = asked.elapsed().as_secs_f64() * 1000.0;
        if took > 8.0 {
            super::render::trace(|| format!("main thread answered {took:.1}ms late at={:.2}", super::render::since_epoch_ms()));
        }
        std::thread::sleep(Duration::from_millis(5));
    });
}

#[cfg(test)]
mod ring {
    use super::*;

    /// A ring as page_hook.js fills it, `ring` there, a part at a time
    struct Ring {
        memory: Vec<u64>,
        capacity: usize,
    }

    impl Ring {
        fn new(capacity: usize) -> Ring {
            Ring { memory: vec![0; (RING_HEADER + capacity) / 8], capacity }
        }

        fn base(&mut self) -> *mut u8 {
            self.memory.as_mut_ptr() as *mut u8
        }

        fn write(&mut self, bytes: &[u8], flags: u32) {
            let capacity = self.capacity;
            let base = self.base();
            unsafe {
                let written = base as *mut f64;
                let mut at = *written as usize % capacity;
                if capacity - at < bytes.len() + 8 {
                    if capacity - at >= 8 {
                        *(base.add(RING_HEADER + at) as *mut u32) = RING_WRAP;
                    }
                    *written += (capacity - at) as f64;
                    at = 0;
                }
                *(base.add(RING_HEADER + at) as *mut u32) = bytes.len() as u32;
                *(base.add(RING_HEADER + at + 4) as *mut u32) = flags;
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), base.add(RING_HEADER + at + 8), bytes.len());
                *written += (8 + bytes.len().div_ceil(8) * 8) as f64;
            }
        }
    }

    #[test]
    fn room_for_a_scene_in_parts_is_made_once() {
        let scene: Vec<u8> = (0..10_000_001u32).map(|i| (i % 251) as u8).collect();
        let mut ring = Ring::new(3 << 20);
        let (mut partial, mut rooms, mut whole) = (None, Vec::new(), Vec::new());
        let parts = scene.chunks(1_500_000).count();
        for (i, part) in scene.chunks(1_500_000).enumerate() {
            let mut flags = if i + 1 < parts { RING_MORE } else { 0 } | if i > 0 { RING_REST } else { 0 };
            if i == 0 {
                flags |= (scene.len().div_ceil(1024) as u32) << RING_LENGTH;
            }
            ring.write(part, flags);
            let (base, capacity) = (ring.base(), ring.capacity as u64);
            assert!(take_parts(base, capacity, &mut partial, |part| if let Part::Frame(body) = part { whole.push(body) }));
            rooms.extend(partial.as_ref().map(Vec::capacity));
        }
        assert!(whole.len() == 1 && whole[0] == scene, "the scene isn't as it was sent");
        rooms.dedup();
        assert_eq!(rooms, [scene.len().div_ceil(1024) * 1024], "room made as its parts came");
    }

    #[test]
    fn opened_again_till_it_is() {
        for (fails, waits) in [(0, vec![]), (2, vec![1000, 2000]), (9, vec![1000, 2000, 4000, 8000, 16000])] {
            let (mut asked, mut waited) = (0, Vec::new());
            let open = || {
                asked += 1;
                if asked > fails { Ok(()) } else { Err("out of memory".into()) }
            };
            open_at_last(open, |ms| waited.push(ms));
            assert_eq!((asked, waited), (waits.len() + 1, waits));
        }
    }

    /// One that couldn't start leaves another started meanwhile alone
    #[test]
    fn only_its_own_is_let_go_of() {
        let (first, second) = (Arc::new(1), Arc::new(1));
        let slot = Mutex::new(Some(second.clone()));
        assert!(!take_own(&slot, &first) && slot.lock().unwrap().is_some());
        assert!(take_own(&slot, &second) && slot.lock().unwrap().is_none());
        assert!(!take_own(&slot, &second));
    }

    /// A tab with no canvas, as a prototype's, isn't asked about for good as
    /// often as a file that's opening was
    #[test]
    fn a_tab_with_no_frames_is_seldom_asked_about() {
        for waits in [Waits::Told, Waits::Loads, Waits::Untold] {
            let (mut told, mut asked) = (Duration::ZERO, 0);
            while told < Duration::from_secs(600) {
                told += look_again(told, waits);
                asked += 1;
            }
            assert!(asked < 2500, "asked {asked} times in 10 minutes");
        }
        // Ligma's told once it has some, and again as it's loaded again
        let mut ring = Ring::new(4096);
        let (base, mut before) = (ring.base(), 0.0);
        let mut says = |number: f64| {
            unsafe { *(base as *mut f64).add(READY) = number };
            [now_ready(base, &mut before), now_ready(base, &mut before)]
        };
        assert_eq!([says(0.0), says(1700000000001.0), says(1700000005001.5)], [[false, false], [true, false], [true, false]]);
    }

    #[test]
    fn small_frames_and_marks_come_as_they_were_sent() {
        let mut ring = Ring::new(4096);
        let mut partial = None;
        for i in 0..500usize {
            let frame = vec![i as u8; i * 7 % 900];
            ring.write(&frame, 0);
            let mark: Vec<u8> = [i as f64, 2.5, 1.0].iter().flat_map(|double| double.to_le_bytes()).collect();
            ring.write(&mark, RING_DRAWN);
            let (base, capacity) = (ring.base(), ring.capacity as u64);
            let mut came = Vec::new();
            assert!(take_parts(base, capacity, &mut partial, |part| came.push(part)));
            assert!(matches!(&came[..], [Part::Frame(body), Part::Drew(seq, at, true)] if *body == frame && body.capacity() < frame.len() + 16 && (*seq, *at) == (i as u64, 2.5)));
            assert!(!take_parts(base, capacity, &mut partial, |_| panic!("nothing was sent")));
        }
    }
}

#[cfg(test)]
mod other_tabs {
    use super::*;

    /// A canvas Figma's renderer leaves to Ligma is Figma's again wherever
    /// it's shown and Ligma doesn't draw it
    #[test]
    fn shown_elsewhere_are_let_go_of() {
        let parked = ["parked".to_string(), "other".to_string()];
        let left = |framing, active, shown: &[&str]| left_showing(framing, &parked, active, |tab| shown.contains(&tab));
        let none: [&str; 0] = [];
        // Drawn, with the others hidden
        assert_eq!(left(Some("drawn"), Some("drawn"), &["drawn"]), none);
        // In a split whose other half, a FigJam file, is focused, or moved to
        // another window with Home left
        assert_eq!(left(Some("drawn"), None, &["drawn", "board"]), ["drawn"]);
        // One hidden before, moved to a window of its own beside it
        assert_eq!(left(Some("drawn"), Some("drawn"), &["drawn", "parked"]), ["parked"]);
        // Hidden behind Home, it carries on from where it was
        assert_eq!(left(Some("drawn"), None, &["home"]), none);
        // Parked and about to be drawn again
        assert_eq!(left(Some("drawn"), Some("parked"), &["parked"]), none);
    }

    /// The renderer stopping isn't held up by a page that's busy, and its
    /// tab's known to have been handed back by then
    #[test]
    fn stopped_while_a_page_is_asked() {
        let list = Mutex::new(vec!["before"]);
        let is = |tab: &&str| *tab == "asked";
        assert_eq!(ask_as_listed(&list, "asked", is, || list.try_lock().is_ok()), (true, true));
        let (handed_back, kept) = ask_as_listed(&list, "asked", is, || list.try_lock().map(|mut list| std::mem::take(&mut *list).len()).ok());
        assert_eq!((handed_back, kept), (Some(3), false));
    }

    /// A page that's busy isn't waited for once another tab's shown
    #[test]
    fn busy_page_left() {
        let (send, receive) = mpsc::channel();
        let began = Instant::now();
        assert_eq!(answer(&receive, Duration::from_secs(5), || began.elapsed() < Duration::from_millis(120)), None);
        assert!(began.elapsed() < Duration::from_secs(1), "waited {:?}", began.elapsed());
        assert_eq!(answer(&receive, Duration::from_millis(80), || true), None);
        send.send(1).unwrap();
        assert_eq!(answer(&receive, Duration::from_secs(5), || false), Some(1));
        drop(send);
        assert_eq!(answer(&receive, Duration::from_secs(5), || true), None);
    }
}

#[cfg(test)]
mod handed_over {
    use super::*;

    /// What the page handed over that no one asks for goes with nothing more
    /// coming, and not before
    #[test]
    fn unasked_for() {
        let pushed = Pushed { secret: String::new(), bodies: Mutex::default(), arrived: Condvar::new(), tabs: Mutex::default() };
        pushed.put("iimage", vec![0; 1000]);
        pushed.put("job", vec![0; 1000]);
        let held = |after: u64| {
            pushed.tidy(Instant::now() + Duration::from_secs(after));
            pushed.bodies.lock().unwrap().waiting.values().map(|(_, body)| body.len()).sum::<usize>()
        };
        assert_eq!([held(15), held(25), held(125)], [2000, 1000, 0]);
    }

    /// Nor is what comes once the renderer's off
    #[test]
    fn come_once_off() {
        pushed().put("ilate", vec![0; 1000]);
        frames().put("late", vec![0; 1000]);
        let_go_if_off();
        assert!(pushed().bodies.lock().unwrap().waiting.is_empty() && frames().waiting.lock().unwrap().is_empty());
    }

    /// An image comes in parts through shared memory whole, whichever part
    /// comes first and beside others, and one whose rest never comes goes
    #[test]
    fn in_parts() {
        let pushed = Pushed { secret: String::new(), bodies: Mutex::default(), arrived: Condvar::new(), tabs: Mutex::default() };
        let image: Vec<u8> = (0..SLOT_BYTES * 2 + 7).map(|at| (at % 251) as u8).collect();
        let mut shared = vec![0; IMAGE_BYTES];
        let mut part = |slot: usize, start: usize, key: &str| {
            let of = &image[start..image.len().min(start + SLOT_BYTES)];
            shared[slot * SLOT_BYTES..][..of.len()].copy_from_slice(of);
            assert!(pushed.put_part(&format!("{slot}-{start}-{}-{}-{key}", of.len(), image.len()), &shared));
        };
        part(3, SLOT_BYTES * 2, "iimage");
        part(1, SLOT_BYTES, "kjob-1");
        part(1, 0, "iimage");
        // Kept while they still come, however long ago the first did
        pushed.bodies.lock().unwrap().partly.get_mut("iimage").unwrap().0 -= Duration::from_secs(15);
        part(2, 0, "iimage");
        pushed.tidy(Instant::now() + Duration::from_secs(10));
        assert!(pushed.wait("iimage", Instant::now()).is_none(), "handed over with a part missing");
        part(0, SLOT_BYTES, "iimage");
        assert!(pushed.wait("iimage", Instant::now()).is_some_and(|body| body == image));
        assert_eq!(pushed.bodies.lock().unwrap().partly.len(), 1);
        pushed.tidy(Instant::now() + Duration::from_secs(25));
        assert!(pushed.bodies.lock().unwrap().partly.is_empty(), "the one that's never whole is kept");
        // What isn't there isn't read
        for wrong in ["4-0-10-10-iimage", "0-0-600000-600000-iimage", "0-5-10-10-iimage", "0-0-10", "-1-0-10-10-iimage"] {
            assert!(!pushed.put_part(wrong, &shared), "{wrong}");
        }
        assert!(pushed.wait("iimage", Instant::now()).is_none());
    }
}

#[cfg(test)]
mod originals {
    use super::*;

    /// A folder of the test's own to stand for the one of all temporary
    /// files
    fn root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("ligma-test-{}-{name}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        root
    }

    fn files(dir: &std::path::Path) -> Vec<String> {
        let mut files: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
        files.sort();
        files
    }

    /// Has `link` lead to folder `to`, as anyone can without being asked
    fn link(link: &std::path::Path, to: &std::path::Path) {
        let made = std::process::Command::new("cmd").arg("/c").arg("mklink").arg("/j").arg(link).arg(to).output().unwrap();
        assert!(made.status.success(), "{made:?}");
    }

    /// Images on disk that only closed files have go past a limit, those of
    /// the one closed longest ago first, and the whole folder as Ligma quits,
    /// and nothing links lead to
    #[test]
    fn go_with_their_files() {
        let root = root("originals");
        let outside = root.join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("kept"), "kept").unwrap();
        // A running Ligma's, those of ones that crashed, and what's named
        // much the same
        for name in ["ligma-originals-1", "ligma-originals-2", "ligma-originals-mine"] {
            std::fs::create_dir(root.join(name)).unwrap();
            std::fs::write(root.join(name).join("image"), name).unwrap();
        }
        link(&root.join("ligma-originals-2").join("link"), &outside);
        link(&root.join("ligma-originals-3"), &outside);
        let dir = make_originals(&root, &[1]).unwrap();
        assert_eq!(files(&root), ["ligma-originals-1", "ligma-originals-3", &dir.file_name().unwrap().to_string_lossy(), "ligma-originals-mine", "outside"].map(String::from).into_iter().collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>());
        assert_eq!(files(&outside), ["kept"], "what a link leads to was removed");

        ORIGINALS.set(Some(dir.clone())).unwrap();
        let open = |files: &[&str]| files.iter().map(|file| file.to_string()).collect::<HashSet<_>>();
        let image = image::RgbaImage::new(4, 4);
        for (file, hash) in [("first", "a1"), ("first", "b2"), ("second", "b2"), ("second", "c3"), ("third", "d4")] {
            used_by(hash, file.into());
            spill(hash, hash.as_bytes());
            keep_small(&small_path(hash).unwrap(), &image, (4, 4), 0);
        }
        let each = original_bytes("a1");
        assert_eq!((each, files(&dir).len()), (2 + 4 * 4 * 4, 8));
        // What's had of each without asking the page
        let had = || ["a1", "b2", "c3", "d4"].into_iter().filter(|hash| unspill(hash).as_deref() == Some(hash.as_bytes()) && small_path(hash).is_some_and(|path| from_small(&path, 4.0, None).is_some())).collect::<Vec<_>>();
        let start = Instant::now();
        let at = |minutes: u64| start + Duration::from_secs(minutes * 60);
        let_go_of_closed(&open(&["first", "second", "third"]), at(0), each * 2);
        let_go_of_closed(&open(&["second", "third"]), at(1), each * 2);
        let_go_of_closed(&open(&["second"]), at(2), each * 2);
        let_go_of_closed(&open(&["second"]), at(600), each * 2);
        assert_eq!(had(), ["a1", "b2", "c3", "d4"], "a file opened again within the limit would ask for these again");
        let_go_of_closed(&open(&["first", "second"]), at(601), each * 2);
        let_go_of_closed(&open(&["second"]), at(602), each * 2 - 1);
        assert_eq!((had(), files(&dir).len()), (vec!["a1", "b2", "c3"], 6), "those of the file closed longest ago go first");
        let_go_of_closed(&open(&["first", "second"]), at(603), 0);
        let_go_of_closed(&open(&["second"]), at(604), 0);
        assert_eq!((had(), files(&dir).len()), (vec!["b2", "c3"], 4), "those of open files stay");
        // Opened again later, it's kept again
        used_by("a1", "first".into());
        spill("a1", b"a1");
        assert_eq!(unspill("a1"), Some(b"a1".to_vec()));

        link(&dir.join("link"), &outside);
        remove_originals();
        assert!(!dir.exists(), "left as Ligma quit");
        assert_eq!(files(&outside), ["kept"], "what a link leads to was removed");
        spill("e5", b"e5");
        assert!(!dir.exists() && unspill("e5").is_none(), "made again as Ligma quit");
        std::fs::remove_dir(root.join("ligma-originals-3")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[cfg(test)]
mod small_copies {
    use super::*;

    fn pixels(img: &Img) -> Vec<u8> {
        img.image.peek_pixels().and_then(|pixels| pixels.bytes().map(<[u8]>::to_vec)).expect("raster pixels")
    }

    /// Had from its small copy, an image is what decoding it again makes
    fn check(bytes: &[u8], first: f64, name: &str) {
        let path = std::env::temp_dir().join(format!("ligma-small-copy-test-{}-{name}", std::process::id()));
        ready_keeping(bytes, first, None, Some(&path), None).unwrap();
        let mut served = 0;
        for width in [900.0, 500.0, 300.0, 200.0, 150.0, 100.0, 60.0, 30.0, 10.0, 1.0] {
            let (whole, _) = ready(bytes, width, None).unwrap();
            if let Some((small, _)) = from_small(&path, width, None) {
                served += 1;
                assert_eq!((small.image.width(), small.image.height(), small.original), (whole.image.width(), whole.image.height(), whole.original), "{name} at {width}");
                assert!(pixels(&small) == pixels(&whole), "{name} at {width} drawn otherwise from its small copy");
            }
        }
        let _ = std::fs::remove_file(small_at(&path).unwrap().0);
        assert!(served >= 4, "{name}: only {served} sizes had from the copy");
    }

    #[test]
    fn same_as_decoded_again() {
        let (w, h) = (1500, 900);
        let rgba = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x * 7 + y * 3) as u8, (x ^ y) as u8, (x * y / 97) as u8, if (x / 40 + y / 40) % 3 == 0 { 0 } else { (x / 6) as u8 | 1 }]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(rgba.clone()).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        check(&png, 150.0, "png");
        let rgb = image::DynamicImage::ImageRgba8(rgba).to_rgb8();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90).encode_image(&rgb).unwrap();
        check(&jpeg, 60.0, "jpeg");
    }

    /// However its sides halve, a JPEG comes as big as it's taken in at: one
    /// of any other size is turned down as asked for before the last
    #[test]
    fn as_big_as_asked_for() {
        for (w, h) in [(1023, 701), (1250, 833), (701, 1366), (2000, 1500), (2, 1000), (1200, 3), (1, 700)] {
            let mut jpeg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode_image(&image::RgbImage::from_fn(w, h, |x, y| image::Rgb([x as u8, y as u8, 90]))).unwrap();
            for width in [1.0, 0.5, 0.25, 0.12, 0.06, 0.02].map(|by| w as f64 * by) {
                let (img, _) = ready(&jpeg, width, None).unwrap();
                assert_eq!(img.image.width().max(img.image.height()) as u32, fitted((w, h), width), "{w} by {h} had {width} wide");
            }
        }
    }

    /// Nor does it take more than it is, which it would for as long as it's
    /// kept
    #[test]
    fn no_more_than_its_pixels() {
        for (w, h) in [(1023, 701), (2000, 1500)] {
            let image = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([x as u8, y as u8, 90]));
            let (mut color, mut gray) = (Vec::new(), Vec::new());
            image::codecs::jpeg::JpegEncoder::new(&mut color).encode_image(&image).unwrap();
            image::codecs::jpeg::JpegEncoder::new(&mut gray).encode_image(&image::DynamicImage::ImageRgb8(image).to_luma8()).unwrap();
            for (jpeg, width) in [&color, &gray].into_iter().flat_map(|jpeg| [600.0, 300.0, 150.0].map(|width| (jpeg, width))) {
                let (image, ..) = decode(jpeg, width).unwrap();
                let (w, h) = image.dimensions();
                assert_eq!(image.into_raw().capacity(), w as usize * h as usize * 4, "{w} by {h}");
            }
        }
    }

    /// A decoded image is never held twice over, tens of MB for a big one
    #[test]
    fn decoded_held_once() {
        let decoded = image::RgbaImage::from_pixel(64, 48, image::Rgba([200, 100, 50, 128]));
        let at = decoded.as_ptr() as usize;
        let image = premultiplied(decoded).unwrap();
        assert_eq!(image.peek_pixels().unwrap().addr() as usize, at, "copied to hand it to Skia");
    }

    /// Figma's renderer draws a tab whose scenes can't be read one after the
    /// other, however many come whole in between, and none that has one now
    /// and then, or that's only slow to send the scene
    #[test]
    fn unreadable_scenes_given_up() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let after = |every: u64, failed: fn(u64) -> bool| {
            let mut resyncs = Resyncs::default();
            (0..2000).step_by(every as usize).find(|&seconds| {
                resyncs.failed |= failed(seconds);
                resyncs.given_up(at(seconds))
            })
        };
        assert_eq!(after(1, |_| true), Some(10), "each second's");
        assert_eq!(after(8, |_| true), Some(32), "each of a large file's");
        assert_eq!(after(1, |seconds| seconds < 5), None, "till the schema's there");
        assert_eq!(after(40, |_| true), None, "one now and then");
        assert_eq!(after(1, |_| false), None, "none, but slow to come");
    }

    /// Asked for while it's being fetched, an image waits for that, and is
    /// fetched again only where it needs it bigger
    #[test]
    fn fetched_once_at_a_time() {
        let requests = super::super::render::Requests::default();
        let ask = |width: f64| requests.send(Request { key: "image".into(), width, at: None, tab: Some("tab".into()) });
        let take = || requests.take(Duration::ZERO).map(|request| request.width);
        ask(300.0);
        assert_eq!(take(), Some(300.0));
        ask(310.0);
        assert_eq!(take(), None, "fetched twice at once");
        requests.fetched("image", 300.0, Some((1600, 900)));
        assert_eq!(take(), None, "fetched again for the same size");
        ask(300.0);
        assert_eq!(take(), None, "fetched again before the first was taken in");
        requests.taken_in("image");
        ask(300.0);
        assert_eq!(take(), Some(300.0), "asked for since");
        ask(900.0);
        requests.fetched("image", 300.0, Some((1600, 900)));
        assert_eq!(take(), Some(900.0), "needed bigger");
        ask(910.0);
        requests.fetched("image", 900.0, None);
        assert_eq!(take(), Some(910.0), "couldn't be had");
        requests.fetched("image", 910.0, None);
        requests.taken_in("image");
        ask(900.0);
        ask(300.0);
        assert_eq!(take(), Some(300.0), "made smaller before it was taken");
        requests.fetched("image", 300.0, None);
        requests.ask_of(Some("another"));
        ask(300.0);
        assert_eq!(take(), None, "asked of another tab's page");
        requests.ask_of(None);
        assert_eq!(take(), None, "asked of no page");
        requests.ask_of(Some("tab"));
        assert_eq!(take(), Some(300.0), "not asked of its tab's page once that's there");
    }
}
