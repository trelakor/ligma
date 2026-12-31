//! The renderer with no window: the thread that draws, as the app runs it,
//! fed frames Figma sent as they were recorded, and what it would show

use crate::native_renderer::fast::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::super::super::adjust::Adjust;
use super::super::super::draw::Img;
use super::super::super::effects;
use super::super::super::overlay::Overlay;
use super::super::super::present::{cover, Canvas, Device, Hub, Presented, Screen};
use super::super::super::rt::Schema;
use super::super::super::run;
use super::super::super::shader_cache::SLOW;
use super::super::super::tree::{self, Frame};
use super::super::View;
use super::super::{Gpu, Msg, Painter, Requests, DRAWN_IN_TEST, EFFECT, EFFECTS_RUN, MADE_SMALLER, TILES_DRAWN, WORK};
use super::picture::Picture;
use super::zooming::COMING;

/// What scripts/visual/capture.py recorded
pub struct Fixture {
    pub meta: Value,
    pub frames: Vec<Vec<u8>>,
    images: HashMap<String, Vec<u8>>,
    /// Custom effects' code, by name
    code: HashMap<String, String>,
}

/// How much of an image's hash its copies in other files have too
pub const COPY_OF: usize = 32;

impl Fixture {
    /// Device pixels a CSS pixel where it was recorded, which Figma's own
    /// pictures of it are drawn at, as its checkerboard's squares are sized
    /// by the zoom in CSS pixels
    pub fn dpr(&self) -> f64 {
        let body = self.frames.first();
        let header = body.and_then(|body| Some(serde_json::from_slice::<Value>(body.get(4..4 + u32::from_le_bytes(body.get(..4)?.try_into().ok()?) as usize)?).ok()?));
        header.and_then(|header| header["dpr"].as_f64()).filter(|dpr| dpr.is_finite() && *dpr > 0.0).unwrap_or(1.0)
    }

    pub fn open(path: &Path) -> Arc<Fixture> {
        use std::io::Read;
        let file = std::fs::File::open(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let mut zip = zip::ZipArchive::new(file).unwrap();
        let mut fixture = Fixture { meta: Value::Null, frames: Vec::new(), images: HashMap::default(), code: HashMap::default() };
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).unwrap();
            let name = entry.name().to_string();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            match name.split_once('/') {
                Some(("images", hash)) => drop(fixture.images.insert(hash.to_string(), bytes)),
                Some(("code", id)) => drop(fixture.code.insert(id.to_string(), String::from_utf8(bytes).unwrap())),
                _ if name == "meta.json" => fixture.meta = serde_json::from_slice(&bytes).unwrap(),
                _ => {
                    let mut at = 0;
                    while at < bytes.len() {
                        let length = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
                        fixture.frames.push(bytes[at + 4..at + 4 + length].to_vec());
                        at += 4 + length;
                    }
                }
            }
        }
        // What the frames are written in, as the tab hands it over
        let schema = path.ancestors().nth(2).unwrap().join(format!("schemas/{}.bkiwi", fixture.meta["schema"].as_str().unwrap()));
        Schema::use_live(&std::fs::read(schema).unwrap()).expect("a schema that can be read");
        Arc::new(fixture)
    }

    /// With `others`' images and effects' code too, as with tabs of all of
    /// them open
    pub fn with(&self, others: &[Arc<Fixture>]) -> Arc<Fixture> {
        let (mut images, mut code) = (self.images.clone(), self.code.clone());
        for other in others {
            images.extend(other.images.clone());
            code.extend(other.code.clone());
        }
        Arc::new(Fixture { meta: self.meta.clone(), frames: self.frames.clone(), images, code })
    }

    /// Image `hash`, or the one it's another file's copy of, see
    /// `Page::another`
    pub fn image(&self, hash: &str) -> Option<&Vec<u8>> {
        let copied = || hash.get(..COPY_OF).and_then(|of| self.images.iter().find(|(key, _)| key.starts_with(of)));
        self.images.get(hash).or_else(|| copied().map(|(_, bytes)| bytes))
    }

    /// Its images' hashes
    pub fn hashes(&self) -> impl Iterator<Item = &String> {
        self.images.keys()
    }

    /// Its images' bytes, biggest first
    pub fn images(&self) -> Vec<&[u8]> {
        let mut images: Vec<&[u8]> = self.images.values().map(|bytes| &bytes[..]).collect();
        images.sort_by_key(|bytes| std::cmp::Reverse(bytes.len()));
        images
    }

    /// Bytes it takes
    pub fn size(&self) -> usize {
        self.frames.iter().chain(self.images.values()).map(Vec::capacity).sum()
    }

    /// Its images as JPEGs `longest` pixels on their longer side
    pub fn jpegs(&self, longest: u32) -> Fixture {
        let resized = |bytes: &Vec<u8>| {
            let image = image::load_from_memory(bytes).unwrap().resize(longest, longest, image::imageops::FilterType::Triangle).to_rgb8();
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95).encode_image(&image).unwrap();
            out
        };
        Fixture { meta: Value::Null, frames: Vec::new(), images: self.images.iter().map(|(hash, bytes)| (hash.clone(), resized(bytes))).collect(), code: HashMap::default() }
    }

    /// With `other` in place of each image `which` is true of
    pub fn with_image(&self, which: impl Fn(&[u8]) -> bool, other: &[u8]) -> Fixture {
        let images = self.images.iter().map(|(hash, bytes)| (hash.clone(), if which(bytes) { other.to_vec() } else { bytes.clone() })).collect();
        Fixture { meta: self.meta.clone(), frames: self.frames.clone(), images, code: self.code.clone() }
    }

    /// With its images `by` times as big, shown the same size
    pub fn enlarged(&self, by: u32) -> Fixture {
        let enlarged = |bytes: &Vec<u8>| {
            let image = image::load_from_memory(bytes).unwrap();
            let mut out = Vec::new();
            image.resize_exact(image.width() * by, image.height() * by, image::imageops::FilterType::Triangle).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
            out
        };
        Fixture { meta: Value::Null, frames: Vec::new(), images: self.images.iter().map(|(hash, bytes)| (hash.clone(), enlarged(bytes))).collect(), code: HashMap::default() }
    }
}

pub fn header(body: &[u8]) -> Value {
    let length = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
    serde_json::from_slice(&body[4..4 + length]).unwrap()
}

/// `body` with another header
fn headed(body: &[u8], header: &Value) -> Vec<u8> {
    let length = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
    let json = serde_json::to_vec(header).unwrap();
    [&(json.len() as u32).to_le_bytes()[..], &json, &body[4 + length..]].concat()
}

/// Where the canvas is looked at: what's at the corner of the picture, in
/// units, pixels a unit, the picture's size in pixels, and device pixels a
/// CSS pixel
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    pub size: (u32, u32),
    pub dpr: f64,
}

impl Look {
    pub fn put(&self, header: &mut Value) {
        for (name, value) in [("ox", -self.x * self.scale), ("oy", -self.y * self.scale), ("scale", self.scale), ("dpr", self.dpr), ("cw", self.size.0 as f64 / self.dpr), ("ch", self.size.1 as f64 / self.dpr)] {
            header[name] = value.into();
        }
    }

    pub fn new(x: f64, y: f64, scale: f64, size: (u32, u32)) -> Look {
        Look { x, y, scale, size, dpr: 1.0 }
    }

    /// From the nearest whole pixel, which tiles are drawn from
    pub fn on_pixels(self) -> Look {
        Look { x: (self.x * self.scale).round() / self.scale, y: (self.y * self.scale).round() / self.scale, ..self }
    }

    /// Moved by this many pixels
    pub fn moved(self, x: f64, y: f64) -> Look {
        Look { x: self.x + x / self.scale, y: self.y + y / self.scale, ..self }
    }

    /// Where in the scene `place` of its picture is, left, top, width and
    /// height
    fn area(self, [x, y, w, h]: &[f64; 4]) -> skia_safe::Rect {
        skia_safe::Rect::from_xywh((self.x + x / self.scale) as f32, (self.y + y / self.scale) as f32, (w / self.scale) as f32, (h / self.scale) as f32)
    }

    /// At another zoom, the middle where it was
    pub fn zoomed(self, scale: f64) -> Look {
        let half = |size: u32| size as f64 / 2.0;
        let (x, y) = (self.x + half(self.size.0) / self.scale, self.y + half(self.size.1) / self.scale);
        Look { x: x - half(self.size.0) / scale, y: y - half(self.size.1) / scale, scale, ..self }
    }
}

/// Images and how they come, as from the tab
pub struct Images {
    fixture: Mutex<Arc<Fixture>>,
    pub requests: Arc<Requests>,
    busy: AtomicUsize,
    /// None come while it's held, and those of `lost` never do
    held: Mutex<bool>,
    let_go: Condvar,
    pub lost: Mutex<bool>,
    /// Asked for and not in the fixture
    pub missing: Mutex<Vec<String>>,
    /// How many have been asked for
    pub asked: AtomicUsize,
    stop: AtomicBool,
}

impl Images {
    pub fn idle(&self) -> bool {
        *self.held.lock().unwrap() || (self.busy.load(Ordering::SeqCst) == 0 && self.requests.queue.lock().unwrap().is_empty())
    }

    pub fn hold(&self, held: bool) {
        *self.held.lock().unwrap() = held;
        self.let_go.notify_all();
    }

    fn serve(&self, messages: Sender<Msg>) {
        while !self.stop.load(Ordering::SeqCst) {
            {
                let mut held = self.held.lock().unwrap();
                while *held && !self.stop.load(Ordering::SeqCst) {
                    held = self.let_go.wait_timeout(held, Duration::from_millis(50)).unwrap().0;
                }
            }
            if self.requests.queue.lock().unwrap().is_empty() {
                // Woken as seldom as the app's while what that takes is
                // measured
                std::thread::sleep(Duration::from_millis(if super::bare() { 15 } else { 1 }));
                continue;
            }
            // Counted from before it's taken, so it's never idle between
            self.busy.fetch_add(1, Ordering::SeqCst);
            if let Some(request) = self.requests.take(Duration::from_millis(1)) {
                let before = self.asked.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(PACE.load(Ordering::Relaxed)));
                let given_up = Instant::now() + Duration::from_secs(10);
                while AFTER_EFFECTS.load(Ordering::Relaxed) && EFFECTS_RUN.load(Ordering::Relaxed) < before && Instant::now() < given_up {
                    std::thread::sleep(Duration::from_millis(1));
                }
                // Its turn held till it's on the GPU, as in the app
                let _decoding = run::Decoding::start();
                // Given up on as in the app where its tab's left meanwhile
                let mut fetched = match self.requests.is_here(request.tab.as_deref()) {
                    true => self.fetch(&request.key, request.width),
                    false => Msg::Skipped(request.key.clone()),
                };
                if let Msg::Image(_, img, _) = &mut fetched {
                    self.requests.uploads.upload(img);
                    COMING.fetch_add(img.bytes(), Ordering::Relaxed);
                }
                let original = if let Msg::Image(_, img, _) = &fetched { Some(img.original) } else { None };
                self.requests.fetched(&request.key, request.width, original);
                let _ = messages.send(fetched);
            }
            self.busy.fetch_sub(1, Ordering::SeqCst);
        }
    }

    fn fetch(&self, key: &str, width: f64) -> Msg {
        let (hash, adjust) = match key.split_once('#') {
            Some((hash, adjust)) => (hash, Adjust::parse(adjust)),
            None => (key, None),
        };
        if *self.lost.lock().unwrap() {
            return Msg::Failed(key.to_string());
        }
        let fixture = self.fixture.lock().unwrap().clone();
        let small = SMALLS.lock().unwrap().as_ref().and_then(|smalls| smalls.get(hash).cloned());
        if let Some((img, _)) = small.as_deref().and_then(|small| {
            let _timed = super::super::super::span::alone("from its small copy");
            run::ready_from(small, width, adjust)
        }) {
            return Msg::Image(key.to_string(), img, Some(width));
        }
        let ready = fixture.image(hash).map(|bytes| {
            let _timed = super::super::super::span::alone("decode an image");
            let began = Instant::now();
            let ready = run::ready_keeping(bytes, width, adjust, None, Some(&self.requests.uploads));
            if let (Some(decoded), Ok((img, _))) = (DECODED.lock().unwrap().as_mut(), &ready) {
                decoded.push((key.to_string(), img.image.width().max(img.image.height()) as u32, img.original.0.max(img.original.1), began.elapsed()));
            }
            ready
        });
        if SMALLS.lock().unwrap().is_some() {
            if let Some(kept) = fixture.image(hash).and_then(|bytes| run::small_of(bytes, width)) {
                let mut smalls = SMALLS.lock().unwrap();
                let smalls = smalls.get_or_insert_default();
                if smalls.get(hash).is_none_or(|had| had.2 > kept.2) {
                    smalls.insert(hash.to_string(), Arc::new(kept));
                }
            }
        }
        match ready {
            Some(Ok((img, _))) => Msg::Image(key.to_string(), img, Some(width)),
            other => {
                self.missing.lock().unwrap().push(format!("{key}: {}", other.and_then(|got| got.err()).unwrap_or("not recorded".into())));
                Msg::Failed(key.to_string())
            }
        }
    }
}

/// How much has to be drawn for `Msg::Rest` to be answered
#[derive(Clone, Copy, PartialEq)]
pub enum Till {
    /// All that's left waits for the view to be still a while, or for no
    /// more edits
    Shown,
    /// Nothing's left
    Still,
    /// All of it's drawn but for the shaders still to run, as shown while
    /// they do
    Drawn,
}

pub struct Rest {
    images: Arc<Images>,
    till: Till,
    /// Found so by the pass before, as what came in since it looked is
    /// only taken in by the next
    seen: bool,
    reply: Sender<()>,
}

/// What the renderer had left to do as it last looked
pub static BUSY: Mutex<String> = Mutex::new(String::new());
/// How far the GPU had got with what it was given
static GPU_DONE: AtomicU64 = AtomicU64::new(0);
/// Whether Vello had gone by then, for Skia to draw all of it
static GONE: AtomicBool = AtomicBool::new(false);
/// How long each takes to come, in ms, as ones the page is asked for do
pub static PACE: AtomicU64 = AtomicU64::new(0);
/// The frame what's shown was drawn from, as `Stage::watch` hands it over,
/// which can be later than the one whose view it's shown at
pub static DRAWN_FROM: AtomicU64 = AtomicU64::new(0);

/// Whether each comes once effects have run on those before it, however long
/// that takes
pub static AFTER_EFFECTS: AtomicBool = AtomicBool::new(false);
/// The shaders whose code was asked for, and the tab it was for
pub static CODE_ASKED: Mutex<Vec<(String, Option<String>)>> = Mutex::new(Vec::new());
/// Each image decoded, the longest side it was kept at and has whole, and how
/// long it took, while a bench watches
pub static DECODED: Mutex<Option<Vec<(String, u32, u32, Duration)>>> = Mutex::new(None);
/// The small copies the app keeps on disk of what it's decoded, by hash,
/// where a bench has the stage keep them too
pub static SMALLS: Mutex<Option<HashMap<String, Arc<run::Small>>>> = Mutex::new(None);
/// Images had at once
pub static FETCHES: AtomicUsize = AtomicUsize::new(2);

impl Painter {
    pub(in crate::native_renderer::render) fn rested(&mut self, next: Option<Duration>) {
        if self.rests.is_empty() {
            return;
        }
        // As big as was asked for, not what stands in for it meanwhile
        let big = |img: &Img, width: f64| img.image.width().max(img.image.height()) as u32 >= img.original.0.max(img.original.1) >> effects::halvings(img.original, width);
        let there = |key: &str, width: f64| self.images.get(key).is_some_and(|img| !img.stale && big(img, width)) && !self.is_lessened(key, width);
        let owed = self.asked.iter().find(|(key, &width)| key.starts_with(EFFECT) && !there(key, width) && !self.failed.contains_key(*key)).map(|(key, _)| key.clone());
        let runs = {
            let kept = self.kept.lock().unwrap();
            kept.runs() > 0 || kept.answered != self.effects_answered
        };
        let busy = [
            ("something to draw", self.dirty || self.whole_busy() || !self.drawn_tiles.is_empty()),
            ("effects due", !self.effects_due.is_empty()),
            ("messages held", !self.held.is_empty() || self.making.is_some()),
            ("Vello starting", self.vello_starting.is_some() || self.vello_again.is_some()),
            ("units due", self.units_due.is_some()),
            ("images for later", !self.images_later.is_empty()),
            ("a render unchecked", self.unchecked.is_some()),
            ("effects waiting", !self.effects_waiting.is_empty()),
            ("effects running", !self.effects_running.is_empty()),
            (owed.as_deref().unwrap_or_default(), owed.is_some()),
            ("effects' inputs yet to run", self.inputs.load(Ordering::Relaxed) > 0),
            ("effects to run as inputs are read", !self.effects_later.is_empty()),
            ("effects' runs", runs),
        ];
        *BUSY.lock().unwrap() = busy.iter().filter(|(_, is)| *is).map(|(what, _)| *what).chain(next.map(|_| "more to draw later")).collect::<Vec<_>>().join(", ");
        // All but what the effects owe
        let drawing = [0, 2, 3, 4, 5, 6].iter().any(|&at| busy[at].1);
        let busy = busy.iter().any(|(_, is)| *is);
        GONE.store(self.vello.is_none(), Ordering::SeqCst);
        GPU_DONE.store(self.gpu.passed(), Ordering::Relaxed);
        // All of the view drawn and up to date, which in outline mode is nothing
        let whole = self.view.as_ref().is_some_and(|view| view.canvas() == self.gpu.size && (view.outline().is_some() || !cover(&self.layers(false), self.content, view, self.gpu.size).1));
        let mut rests = std::mem::take(&mut self.rests);
        rests.retain_mut(|rest| {
            let done = match rest.till {
                Till::Drawn => !drawing && whole,
                Till::Shown => !busy && whole,
                Till::Still => !busy && whole && next.is_none() && !self.smaller_left(),
            } && rest.images.idle();
            if done && rest.seen {
                let _ = rest.reply.send(());
                return false;
            }
            rest.seen = done;
            true
        });
        self.rests = rests;
    }
}

/// One renderer at a time in a process, as what it lets go of is kept in one
/// place (see `visual::open`)
pub struct Stage {
    pub images: Arc<Images>,
    send: Sender<Msg>,
    painter: Option<std::thread::JoinHandle<()>>,
    threads: Vec<std::thread::JoinHandle<()>>,
    hub: Arc<Hub>,
    /// Each frame the window shows, while `watched`
    presented: Receiver<Presented>,
    watched: Arc<AtomicBool>,
    /// The last frame the window showed, 0 while it shows nothing
    showing: Arc<AtomicU64>,
    size: (u32, u32),
    /// Whether Vello draws, or Skia all of it
    vello: bool,
    seq: u64,
    /// The first frame of the tab shown
    first: u64,
    /// The header of the last frame sent
    last: Value,
    tab: String,
    /// What Figma draws over the scene in the next frame sent
    pub over: Overlay,
}

/// With no answer from the renderer for this long it's stopped, or for five
/// times that where the processor draws, which others may be busy with too
const LONGEST: Duration = Duration::from_secs(60);

/// How many times as long to wait: with D3D12 checking what the GPU does too,
/// compiling Vello's shaders takes minutes
fn slower() -> u32 {
    if std::env::var("LIGMA_NATIVE_D3D_DEBUG").is_ok_and(|level| level == "2") { 20 } else { 1 }
}

/// Still drawing the same after this long, it'll never be done, as others
/// using the GPU hold up a render for seconds. Not waited for as long again,
/// as all the tests would be then
pub static STUCK: AtomicU64 = AtomicU64::new(60);
/// With no frame for this long there's none to come
const STOPPED: Duration = Duration::from_secs(5);

impl Stage {
    /// `vello` off has Skia draw all of it, as where Vello can't start, and
    /// more nodes than `split`, if any, are split as big files' are
    pub fn open(fixture: &Arc<Fixture>, vello: bool, split: Option<u32>) -> Stage {
        unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
        super::BY_VELLO.store(vello, Ordering::SeqCst);
        // Not held by a test that failed
        for held in [&effects::HELD, &super::super::INPUTS_HELD, &super::super::LATER_HELD] {
            held.store(false, Ordering::SeqCst);
        }
        effects::HELD_RUNNING.store(0, Ordering::SeqCst);
        let (send, receive) = channel();
        let requests = Arc::new(Requests::default());
        let (jobs, job_queue) = channel();
        let kept = effects::Kept::default();
        let device = Device::open().expect("a GPU");
        let number = device.name.bytes().fold(0xcbf29ce484222325, |hash: u64, byte| (hash ^ byte as u64).wrapping_mul(0x100000001b3));
        super::GPU.store(number, Ordering::Relaxed);
        let size = (64, 64);
        let hub = Arc::new(Hub::new());
        let images = Arc::new(Images {
            fixture: Mutex::new(fixture.clone()),
            requests: requests.clone(),
            busy: AtomicUsize::new(0),
            held: Mutex::new(false),
            let_go: Condvar::new(),
            lost: Mutex::new(false),
            missing: Mutex::default(),
            asked: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
        });
        if !fixture.code.is_empty() {
            let code = images.clone();
            let fetch: effects::Fetch = Box::new(move |id, tab| {
                CODE_ASKED.lock().unwrap().push((id.to_string(), tab.map(str::to_string)));
                let found = code.fixture.lock().unwrap().code.get(id).cloned();
                found.ok_or_else(|| {
                    code.missing.lock().unwrap().push(format!("the code of shader {id}"));
                    "not recorded".into()
                })
            });
            effects::spawn(job_queue, send.clone(), device.adapters.effects.clone(), fetch, kept.clone());
        }
        let wake = send.clone();
        let (shared, screens) = (hub.clone(), device.clone());
        let (ready, started) = channel();
        let painter = std::thread::Builder::new()
            .name("native-render".into())
            .spawn(move || {
                if let Some(split) = split {
                    tree::SPLIT_AT.set(split);
                }
                let mut gpu = Gpu::new(&device, size.0, size.1).expect("Skia on the GPU");
                run::behind();
                gpu.watch(wake, hub.clone());
                // Never started, rather than let go of: finding GPUs while
                // Skia draws can deadlock NVIDIA's driver
                if !vello {
                    std::env::set_var("LIGMA_NATIVE_VELLO", "0");
                }
                let painter = Painter::new(gpu, requests, jobs, kept, hub);
                std::env::remove_var("LIGMA_NATIVE_VELLO");
                let _ = ready.send(());
                painter.run(receive);
            })
            .unwrap();
        // After the one that draws, as the app starts them
        let hub = shared;
        let _ = started.recv();
        let (tap, presented) = channel();
        let (opened, open) = channel();
        let watched = Arc::new(AtomicBool::new(false));
        let showing = Arc::new(AtomicU64::new(0));
        let screen = {
            let (hub, watched, showing) = (hub.clone(), watched.clone(), showing.clone());
            std::thread::Builder::new().name("native-present".into()).spawn(move || {
                let mut screen = Screen::new(&screens, window(), size.0, size.1).expect("a window to show frames in");
                screen.tap = Some(Box::new(move |frame| {
                    let seq = if let Presented::Frame { seq, .. } = &frame { *seq } else { 0 };
                    showing.store(seq, Ordering::SeqCst);
                    if watched.load(Ordering::SeqCst) {
                        let _ = tap.send(frame);
                    }
                }));
                let _ = opened.send(());
                run::ahead();
                screen.run(hub);
            })
        };
        let _ = open.recv();
        let threads = (0..FETCHES.load(Ordering::Relaxed))
            .map(|_| {
                let (images, send) = (images.clone(), send.clone());
                std::thread::Builder::new().name("images".into()).spawn(move || images.serve(send)).unwrap()
            })
            .chain(screen)
            .collect();
        // Figma hashes its noise on the GPU, so it's a little otherwise on
        // each. These are the one's its pictures are from
        let octaves = serde_json::from_str(include_str!("../../../../tests/visual/octaves.json")).unwrap();
        let stage = Stage { images, send, painter: Some(painter), threads, hub, presented, watched, showing, size, vello, seq: 0, first: 1, last: Value::Null, tab: "visual".into(), over: None };
        stage.tell(Msg::Octaves(octaves));
        // And those of the seeds of noise made in Figma's own panel, which
        // capture.py records
        let seeded = serde_json::from_str(include_str!("../../../../tests/visual/seeded.json")).unwrap();
        stage.tell(Msg::Seeded(seeded));
        stage
    }

    fn tell(&self, message: Msg) {
        self.send.send(message).expect("the renderer stopped");
    }

    /// Another tab's shown, its frames those sent next
    pub fn tab(&mut self, name: &str) -> &mut Self {
        self.tab = name.to_string();
        self.first = self.seq + 1;
        *self.hub.origin.lock().unwrap() = Some((self.tab.clone(), (0, 0)));
        self.hub.poke();
        self
    }

    /// Lets go of the images it has, which are as sharp as they've been shown
    pub fn forget(&self) {
        self.tell(Msg::Forget);
    }

    /// Has every custom effect run again, as if their nodes had changed
    pub fn rerun(&self) {
        self.tell(Msg::Rerun);
    }

    /// As if what others' effects drew had been said to do for each one's
    /// `width` wide, then let go of, and they'd been asked for as wide as
    /// they are since
    pub fn unshare(&self, width: f64) {
        self.tell(Msg::Unshare(width));
    }

    /// Has every image come as big as `width` pixels takes, whatever it was
    /// asked for at
    pub fn come(&self, width: f64) {
        let keys: Vec<String> = self.images.fixture.lock().unwrap().images.keys().cloned().collect();
        for key in keys {
            self.tell(self.images.fetch(&key, width));
        }
    }

    /// As if the tab was left with all images asked for on their way, and how
    /// many were
    pub fn images_given_up(&self) -> usize {
        let away: Vec<_> = std::iter::from_fn(|| self.images.requests.take(Duration::ZERO)).collect();
        for request in &away {
            self.images.requests.fetched(&request.key, request.width, None);
            self.tell(Msg::Skipped(request.key.clone()));
        }
        away.len()
    }

    /// As if an image nothing on the page shows had come, one of `add_images`
    pub fn come_unshown(&self, hash: &str) {
        self.tell(self.images.fetch(hash, 16.0));
    }

    /// As if images came sharper where these are in the picture at `look`,
    /// left, top, width and height
    pub fn sharpen(&self, look: Look, places: &[[f64; 4]]) {
        self.tell(Msg::Sharpen(places.iter().map(|place| look.area(place)).collect()));
    }

    /// As if what these show in the picture at `look` had changed
    pub fn soil(&self, look: Look, places: &[[f64; 4]]) {
        self.tell(Msg::Soil(places.iter().map(|place| look.area(place)).collect()));
    }

    /// Has every image made as small as it's kept, as if it showed that far
    /// out
    pub fn lessen(&self) {
        self.tell(Msg::Lessen);
    }

    /// Left alone for long, and the bytes its images take then
    pub fn sleep(&self) -> usize {
        let (reply, done) = channel();
        self.tell(Msg::Sleep(reply));
        take(&done)
    }

    /// Whether it's found the GPU removed, for the app to start another
    pub fn lost(&self) -> bool {
        self.hub.lost.load(Ordering::SeqCst)
    }

    /// As if nothing had come for `by` longer, for what waits for that
    pub fn later(&self, by: Duration) {
        self.tell(Msg::Later(by));
    }

    /// How many each of the renderer's long-lived maps and lists has
    pub fn sizes(&self) -> Vec<(&'static str, usize)> {
        let (reply, sizes) = channel();
        self.tell(Msg::Sizes(reply));
        take(&sizes)
    }

    /// Tab `name`, left hidden or the one shown last, is closed
    pub fn closed(&self, name: &str) {
        self.tell(Msg::Closed(name.into()));
    }

    /// The number of the last frame sent
    pub fn sent(&self) -> u64 {
        self.seq
    }

    /// The number of the frame the window shows
    pub fn showing(&self) -> u64 {
        self.showing.load(Ordering::SeqCst)
    }

    /// The tab shown and its last frame, for `back`
    pub fn here(&self) -> (String, Value) {
        (self.tab.clone(), self.last.clone())
    }

    /// The canvas's size alone, as comes just before the view as it is then
    pub fn resize(&mut self, size: (u32, u32)) {
        self.size = size;
        self.tell(Msg::Resize(size.0, size.1));
    }

    /// A tab shown before is again
    pub fn back(&mut self, tab: String, last: Value) {
        self.tab(&tab);
        self.last = last;
    }

    /// Sends a recorded frame, its header changed by `change`
    pub fn send(&mut self, body: &[u8], change: impl FnOnce(&mut Value)) {
        let mut header = header(body);
        change(&mut header);
        let frame = Frame::parse(headed(body, &header)).unwrap();
        self.hand_over(frame, header);
    }

    /// How many frames in a row, the last included, weren't taken in
    pub fn refused(&self) -> u32 {
        self.hub.tree_failures.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// A recorded frame made ready beforehand, seen from `look`: a big one
    /// takes a while to copy, which nothing waits for in the app
    pub fn send_ready(&mut self, (mut frame, mut header): (Frame, Value), look: Look) {
        look.put(&mut header);
        let to = &mut frame.header;
        (to.ox, to.oy, to.scale, to.dpr) = (-look.x * look.scale, -look.y * look.scale, look.scale, look.dpr);
        (to.cw, to.ch) = (look.size.0 as f64 / look.dpr, look.size.1 as f64 / look.dpr);
        self.hand_over(frame, header);
    }

    /// A recorded frame, for `send_ready`
    pub fn ready(body: &[u8]) -> (Frame, Value) {
        let header = header(body);
        (Frame::parse(body.to_vec()).unwrap(), header)
    }

    fn hand_over(&mut self, mut frame: Frame, mut header: Value) {
        self.seq += 1;
        frame.header.seq = self.seq;
        header["seq"] = self.seq.into();
        frame.tab = self.tab.clone();
        self.last = header;
        // The canvas's size first, as the app sends it
        let size = frame.view().canvas();
        if size != self.size {
            self.resize(size);
        }
        self.hub.frame_view(self.seq, frame.view(), self.over.take(), None, frame.edits(), None);
        frame.hold = self.images.requests.hold(&frame);
        self.tell(Msg::Frame(Box::new(frame)));
    }

    /// A frame that changes nothing but what `change` does to its header, as
    /// Figma sends while the view moves
    pub fn nudge(&mut self, change: impl FnOnce(&mut Value)) {
        let mut root = self.last["root"].as_u64().unwrap();
        // One node, the same as it was
        let mut forest = vec![2, 1, 2, 0x38];
        loop {
            forest.push((root & 0x7f) as u8 | if root > 0x7f { 0x80 } else { 0 });
            root >>= 7;
            if root == 0 {
                break;
            }
        }
        forest.extend([0x3a, 1, 0, 0, 0]);
        let mut header = self.last.clone();
        header["mode"] = 1.into();
        header["released"] = Value::Array(Vec::new());
        header["ui"] = 0.into();
        let json = serde_json::to_vec(&header).unwrap();
        let body = [&(json.len() as u32).to_le_bytes()[..], &json, &forest].concat();
        self.send(&body, change);
    }

    /// The view moved
    pub fn look(&mut self, look: Look) {
        self.nudge(|header| look.put(header));
    }

    /// Without image `hash` from here on, as one that can't be fetched
    pub fn lose_image(&self, hash: &str) {
        let mut fixture = self.images.fixture.lock().unwrap();
        let mut images = fixture.images.clone();
        images.remove(hash).unwrap();
        *fixture = Arc::new(Fixture { meta: Value::Null, frames: Vec::new(), images, code: fixture.code.clone() });
    }

    /// Another file's images too, as with tabs of both open
    pub fn add_images(&self, other: &Fixture) {
        let mut fixture = self.images.fixture.lock().unwrap();
        let mut images = fixture.images.clone();
        images.extend(other.images.clone());
        let code = fixture.code.clone();
        *fixture = Arc::new(Fixture { meta: Value::Null, frames: Vec::new(), images, code });
    }

    pub fn ask(&self, till: Till) -> Receiver<()> {
        let (reply, done) = channel();
        self.tell(Msg::Rest(Rest { images: self.images.clone(), till, seen: false, reply }));
        done
    }

    /// Runs `act`, then hands over each frame the window shows from then on
    /// and how it's looked at, or None where it shows nothing, till `each`
    /// has seen enough. False where it hasn't, and nothing's shown anymore
    pub fn watch(&mut self, act: impl FnOnce(&mut Stage), mut each: impl FnMut(Option<(u64, View, Picture)>) -> bool) -> bool {
        // The window may still be showing the tab before, which is drawn
        // and shown apart
        let since = Instant::now();
        while self.seq >= self.first && self.showing.load(Ordering::SeqCst) < self.first && since.elapsed() < STOPPED {
            std::thread::sleep(Duration::from_millis(1));
        }
        while self.presented.try_recv().is_ok() {}
        self.watched.store(true, Ordering::SeqCst);
        act(self);
        // Where the processor draws, a frame may take longer than that, so
        // there's none to come once all that's sent is drawn
        let drawn = super::software().then(|| self.ask(Till::Shown));
        let since = Instant::now();
        let mut enough = false;
        while !enough {
            enough = match self.presented.recv_timeout(STOPPED) {
                Ok(Presented::Nothing) => each(None),
                Ok(Presented::Frame { seq, drawn, view, rgba, size: (width, height) }) => {
                    DRAWN_FROM.store(drawn, Ordering::Relaxed);
                    each(Some((seq, view, Picture { width, height, rgba })))
                }
                // Once more after the answer, as what's drawn is shown after
                Err(RecvTimeoutError::Timeout) if drawn.as_ref().is_some_and(|drawn| drawn.try_recv() != Err(TryRecvError::Disconnected)) && since.elapsed() < LONGEST * 2 => {
                    self.tell(Msg::Gpu);
                    false
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => panic!("the window stopped showing frames"),
            };
        }
        self.watched.store(false, Ordering::SeqCst);
        enough
    }

    pub fn rest(&self, till: Till) {
        let done = self.ask(till);
        let start = Instant::now();
        // The processor takes its time where it draws, and a recording of a
        // big file as long as LIGMA_VISUAL_STUCK says
        let stuck = std::env::var("LIGMA_VISUAL_STUCK").ok().and_then(|seconds| seconds.parse().ok()).unwrap_or_else(|| STUCK.load(Ordering::Relaxed));
        let longest = Duration::from_secs(stuck * if super::software() { 4 } else { 1 }) * slower();
        // There, with nothing new drawn, had or let go of, so one that's only
        // slow gets to the end, and one that draws the same over and over still
        // doesn't, however short that's become since another was stuck
        let most = if super::software() { Duration::from_secs(stuck.max(60) * 10) * slower() } else { longest };
        let counts = [&DRAWN_IN_TEST[0], &TILES_DRAWN[0], &EFFECTS_RUN, &self.images.asked, &MADE_SMALLER.all, &WORK[0], &WORK[1]];
        let done_so_far = || counts.iter().map(|count| count.load(Ordering::Relaxed)).fold(GPU_DONE.load(Ordering::Relaxed) as usize, usize::wrapping_add);
        let mut last = (done_so_far(), start);
        loop {
            if done_so_far() != last.0 {
                last = (done_so_far(), Instant::now());
            }
            match done.recv_timeout(Duration::from_millis(4)) {
                // Looks much the same, so it'd pass unnoticed in most
                Ok(()) if self.vello && GONE.load(Ordering::SeqCst) => self.fail("Skia drew this, as Vello had stopped"),
                Ok(()) => return,
                Err(RecvTimeoutError::Disconnected) => panic!("the renderer stopped"),
                Err(RecvTimeoutError::Timeout) if last.1.elapsed() > longest || start.elapsed() > most => {
                    STUCK.store(if super::software() { 30 } else { 10 }, Ordering::Relaxed);
                    let why = format!("still drawing after {:.0?}, {:.0?} since anything new, with {} left and without {:?}", start.elapsed(), last.1.elapsed(), BUSY.lock().unwrap(), self.images.missing.lock().unwrap());
                    self.fail(&why);
                }
                // Woken to look again
                Err(RecvTimeoutError::Timeout) => self.tell(Msg::Gpu),
            }
        }
    }

    /// Fails the test that's running, with what's shown
    fn fail(&self, why: &str) -> ! {
        let thread = std::thread::current();
        super::fail(thread.name().and_then(|name| name.split_once("visual::")).map_or("stuck", |(_, test)| test), &[("shown", &self.shown())], why);
    }

    /// What the window shows
    pub fn shown(&self) -> Picture {
        let (reply, shown) = channel();
        self.tell(Msg::Shown(reply));
        let (rgba, width, height) = take(&shown).expect("something shown");
        Picture { width, height, rgba }
    }

    /// What it showed and what it does drawn again from nothing
    pub fn redrawn(&self) -> (Picture, Picture) {
        let (reply, both) = channel();
        self.tell(Msg::Live(reply));
        let (shown, fresh, width, height) = take(&both).expect("something shown");
        (Picture { width, height, rgba: shown }, Picture { width, height, rgba: fresh })
    }

    /// What's in `bounds`, drawn off screen `size` pixels a side
    pub fn sample(&self, bounds: skia_safe::Rect, size: u32) -> Picture {
        let (reply, drawn) = channel();
        self.tell(Msg::Sample { bounds, size, reply: Box::new(move |pixels| drop(reply.send(pixels))) });
        Picture { width: size, height: size, rgba: take(&drawn).expect("it's drawn") }
    }

    /// What a picture of tab `name` has of its canvas, if it's shown
    pub fn canvas(&self, name: &str) -> Option<Picture> {
        let Canvas { rgba, size: (width, height), .. } = take(&self.hub.ask(name)?);
        Some(Picture { width, height, rgba })
    }

    /// What it shows once there's nothing left to draw
    pub fn still(&self) -> Picture {
        self.rest(Till::Still);
        let slow = SLOW.lock().unwrap().clone();
        assert!(slow.is_empty(), "what's first drawn with it waits for each: {slow:?}");
        self.shown()
    }

    /// What it shows as soon as all of it's up to date, as while editing
    pub fn now(&self) -> Picture {
        self.rest(Till::Shown);
        self.shown()
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn SetUnhandledExceptionFilter(filter: Option<unsafe extern "system" fn(*const std::ffi::c_void) -> i32>) -> Option<unsafe extern "system" fn(*const std::ffi::c_void) -> i32>;
}

/// Says where, as the process otherwise only ends. Not by `eprintln!`, which goes in what the test printed, lost with the process
unsafe extern "system" fn crashed(exception: *const std::ffi::c_void) -> i32 {
    // Asked for as the process ends, the thread's name panics
    let thread = std::panic::catch_unwind(|| std::thread::current().name().map(str::to_string)).ok().flatten();
    let code = unsafe { **exception.cast::<*const u32>() };
    let said = format!("crashed with {code:#x} in {}\n{}\n", thread.as_deref().unwrap_or("a thread of something else's"), std::backtrace::Backtrace::force_capture());
    let _ = std::io::Write::write_all(&mut std::io::stderr(), said.as_bytes());
    // At once, as Windows' software renderer can wait forever for threads of
    // its own that ended with the process
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        let _ = TerminateProcess(GetCurrentProcess(), code);
    }
    0
}

/// A window that's never shown, for the layer frames are put in
fn window() -> isize {
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP};
    let window = unsafe { CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("Static"), w!("Ligma's renderer tests"), WS_POPUP, 0, 0, 1600, 1200, None, None, None, None) };
    window.expect("a window").0 as isize
}

fn take<T>(reply: &Receiver<T>) -> T {
    reply.recv_timeout(LONGEST * slower() * if super::software() { 5 } else { 1 }).expect("the renderer answers")
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.images.stop.store(true, Ordering::SeqCst);
        self.images.let_go.notify_all();
        self.hub.stop.store(true, Ordering::SeqCst);
        self.hub.poke();
        let _ = self.send.send(Msg::Quit);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
        let painted = self.painter.take().map(|painter| painter.join());
        if painted.is_some_and(|painted| painted.is_err()) && !std::thread::panicking() {
            panic!("the renderer crashed");
        }
    }
}
