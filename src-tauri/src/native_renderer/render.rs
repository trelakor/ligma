//! The render thread: Vello, and Skia where Vello can't, drawing Figma's
//! render tree as its viewport moves. Each frame it composes the view whole
//! from what it's drawn, all of it as of the same frame of the tree, and
//! hands that to the present thread (see present.rs), which shows it as it is
//!
//! The page is cut into units (see `Tree::units`). Where Skia draws, each
//! unit is recorded once as a picture for a zoom
//! level (a power of two), which sets its level of detail. The view is drawn
//! in tiles of 512 pixels at its exact zoom, each the pictures over it
//! played back 4 times bigger each way without anti-aliasing and averaged
//! down, 16 samples a pixel as Figma does, so shapes that share an edge
//! show no seam. MSAA would do the same, but D3D12 keeps hundreds of MB
//! for it. Tiles are kept, so panning only draws the tiles coming into view. While the zoom
//! changes, the tiles of the last zoom are shown scaled until it settles
//! and new ones are drawn, much as Figma does. Changes and images that come
//! in redraw only the tiles they touch

use crate::native_renderer::fast::{HashMap, Name};
use std::hash::{Hash, Hasher};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use std::sync::Arc;

use skia_safe::gpu::d3d::BackendContext;
use skia_safe::RoundOut as _;
use skia_safe::gpu::{self, BackendTexture, DirectContext, Protected, SurfaceOrigin, SyncCpu};
use skia_safe::{
    AlphaType, Color4f, ColorType, Data, FilterMode, Image, ImageInfo, MipmapMode, Paint, Picture,
    PictureRecorder, Rect, SamplingOptions, Surface,
};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::{D3D12CreateDevice, ID3D12CommandQueue, ID3D12Device, ID3D12Fence, D3D12_FENCE_FLAG_NONE};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, IDXGIAdapter1, IDXGIAdapter3, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIFactory4, IDXGIFactory6, DXGI_ADAPTER_FLAG, DXGI_ADAPTER_FLAG_SOFTWARE,
    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
};

use super::draw::{Counts, Img, Kit, EFFECT, RENDER_LIMIT};
use super::effects::{Job, Kept, Run};
use super::images::Images;
use super::present::{checker_paint, cover, grid_paint, view_at, Device, Fence, Hub, Layer, LayerKind, Patterns, Snapshot, Tex, CHECKER, GRID_COLOR, GRID_LINES};
use super::rt::{IdMap, IdSet};
use super::tree::{Ahead, Drawer, Fitted, Frame, Place, Tree, WholeScene};
use super::stats;

mod matching;
mod pace;
#[cfg(test)]
mod visual;
#[cfg(test)]
pub(super) use visual::{allocated, bare, made, units_checked};

/// Figma's viewport, from `view()` in page.js
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, PartialEq)]
pub struct View {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub zoom: f64,
    /// Figma's canvas in the tab, in CSS pixels: where it starts and its size
    #[serde(default)]
    pub cx: f64,
    #[serde(default)]
    pub cy: f64,
    pub cw: f64,
    pub ch: f64,
    pub dpr: f64,
    pub page: String,
    #[serde(default)]
    pub visible: bool,
    /// Figma's pixel preview: pixels a unit it previews at, 1 or 2, or 0
    #[serde(default)]
    pub preview: f64,
    /// Figma's pixel grid is on
    #[serde(default = "on")]
    pub grid: bool,
    /// Outline mode, as the editor's background, 0xRRGGBB, or -1 when it's
    /// off. Figma's overlay draws the outlines, so its renderer draws only
    /// that, without the page or the pixel grid
    #[serde(default = "off")]
    pub outline: f64,
}

fn on() -> bool {
    true
}

fn off() -> f64 {
    -1.0
}

impl View {
    /// The background outline mode shows, when it's on
    pub fn outline(&self) -> Option<Color4f> {
        (self.outline >= 0.0).then(|| {
            let rgb = self.outline as u32;
            Color4f::new(((rgb >> 16) & 255) as f32 / 255.0, ((rgb >> 8) & 255) as f32 / 255.0, (rgb & 255) as f32 / 255.0, 1.0)
        })
    }

    /// The pixels Figma's canvas has, as the browser lines it up with the
    /// screen's: its edges at the nearest device pixel
    pub fn canvas(&self) -> (u32, u32) {
        let snapped = |at: f64, size: f64| (((at + size) * self.dpr).round() - (at * self.dpr).round()).max(1.0) as u32;
        (snapped(self.cx, self.cw), snapped(self.cy, self.ch))
    }

    /// How much the browser stretches Figma's canvas, whose pixels are its
    /// size times the device's ratio, rounded, to the device pixels its
    /// edges are snapped to, where `size` is those
    pub fn stretch(&self, size: (u32, u32)) -> (f64, f64) {
        if size != self.canvas() {
            return (1.0, 1.0);
        }
        let pixels = |at: f64| (at * self.dpr).round().max(1.0);
        (size.0 as f64 / pixels(self.cw), size.1 as f64 / pixels(self.ch))
    }

    /// Device pixels a unit in a window `width` pixels wide
    pub fn px(&self, width: u32) -> f32 {
        (width as f64 / self.w) as f32
    }

    /// Pixels a unit the view is drawn at in a window `size`, whether that's
    /// a pixel preview, and the window's size in those pixels. With Figma's
    /// pixel preview on and the view zoomed past it, it's drawn at the
    /// preview's 1 or 2 pixels a unit and magnified, each pixel a square, as
    /// Figma shows it
    pub fn drawn(&self, (width, height): (u32, u32)) -> (f32, bool, i32, i32) {
        let px = self.px(width);
        let preview = self.preview as f32;
        if preview > 0.0 && px > preview {
            let scale = preview / px;
            (preview, true, (width as f32 * scale).ceil() as i32 + 1, (height as f32 * scale).ceil() as i32 + 1)
        } else {
            (px, false, width as i32, height as i32)
        }
    }
}

/// What the window showed and what it does drawn again, RGBA, and their size
pub type Redrawn = (Vec<u8>, Vec<u8>, u32, u32);

pub enum Msg {
    /// A frame of Figma's render tree
    Frame(Box<Frame>),
    /// One sent before with a whole scene, as much of it made as can be away
    /// from the thread that draws, and whether it's still wanted, see
    /// `Painter::makes_ahead`
    Made(Box<Frame>, Arc<std::sync::atomic::AtomicBool>),
    /// Tab `0` is no longer parked, so its render tree isn't kept
    Unpark(Arc<str>),
    /// Tab `0` is closed for good, so nothing of it's kept
    Closed(Arc<str>),
    /// Frames of tab `0` are to come, which may be one that was let go of as
    /// it went to sleep
    Back(Arc<str>),
    /// Figma's noise octaves, see `OCTAVES` in run.rs
    Octaves(Vec<f32>),
    /// Those of other seeds, as the page worked them out, see `Tree::seeded`
    Seeded(HashMap<i32, Vec<f32>>),
    View(View),
    /// Image `key`, and the width it was asked for at, if it was
    Image(String, Img, Option<f64>),
    /// What effects `key` drew is what `others`' did, whose image it shares
    /// if one's still there `size` big. Made for `shown` pixels wide if not,
    /// as those made up to `at` are gone
    Shared { key: String, others: Vec<String>, size: (u32, u32), shown: f64, at: u64 },
    /// Image `key` couldn't be had, so it's asked for again later
    Failed(String),
    /// Effects `key` weren't run, as a later run for the same node came
    /// first, so they're asked for again if they're still needed
    Skipped(String),
    Resize(u32, u32),
    /// Draw node `id` alone, offscreen, over `bounds` at `width` by
    /// `height`, and send back its pixels, RGBA with straight alpha. With
    /// `backdrop`, over everything drawn before it
    Offscreen { bounds: Rect, width: u32, height: u32, reply: Sender<Option<Offscreen>> },
    /// Draw the scene over `bounds`, `size` pixels a side, over the page's
    /// color, and hand back its pixels, RGBA with straight alpha
    Sample { bounds: Rect, size: u32, reply: Box<dyn FnOnce(Option<Vec<u8>>) + Send> },
    /// Dev tools: draw views offscreen as a whole view is drawn, without
    /// touching what's drawn or shown, and send back where the time went
    /// (see `Painter::probe`)
    Probe { spec: String, reply: Sender<String> },
    /// The GPU has passed a fence, so what it drew can be shown
    Gpu,
    /// Dev tools: whether units are drawn into images of their own
    Rasters(bool),
    /// Draw `view` whole, `width` by `height` pixels, and send back its
    /// pixels, RGBA, and how many images it's still waiting for
    Render { view: View, width: u32, height: u32, reply: Sender<Option<(Vec<u8>, usize)>> },
    /// The window's view as it shows now, then drawn again from nothing: any
    /// difference is something left out of date
    Live(Sender<Option<Redrawn>>),
    /// What the window shows right now, as it would be drawn
    Shown(Sender<Option<(Vec<u8>, u32, u32)>>),
    /// What Figma sent for the layers in an area of the canvas, as text
    Describe { area: Rect, reply: Sender<String> },
    /// See `Renderer::profile`
    Profile { what: String, x: f32, y: f32, px: f32, reply: Sender<String> },
    /// For each absolute point, the ids of the nodes under it, from the
    /// top-level one down to the deepest
    HitTest { points: Vec<(f32, f32)>, reply: Sender<Vec<Vec<String>>> },
    /// Frees what Skia keeps that nothing uses, and sends back the GPU
    /// memory used before, after purging, and after freeing everything
    Purge(Sender<[u64; 3]>),
    /// Answered once there's nothing left to draw, see visual.rs
    #[cfg(test)]
    Rest(visual::Rest),
    /// Lets go of every image, so the next come as they first did
    #[cfg(test)]
    Forget,
    /// What it does left alone for long, sent back the bytes of its images
    #[cfg(test)]
    Sleep(Sender<usize>),
    /// Runs every custom effect again, as if their nodes had changed
    #[cfg(test)]
    Rerun,
    /// Draws what's in these again, in units, as if images there came sharper
    #[cfg(test)]
    Sharpen(Vec<Rect>),
    /// The same as if what's drawn there had changed
    #[cfg(test)]
    Soil(Vec<Rect>),
    /// Has every image made as small as it's kept, as if it showed that far
    /// out
    #[cfg(test)]
    Lessen,
    /// See `Stage::later`
    #[cfg(test)]
    Later(Duration),
    /// How many each of its long-lived maps and lists has
    #[cfg(test)]
    Sizes(Sender<Vec<(&'static str, usize)>>),
    /// See `Stage::unshare`
    #[cfg(test)]
    Unshare(f64),
    Quit,
}

/// A node's box as the view shows it, with what's under and around the node
/// drawn too, so it's only like Figma's render where that's opaque
pub struct Offscreen {
    /// RGBA, straight alpha
    pub pixels: Vec<u8>,
    /// Images not here yet, asked for
    pub waiting: usize,
}

/// What the render thread asks the page for: an image fill, about as wide
/// as given in pixels, and where it's drawn, in units, where that's known
pub struct Request {
    pub key: String,
    pub width: f64,
    pub at: Option<Rect>,
    /// The tab it's for
    pub tab: Option<Arc<str>>,
    /// Where there's a smaller copy to show meanwhile, about how many bytes
    /// it takes
    pub sharper: Option<usize>,
}

/// Images asked for and not yet taken to be fetched. Those nearest the
/// middle of the view go first, out to its edges and then past them, as
/// that's where the eye is, and of those as near the widest, as what's
/// biggest on screen is what the view is waiting on most. An image asked
/// for again before it's taken is fetched once, at the width asked for last,
/// as at any other it's turned down (see `Painter::take_image`), as near as
/// it's drawn, and one asked for while it's being fetched waits for that,
/// which may well be as big as it needs. One for a tab whose page isn't there
/// to ask waits till it is, as another tab's may not have it
#[derive(Default)]
pub struct Requests {
    queue: std::sync::Mutex<Queue>,
    /// Image fills being fetched, and about how many bytes each takes
    fetching: std::sync::Mutex<HashMap<String, usize>>,
    /// About how many bytes one downloaded has, by the last few
    bytes: std::sync::atomic::AtomicUsize,
    /// Those fetched that the render thread's yet to take in, each one's
    /// size, and what it's as big as
    came: std::sync::Mutex<HashMap<String, ((u32, u32), u32)>>,
    added: std::sync::Condvar,
    /// The view, in units, as of the last frame
    view: std::sync::Mutex<Option<Rect>>,
    /// The tab whose page there is to ask, empty with none. Till it's told,
    /// those for any are taken
    here: std::sync::Mutex<Option<Arc<str>>>,
    /// None are waited for any more
    stopped: std::sync::atomic::AtomicBool,
    /// What there's room for of sharper copies while the view moves, see
    /// `set_room`
    room: std::sync::Mutex<Option<Room>>,
    /// Whether any waited as there was none
    full: std::sync::atomic::AtomicBool,
    /// Frames on their way that may be of another page, see `hold`
    holds: std::sync::atomic::AtomicUsize,
    /// What copies what's had to the GPU
    pub uploads: Arc<super::uploads::Uploads>,
}

/// What's waiting in `Requests`, which can be tens of thousands
#[derive(Default)]
struct Queue {
    waiting: Vec<Request>,
    /// Their keys
    keys: crate::native_renderer::fast::HashSet<String>,
    /// Of those, the ones whose addresses are looked up already, see `Requests::ahead`
    looked_up: crate::native_renderer::fast::HashSet<String>,
}

impl std::ops::Deref for Queue {
    type Target = Vec<Request>;

    fn deref(&self) -> &Vec<Request> {
        &self.waiting
    }
}

/// Images read from the page at once, at least and at most. Each waits 0.2 s
/// for the first of it to come, so with 12 half the time went by with nothing
/// coming, and with thousands of small ones that's nearly all the time they
/// take, so as many are as come to about `FETCHING_BYTES`
pub const FETCHES_LEAST: usize = 24;
pub const FETCHES_MOST: usize = 96;
const FETCHING_BYTES: usize = 24 << 20;

/// With this many waiting, their addresses are looked up ahead, and as many
/// at a time
const MANY_WAITING: usize = 32;
const LOOKED_UP: usize = 400;

/// How long what was said of the room for sharper copies stands. Said each
/// pass, which can take a slow computer seconds
const ROOM_STANDS: Duration = Duration::from_secs(10);

/// What sharper copies may take past the images' room while the view's still,
/// and at least, as what the view needs can be past it: what's on its way, and
/// what those that came took the place of till it's freed. As the view stopped,
/// all that had waited came in one pass, and with what they were sharper than
/// still there, photos took 100 MB and more past their room
const ROOM_AT_REST: usize = 16 << 20;
/// How soon one that waits for that looks again, as nothing says when what's
/// let go of is freed
const ROOM_LOOK: Duration = Duration::from_millis(10);

/// See `Requests::set_room`
#[derive(Clone, Copy)]
struct Room {
    bytes: usize,
    moves: bool,
    /// Whether those in view wait for it too
    all: bool,
    at: Instant,
}

/// Tests: the most images took with the view still, with those on their way and
/// those yet to be freed
#[cfg(test)]
static MOST_AT_REST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// About how many bytes one as big as `fits` takes, with its levels
fn image_takes((width, height): (u32, u32), fits: u32) -> usize {
    let (longest, shortest) = (width.max(height).max(1) as usize, width.min(height) as usize);
    fits as usize * (fits as usize * shortest / longest) * 4 * 4 / 3
}

/// None more are fetched till it's dropped, see `Requests::hold`
pub struct Hold(Arc<Requests>);

impl Drop for Hold {
    fn drop(&mut self) {
        // Locked so it's not missed between a look and a wait for it
        let _queue = self.0.queue.lock().unwrap();
        self.0.holds.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        self.0.added.notify_all();
    }
}

/// Nodes a frame lets go of for it to be taken as another page's
const PAGE_LEFT: usize = 100;

impl Requests {
    /// Has none more fetched till the render thread's taken `frame` in, if
    /// that may be of another page. It does so only once it's done drawing,
    /// and all of a page left could be had meanwhile, before any of the one
    /// shown
    pub fn hold(self: &Arc<Self>, frame: &Frame) -> Option<Hold> {
        let queue = self.queue.lock().unwrap();
        // Each image waited for is drawn by a node at least
        let left = frame.header.mode == 0 || frame.header.released.len() >= PAGE_LEFT.max(queue.waiting.len() / 2);
        left.then(|| {
            self.holds.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Hold(self.clone())
        })
    }

    /// Has sharper copies wait once those on their way, those not taken in yet
    /// and what's yet to be freed fill `room`, in bytes, where the view moves,
    /// as most came once what shows them had left it, all at once. Those in
    /// view only wait where it `zooms`, as they're asked for at each size on
    /// the way, or is still, for less, see `ROOM_AT_REST`
    pub fn set_room(&self, bytes: usize, moves: bool, zooms: bool) {
        *self.room.lock().unwrap() = Some(Room { bytes, moves, all: zooms || !moves, at: Instant::now() });
        if bytes > 0 && self.full.swap(false, std::sync::atomic::Ordering::Relaxed) {
            // Locked so it's not missed between a look and a wait for it
            let _queue = self.queue.lock().unwrap();
            self.added.notify_all();
        }
    }

    /// Whether what there's room for is that of a view that moves
    fn moves(&self) -> bool {
        self.room.lock().unwrap().is_some_and(|room| room.moves)
    }

    /// Bytes on their way, not taken in yet and yet to be freed
    fn under_way(&self) -> usize {
        let came = self.came.lock().unwrap().values().map(|&(original, fits)| image_takes(original, fits)).sum::<usize>();
        came + self.fetching.lock().unwrap().values().sum::<usize>() + super::vello::leaving()
    }

    /// Whether sharper copies of any in view wait
    fn waits_in_view(&self) -> bool {
        let view = *self.view.lock().unwrap();
        let in_view = |request: &Request| request.at.zip(view).is_some_and(|(at, view)| Rect::intersects2(&at, &view));
        self.queue.lock().unwrap().waiting.iter().any(|request| request.sharper.is_some() && in_view(request))
    }

    /// Bytes of the sharper copies that wait or are on their way
    fn sharper(&self) -> usize {
        let waiting = self.queue.lock().unwrap().waiting.iter().filter_map(|request| request.sharper).sum::<usize>();
        waiting + self.under_way()
    }

    /// Whether there's no room for more, and if so whether for those in view
    /// neither
    fn is_full(&self) -> Option<bool> {
        let room = self.room.lock().unwrap().filter(|room| room.at.elapsed() < ROOM_STANDS)?;
        (room.bytes == 0 || self.under_way() >= room.bytes).then_some(room.all)
    }

    pub fn send(&self, request: Request) {
        let view = *self.view.lock().unwrap();
        let mut queue = self.queue.lock().unwrap();
        // One as big is only yet to be taken in, which can be some passes
        // later while many come
        if self.came.lock().unwrap().get(&request.key).is_some_and(|&(original, fits)| super::run::fitted(original, request.width) == fits) {
            return;
        }
        if queue.keys.contains(&request.key) {
            let queued = queue.waiting.iter_mut().find(|queued| queued.key == request.key);
            if let Some(queued) = queued {
                queued.width = request.width;
                queued.sharper = queued.sharper.and(request.sharper);
                if rank(request.at, view) < rank(queued.at, view) {
                    queued.at = request.at;
                }
            }
        } else {
            queue.keys.insert(request.key.clone());
            queue.waiting.push(request);
        }
        self.added.notify_one();
    }

    pub fn set_view(&self, view: Rect) {
        *self.view.lock().unwrap() = Some(view);
    }

    /// The page there is to ask is `tab`'s from now on
    pub fn ask_of(&self, tab: Option<&str>) {
        // Locked so it's not missed between a look and a wait for it
        let mut queue = self.queue.lock().unwrap();
        let tab = tab.unwrap_or_default();
        let mut here = self.here.lock().unwrap();
        if here.as_deref() != Some(tab) {
            *here = Some(tab.into());
            queue.looked_up.clear();
            self.added.notify_all();
        }
    }

    /// Whether `tab`'s page is there to ask
    pub fn is_here(&self, tab: Option<&str>) -> bool {
        self.here.lock().unwrap().as_deref().is_none_or(|here| tab.is_none_or(|tab| tab == here))
    }

    /// Has what waits to take one stop waiting, for good
    pub fn stop(&self) {
        // Locked so it's not missed between a look and a wait for it
        let _queue = self.queue.lock().unwrap();
        self.stopped.store(true, std::sync::atomic::Ordering::Relaxed);
        self.added.notify_all();
    }

    /// The one nearest the middle of the view of those not being fetched
    /// already, waiting up to `timeout` for one. `fetched` once it's been
    pub fn take(&self, timeout: Duration) -> Option<Request> {
        let view = *self.view.lock().unwrap();
        let mut queue = self.queue.lock().unwrap();
        // In steps of a tenth of the view, so of those about as near, the
        // widest
        let key = |request: &Request| ((rank(request.at, view) * 10.0).floor() as i64, std::cmp::Reverse(request.width.max(0.0) as i64));
        let first = |queue: &Queue| {
            if self.holds.load(std::sync::atomic::Ordering::Relaxed) > 0 {
                return None;
            }
            let full = self.is_full();
            let fetching = self.fetching.lock().unwrap();
            if fetching.len() >= self.at_once() {
                return None;
            }
            let (mut first, mut waits) = (None, false);
            for (i, request) in queue.waiting.iter().enumerate() {
                let in_view = || request.at.zip(view).is_some_and(|(at, view)| Rect::intersects2(&at, &view));
                if request.sharper.is_some() && full.is_some_and(|all| all || !in_view()) {
                    waits = true;
                    continue;
                }
                let key = key(request);
                // Looked up only where it'd be the first, as it's few of
                // thousands that are
                if first.is_none_or(|(before, _)| key < before) && !fetching.contains_key(&request.key) && self.is_here(request.tab.as_deref()) {
                    first = Some((key, i));
                }
            }
            self.full.store(waits, std::sync::atomic::Ordering::Relaxed);
            first.map(|(_, i)| i)
        };
        let mut found = first(&queue);
        if found.is_none() && !self.stopped.load(std::sync::atomic::Ordering::Relaxed) {
            // Told once there's room while the view moves, but never waited
            // for longer than this
            let timeout = match self.full.load(std::sync::atomic::Ordering::Relaxed) {
                true if self.moves() => timeout.min(ROOM_STANDS),
                true => timeout.min(ROOM_LOOK),
                false => timeout,
            };
            queue = self.added.wait_timeout(queue, timeout).unwrap().0;
            found = first(&queue);
        }
        let request = queue.waiting.remove(found?);
        queue.keys.remove(&request.key);
        queue.looked_up.remove(&request.key);
        // One that's never been here is taken to be square
        let takes = request.sharper.unwrap_or_else(|| image_takes((1, 1), request.width.clamp(0.0, 4096.0) as u32));
        self.fetching.lock().unwrap().insert(request.key.clone(), takes);
        // One's told of each that's added, and more than one may be free to
        // take what's left
        if !queue.waiting.is_empty() {
            self.added.notify_one();
        }
        Some(request)
    }

    /// How many are fetched at once
    fn at_once(&self) -> usize {
        match self.bytes.load(std::sync::atomic::Ordering::Relaxed) {
            0 => FETCHES_LEAST,
            bytes => (FETCHING_BYTES / bytes).clamp(FETCHES_LEAST, FETCHES_MOST),
        }
    }

    /// One's been downloaded, of `bytes`
    pub fn downloaded(&self, bytes: usize) {
        let before = self.bytes.load(std::sync::atomic::Ordering::Relaxed);
        let now = if before == 0 { bytes } else { (before * 7 + bytes) / 8 };
        self.bytes.store(now.max(1), std::sync::atomic::Ordering::Relaxed);
    }

    /// With many waiting, those fetched next whose addresses aren't looked up
    /// yet, once few that are are left
    pub fn ahead(&self) -> Vec<String> {
        let view = *self.view.lock().unwrap();
        let mut queue = self.queue.lock().unwrap();
        let Queue { waiting, looked_up, .. } = &mut *queue;
        if waiting.len() < MANY_WAITING || looked_up.len() > LOOKED_UP / 2 {
            return Vec::new();
        }
        let mut next: Vec<(f32, &str)> = waiting
            .iter()
            .filter(|request| !looked_up.contains(&request.key) && self.is_here(request.tab.as_deref()))
            .map(|request| (rank(request.at, view), request.key.as_str()))
            .collect();
        if next.len() > LOOKED_UP {
            next.select_nth_unstable_by(LOOKED_UP, |a, b| a.0.total_cmp(&b.0));
            next.truncate(LOOKED_UP);
        }
        let next: Vec<String> = next.into_iter().map(|(_, key)| key.to_string()).collect();
        looked_up.extend(next.iter().cloned());
        next
    }

    /// Has those of `keys` none's begun to fetch not fetched, and says which
    /// they were
    fn forget_only(&self, keys: &crate::native_renderer::fast::HashSet<String>) -> Vec<String> {
        let mut queue = self.queue.lock().unwrap();
        let gone: Vec<String> = queue.waiting.extract_if(.., |request| keys.contains(&request.key)).map(|request| request.key).collect();
        for key in &gone {
            queue.keys.remove(key);
            queue.looked_up.remove(key);
        }
        gone
    }

    /// Has those none's begun to fetch not fetched, and says which they were
    /// and which are being fetched
    fn forget(&self) -> Vec<String> {
        let queued = std::mem::take(&mut *self.queue.lock().unwrap());
        queued.waiting.into_iter().map(|request| request.key).chain(self.fetching.lock().unwrap().keys().cloned()).collect()
    }

    /// How far from the middle of the view each waiting is, see `rank`
    #[cfg(test)]
    fn ranks(&self) -> Vec<f32> {
        let view = *self.view.lock().unwrap();
        self.queue.lock().unwrap().waiting.iter().map(|request| rank(request.at, view)).collect()
    }

    /// Image fill `key` has been fetched for `width`, `original` its size
    /// if it could be. What's been asked of it since goes if that came to
    /// the same
    pub fn fetched(&self, key: &str, width: f64, original: Option<(u32, u32)>) {
        let mut queue = self.queue.lock().unwrap();
        self.fetching.lock().unwrap().remove(key);
        if let Some(original) = original {
            let fits = super::run::fitted(original, width);
            if queue.keys.contains(key) {
                queue.waiting.retain(|queued| queued.key != key || super::run::fitted(original, queued.width) != fits);
                if !queue.waiting.iter().any(|queued| queued.key == key) {
                    queue.keys.remove(key);
                    queue.looked_up.remove(key);
                }
            }
            self.came.lock().unwrap().insert(key.to_string(), (original, fits));
        }
        self.added.notify_one();
    }

    /// The render thread's taken image fill `key` in as it came, so asked
    /// for again, it's needed again
    pub fn taken_in(&self, key: &str) {
        let Some((original, fits)) = self.came.lock().unwrap().remove(key) else { return };
        // It takes of the room till that's looked at again
        if let Some(room) = self.room.lock().unwrap().as_mut() {
            room.bytes = room.bytes.saturating_sub(image_takes(original, fits));
        }
    }
}

/// How far `at` is from the middle of `view`, in halves of the view's
/// diagonal, so within the view is about 1 or less. Where it's drawn isn't
/// known, just past the view's edge
fn rank(at: Option<Rect>, view: Option<Rect>) -> f32 {
    let (Some(at), Some(view)) = (at, view) else { return 1.0 };
    let center = view.center();
    let dx = (at.left - center.x).max(center.x - at.right).max(0.0);
    let dy = (at.top - center.y).max(center.y - at.bottom).max(0.0);
    dx.hypot(dy) / (view.width().hypot(view.height()) / 2.0).max(1e-6)
}

/// In a dev build with LIGMA_NATIVE_TRACE=1, frame and tile timings are
/// written to ligma-trace.txt in the temp folder
pub(super) fn tracing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| super::dev() && std::env::var("LIGMA_NATIVE_TRACE").is_ok_and(|value| value == "1"))
}

/// Dev tools: the units drawn with the most paths, traced for each Vello
/// render
fn sizing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LIGMA_NATIVE_VELLO_SIZES").is_some())
}

/// What there is by image, mostly of one or two, which are found quicker by
/// going over them than by their hash
struct Few<'a, T> {
    all: Vec<(&'a Name, T)>,
    /// Where they are, once there are more than `FEW`
    by_name: HashMap<&'a str, usize>,
}

const FEW: usize = 8;

impl<T> Default for Few<'_, T> {
    fn default() -> Self {
        Few { all: Vec::new(), by_name: HashMap::default() }
    }
}

impl<'a, T> Few<'a, T> {
    fn clear(&mut self) {
        self.all.clear();
        if !self.by_name.is_empty() {
            self.by_name.clear();
        }
    }

    fn at(&self, key: &Name) -> Option<usize> {
        if self.all.len() > FEW {
            return self.by_name.get(&**key).copied();
        }
        self.all.iter().position(|(name, _)| Arc::ptr_eq(name, key) || name == &key)
    }

    fn get(&self, key: &Name) -> Option<&T> {
        self.at(key).map(|at| &self.all[at].1)
    }

    fn get_mut(&mut self, key: &Name) -> Option<&mut T> {
        self.at(key).map(|at| &mut self.all[at].1)
    }

    /// One it doesn't have
    fn push(&mut self, key: &'a Name, value: T) {
        self.all.push((key, value));
        if self.all.len() > FEW {
            let from = self.by_name.len();
            self.by_name.extend(self.all.iter().enumerate().skip(from).map(|(at, (name, _))| (&***name, at)));
        }
    }

    fn iter(&self) -> impl Iterator<Item = &(&'a Name, T)> {
        self.all.iter()
    }
}

/// What `of` has for `key`, or what's `new` where it has none, copying the
/// key only then
fn noted<'a, K: for<'b> From<&'b str> + std::hash::Hash + Eq + std::borrow::Borrow<str>, T>(of: &'a mut HashMap<K, T>, key: &str, new: impl FnOnce() -> T) -> &'a mut T {
    if !of.contains_key(key) {
        of.insert(key.into(), new());
    }
    of.get_mut(key).unwrap()
}

/// Dev tools: Vello draws all of the view at once, with no tiles
fn vello_wholes() -> bool {
    #[cfg(test)]
    if WHOLES_IN_TEST.load(std::sync::atomic::Ordering::Relaxed) {
        return true;
    }
    super::switched!("LIGMA_NATIVE_VELLO_WHOLES")
}

/// Lines are written on a thread of their own, so tracing doesn't hold up
/// the thread tracing, and lines from different threads stay whole
pub(super) fn trace(line: impl FnOnce() -> String) {
    #[cfg(test)]
    if visual::bare() {
        return;
    }
    #[cfg(test)]
    let line = visual::heard(line());
    if tracing() {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        static LINES: std::sync::OnceLock<Option<std::sync::mpsc::Sender<String>>> = std::sync::OnceLock::new();
        let at = START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0;
        let lines = LINES.get_or_init(|| {
            let (send, lines) = std::sync::mpsc::channel::<String>();
            std::thread::Builder::new()
                .name("native-trace".into())
                .spawn(move || {
                    use std::io::Write;
                    let Ok(file) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("ligma-trace.txt")) else { return };
                    let mut file = std::io::BufWriter::new(file);
                    while let Ok(line) = lines.recv() {
                        let _ = writeln!(file, "{line}");
                        while let Ok(line) = lines.try_recv() {
                            let _ = writeln!(file, "{line}");
                        }
                        let _ = file.flush();
                    }
                })
                .ok()
                .map(|_| send)
        });
        if let Some(lines) = lines {
            let _ = lines.send(format!("{at:9.1} {}", line()));
        }
    }
}

struct Unit {
    /// Its key in Figma's render tree, or that of one before that draws the
    /// same
    slot: usize,
    bounds: Rect,
    /// Has a node in it drawn as Figma renders it, which its exact tiles
    /// want at their exact zoom
    custom: bool,
    /// Drawn the same alone as over what's drawn before it, so it can be
    /// drawn once into an image of its own (see `Painter::drawn`)
    alone: bool,
    place: Place,
    /// Draws other than over what's under it, see `TreeUnit::blends`
    blends: bool,
    /// The page's color may show in it
    on_page: bool,
    /// What its node draws, as it was when the unit was made, see
    /// `Tree::content`
    content: u64,
}

/// A unit as it's drawn: its picture, or an image of it drawn at the scale
/// wanted and where that goes, in device pixels at that scale
#[derive(Clone)]
enum Drawn {
    Picture(Picture),
    Image(Image, (f32, f32)),
    /// A thumb (see `Painter::thumb`): where it is on its page, in the
    /// page's pixels, the area it covers, in units, and whether it's drawn
    /// with what's under it, so it replaces that
    Paged(usize, Rect, Rect, bool),
    Thumb(Image, Rect, Rect, bool),
}

/// Where `drawn` is on a canvas `play` draws it on
fn placed(drawn: &Drawn, offset: (f32, f32), scale: f32) -> Option<Rect> {
    let Drawn::Picture(picture) = drawn else { return None };
    let at = picture.cull_rect();
    Some(Rect::new(at.left * scale + offset.0, at.top * scale + offset.1, at.right * scale + offset.0, at.bottom * scale + offset.1))
}

/// About how much there's to draw of `drawn` on `size`, going by how many
/// parts it's drawn of and how much of it is there
fn weight(drawn: &Drawn, offset: (f32, f32), scale: f32, size: (i32, i32)) -> usize {
    let (Drawn::Picture(picture), Some(at)) = (drawn, placed(drawn, offset, scale)) else { return IMAGE_WEIGHT };
    let mut shown = Rect::from_isize(size);
    let there = if shown.intersect(at) { shown.width() as f64 * shown.height() as f64 / (at.width() as f64 * at.height() as f64).max(1.0) } else { 0.0 };
    ((picture.approximate_op_count_nested(true) as f64 * there.min(1.0)).ceil() as usize).max(1)
}

/// Milliseconds since the epoch, as the page counts them
pub fn since_epoch_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |since| since.as_secs_f64() * 1000.0)
}

/// Plays `drawn` onto `canvas`, whose matrix is the identity, at `scale`
/// device pixels a unit, the page's origin at `offset`
fn play(canvas: &skia_safe::Canvas, drawn: &[Drawn], offset: (f32, f32), scale: f32) {
    for item in drawn {
        match item {
            Drawn::Picture(picture) => {
                canvas.save();
                canvas.translate(offset);
                canvas.scale((scale, scale));
                canvas.draw_picture(picture, None, None);
                canvas.restore();
            }
            Drawn::Image(image, (x, y)) => {
                canvas.draw_image(image, (offset.0 + x, offset.1 + y), None);
            }
            Drawn::Thumb(image, from, to, over) => {
                canvas.save();
                canvas.translate(offset);
                canvas.scale((scale, scale));
                let mut paint = Paint::default();
                paint.set_anti_alias(true);
                if *over {
                    paint.set_blend_mode(skia_safe::BlendMode::Src);
                }
                let sampling = SamplingOptions::new(FilterMode::Linear, MipmapMode::None);
                canvas.draw_image_rect_with_sampling_options(image, Some((from, skia_safe::canvas::SrcRectConstraint::Strict)), *to, sampling, &paint);
                canvas.restore();
            }
            Drawn::Paged(..) => {}
        }
    }
}

/// `px` rounded up to a power of two's square root
fn half_octave(px: f32) -> f32 {
    2f32.powf((px.max(1e-6).log2() * 2.0).ceil() / 2.0)
}

/// Where what custom effects drew is kept once Figma sends their node again
/// as another, shown till they've run on the new one: by Figma's id of the
/// node they're on and what they run on, as a group's run on each child
/// alone, all with the group's id, and moving a child doesn't change it
pub(super) fn stand_in(node: &str, content: u64) -> String {
    format!("{EFFECT}g{node}.{content}")
}

/// Where the last of what custom effects drew for node `node` over `area`
/// is kept, shown where Figma sends it again with what they run on changed
/// too, as it does over and over as a file loads, till they've run on that.
/// `to` has the place of what they ran on, which tells those as big in a
/// group from each other
pub(super) fn last_drawn(node: &str, area: Rect, to: &skia_safe::Matrix) -> String {
    format!("{EFFECT}n{node}.{:.0}x{:.0}.{:.0},{:.0}", area.width(), area.height(), to.translate_x(), to.translate_y())
}

/// The node and content the custom effects image `key` is of, for one of
/// the tree's, and which of its shader fills if it's one (see
/// `Tree::custom_effect` and `Tree::custom_fill`)
pub(super) fn tree_effect_of(key: &str) -> Option<(u32, u64, Option<usize>)> {
    let (id, rest) = key.strip_prefix(EFFECT)?.strip_prefix('t')?.split_once('.')?;
    let (content, fill) = match rest.split_once('.') {
        Some((content, fill)) => (content, Some(fill.parse().ok()?)),
        None => (rest, None),
    };
    Some((id.parse().ok()?, content.parse().ok()?, fill))
}

/// The level of pictures recorded for zoom `px`, but exact ones (see
/// `Painter::level`)
fn picture_level(px: f32) -> i32 {
    px.log2().round().clamp(-12.0, 8.0) as i32
}

/// Whether image `key` is one of those, shown till what's asked for in its
/// place comes. Nothing runs for it, so asked for itself it's never had
pub(super) fn stands_in(key: &str) -> bool {
    key.strip_prefix(EFFECT).is_some_and(|name| name.starts_with(['g', 'n']))
}

/// Side of the pages thumbs of units are drawn on, in pixels
const THUMB_PAGE: i32 = 2048;
/// Pages of thumbs kept at most, 16 MB each
const THUMB_PAGES: usize = 8;
/// Units wider than this at a thumb's scale are drawn as they are
const THUMB_SIDE: i32 = 1024;
/// Time a draw spends at most making thumbs from pictures, past which
/// thumbs of other powers stand in
const THUMB_TIME: Duration = Duration::from_millis(10);

/// A page of thumbs, filled in rows of thumbs of about the same height
struct ThumbPage {
    surface: Surface,
    /// Each row's top, height and how far it's filled
    rows: Vec<(i32, i32, i32)>,
    bottom: i32,
    used: u64,
    /// Counts the times it was cleared, which the thumbs on it went with
    generation: u64,
}

impl ThumbPage {
    fn place(&mut self, width: i32, height: i32) -> Option<skia_safe::IRect> {
        let height = (height + 7) / 8 * 8;
        for row in &mut self.rows {
            if height <= row.1 && height * 3 >= row.1 * 2 && row.2 + width <= THUMB_PAGE {
                let at = skia_safe::IRect::from_xywh(row.2, row.0, width, height);
                row.2 += width;
                return Some(at);
            }
        }
        if self.bottom + height > THUMB_PAGE || width > THUMB_PAGE {
            return None;
        }
        self.rows.push((self.bottom, height, width));
        let at = skia_safe::IRect::from_xywh(0, self.bottom, width, height);
        self.bottom += height;
        Some(at)
    }
}

/// A unit drawn on a page of thumbs (see `Painter::thumb`)
struct Thumb {
    page: usize,
    generation: u64,
    from: Rect,
    to: Rect,
    /// The picture it was drawn from, and whether that waited on images
    picture: u32,
    picture_level: i32,
    waiting: bool,
    counts: Counts,
    /// Thumbs made so far when it was made
    serial: u64,
    /// For a unit not drawn the same alone, what's under it, which it's
    /// drawn over (see `Painter::under`), else 0
    under: u64,
    /// The unit as it was drawn, see `Painter::mark`
    version: u64,
}

/// An image of a unit (see `Painter::drawn`)
struct Raster {
    image: Image,
    at: (i32, i32),
    /// How far into a pixel it's drawn from
    phase: (f32, f32),
    /// The picture it was drawn from
    picture: u32,
    used: u64,
}

/// GPU memory an image of a unit takes: D3D12 places textures in 64 KiB
/// pages, so a small one takes a whole page
fn footprint(image: &Image) -> usize {
    ((image.width() * image.height() * 4) as usize).div_ceil(64 << 10) * (64 << 10)
}

/// Widest image a unit is drawn into, past which it's played into each tile
const RASTER_SIDE: i32 = 1024;
/// GPU memory units' images take at most
const RASTER_BUDGET: usize = 32 << 20;
/// Units smaller than this on their longer side are played into each tile
/// rather than drawn into an image: they're rarely in more than one, and
/// far out there are thousands
const RASTER_MIN: i32 = 192;
/// Images of units made at most for a tile or view, so one far out doesn't
/// make hundreds at once
const RASTERS_A_DRAW: u32 = 16;

/// A unit as Vello draws it at a level: a fragment, nothing where it has
/// something only Skia draws, so it's encoded for each view, or why Vello
/// can't draw it. Made again once `stamp` isn't the unit's
struct Encoded {
    stamp: u64,
    /// Boxed, so looking over when each was used, as tens of thousands
    /// are, reads little memory
    made: Box<Result<super::vello::Fragment, String>>,
    used: Instant,
}

/// Pixels of Vello's image atlas, 8192 square at most, images and pages
/// may take, leaving room for how they're packed
const ATLAS_MOST: u64 = 8192 * 8192 * 3 / 4;

/// Times custom effects have been run, in tests
#[cfg(test)]
static EFFECTS_RUN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Tiles drawn in part whose other parts show an image that's since been
/// replaced, in tests
#[cfg(test)]
static OUTDATED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

#[cfg(not(test))]
fn atlas_most() -> u64 {
    ATLAS_MOST
}

/// Less room than there is, for tests, and the most of it a view took
#[cfg(test)]
static ATLAS_IN_TEST: [std::sync::atomic::AtomicU64; 2] = [std::sync::atomic::AtomicU64::new(ATLAS_MOST), std::sync::atomic::AtomicU64::new(0)];

#[cfg(test)]
fn atlas_most() -> u64 {
    ATLAS_IN_TEST[0].load(std::sync::atomic::Ordering::Relaxed)
}
/// Most levels coarser images are drawn at to fit Vello's atlas, each a
/// quarter of the room
const COARSEST_IMAGES: u32 = 4;

/// The longest side of a part of the view whose images are drawn coarser where
/// they don't fit at rest. Bigger ones are split up, as fewer are in each
const FINEST_PART: i32 = 128;

/// Whether that's why Vello couldn't draw a view
fn past_atlas(why: &str) -> bool {
    why.starts_with("images need") || why == "images past Vello's atlas"
}

/// How many times a tile's parts are begun to be drawn as fine as fits with
/// nothing new to draw, as where its images were let go of meanwhile
const FINER_TIMES: u32 = 3;

/// How long after they last were they're begun again past that. Never again,
/// a tile whose images took long to come was left coarser for good
const FINER_AGAIN: Duration = Duration::from_secs(5);

/// The most times any tile's were
#[cfg(test)]
static FINER_BEGUN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// How many more parts of tiles drawn so are to have run out of room
#[cfg(test)]
static NO_ROOM_IN_TEST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The four quarters of the part of a view at (`x`, `y`), `w` by `h`
fn quarters((x, y, w, h): (i32, i32, i32, i32)) -> [(i32, i32, i32, i32); 4] {
    let (left, top) = (w - w / 2, h - h / 2);
    [(x, y, left, top), (x + left, y, w - left, top), (x, y + top, left, h - top), (x + left, y + top, w - left, h - top)]
}

/// How long views are drawn in tiles after one was too big for Vello's
/// buffers
const TOO_BIG_FOR: Duration = Duration::from_secs(3);

/// A pass of the render loop past this is traced, step by step
const SLOW_PASS: Duration = Duration::from_millis(30);

/// Steps of a slow pass shorter than this aren't traced
const SLOW_STEP: Duration = Duration::from_millis(3);

/// Views Vello drew in tests, each time over that didn't fit and all told
#[cfg(test)]
static DRAWN_IN_TEST: [std::sync::atomic::AtomicUsize; 2] = [const { std::sync::atomic::AtomicUsize::new(0) }; 2];

/// Most levels blurs' sources are drawn coarser to fit their textures: what's
/// under deep glass no finer than the view, then all at half again each time
const COARSEST_BLURS: u32 = 4;

/// Most times Vello's started again after errors in `VELLO_RESTARTS_IN`,
/// past which Skia draws the view
const VELLO_RESTARTS: usize = 3;
const VELLO_RESTARTS_IN: Duration = Duration::from_secs(300);

/// How long the view stays still before tiles to stand in where Vello falls
/// behind are drawn
const VELLO_STILL: Duration = Duration::from_secs(1);

/// How often a whole view the GPU's still drawing while the view moves is
/// looked at again, should the GPU's fence passing not wake the thread
const UNCHECKED_LOOK: Duration = Duration::from_millis(8);

/// How long the view stays put before Vello draws it at once
const PAN_STILL: Duration = Duration::from_millis(300);

/// How long the view stays put before Vello draws it again from the
/// fraction of a pixel it's at, where tiles moved to it are softer. Figma's
/// frames are sharp as soon as a pan stops, so this is a few of its frames
const PHASE_STILL: Duration = Duration::from_millis(30);

/// How long after the view last moved tiles ahead of a zoom are drawn
const ZOOM_AHEAD: Duration = Duration::from_millis(30);

/// How long images Vello drew over the view count as in it
const IN_VIEW: Duration = Duration::from_secs(2);

/// How long a node's effects running holds up its next run
const EFFECT_PATIENCE: Duration = Duration::from_secs(5);

/// Has effects asked for run later, as if others' inputs took all they may
#[cfg(test)]
pub static INPUTS_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Whether effects put off stay so
#[cfg(test)]
pub static LATER_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Whole scenes being made away from the thread that draws wait while a test
/// has this
#[cfg(test)]
pub static MAKING_HELD: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Whether effects' inputs not run yet take as much as they may with one of
/// `bytes` more, or this pass has `spent` as long as it may drawing them, and
/// if so has effect `key` run later, see `Painter::effects_later`
fn inputs_full(inputs: &std::sync::atomic::AtomicUsize, bytes: usize, spent: Duration, later: &mut Vec<(String, f64)>, key: &str, width: f64) -> bool {
    let taken = inputs.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    let spent = if INPUTS_HELD.load(std::sync::atomic::Ordering::SeqCst) { INPUTS_A_PASS } else { spent };
    if spent < INPUTS_A_PASS && (taken == 0 || taken + bytes <= EFFECT_INPUTS) {
        return false;
    }
    later.retain(|(waiting, _)| waiting != key);
    later.push((key.to_string(), width));
    true
}

/// Bytes of effects' inputs drawn and not run yet at most, but for one
/// bigger alone. Each holds its texture till the effects' thread comes to it,
/// which with all a file has run as it opened came to hundreds of megabytes.
/// A few are enough for that thread to never wait for one
const EFFECT_INPUTS: usize = 24 << 20;

/// Time a pass spends at most drawing effects' inputs, past the last begun:
/// a few milliseconds each with much in them, 42 of a file's in one pass held
/// frames up 160 ms
const INPUTS_A_PASS: Duration = Duration::from_millis(5);

/// How long an edit waits for custom effects it needs run before it's shown
/// without them (see `effects_due`)
const EFFECTS_HOLD: Duration = Duration::from_millis(300);

/// The same where what they drew before can be shown meanwhile, which is
/// longer than most take, so each step shows its own, as Figma's do
const EFFECTS_SOON: Duration = Duration::from_millis(12);

/// How long effects that took longer aren't waited for again, so scrubbing
/// one that's slow isn't slower still
const EFFECTS_SLOW: Duration = Duration::from_secs(2);

/// Tiles across and down Vello draws at most at once, while they draw few
/// units. What it draws them into is no bigger than the view's
const BATCH_WIDE: usize = 4;
const BATCH_TALL: usize = 2;
/// Tiles as far as those can reach around the first
const BATCH_CELLS: usize = (2 * BATCH_WIDE - 1) * (2 * BATCH_TALL - 1);
/// Blocks of tiles drawn at once, the most first. No more than four, as what's
/// under glass and blurs is held as big as the block
const BATCHES: [(i32, i32); 5] = [(4, 1), (2, 2), (3, 1), (2, 1), (1, 2)];
/// Pixels of images Vello's atlas holds without taking much of the GPU's memory
const BATCH_IMAGES: u64 = 3 << 20;
/// Units the tiles Vello draws at once draw at most, past the first's
const BATCH_UNITS: usize = 1000;
/// Tiles kept drawn by Vello, 1 MB each, past those the view needs, with those
/// it's just moved off, which go once it's rested a while
const VELLO_TILES: usize = 64;
/// While it's zoomed, when those of the zooms passed are seldom shown again
const ZOOMED_TILES: usize = 32;
/// Those of the view, the furthest level and levels to zoom to once it's still
const RESTING_TILES: usize = 48;
/// Left for tiles the view's just moved off, however big the screen. With none,
/// a pan back and forth drew them all again each time
const PANNED_TILES: usize = 16;
/// Tiles with nothing in them kept, all of which share a texture
const BLANK_TILES: usize = 512;
/// Whether it's always past its budget of GPU memory
#[cfg(test)]
static PRESSED_IN_TEST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// How much longer each of Vello's views takes, in ms, as where the computer's
/// slow or busy, with a tile in each, as where they draw a lot. Half of it
/// once the images it draws with are asked for
#[cfg(test)]
static VELLO_PACE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Has Vello stop, as after an error, with the next tiles it draws not yet
/// checked
#[cfg(test)]
static STOP_VELLO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Has Vello lose its device as it's about to draw tiles
#[cfg(test)]
static LOSE_VELLO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Why the next so many tiles Vello's asked for can't be drawn
#[cfg(test)]
static FAIL_VELLO: std::sync::Mutex<(&str, usize)> = std::sync::Mutex::new(("", 0));
/// As LIGMA_NATIVE_VELLO_WHOLES
#[cfg(test)]
static WHOLES_IN_TEST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Tiles Vello's drawn, and of those at the level the view's drawn at the ones
/// let go of and drawn again
#[cfg(test)]
pub(super) static TILES_DRAWN: [std::sync::atomic::AtomicUsize; 2] = [const { std::sync::atomic::AtomicUsize::new(0) }; 2];
/// Parts Vello's drawn of whole views at rest, see `Chunked`
#[cfg(test)]
pub(super) static PARTS_DRAWN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// When Vello began drawing tiles, and at which level, while a test watches
#[cfg(test)]
static LEVELS_DRAWN: std::sync::Mutex<Option<Vec<(Instant, f32)>>> = std::sync::Mutex::new(None);
/// Tiles Vello's drawn over ones there already, and the pixels it drew of them
#[cfg(test)]
static DRAWN_AGAIN: [std::sync::atomic::AtomicUsize; 2] = [const { std::sync::atomic::AtomicUsize::new(0) }; 2];
/// Units encoded, units drawn, pixels Vello drew, units matched with those
/// before them, units looked at for changes, areas merged to patch, and what's
/// kept of units gone through to let go of what's of none
#[cfg(test)]
static WORK: [std::sync::atomic::AtomicUsize; 7] = [const { std::sync::atomic::AtomicUsize::new(0) }; 7];
/// Units looked at to find those over what's drawn
#[cfg(test)]
pub(super) static UNITS_LOOKED_AT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Has an edit made after this last till the next, however long that takes
/// to draw, as where the processor draws it takes longer than one lasts
#[cfg(test)]
static EDITS_LAST: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
/// Times said for those measured, so what a pass takes in goes by neither
/// the computer nor what else runs on it
#[cfg(test)]
static COUNTED: std::sync::Mutex<Option<Counted>> = std::sync::Mutex::new(None);
#[cfg(test)]
struct Counted {
    /// Time taking in a change is said to take, and drawing it
    change: Duration,
    draw: Duration,
    /// None is taken in yet, so those sent meanwhile pile up
    hold: bool,
    /// Changes each pass that had any took in, and whether all of them were
    /// drawn and handed over to be shown by its end
    passes: Vec<(u32, bool)>,
}
/// Why a tile isn't drawn yet: its units are encoded over several passes
const UNFINISHED: &str = "units encoded in part";
/// How long a pass encodes units for tiles at most, past which those made
/// are kept and the tile's drawn in a later pass, so a level with thousands
/// of units new to it, as one far out is, never holds frames back
const ENCODE_SLICE: Duration = Duration::from_millis(4);
const ENCODE_LEAST: Duration = Duration::from_millis(1);
/// How long into a pass more is begun: past it, what's still to be encoded
/// or drawn, and effects' inputs, are left to the next, as each up to its
/// own most came to tens of milliseconds together as a page opens, for which
/// tiles the GPU was done with and changes waited
const PASS_BEGINS: Duration = Duration::from_millis(4);

fn pass_begins() -> Duration {
    #[cfg(test)]
    return PASS_BEGINS_IN_TEST.lock().unwrap().unwrap_or(PASS_BEGINS);
    #[cfg(not(test))]
    PASS_BEGINS
}
#[cfg(test)]
static PASS_BEGINS_IN_TEST: std::sync::Mutex<Option<Duration>> = std::sync::Mutex::new(None);
/// In tests, passes that left something to the next, those that took in
/// images and drew as well, and those that left it to the next once more
#[cfg(test)]
static PASSES_CUT: [std::sync::atomic::AtomicUsize; 3] = [const { std::sync::atomic::AtomicUsize::new(0) }; 3];
/// In tests, the most units a pass encodes, and how many passes stopped there
#[cfg(test)]
static SLICE_IN_TEST: [std::sync::atomic::AtomicUsize; 2] = [std::sync::atomic::AtomicUsize::new(usize::MAX), std::sync::atomic::AtomicUsize::new(0)];
/// In tests, bytes of path data tiles' scenes were given room for, past what
/// the one before had
#[cfg(test)]
static SCENES_GREW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Most bytes of path data a unit's encoded at two or more levels finer
/// than a tile's has to stand in for it
const STAND_IN_MOST: usize = 256 << 10;
/// Most bytes of path data encoded at once for progressive blurs that others
/// of another zoom, with other steps, would stand in for, a couple of
/// milliseconds
const STEPPED_MOST: usize = 1 << 20;

/// The level Vello draws tiles at while the zoom goes out: the power of two
/// nearest it
fn level_near(px: f32) -> f32 {
    2f32.powf(px.max(1e-6).log2().round())
}

/// The nearest of the levels between the view and the furthest that Vello
/// keeps at rest: the power of two below it
fn level_below(px: f32) -> f32 {
    (px.max(1e-6).log2() - 1e-4).floor().exp2()
}

/// The level Vello draws tiles at while the zoom goes in: the power of two
/// at or past it, which frames only ever scale down
fn level_up(px: f32) -> f32 {
    2f32.powf(px.max(1e-6).log2().ceil())
}

/// How long fragments no view used are kept
const FRAGMENTS_KEPT: Duration = Duration::from_secs(3);
/// Has them all kept while drawing
#[cfg(test)]
static FRAGMENTS_STAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Time a view drawn while the zoom changes spends at most encoding units
/// at its level, past which those encoded at a level near it stand in
const ENCODE_ZOOMING: Duration = Duration::from_millis(6);
/// The same once it's settled, as the one before stays shown meanwhile
const ENCODE_SETTLED: Duration = Duration::from_millis(30);

/// Whether `encoded` is of the unit as it is, `stamp`, with the textures of
/// the images it draws those Vello has, none of those it's without here since,
/// and all it's drawn from in `tree`. Only what's drawn is drawn again as an
/// image comes, and this may be yet to be. One Vello can't draw is only of
/// use at its own level, to fall back to Skia
fn usable(encoded: &Encoded, stamp: u64, own: bool, images: &HashMap<String, Img>, tree: &Tree) -> bool {
    encoded.stamp == stamp
        && match &*encoded.made {
            Ok(fragment) =>
                fragment.pictures.iter().all(|(key, _, id)| images.get(&**key).is_some_and(|img| img.id() as u64 == *id))
                && fragment.asked.missing.iter().all(|(key, _)| images.get(&**key).is_none_or(|img| img.stale))
                && fragment.there(tree),
            Err(_) => own,
        }
}

struct Recorded {
    picture: Picture,
    /// How far into a pixel it's to be drawn from, where that matters
    phase: Option<(f32, f32)>,
    counts: Counts,
    missing: Vec<String>,
    /// Images it has nothing to draw for yet
    waiting: usize,
    /// Images it drew, and how wide each needs keeping for it
    uses: Vec<(String, f64)>,
}

const TILE: i32 = 512;

/// Textures kept to use again, past the GPU budget too
const SPARE: usize = 4;

/// Has Windows take back what the heap keeps of the memory let go of, which
/// it otherwise holds on to for good: blocks of up to a megabyte, and pools
/// of small ones for the next of their size. Nothing's allocated meanwhile,
/// a millisecond for each 10 MB or so. It's skipped if another thread's at the
/// heap just then, so it's asked again till it's done, unless `stopped`, and
/// once more if little came of it. Whether it was
pub fn give_back(stopped: impl Fn() -> bool) -> bool {
    let mut little = false;
    for again in 0..GIVE_BACK_TIMES {
        if again > 0 {
            std::thread::sleep(GIVE_BACK_AGAIN);
        }
        if stopped() {
            return false;
        }
        let before = private();
        if give_once().is_some() {
            if little || before.saturating_sub(private()) > GIVEN {
                return true;
            }
            little = true;
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    little
}

/// Has Windows do so once, and how long nothing could be allocated for it.
/// None if it was skipped
fn give_once() -> Option<Duration> {
    use windows::Win32::System::Memory::{GetProcessHeap, HeapOptimizeResources, HeapSetInformation};
    #[cfg(test)]
    {
        use std::sync::atomic::Ordering::SeqCst;
        ASKED.fetch_add(1, SeqCst);
        if SKIPPED_IN_TEST.load(SeqCst) > 0 && SKIPPED_IN_TEST.fetch_sub(1, SeqCst) > 0 {
            return None;
        }
    }
    // HEAP_OPTIMIZE_RESOURCES_INFORMATION: its version, then flags
    let how = [1u32, 0];
    let heap = unsafe { GetProcessHeap() }.ok()?;
    let began = Instant::now();
    let _ = unsafe { HeapSetInformation(Some(heap), HeapOptimizeResources, Some(how.as_ptr().cast()), std::mem::size_of_val(&how)) };
    // It says it's done either way
    Some(began.elapsed()).filter(|took| *took > SKIPPED)
}

/// Lets go of `all` a part at a time, each given back before the next, as
/// all of it at once held up whatever allocated just then for as long as it
/// takes. All of what's left at once when something's `stopped` it
fn let_go_in_parts<T>(mut all: Vec<T>, stopped: impl Fn() -> bool) {
    let (mut part, mut skipped) = (FIRST_PART, 0);
    while all.len() > part && !stopped() && skipped < GIVE_BACK_TIMES {
        // One that was skipped is given back before more is let go of
        if skipped == 0 {
            all.truncate(all.len() - part);
        } else {
            std::thread::sleep(GIVE_BACK_AGAIN);
        }
        let took = give_once();
        skipped = if took.is_none() { skipped + 1 } else { 0 };
        #[cfg(test)]
        LET_GO.lock().unwrap().push((part, took));
        match took {
            Some(took) if took > PART_MOST => part = (part / 2).max(FIRST_PART / 4),
            Some(took) if took < PART_MOST / 4 => part *= 2,
            _ => {}
        }
    }
}

/// How many of those let go of are first, and about how long giving one part
/// back may take
const FIRST_PART: usize = 64;
const PART_MOST: Duration = Duration::from_millis(1);

/// How many each part let go of had, and how long giving it back took
#[cfg(test)]
pub static LET_GO: std::sync::Mutex<Vec<(usize, Option<Duration>)>> = std::sync::Mutex::new(Vec::new());

/// How often it's asked again where it was skipped, and how many times
const GIVE_BACK_AGAIN: Duration = Duration::from_millis(20);
const GIVE_BACK_TIMES: usize = 200;

/// What's as good as all that was free
const GIVEN: usize = 4 << 20;

/// Longer than being skipped takes, which is a microsecond or so. With
/// nothing to give back it's a hundred and more
const SKIPPED: Duration = Duration::from_micros(30);

/// Counts what's told of: input, frames and the view moving
static STIRS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// What's free of the heap wasn't given back, as something stirred
static STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn stirs() -> u64 {
    STIRS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Something's about to be drawn, which nothing's to hold up
pub fn stir() {
    STIRS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// `give_back` on a thread of its own, which NVIDIA's driver gives Windows
/// back what its own heap has had free for a second as it ends, and else not
/// at rest. Not if something's stirred `since`
fn give_heaps_back(since: u64) {
    #[cfg(test)]
    GIVEN_BACK.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    // As nothing drawn waits for it either
    #[cfg(test)]
    super::clocks::THREADS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let _ = std::thread::Builder::new().name("ligma heaps".into()).spawn(move || {
        #[cfg(test)]
        super::clocks::THREADS_BEGUN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if !give_back(|| stirs() != since) {
            STOPPED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        #[cfg(test)]
        GIVING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(1200));
    });
}

/// What the process has to itself
fn private() -> usize {
    use windows::Win32::System::{ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX}, Threading::GetCurrentProcess};
    let mut held = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = std::mem::size_of_val(&held) as u32;
    let _ = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut held).cast(), size) };
    held.PrivateUsage
}

/// Times images have been gone over for ones to let go of while drawing
#[cfg(test)]
pub(super) static FITS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Has them gone over as often as they ever may be
/// How much longer each look over the images for those to let go of takes, in
/// ms, as with thousands of them in view, and how many looks there were
#[cfg(test)]
static FIT_LOOKS: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];
#[cfg(test)]
static FITS_ALWAYS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Times it's being given back, or about to be
#[cfg(test)]
pub static GIVING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many times what's free of the heaps was given back
#[cfg(test)]
pub static GIVEN_BACK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many times Windows was asked for it
#[cfg(test)]
pub static ASKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many more times it's as if Windows did nothing when asked
#[cfg(test)]
pub static SKIPPED_IN_TEST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Textures kept to use again once asleep
#[cfg(test)]
static SPARES_IN_TEST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Tiles' textures made ahead, for when none's free to use again
const MADE_AHEAD: usize = 2;

/// Tiles' textures made ahead and those let go of freed on a thread of its
/// own, as each took the render thread a millisecond
struct Maker {
    ready: Arc<std::sync::Mutex<Vec<Arc<Tex>>>>,
    work: Sender<Making>,
}

enum Making {
    /// Till there are this many
    Tiles(usize),
    Free(Vec<windows::Win32::Graphics::Direct3D12::ID3D12Resource>),
}

// D3D12 devices and resources are free-threaded
unsafe impl Send for Making {}

struct SendDevice(ID3D12Device);

unsafe impl Send for SendDevice {}

impl Maker {
    fn new(device: &ID3D12Device) -> Option<Self> {
        let ready: Arc<std::sync::Mutex<Vec<Arc<Tex>>>> = Arc::default();
        let (work, works) = std::sync::mpsc::channel::<Making>();
        let (made, device) = (ready.clone(), SendDevice(device.clone()));
        std::thread::Builder::new()
            .name("ligma textures".into())
            .spawn(move || {
                let device = device;
                while let Ok(making) = works.recv() {
                    match making {
                        Making::Tiles(count) => {
                            while made.lock().unwrap().len() < count {
                                let Some(tex) = Tex::new(&device.0, TILE, TILE) else { break };
                                made.lock().unwrap().push(tex);
                            }
                        }
                        Making::Free(resources) => drop(resources),
                    }
                }
            })
            .ok()?;
        Some(Self { ready, work })
    }

    /// A tile's texture made ahead, if there's one, and another made
    fn take(&self) -> Option<Arc<Tex>> {
        let tex = self.ready.lock().unwrap().pop();
        let _ = self.work.send(Making::Tiles(MADE_AHEAD));
        tex
    }
}

/// A whole view Vello's GPU work's been submitted for, not yet checked
struct Unchecked {
    layer: Layer,
    fence: u64,
    at: (i32, i32, u32),
    renders: usize,
    started: Instant,
    stats: String,
    rough: bool,
    /// What changed since it was drawn, as for a whole view shown
    patch: Vec<Rect>,
    /// And where photos came since, see `Whole::soft`
    soft: Vec<Rect>,
    /// Where images came sharper since, see `Whole::blurry`
    blurry: Vec<Rect>,
    /// The frame it's drawn as of
    seq: u64,
    /// As `Whole::came`
    came: u64,
}

/// The view Vello draws exactly once it's still, a part the size of a
/// tile a pass, so the GPU's never held long, nor Vello's buffers made big
/// for all of it at once, which dense views took a second of the GPU for
struct Chunked {
    at: (i32, i32, u32),
    phase: (f32, f32),
    tex: Arc<Tex>,
    /// The parts drawn so far of `parts`, each its corner and size in the
    /// view, the middle first
    next: usize,
    parts: Vec<(i32, i32, i32, i32)>,
    counts: Counts,
    started: Instant,
    seq: u64,
    /// `Painter::edits` when it started: its parts drawn before any since
    /// are out of date
    edits: u64,
    /// Where images came sharper since its first part was drawn, see
    /// `Whole::blurry`. It's drawn to its end, as one started again each
    /// time would never be while many come
    blurry: Vec<Rect>,
    /// Where photos came since in parts drawn, in units, to have them before
    /// it's shown: what's shown meanwhile has them, and they'd go and come
    /// back
    soft: Vec<Rect>,
    /// Times parts were drawn again for those
    again: usize,
    /// `Painter::arrivals` when it started, or its parts drawn again did:
    /// what's drawn otherwise as of later ones may show photos it's without
    came: u64,
}

impl Chunked {
    /// Whether what's in `area`, in units, shows in a part drawn already, or
    /// begun
    fn has_drawn(&self, area: &Rect) -> bool {
        let reach = reach_of(area, (self.at.0, self.at.1), self.phase, f32::from_bits(self.at.2));
        self.parts[..(self.next + 1).min(self.parts.len())].iter().any(|&(x, y, w, h)| skia_safe::IRect::intersects(&reach, &skia_safe::IRect::from_xywh(x, y, w, h)))
    }
}

/// Most times `Chunked` has parts drawn again for photos that came, as each
/// takes far less than the last while they do
const CHUNKED_AGAIN: usize = 8;

/// Longest an image that couldn't be had waits to be asked for again
const FAILED_MOST: Duration = Duration::from_secs(30);

/// How long since an image last came in before the furthest level's tiles
/// are drawn again for what changed
const IMAGES_QUIET: Duration = Duration::from_secs(1);
/// Levels between the view and the furthest drawn ahead till then. Each is
/// drawn again as images come, over and over as a file opens, and all of
/// them took more than half of what that kept the processor busy with, and a
/// hundred MB of encoded shapes where it takes the most memory
const LEVELS_COMING: usize = 1;
/// How often, while images keep coming in, the furthest level's tiles are
/// drawn again for what changed anyway, as zooming out shows them, and as
/// they were before images came they'd show the file as it was opening
const FAR_EVERY: Duration = Duration::from_secs(2);
/// How long after an image the levels between, which show for a moment as the
/// view zooms, are drawn again for it, and how long at most while more come:
/// photos had again come one after another, and each had them drawn again
const LEVELS_QUIET: Duration = Duration::from_millis(100);
const LEVELS_EVERY: Duration = Duration::from_secs(1);
/// How long one tile of those levels, drawn by itself past half the images'
/// budget, waits at most for the next of its photos
const LEVELS_WAIT: Duration = Duration::from_secs(5);
/// How long after an edit out of view the levels standing in as the view
/// zooms out are drawn again for it, and how long at most while more come, as
/// others work in the file
const UNSEEN_QUIET: Duration = Duration::from_secs(2);
const UNSEEN_MOST: Duration = Duration::from_secs(10);
/// How long what comes out of view can be more of a page that's opening,
/// which others' edits may keep from ever being still
const OPENING_MOST: Duration = Duration::from_secs(30);

/// A view drawn a part at a time: its corner and zoom, its phase and as of
/// which edit
type Chunks = ((i32, i32, u32), (f32, f32), u64);

/// Why Vello couldn't draw a tile, which Skia draws meanwhile
struct Cant {
    why: String,
    /// When it's to try again, unless it never could
    again: Option<Instant>,
    /// How long it waits to, twice as long each time
    wait: Duration,
    /// Whether it had stopped, as after an error, maybe over another tile
    stopped: bool,
    /// It's trying again
    trying: bool,
}

/// Whether what Vello says it couldn't draw a tile for comes from what's in
/// the tile, so it never could till that changes. Anything else, such as no
/// memory just then, may pass
fn lasts(why: &str) -> bool {
    ["too big", "images past Vello's atlas", "atlas full", "image Vello can't draw", "blur bigger than its texture", "blurs past their texture"].iter().any(|lasting| why.starts_with(lasting))
}

/// The whole view, see `Painter::draw_whole`
struct Whole {
    layer: Layer,
    /// Its corner in device pixels and its zoom, as bits
    at: (i32, i32, u32),
    /// Something in it changed since, past drawing again where
    stale: bool,
    /// Where something in it changed since, in units, to draw again: all
    /// it's out of date in, so what it shows is never taken as up to date
    /// where it isn't, nor left out of date where it's not drawn again
    patch: Vec<Rect>,
    /// Where only photos it was drawn without came since, in units, to draw
    /// again too, and shown as it is meanwhile: it's right but for those,
    /// where what else there is may be without photos it has, which would go
    /// and come back
    soft: Vec<Rect>,
    /// The render queue's fence passes this once the GPU has drawn it
    fence: u64,
    /// Changes with what's drawn in it
    serial: u64,
    /// Drawn by Vello with some units encoded at other levels, to draw
    /// again exactly
    rough: bool,
    /// Drawn by Vello, all of it at its zoom
    vello: bool,
    /// The frame it's drawn as of, everything changed since in `patch`
    seq: u64,
    /// `Painter::arrivals` as of which it has all photos
    came: u64,
    /// Where edits were drawn between layers since, or images came sharper,
    /// in units, to draw again at rest. Where Vello drew all there is again
    /// it's as good as drawn whole: all of it was drawn again at rest for
    /// each photo that came, most of what a file still loading took
    blurry: Vec<Rect>,
}

impl Whole {
    /// As `Layer::photos`. One that came along with others come sharper is in
    /// `blurry`, not `soft`
    fn photos(&self) -> u64 {
        if self.soft.is_empty() && self.blurry.is_empty() { u64::MAX } else { self.came }
    }

    /// It's of `at`, and has all of a view `width` by `height` in it, as a
    /// window's made bigger with its corner and zoom as they were
    fn covers(&self, at: (i32, i32, u32), width: i32, height: i32) -> bool {
        self.at == at && self.layer.covers(at, width, height)
    }

    /// Nothing changed since it was drawn, but for photos that came
    fn is_right(&self) -> bool {
        !self.stale && self.patch.is_empty()
    }

    /// Nothing in it is to be drawn again
    fn is_done(&self) -> bool {
        self.is_right() && self.soft.is_empty()
    }

    /// All to draw again of it, in units
    fn due(&self) -> Vec<Rect> {
        self.patch.iter().chain(&self.soft).copied().collect()
    }
}

/// Those of `areas` that show in a whole view, as one hidden for a change off
/// it would show tiles meanwhile, a fraction of a pixel off
fn within_whole<'a>(areas: &'a [Rect], layer: &Layer) -> impl Iterator<Item = Rect> + 'a {
    // As far as what changed reaches (see `reach_of`)
    let reach = DIRT_REACH as f32 / layer.px;
    let at = Rect::from_xywh(layer.x as f32 / layer.px, layer.y as f32 / layer.px, layer.tex.width as f32 / layer.px, layer.tex.height as f32 / layer.px).with_outset((reach, reach));
    areas.iter().filter(move |area| Rect::intersects2(&at, area)).copied()
}

/// How far past what changed drawing it again reaches, in pixels
const DIRT_REACH: i32 = 3;

/// Most of a tile's out of date parts noted apart
const TILE_DIRT: usize = 8;

/// Pixels around what's out of date of a tile that a patch of it draws too,
/// for edges smoothed over a pixel either side
const PATCH_EDGE: i32 = 2;

/// Pixels a side of the parts Vello draws, see `vello::RenderParams::parts`
const PART: i32 = 16;
/// Of those, as many rectangles at most
const PARTS: usize = 8;
/// As many places in a tile are noted at most where images came sharper
const TILE_SOFT: usize = 24;

/// `rects` as no more than `most`, those together that cover the least more
/// as one. Any two that cover no more so are one anyway
fn fewer(rects: &mut Vec<skia_safe::IRect>, most: usize) {
    let size = |rect: &skia_safe::IRect| rect.width() as i64 * rect.height() as i64;
    let both = |a: &skia_safe::IRect, b: &skia_safe::IRect| skia_safe::IRect::from_ltrb(a.left.min(b.left), a.top.min(b.top), a.right.max(b.right), a.bottom.max(b.bottom));
    loop {
        let pairs = (0..rects.len()).flat_map(|b| (0..b).map(move |a| (a, b)));
        let Some((more, a, b)) = pairs.map(|(a, b)| (size(&both(&rects[a], &rects[b])) - size(&rects[a]) - size(&rects[b]), a, b)).min() else { return };
        if more > 0 && rects.len() <= most {
            return;
        }
        rects[a] = both(&rects[a], &rects[b]);
        rects.swap_remove(b);
    }
}

/// The pixels of a texture at (`x`, `y`) and `phase` of a pixel further at
/// `px` that changing `area` leaves out of date, as far as drawing it
/// reaches. What a patch for it draws again at least
fn reach_of(area: &Rect, (x, y): (i32, i32), phase: (f32, f32), px: f32) -> skia_safe::IRect {
    let (x, y) = (x as f32 + phase.0, y as f32 + phase.1);
    let at = Rect::from_ltrb(area.left * px - x, area.top * px - y, area.right * px - x, area.bottom * px - y).round_out();
    skia_safe::IRect::with_outset(&at, (DIRT_REACH, DIRT_REACH))
}

/// What's in `rect` of a texture, in units, that drawing `rect` again leaves
/// as good as new, see `reach_of`
fn within_rect(rect: &skia_safe::IRect, (x, y): (i32, i32), phase: (f32, f32), px: f32) -> Rect {
    // A pixel more, as it's rounded out, but of one cut short at the view's
    // edge
    let inset = |length: i32| (DIRT_REACH + 1).min((length - 1) / 2);
    let rect = Rect::from(rect.with_inset((inset(rect.width()), inset(rect.height()))));
    let (x, y) = (x as f32 + phase.0, y as f32 + phase.1);
    Rect::from_ltrb((rect.left + x) / px, (rect.top + y) / px, (rect.right + x) / px, (rect.bottom + y) / px)
}

/// Most of a whole view's parts to draw again at rest noted apart
const BLURRY: usize = 256;

/// Notes `area` out of date in `dirt`, as one rect around all of it once
/// there's more than `most`, as many make each frame slower to compose
fn soil(dirt: &mut Vec<Rect>, area: Rect, most: usize) {
    if area.is_empty() || dirt.iter().any(|had| had.left <= area.left && had.top <= area.top && had.right >= area.right && had.bottom >= area.bottom) {
        return;
    }
    dirt.push(area);
    if dirt.len() > most {
        let all = dirt.iter().skip(1).fold(dirt[0], |all, area| Rect::from_ltrb(all.left.min(area.left), all.top.min(area.top), all.right.max(area.right), all.bottom.max(area.bottom)));
        *dirt = vec![all];
    }
}

/// Notes `new` in what's noted out of date of a tile, `was` it before, as
/// with all of it none's noted
fn soil_tile(dirt: &mut Vec<Rect>, was: bool, new: Vec<Rect>, most: usize) {
    if was && dirt.is_empty() {
        return;
    }
    for area in new {
        soil(dirt, area, most);
    }
}

/// `dirt`, in units, in the pixels of `layer`'s texture, as far as drawing
/// reaches past what changed. All of it if there's none, as for what's out
/// of date anywhere
fn dirt_in(dirt: &[Rect], layer: &Layer) -> Vec<skia_safe::IRect> {
    let whole = skia_safe::IRect::from_wh(layer.tex.width, layer.tex.height);
    if dirt.is_empty() {
        return vec![whole];
    }
    dirt.iter().filter_map(|area| skia_safe::IRect::intersect(&reach_of(area, (layer.x, layer.y), layer.phase, layer.px), &whole)).collect()
}

/// After a change, how long the whole view is kept up with every frame, as
/// Figma does, rather than tile by tile
const EDITING: Duration = Duration::from_millis(400);
/// As where that's over before anything's drawn, on a slow computer, or if 2
/// once the whole view's been drawn, which makes it 1
#[cfg(test)]
static LATE_IN_TEST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The slots and bounds of the units `Painter::rebuild_units` last matched
/// others with, and how many before and after them it left as they were
#[derive(Default)]
struct Replaced {
    start: usize,
    end: usize,
    units: Vec<(usize, Rect)>,
}

/// While something's edited, what's under the units it changes in the whole
/// view, drawn once and kept by Vello, so each frame only those units and
/// what's over them are drawn again, over it, where they change. The whole
/// view drawn again each frame took the GPU 10 milliseconds and more, most
/// of it what's under, longer than Figma's frames come apart while
/// something's dragged
struct Strata {
    at: (i32, i32, u32),
    /// The view's, which is made another with its corner where it was too
    size: (i32, i32),
    phase: (f32, f32),
    /// Under what changes, over it where it's all drawn over what's under
    /// it as is, and between, each by the first and last units it's of and
    /// what they are, none for no units shown
    layers: [Option<(usize, usize, u64)>; 3],
    /// Of each, the images it drew sharper and when it was drawn, each
    /// drawn again alone
    sharper: [u64; 3],
    built: [Instant; 3],
    /// Of each, which borders in another end what's in it, see `Under`
    borders: [u64; 3],
    /// The units each shows, as of when it was drawn, see `Member`
    members: [Vec<Member>; 3],
}

/// What a unit's cut to besides its own edge, where an opaque border's over
/// that in another of the pictures `Strata` keeps, or in none: which of its
/// clips has that edge, none for its own, an outline under the border and
/// where that is. Each picture has pixels partly covered, so what's in one
/// shows past the border in another through the edge both are cut at
type Under = (Option<usize>, skia_safe::Path, skia_safe::Matrix);

/// A unit a layer `Strata` keeps shows: its slot, mark (see
/// `Painter::mark`) and when an image it drew last came sharper
type Member = (usize, u64, Option<u64>);

/// How often what `Strata` keeps is drawn again for images under what's
/// edited coming sharper, as they come several times as an edit starts,
/// drawn again each time at first. Exact once the edit's done
const STRATA_SHARPER: Duration = Duration::from_millis(300);

/// How long a unit counts as changing since it last did, so units an
/// edit's first frame splits apart, new once, are soon kept with what's
/// under what changes, not drawn again with it each frame
const CHANGED_LATELY: Duration = Duration::from_millis(250);

/// Changed areas past which the whole view is drawn again, rather than each
const PATCHES: usize = 24;

/// Changed areas past which those mostly over each other aren't looked for
/// one by one
const MERGED_MOST: usize = 128;
/// Most units drawn again exactly in a patch of the whole view
const PATCH_UNITS: usize = 160;
/// Vello patches of the whole view, and its corner, are on a grid of this
/// many pixels, which tiles are on too: Vello cuts edges where its squares of
/// 16 pixels meet, which puts the odd one off by a sample from elsewhere, and
/// blurs drawn smaller and back come out a little otherwise
const PATCH_GRID: i32 = 64;

/// Where on the grid the whole view starts, and how long it is, for one `from`
/// one pixel `to` another with the `view` in it, as near as it can and still
/// have all of that. As long wherever it is, in steps, so the texture of one
/// is used again for the next
fn whole_along(from: i32, to: i32, view: (i32, i32)) -> (i32, i32) {
    let step = |size: i32| (size + 127) / 128 * 128;
    let near = (from + PATCH_GRID / 2).div_euclid(PATCH_GRID) * PATCH_GRID;
    let start = if near <= view.0 { near } else { from.div_euclid(PATCH_GRID) * PATCH_GRID };
    (start, step(to - from).max(step(view.1 - start)))
}

/// An image on the GPU once, with its mipmaps, and outside Skia's cache:
/// left to the cache, layers drawn in a frame push images out, and each is
/// uploaded and its mipmaps made again next frame. One drawn on the GPU is
/// read back first, so Skia makes its mipmaps on the CPU, as it does
/// correctly, rather than on the GPU (see `draw::sampled`)
fn upload(context: &mut skia_safe::gpu::DirectContext, image: Image) -> Image {
    let _purpose = super::gpu_census::purpose("image");
    let pixels = if image.is_texture_backed() { image.make_raster_image(&mut *context, None) } else { Some(image.clone()) };
    pixels
        .and_then(|pixels| skia_safe::gpu::images::texture_from_image(context, &pixels, skia_safe::gpu::Mipmapped::Yes, skia_safe::gpu::Budgeted::No))
        .unwrap_or(image)
}

/// Times the render thread waited for the GPU to draw tiles
#[cfg(test)]
static WAITED_FOR_TILES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Images of what effects drew that were others' already
#[cfg(test)]
static SHARED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Images the render thread copied to the GPU itself
#[cfg(test)]
static UPLOADED_HERE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `img` `halvings` times half as big, its mipmap levels from that far down
/// on copied on the GPU, as if it had been had that big. What effects drew
/// has none, nor has it after, as Skia making those on the GPU leaves textures
/// it records wrongly (see `draw::sampled`). Not yet submitted, it's drawn
/// smaller: small ones on `sheet`, made once for all of a pass, and copied off
/// it: textures that can be drawn on would each take 64 KiB at least, spread
/// among those drawn on for a moment, whose heaps then stay. One `alone`, for
/// Skia to draw, isn't put among others, see `sheets`
fn halved(gpu: &mut Gpu, sheet: &mut Option<Surface>, img: &Img, halvings: u32, alone: bool) -> Option<Img> {
    // In a sheet, as those that come as small are
    let size = ((img.image.width() as u32 >> halvings).max(1), (img.image.height() as u32 >> halvings).max(1));
    if img.cell.is_some() || !alone && super::sheets::wants(size) && img.image.has_mipmaps() {
        if let Some(cell) = gpu.to_cell(img, halvings) {
            let image = super::uploads::without_pixels((size.0 as i32, size.1 as i32).into())?;
            return Some(Img { image, cell: Some(cell), uploaded: None, known: None, ..img.clone() });
        }
        if img.cell.is_some() {
            return None;
        }
    }
    let mut paint = Paint::default();
    paint.set_blend_mode(skia_safe::BlendMode::Src);
    let image = if img.image.has_mipmaps() {
        gpu.level(&img.image, halvings)?
    } else {
        // What effects drew has no levels: halved a step at a time, each
        // pixel sampled between four, their mean, as a level is made
        let mut image = img.image.clone();
        let linear = SamplingOptions::new(FilterMode::Linear, MipmapMode::None);
        for _ in 0..halvings {
            let (w, h) = ((image.width() >> 1).max(1), (image.height() >> 1).max(1));
            image = drawn_smaller(gpu, sheet, &image, (w, h), linear, &paint)?;
        }
        image
    };
    Some(Img { image, original: img.original, area: img.area, opaque: img.opaque, stale: img.stale, uploaded: None, known: None, cell: None })
}

/// How wide and high what `halved` draws small images on is, bigger than
/// any it draws there, as Skia copies only parts of a surface
const SHEET: i32 = 513;

/// `image` drawn `w` by `h` big, on `sheet` if that's small, see `halved`
fn drawn_smaller(gpu: &mut Gpu, sheet: &mut Option<Surface>, image: &Image, (w, h): (i32, i32), sampling: SamplingOptions, paint: &Paint) -> Option<Image> {
    if w >= SHEET || h >= SHEET {
        let mut surface = gpu.own_surface(w, h, 0)?;
        surface.canvas().draw_image_rect_with_sampling_options(image, None, Rect::from_iwh(w, h), sampling, paint);
        return Some(surface.image_snapshot());
    }
    if sheet.is_none() {
        *sheet = gpu.own_surface(SHEET, SHEET, 0);
    }
    let sheet = sheet.as_mut()?;
    sheet.canvas().draw_image_rect_with_sampling_options(image, None, Rect::from_iwh(w, h), sampling, paint);
    sheet.image_snapshot_with_bounds(skia_safe::IRect::from_wh(w, h))
}

/// Time a pass of the render thread spends at most making images smaller
/// on the GPU, the rest left for the passes after
const MAKE_SMALLER_A_PASS: Duration = Duration::from_millis(3);
/// As many of them are handed to the GPU at once: what they take is known
/// only then, and hundreds were recorded in the time a pass has, which took
/// 40 ms more to hand over
const MADE_SMALLER_AT_ONCE: usize = 4;

/// How often it's looked into whether small images are spread over more heaps
/// than they need, the time a pass spends at most moving them together, and
/// how many are handed to the GPU at once
const GATHER_AGAIN: Duration = Duration::from_millis(500);
const GATHER_A_PASS: Duration = Duration::from_millis(1);
const GATHERED_AT_ONCE: usize = 16;
/// Whether that's done, and how many were moved
#[cfg(test)]
static GATHERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
#[cfg(test)]
static GATHERED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Whether a pass has no time for them, so makes as few as it can, and the
/// most one has made and all have
#[cfg(test)]
#[derive(Default)]
struct MadeSmaller {
    no_time: std::sync::atomic::AtomicBool,
    most: std::sync::atomic::AtomicUsize,
    all: std::sync::atomic::AtomicUsize,
}

#[cfg(test)]
static MADE_SMALLER: std::sync::LazyLock<MadeSmaller> = std::sync::LazyLock::new(Default::default);

/// An image to make smaller, see `Painter::make_smaller`
struct Smaller {
    key: String,
    /// How wide it's needed, or none if it's not
    width: Option<f64>,
    /// Even if it came bigger lately
    forced: bool,
    /// How wide the view showed it as that was found, if it did
    shown: Option<f32>,
    /// How wide it was asked for as that was found
    asked: Option<f64>,
    /// Whether it was out of the view then, and still is as it zooms in
    out_of_view: bool,
}

/// Bytes of a whole scene from which it's made on another thread, as less
/// takes a couple of milliseconds
const WHOLE_AHEAD: usize = 512 << 10;

/// Time a pass of the render thread spends at most taking in images that
/// came, past the first, the rest left for the passes after
const IMAGES_A_PASS: Duration = Duration::from_millis(6);

/// Time a pass of the render thread spends taking in changes that come
/// while it does at least, past which those still to come wait for the next
const FRAMES_A_PASS: Duration = Duration::from_millis(8);
/// Or this many times as long as the pass before took to draw, if that's
/// longer, so showing them on the way holds up the last by little
const FRAMES_FOR_DRAWING: u32 = 8;
/// And no longer than this, as nothing new is on screen meanwhile
const FRAMES_A_PASS_MOST: Duration = Duration::from_millis(250);

/// How long what's drawn of a scene is kept once outline mode's on, for when
/// it's only looked at a moment
const OUTLINED_KEPT: Duration = Duration::from_secs(5);

/// Images are kept as big as they were ever needed, which drawn with
/// mipmaps shows the same as a smaller copy, till together they pass this
/// many bytes. Then those needed longest ago go, never any in view, down
/// to three quarters of it, so it's seldom. Of those out of view, going round
/// a file, a quarter as many are as good as 128 MB: as many come again, and
/// what's in view is sharp as soon
const IMAGES_BUDGET: usize = 32 << 20;
/// And past that at most, four times what came back after it was let go since the
/// view last rested, in a quarter of the GPU memory that's free. Going round
/// a file, what any one view needs is well past the budget, so each let go of
/// the last one's, and 260 images were had 3,075 times in 45 s
const IMAGES_BACK_MOST: usize = 64 << 20;

/// Less in tests, whose files have few images
#[cfg(test)]
static IMAGES_BUDGET_IN_TEST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(IMAGES_BUDGET);

/// Tests: how long each pass of the render thread was busy, in ms
#[cfg(test)]
static PASSES: std::sync::Mutex<Vec<f64>> = std::sync::Mutex::new(Vec::new());
/// Bytes of images, of Skia's cache, of what's unused in it, and of images
/// let go of that Vello's pictures keep, before it waits for each pass
#[cfg(test)]
static HOLDS: [std::sync::atomic::AtomicUsize; 4] = [const { std::sync::atomic::AtomicUsize::new(0) }; 4];

fn budget_of_images() -> usize {
    #[cfg(test)]
    return IMAGES_BUDGET_IN_TEST.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(test))]
    IMAGES_BUDGET
}

/// What images may take with those seen lately but no longer near the view:
/// past it they're made small too, longest since seen first. Each kept for
/// `NEEDED_FOR` whatever they took together, zooming in on a file held all
/// that was seen on the way, 300 MB of it, for ten seconds
fn seen_most() -> usize {
    budget_of_images() / 2 * 3
}

/// Though not those seen this lately, as Figma sends nodes again as others
/// while a file loads, and till those are drawn nothing says it uses them
const JUST_SEEN: Duration = Duration::from_millis(300);

/// What the process's GPU memory may grow to past where it is at rest,
/// before what's kept only in case it's needed again is let go and no more
/// is kept, so moving the view takes about what resting does
const HEADROOM: u64 = 48 << 20;
/// How long Skia keeps what it could use again but hasn't while drawing
const UNUSED: Duration = Duration::from_millis(250);
/// Bytes of that at most while Vello draws, see `let_go_of_unused`
const UNUSED_MOST: usize = 24 << 20;
/// How often images past the budget are let go while the view moves
const FIT_SOON: Duration = Duration::from_millis(250);
/// Or once this many bytes more have come since, though not sooner than
/// this after the last time: a hundred megabytes and more came between two
const FIT_GREW: usize = 32 << 20;
const FIT_AGAIN: Duration = Duration::from_millis(30);
/// Nor for less than this many times as long as the last look for them took,
/// so it's a small part of the time however many images there are
const FIT_SPARING: u32 = 10;
/// Times an image out of view is had bigger soon after it was made smaller,
/// past which it's kept as it is, see `floors`
const FLOOR_TIMES: u32 = 3;
/// How long after the view last moved photos stay for where it may go next
const GOES_ON: Duration = Duration::from_secs(1);
/// Times as wide as an image in view is asked for that it's kept at to draw
/// as it did bigger: at 2 texels a pixel, as with 4 the mipmap level with
/// half as many is drawn
const DRAWS_SAME: f64 = 2.0 / 1.25 / super::vello::ASKED;
/// Images let go are kept this many pixels on their longest side, so
/// there's something to show where they're drawn till they come again
const PLACEHOLDER: i32 = 256;
/// Bytes of those kept of images nothing near the view draws, once it's
/// been at rest for long, and twice that till then, as the furthest level's
/// tiles draw them again after an edit
const PLACEHOLDERS: usize = 16 << 20;
/// Less of them in tests, whose files have few images
#[cfg(test)]
static PLACEHOLDERS_IN_TEST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(PLACEHOLDERS);

fn placeholders() -> usize {
    #[cfg(test)]
    return PLACEHOLDERS_IN_TEST.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(test))]
    PLACEHOLDERS
}
/// How long an image stays as big as it was last needed near the view.
/// Made smaller sooner, panning back and forth over a file of many images
/// had them again at one size and the other every few seconds, each time
/// fetched, decoded and uploaded again and what draws them drawn again,
/// blurrier then sharper
const NEEDED_FOR: Duration = Duration::from_secs(10);
/// How long what custom effects drew is kept once it's come. Nothing says a
/// tile needs it till it's drawn with it, and let go of before, it was asked
/// for again, came and went a few times a tile
const EFFECT_NEW: Duration = Duration::from_secs(1);
/// How long one is kept bigger than anything in the view takes, moving or not, and how often it's looked for those that are. Bigger
/// again takes about 50 ms, a smaller copy shown meanwhile, and close up a
/// few of those gone by took more than all that's in view
const UNSEEN_FOR: Duration = Duration::from_secs(5);

/// How long it is at most between looks for those, however long a look takes.
/// One that took a slow computer a third of a second had none be let go of for
/// the next minute
const UNSEEN_LOOK_MOST: Duration = Duration::from_secs(2);
const UNSEEN_LOOK: Duration = Duration::from_secs(1);
/// About how big those out of view are kept, for that copy to be a fair one
const UNSEEN_KEPT: f64 = 200.0;
/// About the bytes all small images take, past which they're kept smaller,
/// see `run::floor_of`, and the longest side of those that count as small
const MANY_SMALL: usize = 32 << 20;
const SMALL_SIDE: i32 = 128;
#[cfg(test)]
static MANY_SMALL_IN_TEST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(MANY_SMALL);

fn many_small() -> usize {
    #[cfg(test)]
    return MANY_SMALL_IN_TEST.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(test))]
    MANY_SMALL
}
/// How long an effect that's only run once has its images as big as it took
/// them, past the budget. One run again is likely being edited, but as a
/// file opens each runs once, and all of a file's together took hundreds of
/// megabytes
const RAN_ONCE_FOR: Duration = Duration::from_millis(500);

/// What an effect ran on
struct EffectImages {
    /// When it last ran
    at: Instant,
    /// Whether it had drawn its node before
    again: bool,
    /// The images its node draws, and how wide
    images: Vec<(String, f64)>,
}

/// Settings that trade memory for quality
#[derive(Clone, Copy, Debug)]
struct Config {
    /// Samples per pixel when drawing tiles
    samples: usize,
    /// Tiles are drawn this many times bigger each way and scaled down,
    /// so shapes that share an edge show no seam
    supersample: i32,
    /// Tiles in the view and around it drawn at most, 1 MB each
    max_tiles: usize,
    /// Skia's own GPU cache: images, path masks, scratch layers. Smaller,
    /// the layers effects take over the whole view are made again each
    /// frame it's drawn. Given back once nothing's drawn for a while
    cache_limit: usize,
}

fn config() -> Config {
    Config {
        samples: 1,
        supersample: 4,
        max_tiles: 40,
        // Skia's working set while zoomed out on a big file, past which it
        // makes again the layers and masks it would reuse, thousands a view
        cache_limit: 768 << 20,
    }
}

/// About how long an exact tile is drawn for at a time, before what else
/// there is to do
const TILE_SLICE: Duration = Duration::from_millis(4);

/// Slices of exact tiles Skia drew, and those sent before the last was drawn
#[cfg(test)]
static SLICES: [std::sync::atomic::AtomicUsize; 2] = [const { std::sync::atomic::AtomicUsize::new(0) }; 2];
/// Exact tiles it drew, and when the last of them was done
#[cfg(test)]
static EXACT_DRAWN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
static LAST_EXACT: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
#[cfg(test)]
static NO_SLICE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Has each picture of a slice seem to have taken a second
#[cfg(test)]
static SEEMS_SLOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How many of a tile's pictures Skia's given at once, unless it's 0, rather
/// than by how fast they're drawn
#[cfg(test)]
static AT_ONCE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn tile_slice() -> Duration {
    #[cfg(test)]
    if NO_SLICE.load(std::sync::atomic::Ordering::Relaxed) {
        return Duration::ZERO;
    }
    TILE_SLICE
}

/// Where in the tile at `key` what changed in `areas` shows. None where it
/// doesn't
fn dirt_of<'a>(key: TileKey, areas: impl Iterator<Item = &'a Rect>) -> Option<Vec<Rect>> {
    let area = key.area();
    let dirt: Vec<Rect> = areas
        .filter(|other| Rect::intersects2(&area, other))
        .map(|other| Rect::from_ltrb(other.left.max(area.left), other.top.max(area.top), other.right.min(area.right), other.bottom.min(area.bottom)))
        .collect();
    (!dirt.is_empty()).then_some(dirt)
}

/// A tile partly drawn (see `Painter::step_tile`)
struct Pending {
    key: TileKey,
    /// See `Tile::phase`
    phase: (f32, f32),
    exact: bool,
    draft: bool,
    /// Images in it came sharper since its pictures were made
    blurry: bool,
    pictures: Vec<Drawn>,
    /// The `weight` of each of `pictures`, and whether it can be drawn a strip
    /// at a time. Those that read what's behind them can't: they'd read the
    /// strips before too
    parts: Vec<(usize, bool)>,
    /// The first of `pictures` not all drawn yet, the rows of the scratch it's
    /// drawn to, and how much to draw at once, as `weight` has it
    next: usize,
    rows: i32,
    group: usize,
    /// The tile it's drawn into in the end, once some of its rows are, and how
    /// many
    shrunk: Option<(Arc<Tex>, BackendTexture, Surface, i32)>,
    scratch: Surface,
    ss: i32,
    /// Drawn with 4 samples a pixel by the GPU rather than supersampled
    msaa: bool,
    offset: (f32, f32),
    counts: Counts,
    timing: bool,
    started: Instant,
    recorded: Duration,
    played: Duration,
    flushed: Duration,
    before: [f64; 6],
    steps: u32,
    /// The longest group of pictures took
    longest: Duration,
}

/// Zoomed in past this many pixels a unit, exact tiles take 4 samples a
/// pixel from the GPU rather than 16 drawn bigger: 16 would look no
/// different there, but cost 16 times as much, which with big blurs is
/// hundreds of milliseconds a tile
const SUPERSAMPLE_UNTIL: f32 = 2.0;
/// What an image counts for among the parts pictures are drawn of
const IMAGE_WEIGHT: usize = 16;
/// Fewest rows of a scratch surface to draw a picture in at once: with blurs
/// each strip draws some of the next as well
const STRIP: i32 = 128;
/// Frames a quick tile of another zoom is kept after it was last shown
const PASSING: u64 = 30;
/// Picture levels from this on are exact zooms, see `exact_level`
const EXACT_LEVEL: i32 = 1 << 24;
/// Levels from this up, below `EXACT_LEVEL`, are drafts of the level as
/// much lower: see `Drawer::draft`
const DRAFT_LEVEL: i32 = 1 << 20;

/// The picture level that's `px` pixels a unit just so: its bits, which
/// numbers above 0 are in order by
fn exact_level(px: f32) -> i32 {
    (px.max(1e-6).to_bits() as i32).max(EXACT_LEVEL)
}

/// Pixels per unit of picture level `level`
fn level_px(level: i32) -> f32 {
    if level >= EXACT_LEVEL {
        f32::from_bits(level as u32)
    } else if is_draft(level) {
        2f32.powi(level - DRAFT_LEVEL)
    } else {
        2f32.powi(level)
    }
}

fn is_draft(level: i32) -> bool {
    (DRAFT_LEVEL / 2..EXACT_LEVEL).contains(&level)
}

/// Dev tools: GPU resources made, programs compiled and pipelines made so
/// far, each with the ms they took
fn gpu_counters() -> [f64; 6] {
    use std::sync::atomic::Ordering::Relaxed;
    let (made, made_ms) = super::committed::made();
    let ms = |ns: u64| ns as f64 / 1e6;
    [
        made as f64,
        made_ms,
        super::shader_cache::ASKED.load(Relaxed) as f64,
        ms(super::shader_cache::ASKED_NS.load(Relaxed)),
        super::gpu_census::PIPELINES.load(Relaxed) as f64,
        ms(super::gpu_census::PIPELINES_NS.load(Relaxed) as u64),
    ]
}

/// Units smaller than this many pixels are left out of drafts
const DRAFT_SMALLEST: f32 = 2.0;

/// How long the view stays still before quick tiles are drawn exactly
const REFINE_AFTER: Duration = Duration::from_millis(250);
/// Layers drawing took are given back after this long without a frame
const IDLE: Duration = Duration::from_secs(3);
/// And all else Skia keeps on the GPU after this long, its atlases, masks
/// and images, which the next draw makes again, a hitch of 100 ms or so
const FREE_AFTER: Duration = Duration::from_secs(30);
/// Tabs closed kept in mind, for frames of them still on their way
const CLOSED: usize = 32;
/// The zoom counts as settled when it hasn't changed for this long
const SETTLE: Duration = Duration::from_millis(120);
/// How long the view may come after the canvas's new size
const RESIZED: Duration = Duration::from_millis(200);

/// Tiles around the view drawn at most, for a pan to find
const AROUND_TILES: usize = 10;
/// Tiles of the view's zoom kept, with those it's moved off, or more on the
/// biggest screens
const FINE_TILES: usize = 26;

/// Tiles of the coarse level kept, 1 MB each. Drawn at a half to a quarter
/// of the view's pixels, they stand in wherever a pan reaches before its
/// tiles are drawn, so it never shows nothing
const COARSE_TILES: usize = 8;

/// Tiles of the levels further out kept, 1 MB each (see `Painter::pyramid`)
const PYRAMID_TILES: usize = 96;
/// Most levels further out
const PYRAMID_LEVELS: usize = 9;

/// How far ahead of a pan tiles are drawn, as time at its speed
const LOOKAHEAD: f64 = 0.3;

/// The coarse level for `px`: a power of two, so it stays put while the
/// zoom changes a little
fn coarse(px: f32) -> f32 {
    2f32.powi(px.log2().floor() as i32 - 1)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct TileKey {
    /// Pixels per unit, as f32 bits
    px: u32,
    x: i32,
    y: i32,
}

impl TileKey {
    fn px(&self) -> f32 {
        f32::from_bits(self.px)
    }

    /// The absolute area it covers
    fn area(&self) -> Rect {
        let px = self.px();
        let at = |n: i32| (n as i64 * TILE as i64) as f32 / px;
        Rect::from_ltrb(at(self.x), at(self.y), at(self.x + 1), at(self.y + 1))
    }
}

/// Tiles Vello's drawn and copied out, put once the GPU's done and it's
/// checked it had room for them. The next are encoded and handed to the GPU
/// meanwhile
struct DrawnTiles {
    tiles: Vec<DrawnTile>,
    first: TileKey,
    /// Vello's renders since those before
    renders: usize,
    /// The GPU's done with them past this
    fence: u64,
    exact: bool,
    counts: Counts,
    stats: String,
    started: Instant,
    submitted: Duration,
    span: (i32, i32, i32, i32),
    /// Only this part of it drawn, as fine as fits, see `finer_again`
    finer: Option<skia_safe::IRect>,
}

/// Where in a tile images or blurs were drawn coarser than they're wanted, as
/// there was no room for them as they are
#[derive(Clone, Default)]
struct Coarse {
    /// In units
    at: Vec<Rect>,
    /// How many levels coarser images were, and blurs
    by: (u32, u32),
    /// The room all of the tiles drawn with it took at those: Vello's atlas's
    /// pixels, and rows of blurs
    took: (u64, i32),
    /// The parts of the tile yet to be drawn again as fine as fits, in its
    /// pixels, and what came out coarser even so in those that were. None
    /// where none was yet
    finer: Option<Box<(Vec<skia_safe::IRect>, Coarse)>>,
}

impl Coarse {
    /// Whether parts of the tile are yet to be drawn as fine as fits
    fn finer_left(&self) -> bool {
        self.by.0 > 0 && self.finer.as_ref().is_none_or(|finer| !finer.0.is_empty())
    }
}

/// Tiles drawn as fine as fits a part at a time since the view last moved and
/// the last edit
#[derive(Default)]
struct Finer {
    since: Option<(Instant, Instant)>,
    /// How big each image came since then
    came: HashMap<String, i32>,
    /// How many times each tile's parts were begun since one last came bigger
    /// than that. Those let go of and had again are nothing new, and drawn
    /// again for them each time, a tile could have them let go of again
    /// Past `FINER_TIMES` they're only begun every `FINER_AGAIN`, so when
    /// that last was too
    begun: IdMap<TileKey, (u32, Instant)>,
}

/// One of `DrawnTiles`, with what came since it was drawn
struct DrawnTile {
    key: TileKey,
    tex: Arc<Tex>,
    /// As of `Tile`
    stale: bool,
    seen: bool,
    dirt: Vec<Rect>,
    draft: bool,
    photos: bool,
    soft: Vec<Rect>,
    lacks: crate::native_renderer::fast::HashSet<String>,
    lacked: bool,
    resized: Vec<Rect>,
    coarse: Coarse,
    came: u64,
    /// The images it was drawn with and where, in units, by id
    #[cfg(test)]
    drew: Vec<(Rect, String, u32)>,
}

impl Coarse {
    /// Whether it'd be less so drawn again `now` levels coarser
    fn finer(&self, now: (u32, u32)) -> bool {
        !self.at.is_empty() && (now.0 < self.by.0 || now.1 < self.by.1)
    }
}

impl DrawnTile {
    fn new(key: TileKey, tex: Arc<Tex>) -> DrawnTile {
        DrawnTile { key, tex, stale: false, seen: false, dirt: Vec::new(), draft: false, photos: false, soft: Vec::new(), lacks: Default::default(), lacked: false, resized: Vec::new(), coarse: Coarse::default(), came: 0, #[cfg(test)] drew: Vec::new() }
    }
}

struct Tile {
    /// As this context's image of `tex`
    image: Image,
    tex: Arc<Tex>,
    /// How far into a pixel it's drawn from, see `Layer::phase`
    phase: (f32, f32),
    used: u64,
    counts: Counts,
    /// Out of date, shown until it's drawn again
    stale: bool,
    /// Where it's out of date, in units, see `Layer::dirt`. All of it if
    /// none's noted
    dirt: Vec<Rect>,
    /// Out of date while in view and in it since, so what it shows is what
    /// was just there. One out of date off the view shows the page as it
    /// was some time before, as without images that came since, so it's
    /// shown only where nothing up to date is, as one a pan comes to
    seen: bool,
    /// Drawn at full quality, sampled as Figma samples, rather than quickly
    /// to fill the view while it moves
    exact: bool,
    /// A draft, to show behind the view's tiles while they're drawn, or
    /// drawn before images in it came sharper. One the view itself needs is
    /// drawn again in full
    draft: bool,
    /// Only as photos it was drawn without came since, not sharper ones
    photos: bool,
    /// Where images in it came sharper, in units. All of it if none's noted
    soft: Vec<Rect>,
    /// Photos it was drawn without, or with smaller than it needs
    lacks: crate::native_renderer::fast::HashSet<String>,
    /// One of those came since
    lacked: bool,
    /// Where images in it were swapped for other sizes, in units, drawn from
    /// those once it's drawn again for something else
    resized: Vec<Rect>,
    coarse: Coarse,
    /// The images it was drawn with and where, in units, by id
    #[cfg(test)]
    drew: Vec<(Rect, String, u32)>,
    /// Drawn by Vello, not Skia
    vello: bool,
    /// When it was drawn, see `Layer::drawn`
    drawn: u64,
    /// `Painter::arrivals` as of which it has all photos
    came: u64,
}

impl Drop for Gpu {
    fn drop(&mut self) {
        if let Some((event, stop)) = self.done.take() {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let _ = unsafe { windows::Win32::System::Threading::SetEvent(event) };
        }
    }
}

pub struct Gpu {
    context: DirectContext,
    device: ID3D12Device,
    /// Signalled on Skia's queue after each frame and whole view, so the
    /// present thread shows a frame once the GPU has drawn it, and this one
    /// draws the next once it's done with the last, neither waiting
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    /// The same, for the present thread to know when a frame's drawn
    shared_fence: Arc<Fence>,
    signalled: u64,
    /// Set as the GPU passes each fence signalled, waking the render thread
    /// (see `watch`)
    done: Option<(windows::Win32::Foundation::HANDLE, Arc<std::sync::atomic::AtomicBool>)>,
    /// To the thread that draws, for work it has done elsewhere
    wake: Option<Sender<Msg>>,
    /// The window's size in pixels
    size: (u32, u32),
    pub adapter: String,
    memory: Option<IDXGIAdapter3>,
    handed: super::uploads::Handed,
    smaller: super::uploads::Smaller,
    adapters: super::vello::Adapters,
    /// Vello's device, till Vello's started on it
    vello: Option<super::vello::Opened>,
    /// The last let go of
    _spares: super::spares::Kept,
}

/// How many tiles past tile `from` the one `at` units along is, at `px`
/// pixels a unit. What's drawn can reach further than tiles are counted to
fn tiles_from(at: f32, px: f32, from: i32) -> i32 {
    ((at * px / TILE as f32).floor() as i32).saturating_sub(from)
}

pub(super) fn hardware_adapter(factory: &IDXGIFactory4) -> windows::core::Result<(IDXGIAdapter1, ID3D12Device)> {
    // Windows' own, which the processor draws for, as tests use where
    // there's no GPU
    #[cfg(test)]
    if std::env::var_os("LIGMA_VISUAL_SOFTWARE").is_some() {
        let adapter: IDXGIAdapter1 = unsafe { factory.EnumWarpAdapter() }?;
        let mut device: Option<ID3D12Device> = None;
        unsafe { D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut device) }?;
        return Ok((adapter, device.expect("made")));
    }
    // The fastest GPU first, as on laptops with two
    let preferred = factory.cast::<IDXGIFactory6>().ok();
    // Why the first couldn't be opened, as with Windows out of memory, which
    // says more than that there are no others
    let mut failed = None;
    for i in 0.. {
        let next = match &preferred {
            Some(factory) => unsafe { factory.EnumAdapterByGpuPreference(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) },
            None => unsafe { factory.EnumAdapters1(i) },
        };
        let adapter: IDXGIAdapter1 = next.map_err(|none| failed.take().unwrap_or(none))?;
        let desc = unsafe { adapter.GetDesc1() }?;
        if DXGI_ADAPTER_FLAG(desc.Flags as i32) & DXGI_ADAPTER_FLAG_SOFTWARE != DXGI_ADAPTER_FLAG(0) {
            continue;
        }
        let mut device: Option<ID3D12Device> = None;
        match unsafe { D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut device) } {
            // Not a slower one because the fastest was removed or reset
            Err(error) if is_removed(&error) => return Err(error),
            Err(error) => failed = failed.or(Some(error)),
            Ok(()) => {}
        }
        if let Some(device) = device {
            return Ok((adapter, device));
        }
    }
    unreachable!()
}

/// Whether the GPU was removed or reset. There's one device for it in the
/// process, so it's said of any opened till all have let go of that one
fn is_removed(error: &windows::core::Error) -> bool {
    [DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_DEVICE_HUNG].contains(&error.code())
}

/// How long the renderer before may take to let go of a GPU that's removed
const LETS_GO: Duration = Duration::from_secs(if cfg!(test) { 120 } else { 20 });

impl Device {
    pub fn open() -> Result<Self, String> {
        super::shader_cache::install();
        let validate = super::validation::enable();
        super::hung::record();
        let started = Instant::now();
        let (factory, (adapter, device)) = loop {
            let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1() }.map_err(|error| format!("DXGI: {error}"))?;
            match hardware_adapter(&factory) {
                Err(error) if is_removed(&error) && started.elapsed() < LETS_GO => std::thread::sleep(Duration::from_millis(20)),
                found => break (factory, found.map_err(|error| format!("adapter: {error}"))?),
            }
        };
        if validate {
            super::validation::listen(&device);
        }
        super::gpu_census::install(&device);
        super::spares::install(&device);
        let desc = unsafe { adapter.GetDesc1() }.map_err(|error| error.to_string())?;
        let name = String::from_utf16_lossy(&desc.Description).trim_end_matches('\0').to_string();
        let adapters = super::vello::Adapters::find(&device);
        Ok(Device { factory, adapter, device, name, adapters })
    }
}

impl Gpu {
    pub fn new(device: &Device, width: u32, height: u32) -> Result<Self, String> {
        // The queue Vello draws on: what either draws waits for the other's
        // before it anyway, and one more takes 30 MB for as long as it's there
        let vello = device.adapters.vello.as_ref().ok().and_then(super::vello::open_ahead);
        let queue = match vello.as_ref().and_then(super::vello::queue_of) {
            Some(queue) => queue,
            None => unsafe { device.device.CreateCommandQueue(&Default::default()) }.map_err(|error| format!("queue: {error}"))?,
        };
        let fence: ID3D12Fence = unsafe { device.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.map_err(|error| format!("fence: {error}"))?;
        let memory = device.adapter.cast::<IDXGIAdapter3>().ok();
        let backend = BackendContext { adapter: device.adapter.clone(), device: device.device.clone(), queue: queue.clone(), memory_allocator: Some(super::committed::allocator(&device.device, &queue)), protected_context: Protected::No };
        let spares = super::spares::keep(&device.device)?;
        // Room for every program a file needs, as past Skia's 256 they were
        // made again while panning
        let mut options = gpu::ContextOptions::new();
        options.runtime_program_cache_size = 4096;
        // Masks of paths drawn again at the same scale, as tiles are, kept
        options.allow_path_mask_caching = true;
        let mut context = unsafe { gpu::direct_contexts::make_d3d(&backend, &options) }.ok_or("Skia couldn't start on D3D12")?;
        context.set_resource_cache_limit(config().cache_limit);
        let gpu = Self {
            context,
            device: device.device.clone(),
            queue,
            shared_fence: Arc::new(Fence(fence.clone())),
            fence,
            signalled: 0,
            done: None,
            wake: None,
            size: (width.max(1), height.max(1)),
            adapter: format!("{} (D3D12)", device.name),
            memory,
            adapters: device.adapters.clone(),
            vello,
            handed: Default::default(),
            smaller: super::uploads::Smaller::new(&device.device),
            _spares: spares,
        };
        log::info!("native renderer: started on {}, {:?}, {:.0} MB of GPU memory", gpu.adapter, config(), gpu.used() as f64 / 1e6);
        trace(|| format!("started on {}, {:?}, {:.0} MB of GPU memory", gpu.adapter, config(), gpu.used() as f64 / 1e6));
        Ok(gpu)
    }

    /// Sends `wake` a `Msg::Gpu` each time the GPU passes a fence, so the
    /// render thread hands over what the GPU drew the moment it's done.
    /// Waiting a millisecond and looking again would be up to 16, as
    /// Windows wakes threads that sleep
    pub fn watch(&mut self, wake: Sender<Msg>, hub: Arc<Hub>) {
        self.wake = Some(wake.clone());
        use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};
        let Ok(event) = (unsafe { CreateEventW(None, false, false, None) }) else {
            return;
        };
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (raw, stopped) = (event.0 as isize, stop.clone());
        let watching = std::thread::Builder::new().name("native-gpu-done".into()).spawn(move || {
            let event = windows::Win32::Foundation::HANDLE(raw as *mut _);
            loop {
                unsafe { WaitForSingleObject(event, INFINITE) };
                // The present thread shows a snapshot once it's drawn
                hub.poke();
                if stopped.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                // It goes on with nothing listening any more, as the event's
                // set once more as it's stopped
                let _ = wake.send(Msg::Gpu);
            }
            let _ = unsafe { windows::Win32::Foundation::CloseHandle(event) };
        });
        if watching.is_ok() {
            self.done = Some((event, stop));
        } else {
            let _ = unsafe { windows::Win32::Foundation::CloseHandle(event) };
        }
    }

    /// Signals the fence after all that's submitted so far, returning the
    /// value it will pass
    fn signal(&mut self) -> u64 {
        self.signalled += 1;
        if unsafe { self.queue.Signal(&self.fence, self.signalled) }.is_err() {
            // Without it, waiting is the way to know
            let _ = self.context.flush_submit_and_sync_cpu();
            return 0;
        }
        #[cfg(test)]
        super::span::on_gpu("GPU, tiles", &self.fence, self.signalled);
        if let Some((event, _)) = &self.done {
            let _ = unsafe { self.fence.SetEventOnCompletion(self.signalled, *event) };
        }
        self.signalled
    }

    /// Whether it was removed or reset
    fn removed(&self) -> bool {
        unsafe { self.device.GetDeviceRemovedReason() }.is_err()
    }

    /// The fence value the GPU has passed
    fn passed(&self) -> u64 {
        unsafe { self.fence.GetCompletedValue() }
    }

    /// GPU memory this process uses, and what the OS gives it before it
    /// starts moving memory out, for the trace
    fn used_and_budget(&self) -> (u64, u64) {
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        match &self.memory {
            Some(adapter) if unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.is_ok() => (info.CurrentUsage, info.Budget),
            _ => (0, 0),
        }
    }

    /// GPU memory this process uses, as D3D12 counts it
    fn used(&self) -> u64 {
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        match &self.memory {
            Some(adapter) if unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.is_ok() => info.CurrentUsage,
            _ => 0,
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.size = (width.max(1), height.max(1));
    }

    /// An offscreen surface, with `samples` per pixel
    fn surface(&mut self, width: i32, height: i32, samples: usize) -> Option<Surface> {
        let info = ImageInfo::new((width, height), ColorType::RGBA8888, AlphaType::Premul, None);
        gpu::surfaces::render_target(&mut self.context, gpu::Budgeted::Yes, &info, samples, SurfaceOrigin::TopLeft, None, false, None)
    }

    /// A surface outside Skia's budget till nothing holds it, when it's kept
    /// to be used again as any other, see `let_go_of_unused`
    fn own_surface(&mut self, width: i32, height: i32, samples: usize) -> Option<Surface> {
        let info = ImageInfo::new((width, height), ColorType::RGBA8888, AlphaType::Premul, None);
        gpu::surfaces::render_target(&mut self.context, gpu::Budgeted::No, &info, samples, SurfaceOrigin::TopLeft, None, false, None)
    }

    /// Sends what's drawn on `surface` to the GPU, never flushed without
    /// being submitted. Skia's D3D backend keeps the tables telling shaders
    /// which textures to read till it submits, found by the slots of the
    /// textures in them, and a texture let go hands its slot at once to the
    /// next one made: drawn before a submit, that one could be read as the
    /// one let go, another image entirely. Each submit starts the tables
    /// afresh, and within a flush every texture is made before any is read
    fn flush(&mut self, surface: &mut Surface) {
        let _span = super::span::span("skia flush");
        let _ = self.context.flush_and_submit_surface(surface, None);
    }

    /// Mipmap level `down` of `image` and those under it, as an image
    fn level(&mut self, image: &Image, down: u32) -> Option<Image> {
        // For it to be in the state Skia has it in
        let _ = self.context.flush_and_submit();
        let done = unsafe { self.fence.GetCompletedValue() };
        let copied = self.smaller.copy(&self.queue, image, down, (self.signalled + 1, done))?;
        self.signal();
        copied.map_err(|error| log::warn!("native renderer: an image couldn't be made smaller: {error}")).ok()?.wrap(&mut self.context)
    }

    /// `img` from level `down` on, in a sheet
    fn to_cell(&mut self, img: &Img, down: u32) -> Option<Arc<super::sheets::Cell>> {
        use super::uploads::Source;
        // As in `level`
        let _ = self.context.flush_and_submit();
        let done = unsafe { self.fence.GetCompletedValue() };
        let from = img.cell.as_ref().map_or(Source::Alone(&img.image), |cell| Source::Cell(cell));
        let copied = self.smaller.to_cell(&self.queue, from, down, (self.signalled + 1, done))?;
        self.signal();
        copied.map_err(|error| log::warn!("native renderer: an image couldn't be put in a sheet: {error}")).ok()
    }

    /// `img`, which is in a sheet, in a texture of its own, for Skia to draw
    fn alone(&mut self, img: &Img) -> Option<Img> {
        let cell = img.cell.as_ref()?;
        let _ = self.context.flush_and_submit();
        let done = unsafe { self.fence.GetCompletedValue() };
        let info = skia_safe::ImageInfo::new((cell.size.0 as i32, cell.size.1 as i32), ColorType::RGBA8888, AlphaType::Premul, None);
        let copied = self.smaller.alone(&self.queue, cell, &info, (self.signalled + 1, done));
        self.signal();
        let image = copied.map_err(|error| log::warn!("native renderer: an image couldn't be taken out of a sheet: {error}")).ok()?.wrap(&mut self.context)?;
        Some(Img { image, cell: None, uploaded: None, known: None, ..img.clone() })
    }

    /// Each of `images` in a texture of its own again, with all its levels
    fn again(&mut self, images: &[&Image]) -> Option<Vec<Option<Image>>> {
        // As in `level`
        let _ = self.context.flush_and_submit();
        let done = unsafe { self.fence.GetCompletedValue() };
        let copied = self.smaller.again(&self.queue, images, (self.signalled + 1, done));
        self.signal();
        let copied = copied.map_err(|error| log::warn!("native renderer: images couldn't be moved: {error}")).ok()?;
        Some(copied.into_iter().map(|copied| copied?.wrap(&mut self.context)).collect())
    }

    /// What's drawn on `surface`, sent to the GPU, for another thread to read
    fn hand_over(&mut self, mut surface: Surface) -> Option<super::uploads::Drawn> {
        // One there was no memory for, or whose GPU's been removed, has none
        // to leave ready, which Skia crashes on
        gpu::surfaces::get_backend_texture(&mut surface, skia_safe::surface::BackendHandleAccess::FlushRead)?;
        let _ = self.context.flush_surface_with_access(&mut surface, skia_safe::surface::BackendSurfaceAccess::Present, &gpu::FlushInfo::default());
        let _ = self.context.submit(SyncCpu::No);
        let done = (self.fence.clone(), self.signal());
        self.handed.hand(surface, done)
    }
}

pub struct Painter {
    gpu: Gpu,
    kit: Kit,
    /// Figma's render tree, once frames of it come
    tree: Option<Tree>,
    /// Figma's noise octaves, which can come before the tree does
    octaves: Vec<f32>,
    /// Those of other seeds, kept for each tree, see `Tree::seeded`
    seeded: HashMap<i32, Vec<f32>>,
    /// Seeds the page was asked to work out octaves for, and when
    seeds_asked: HashMap<i32, Instant>,
    /// How far into its pixel the view is, as Figma draws from there
    phase: (f32, f32),
    units: Vec<Unit>,
    /// Where they are, see `units_over`
    runs: super::runs::Runs,
    /// Which of the tree's units they are, see `tree::Since`, and 0 where
    /// the page had no color, as what's alone goes by the rest then
    units_of: u64,
    /// Where there's anything drawn, in units, all `units` cover
    content: Option<Rect>,
    /// By unit, zoom level and whether edges are anti-aliased
    pictures: IdMap<(usize, i32, bool), Recorded>,
    /// The images of units whose pictures were let go of, as the view zoomed
    /// or an image of theirs came, and the zoom those were for, till they're
    /// recorded again: with nothing saying they're in view, they were made
    /// small past the budget only to be asked for again, without end
    unrecorded: IdMap<usize, (f32, Vec<(String, f64)>)>,
    images: Images,
    /// Widths images were asked for at
    asked: HashMap<String, f64>,
    /// When each image was last needed near the view
    wanted: HashMap<Name, Instant>,
    /// The most each image was needed at near the view lately, and when,
    /// which it's kept at least as big as for `NEEDED_FOR`
    needed: HashMap<Name, (f64, Instant)>,
    /// When each image last came bigger than it was kept, which isn't made
    /// smaller again for `NEEDED_FOR`, or what asks for it and what makes
    /// it smaller could take turns
    grown: HashMap<String, Instant>,
    /// When what each of the custom effects drew last came, kept for
    /// `EFFECT_NEW` whatever's near the view, see there
    effects_just_came: HashMap<String, Instant>,
    /// When each image was last made smaller
    shrunk: HashMap<String, Instant>,
    /// Images had bigger again soon after they were made smaller, and the
    /// zoom then. A tile kept near the view, as those a zoom in draws first,
    /// can draw one a little bigger than the view needs, which past a
    /// halving is twice as big, so it's kept as it is while the zoom is, or
    /// the two would take turns for good while the view's still. One out of
    /// view only once it's been `FLOOR_TIMES`, as each level further out has
    /// it once: kept from the first on, those took several times the view's
    /// One that came as big as another zoom took is let go of, once
    floors: HashMap<String, (u32, u32, bool)>,
    /// Images that couldn't be had, when, and how long till they're
    /// asked for again: a second, then twice as long each time, as one can
    /// fail only till the page is ready
    failed: HashMap<String, (Instant, Duration)>,
    tiles: IdMap<TileKey, Tile>,
    /// Tiles drawn again for not matching the whole view, and how often,
    /// see `verify_tiles`
    mismatched: IdMap<TileKey, u32>,
    /// Where tiles are drawn before they're kept, by how many samples a
    /// pixel takes along each side
    scratch: Vec<(i32, Surface)>,
    /// A tile partly drawn, to draw the rest of when there's nothing sooner
    pending: Option<Pending>,
    /// The fence value the last slice Skia drew is done at, when it was sent
    /// and last looked at, and of how many pictures it is
    tiles_sent: Option<(u64, Instant, Instant, usize)>,
    sliced: usize,
    pace: pace::Pace,
    /// Tiles drawn, to time some of them
    made: u64,
    /// Units drawn into images of their own, by unit, picture level, whether
    /// anti-aliased and scale (as bits), and the bytes they take
    rasters: IdMap<(usize, i32, bool, u32), Raster>,
    raster_bytes: usize,
    rasters_off: bool,
    /// Draws the whole view (see vello.rs) once it's started, unless
    /// LIGMA_NATIVE_VELLO=0 leaves it to Skia
    vello: Option<super::vello::Vello>,
    /// Vello's copies of the tree's paths
    vello_paths: super::vello::Paths,
    /// Levels coarser images are drawn at in Vello's views, so they fit its
    /// atlas, and how much of it the last view took
    image_coarser: u32,
    atlas_used: u64,
    /// Levels coarser blurs' sources are drawn at, where they wouldn't fit
    /// their textures otherwise, how tall those were last, and whether any was
    /// of deep glass drawn finer than the view
    blur_coarser: u32,
    blur_rows: i32,
    fine_glass: bool,
    /// Both as views that didn't fit of about each size last took them at about each zoom, by
    /// the quarter of a power of two the zoom's nearest, whether only part of
    /// what's in them is drawn, and the power of two of their pixels.
    /// Kept as one for all, each tile, which has room to spare, had the next
    /// whole view drawn too fine to fit, then again: half a second for
    /// nothing, each time, of a file of 1,900 images
    coarser_at: HashMap<(i32, bool, u32), (u32, u32)>,
    /// Where blurs are drawn from while a patch of the whole view is drawn,
    /// see `Plan::blur_view`
    blur_view: Option<vello::kurbo::Rect>,
    /// The units an edit going on changed, by slot, as of when they last did
    changing: HashMap<usize, Instant>,
    /// What each unit draws, by slot, see `tree::Tree::look`
    looks: super::rt::IdMap<usize, super::tree::Look>,
    /// The slots of units kept as ones before them, by their own keys
    aliases: super::rt::IdMap<usize, usize>,
    /// Units the last `rebuild_units` split from one before, all it was
    /// split into, the same, where it was, which draw just what it drew:
    /// by slot, the slot of the one they're split from and their mark then
    regrouped: super::rt::IdMap<usize, (usize, u64)>,
    /// Those split, by slot: their mark and when an image they drew last
    /// came sharper, as of then, and how many units they're split into
    regroups: super::rt::IdMap<usize, (u64, Option<u64>, usize)>,
    /// Whether `check` last saw the units those were split from
    regroups_checked: bool,
    /// Units the last `rebuild_units` brought that draw, where they're
    /// drawn, what part of a unit gone drew, see `TreeUnit::kept_part`
    unchanged: std::collections::HashSet<usize, std::hash::BuildHasherDefault<super::rt::IdHasher>>,
    strata: Option<Strata>,
    /// What units end under, by index, as of when `Strata` was last looked at
    unders: IdMap<usize, Vec<Under>>,
    /// The first and last units by index Vello draws, while a part of
    /// what's in the view is drawn
    only: Option<(usize, usize)>,
    /// Where in what's kept under the units an edit changes Vello draws
    /// over, see `Strata`
    under_at: Option<(u32, u32)>,
    /// Where in what `Strata` kept over a part of the whole view Vello
    /// draws is, while that's kept
    over_at: Option<(u32, u32)>,
    /// Where in what `Strata` kept between what changes and the first over
    /// it that doesn't draw the same over what's under as over nothing, and
    /// the first and last units it stands in for
    mid_at: Option<((u32, u32), (usize, usize))>,
    /// What of a tile is drawn, in its pixels, and where in units what
    /// shows there is drawn from
    part: Option<(Vec<skia_safe::IRect>, Vec<Rect>)>,
    /// The room it all would take, of a tile drawn in part, see `Coarse`
    part_of: (u64, i32),
    /// The next view's images are drawn as fine as they're wanted, however
    /// coarse the last came out, and only one of up to `FINEST_PART` coarser
    finest: bool,
    finer: Finer,
    /// Where the last view drawn came out coarser, in its pixels, by how
    /// much, and the room it took
    coarse: (Vec<vello::kurbo::Rect>, (u32, u32), (u64, i32)),
    #[cfg(test)]
    images_drew: Vec<(vello::kurbo::Rect, String, u32)>,
    /// When Vello was started again after errors, to give up on it after
    /// a few close together
    vello_restarts: Vec<Instant>,
    /// When a view was last too big for Vello's buffers, so for a while
    /// tiles are drawn rather than it drawn again
    vello_too_big: Option<Instant>,
    /// Tiles Vello couldn't draw, which Skia draws
    vello_cant: IdMap<TileKey, Cant>,
    /// When this pass began to do anything, whether it may leave things to
    /// the next, and whether it has
    pass_began: Instant,
    may_cut: bool,
    cut: bool,
    filling: bool,
    /// When an image last came in
    image_came_at: Instant,
    /// Whether it's been a while since any did, when the levels ahead began
    /// to be drawn, as none the view shows has come since. Those they ask for
    /// don't hold them up again
    levels_begun: bool,
    /// When the furthest level's tiles were last drawn again for what
    /// changed
    far_redrawn: Instant,
    /// When a level between's were
    levels_redrawn: Instant,
    /// Whether its photos and those on their way take more than half their
    /// budget, and the tile drawn with all of its own before the next then
    crowded: bool,
    finishing: Option<TileKey>,
    finished: Option<TileKey>,
    /// The photos the last view Vello drew lacked, or had smaller than it
    /// needs, and where they're seen, in units
    lacking: Vec<(String, Rect)>,
    /// When the first and the last edits out of view came that the levels
    /// standing in are yet to be drawn again for
    unseen: Option<(Instant, Instant)>,
    /// Those levels are all there's left to draw, once that's due
    only_unseen: bool,
    /// When the page was opened, till all of it has been drawn. Till then
    /// what comes out of view is more of the page, not others' edits
    opening: Option<Instant>,
    vello_starting: Option<std::sync::mpsc::Receiver<Result<super::vello::Vello, String>>>,
    /// When it's to be started again, as it didn't
    vello_again: Option<Instant>,
    /// Images units drew with when Vello last drew them, and where, and at
    /// what pixels a unit, by unit, as pictures keep them
    vello_uses: IdMap<usize, (f32, Vec<(Name, f64, Rect)>)>,
    /// How wide Vello showed each image it drew since images were last
    /// fitted, the widest
    vello_shown: HashMap<String, f32>,
    /// And before images were last fitted
    vello_shown_before: HashMap<String, f32>,
    /// Images Vello drew over the view, how wide, and when last. Fragments
    /// drawn again as they were don't say what they use otherwise, and
    /// what the view shows would be let go and had again over and over
    vello_in_view: HashMap<String, (f32, Instant)>,
    /// Whether there was more to draw as it last looked
    unfinished: bool,
    /// When all of what came last was first drawn, which on a slow computer
    /// can be long after it came
    all_drawn: Instant,
    /// Units encoded for Vello, by unit and level, see `Encoded`
    fragments: IdMap<(usize, i32), Encoded>,
    /// When fragments unused for `FRAGMENTS_KEPT` were last let go
    swept: Instant,
    /// Images of units made for the tile or view being drawn
    rasters_made: u32,
    /// How long the tile being drawn encodes units at most this pass
    slice: Option<Duration>,
    /// Whether anything was drawn with the page's color under it since that
    /// last changed
    page_drawn: std::cell::Cell<bool>,
    /// Set while what's drawn is wanted without the page's color under it
    off_page: bool,
    /// Tiles Vello drew last, not yet checked, oldest first
    drawn_tiles: std::collections::VecDeque<DrawnTiles>,
    /// While the view moves, no tile it doesn't show yet is drawn till then
    ahead_from: Instant,
    /// Set while tiles are rendered, which leave those drawn before them
    /// to check after
    pipelined: bool,
    /// Textures to use again once the present thread has let go of them
    spare: Vec<Arc<Tex>>,
    /// What the last snapshot handed over had, its frame, and the fence the
    /// GPU passes once it's drawn it
    published: Option<(u64, u64, u64)>,
    /// What the layers last listed to hand over were made of, them and what
    /// tells them from others, see `listed`
    listed: (u64, std::sync::Weak<Vec<Layer>>, u64),
    /// The latest frame whose changes are drawn all over the view, as of
    /// the last snapshot handed over
    changes_drawn: u64,
    /// Images come past what a pass takes in of them, see `IMAGES_A_PASS`
    images_later: std::collections::VecDeque<Msg>,
    /// The latest frame that changed the scene
    edited_seq: u64,
    /// Counts the changes tiles and the whole view were marked out of date
    /// for, see `Snapshot::edits`
    edits: u64,
    /// Goes up as images come, for whether what's drawn has those
    arrivals: u64,
    /// Draws snapshots as the present thread does, for dev tools
    patterns: Patterns,
    /// Counts up, for each thing drawn to be told apart from what it was
    serial: u64,
    /// The whole view, drawn while the zoom changes, while things change or
    /// before its tiles are drawn
    whole: Option<Whole>,
    /// The whole view drawn before it, while nothing in it has changed
    /// since: shown under it where the view's moved past it, the same at
    /// another zoom, so the view never waits on the next
    last_whole: Option<Layer>,
    hub: Arc<Hub>,
    /// How far into a pixel Skia draws tiles of the zoom in view from, and
    /// that zoom, as bits: where the view last rested
    rest: (u32, (f32, f32)),
    /// An image came since the last frame, for the dev timeline
    fresh: bool,
    /// When images were last fitted to what's drawn
    fitted: Instant,
    /// How long that took, over thousands of images tens of milliseconds
    fit_took: Duration,
    /// Where the view is drawn live, and the view and pictures it shows
    live: Option<(Surface, Option<(i32, i32, u32, Vec<u32>)>)>,
    /// Averages each 4 by 4 block of samples into a pixel
    average: Option<skia_safe::RuntimeEffect>,
    config: Config,
    cleaned: Instant,
    /// The GPU memory the process may take, once it's been at rest
    budget: Option<u64>,
    /// Past `budget`, so nothing's kept that isn't needed
    pressed: bool,
    /// `VELLO_TILES`, or more on the biggest screens
    most_tiles: usize,
    /// The level the view's drawn at
    level: u32,
    /// What tiles with nothing in them show
    blank: Option<(Arc<Tex>, Image)>,
    #[cfg(test)]
    drawn_before: IdSet<TileKey>,
    /// Dev tools: see `verify_tile`
    verifying: bool,
    verified: u64,
    /// The zooms of the levels further out the view has now
    pyramid: Vec<u32>,
    /// Vello's tiles of the levels between the view and the furthest, as
    /// of the view at rest last
    between: Vec<TileKey>,
    /// When a frame was last drawn, and whether memory was given back since
    drawn: Instant,
    released: bool,
    /// It rests, see `resting`
    rested: bool,
    /// Whether images were fitted again once what moving needed was past
    refitted: bool,
    /// Images past the budget were gone over since the last tile was drawn
    fitted_drawn: bool,
    /// Whether images were made as small as the view needs since it last
    /// moved, and since an image last came, which it's been since `came`
    fitted_still: bool,
    /// Whether the view's moved, or images came, since they were last fitted
    /// to where it is while drawing
    fit_next: bool,
    came: Instant,
    /// When what's free of the heaps was last due to be given back, and what
    /// had stirred by then
    heaps_seen: (Instant, u64),
    freed: bool,
    /// Asleep since the view last moved, with no tiles' textures to spare
    asleep: bool,
    drew: bool,
    /// Figma's checkerboard, and the pixel grid it draws when zoomed in
    checker: Option<skia_safe::RuntimeEffect>,
    grid: Option<(skia_safe::RuntimeEffect, skia_safe::RuntimeEffect)>,
    view: Option<View>,
    /// When the canvas's size last changed, till the view for it comes
    resized: Option<Instant>,
    /// The last zoom (pixels per unit) and when it changed
    zoom: (f32, Instant),
    /// When the zoom changed before its last change
    zoom_was: Instant,
    /// When the view last moved
    moved: Instant,
    /// Where the view's center was, how wide it was and when, in units, how
    /// fast it's moving, in units a second, and how fast it's widening, in
    /// doublings a second
    motion: Option<(f64, f64, f64, Instant)>,
    velocity: (f64, f64),
    widening: f64,
    /// How long the whole view last took to draw
    whole_took: Duration,
    /// The whole view Vello drew last, handed over once Vello's checked it
    /// had room for it, meanwhile drawing the next
    unchecked: Option<Unchecked>,
    chunked: Option<Chunked>,
    /// Where Vello couldn't draw the view a part at a time, its phase and
    /// `edits` then: it's the same till one of them changes, so it isn't
    /// tried again each pass, a tenth of the render thread
    chunked_cant: Option<(Chunks, Cant)>,
    /// The last frame of Figma's render tree applied
    seq: u64,
    /// The tab the render tree is of
    tab: Option<Arc<str>>,
    /// The last whole scene taken in, summed, while nothing's changed since
    whole_sum: Option<(usize, u64)>,
    /// The render trees of tabs drawn before, kept while they're parked,
    /// the latest last
    parked: Vec<Parked>,
    /// The tabs closed last, or let go of while they sleep
    closed: Vec<Arc<str>>,
    /// One closed since what only those had was let go of
    closed_since: bool,
    /// Since when the view's been in outline mode, and whether what's drawn is
    /// still held
    outlined: Option<(Instant, bool)>,
    /// Whether the tab's tree is kept as another's drawn, till it's unparked
    park: bool,
    /// Units drawn small at powers of two, on pages of their own, for the
    /// view while it moves: by unit and power
    thumbs: IdMap<(usize, i32), Thumb>,
    thumb_pages: Vec<ThumbPage>,
    thumbs_made: usize,
    /// Thumbs are being made ahead, and there's no room left for them
    thumbs_ahead: bool,
    thumbs_full: bool,
    thumbs_derived: usize,
    pages_cleared: usize,
    /// The last thumb asked for wasn't made, for want of time
    thumb_later: bool,
    thumb_serial: u64,
    /// Thumbs are made from pictures till then, this draw
    thumb_deadline: Option<Instant>,
    /// Pages of thumbs as they were before this draw drew on them, and the
    /// thumbs made by then
    page_images: Vec<Option<(Image, u64)>>,
    /// The view's corner in device pixels and its zoom, as bits, as last drawn
    at: (i32, i32, u32),
    /// When a frame last changed what's drawn
    edited: Instant,
    /// When Figma sent the latest frame, in milliseconds since the epoch,
    /// until what it changed is handed over, for the trace
    sent: Option<f64>,
    /// Frames taken in whose units aren't made yet, see `settle_units`:
    /// how many, the latest's number and when the first was sent
    units_due: Option<(u32, u64, f64)>,
    frame: u64,
    dirty: bool,
    requests: Arc<Requests>,
    /// Of the frames taken in this pass
    holds: Vec<Hold>,
    /// Nodes' custom effects to run, see effects.rs
    effects: Sender<Job>,
    /// What effects drew, whole, kept on their thread
    kept: Kept,
    /// What's come of `Results::answered`
    #[cfg(test)]
    effects_answered: u64,
    /// What was shown before all of it's drawn again, of what view and as of
    /// how many edits, and who wants both, see `live`
    redrawing: Option<(Vec<u8>, View, u64, Sender<Option<Redrawn>>)>,
    /// Who's waiting for there to be nothing left to draw
    #[cfg(test)]
    rests: Vec<visual::Rest>,
    /// Effects waiting on images the node draws, and those images, each
    /// run again once one of its own comes
    effects_waiting: Vec<(String, f64, Vec<String>)>,
    /// Effects running, with Figma's id of the node they're on and since
    /// when, and those to be asked for again once what's running of their
    /// node as it was before is done, with that id and their width. Each
    /// edit to an effect is another key, and drawing its input for each
    /// would mostly be for runs the next edit passes over
    effects_running: HashMap<String, (String, Instant)>,
    effects_again: HashMap<String, (String, f64)>,
    /// Bytes of effects' inputs drawn that haven't run yet
    inputs: Arc<std::sync::atomic::AtomicUsize>,
    /// How long this pass has drawn effects' inputs
    inputs_took: Duration,
    /// Effects asked for while `EFFECT_INPUTS` of them were yet to run, or
    /// past `INPUTS_A_PASS`, run as those have
    effects_later: Vec<(String, f64)>,
    /// Where each effect asked for keeps what it drew once its node is
    /// sent again as another (see `stand_in`)
    effect_nodes: HashMap<String, String>,
    /// The same for the last each node's effects drew (see `last_drawn`),
    /// kept for runs whose node has gone since, which can still come
    effect_last: HashMap<String, String>,
    /// Where each effect asked for is drawn, in units, see `ask_for_effect`
    effect_at: HashMap<String, Rect>,
    /// Custom effects of nodes new since the units were last made, by node
    /// and shader fill. Of those, the ones an edit brought that have drawn
    /// nothing to show meanwhile, as of a node resized or a shader just
    /// picked, and since when: it's drawn once they've run, as Figma runs
    /// them as it draws, rather than with the bare node for a moment each
    /// step of a resize. `held` is what came meanwhile, as were the next
    /// frame taken in, its effects would be waited for instead, and one
    /// coming sooner than they run would leave none ever shown
    effects_new: Vec<(u32, Option<usize>)>,
    effects_due: Vec<(u32, Option<usize>)>,
    effects_since: Instant,
    /// When effects last took longer than `EFFECTS_SOON`
    effects_slow: Option<Instant>,
    held: std::collections::VecDeque<Msg>,
    /// A whole scene's being made, see `makes_ahead`, and what's sent after
    /// it is held till it's in: its tab, and whether it's still wanted
    making: Option<(Arc<str>, Arc<std::sync::atomic::AtomicBool>)>,
    /// The images each effect's node draws, and how wide, kept while the
    /// effect is, as it runs again on them whenever the node changes
    effect_images: HashMap<String, EffectImages>,
    /// Whether what custom effects drew came since what's of nodes gone was
    /// last looked for
    effects_came: bool,
    /// Images made smaller than what's asked for them again takes, not had
    /// at that since
    lessened: crate::native_renderer::fast::HashSet<String>,
    /// Images kept bigger than anything in the view takes, since when, and
    /// when that was last looked at, see `lessen_unseen`
    left_behind: (HashMap<String, Instant>, Instant),
    /// How long looking took
    left_behind_took: Duration,
    /// Those made smaller for that, not for want of room
    unseen_gone: crate::native_renderer::fast::HashSet<String>,
    /// Bytes of images had again after being let go since the view rested
    images_back: usize,
    /// Bytes of images as they were last fitted to it
    fitted_to: usize,
    /// Whether the view's moved since room was made for what waited, see
    /// `make_room`
    room_due: bool,
    /// Whether any of what waited for the view to stop still does
    waited: bool,
    /// Whether it kept images past the budget for levels yet to be drawn,
    /// which go once those are
    kept_for_levels: bool,
    /// Images still to be made smaller at rest, a few milliseconds' worth a
    /// pass
    halve_later: Vec<Smaller>,
    /// Images yet to look at for those to move out of heaps to be emptied,
    /// by where their resources are, see `gather`
    gathering: (Vec<String>, crate::native_renderer::fast::HashSet<usize>),
    /// When that was last looked into, and what the heaps held after
    gathered: (Instant, [(usize, usize); 2]),
    /// When they were found
    smaller_found: Instant,
    /// Images drawn with since then, while there are any left
    drawn_since: crate::native_renderer::fast::HashSet<String>,
    /// What the view needs of what custom effects drew, made smaller after
    /// those if it's past the budget still
    effects_after: Option<HashMap<String, f64>>,
    /// What's near the view, and how much of small copies of the rest is kept
    /// once those are made
    small_after: Option<(HashMap<Name, f64>, usize)>,
    /// Images Skia's drawn since the file was opened, which it can't from a
    /// sheet
    alone: super::sheets::Alone,
    /// What custom effects drew that's had again for what's drawn next, as
    /// what's drawn now was before it was let go of
    for_next: crate::native_renderer::fast::HashSet<String>,
    /// Where units were drawn without images or effects not here yet, or
    /// with them at another size, by image: drawn again once they come,
    /// though the pictures that drew them may have gone by then
    waiting_areas: HashMap<String, Vec<Rect>>,
    /// Units that drew with each image, missing or at some size, which are
    /// drawn again once it comes, and the least and the most zoom any was
    /// drawn at since it last did that it bigger would have drawn otherwise,
    /// or infinity and none
    image_units: HashMap<String, HashMap<usize, (f32, f32)>>,
    /// The same of what drew each image before it was made smaller, by how
    /// big it was then: had again as big, it draws them no otherwise
    drew_bigger: HashMap<String, Vec<(i32, HashMap<usize, (f32, f32)>)>>,
    /// Units drawn with images that have come sharper since, by the least
    /// and the most zoom drawn again for them: what's further out had them
    /// big enough, as did what's closer, before they were made smaller
    sharper_from: super::rt::IdMap<usize, (f32, f32)>,
    /// Counts up for a unit when what it draws changes but what it is
    /// doesn't, as when an image it drew comes
    versions: super::rt::IdMap<usize, u64>,
    /// Counts up for a unit when an image it drew comes sharper: what's
    /// drawn of it is out of date for tiles, but thumbs, which are drawn
    /// small anyway, show the same thing
    sharpened: super::rt::IdMap<usize, u64>,
    version_next: u64,
    /// Changes with units or their versions, so `check` knows when to look
    revision: u64,
    checked_revision: u64,
    /// Each unit as of the last `check`, in the order they're drawn: what
    /// it is, where, and its version
    checked: Vec<Mark>,
    /// Units whose version changed since the last check, which is all that
    /// changed unless `units_rebuilt`, and where each unit's mark is in
    /// `checked`
    touched: Vec<usize>,
    /// Of those, the ones that changed only as photos they drew without came,
    /// and those that changed otherwise too, which aren't
    photos_came: super::rt::IdMap<usize, bool>,
    units_rebuilt: bool,
    checked_at: super::rt::IdMap<usize, usize>,
    /// Whether `pictures`, `thumbs`, `rasters`, `image_units`, `versions`
    /// or `sharpened` may hold slots no unit has, since `settle_units` last
    /// let go of those. Only units going and `bump` put them there, as all
    /// else adds for units as they're drawn
    slot_strays: bool,
    /// Whether two units before had the same key, see `rebuild_units`
    repeats: bool,
    /// How many units at either end the last `rebuild_units` left as they
    /// were at the last check, and of how many, unless there was another
    /// between
    unmatched: Option<(usize, usize, usize)>,
    replaced: Replaced,
    /// Textures let go of, freed once the queue passes each fence value
    graves: Vec<(u64, Vec<windows::Win32::Graphics::Direct3D12::ID3D12Resource>)>,
    maker: Option<Maker>,
}

/// A unit as `check` knows it: its slot, bounds as bits, a hash of its
/// version and where it's placed (see `Painter::mark`), and when an image it
/// drew last came sharper
type Mark = (usize, [u32; 4], u64, u64);

/// The zooms what draws a photo it had none of is drawn otherwise from and
/// to, see `Painter::sharpen`: any
const PHOTO_CAME: (f32, f32) = (f32::NEG_INFINITY, f32::INFINITY);
/// As what drew an image missing, or a picture that's drawn at more zooms
/// than one
const ANY_ZOOM: (f32, f32) = (0.0, f32::INFINITY);
/// And what drew it as big as it takes: none
const DREW_WHOLE: (f32, f32) = (f32::INFINITY, 0.0);

/// Adds the zooms of `more` to those of `units`
fn widen(units: &mut HashMap<usize, (f32, f32)>, more: &HashMap<usize, (f32, f32)>) {
    for (&unit, (from, to)) in more {
        let span = units.entry(unit).or_insert(DREW_WHOLE);
        *span = (span.0.min(*from), span.1.max(*to));
    }
}

/// Lets go of what `map` has of the units `gone`, each looked for where
/// they're few, as going through it all for one took longer than the rest of
/// an edit to it
fn let_go<V, S: std::hash::BuildHasher>(map: &mut std::collections::HashMap<usize, V, S>, gone: &IdSet<usize>) {
    let few = gone.len() * 4 < map.len();
    #[cfg(test)]
    WORK[6].fetch_add(if few { gone.len() } else { map.len() }, std::sync::atomic::Ordering::Relaxed);
    if few {
        for &slot in gone {
            map.remove(&slot);
        }
    } else {
        map.retain(|slot, _| !gone.contains(slot));
    }
}

impl Painter {
    pub fn new(mut gpu: Gpu, requests: Arc<Requests>, effects: Sender<Job>, kept: Kept, hub: Arc<Hub>) -> Self {
        let opened = gpu.vello.take();
        let vello_starting = (std::env::var_os("LIGMA_NATIVE_VELLO").as_deref() != Some(std::ffi::OsStr::new("0"))).then(|| super::vello::start(&gpu.device, gpu.adapters.vello.clone(), opened));
        requests.uploads.start(&gpu.device);
        super::run::IMAGE_FLOOR_NOW.store(super::run::floor_of(0, 0), std::sync::atomic::Ordering::Relaxed);
        kept.lock().unwrap().uploads = requests.uploads.clone();
        Self {
            vello: None,
            vello_paths: Default::default(),
            image_coarser: 0,
            atlas_used: 0,
            blur_coarser: 0,
            blur_view: None,
            changing: Default::default(),
            looks: Default::default(),
            aliases: Default::default(),
            regrouped: Default::default(),
            regroups: Default::default(),
            regroups_checked: false,
            unchanged: Default::default(),
            strata: None,
            unders: IdMap::default(),
            only: None,
            under_at: None,
            over_at: None,
            mid_at: None,
            part: None,
            page_drawn: Default::default(),
            part_of: (0, 0),
            finest: false,
            finer: Finer::default(),
            coarse: Default::default(),
            #[cfg(test)]
            images_drew: Vec::new(),
            blur_rows: 0,
            fine_glass: false,
            coarser_at: Default::default(),
            vello_restarts: Vec::new(),
            vello_too_big: None,
            vello_cant: Default::default(),
            pass_began: Instant::now(),
            may_cut: false,
            cut: false,
            filling: false,
            image_came_at: Instant::now(),
            levels_begun: false,
            far_redrawn: Instant::now(),
            levels_redrawn: Instant::now(),
            crowded: false,
            finishing: None,
            finished: None,
            lacking: Vec::new(),
            unseen: None,
            only_unseen: false,
            opening: None,
            vello_starting,
            vello_again: None,
            vello_uses: Default::default(),
            vello_shown: HashMap::default(),
            vello_shown_before: HashMap::default(),
            vello_in_view: HashMap::default(),
            unfinished: false,
            all_drawn: Instant::now(),
            fragments: Default::default(),
            swept: Instant::now(),
            gpu,
            kit: Kit::new(),
            tree: None,
            octaves: Vec::new(),
            seeded: HashMap::default(),
            seeds_asked: HashMap::default(),
            phase: (0.0, 0.0),
            units: Vec::new(),
            runs: Default::default(),
            units_of: 0,
            content: None,
            pictures: Default::default(),
            unrecorded: Default::default(),
            images: Images::default(),
            asked: HashMap::default(),
            wanted: HashMap::default(),
            needed: HashMap::default(),
            grown: HashMap::default(),
            effects_just_came: HashMap::default(),
            shrunk: HashMap::default(),
            floors: HashMap::default(),
            failed: HashMap::default(),
            tiles: Default::default(),
            mismatched: Default::default(),
            scratch: Vec::new(),
            pending: None,
            tiles_sent: None,
            sliced: 0,
            pace: Default::default(),
            made: 0,
            rasters: Default::default(),
            raster_bytes: 0,
            rasters_made: 0,
            slice: None,
            off_page: false,
            drawn_tiles: Default::default(),
            ahead_from: Instant::now(),
            pipelined: false,
            rasters_off: false,
            spare: Vec::new(),
            published: None,
            listed: Default::default(),
            changes_drawn: 0,
            images_later: std::collections::VecDeque::new(),
            edited_seq: 0,
            edits: 0,
            arrivals: 0,
            patterns: Patterns::new(),
            serial: 0,
            whole: None,
            last_whole: None,
            hub,
            drew: false,
            live: None,
            fitted: Instant::now(),
            fit_took: Duration::ZERO,
            fresh: false,
            rest: (0, (0.0, 0.0)),
            average: skia_safe::RuntimeEffect::make_for_shader(AVERAGE, None)
                .map_err(|error| log::warn!("native renderer: average: {error}"))
                .ok(),
            config: config(),
            cleaned: Instant::now(),
            budget: None,
            pressed: false,
            most_tiles: VELLO_TILES,
            level: 0,
            blank: None,
            #[cfg(test)]
            drawn_before: Default::default(),
            verifying: false,
            verified: 0,
            pyramid: Vec::new(),
            between: Vec::new(),
            drawn: Instant::now(),
            released: true,
            rested: false,
            refitted: true,
            fitted_drawn: true,
            fitted_still: true,
            fit_next: false,
            came: Instant::now(),
            heaps_seen: (Instant::now(), 0),
            freed: true,
            asleep: false,
            checker: skia_safe::RuntimeEffect::make_for_shader(CHECKER, None)
                .map_err(|error| log::warn!("native renderer: checker: {error}"))
                .ok(),
            grid: skia_safe::RuntimeEffect::make_for_shader(GRID_LINES, None)
                .and_then(|lines| skia_safe::RuntimeEffect::make_for_blender(GRID_COLOR, None).map(|color| (lines, color)))
                .map_err(|error| log::warn!("native renderer: grid: {error}"))
                .ok(),
            view: None,
            resized: None,
            zoom: (0.0, Instant::now()),
            zoom_was: Instant::now(),
            moved: Instant::now(),
            motion: None,
            velocity: (0.0, 0.0),
            widening: 0.0,
            whole_took: Duration::ZERO,
            unchecked: None,
            chunked: None,
            chunked_cant: None,
            seq: 0,
            tab: None,
            whole_sum: None,
            parked: Vec::new(),
            outlined: None,
            closed: Vec::new(),
            closed_since: false,
            park: true,
            thumbs: Default::default(),
            thumb_pages: Vec::new(),
            thumbs_made: 0,
            thumbs_ahead: false,
            thumbs_full: false,
            thumbs_derived: 0,
            pages_cleared: 0,
            thumb_later: false,
            thumb_serial: 0,
            thumb_deadline: None,
            page_images: Vec::new(),
            at: (0, 0, 0),
            edited: Instant::now().checked_sub(EDITING).unwrap_or_else(Instant::now),
            sent: None,
            units_due: None,
            frame: 0,
            dirty: true,
            requests,
            holds: Vec::new(),
            effects,
            effects_waiting: Vec::new(),
            effects_running: HashMap::default(),
            effects_again: HashMap::default(),
            inputs: Arc::default(),
            inputs_took: Duration::ZERO,
            effects_later: Vec::new(),
            effects_new: Vec::new(),
            effects_due: Vec::new(),
            making: None,
            effects_since: Instant::now(),
            effects_slow: None,
            held: Default::default(),
            effect_nodes: HashMap::default(),
            effect_last: HashMap::default(),
            effect_at: HashMap::default(),
            effect_images: HashMap::default(),
            effects_came: false,
            lessened: Default::default(),
            left_behind: (HashMap::default(), Instant::now()),
            left_behind_took: Duration::ZERO,
            unseen_gone: Default::default(),
            images_back: 0,
            fitted_to: 0,
            room_due: false,
            waited: false,
            kept_for_levels: false,
            halve_later: Vec::new(),
            gathering: Default::default(),
            gathered: (Instant::now(), Default::default()),
            smaller_found: Instant::now(),
            drawn_since: Default::default(),
            effects_after: None,
            small_after: None,
            alone: Default::default(),
            for_next: Default::default(),
            waiting_areas: HashMap::default(),
            image_units: HashMap::default(),
            drew_bigger: HashMap::default(),
            sharper_from: Default::default(),
            versions: Default::default(),
            sharpened: Default::default(),
            version_next: 0,
            revision: 1,
            checked_revision: 0,
            checked: Vec::new(),
            touched: Vec::new(),
            photos_came: Default::default(),
            units_rebuilt: true,
            checked_at: Default::default(),
            slot_strays: false,
            repeats: false,
            unmatched: None,
            replaced: Replaced::default(),
            graves: Vec::new(),
            maker: None,
            kept,
            #[cfg(test)]
            effects_answered: 0,
            redrawing: None,
            #[cfg(test)]
            rests: Vec::new(),
        }
    }

    /// Frees textures let go of (see `Tex`) once the GPU's done with them:
    /// all asked of it so far is submitted, and freed once the queue passes
    /// a fence signalled after
    fn bury(&mut self) {
        let _span = super::span::span("bury");
        let buried = super::present::buried();
        if !buried.is_empty() {
            let _ = self.gpu.context.flush_and_submit();
            let value = self.gpu.signal();
            self.graves.push((value, buried));
        }
        let passed = self.gpu.passed();
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.graves).into_iter().partition(|(value, _)| *value <= passed);
        self.graves = kept;
        let gone: Vec<_> = gone.into_iter().flat_map(|(_, resources)| resources).collect();
        if !gone.is_empty() {
            match &self.maker {
                Some(maker) => {
                    let _ = maker.work.send(Making::Free(gone));
                }
                None => drop(gone),
            }
        }
    }

    /// Skia keeps all that's let go of to use again, surfaces and images
    /// outside its budget too, which few of are ever the same size: effects'
    /// inputs once read, images a sharper or smaller one replaced, and what
    /// they were uploaded through. As a file opens hundreds of megabytes of
    /// it came within half a second, so past `UNUSED_MOST` what's been
    /// unused longest goes as soon as the GPU's done with it. Not where
    /// Skia draws the view, which uses its layers and masks again
    fn let_go_of_unused(&mut self) {
        let Some(vello) = self.vello.as_mut() else { return };
        // Vello's pictures of images let go of keep them too
        let gone = self.images.gone();
        if gone > 0 && vello.keep_pictures(&self.images, gone) {
            self.images.clear_gone();
        }
        vello.collect();
        let unused = self.gpu.context.resource_cache_purgeable_bytes();
        if unused > UNUSED_MOST {
            let _span = super::span::span("let go of unused");
            self.gpu.context.purge_unlocked_resource_bytes(unused - UNUSED_MOST, true);
        }
        super::committed::tidy();
        self.gpu.smaller.tidy_sheets();
    }

    pub fn run(mut self, messages: Receiver<Msg>) {
        super::present::drawing(true);
        self.serve(messages);
        let _ = self.gpu.context.flush_submit_and_sync_cpu();
        // The threads that share these may be waiting on a page for long
        self.requests.uploads.stop();
        *self.hub.snapshot.lock().unwrap() = None;
        *self.hub.clean.lock().unwrap() = None;
        drop(self);
        super::present::done(true);
    }

    fn serve(&mut self, messages: Receiver<Msg>) {
        super::profile::register();
        super::monitor::start();
        // What Skia makes only as it's flushed
        let _purpose = super::gpu_census::purpose("skia");
        // How long until there's more to draw, if there is
        let mut next: Option<Duration> = Some(Duration::ZERO);
        // Time busy, passes and the slowest this second, while tracing
        let mut second = (Duration::ZERO, 0u32, Duration::ZERO, Instant::now());
        // Time the pass before took but for taking in changes
        let mut drawing = Duration::ZERO;
        loop {
            if tracing() || super::span::watched() {
                super::span::begin();
            }
            self.bury();
            self.gpu.handed.tidy();
            self.gpu.smaller.tidy(unsafe { self.gpu.fence.GetCompletedValue() });
            {
                let _span = super::span::span("what the GPU has done");
                self.gpu.context.check_async_work_completion();
            }
            self.let_go_of_unused();
            #[cfg(test)]
            if !visual::bare() {
                let gone = self.vello.as_ref().map_or(0, |vello| vello.pictures_gone(&self.images));
                let holds = [self.images.bytes(), self.gpu.context.resource_cache_usage().resource_bytes, self.gpu.context.resource_cache_purgeable_bytes(), gone];
                for (held, now) in HOLDS.iter().zip(holds) {
                    held.store(now, std::sync::atomic::Ordering::Relaxed);
                }
                self.watch_images(gone);
            }
            self.inputs_took = Duration::ZERO;
            // One that goes on from the last takes in what changed, but does
            // nothing else first
            let goes_on = std::mem::take(&mut self.cut);
            self.pass_began = Instant::now();
            self.take_out_alone();
            let mut took_in = false;
            if !goes_on && self.later_due() {
                took_in = true;
                for (key, width) in std::mem::take(&mut self.effects_later) {
                    // Another of these may have asked for it bigger since
                    let width = self.asked.get(&key).copied().unwrap_or(width);
                    self.request(&key, width, None);
                }
            }
            // Drawing stops waiting for these, but none of it's drawn in
            // outline mode, which would hold every frame after for good
            if self.outlined.is_some() || self.effects_since.elapsed() >= EFFECTS_HOLD {
                self.effects_due.clear();
            }
            let waiting = Instant::now();
            let mut held = if self.effects_due.is_empty() && self.making.is_none() { std::mem::take(&mut self.held) } else { Default::default() };
            let resting = self.resting(next);
            let most = if resting { super::rest::LULL } else { Duration::from_millis(100) };
            let wait = if self.dirty || !self.images_later.is_empty() || self.smaller_left() || !self.gathering.0.is_empty() || !held.is_empty() { Duration::ZERO } else { next.unwrap_or(most).min(most) };
            if self.rested != resting {
                self.rested = resting;
                super::rest::TICKS.lock().unwrap().draws(!resting);
            }
            let wait = if self.later_due() { wait.min(Duration::from_millis(1)) } else { wait };
            // Photos that waited while the view moved come once it's stopped
            let wait = if self.requests.moves() { wait.min(SETTLE) } else { wait };
            let first = if wait.is_zero() {
                match messages.try_recv() {
                    Ok(message) => Some(message),
                    Err(std::sync::mpsc::TryRecvError::Empty) => None,
                    Err(_) => return,
                }
            } else {
                match messages.recv_timeout(wait) {
                    Ok(message) => Some(message),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            };
            let idle = waiting.elapsed();
            let busy = Instant::now();
            self.pass_began += idle;
            // Changes that take longer to take in than to come had it take
            // them in till they stopped, and none shown till then. So past
            // a while of them, those yet to come wait till those here are
            // drawn and shown
            let drew = drawing;
            #[cfg(test)]
            let drew = COUNTED.lock().unwrap().as_ref().map_or(drew, |counted| counted.draw);
            let most = (drew * FRAMES_FOR_DRAWING).clamp(FRAMES_A_PASS, FRAMES_A_PASS_MOST);
            let (mut on_frames, mut enough) = (Duration::ZERO, false);
            let mut message = held.pop_front();
            held.extend(first);
            if message.is_none() {
                message = held.pop_front();
            }
            {
                let _span = super::span::span("messages");
                // Images are taken in a few milliseconds' worth a pass, as
                // a page's worth coming at once would hold up all else
                let mut on_images = Duration::ZERO;
                while on_images < IMAGES_A_PASS && !goes_on {
                    let Some(image) = self.images_later.pop_front() else { break };
                    let started = Instant::now();
                    self.handle(image);
                    on_images += started.elapsed();
                }
                took_in |= !on_images.is_zero();
                while let Some(one) = message {
                    // It came before all that's held
                    let mut one = match one {
                        Msg::Made(frame, wanted) => {
                            if wanted.load(std::sync::atomic::Ordering::Relaxed) {
                                self.making = None;
                                self.held.push_front(Msg::Frame(frame));
                                if self.effects_due.is_empty() {
                                    let mut first = std::mem::take(&mut self.held);
                                    first.append(&mut held);
                                    held = first;
                                }
                            } else {
                                super::pool::later(move || drop(frame));
                            }
                            message = held.pop_front().or_else(|| if enough { None } else { messages.try_recv().ok() });
                            continue;
                        }
                        one => one,
                    };
                    if self.holds_up(&one) {
                        // What it waits for may be waiting for images, but
                        // a scene being made isn't
                        if let Msg::Frame(frame) = &mut one {
                            if self.making.is_none() {
                                frame.hold = None;
                            }
                        }
                        self.held.push_back(one);
                        message = held.pop_front().or_else(|| if enough { None } else { messages.try_recv().ok() });
                        continue;
                    }
                    // What waited till now came before it, such as the last
                    // frames of the tab before
                    if !self.held.is_empty() && self.effects_due.is_empty() && self.making.is_none() {
                        let mut first = std::mem::take(&mut self.held);
                        first.push_back(one);
                        first.append(&mut held);
                        held = first;
                        message = held.pop_front();
                        continue;
                    }
                    // Only woken, there's nothing to take in
                    took_in |= !matches!(one, Msg::Gpu);
                    // What else comes is handled with the units as of the
                    // frames before it, but for the GPU waking it, the view,
                    // and images, which only mark where they're drawn
                    if !matches!(one, Msg::Frame(..) | Msg::Gpu | Msg::View(..) | Msg::Image(..) | Msg::Shared { .. }) {
                        self.settle_units();
                    }
                    if matches!(one, Msg::Image(..) | Msg::Shared { .. }) {
                        if goes_on || on_images >= IMAGES_A_PASS || !self.images_later.is_empty() {
                            self.images_later.push_back(one);
                        } else {
                            let started = Instant::now();
                            self.handle(one);
                            on_images += started.elapsed();
                        }
                    } else {
                        let frame = matches!(one, Msg::Frame(..)).then(Instant::now);
                        // Nor while the GPU's at the last, which nothing's
                        // drawn after till it's done
                        #[cfg(test)]
                        while frame.is_some() && COUNTED.lock().unwrap().as_ref().is_some_and(|counted| counted.hold || self.whole_busy()) {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        if !self.handle(one) {
                            return;
                        }
                        let took = frame.map_or(Duration::ZERO, |started| started.elapsed());
                        #[cfg(test)]
                        let took = COUNTED.lock().unwrap().as_ref().filter(|_| frame.is_some()).map_or(took, |counted| counted.change);
                        on_frames += took;
                    }
                    enough = on_frames >= most;
                    message = held.pop_front().or_else(|| if enough { None } else { messages.try_recv().ok() });
                }
                self.settle_units();
                self.holds.clear();
            }
            // Nothing drawn now would be shown. The present thread has it
            // started over
            if self.gpu.removed() {
                (self.dirty, next) = (false, None);
                continue;
            }
            // Tiles are put once the GPU's done with them, which wakes this
            // thread, rather than waited for
            self.settle_drawn();
            // The latest frame is handed over before more is drawn, which
            // takes a while, and again with what's drawn
            self.dirty = false;
            self.publish();
            self.only_unseen = false;
            // A change is drawn by the pass that takes it in
            self.may_cut = !goes_on && on_frames.is_zero();
            next = if took_in && self.is_pass_full() {
                self.cut = true;
                Some(Duration::ZERO)
            } else {
                self.filling = true;
                // Vello starts meanwhile, to draw the scene as outline mode's left
                let next = match self.is_outlined() {
                    true => (!self.vello_ready() && self.vello_starting.is_some()).then_some(Duration::from_millis(16)),
                    false => self.fill(),
                };
                self.filling = false;
                next
            };
            // What's left waits for no longer than it takes to begin the next
            #[cfg(test)]
            assert!(!self.cut || next == Some(Duration::ZERO), "a pass was cut, and the next waits {next:?}");
            #[cfg(test)]
            {
                PASSES_CUT[0].fetch_add(self.cut as usize, std::sync::atomic::Ordering::Relaxed);
                let drew = self.drawn_tiles.back().is_some_and(|drawn| drawn.started >= self.pass_began);
                let both = drew && on_frames.is_zero() && self.image_came_at >= self.pass_began;
                PASSES_CUT[1].fetch_add(both as usize, std::sync::atomic::Ordering::Relaxed);
                PASSES_CUT[2].fetch_add((self.cut && goes_on) as usize, std::sync::atomic::Ordering::Relaxed);
            }
            // With tiles it's done with meanwhile, there may be more to draw
            if self.settle_drawn() {
                next = Some(Duration::ZERO);
            } else if !self.drawn_tiles.is_empty() {
                next = Some(next.map_or(UNCHECKED_LOOK, |next| next.min(UNCHECKED_LOOK)));
            }
            self.unfinished = next.is_some() && !(self.only_unseen && self.drawn_tiles.is_empty());
            if !self.unfinished && self.all_drawn < self.moved.max(self.came) {
                self.all_drawn = Instant::now();
            }
            // With nothing more to draw at once, or more changes to take in
            // first, the whole view Vello drew last is shown once it's drawn
            if (next != Some(Duration::ZERO) || enough) && self.unchecked.is_some() && !self.unchecked_busy() {
                self.settle_unchecked();
            }
            self.publish();
            self.make_room();
            if std::mem::take(&mut self.drew) {
                self.drawn = Instant::now();
                self.released = false;
                self.fitted_drawn = false;
                self.refitted = false;
                self.freed = false;
                // Images sized for where the view was go while it moves on,
                // not only once it stops. Going over a big file's takes
                // milliseconds, which a drag's next frame waited for each
                // second, with nothing to let go of since the last time
                if self.zoom.1.elapsed() >= SETTLE && self.fitted.elapsed() > Duration::from_secs(1) && std::mem::take(&mut self.fit_next) {
                    #[cfg(test)]
                    FITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    self.fitted = Instant::now();
                    self.fit_images(false);
                } else if self.fit_due() {
                    // Past the budget as more come into view, those it's
                    // left behind go at once, zooming too, not a second on
                    self.fitted = Instant::now();
                    self.fit_images(true);
                } else if self.smaller_left() && (next != Some(Duration::ZERO) || self.smaller_found.elapsed() > FIT_SOON || self.past_most()) {
                    // Between what's drawn, or once they've waited a while
                    // for that, as with photos coming there's always more
                    self.make_smaller_later();
                } else if next != Some(Duration::ZERO) && self.gather_due() {
                    self.gather();
                }
            } else if self.image_came_at > self.fitted && self.fit_due() {
                // Nor do they pile up while what's drawn waits for them
                self.fitted = Instant::now();
                self.fit_images(true);
            } else if self.smaller_left() {
                self.make_smaller_later();
            } else if next != Some(Duration::ZERO) && self.gather_due() {
                self.gather();
            } else if next == Some(Duration::ZERO) || !self.drawn_tiles.is_empty() || self.unchecked.is_some() {
                // What a tile's drawn with isn't given back before it's drawn,
                // which can take a slow computer longer than any of these wait,
                // and it'd be made again each time
            } else if !self.fitted_drawn && !self.unfinished && self.images.bytes() > self.images_budget() {
                // What only the last tiles drawn needed
                self.fitted_drawn = true;
                self.fit_images(true);
            } else if !self.released && self.drawn.elapsed() > IDLE {
                // Layers and scratch from drawing tiles stay with the GPU
                // driver for reuse until given back
                self.released = true;
                if self.tab.as_ref().map_or(self.parked.is_empty() && !self.closed.is_empty(), |tab| self.closed.contains(tab)) {
                    self.close_tab();
                } else {
                    self.trim();
                }
            } else if !self.refitted && self.drawn.elapsed() > NEEDED_FOR {
                // Images kept bigger for where the view was moving are made
                // as small as the view needs once that's past
                self.refitted = true;
                self.fit_images(false);
            } else if !self.freed && self.drawn.elapsed() > FREE_AFTER {
                self.freed = true;
                self.sleep();
            }
            // Nor while it goes on moving are those kept that it's left behind
            if self.left_behind.1.elapsed() > UNSEEN_LOOK.max((self.left_behind_took * 200).min(UNSEEN_LOOK_MOST)) && !self.smaller_left() && (!self.fitted_still || !self.left_behind.0.is_empty()) {
                self.lessen_unseen();
            }
            // Images far bigger than the view shows them go once it's been
            // still a while, edits or not: a file others work in is drawn
            // again every few seconds, so never gets to any of the above
            if !self.fitted_still && !self.unfinished && self.moved.elapsed().min(self.came.elapsed()) > NEEDED_FOR {
                self.fitted_still = true;
                self.fit_images_within(0, false, true);
                self.requests.uploads.rest();
                self.update_memory();
            }
            // As is what's free of the heap and the driver's, now and then for
            // as long as anything's drawn or taken in, as what's in use one
            // time is free the next. How much is free takes 80 ms to add up in
            // a big file, asking for it under one with nothing to give, and
            // what the process takes doesn't tell, as the driver keeps more
            if !self.unfinished && self.moved.elapsed().min(self.came.elapsed()).min(self.all_drawn.elapsed()).min(self.heaps_seen.0.elapsed()) > FREE_AFTER {
                let (seen, stirred) = self.heaps_seen;
                let stirs = stirs();
                let stopped = STOPPED.swap(false, std::sync::atomic::Ordering::Relaxed);
                let give = stopped || seen < self.moved.max(self.came).max(self.drawn) || stirs != stirred;
                if give {
                    // Not started from here, which an edit would wait on
                    #[cfg(test)]
                    GIVING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    super::pool::later(move || give_heaps_back(stirs));
                }
                self.heaps_seen = (Instant::now(), stirs);
            }
            // Where the time went while frames waited on this thread
            if let Some((took, steps)) = super::span::end(SLOW_STEP, idle) {
                second.0 += took;
                second.1 += 1;
                second.2 = second.2.max(took);
                if took > SLOW_PASS {
                    let (used, budget) = self.gpu.used_and_budget();
                    trace(|| format!("slow render pass {:.0}ms, gpu {} of {} MB: {steps}", took.as_secs_f64() * 1000.0, used >> 20, budget >> 20));
                }
                // How busy this thread was, a line a second
                if second.3.elapsed() >= Duration::from_secs(1) {
                    let (used, budget) = self.gpu.used_and_budget();
                    trace(|| {
                        format!(
                            "render thread busy {:.0}% over {:.0}ms, {} passes, slowest {:.0}ms, gpu {} of {} MB",
                            second.0.as_secs_f64() * 100.0 / second.3.elapsed().as_secs_f64(),
                            second.3.elapsed().as_secs_f64() * 1000.0,
                            second.1,
                            second.2.as_secs_f64() * 1000.0,
                            used >> 20,
                            budget >> 20
                        )
                    });
                    trace(|| self.holds());
                    second = (Duration::ZERO, 0, Duration::ZERO, Instant::now());
                }
            }
            self.dirty = next == Some(Duration::ZERO);
            self.redrawn(next);
            drawing = busy.elapsed().saturating_sub(on_frames);
            #[cfg(test)]
            if let Some(counted) = COUNTED.lock().unwrap().as_mut().filter(|_| !on_frames.is_zero()) {
                let count = on_frames.as_micros() / counted.change.as_micros();
                counted.passes.push((count as u32, self.changes_drawn >= self.seq));
            }
            #[cfg(test)]
            PASSES.lock().unwrap().push(busy.elapsed().as_secs_f64() * 1000.0);
            #[cfg(test)]
            visual::allocated(0);
            #[cfg(test)]
            self.rested(next);
        }
    }

    /// Whether the view's in outline mode, which shows nothing of the scene, so
    /// nothing of it's drawn. What's drawn and its images are let go of once
    /// it's been for `OUTLINED_KEPT`, and had again as it's left, as with a tab
    /// that's drawn anew
    fn is_outlined(&mut self) -> bool {
        if self.view.as_ref().is_none_or(|view| view.outline().is_none()) {
            self.outlined = None;
            return false;
        }
        let (since, held) = *self.outlined.get_or_insert((Instant::now(), true));
        if held && since.elapsed() >= OUTLINED_KEPT {
            self.outlined = Some((since, false));
            trace(|| "nothing of the scene's kept in outline mode".into());
            self.forget_drawn();
            self.let_go_of_images();
            *self.hub.clean.lock().unwrap() = None;
            self.publish();
        }
        true
    }

    /// Nothing's left to draw or let go of soon, so it's only woken by what
    /// comes, and looks at what's let go of over time once a second
    fn resting(&self, next: Option<Duration>) -> bool {
        next.is_none() && !self.dirty && self.released && !self.smaller_left() && self.gathering.0.is_empty() && self.effects_later.is_empty() && self.graves.is_empty() && self.moved.elapsed() > IDLE
    }

    /// Dev tools: what it holds, for the trace, once a second
    fn holds(&self) -> String {
        let mb = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
        let cache = self.gpu.context.resource_cache_usage();
        let stale = self.tiles.values().filter(|tile| tile.stale).count();
        let small = self.gpu.smaller.small().held();
        let whole = self.whole.as_ref().map_or_else(|| "none".to_string(), |whole| format!("{}x{} px={:.3}{}", whole.layer.tex.width, whole.layer.tex.height, whole.layer.px, if whole.stale { " stale" } else { "" }));
        format!(
            "render holds: units={} nodes={} images={} {:.0}MB (small ones {:.0}MB in {} heaps) originals={} {:.0}MB tiles={} ({stale} stale) {:.0}MB rasters={} {:.0}MB pictures={} thumbs={} whole={whole} skia cache={:.0}MB of {} resources asked={} images queued={} effects waiting={} running={} | {}",
            self.units.len(),
            self.tree.as_ref().map_or(0, |tree| tree.forest.nodes.len()),
            self.images.len(),
            mb(self.images.bytes()),
            mb(small.1 * super::committed::SMALL_SLOT),
            small.0,
            super::run::ENCODED_HELD.0.load(std::sync::atomic::Ordering::Relaxed),
            mb(super::run::ENCODED_HELD.1.load(std::sync::atomic::Ordering::Relaxed)),
            self.tiles.len(),
            mb(self.drawn_count() * (TILE * TILE * 4) as usize),
            self.rasters.len(),
            mb(self.raster_bytes),
            self.pictures.len(),
            self.thumbs.len(),
            mb(cache.resource_bytes),
            cache.resource_count,
            self.asked.len(),
            self.images_later.len(),
            self.effects_waiting.len(),
            self.effects_running.len(),
            self.vello.as_ref().map_or_else(|| "no vello".to_string(), |vello| vello.holds()),
        ) + &self.path_holds()
            + &self.image_holds()
    }

    /// Dev tools: the copies of the scene's paths, for the trace
    fn path_holds(&self) -> String {
        let mb = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
        let (paths, bytes) = self.tree.as_ref().map_or((0, 0), |tree| tree.path_bytes());
        let ((vello, vello_bytes), (simple, simple_bytes)) = self.vello_paths.bytes();
        format!(" | paths tree={paths} {:.0}MB vello={vello} {:.0}MB simplified={simple} {:.0}MB | trees parked={} | present skia cache={:.0}MB", mb(bytes), mb(vello_bytes), mb(simple_bytes), self.parked.len(), mb(super::present::CACHED.load(std::sync::atomic::Ordering::Relaxed)))
    }

    /// Dev tools: what images take, by kind and by size, and the biggest,
    /// for the trace
    fn image_holds(&self) -> String {
        let mb = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
        let mut kinds = [(0usize, 0usize); 2];
        let mut sizes = [(0usize, 0usize); 5];
        let mut biggest: Vec<(usize, String)> = Vec::new();
        for (key, img) in &self.images {
            let bytes = img.bytes();
            let kind = if key.starts_with(EFFECT) { 1 } else { 0 };
            kinds[kind].0 += 1;
            kinds[kind].1 += bytes;
            let side = img.image.width().max(img.image.height());
            let size = match side {
                ..=256 => 0,
                ..=512 => 1,
                ..=1024 => 2,
                ..=2048 => 3,
                _ => 4,
            };
            sizes[size].0 += 1;
            sizes[size].1 += bytes;
            let needed = self.needed.get(key.as_str()).map_or(0.0, |(width, _)| *width);
            let asked = self.asked.get(key).copied().unwrap_or(0.0);
            let vello = self.vello_in_view.get(key).map_or(0.0, |(width, _)| *width as f64);
            biggest.push((bytes, format!("{}x{} of {}x{} {} needed={needed:.0} asked={asked:.0} vello={vello:.0}", img.image.width(), img.image.height(), img.original.0, img.original.1, key.get(..12).unwrap_or(key))));
        }
        biggest.sort_by(|a, b| b.0.cmp(&a.0));
        let biggest: Vec<String> = biggest.iter().take(5).map(|(bytes, what)| format!("{:.0}MB {what}", mb(*bytes))).collect();
        format!(
            " | images fills={} {:.0}MB effects={} {:.0}MB, by side <=256 {}/{:.0}MB <=512 {}/{:.0}MB <=1k {}/{:.0}MB <=2k {}/{:.0}MB >2k {}/{:.0}MB, biggest {}",
            kinds[0].0,
            mb(kinds[0].1),
            kinds[1].0,
            mb(kinds[1].1),
            sizes[0].0,
            mb(sizes[0].1),
            sizes[1].0,
            mb(sizes[1].1),
            sizes[2].0,
            mb(sizes[2].1),
            sizes[3].0,
            mb(sizes[3].1),
            sizes[4].0,
            mb(sizes[4].1),
            biggest.join(", ")
        )
    }

    /// The tiles frames of the view show now, as the present thread
    /// composes them
    fn shown_tiles(&self) -> IdSet<TileKey> {
        let Some(view) = self.view.as_ref() else { return Default::default() };
        let mut keys = Vec::with_capacity(self.tiles.len());
        let layers = self.layers_of(true, |key| keys.push(*key));
        let (pieces, _) = cover(&layers, self.content, view, self.gpu.size);
        // Any past the tiles are whole views
        pieces.iter().filter_map(|piece| keys.get(piece.layer).copied()).collect()
    }

    /// The view's area in units and its zoom
    fn view_area(&self) -> Option<(Rect, f32)> {
        let view = self.view.as_ref()?;
        let (px, _, width, height) = view.drawn(self.gpu.size);
        Some((Rect::from_xywh(view.x as f32, view.y as f32, width as f32 / px, height as f32 / px), px))
    }

    /// The tiles of `px` (as bits) over the window's `width` by `height`
    /// pixels at (`ox`, `oy`), and `ring` tiles around, nearest the middle
    /// first
    fn tiles_over(ox: i32, oy: i32, width: i32, height: i32, px: u32, ring: i32) -> Vec<TileKey> {
        let rows = oy.div_euclid(TILE) - ring..=oy.saturating_add(height).div_euclid(TILE) + ring;
        let columns = ox.div_euclid(TILE) - ring..=ox.saturating_add(width).div_euclid(TILE) + ring;
        let mut keys = Vec::with_capacity(rows.clone().count() * columns.clone().count());
        for y in rows {
            for x in columns.clone() {
                keys.push(TileKey { px, x, y });
            }
        }
        let (mx, my) = (ox.saturating_add(width / 2) as f32 / TILE as f32, oy.saturating_add(height / 2) as f32 / TILE as f32);
        keys.sort_by(|a, b| {
            let da = (a.x as f32 + 0.5 - mx).powi(2) + (a.y as f32 + 0.5 - my).powi(2);
            let db = (b.x as f32 + 0.5 - mx).powi(2) + (b.y as f32 + 0.5 - my).powi(2);
            da.total_cmp(&db)
        });
        keys
    }

    /// The levels further out than the coarse one, each a power of two
    /// below the last, over what the view would show zoomed out to it, but
    /// only where there's anything, down to where all there is fits in
    /// view. Zooming out, the present thread scales them to the view while
    /// it's drawn exactly, rather than wait for that. Their tiles, the
    /// furthest level first, as it covers the most and has the fewest, and
    /// each level's area and zoom
    fn pyramid(&self, center: (f32, f32), width: i32, height: i32, cp: f32) -> (Vec<TileKey>, Vec<(Rect, f32)>) {
        let Some(content) = self.content else { return (Vec::new(), Vec::new()) };
        let mut levels = Vec::new();
        // The furthest is all there is, wherever the view is and however
        // far in it's zoomed, so no zoom out ever finds nothing drawn
        let fits = (width as f32 / content.width()).min(height as f32 / content.height()).log2().floor().exp2();
        // Nothing there has any size
        if !fits.is_finite() {
            return (Vec::new(), Vec::new());
        }
        // Powers of two, whatever the zoom, so zooming in a little keeps them
        let mut pk = (cp / 2.0).log2().floor().exp2();
        for _ in 0..PYRAMID_LEVELS - 1 {
            if pk <= fits {
                break;
            }
            let (w, h) = (width as f32 / pk, height as f32 / pk);
            let mut area = Rect::from_xywh(center.0 - w / 2.0, center.1 - h / 2.0, w, h);
            if area.intersect(content) {
                levels.push((area, pk));
            }
            pk /= 2.0;
        }
        levels.push((content, fits));
        levels.reverse();
        let mut keys = Vec::new();
        let mut kept = Vec::new();
        for (area, pk) in levels {
            let (x, y) = ((area.left * pk).floor() as i32, (area.top * pk).floor() as i32);
            let (r, b) = ((area.right * pk).ceil() as i32, (area.bottom * pk).ceil() as i32);
            let level = Self::tiles_over(x, y, r.saturating_sub(x) - 1, b.saturating_sub(y) - 1, pk.to_bits(), 0);
            if keys.len() + level.len() > PYRAMID_TILES {
                break;
            }
            keys.extend(level);
            kept.push((area, pk));
        }
        (keys, kept)
    }

    /// Draws what the view needs next: the whole view while the zoom changes or when most of it is missing,
    /// otherwise the tile it needs most. Tiles in view come first, quickly,
    /// then those around it, so panning finds them ready, then exactly once
    /// the view has been still a moment. Returns how long until there's
    /// more to draw, if there is
    fn fill(&mut self) -> Option<Duration> {
        let _span = super::span::span("fill");
        self.check();
        self.govern();
        // Vello's buffers keep room for the densest part a pan has drawn
        // till the view's been still a while
        vello::hold_peak(self.moved.elapsed() < VELLO_STILL);
        // Till the file's first frame comes there's nothing to draw, not
        // even its background, and Figma's own canvas shows meanwhile
        self.tree.as_ref()?;
        // While Vello starts, a second or so, what's shown stays, as Skia
        // drawing the view meanwhile can take seconds on a big file
        if !self.vello_ready() && self.vello_starting.is_some() {
            return Some(Duration::from_millis(16));
        }
        // The canvas's size comes just before the view as it shows at that
        // size. The one before would come out at another zoom in it, and
        // what's drawn for that be scaled for a moment
        if self.resized.is_some_and(|at| at.elapsed() < RESIZED) {
            return Some(Duration::from_millis(4));
        }
        let view = self.view.clone()?;
        let (px, preview, width, height) = view.drawn(self.gpu.size);
        if !px.is_finite() || px <= 0.0 {
            return None;
        }
        if px != self.zoom.0 {
            self.zoom_was = self.zoom.1;
            self.zoom = (px, Instant::now());
        }
        if let Some(left) = self.hold_for_effects() {
            return Some(left);
        }
        self.frame += 1;
        let pxb = px.to_bits();
        // From the pixel the window's corner is in, as Figma draws from a
        // fraction of one, and a preview's pixels are magnified. Figma's
        // canvas can be a pixel wider than where the browser shows it
        let (width, height) = if preview { (width, height) } else { (width + 2, height + 2) };
        let ((ox, phase_x), (oy, phase_y)) = (super::present::phase(view.x * px as f64), super::present::phase(view.y * px as f64));
        let phase = if preview { (0.0, 0.0) } else { (phase_x, phase_y) };
        self.phase = phase;
        // Not one past the view's edge where that's a tile's too, which Vello
        // never draws, and the view would wait for to be sharp
        let in_view = Self::tiles_over(ox, oy, width - 1, height - 1, pxb, 0);
        let mut around: Vec<TileKey> = Self::tiles_over(ox, oy, width, height, pxb, 1).into_iter().filter(|key| !in_view.contains(key)).collect();
        // Where a pan is headed, so its tiles are drawn before it gets there
        let moving = self.moved.elapsed() < Duration::from_millis(150);
        let (ax, ay) = if moving { ((self.velocity.0 * LOOKAHEAD * px as f64) as i32, (self.velocity.1 * LOOKAHEAD * px as f64) as i32) } else { (0, 0) };
        if (ax, ay) != (0, 0) {
            let ahead: Vec<TileKey> = Self::tiles_over(ox.saturating_add(ax), oy.saturating_add(ay), width, height, pxb, 0).into_iter().filter(|key| !in_view.contains(key)).collect();
            around.retain(|key| !ahead.contains(key));
            around.splice(..0, ahead);
        }
        around.truncate(self.config.max_tiles.saturating_sub(in_view.len()).min(AROUND_TILES));
        // The coarse level over the view, and around it and ahead
        let cp = coarse(px);
        let cpb = cp.to_bits();
        let scale = cp / px;
        let at = |x: i32, w: i32| ((x as f32 * scale).floor() as i32, (w as f32 * scale).ceil() as i32);
        let ((cx, cw), (cy, ch)) = (at(ox, width), at(oy, height));
        let coarse_view = Self::tiles_over(cx, cy, cw, ch, cpb, 0);
        let mut coarse_around: Vec<TileKey> = Self::tiles_over(cx, cy, cw, ch, cpb, 1).into_iter().filter(|key| !coarse_view.contains(key)).collect();
        if (ax, ay) != (0, 0) {
            let (cax, cay) = ((ax as f32 * scale) as i32, (ay as f32 * scale) as i32);
            let ahead: Vec<TileKey> = Self::tiles_over(cx.saturating_add(cax), cy.saturating_add(cay), cw, ch, cpb, 0).into_iter().filter(|key| !coarse_view.contains(key)).collect();
            coarse_around.retain(|key| !ahead.contains(key));
            coarse_around.splice(..0, ahead);
        }
        coarse_around.truncate(COARSE_TILES.saturating_sub(coarse_view.len()));
        let center = ((ox + width / 2) as f32 / px, (oy + height / 2) as f32 / px);
        let (pyramid, levels) = self.pyramid(center, width, height, cp);
        self.pyramid = levels.iter().map(|(_, pk)| pk.to_bits()).collect();
        // Where Vello can't, Skia draws tiles of the levels further out
        // exactly too, a part at a time, so one of those still wanted stays
        if self.pending.as_ref().is_some_and(|pending| ![&in_view, &around, &pyramid, &self.between].iter().any(|keys| keys.contains(&pending.key))) {
            self.pending = None;
        }
        let frame = self.frame;
        for key in in_view.iter().chain(&around).chain(&coarse_view).chain(&coarse_around).chain(&pyramid) {
            if let Some(tile) = self.tiles.get_mut(key) {
                tile.used = frame;
            }
        }
        let view_area = Rect::from_xywh(ox as f32 / px, oy as f32 / px, width as f32 / px, height as f32 / px);
        for (key, tile) in &mut self.tiles {
            if tile.seen && !Rect::intersects2(&view_area, &key.area()) {
                tile.seen = false;
                self.dirty = true;
            }
        }
        self.at = (ox, oy, pxb);
        // The view Vello drew here last is shown rather than drawn again
        if self.unchecked.as_ref().is_some_and(|unchecked| unchecked.at == (ox, oy, pxb)) {
            self.settle_unchecked();
        }
        // Nor is anything drawn after it till it's done, as that's checked
        // after it, and the GPU draws it first anyway
        if self.unchecked_busy() {
            return Some(UNCHECKED_LOOK);
        }
        let missing = in_view.iter().filter(|key| !self.tiles.contains_key(key)).count();
        let behind = in_view.iter().any(|key| self.tiles.get(key).is_some_and(|tile| tile.stale));
        // While something's changing, what changed is drawn into the whole
        // view at once, each frame, as Figma draws it, and tiles wait
        let editing = EDITING.saturating_sub(self.since_edit());
        #[cfg(test)]
        let editing = match LATE_IN_TEST.load(std::sync::atomic::Ordering::Relaxed) {
            1 => Duration::ZERO,
            2 if self.whole.is_some() => {
                LATE_IN_TEST.store(1, std::sync::atomic::Ordering::Relaxed);
                Duration::ZERO
            }
            _ => editing,
        };
        // While the zoom changes, Figma changes what it shows of some nodes
        // each frame, which isn't an edit to keep up with exactly
        let settle = SETTLE.saturating_sub(self.zoom.1.elapsed());
        if editing.is_zero() {
            self.drop_strata();
            self.unders.clear();
            self.changing.clear();
        }
        if !editing.is_zero() && settle.is_zero() && (behind || missing > 0 || self.whole.is_some()) {
            let current = self.whole.as_ref().filter(|whole| whole.covers((ox, oy, pxb), width, height) && !whole.stale && !whole.rough).map(|whole| (whole.is_done(), whole.vello));
            // One drawn at a time, what changes meanwhile drawn together
            // once the GPU's done
            if self.whole_busy() {
                return Some(Duration::from_millis(1));
            }
            match current {
                Some((true, _)) => return Some(editing),
                // Drawn again by what drew it, as Skia draws images and
                // effects a little otherwise, which would show where it
                // patched it till Vello drew the view again
                Some((_, true)) if self.vello_ready() => {
                    let phase = self.phase;
                    let view = (ox, oy, width, height);
                    if self.fill_strata(px, view, phase, false) || self.patch_whole_vello() || self.fill_strata(px, view, phase, true) {
                        return Some(Duration::ZERO);
                    }
                    if let Some(next) = self.fill_once(px, (ox, oy, width, height), phase) {
                        self.dirty = true;
                        return next;
                    }
                    self.patch_whole();
                }
                Some(_) => self.patch_whole(),
                None if self.vello_ready() && self.whole_from_tiles((ox, oy, width, height), pxb) => return Some(Duration::ZERO),
                None => self.draw_whole(ox, oy, width, height, px, true),
            }
            self.dirty = true;
            return Some(Duration::ZERO);
        }
        let patched = self.whole.as_ref().is_some_and(|whole| !whole.stale && !whole.is_done() && whole.at == (ox, oy, pxb));
        // Vello draws all of it at once, which a dense view took the GPU a
        // second for, only once the view's been still a while, as a pan
        // that goes on would wait for it. Till then tiles draw what changed
        let vello_whole = settle.is_zero() && self.vello_ready() && !vello_wholes();
        let whole_later = (patched && vello_whole && self.moved.elapsed() < VELLO_STILL).then(|| VELLO_STILL.saturating_sub(self.moved.elapsed()).max(Duration::from_millis(1)));
        if self.moved.elapsed() >= PAN_STILL && patched && whole_later.is_none() {
            if self.whole_busy() {
                return Some(Duration::from_millis(1));
            }
            // What changed that isn't an edit, an image come or the like,
            // is drawn from thumbs, as the view is meanwhile, rather than
            // exactly, which for a big image is hundreds of milliseconds,
            // as tiles are drawn exactly after. Vello draws it from where
            // the view is, as it would next, rather than off it, softer, for
            // a few frames
            if settle.is_zero() && self.vello_ready() {
                // Only where it changed, as edits are, where that's less than
                // half of it: all of it again took the GPU tens of
                // milliseconds and hundreds of MB more each time an image
                // came as a file opened
                if self.patch_whole_vello() {
                    return Some(Duration::ZERO);
                }
                if let Some(next) = self.fill_once(px, (ox, oy, width, height), phase) {
                    return next;
                }
            }
            self.draw_whole(ox, oy, width, height, px, true);
            self.dirty = true;
            return Some(Duration::ZERO);
        }
        // Once the zoom settles and the view's still, Vello draws the view
        // at once, exactly, so it's sharp in one pass rather than tile by
        // tile, whose tiles are drawn behind it for pans. While it pans,
        // tiles are shown, which a frame only moves
        // Not with a button held, as the view's about to be dragged again,
        // and drawing all of it can take the GPU hundreds of milliseconds
        let still = self.moved.elapsed() >= PHASE_STILL;
        let sharp = in_view.iter().all(|key| self.tiles.get(key).is_some_and(|tile| !tile.stale && tile.exact));
        let whole_at = self.whole.as_ref().is_some_and(|whole| whole.covers((ox, oy, pxb), width, height) && whole.layer.phase == phase && whole.is_done() && !whole.rough && whole.vello);
        let blurry_at = whole_at && self.whole.as_ref().is_some_and(|whole| !whole.blurry.is_empty());
        let whole_at = whole_at && !blurry_at;
        let unchecked_at = self.unchecked.as_ref().is_some_and(|unchecked| unchecked.at == (ox, oy, pxb) && unchecked.layer.covers(unchecked.at, width, height) && unchecked.layer.phase == phase);
        // Tiles land on whole pixels, so where Figma draws the view from a
        // fraction of one, it's drawn from there too once it's still
        let between = phase != (0.0, 0.0);
        // Drawn a part at a time once tiles show it all exactly, as they
        // draw what's missing sooner, and would be drawn twice
        if self.chunked.as_ref().is_some_and(|chunked| chunked.at != (ox, oy, pxb) || (chunked.tex.width, chunked.tex.height) != (width, height) || chunked.phase != phase || self.edited > chunked.started || chunked.edits != self.edits || !still) {
            if let Some(chunked) = self.chunked.take() {
                self.retire(chunked.tex);
            }
        }
        // Once a zoom settles it's drawn from there at once, rather than
        // first as tiles on whole pixels, then again
        let zoomed = self.zoom.1.elapsed() < SETTLE * 4;
        let (cant, again) = match &self.chunked_cant {
            Some((of, cant)) if *of == ((ox, oy, pxb), phase, self.edits) => (cant.again.is_none_or(|at| Instant::now() < at), cant.again),
            _ => (false, None),
        };
        let chunk = self.vello_ready() && self.tree.is_some() && settle.is_zero() && (sharp || zoomed) && between && !whole_at && !unchecked_at && !cant && !vello_wholes();
        if chunk && still {
            if blurry_at && self.chunked.is_none() {
                if self.whole_busy() {
                    return Some(Duration::from_millis(1));
                }
                if self.sharpen_whole() {
                    self.dirty = true;
                    return Some(Duration::ZERO);
                }
            }
            if let Some(next) = self.fill_chunked(px, (ox, oy, width, height), phase) {
                return next;
            }
        }
        let whole_later = match again.filter(|_| cant && between && still && !whole_at) {
            Some(at) => Some(whole_later.unwrap_or(Duration::MAX).min(at.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)))),
            None => whole_later,
        };
        let whole_later = match (chunk && !still).then(|| PHASE_STILL.saturating_sub(self.moved.elapsed()).max(Duration::from_millis(1))) {
            Some(phase_later) => Some(whole_later.map_or(phase_later, |later| later.min(phase_later))),
            None => whole_later,
        };
        // Vello draws tiles, of a level at or past the zoom while it changes,
        // which frames scale till the zoom leaves them, and exactly at the
        // zoom once it's settled
        if self.vello_ready() && self.tree.is_some() && !vello_wholes() {
            let furthest = levels.first().map(|(_, pk)| pk.to_bits());
            // A zoom changing once, as a jump to somewhere does, is drawn
            // at once at the zoom it's at, not first a level up, which took
            // a tenth of a second the view then waited on
            let zooming = !settle.is_zero() && self.zoom.1.duration_since(self.zoom_was) < SETTLE;
            let next = self.fill_vello(px, (ox, oy, width, height), furthest, &pyramid, zooming);
            let next = if next.is_none() && !settle.is_zero() { Some(settle) } else { next };
            return match (next, whole_later) {
                (Some(next), Some(later)) => Some(next.min(later)),
                (next, later) => next.or(later),
            };
        }
        let whole_here = self.whole.as_ref().is_some_and(|whole| whole.covers((ox, oy, pxb), width, height) && whole.is_done() && !whole.rough);
        // While the zoom changes, tiles of it are of no use a moment later,
        // so the whole view is drawn instead, as Figma draws every frame
        if !settle.is_zero() {
            // One drawn at the half octave this zoom's in that still covers
            // the view is scaled to it
            let half = half_octave(px);
            // Where the view will be by when another could be drawn, so the
            // next is ready before the view leaves this one
            let lag = (self.whole_took.as_secs_f64() + 0.02).min(0.1);
            let view_area = self.ahead(Rect::from_xywh(ox as f32 / px, oy as f32 / px, width as f32 / px, height as f32 / px), lag);
            let covered = self.whole.as_ref().is_some_and(|whole| {
                let layer = &whole.layer;
                let drawn = Rect::from_xywh(layer.x as f32 / half, layer.y as f32 / half, layer.tex.width as f32 / half, layer.tex.height as f32 / half);
                layer.px == half && whole.is_done() && drawn.left <= view_area.left && drawn.top <= view_area.top && drawn.right >= view_area.right && drawn.bottom >= view_area.bottom
            });
            if !whole_here && !covered {
                if self.whole_busy() {
                    return Some(Duration::from_millis(1));
                }
                self.draw_whole(ox, oy, width, height, px, true);
                self.dirty = true;
                return Some(Duration::ZERO);
            }
            return Some(settle);
        }
        // Frames are composed only of what's up to date, all of the view,
        // so where that isn't drawn yet the whole view's drawn first
        if cover(&self.layers(false), self.content, &view, self.gpu.size).1 && !self.whole_at(&view) {
            if self.whole_busy() {
                return Some(Duration::from_millis(1));
            }
            self.draw_whole(ox, oy, width, height, px, true);
            self.dirty = true;
            return Some(Duration::ZERO);
        }
        let rough: Vec<TileKey> = in_view.iter().copied().filter(|key| self.tiles.get(key).is_some_and(|tile| !tile.stale && !tile.draft && !tile.exact)).collect();
        // A view Vello drew with units of other levels standing in, shown
        // till exact tiles cover it, is drawn again exactly first
        let rough_whole = self.whole.as_ref().is_some_and(|whole| whole.rough && whole.at == (ox, oy, pxb) && whole.is_done());
        if rough_whole && (missing > 0 || behind || !rough.is_empty()) && self.vello_ready() {
            if self.whole_busy() {
                return Some(Duration::from_millis(1));
            }
            self.draw_whole(ox, oy, width, height, px, true);
            self.dirty = true;
            return Some(Duration::ZERO);
        }
        // A view Vello drew is as exact as tiles, and takes less memory, so
        // it's kept rather than tiles drawn, which close up can take seconds, the furthest level, all there is, which stands in where zooming
        // out passes what Vello's drawn, so the view never waits for it
        if whole_here && self.whole.as_ref().is_some_and(|whole| whole.vello) {
            let furthest = levels.first().map(|(_, pk)| pk.to_bits());
            let gone: Vec<TileKey> = self.tiles.keys().filter(|key| Some(key.px) != furthest).copied().collect();
            for key in &gone {
                if let Some(tile) = self.tiles.remove(key) {
                    self.drop_tile(tile);
                }
            }
            if !gone.is_empty() {
                trace(|| format!("  tiles dropped as Vello drew the whole view: {}", gone.len()));
            }
            self.dirty |= !gone.is_empty();
            let missing = pyramid.iter().copied().find(|key| Some(key.px) == furthest && !self.tiles.get(key).is_some_and(|tile| !tile.stale));
            if let Some(key) = missing {
                // Drawn once the view's been still a while, as a tile of it
                // takes tens of milliseconds no frame can be drawn in. Vello
                // draws it, as Skia records every unit of a big file for it
                let still = VELLO_STILL.saturating_sub(self.moved.elapsed().min(self.since_edit()));
                if !still.is_zero() {
                    return Some(still);
                }
                self.vello_or_skia(&[key], false);
                self.dirty = true;
                return Some(Duration::ZERO);
            }
            return None;
        }
        let ready = |tiles: &IdMap<TileKey, Tile>, key: &TileKey| tiles.get(key).is_some_and(|tile| !tile.stale && (!tile.draft || key.px != pxb));
        let mut order: Vec<(TileKey, bool)> = Vec::new();
        // Where tiles are missing, the coarse level first: it covers four
        // or more tiles' worth at once, so a pan finds something drawn
        if missing > 0 && !whole_here {
            order.extend(coarse_view.iter().copied().filter(|key| !self.tiles.contains_key(key)).map(|key| (key, false)));
        }
        order.extend(in_view.iter().copied().filter(|key| !self.tiles.contains_key(key)).map(|key| (key, false)));
        // Then the view's tiles exactly, before anything else, once it's
        // still, nor while the page changes, as while a file loads, which
        // would draw them again soon anyway
        let refine = REFINE_AFTER.saturating_sub(self.moved.elapsed().min(self.since_edit()));
        if refine.is_zero() {
            order.extend(rough.iter().map(|&key| (key, true)));
        }
        let vello = self.vello.is_some();
        // From where in a pixel the view is, as Figma draws, so each pixel of
        // a tile is one of the window's. While a pan goes on, from where the
        // tiles there are were, as all are moved with it anyway
        if self.rest.0 != pxb || refine.is_zero() {
            self.rest = (pxb, phase);
        }
        let rest = if vello { (0.0, 0.0) } else { self.rest.1 };
        let from = |key: &TileKey| if key.px == pxb { rest } else { (0.0, 0.0) };
        let soft: Vec<TileKey> = in_view.iter().copied().filter(|key| !vello && self.tiles.get(key).is_some_and(|tile| !tile.stale && !tile.draft && tile.exact && tile.phase != phase)).collect();
        // Then the furthest level, all there is, which zooming out shows
        // till what's nearer is drawn, so none ever waits. Once drawn it's
        // shown, while out of date too, so it's drawn again only when idle
        let furthest = levels.first().map(|(_, pk)| pk.to_bits());
        // Vello draws the whole view each frame, wherever it goes, so tiles
        // only stand in where it falls behind, which the furthest level
        // does, drawn once the view's been still a while, as a tile of it
        // is hundreds of milliseconds no frame can be drawn in
        let still = VELLO_STILL.saturating_sub(self.moved.elapsed().min(self.since_edit()));
        if !vello || still.is_zero() {
            order.extend(pyramid.iter().copied().filter(|key| Some(key.px) == furthest && !self.tiles.contains_key(key)).map(|key| (key, false)));
        }
        // An out of date tile is drawn again as well as it was, the whole
        // view standing in meanwhile
        order.extend(in_view.iter().filter_map(|key| self.tiles.get(key).filter(|tile| tile.stale || tile.draft).map(|tile| (*key, tile.exact))));
        if !vello {
            order.extend(around.iter().copied().filter(|key| !ready(&self.tiles, key)).map(|key| (key, false)));
            order.extend(coarse_view.iter().chain(&coarse_around).copied().filter(|key| !ready(&self.tiles, key) && key.px != pxb).map(|key| (key, false)));
            // Then those of the view drawn from elsewhere in a pixel, soft
            // where they're shown moved from there, once it's been still a
            // while. Each shows till it's drawn again
            if still.is_zero() {
                order.extend(soft.iter().map(|&key| (key, true)));
            }
            // And the levels between, so zooming out shows them less blurred
            order.extend(pyramid.iter().copied().filter(|key| !self.tiles.contains_key(key)).map(|key| (key, false)));
        }
        let mut seen = crate::native_renderer::fast::HashSet::default();
        order.retain(|item| seen.insert(*item));
        if let Some(&(key, exact)) = order.first() {
            // Not before what's sent is drawn, which a pan begun meanwhile
            // would wait for, all of it. Where there's no GPU, the processor
            // draws slower than this tells it what to
            let skia = self.vello.is_none();
            if let Some((sent, since, looked, count)) = self.tiles_sent.filter(|_| skia) {
                if self.gpu.passed() < sent {
                    self.tiles_sent = Some((sent, since, Instant::now(), count));
                    return Some(Duration::from_millis(2));
                }
                // Else it may have been drawn long before
                if looked.elapsed() < pace::LONGEST {
                    let took = since.elapsed();
                    #[cfg(test)]
                    let took = if SEEMS_SLOW.load(std::sync::atomic::Ordering::Relaxed) { Duration::from_secs(count as u64) } else { took };
                    self.pace.drew(count, took);
                }
                self.tiles_sent = None;
            }
            let tile = self.draw_tile(key, from(&key), exact, key.px != pxb && !self.pyramid.contains(&key.px));
            if skia {
                #[cfg(test)]
                SLICES[1].fetch_add(self.tiles_sent.is_some_and(|(sent, ..)| self.gpu.passed() < sent) as usize, std::sync::atomic::Ordering::Relaxed);
                self.tiles_sent = Some((self.gpu.signal(), Instant::now(), Instant::now(), std::mem::take(&mut self.sliced)));
            }
            if let Some(tile) = tile {
                self.put_tile(key, tile);
                self.verify_tile(key);
                self.drew = true;
            }
            self.evict(pxb, cpb);
            self.dirty = true;
            return Some(Duration::ZERO);
        }
        // Supersampled scratch is big, and only drawn on once the view is
        // still, so it goes once that's done
        self.scratch.retain(|(ss, _)| *ss == 1);
        // All there: the whole view drawn for the meantime can go
        if missing == 0 && !behind {
            if let Some(whole) = self.whole.take() {
                self.retire_whole(whole);
                self.dirty = true;
            }
        }
        if vello {
            let waiting = pyramid.iter().any(|key| Some(key.px) == furthest && !self.tiles.contains_key(key));
            return match (rough.is_empty(), waiting) {
                (false, _) => Some(refine),
                (true, true) => Some(still),
                (true, false) => None,
            };
        }
        if rough.is_empty() && self.moved.elapsed() > Duration::from_millis(300) {
            if self.prewarm(&view, px, &levels) {
                return Some(Duration::ZERO);
            }
            if let Some(&key) = pyramid.iter().find(|key| !self.tiles.get(key).is_some_and(|tile| !tile.stale)) {
                if let Some(tile) = self.draw_tile(key, from(&key), false, false) {
                    self.put_tile(key, tile);
                    self.drew = true;
                }
                self.evict(pxb, cpb);
                self.dirty = true;
                return Some(Duration::ZERO);
            }
        }
        match (rough.is_empty(), soft.is_empty()) {
            (false, _) => Some(refine),
            (true, false) => Some(still),
            (true, true) => None,
        }
    }

    /// Vello, once it's started and while it works
    fn vello_ready(&mut self) -> bool {
        if let Some(starting) = &self.vello_starting {
            match starting.try_recv() {
                Ok(started) => {
                    self.vello = started.ok();
                    self.vello_starting = None;
                    if self.vello.is_none() && self.gpu.adapters.vello.is_ok() && self.may_restart_vello() {
                        self.vello_again = Some(Instant::now() + VELLO_STILL * (1 << self.vello_restarts.len()));
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.vello_starting = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.vello.as_ref().is_some_and(|vello| vello.broken()) {
            // What it holds goes with it, so the GPU has room for it again
            self.vello = None;
            self.release();
            if self.may_restart_vello() {
                self.vello_restarts.push(Instant::now());
                log::warn!("native renderer: Vello stopped after an error, starting it again");
                trace(|| "Vello stopped after an error, starting it again".into());
                self.vello_starting = Some(super::vello::start(&self.gpu.device, self.gpu.adapters.vello.clone(), None));
            } else {
                log::warn!("native renderer: Vello stopped after an error, Skia draws the view");
                trace(|| "Vello stopped after an error, Skia draws the view".into());
            }
        }
        // Nothing's drawn while it starts, so not while the view moves
        if self.vello_again.is_some_and(|at| Instant::now() >= at) && self.moved.elapsed().min(self.since_edit()) >= VELLO_STILL {
            self.vello_again = None;
            self.vello_restarts.push(Instant::now());
            log::warn!("native renderer: starting Vello again");
            self.vello_starting = Some(super::vello::start(&self.gpu.device, self.gpu.adapters.vello.clone(), None));
        }
        self.vello.is_some()
    }

    /// Whether it's not been started again too often of late
    fn may_restart_vello(&mut self) -> bool {
        self.vello_restarts.retain(|at| at.elapsed() < VELLO_RESTARTS_IN);
        self.vello_restarts.len() < VELLO_RESTARTS
    }

    /// The whole view drawn by Vello at the zoom it's at, every path of it
    /// each time, over what `draw_whole` draws. False where it can't be,
    /// for Skia to draw it
    fn draw_whole_vello(&mut self, ox: i32, oy: i32, width: i32, height: i32, px: f32) -> bool {
        let _span = super::span::span("draw whole vello");
        if self.too_big() {
            return false;
        }
        // The last, once the GPU's drawn it, is shown before this is encoded
        if self.unchecked.as_ref().is_some_and(|unchecked| self.gpu.passed() >= unchecked.fence) {
            self.settle_shown();
        }
        let _purpose = super::gpu_census::purpose("whole");
        let started = Instant::now();
        let at = (ox, oy, px.to_bits());
        let lag = (self.whole_took.as_secs_f64() + 0.03).min(0.12) * 2.0;
        let area = self.ahead(Rect::from_xywh(ox as f32 / px, oy as f32 / px, width as f32 / px, height as f32 / px), lag);
        let area = area.with_outset((area.width() / 16.0, area.height() / 16.0));
        let (ox, oy, width, height) = {
            let (left, width) = whole_along((area.left * px).floor() as i32, (area.right * px).ceil() as i32, (ox, ox + width));
            let (top, height) = whole_along((area.top * px).floor() as i32, (area.bottom * px).ceil() as i32, (oy, oy + height));
            (left, top, width, height)
        };
        let view_area = Rect::from_xywh(ox as f32 / px, oy as f32 / px, width as f32 / px, height as f32 / px);
        let (w, h) = (width, height);
        let budget = if SETTLE.saturating_sub(self.zoom.1.elapsed()).is_zero() { ENCODE_SETTLED } else { ENCODE_ZOOMING };
        // Drawn while the GPU draws the last, which is checked after
        match self.vello_view_once(ox, oy, w, h, px, view_area, Some(budget)) {
            Ok((tex, counts, stats, rough)) => {
                let fence = self.gpu.signal();
                let renders = self.vello.as_ref().map_or(0, |vello| vello.renders);
                let last = self.unchecked.replace(Unchecked { layer: Layer { tex, x: ox, y: oy, phase: (0.0, 0.0), px, counts, kind: LayerKind::Whole, drawn: 0, dirt: Vec::new(), edits: None, photos: None }, fence, at, renders, started, stats, rough, patch: Vec::new(), soft: Vec::new(), blurry: Vec::new(), seq: self.seq, came: self.arrivals });
                if let Some(last) = last {
                    self.settle(last);
                }
                self.drew = true;
                true
            }
            Err(why) => {
                trace(|| format!("  whole vello px={px:.3} can't: {why}"));
                // What was drawn before is checked and shown, and Skia
                // draws this
                self.settle_unchecked();
                false
            }
        }
    }

    /// The view drawn by Vello at once, exactly, shown once it's checked.
    /// None where Vello can't, for tiles to be drawn instead
    fn fill_once(&mut self, px: f32, (ox, oy, width, height): (i32, i32, i32, i32), phase: (f32, f32)) -> Option<Option<Duration>> {
        let _span = super::span::span("fill once");
        if self.too_big() {
            return None;
        }
        let started = Instant::now();
        let reach = Rect::from_xywh(ox as f32 / px, oy as f32 / px, width as f32 / px, height as f32 / px);
        self.settle_shown();
        match self.vello_render(ox, oy, phase, width, height, px, reach, None, true) {
            Ok((tex, counts, stats, _)) => {
                let fence = self.gpu.signal();
                let renders = self.vello.as_ref().map_or(0, |vello| vello.renders);
                let at = (ox, oy, px.to_bits());
                // Drawn again at rest, in parts that fit finer
                let blurry = if self.coarse.1 == (0, 0) { Vec::new() } else { vec![reach] };
                let last = self.unchecked.replace(Unchecked { layer: Layer { tex, x: ox, y: oy, phase, px, counts, kind: LayerKind::Whole, drawn: 0, dirt: Vec::new(), edits: None, photos: None }, fence, at, renders, started, stats, rough: false, patch: Vec::new(), soft: Vec::new(), blurry, seq: self.seq, came: self.arrivals });
                if let Some(last) = last {
                    self.settle(last);
                }
                self.drew = true;
                Some(Some(Duration::ZERO))
            }
            Err(why) => {
                trace(|| format!("  once vello px={px:.3} can't: {why}"));
                None
            }
        }
    }

    /// A part more of the view Vello draws exactly at the fraction of a
    /// pixel it's at, see `Chunked`, shown once it's all drawn. None where
    /// Vello can't, for tiles to stand
    fn fill_chunked(&mut self, px: f32, (ox, oy, width, height): (i32, i32, i32, i32), phase: (f32, f32)) -> Option<Option<Duration>> {
        let _span = super::span::span("fill chunked");
        if self.too_big() {
            return None;
        }
        let at = (ox, oy, px.to_bits());
        if self.chunked.is_none() {
            let tex = self.tex(width, height)?;
            // As many tiles' worth at once as `batch` would draw, as each
            // render takes a while however little it draws
            let mut parts = Vec::new();
            let few = |(x, y, w, h): (i32, i32, i32, i32)| {
                let area = Rect::from_xywh((ox + x) as f32 / px, (oy + y) as f32 / px, w as f32 / px, h as f32 / px);
                self.units_over(area).filter(|(_, unit)| unit.bounds.width().max(unit.bounds.height()) * px >= 0.5).take(BATCH_UNITS + 1).count() <= BATCH_UNITS
            };
            for y in (0..height).step_by(2 * TILE as usize) {
                for x in (0..width).step_by(2 * TILE as usize) {
                    let block = (x, y, (2 * TILE).min(width - x), (2 * TILE).min(height - y));
                    match few(block) {
                        true => parts.push(block),
                        false => {
                            for y in (y..y + block.3).step_by(TILE as usize) {
                                parts.extend((x..x + block.2).step_by(TILE as usize).map(|x| (x, y, TILE.min(width - x), TILE.min(height - y))));
                            }
                        }
                    }
                }
            }
            let (cx, cy) = (width / 2, height / 2);
            parts.sort_by_key(|&(x, y, w, h)| (x + w / 2 - cx).pow(2) + (y + h / 2 - cy).pow(2));
            self.chunked = Some(Chunked { at, phase, tex, next: 0, parts, counts: Counts::default(), started: Instant::now(), seq: self.seq, edits: self.edits, blurry: Vec::new(), soft: Vec::new(), again: 0, came: self.arrivals });
        }
        let (x, y, w, h, first) = {
            let chunked = self.chunked.as_ref()?;
            let (x, y, w, h) = chunked.parts[chunked.next];
            (x, y, w, h, chunked.next == 0)
        };
        let reach = Rect::from_xywh((ox + x) as f32 / px, (oy + y) as f32 / px, w as f32 / px, h as f32 / px);
        let started = Instant::now();
        self.slice = Some(self.encode_slice());
        let mut cant = String::new();
        let mut drawn = None;
        for _ in 0..8 {
            // Each as fine as fits, whatever was drawn before it
            self.finest = true;
            let rendered = self.vello_render(ox + x, oy + y, phase, w, h, px, reach, None, false);
            self.finest = false;
            let (out, counts) = match rendered {
                Ok((out, counts, ..)) => (out, counts),
                Err(why) if why == UNFINISHED => {
                    self.slice = None;
                    return Some(Some(Duration::ZERO));
                }
                Err(why) if past_atlas(&why) && w.max(h) > FINEST_PART => {
                    self.slice = None;
                    let chunked = self.chunked.as_mut()?;
                    chunked.parts.splice(chunked.next..=chunked.next, quarters((x, y, w, h)));
                    return Some(Some(Duration::ZERO));
                }
                Err(why) => {
                    self.slice = None;
                    trace(|| format!("  chunked vello px={px:.3} can't: {why}"));
                    if let Some(chunked) = self.chunked.take() {
                        self.retire(chunked.tex);
                    }
                    self.chunks_cannot((at, phase, self.edits), &why);
                    return None;
                }
            };
            let vello = self.vello.as_mut()?;
            match vello.check(usize::MAX) {
                Ok(None) => {
                    vello::took_part(first);
                    drawn = Some((out, counts));
                    break;
                }
                Ok(Some(why)) if !why.starts_with("too big") => trace(|| format!("  vello ran out of room, drawing again: {why}")),
                Ok(Some(why)) => {
                    cant = why.to_string();
                    break;
                }
                Err(why) => {
                    cant = why;
                    break;
                }
            }
        }
        self.slice = None;
        let Some((out, counts)) = drawn else {
            if let Some(chunked) = self.chunked.take() {
                self.retire(chunked.tex);
            }
            self.chunks_cannot((at, phase, self.edits), &cant);
            return None;
        };
        let target = self.chunked.as_ref()?.tex.clone();
        let image = gpu::images::borrow_texture_from(&mut self.gpu.context, &out.backend(), SurfaceOrigin::TopLeft, ColorType::RGBA8888, AlphaType::Premul, None)?;
        let mut surface = self.target(&target)?;
        let mut paint = Paint::default();
        paint.set_blend_mode(skia_safe::BlendMode::Src);
        let from = Rect::from_wh(w as f32, h as f32);
        surface.canvas().draw_image_rect(&image, Some((&from, skia_safe::canvas::SrcRectConstraint::Fast)), Rect::from_xywh(x as f32, y as f32, w as f32, h as f32), &paint);
        drop(surface);
        drop(image);
        self.finish(&target.backend(), false)?;
        let chunked = self.chunked.as_mut()?;
        chunked.counts += counts;
        chunked.next += 1;
        #[cfg(test)]
        PARTS_DRAWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        trace(|| format!("  chunked vello px={px:.3} part {} of {} at {x},{y} {w}x{h} {:.1}ms", chunked.next, chunked.parts.len(), started.elapsed().as_secs_f64() * 1000.0));
        if chunked.next == chunked.parts.len() {
            let mut chunked = self.chunked.take()?;
            let mut soft = chunked.soft.clone();
            if !soft.is_empty() {
                let view = (ox, oy, phase, px);
                let mut shown = Vec::new();
                // Else none came to it since this started
                if self.whole.as_ref().is_some_and(|whole| whole.at == at && whole.came > chunked.came) {
                    match self.copy_photos(&chunked.tex, view, &soft) {
                        Some(left) => soft = left,
                        None => shown.clone_from(&soft),
                    }
                }
                shown.extend(self.tiles_with(&chunked.soft, view, (width, height), chunked.came));
                if !shown.is_empty() && chunked.again < CHUNKED_AGAIN {
                    chunked.again += 1;
                    chunked.came = self.arrivals;
                    chunked.parts.extend(Self::patch_cells(&shown, view, width, height).iter().map(|rect| (rect.left, rect.top, rect.width(), rect.height())));
                    // Those not shown yet come once it is
                    chunked.soft = soft;
                    trace(|| format!("  chunked vello draws {} parts again for photos that came", chunked.parts.len() - chunked.next));
                    self.chunked = Some(chunked);
                    self.dirty = true;
                    return Some(Some(Duration::ZERO));
                }
            }
            let fence = self.gpu.signal();
            let layer = Layer { tex: chunked.tex, x: ox, y: oy, phase, px, counts: chunked.counts, kind: LayerKind::Whole, drawn: 0, dirt: Vec::new(), edits: None, photos: None };
            trace(|| format!("  whole vello chunked px={px:.3} {width}x{height} in {} parts {:.1}ms", chunked.parts.len(), chunked.started.elapsed().as_secs_f64() * 1000.0));
            vello::took_whole(true);
            self.hand_whole(layer, fence, at, false, true, chunked.seq);
            if let Some(whole) = self.whole.as_mut() {
                whole.blurry = chunked.blurry;
                whole.soft = soft;
            }
            self.drew = true;
        }
        self.dirty = true;
        Some(Some(Duration::ZERO))
    }

    /// Where tiles of `view` over `areas`, in units, have photos that came
    /// after `came`, those the GPU still draws too, as they show once they are
    fn tiles_with(&self, areas: &[Rect], (x, y, phase, px): (i32, i32, (f32, f32), f32), (width, height): (i32, i32), came: u64) -> Vec<Rect> {
        let view = skia_safe::IRect::from_wh(width, height);
        let drawn = self.drawn_tiles.iter().flat_map(|drawn| &drawn.tiles).map(|tile| (tile.key, tile.came));
        let newer = self.tiles.iter().map(|(key, tile)| (*key, tile.came)).chain(drawn).filter(|(key, as_of)| key.px() == px && *as_of > came).map(|(key, _)| key.area());
        newer
            .flat_map(|tile| {
                areas.iter().filter_map(move |area| {
                    let mut both = tile;
                    both.intersect(area).then_some(both)
                })
            })
            .filter(|area| skia_safe::IRect::intersects(&view, &reach_of(area, (x, y), phase, px)))
            .collect()
    }

    /// Photos that came in `areas`, in units, copied from the whole view shown
    /// into `tex`, another of the same view drawn without them. Where there
    /// are more to draw there still, or None where what's shown isn't that
    /// view drawn as exactly
    fn copy_photos(&mut self, tex: &Arc<Tex>, view: (i32, i32, (f32, f32), f32), areas: &[Rect]) -> Option<Vec<Rect>> {
        let (x, y, phase, px) = view;
        let (width, height) = (tex.width, tex.height);
        let whole = self.whole.as_ref().filter(|whole| {
            let layer = &whole.layer;
            whole.at == (x, y, px.to_bits()) && layer.phase == phase && (layer.tex.width, layer.tex.height) == (width, height) && whole.vello && !whole.rough && whole.is_right()
        })?;
        let rects = Self::patch_rects(areas, view, width, height);
        let left = whole.soft.iter().filter(|area| rects.iter().any(|rect| skia_safe::IRect::intersects(rect, &reach_of(area, (x, y), phase, px)))).copied().collect();
        let shown = whole.layer.tex.clone();
        let image = gpu::images::borrow_texture_from(&mut self.gpu.context, &shown.backend(), SurfaceOrigin::TopLeft, ColorType::RGBA8888, AlphaType::Premul, None)?;
        let mut surface = self.target(tex)?;
        let mut paint = Paint::default();
        paint.set_blend_mode(skia_safe::BlendMode::Src);
        for rect in &rects {
            let part = Rect::from(*rect);
            surface.canvas().draw_image_rect(&image, Some((&part, skia_safe::canvas::SrcRectConstraint::Fast)), part, &paint);
        }
        drop(surface);
        drop(image);
        self.finish(&tex.backend(), false)?;
        trace(|| format!("  photos that came copied from the view shown, {} parts", rects.len()));
        Some(left)
    }

    /// What Vello drew into `out`, premultiplied, copied into a texture
    /// of the kind the present thread shows
    fn vello_copy(&mut self, out: &Arc<Tex>, w: i32, h: i32) -> Result<Arc<Tex>, String> {
        let _span = super::span::span("vello copy");
        let tex = self.tex(w, h).ok_or("texture")?;
        let backend = tex.backend();
        let mut surface = self.target(&tex).ok_or("surface")?;
        let drawn = gpu::images::borrow_texture_from(&mut self.gpu.context, &out.backend(), SurfaceOrigin::TopLeft, ColorType::RGBA8888, AlphaType::Premul, None).ok_or("Vello's texture")?;
        let mut paint = Paint::default();
        paint.set_blend_mode(skia_safe::BlendMode::Src);
        let all = Rect::from_wh(w as f32, h as f32);
        surface.canvas().draw_image_rect(&drawn, Some((&all, skia_safe::canvas::SrcRectConstraint::Fast)), all, &paint);
        let image = self.finish(&backend, false);
        drop(surface);
        drop(drawn);
        if image.is_none() {
            return Err("submit".into());
        }
        Ok(tex)
    }

    /// What `fill` does with Vello: the view's tiles at the level it's
    /// drawn at, then those of the level the zoom's headed to, then the
    /// furthest level, which stands in wherever the others don't reach
    fn fill_vello(&mut self, px: f32, (ox, oy, width, height): (i32, i32, i32, i32), furthest: Option<u32>, pyramid: &[TileKey], zooming: bool) -> Option<Duration> {
        let _span = super::span::span("fill vello");
        let frame = self.frame;
        let area = Rect::from_xywh(ox as f32 / px, oy as f32 / px, width as f32 / px, height as f32 / px);
        let over = |level: f32, area: Rect| {
            let (left, top) = ((area.left * level).floor() as i32, (area.top * level).floor() as i32);
            let (right, bottom) = ((area.right * level).ceil() as i32, (area.bottom * level).ceil() as i32);
            Self::tiles_over(left, top, (right.saturating_sub(left) - 1).max(0), (bottom.saturating_sub(top) - 1).max(0), level.to_bits(), 0)
        };
        // Zooming out, the level nearest, as the one at or past it would be
        // up to four times the view's tiles, drawn to be shown at a quarter
        // of their size, and the zoom's left it by the time they're drawn
        let out = self.widening > 0.0;
        let level_for = |px: f32| if out { level_near(px) } else { level_up(px) };
        let level = if zooming { level_for(px) } else { px };
        let here = over(level, area);
        self.level = level.to_bits();
        // Where the zoom will be in a moment, at the level it'll be drawn at
        // Not once the view's stopped, as Figma's frames come every few
        // milliseconds while it zooms, and what's ahead of a zoom that's
        // ended holds up the view drawn exactly where it stopped
        let ahead = if zooming && self.moved.elapsed() < ZOOM_AHEAD {
            let lag = 0.25;
            let grow = 2f64.powf((self.widening * lag).clamp(-2.0, 2.0)) as f32;
            let next = level_for(px / grow);
            let center = area.center();
            let (w, h) = (area.width() * grow, area.height() * grow);
            let (x, y) = (center.x + (self.velocity.0 * lag) as f32, center.y + (self.velocity.1 * lag) as f32);
            // Past the furthest level, which is always there, a zoom out
            // shows nothing more
            let past = furthest.is_some_and(|furthest| next < f32::from_bits(furthest));
            if next != level && !past { over(next, Rect::from_xywh(x - w / 2.0, y - h / 2.0, w, h)) } else { Vec::new() }
        } else if !zooming && self.moved.elapsed() < Duration::from_millis(150) {
            // Where a pan's headed
            let lag = 0.25;
            let (dx, dy) = ((self.velocity.0 * lag) as f32, (self.velocity.1 * lag) as f32);
            over(level, Rect::from_xywh(area.left + dx, area.top + dy, area.width(), area.height())).into_iter().filter(|key| !here.contains(key)).collect()
        } else {
            Vec::new()
        };
        let far: Vec<TileKey> = pyramid.iter().copied().filter(|key| Some(key.px) == furthest).collect();
        // Once it's still, the levels between the view and the furthest,
        // each a power of two further out, over what the view shows zoomed
        // out to it, but what the one before covers. Zooming out then finds
        // a level at most an octave off wherever it goes, not the furthest,
        // many further. They take the room tiles around the view and of
        // places left took, the nearest first, as many as `RESTING_TILES` has
        self.levels_begun |= self.image_came_at.elapsed() >= IMAGES_QUIET;
        let coming = !zooming && !self.levels_begun;
        let mut left_out = false;
        if !zooming {
            let mut found = Vec::new();
            let mut further = 0;
            let content = self.content;
            let mut inner = area;
            let mut next = level_below(px);
            // Those with nothing in them take none
            let drawn = |keys: &[TileKey]| keys.iter().filter(|key| !self.is_blank(key)).count();
            let room = RESTING_TILES.saturating_sub(drawn(&here) + drawn(&far));
            // First the level a zoom in draws first, over as much of the view
            // around its centre as half the room holds, nearest the centre
            // first, so it starts sharp rather than from what's at rest
            // scaled up, drawn while the zoom's past it
            let up = level_up(px);
            if up > px * 1.001 {
                let center = area.center();
                let mut part = 1.0;
                let mut tiles = over(up, area);
                while drawn(&tiles) > room / 2 && part > 0.25 {
                    part *= 0.85;
                    let (w, h) = (area.width() * part, area.height() * part);
                    tiles = over(up, Rect::from_xywh(center.x - w / 2.0, center.y - h / 2.0, w, h));
                }
                if drawn(&tiles) <= room / 2 {
                    let off = |key: &TileKey| {
                        let at = key.area();
                        (at.center_x() - center.x).hypot(at.center_y() - center.y)
                    };
                    tiles.sort_by(|a, b| off(a).total_cmp(&off(b)));
                    found.extend(tiles);
                }
            }
            while furthest.is_none_or(|furthest| next > f32::from_bits(furthest)) {
                if coming && further == LEVELS_COMING {
                    left_out = true;
                    break;
                }
                further += 1;
                let (w, h) = (area.width() * px / next, area.height() * px / next);
                let center = area.center();
                let outer = Rect::from_xywh(center.x - w / 2.0, center.y - h / 2.0, w, h);
                let mut reach = outer;
                if !content.is_some_and(|content| reach.intersect(content)) {
                    break;
                }
                let inside = |tile: Rect| tile.left >= inner.left && tile.top >= inner.top && tile.right <= inner.right && tile.bottom <= inner.bottom;
                let tiles: Vec<TileKey> = over(next, reach).into_iter().filter(|key| !inside(key.area())).collect();
                if drawn(&found) + drawn(&tiles) > room {
                    break;
                }
                found.extend(tiles);
                inner = outer;
                next /= 2.0;
            }
            self.between = found;
        }
        let levels = self.between.clone();
        // Levels between go before what it's passed while it moves, as it's
        // soon back over that
        let resting = if zooming || self.moved.elapsed() < PAN_STILL { &[][..] } else { &levels[..] };
        for key in here.iter().chain(&ahead).chain(&far).chain(resting) {
            if let Some(tile) = self.tiles.get_mut(key) {
                tile.used = frame;
            }
        }
        // Once it's still, only exact tiles will do, as one drawn while it
        // zoomed can be of the same level, with images as sharp as there are
        let ready = |tiles: &IdMap<TileKey, Tile>, key: &TileKey| tiles.get(key).is_some_and(|tile| !tile.stale && (zooming || ((tile.exact || Some(key.px) == furthest) && !tile.draft)));
        // Where there's no tile at all first, nearest the middle first, then
        // those out of date or drawn roughly, which frames show meanwhile, so
        // the edge a pan uncovers isn't left blank behind them
        let (mut missing, mut stale): (Vec<TileKey>, Vec<TileKey>) = here.iter().copied().filter(|key| !ready(&self.tiles, key)).partition(|key| !self.tiles.contains_key(key));
        // What changed goes before images that came, as with them coming one
        // after another, the tile nearest the middle was drawn again for
        // each, and an edit wasn't shown till they'd all come. The rest stay
        // in order, as what's drawn from another corner is rounded otherwise
        stale.sort_by_key(|key| self.tiles.get(key).is_some_and(|tile| tile.exact && !tile.stale));
        missing.extend(stale);
        // Drawn from the fraction of a pixel the view is at, it's sharper
        // than tiles moved there
        let between = self.phase != (0.0, 0.0) && self.whole.as_ref().is_some_and(|whole| whole.at == (ox, oy, px.to_bits()) && whole.layer.phase == self.phase);
        if missing.is_empty() {
            // All of the view's there, so what stood in for it goes
            if let Some(whole) = self.whole.take_if(|_| !between) {
                self.retire_whole(whole);
                self.dirty = true;
            }
            if self.last_whole.is_some() {
                self.drop_last_whole();
                self.dirty = true;
            }
        }
        // What the view needs, and what's drawn ahead of where the zoom's
        // headed and for levels between, which goes first when there's no
        // room, after what's not needed
        let keep: Vec<TileKey> = here.iter().chain(&far).copied().collect();
        let spare: Vec<TileKey> = ahead.iter().chain(resting).copied().collect();
        // The biggest screens take most of `VELLO_TILES` for the view alone
        let (most, passed) = if zooming { (ZOOMED_TILES, PANNED_TILES / 2) } else { (VELLO_TILES, PANNED_TILES) };
        self.most_tiles = most.max(keep.iter().filter(|key| !self.is_blank(key)).count() + passed);
        missing.retain(|key| !self.put_blank(*key));
        // Tiles frames show stay till what's drawn for the view covers them,
        // so what's ahead waits while there's no room, rather than drawn to
        // go again. What's only left from where the view was makes room. Not
        // asked where the view's own are missing, which are drawn first
        let full = missing.is_empty() && self.drawn_count() >= self.most_tiles && {
            let shown = self.shown_tiles();
            self.tiles.keys().filter(|key| !self.is_blank(key)).filter(|key| Some(key.px) == furthest || keep.contains(key) || spare.contains(key) || shown.contains(key)).count() >= self.most_tiles
        };
        let unseen_wait = self.unseen.map_or(Duration::ZERO, |(first, last)| UNSEEN_QUIET.saturating_sub(last.elapsed()).min(UNSEEN_MOST.saturating_sub(first.elapsed())));
        let unseen = |tiles: &IdMap<TileKey, Tile>, key: &TileKey| !unseen_wait.is_zero() && tiles.get(key).is_some_and(|tile| tile.stale);
        let photos_wait = LEVELS_QUIET.saturating_sub(self.image_came_at.elapsed()).min(LEVELS_EVERY.saturating_sub(self.levels_redrawn.elapsed()));
        let photos = |tiles: &IdMap<TileKey, Tile>, key: &TileKey| !photos_wait.is_zero() && tiles.get(key).is_some_and(|tile| tile.draft && !tile.stale);
        let ahead_missing: Vec<TileKey> = if full { Vec::new() } else { ahead.iter().copied().filter(|key| !ready(&self.tiles, key)).collect() };
        let mut between_missing: Vec<TileKey> = if full || zooming || self.moved.elapsed() < PAN_STILL { Vec::new() } else { levels.iter().copied().filter(|key| !ready(&self.tiles, key) && !unseen(&self.tiles, key) && !photos(&self.tiles, key)).collect() };
        let between_waits = !full && !zooming && levels.iter().any(|key| !ready(&self.tiles, key) && !unseen(&self.tiles, key) && !photos(&self.tiles, key));
        let images_quiet = self.image_came_at.elapsed() >= IMAGES_QUIET || self.far_redrawn.elapsed() >= FAR_EVERY;
        // The furthest level changes as the zoom goes out, past which the
        // one there is stands in till it's still
        let mut far_missing: Vec<TileKey> = match zooming && self.tiles.keys().any(|key| key.px <= far.first().map_or(0, |key| key.px)) {
            true => Vec::new(),
            // One there that's out of date waits till images stop coming
            // in, as a file opens, and the view's still, as each takes long
            // and stands in only while the zoom goes out
            false => far.iter().copied().filter(|key| !ready(&self.tiles, key) && !unseen(&self.tiles, key) && (!self.tiles.contains_key(key) || (images_quiet && self.moved.elapsed() >= VELLO_STILL))).collect(),
        };
        // The furthest drawn while the zoom changed is drawn again exactly
        // once it's been still a while, as is one out of date, as units of
        // other levels standing in for its own can look wrong
        let mut far_rough: Vec<TileKey> = match zooming || !images_quiet || self.moved.elapsed() < VELLO_STILL {
            true => Vec::new(),
            false => far.iter().copied().filter(|key| self.tiles.get(key).is_some_and(|tile| !tile.exact) && !unseen(&self.tiles, key)).collect(),
        };
        // All asking for their photos at once, those took many times what
        // there's room for, and pushed each other's out. Past half of it each
        // is drawn with all of its own before the next, for those to go first
        let still = !full && !zooming && self.moved.elapsed() >= PAN_STILL;
        self.finer_since();
        let left = still && levels.iter().chain(&far).any(|key| !ready(&self.tiles, key) || self.finishing == Some(*key) || self.can_finer(key));
        self.crowded = left && (self.crowded || self.images.bytes() + self.asked.keys().filter_map(|key| self.coming(key)).sum::<usize>() > self.images_budget() / 2);
        let mut levels_wait = false;
        if self.crowded {
            let waits = |key: &TileKey| self.waits_for_photos(key);
            let of_far = |key: &TileKey| far.contains(key) && self.tiles.contains_key(key);
            between_missing = levels.iter().copied().filter(|key| !ready(&self.tiles, key) && !unseen(&self.tiles, key)).collect();
            let finishing = self.finishing.filter(|key| (levels.contains(key) || of_far(key)) && (!ready(&self.tiles, key) || waits(key) || self.can_finer(key)));
            // The nearest of its level to the last, as photos over the edge
            // of both are still there then, not had again
            let nearest = |keys: &mut dyn Iterator<Item = &TileKey>| {
                let first = *keys.next()?;
                let from = self.finished.unwrap_or(first).area().center();
                let off = |key: &TileKey| (key.area().center_x() - from.x).hypot(key.area().center_y() - from.y);
                std::iter::once(first).chain(keys.copied().filter(|key| key.px == first.px)).min_by(|a, b| off(a).total_cmp(&off(b)))
            };
            let finishing = finishing.or_else(|| nearest(&mut between_missing.iter().chain(far_missing.iter().filter(|key| of_far(key))).chain(&far_rough)));
            let finishing = finishing.or_else(|| nearest(&mut levels.iter().chain(&far).filter(|key| self.can_finer(key))));
            let turn = |key: &TileKey| finishing == Some(*key) && !waits(key);
            let had = between_missing.len() + far_missing.len() + far_rough.len();
            between_missing.retain(turn);
            far_missing.retain(|key| !of_far(key) || turn(key));
            far_rough.retain(turn);
            levels_wait = finishing.is_some() || between_missing.len() + far_missing.len() + far_rough.len() < had;
            self.finishing = finishing;
            self.finished = finishing.or(self.finished);
        } else {
            (self.finishing, self.finished) = (None, None);
        }
        // While the view moves, tiles it doesn't show yet take the GPU at
        // most half the time, as the browser drawing Figma's frames shares
        // it, and Figma sends none while it waits
        let moving = self.moved.elapsed() < VELLO_STILL;
        // While the zoom changes, what it shows first, then the level it's
        // headed to. The furthest is drawn exactly at once when it's still,
        // as standing in saves it little there, where the GPU's time is
        // most of it
        let todo = match zooming {
            true => [(missing, false, false), (ahead_missing, false, true), (far_missing, false, true), (Vec::new(), false, true), (Vec::new(), false, true)],
            false => [(missing, true, false), (ahead_missing, true, true), (far_missing, !moving, true), (between_missing, true, true), (far_rough, true, true)],
        };
        for (index, (mut keys, exact, later)) in todo.into_iter().enumerate() {
            if index > 0 {
                keys.retain(|key| !self.put_blank(*key));
            }
            if keys.is_empty() {
                continue;
            }
            // The GPU draws one lot while the next is encoded, and more wait
            // for it, though this thread doesn't
            if self.drawn_tiles.len() > 1 || !self.drawn_tiles.is_empty() && keys.iter().all(|key| self.is_drawing(key)) {
                return Some(UNCHECKED_LOOK);
            }
            let wait = self.ahead_from.saturating_duration_since(Instant::now());
            if later && moving && !wait.is_zero() {
                return Some(wait);
            }
            if keys.iter().any(|key| Some(key.px) == furthest && self.tiles.contains_key(key)) {
                self.far_redrawn = Instant::now();
            }
            if keys.iter().any(|key| levels.contains(key) && self.tiles.contains_key(key)) {
                self.levels_redrawn = Instant::now();
            }
            let started = Instant::now();
            self.vello_or_skia(&keys, exact);
            self.evict_vello(&keep, &spare, furthest);
            if later && moving && !self.cut {
                self.ahead_from = self.ahead_from.max(Instant::now() + started.elapsed());
                return Some(started.elapsed());
            }
            self.dirty = true;
            return Some(Duration::ZERO);
        }
        self.evict_vello(&keep, &spare, furthest);
        if zooming {
            return Some(SETTLE.saturating_sub(self.zoom.1.elapsed()));
        }
        if levels_wait {
            // With its photos still here, before the next tile's
            let finishing = self.finishing.filter(|key| ready(&self.tiles, key) && !self.waits_for_photos(key));
            return self.finer_again(here.iter().chain(&finishing)).or(Some(LEVELS_QUIET));
        }
        if between_waits {
            return Some(PAN_STILL.saturating_sub(self.moved.elapsed()).max(Duration::from_millis(1)));
        }
        if !full && levels.iter().any(|key| photos(&self.tiles, key)) {
            return Some(photos_wait);
        }
        if let Some(next) = self.fill_again(here.iter().chain(&far).chain(&levels)) {
            return Some(next);
        }
        if let Some(next) = self.finer_again(here.iter().chain(&far).chain(&levels)) {
            return Some(next);
        }
        if left_out {
            return Some(IMAGES_QUIET.saturating_sub(self.image_came_at.elapsed()).max(Duration::from_millis(1)));
        }
        if far.iter().chain(&levels).any(|key| unseen(&self.tiles, key)) {
            self.only_unseen = true;
            return Some(unseen_wait);
        }
        self.unseen = None;
        // Back once images stop coming in, for those waiting on that
        let rough = far.iter().any(|key| self.tiles.get(key).is_some_and(|tile| !tile.exact));
        if far.iter().any(|key| !ready(&self.tiles, key)) || rough {
            let quiet = IMAGES_QUIET.saturating_sub(self.image_came_at.elapsed()).min(FAR_EVERY.saturating_sub(self.far_redrawn.elapsed()));
            return Some(quiet.max(VELLO_STILL.saturating_sub(self.moved.elapsed())).max(Duration::from_millis(1)));
        }
        self.view.as_ref()?;
        self.opening = None;
        self.finer_later(here.iter())
    }

    /// Has Vello draw the first of `keys` Skia drew though Vello may be able
    /// to, once the view's been still a while, as it may fail again, or stop.
    /// Returns when to go on, if any's left
    fn fill_again<'a>(&mut self, keys: impl Iterator<Item = &'a TileKey>) -> Option<Duration> {
        let now = Instant::now();
        let mut first: Option<(Instant, TileKey)> = None;
        for &key in keys.filter(|key| self.tiles.get(key).is_some_and(|tile| !tile.vello)) {
            let at = match self.vello_cant.get(&key) {
                Some(Cant { again: None, .. }) => continue,
                Some(Cant { again: Some(at), .. }) => *at,
                None => now,
            };
            if first.is_none_or(|(first, _)| at < first) {
                first = Some((at, key));
            }
        }
        let (at, key) = first?;
        let wait = at.saturating_duration_since(now).max(VELLO_STILL.saturating_sub(self.moved.elapsed().min(self.since_edit())));
        if !wait.is_zero() {
            return Some(wait);
        }
        if !self.drawn_tiles.is_empty() {
            return Some(UNCHECKED_LOOK);
        }
        if let Some(cant) = self.vello_cant.get_mut(&key) {
            cant.trying = true;
        }
        self.vello_or_skia(&[key], true);
        self.dirty = true;
        Some(Duration::ZERO)
    }

    /// `finer`, begun anew where the view moved or there was an edit
    fn finer_since(&mut self) -> &mut Finer {
        let since = Some((self.moved, self.edited));
        if self.finer.since != since {
            self.finer = Finer { since, ..Default::default() };
        }
        &mut self.finer
    }

    /// Whether parts of `tile` are to be drawn as fine as fits
    fn is_finer_due(&self, key: &TileKey, tile: &Tile) -> bool {
        tile.vello && tile.coarse.finer_left() && (tile.coarse.finer.is_some() || self.finer.begun.get(key).is_none_or(|(times, last)| *times < FINER_TIMES || last.elapsed() >= FINER_AGAIN))
    }

    /// Whether a part of tile `key` is to be next
    fn can_finer(&self, key: &TileKey) -> bool {
        self.tiles.get(key).is_some_and(|tile| !tile.stale && !tile.draft && tile.exact && self.is_finer_due(key, tile))
    }

    /// Has a part of the first of `keys` drawn again that images came out
    /// coarser in than they're wanted, as fine as they are, split up where
    /// they don't fit. Returns when to go on, if there's any. Each part's drawn
    /// once, so where they don't fit even so they're left coarser
    fn finer_again<'a>(&mut self, mut keys: impl Iterator<Item = &'a TileKey>) -> Option<Duration> {
        self.finer_since();
        let key = *keys.find(|key| self.can_finer(key))?;
        let wait = PAN_STILL.saturating_sub(self.moved.elapsed().min(self.since_edit())).max(LEVELS_QUIET.saturating_sub(self.image_came_at.elapsed()));
        if !wait.is_zero() {
            return Some(wait);
        }
        if !self.drawn_tiles.is_empty() {
            return Some(UNCHECKED_LOOK);
        }
        let mut coarse = self.tiles.get(&key)?.coarse.clone();
        if coarse.finer.is_none() {
            let (times, last) = self.finer.begun.entry(key).or_insert((0, Instant::now()));
            (*times, *last) = (*times + 1, Instant::now());
            #[cfg(test)]
            FINER_BEGUN.fetch_max(*times, std::sync::atomic::Ordering::Relaxed);
        }
        let (mut parts, still) = *coarse.finer.take().unwrap_or_else(|| Box::new((vec![skia_safe::IRect::from_wh(TILE, TILE)], Coarse::default())));
        let part = parts.pop()?;
        let px = key.px();
        let corner = (key.x * TILE, key.y * TILE);
        let shows = |part: &skia_safe::IRect| {
            let area = Rect::from_xywh((corner.0 + part.left) as f32 / px, (corner.1 + part.top) as f32 / px, part.width() as f32 / px, part.height() as f32 / px);
            coarse.at.iter().any(|at| Rect::intersects2(at, &area))
        };
        self.finest = true;
        let drawn = self.draw_part(key, part, Some((&coarse, parts.clone(), still.clone())));
        self.finest = false;
        if let Err(why) = &drawn {
            if past_atlas(why) && part.width() > FINEST_PART {
                let of = quarters((part.left, part.top, part.width(), part.height())).map(|(x, y, w, h)| skia_safe::IRect::from_xywh(x, y, w, h));
                parts.extend(of.into_iter().rev().filter(shows));
            } else {
                trace(|| format!("  finer part of tile {},{} px={px:.4} can't: {why}", key.x, key.y));
            }
        }
        // Not tried again should it turn out Vello couldn't draw it
        self.tiles.get_mut(&key)?.coarse.finer = Some(Box::new((parts, still)));
        self.dirty = true;
        Some(Duration::ZERO)
    }

    /// How long till a part of any of `keys` can be drawn as fine as fits, if
    /// any's left coarser till then
    fn finer_later<'a>(&self, keys: impl Iterator<Item = &'a TileKey>) -> Option<Duration> {
        let left = keys.filter(|key| self.tiles.get(key).is_some_and(|tile| tile.vello && !tile.stale && !tile.draft && tile.exact && tile.coarse.finer_left()));
        left.filter_map(|key| self.finer.begun.get(key)).map(|(_, last)| FINER_AGAIN.saturating_sub(last.elapsed()).max(Duration::from_millis(1))).min()
    }

    /// The units over `area`, in the order they're drawn, each with which it
    /// is of them all
    fn units_over(&self, area: Rect) -> impl Iterator<Item = (usize, &Unit)> {
        let look = move |index: usize| {
            #[cfg(test)]
            UNITS_LOOKED_AT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let unit = &self.units[index];
            Rect::intersects2(&unit.bounds, &area).then_some((index, unit))
        };
        self.runs.over(area).filter_map(look)
    }

    /// Whether there's a tile at `key` with nothing in it
    fn is_blank(&self, key: &TileKey) -> bool {
        self.tiles.get(key).zip(self.blank.as_ref()).is_some_and(|(tile, (blank, _))| Arc::ptr_eq(&tile.tex, blank))
    }

    /// Whether Vello's drawn the tile at `key`, not yet checked
    fn is_drawing(&self, key: &TileKey) -> bool {
        self.drawn_tiles.iter().flat_map(|drawn| &drawn.tiles).any(|tile| tile.key == *key)
    }

    /// Tiles with a texture of their own
    fn drawn_count(&self) -> usize {
        self.tiles.keys().filter(|key| !self.is_blank(key)).count()
    }

    /// Puts the tile at `key` where nothing's drawn in it, as `vello_render_at`
    /// would find, all of which share a texture. Around a page there are more
    /// of them than of any other, and each took the GPU as long as one that
    /// draws a little, and a texture of its own
    fn put_blank(&mut self, key: TileKey) -> bool {
        let (area, px) = (key.area(), key.px());
        if self.is_drawing(&key) || self.units_over(area).any(|(_, unit)| unit.bounds.width().max(unit.bounds.height()) * px >= 0.5) {
            return false;
        }
        if self.blank.is_none() {
            let Some(tex) = self.tex(TILE, TILE) else { return false };
            let Some(mut surface) = self.target(&tex) else { return false };
            surface.canvas().clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
            drop(surface);
            let Some(image) = self.finish(&tex.backend(), false) else { return false };
            self.blank = Some((tex, image));
        }
        // Wrapped once, as Skia keeps track of a texture's state by the wrap
        let Some((tex, image)) = self.blank.clone() else { return false };
        self.put_tile(key, Tile { image, tex, phase: (0.0, 0.0), used: self.frame, counts: Counts::default(), stale: false, dirt: Vec::new(), seen: false, exact: true, draft: false, photos: false, soft: Vec::new(), lacks: Default::default(), lacked: false, resized: Vec::new(), coarse: Coarse::default(), #[cfg(test)] drew: Vec::new(), vello: true, drawn: 0, came: self.arrivals });
        self.drew = true;
        self.dirty = true;
        true
    }

    /// Draws the first of `keys` and those near it with Vello, or Skia where
    /// Vello can't
    fn vello_or_skia(&mut self, keys: &[TileKey], exact: bool) {
        let _span = super::span::span("vello or skia");
        // Those drawn and not yet checked are put once checked
        let keys: Vec<TileKey> = keys.iter().copied().filter(|key| !self.is_drawing(key)).collect();
        if keys.is_empty() {
            self.settle_tiles();
            return;
        }
        let vello: Vec<TileKey> = keys.iter().copied().filter(|key| self.vello_cant.get(key).is_none_or(|cant| cant.trying)).collect();
        if !vello.is_empty() {
            self.slice = Some(self.encode_slice());
            let drawn = self.vello_tiles(&vello, exact);
            self.slice = None;
            if let Err((key, why)) = drawn {
                if why == UNFINISHED {
                    trace(|| format!("  vello tile {},{} px={:.4} encoded in part", key.x, key.y, key.px()));
                    return;
                }
                self.vello_cannot(key, &why);
            }
            return;
        }
        self.settle_tiles();
        let key = keys[0];
        trace(|| format!("  Skia drew tile {},{} px={:.4}: {}", key.x, key.y, key.px(), self.vello_cant.get(&key).map_or("not said", |cant| &cant.why)));
        if let Some(tile) = self.draw_tile(key, (0.0, 0.0), exact, false) {
            self.put_tile(key, tile);
            self.drew = true;
        }
    }

    /// Draws the tiles of `keys` in the block of `VELLO_BLOCK` tiles a side
    /// the first is in with Vello, at once, all of a level
    fn vello_tiles(&mut self, keys: &[TileKey], mut exact: bool) -> Result<(), (TileKey, String)> {
        let _span = super::span::span("vello tiles");
        let first = keys[0];
        let _purpose = super::gpu_census::purpose("drawing tiles");
        #[cfg(test)]
        if let (why, left @ 1..) = &mut *FAIL_VELLO.lock().unwrap() {
            *left -= 1;
            return Err((first, why.to_string()));
        }
        #[cfg(test)]
        if LOSE_VELLO.swap(false, std::sync::atomic::Ordering::SeqCst) {
            self.vello.iter().for_each(|vello| vello.lose());
        }
        if exact {
            if let Some(patched) = self.patch_tile(first) {
                return patched;
            }
        }
        let started = Instant::now();
        let batch_span = super::span::span("batch");
        let mine: Vec<TileKey> = self.batch(first, keys);
        drop(batch_span);
        #[cfg(test)]
        if let Some(levels) = LEVELS_DRAWN.lock().unwrap().as_mut() {
            levels.push((started, first.px()));
        }
        let (x0, y0) = (mine.iter().map(|key| key.x).min().unwrap_or(first.x), mine.iter().map(|key| key.y).min().unwrap_or(first.y));
        let (x1, y1) = (mine.iter().map(|key| key.x).max().unwrap_or(first.x), mine.iter().map(|key| key.y).max().unwrap_or(first.y));
        let (left, top, w, h) = (x0 * TILE, y0 * TILE, (x1 - x0 + 1) * TILE, (y1 - y0 + 1) * TILE);
        let px = first.px();
        let reach = Rect::from_xywh(left as f32 / px, top as f32 / px, w as f32 / px, h as f32 / px);
        self.settle_unchecked();
        let fail = |why: String| (first, why);
        // Tiles to scale while the zoom changes have units encoded for
        // other levels stand in, drawn at this one's scale, as one unit can
        // take tens of milliseconds to encode, which the next level doesn't
        // wait for. Tiles once it's still are exact
        let budget = (!exact).then_some(Duration::ZERO);
        // Of those there but for parts, only the parts, over what there is.
        // Together with all the others, as what's drawn from another corner
        // is rounded otherwise
        let now = self.coarser_for(self.like(px, w, h));
        let had: Vec<Option<(Image, Coarse)>> = mine.iter().map(|key| self.tiles.get(key).filter(|_| exact && self.parts_of(key, now).is_some()).map(|tile| (tile.image.clone(), tile.coarse.clone()))).collect();
        let mut parts: Vec<skia_safe::IRect> = Vec::new();
        for (key, had) in mine.iter().zip(&had) {
            let at = (key.x * TILE - left, key.y * TILE - top);
            match had.as_ref().and_then(|_| self.parts_of(key, now)) {
                Some(of) => parts.extend(of.into_iter().map(|part| part.with_offset(at))),
                None => parts.push(skia_safe::IRect::from_xywh(at.0, at.1, TILE, TILE)),
            }
        }
        fewer(&mut parts, PARTS);
        #[cfg(test)]
        for key in mine.iter().filter(|key| self.tiles.contains_key(key)) {
            let all = skia_safe::IRect::from_xywh(key.x * TILE - left, key.y * TILE - top, TILE, TILE);
            let pixels: i32 = parts.iter().filter_map(|part| skia_safe::IRect::intersect(part, &all)).map(|part| part.width() * part.height()).sum();
            DRAWN_AGAIN[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            DRAWN_AGAIN[1].fetch_add(pixels as usize, std::sync::atomic::Ordering::Relaxed);
        }
        let patched = had.iter().any(Option::is_some);
        if patched {
            let near = |part: &skia_safe::IRect| Rect::from_ltrb((left + part.left - PATCH_EDGE) as f32 / px, (top + part.top - PATCH_EDGE) as f32 / px, (left + part.right + PATCH_EDGE) as f32 / px, (top + part.bottom + PATCH_EDGE) as f32 / px);
            self.part = Some((parts.clone(), parts.iter().map(near).collect()));
            self.part_of = had.iter().flatten().filter(|(_, coarse)| !coarse.finer(now)).fold((0, 0), |most, (_, coarse)| (most.0.max(coarse.took.0), most.1.max(coarse.took.1)));
        }
        self.pipelined = true;
        let rendered = self.vello_render(left, top, (0.0, 0.0), w, h, px, reach, budget, false);
        (self.pipelined, self.part, self.part_of) = (false, None, (0, 0));
        let drawn = rendered.and_then(|(out, counts, stats, rough)| {
            // With nothing standing in, it's as drawing them exactly would
            // be, which then isn't done again
            exact |= !rough;
            let _span = super::span::span("copy out");
            let image = gpu::images::borrow_texture_from(&mut self.gpu.context, &out.backend(), SurfaceOrigin::TopLeft, ColorType::RGBA8888, AlphaType::Premul, None).ok_or("Vello's texture")?;
            let mut paint = Paint::default();
            paint.set_blend_mode(skia_safe::BlendMode::Src);
            // Copied out each into a tile of its own, submitted at once
            let mut tiles = Vec::new();
            for (&key, had) in mine.iter().zip(&had) {
                let tex = self.tex(TILE, TILE).ok_or("texture")?;
                let mut surface = self.target(&tex).ok_or("surface")?;
                let all = skia_safe::IRect::from_xywh((key.x - x0) * TILE, (key.y - y0) * TILE, TILE, TILE);
                let fresh = match had {
                    Some((had, _)) => {
                        surface.canvas().draw_image(had, (0, 0), Some(&paint));
                        parts.iter().filter_map(|part| skia_safe::IRect::intersect(part, &all)).collect()
                    }
                    None => vec![all],
                };
                for from in fresh {
                    let to = from.with_offset((-all.left, -all.top));
                    surface.canvas().draw_image_rect(&image, Some((&Rect::from(from), skia_safe::canvas::SrcRectConstraint::Fast)), Rect::from(to), &paint);
                }
                drop(surface);
                let kept = had.as_ref().map(|(_, coarse)| coarse).filter(|coarse| !coarse.finer(now));
                tiles.push(DrawnTile {
                    lacks: self.lacks_in(&key, had.is_some()),
                    coarse: self.coarse_in(&key, (left, top), kept),
                    #[cfg(test)]
                    drew: self.drew_in(&key, (left, top), had.is_some().then_some(&parts), kept.map_or(&[], |coarse| &coarse.at)),
                    came: self.arrivals,
                    ..DrawnTile::new(key, tex)
                });
            }
            let _ = self.gpu.context.flush_and_submit();
            let stats = match had.iter().flatten().count() {
                0 => stats,
                count => format!("patched={count} parts={} covering={} {stats}", parts.len(), parts.iter().map(|part| part.width() * part.height()).sum::<i32>()),
            };
            Ok(DrawnTiles { tiles, first, renders: 0, fence: self.gpu.signal(), exact, counts, stats, started, submitted: started.elapsed(), span: (x0, y0, x1 - x0 + 1, y1 - y0 + 1), finer: None })
        });
        drop(had);
        self.await_check(drawn.map_err(fail)?);
        #[cfg(test)]
        if STOP_VELLO.swap(false, std::sync::atomic::Ordering::SeqCst) {
            self.vello.iter().for_each(|vello| vello.stop());
            self.vello_ready();
        }
        if patched {
            self.verify_patched(&mine, (left, top, w, h), &parts);
        }
        Ok(())
    }

    /// Draws again only what's out of date of tile `key`, where that's a
    /// small part of it, over a copy of it as it was: only the units over
    /// that part are drawn, where drawing all of it again after an edit took
    /// a tile of a level far out, with the whole page in it, a tenth of a
    /// second, which the next edit waited for. So with a photo that came. In a target no bigger than
    /// that, which takes a fraction of `parts_of` in one of whole tiles. None
    /// where it's drawn otherwise
    fn patch_tile(&mut self, key: TileKey) -> Option<Result<(), (TileKey, String)>> {
        let tile = self.tiles.get(&key).filter(|tile| (tile.stale || tile.draft) && tile.vello && tile.exact && (!tile.draft || tile.photos && !tile.soft.is_empty()) && !(tile.stale && tile.dirt.is_empty()) && tile.coarse.at.is_empty())?;
        let px = key.px();
        let (x0, y0) = (key.x * TILE, key.y * TILE);
        let mut part: Option<skia_safe::IRect> = None;
        for area in tile.dirt.iter().filter(|_| tile.stale).chain(tile.soft.iter().filter(|_| tile.draft)) {
            let at = skia_safe::IRect::from_ltrb(
                (area.left * px).floor() as i32 - x0 - PATCH_EDGE,
                (area.top * px).floor() as i32 - y0 - PATCH_EDGE,
                (area.right * px).ceil() as i32 - x0 + PATCH_EDGE,
                (area.bottom * px).ceil() as i32 - y0 + PATCH_EDGE,
            );
            part = Some(part.map_or(at, |part| skia_safe::IRect::from_ltrb(part.left.min(at.left), part.top.min(at.top), part.right.max(at.right), part.bottom.max(at.bottom))));
        }
        let part = skia_safe::IRect::intersect(&part?, &skia_safe::IRect::from_wh(TILE, TILE))?;
        if part.width() as i64 * part.height() as i64 * 4 > (TILE * TILE) as i64 {
            return None;
        }
        if let Err(why) = self.draw_part(key, part, None) {
            return Some(Err((key, why)));
        }
        #[cfg(test)]
        for (count, more) in DRAWN_AGAIN.iter().zip([1, part.width() * part.height()]) {
            count.fetch_add(more as usize, std::sync::atomic::Ordering::Relaxed);
        }
        self.verify_patched(&[key], (x0, y0, TILE, TILE), &[part]);
        Some(Ok(()))
    }

    /// Draws `part` of tile `key`, in its pixels, over a copy of it as it was.
    /// As fine as fits, what came out coarser before, the parts still left to
    /// draw so, and what came out coarser in those before are `finer`
    fn draw_part(&mut self, key: TileKey, part: skia_safe::IRect, finer: Option<(&Coarse, Vec<skia_safe::IRect>, Coarse)>) -> Result<(), String> {
        let tile = self.tiles.get(&key).ok_or("no tile")?;
        let px = key.px();
        let (x0, y0) = (key.x * TILE, key.y * TILE);
        let (old, counts, resized) = (tile.image.clone(), tile.counts, tile.resized.clone());
        let started = Instant::now();
        let (left, top) = (x0 + part.left, y0 + part.top);
        let reach = Rect::from_xywh(left as f32 / px, top as f32 / px, part.width() as f32 / px, part.height() as f32 / px);
        self.settle_unchecked();
        self.pipelined = true;
        let rendered = self.vello_render(left, top, (0.0, 0.0), part.width(), part.height(), px, reach, None, false);
        self.pipelined = false;
        let again = finer.is_some().then_some(part);
        let drawn = rendered.and_then(|(out, _, stats, _)| {
            let _span = super::span::span("copy out");
            let image = gpu::images::borrow_texture_from(&mut self.gpu.context, &out.backend(), SurfaceOrigin::TopLeft, ColorType::RGBA8888, AlphaType::Premul, None).ok_or("Vello's texture")?;
            let tex = self.tex(TILE, TILE).ok_or("texture")?;
            let mut surface = self.target(&tex).ok_or("surface")?;
            let mut paint = Paint::default();
            paint.set_blend_mode(skia_safe::BlendMode::Src);
            let canvas = surface.canvas();
            canvas.draw_image(&old, (0, 0), Some(&paint));
            let from = Rect::from_wh(part.width() as f32, part.height() as f32);
            canvas.draw_image_rect(&image, Some((&from, skia_safe::canvas::SrcRectConstraint::Fast)), Rect::from(part), &paint);
            drop(surface);
            let _ = self.gpu.context.flush_and_submit();
            let stats = format!("patched {}x{} at {},{} {stats}", part.width(), part.height(), part.left, part.top);
            let coarse = match finer {
                None => self.coarse_in(&key, (left, top), None),
                Some((was, parts, still)) => {
                    let still = self.coarse_in(&key, (left, top), Some(&still));
                    match parts.is_empty() {
                        true => Coarse { finer: Some(Box::default()), ..still },
                        false => Coarse { finer: Some(Box::new((parts, still))), ..was.clone() },
                    }
                }
            };
            let tile = DrawnTile {
                lacks: self.lacks_in(&key, true),
                coarse,
                #[cfg(test)]
                drew: self.drew_in(&key, (left, top), Some(&vec![skia_safe::IRect::from_wh(part.width(), part.height())]), &resized),
                resized,
                came: self.arrivals,
                    ..DrawnTile::new(key, tex)
            };
            Ok(DrawnTiles { tiles: vec![tile], first: key, renders: 0, fence: self.gpu.signal(), exact: true, counts, stats, started, submitted: started.elapsed(), span: (key.x, key.y, 1, 1), finer: again })
        });
        self.await_check(drawn?);
        Ok(())
    }

    /// What to draw again of tile `key`, in its pixels, on the grid of
    /// `PART`, where the rest of it is as it'd be drawn. None where all
    /// is. What came out coarser is drawn again only where it'd be less so
    /// `now` levels coarser, as `Coarse::by`
    fn parts_of(&self, key: &TileKey, now: (u32, u32)) -> Option<Vec<skia_safe::IRect>> {
        let tile = self.tiles.get(key).filter(|tile| tile.vello && tile.exact && !self.is_blank(key) && (tile.stale || tile.draft) && !(tile.stale && tile.dirt.is_empty()) && !(tile.draft && tile.soft.is_empty()))?;
        let px = key.px();
        let (x0, y0) = (key.x * TILE, key.y * TILE);
        let areas = tile.dirt.iter().filter(|_| tile.stale).chain(tile.soft.iter().filter(|_| tile.draft)).chain(&tile.resized).chain(tile.coarse.at.iter().filter(|_| tile.coarse.finer(now)));
        let mut parts: Vec<skia_safe::IRect> = areas
            .filter_map(|area| {
                let (left, top) = ((area.left * px).floor() as i32 - x0 - PATCH_EDGE, (area.top * px).floor() as i32 - y0 - PATCH_EDGE);
                let (right, bottom) = ((area.right * px).ceil() as i32 - x0 + PATCH_EDGE, (area.bottom * px).ceil() as i32 - y0 + PATCH_EDGE);
                let down = |at: i32| at.div_euclid(PART) * PART;
                skia_safe::IRect::intersect(&skia_safe::IRect::from_ltrb(down(left), down(top), -down(-right), -down(-bottom)), &skia_safe::IRect::from_wh(TILE, TILE))
            })
            .collect();
        fewer(&mut parts, PARTS);
        (!parts.is_empty()).then_some(parts)
    }

    /// The photos the last view drawn lacked that tile `key` shows, and
    /// those it still lacks where that was drawn over what it `had`
    fn lacks_in(&self, key: &TileKey, had: bool) -> crate::native_renderer::fast::HashSet<String> {
        let area = key.area();
        let mut lacks = if had { self.tiles.get(key).map(|tile| tile.lacks.clone()).unwrap_or_default() } else { Default::default() };
        lacks.extend(self.lacking.iter().filter(|(_, at)| Rect::intersects2(at, &area)).map(|(image, _)| image.clone()));
        lacks
    }

    /// What of tile `key` came out coarser in the last view drawn, from
    /// `corner`, and what's kept of it that did, `kept`
    fn coarse_in(&self, key: &TileKey, corner: (i32, i32), kept: Option<&Coarse>) -> Coarse {
        let (places, by, took) = &self.coarse;
        let mut coarse = Coarse { finer: None, ..kept.cloned().unwrap_or_default() };
        let (px, area) = (key.px(), key.area());
        for place in places {
            let mut at = Rect::from_ltrb((place.x0 as f32 + corner.0 as f32) / px, (place.y0 as f32 + corner.1 as f32) / px, (place.x1 as f32 + corner.0 as f32) / px, (place.y1 as f32 + corner.1 as f32) / px);
            if at.intersect(area) {
                soil(&mut coarse.at, at, TILE_SOFT);
                coarse.by = (coarse.by.0.max(by.0), coarse.by.1.max(by.1));
                coarse.took = (coarse.took.0.max(took.0), coarse.took.1.max(took.1));
            }
        }
        coarse
    }

    /// The images in tile `key` as it's just been drawn, from `corner`: all
    /// of it, or only `parts` of that view, where one that's in the rest of
    /// it has to be the very one the rest was drawn with, or in what's still
    /// `noted` of it, to be drawn again with it. Or let go of since, as small
    /// copies far off are: it's drawn again once that's back
    #[cfg(test)]
    fn drew_in(&self, key: &TileKey, corner: (i32, i32), parts: Option<&Vec<skia_safe::IRect>>, noted: &[Rect]) -> Vec<(Rect, String, u32)> {
        let (px, area) = (key.px(), key.area());
        let mut drew = Vec::new();
        if let (Some(parts), Some(tile)) = (parts, self.tiles.get(key)) {
            for (at, image, id) in &tile.drew {
                // Less than a 100th of a pixel is how it's been rounded
                let (down, up) = (|v: f32| (v * px + 0.01).floor() as i32, |v: f32| (v * px - 0.01).ceil() as i32);
                let on = skia_safe::IRect::from_ltrb(down(at.left) - corner.0, down(at.top) - corner.1, up(at.right) - corner.0, up(at.bottom) - corner.1);
                let again: i32 = parts.iter().filter_map(|part| skia_safe::IRect::intersect(part, &on)).map(|part| part.width() * part.height()).sum();
                if again >= on.width() * on.height() {
                    continue;
                }
                let now = self.images.get(image).map(|img| (img.id(), img.image.width(), img.stale));
                let slack = 0.01 / px;
                if now.is_some_and(|(now, ..)| now != *id) && !noted.iter().any(|area| area.left <= at.left + slack && area.top <= at.top + slack && area.right >= at.right - slack && area.bottom >= at.bottom - slack) {
                    let why = format!("tile {},{} at {px} was drawn in parts {parts:?} from {corner:?}, and still has image {id} of {image} at {on:?}, now {now:?}", key.x, key.y);
                    println!("OUTDATED {why}");
                    OUTDATED.lock().unwrap().push(why);
                }
                drew.push((*at, image.clone(), *id));
            }
        }
        for (at, image, id) in &self.images_drew {
            let mut at = Rect::from_ltrb((at.x0 as f32 + corner.0 as f32) / px, (at.y0 as f32 + corner.1 as f32) / px, (at.x1 as f32 + corner.0 as f32) / px, (at.y1 as f32 + corner.1 as f32) / px);
            if at.intersect(area) && !drew.iter().any(|(had, other, was)| (had, other, was) == (&at, image, id)) {
                drew.push((at, image.clone(), *id));
            }
        }
        drew
    }

    /// Dev tools, with LIGMA_NATIVE_VERIFY set: tiles drawn in part against
    /// all of them drawn again by Vello, traced and saved where they differ.
    /// Outside `parts` that's as they're shown, over the page's color, and
    /// leaves out where images came sharper, changed size or were drawn
    /// coarser since: that's drawn otherwise now, and noted (`soft`,
    /// `resized`, `coarse`) to be drawn again on its own, so it says nothing
    /// of whether the parts were too small
    fn verify_patched(&mut self, keys: &[TileKey], (left, top, w, h): (i32, i32, i32, i32), parts: &[skia_safe::IRect]) {
        if !super::switched!("LIGMA_NATIVE_VERIFY") {
            return;
        }
        self.settle_tiles();
        let px = keys[0].px();
        let reach = Rect::from_xywh(left as f32 / px, top as f32 / px, w as f32 / px, h as f32 / px);
        let Ok((out, ..)) = self.vello_render(left, top, (0.0, 0.0), w, h, px, reach, None, false) else { return };
        let Ok(again) = self.vello_copy(&out, w, h) else { return };
        let fresh = self.read_tex(&again);
        self.retire(again);
        let Some(all) = fresh else { return };
        let page = self.page_color().map_or([0.0; 3], |page| [page.r, page.g, page.b]);
        for &key in keys {
            let Some(tile) = self.tiles.get(&key).filter(|tile| !tile.stale) else { continue };
            let (tex, all_noted) = (tile.tex.clone(), tile.draft && tile.soft.is_empty());
            let noted: Vec<skia_safe::IRect> = [&tile.soft, &tile.resized, &tile.coarse.at].into_iter().flatten().map(|at| Rect::from_ltrb(at.left * px - left as f32, at.top * px - top as f32, at.right * px - left as f32, at.bottom * px - top as f32).with_outset((1.0, 1.0)).round_out()).collect();
            let Some(had) = self.read_tex(&tex) else { continue };
            let (x, y) = (key.x * TILE - left, key.y * TILE - top);
            let fresh: Vec<u8> = (y..y + TILE).flat_map(|y| &all[((y * w + x) * 4) as usize..][..TILE as usize * 4]).copied().collect();
            let within = |areas: &[skia_safe::IRect], at: usize| areas.iter().any(|area| (area.left..area.right).contains(&(at as i32 % TILE + x)) && (area.top..area.bottom).contains(&(at as i32 / TILE + y)));
            let inside = |at: usize| within(parts, at);
            let differ = had.chunks(4).zip(fresh.chunks(4)).enumerate().filter(|(at, (a, b))| a != b && inside(*at)).count();
            let to_redraw = |at: usize| all_noted || within(&noted, at);
            let shown = |pixel: &[u8], c: usize| pixel[c] as f32 + page[c] * (255 - pixel[3]) as f32;
            // One of 255 is how putting it over the page's color rounds
            let apart = |a: &[u8], b: &[u8]| (0..3).map(|c| (shown(a, c) - shown(b, c)).abs()).fold(0.0, f32::max);
            let (mut outside, mut worst) = (0, 0.0f32);
            for (at, (a, b)) in had.chunks(4).zip(fresh.chunks(4)).enumerate().filter(|(_, (a, b))| a != b) {
                let (by, within) = (apart(a, b), inside(at));
                if within || !to_redraw(at) {
                    outside += (!within && by > 1.01) as usize;
                    worst = worst.max(by);
                }
            }
            self.verified += 1;
            let n = self.verified;
            trace(|| format!("verify patch {n} tile {},{} px={:.4} differ={differ} outside={outside} worst={worst:.0}", key.x, key.y, key.px()));
            if differ + outside == 0 {
                continue;
            }
            let dir = std::env::temp_dir().join("ligma-verify");
            let _ = std::fs::create_dir_all(&dir);
            for (name, pixels) in [("patched", had), ("whole", fresh)] {
                if let Some(image) = image::RgbaImage::from_raw(TILE as u32, TILE as u32, pixels) {
                    let _ = image.save(dir.join(format!("{n}-{}_{}-{name}.png", key.x, key.y)));
                }
            }
        }
    }

    /// Keeps `drawn`, just handed to the GPU, till it's checked, after any
    /// before it
    fn await_check(&mut self, mut drawn: DrawnTiles) {
        let before: usize = self.drawn_tiles.iter().map(|drawn| drawn.renders).sum();
        drawn.renders = self.vello.as_ref().map_or(0, |vello| vello.unchecked()).saturating_sub(before);
        self.drawn_tiles.push_back(drawn);
    }

    /// Puts the tiles Vello drew that the GPU's done with, and whether there
    /// were any
    fn settle_drawn(&mut self) -> bool {
        let waiting = self.drawn_tiles.len();
        while self.drawn_tiles.front().is_some_and(|drawn| drawn.fence <= self.gpu.passed()) {
            self.settle_next();
        }
        self.drawn_tiles.len() < waiting
    }

    /// Puts all the tiles Vello drew, waiting for the GPU to draw them
    fn settle_tiles(&mut self) {
        #[cfg(test)]
        if self.drawn_tiles.back().is_some_and(|drawn| drawn.fence > self.gpu.passed()) {
            WAITED_FOR_TILES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        while !self.drawn_tiles.is_empty() {
            self.settle_next();
        }
    }

    /// Puts the first of the tiles Vello drew once it's checked it had room
    /// for them
    fn settle_next(&mut self) {
        let Some(drawn) = self.drawn_tiles.pop_front() else { return };
        let _span = super::span::span("settle tiles");
        let at = Instant::now();
        // As long as it took the GPU, for what the view shows to have the
        // rest of its time
        self.ahead_from = self.ahead_from.max(at + at.duration_since(drawn.started).saturating_sub(drawn.submitted));
        let checked = match self.vello.as_mut() {
            Some(vello) => vello.check(drawn.renders).map(|short| (short, vello.waited, std::mem::take(&mut vello.stages))),
            None => Err("no Vello".into()),
        };
        #[cfg(test)]
        let checked = match drawn.finer.is_some() && NO_ROOM_IN_TEST.try_update(std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed, |left| left.checked_sub(1)).is_ok() {
            true => Ok((Some("as a test has it".to_string()), Duration::ZERO, String::new())),
            false => checked,
        };
        let (waited, stages) = match checked {
            Ok((None, waited, stages)) => (waited, stages),
            failed => {
                for tile in drawn.tiles {
                    self.retire(tile.tex);
                }
                match failed {
                    // Drawn again with the room it needs where it's still
                    // wanted
                    Ok((Some(why), ..)) if !why.starts_with("too big") => {
                        trace(|| format!("  vello ran out of room, drawing again: {why}"));
                        let finer = self.tiles.get_mut(&drawn.first).and_then(|tile| tile.coarse.finer.as_mut());
                        if let Some((finer, part)) = finer.zip(drawn.finer) {
                            finer.0.push(part);
                        }
                    }
                    Ok((Some(why), ..)) | Err(why) => self.vello_cannot(drawn.first, &why),
                    Ok((None, ..)) => {}
                }
                return;
            }
        };
        let exact = drawn.exact;
        #[cfg(test)]
        for tile in &drawn.tiles {
            let again = !self.drawn_before.insert(tile.key) && !self.tiles.contains_key(&tile.key) && tile.key.px == self.level;
            TILES_DRAWN[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            TILES_DRAWN[1].fetch_add(again as usize, std::sync::atomic::Ordering::Relaxed);
        }
        for drawn_tile in drawn.tiles {
            #[cfg(test)]
            let drew = drawn_tile.drew;
            let DrawnTile { key, tex, stale, seen, dirt, draft, photos, soft, lacks, lacked, resized, coarse, came, .. } = drawn_tile;
            let Some(image) = gpu::images::borrow_texture_from(&mut self.gpu.context, &tex.backend(), SurfaceOrigin::TopLeft, ColorType::RGBA8888, AlphaType::Premul, None) else {
                self.retire(tex);
                continue;
            };
            self.vello_cant.remove(&key);
            self.put_tile(key, Tile { image, tex, phase: (0.0, 0.0), used: self.frame, counts: drawn.counts, stale, dirt, seen, exact, draft, photos, soft, lacks, lacked, resized, coarse, #[cfg(test)] drew, vello: true, drawn: 0, came });
        }
        self.drew = true;
        self.dirty = true;
        super::stats().lock().unwrap().vello_tiles_ms = drawn.started.elapsed().as_secs_f64() * 1000.0;
        trace(|| {
            let ms = |d: Duration| d.as_secs_f64() * 1000.0;
            let (x0, y0, w, h) = drawn.span;
            let px = drawn.first.px();
            format!(
                "  vello tiles px={px:.4} at {x0},{y0} {w}x{h} exact={exact} rendered={:.1}ms submitted={:.1} held={:.1} waited={:.1} {} gpu:{stages}",
                ms(drawn.started.elapsed()),
                ms(drawn.submitted),
                ms(at.duration_since(drawn.started).saturating_sub(drawn.submitted)),
                ms(waited),
                drawn.stats
            )
        });
    }

    /// Notes Vello can't draw the tile at `key`, which Skia then draws, and
    /// when it's to try again
    fn vello_cannot(&mut self, key: TileKey, why: &str) {
        trace(|| format!("  vello tile {},{} px={:.4} can't: {why}", key.x, key.y, key.px()));
        if self.vello_cant.len() > 4096 {
            self.vello_cant.clear();
        }
        let before = self.vello_cant.get(&key);
        // One that's stopped it twice may be why, and would again
        let stopped = self.vello.as_ref().is_none_or(|vello| vello.broken());
        let lasts = lasts(why) || stopped && before.is_some_and(|before| before.stopped);
        let wait = before.map_or(VELLO_STILL, |before| before.wait * 2);
        self.vello_cant.insert(key, Cant { why: why.to_string(), again: (!lasts).then(|| Instant::now() + wait), wait, stopped, trying: false });
    }

    /// The same for the view a part at a time, tiles showing it meanwhile
    fn chunks_cannot(&mut self, of: Chunks, why: &str) {
        trace(|| format!("  the view in parts can't: {why}"));
        let wait = self.chunked_cant.as_ref().filter(|(had, _)| *had == of).map_or(VELLO_STILL, |(_, before)| before.wait * 2);
        self.chunked_cant = Some((of, Cant { why: why.to_string(), again: (!lasts(why)).then(|| Instant::now() + wait), wait, stopped: false, trying: false }));
    }

    /// `first`, and the tiles of `keys` around it, all of a block, while
    /// together they draw few units, as each render takes a millisecond or
    /// two however little it draws, and a zoom's tiles mostly draw little. A
    /// unit over several is drawn once for them all. Not where their images
    /// need Vello's atlas bigger than any of them would alone, as it'd grow
    /// to hold all of them at once
    fn batch(&self, first: TileKey, keys: &[TileKey]) -> Vec<TileKey> {
        let px = first.px();
        let (over_x, over_y) = (BATCH_WIDE as i32 - 1, BATCH_TALL as i32 - 1);
        let side = 2 * BATCH_WIDE - 1;
        let cell = |x: i32, y: i32| (y + over_y) as usize * side + (x + over_x) as usize;
        let mut held = [0usize; BATCH_CELLS];
        let mut wanted = [false; BATCH_CELLS];
        for key in keys {
            let (x, y) = (key.x - first.x, key.y - first.y);
            if key.px == first.px && x.abs() <= over_x && y.abs() <= over_y {
                wanted[cell(x, y)] = true;
            }
        }
        wanted[cell(0, 0)] = true;
        let alone = wanted.iter().filter(|&&wanted| wanted).count() == 1;
        #[cfg(test)]
        let alone = alone || VELLO_PACE.load(std::sync::atomic::Ordering::Relaxed) > 0;
        if alone {
            return vec![first];
        }
        let column = |at: f32| tiles_from(at, px, first.x);
        let row = |at: f32| tiles_from(at, px, first.y);
        let mut around = Vec::new();
        // Those a tile further out too, for what rounding puts in it
        let near = |from: i32, over: i32| ((from - over - 1) as f32 * TILE as f32 / px, (from + over + 2) as f32 * TILE as f32 / px);
        let ((left, right), (top, bottom)) = (near(first.x, over_x), near(first.y, over_y));
        for (_, unit) in self.units_over(Rect::new(left, top, right, bottom)) {
            let b = &unit.bounds;
            if b.width().max(b.height()) * px < 0.5 {
                continue;
            }
            let (left, right) = (column(b.left).max(-over_x), column(b.right).min(over_x));
            let (top, bottom) = (row(b.top).max(-over_y), row(b.bottom).min(over_y));
            if left > right || top > bottom {
                continue;
            }
            for y in top..=bottom {
                for x in left..=right {
                    held[cell(x, y)] += 1;
                }
            }
            around.push((left, top, right, bottom, unit));
        }
        // Too many alone, which dense tiles mostly are, it's drawn alone
        // without looking up what draws images
        if held[cell(0, 0)] > BATCH_UNITS {
            return vec![first];
        }
        for (cell, wanted) in wanted.iter_mut().enumerate() {
            *wanted &= held[cell] <= BATCH_UNITS;
        }
        // Nor where even two of them are, but for what's over both, which
        // counts once: what's most of each is seldom that
        let pairs = |across: bool| (-1..=0).any(|by| {
            let at = |step: i32| if across { cell(by + step, 0) } else { cell(0, by + step) };
            wanted[at(0)] && wanted[at(1)] && held[at(0)].max(held[at(1)]) + held[at(0)].min(held[at(1)]) / 2 <= BATCH_UNITS
        });
        if !pairs(true) && !pairs(false) {
            return vec![first];
        }
        // The images each tile draws, with the room what it shows of each
        // takes and the room all of it would, where units drew them last. For
        // those not drawn yet, the unit, if the tree says it draws images,
        // which could be of any size
        let mut images: [Vec<(u64, u64, u64)>; BATCH_CELLS] = std::array::from_fn(|_| Vec::new());
        let hash = |what: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            what(&mut hasher);
            hasher.finish()
        };
        for &(left, top, right, bottom, unit) in &around {
            if (top..=bottom).all(|y| (left..=right).all(|x| !wanted[cell(x, y)])) {
                continue;
            }
            match self.vello_uses.get(&unit.slot) {
                Some((drawn_px, uses)) => {
                    for (key, width, at) in uses {
                        let (from, to) = (column(at.left).max(left), column(at.right).min(right));
                        let (from_y, to_y) = (row(at.top).max(top), row(at.bottom).min(bottom));
                        if from > to || from_y > to_y {
                            continue;
                        }
                        let id = hash(&|hasher| key.hash(hasher));
                        let whole = self.atlas_room(key, width * (px / drawn_px.max(1e-6)) as f64);
                        for y in from_y..=to_y {
                            for x in from..=to {
                                // About as much of it as shows in the tile
                                let area = TileKey { x: first.x + x, y: first.y + y, ..first }.area();
                                let across = at.right.min(area.right) - at.left.max(area.left);
                                let down = at.bottom.min(area.bottom) - at.top.max(area.top);
                                let shown = (across.max(0.0) * down.max(0.0)) as f64 / (at.width() as f64 * at.height() as f64).max(1e-12);
                                images[cell(x, y)].push((id, (whole as f64 * shown.min(1.0)) as u64, whole));
                            }
                        }
                    }
                }
                None if unit.custom || self.tree.as_ref().is_none_or(|tree| tree.draws_images(unit.place.id)) => {
                    let image = (hash(&|hasher| unit.slot.hash(hasher)), BATCH_IMAGES, BATCH_IMAGES);
                    for y in top..=bottom {
                        for x in left..=right {
                            images[cell(x, y)].push(image);
                        }
                    }
                }
                None => {}
            }
        }
        let room = |cells: &mut dyn Iterator<Item = (i32, i32)>| {
            let mut parts = IdMap::<u64, (u64, u64)>::default();
            for (id, part, whole) in cells.flat_map(|(x, y)| &images[cell(x, y)]) {
                parts.entry(*id).or_insert((0, *whole)).0 += part;
            }
            // Shown for the most part, it's there whole (see `Encoder::put`)
            parts.values().map(|&(part, whole)| if part as f64 > whole as f64 * super::vello::CROP_WORTH { whole } else { part }).sum::<u64>()
        };
        for (w, h) in BATCHES {
            for y in 1 - h..=0 {
                for x in 1 - w..=0 {
                    let cells = || (y..y + h).flat_map(move |y| (x..x + w).map(move |x| (x, y)));
                    if !cells().all(|(x, y)| wanted[cell(x, y)]) {
                        continue;
                    }
                    let units = around.iter().filter(|(left, top, right, bottom, _)| *left < x + w && *right >= x && *top < y + h && *bottom >= y).count();
                    if units > BATCH_UNITS {
                        continue;
                    }
                    let most = cells().map(|at| room(&mut std::iter::once(at))).max().unwrap_or(0);
                    if room(&mut cells()) <= most.max(BATCH_IMAGES) {
                        return cells().map(|(x, y)| TileKey { x: first.x + x, y: first.y + y, ..first }).collect();
                    }
                }
            }
        }
        vec![first]
    }

    /// Pixels image `key` takes in Vello's atlas drawn `width` wide
    fn atlas_room(&self, key: &str, width: f64) -> u64 {
        let width = width.max(1.0);
        let Some(img) = self.images.get(key) else { return (width * width * 4.0) as u64 };
        let (full_width, full_height) = (img.image.width() as u64, img.image.height() as u64);
        let level = (full_width as f64 / width).max(1.0).log2().floor() as u32;
        ((full_width >> level).max(1) + 2) * ((full_height >> level).max(1) + 2)
    }

    /// Tiles past `most_tiles` go, those longest unused first and those of
    /// `later` last, never those frames show, those of `keep` or the furthest
    /// level. Being past the budget of GPU memory takes none, as it always is
    /// while the view moves, and it's soon back over what it's passed. They go
    /// once it's still, see `drop_passed`
    fn evict_vello(&mut self, keep: &[TileKey], later: &[TileKey], furthest: Option<u32>) {
        let _span = super::span::span("evict vello");
        // What Skia makes drawing what Vello can't, often textures of a
        // pixel or two, each taking 64 KiB though Skia counts it as a few
        // bytes, so its cache's budget never lets them go. And images let
        // go, and what they were uploaded through, which Skia keeps to use
        // again though few are ever the same size, so moving the view
        // would pile them up
        if self.cleaned.elapsed() > UNUSED {
            self.cleaned = Instant::now();
            let skia = super::span::span("skia cleanup");
            self.gpu.context.perform_deferred_cleanup(UNUSED, Some(skia_safe::gpu::PurgeResourceOptions::ScratchResourcesOnly));
            self.gpu.context.perform_deferred_cleanup(Duration::from_secs(1), None);
            drop(skia);
            let _heaps = super::span::span("tidy heaps");
            super::committed::tidy();
        }
        let count = self.drawn_count();
        let extra = count.saturating_sub(self.most_tiles);
        let blank_extra = (self.tiles.len() - count).saturating_sub(BLANK_TILES);
        if extra == 0 && blank_extra == 0 {
            return;
        }
        let (blank, drawn): (Vec<TileKey>, Vec<TileKey>) = self.tiles.keys().copied().partition(|key| self.is_blank(key));
        // Past the budget, what's not shown goes. What frames show now
        // stays, however far from the zoom, till what's drawn for the view
        // covers it, as what's under it is a level far blurrier and the
        // view would go soft where it was clear a moment before. Over the
        // budget by at most that while a level's drawn
        let shown_tiles = self.shown_tiles();
        let shown = |key: &TileKey| shown_tiles.contains(key);
        let gone = |keys: &[TileKey], extra: usize| {
            let mut old: Vec<(bool, u64, TileKey)> = keys.iter().filter(|key| Some(key.px) != furthest && !keep.contains(key) && !shown(key)).map(|key| (later.contains(key), self.tiles[key].used, *key)).collect();
            old.sort_unstable_by_key(|(later, used, _)| (*later, *used));
            old.truncate(extra);
            old
        };
        let old = [gone(&drawn, extra), gone(&blank, blank_extra)].concat();
        trace(|| {
            let named = old.iter().take(6).map(|(.., key)| format!("{:.4} {},{} {} ago", f32::from_bits(key.px), key.x, key.y, self.frame - self.tiles[key].used)).collect::<Vec<_>>().join("; ");
            format!("  tiles evicted: {} of {} and {} blank, {} shown kept, {} of the view's, at most {}: {named}", old.len(), drawn.len(), blank.len(), shown_tiles.len(), keep.len(), self.most_tiles)
        });
        for (.., key) in old {
            if let Some(tile) = self.tiles.remove(&key) {
                self.drop_tile(tile);
            }
        }
    }

    /// Lets go of the tiles kept for where the view's been, once it's rested
    fn drop_passed(&mut self) {
        let shown = self.shown_tiles();
        let newest = self.tiles.values().map(|tile| tile.used).max().unwrap_or(0);
        let passed: Vec<TileKey> = self.tiles.iter().filter(|(key, tile)| tile.used < newest && !self.is_blank(key) && !shown.contains(key)).map(|(key, _)| *key).collect();
        for key in passed {
            if let Some(tile) = self.tiles.remove(&key) {
                self.drop_tile(tile);
            }
        }
    }

    /// As `settle_unchecked`, and shows it before more is drawn, which
    /// would hold it back by as long as that takes to encode
    fn settle_shown(&mut self) {
        if self.unchecked.is_some() {
            self.settle_unchecked();
            self.publish();
        }
    }

    /// Whether the view moves while the GPU's still drawing the whole view
    /// Vello drew last, which isn't waited for then: a dense one took up
    /// to a second, which the view froze for. What's drawn is shown
    /// meanwhile, and the GPU passing its fence wakes this thread to check
    /// it, without waiting
    fn unchecked_busy(&self) -> bool {
        self.moved.elapsed() < VELLO_STILL && self.unchecked.as_ref().is_some_and(|unchecked| self.gpu.passed() < unchecked.fence)
    }

    /// Hands over the whole view Vello drew last once it's checked it had
    /// room for it, waiting for the GPU to draw it
    fn settle_unchecked(&mut self) {
        if let Some(last) = self.unchecked.take() {
            self.settle(last);
        }
    }

    fn settle(&mut self, last: Unchecked) {
        let _span = super::span::span("settle");
        let Some(vello) = self.vello.as_mut() else { return };
        let short = vello.check(last.renders);
        let waited = vello.waited;
        let stages = std::mem::take(&mut vello.stages);
        match short {
            Ok(None) => {
                trace(|| format!("  whole vello px={:.3} {} checked={:.1}ms {:.1}ms gpu:{stages}", last.layer.px, last.stats, waited.as_secs_f64() * 1000.0, last.started.elapsed().as_secs_f64() * 1000.0));
                self.whole_took = last.started.elapsed();
                stats().lock().unwrap().whole_ms = self.whole_took.as_secs_f64() * 1000.0;
                // Its renders checked last, so what the last took is its own.
                // Rough ones draw some units at other levels, and aren't
                // drawn again in parts
                if !last.rough {
                    vello::took_whole(false);
                }
                self.hand_whole(last.layer, last.fence, last.at, last.rough, true, last.seq);
                // What changed as the GPU drew it isn't in it, as when an
                // object's moved, which would show it where it was
                if let Some(whole) = self.whole.as_mut() {
                    whole.patch = last.patch;
                    whole.soft = last.soft;
                    whole.came = last.came;
                    whole.blurry = last.blurry;
                }
                // At rest alone, as it waits for the GPU
                if !last.rough && self.moved.elapsed() >= PAN_STILL && self.since_edit() >= EDITING {
                    self.verify_tiles();
                }
            }
            // Never shown, and drawn again with the room it needs where
            // it's still wanted
            Ok(Some(why)) => {
                trace(|| format!("  vello ran out of room, drawing again: {why}"));
                if why.starts_with("too big") {
                    self.vello_too_big = Some(Instant::now());
                }
                self.retire(last.layer.tex);
                self.dirty = true;
            }
            Err(why) => {
                trace(|| format!("  whole vello can't check: {why}"));
                self.retire(last.layer.tex);
                self.dirty = true;
            }
        }
    }

    /// The `w` by `h` device pixels at `px` whose corner is at (`left`,
    /// `top`), of units over `reach`, drawn by Vello into a texture of the
    /// kind the present thread shows, submitted, and how long that took
    fn vello_view(&mut self, left: i32, top: i32, w: i32, h: i32, px: f32, reach: Rect) -> Result<(Arc<Tex>, Counts, String), String> {
        let _span = super::span::span("vello view");
        self.settle_unchecked();
        // Drawn again where it ran out of room in Vello's buffers, which
        // then have more, before it's shown
        for _ in 0..8 {
            let (tex, counts, stats, _) = self.vello_view_once(left, top, w, h, px, reach, None)?;
            let vello = self.vello.as_mut().ok_or("no Vello")?;
            let short = vello.check(usize::MAX)?;
            if let Some(why) = short {
                trace(|| format!("  vello ran out of room, drawing again: {why}"));
                if why.starts_with("too big") {
                    self.vello_too_big = Some(Instant::now());
                    return Err(why);
                }
            } else {
                let c = &vello::low_level::vello_encoding::CAPACITY;
                let r = |a: &std::sync::atomic::AtomicU32| a.load(std::sync::atomic::Ordering::Relaxed) >> 10;
                return Ok((
                    tex,
                    counts,
                    format!(
                        "{stats} checked={:.1}ms gpu:{} room(k)=bin {} ptcl {} tile {} segc {} seg {} blend {} lines {}",
                        vello.waited.as_secs_f64() * 1000.0,
                        vello.stages,
                        r(&c.binning),
                        r(&c.ptcl),
                        r(&c.tile),
                        r(&c.seg_counts),
                        r(&c.segments),
                        r(&c.blend),
                        r(&c.lines)
                    ),
                ));
            }
        }
        Err("out of room in Vello's buffers".into())
    }

    fn vello_view_once(&mut self, left: i32, top: i32, w: i32, h: i32, px: f32, reach: Rect, budget: Option<Duration>) -> Result<(Arc<Tex>, Counts, String, bool), String> {
        let _span = super::span::span("vello view once");
        self.vello_render(left, top, (0.0, 0.0), w, h, px, reach, budget, true)
    }

    /// Which views take about as much room as one `w` by `h` at `px`
    fn like(&self, px: f32, w: i32, h: i32) -> (i32, bool, u32) {
        ((px.max(1e-6).log2() * 4.0).round() as i32, self.only.is_some(), (w.max(1) as u32 * h.max(1) as u32).ilog2())
    }

    /// How many levels coarser images and blurs of a view `like` others are
    /// drawn to begin with. One that fit, or like none before, starts as the
    /// last did
    fn coarser_for(&self, like: (i32, bool, u32)) -> (u32, u32) {
        let last = self.coarser_at.get(&like).copied().unwrap_or((self.image_coarser, self.blur_coarser));
        if self.finest { (0, last.1) } else { last }
    }

    /// The view from (`left`, `top`) and `phase` of a pixel further, in
    /// device pixels, `w` by `h`, as `vello_view_once`, handing back Vello's
    /// own target, unpremultiplied and drawn into again by its next render,
    /// where `copy` isn't set
    ///
    /// Images too many for Vello's atlas at the size the view needs are
    /// drawn a level coarser at a time till they fit, rather than Skia
    /// drawing the view, which on big files takes seconds. Finer again once
    /// they'd fit with room to spare
    #[allow(clippy::too_many_arguments)]
    fn vello_render(&mut self, left: i32, top: i32, phase: (f32, f32), w: i32, h: i32, px: f32, reach: Rect, budget: Option<Duration>, copy: bool) -> Result<(Arc<Tex>, Counts, String, bool), String> {
        // Vello's renders are checked in order, so tiles drawn before are
        // checked first
        if !self.pipelined {
            self.settle_tiles();
        }
        let like = self.like(px, w, h);
        (self.image_coarser, self.blur_coarser) = self.coarser_for(like);
        loop {
            #[cfg(test)]
            DRAWN_IN_TEST[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            match self.vello_render_at(left, top, phase, w, h, px, reach, budget, copy) {
                // For it to be split up
                Err(why) if past_atlas(&why) && self.finest && w.max(h) > FINEST_PART => return Err(why),
                Err(why) if past_atlas(&why) && self.image_coarser < COARSEST_IMAGES => {
                    self.image_coarser += 1;
                    trace(|| format!("  images a level coarser, {} in all, as {why}", self.image_coarser));
                }
                Err(why) if (why == "blurs past their texture" || why == "blur bigger than its texture" || why == "blurs past their textures") && self.blur_coarser < COARSEST_BLURS => {
                    // First only what's under deep glass, if there's any
                    self.blur_coarser += if self.blur_coarser == 0 && !self.fine_glass { 2 } else { 1 };
                    trace(|| format!("  blurs a level coarser, {} in all, as {why}", self.blur_coarser));
                }
                done => {
                    #[cfg(test)]
                    DRAWN_IN_TEST[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let (atlas, rows) = (self.atlas_used.max(self.part_of.0), self.blur_rows.max(self.part_of.1));
                    self.coarse.1 = (self.image_coarser, self.blur_coarser);
                    self.coarse.2 = (atlas, rows);
                    if done.is_ok() && self.image_coarser > 0 && atlas * 4 < atlas_most() / 2 {
                        self.image_coarser -= 1;
                    }
                    // Back a level once they'd fit at it with room to spare: deep
                    // glass's take up to six times the rows, of half the room
                    let spare = if self.blur_coarser == 1 { 16 } else { 8 };
                    if done.is_ok() && self.blur_coarser > 0 && rows < super::vello::blur_room() / spare {
                        self.blur_coarser -= 1;
                    }
                    match (self.image_coarser, self.blur_coarser) {
                        (0, 0) => self.coarser_at.remove(&like),
                        coarser => self.coarser_at.insert(like, coarser),
                    };
                    return done;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn vello_render_at(&mut self, left: i32, top: i32, phase: (f32, f32), w: i32, h: i32, px: f32, reach: Rect, budget: Option<Duration>, copy: bool) -> Result<(Arc<Tex>, Counts, String, bool), String> {
        let _span = super::span::span("vello render at");
        #[cfg(test)]
        std::thread::sleep(Duration::from_millis(VELLO_PACE.load(std::sync::atomic::Ordering::Relaxed)) / 2);
        let started = Instant::now();
        // Drawn from a fraction of a pixel in, it ends that much further too.
        // What's only there was left out, a line of it gone where a part of
        // the view meets the next
        let reach = reach.with_offset((phase.0 / px, phase.1 / px));
        let Some(mut vello) = self.vello.take() else { return Err("no Vello".into()) };
        let _ = self.gpu.context.flush_and_submit();
        let only = self.only;
        // Of those, the ones not kept
        let mid_at = self.mid_at;
        let within = move |index: usize| only.is_none_or(|(first, last)| index >= first && index <= last) && mid_at.is_none_or(|(_, (from, to))| index < from || index > to);
        let (from_x, from_y) = (left as f64 + phase.0 as f64, top as f64 + phase.1 as f64);
        let mut post = skia_safe::Matrix::translate((-from_x as f32, -from_y as f32));
        post.pre_scale((px, px), None);
        let mut asked = Vec::new();
        let (mut units, mut counts, mut inexact, mut skia_took, mut kinds) = (0, Counts::default(), 0, Duration::ZERO, String::new());
        let level = super::vello::level(px);
        // Of those it draws alone, as hashing them all takes a while
        let stamped_units: Vec<(usize, u64)> = self
            .units_over(reach)
            .filter(|(index, unit)| within(*index) && unit.bounds.width().max(unit.bounds.height()) * px >= 0.5)
            .map(|(index, unit)| (index, self.stamp(unit, self.tree.as_ref().map(|tree| tree.content(unit.place.id)))))
            .collect();
        let stamped = started.elapsed();
        let (mut put_took, mut append_took) = (Duration::ZERO, Duration::ZERO);
        let mut fragments = std::mem::take(&mut self.fragments);
        // Image fills' textures the view draws, by key
        let mut pictures: Vec<(Name, u32)> = Vec::new();
        let mut widths: Vec<(Name, f32)> = Vec::new();
        let (mut reused, mut made_count) = (0, 0);
        let (mut encoding, mut rough) = (Duration::ZERO, false);
        let mut under_area = 0;
        // Blurs, drawn and put in place for the view
        let mut plan = super::vello::Plan::new();
        (plan.fine, plan.coarser) = (self.blur_coarser == 0, self.blur_coarser.saturating_sub(1));
        plan.blur_view = self.blur_view;
        let edge = PATCH_EDGE as f64;
        plan.parts = self.part.iter().flat_map(|(parts, _)| parts).map(|part| vello::kurbo::Rect::new(part.left as f64 - edge, part.top as f64 - edge, part.right as f64 + edge, part.bottom as f64 + edge)).collect();
        plan.page = self.page_color().filter(|_| !self.off_page);
        plan.under = self.page_under(self.units_over(reach).filter(|(index, _)| within(*index)).map(|(_, unit)| unit));
        let whole = vello::kurbo::Rect::new(0.0, 0.0, w as f64, h as f64);
        let part = self.part.clone();
        let near = |unit: &Unit| part.as_ref().is_none_or(|(_, areas)| areas.iter().any(|area| Rect::intersects2(&unit.bounds, area)));
        let encoding_span = super::span::span("encode scene");
        let made_span = super::span::span("make fragments");
        let (scene, failed, fell_back, mut pages) = match self.tree.as_ref() {
            None => (vello::Scene::new(), Some("not a tree".to_string()), 0, Vec::new()),
            Some(tree) => {
                let now = Instant::now();
                let (images, units_all) = (&self.images, &self.units);
                // The units in view, by index, with the fragment each draws,
                // where there's one of use yet
                let mut shown: Vec<(usize, Option<(usize, i32)>)> = Vec::with_capacity(stamped_units.len());
                // Dev tools: the units drawn with the most paths
                let mut biggest: Vec<(u32, u32, u32, Rect)> = Vec::new();
                // Those to encode, by where they're shown, with what stands
                // in past the time to encode: one of a level near, more
                // detailed first, or else one a level coarser, which has less
                // to it, and whether that's encoded already. Or nothing's to
                let mut jobs: Vec<(usize, Option<(usize, i32)>, bool, bool)> = Vec::new();
                let mut stepped_left = STEPPED_MOST;
                let finding = super::span::span("find fragments");
                for &(index, stamp) in &stamped_units {
                    let unit = &units_all[index];
                    let key = (unit.slot, level);
                    if fragments.get(&key).is_some_and(|encoded| usable(encoded, stamp, true, images, tree)) {
                        shown.push((index, Some(key)));
                        continue;
                    }
                    let stepped = |other: i32| fragments.get(&(unit.slot, other))?.made.as_ref().as_ref().ok()?.stepped;
                    let own = budget.and_then(|_| (level - 2..=level + 3).find_map(stepped)).filter(|&bytes| bytes <= stepped_left);
                    stepped_left -= own.unwrap_or(0);
                    let own = own.is_some();
                    let near = budget.filter(|_| !own).and_then(|_| {
                        // Those levels finer than the next only where
                        // they draw little, as zooming out past them
                        // drew far tiles from tens of megabytes of what
                        // a level coarser would make in a few
                        [(level + 1, true), (level + 2, false), (level + 3, false), (level - 1, true), (level - 2, true)]
                            .into_iter()
                            .map(|(other, any)| ((unit.slot, other), any))
                            .find(|(other, any)| {
                                fragments.get(other).is_some_and(|encoded| {
                                    usable(encoded, stamp, false, images, tree) && (*any || matches!(&*encoded.made, Ok(fragment) if fragment.scene.encoding().path_data.len() <= STAND_IN_MOST))
                                })
                            })
                            .map(|(other, _)| other)
                    });
                    let short = fragments.get(&(unit.slot, level - 1)).is_some_and(|encoded| usable(encoded, stamp, true, images, tree));
                    jobs.push((shown.len(), near, short, own));
                    shown.push((index, None));
                }
                // Standing in from the start, those with a fragment to stand
                // in need nothing encoded, nor threads to encode it, which
                // took a millisecond or more to start for each tile
                drop(finding);
                type Done = Vec<(usize, (usize, i32), bool, Option<Result<super::vello::Fragment, String>>)>;
                let mut quick: Done = Vec::new();
                if budget.is_some_and(|budget| budget.is_zero()) {
                    jobs.retain(|&(at, near, short, own)| {
                        if own {
                            return true;
                        }
                        let unit = &units_all[shown[at].0];
                        let key = match (near, short) {
                            (Some(near), _) => near,
                            (None, true) => (unit.slot, level - 1),
                            (None, false) => return true,
                        };
                        quick.push((at, key, true, None));
                        false
                    });
                }
                let drawable = !jobs.is_empty();
                // Encoded by threads at once, each taking the next unit until
                // there are none
                let (paths, begun, next, slice) = (&self.vello_paths, Instant::now(), std::sync::atomic::AtomicUsize::new(0), self.slice);
                let threads = super::cores().saturating_sub(1).clamp(1, super::pool::MOST).min(jobs.len());
                let mut worked: Vec<(Done, i64, usize)> = {
                    let (jobs, shown, next) = (&jobs, &shown, &next);
                    let work = move || {
                                let mut encoder = super::vello::Encoder::worker(tree, images, paths, drawable, w, h);
                                encoder.px = Some(px);
                                let mut done = Vec::new();
                                while let Some(&(at, near, short, own)) = jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                                    #[cfg(test)]
                                    if slice.is_some() && next.load(std::sync::atomic::Ordering::Relaxed) > SLICE_IN_TEST[0].load(std::sync::atomic::Ordering::Relaxed) {
                                        break;
                                    }
                                    if slice.is_some_and(|slice| begun.elapsed() >= slice) {
                                        break;
                                    }
                                    let unit = &units_all[shown[at].0];
                                    let place = &unit.place;
                                    let over = !own && budget.is_some_and(|budget| begun.elapsed() >= budget);
                                    let key = match (over, near) {
                                        (false, _) => (unit.slot, level),
                                        (true, Some(near)) => near,
                                        (true, None) => (unit.slot, level - 1),
                                    };
                                    let made = (!over || (near.is_none() && !short)).then(|| {
                                        let fragment = encoder.fragment(place, (unit.bounds.left, unit.bounds.top), key.1);
                                        match encoder.failed.take() {
                                            Some(why) => Err(why),
                                            None => Ok(fragment),
                                        }
                                    });
                                    done.push((at, key, over, made));
                                }
                                (done, encoder.fell_back, encoder.inexact)
                    };
                    super::pool::run(threads, &work)
                };
                encoding = begun.elapsed();
                drop(made_span);
                let under = self.under_at.map(|at| (vello.kept(0), at));
                let over = self.over_at.map(|at| (vello.kept(1), at));
                let mut mid = mid_at.map(|(at, (_, to))| (vello.kept(2), at, to));
                let mut encoder = super::vello::Encoder::new(tree, images, &self.kit, &mut vello, paths, drawable, &self.gpu.device, &mut self.gpu.context, w, h);
                encoder.coarser = self.image_coarser;
                match under {
                    Some((Some(image), (x, y))) => {
                        under_area = image.width as u64 * image.height as u64;
                        super::vello::put_kept(&mut encoder.scene, &image, x, y, w as u32, h as u32);
                    }
                    Some((None, _)) => encoder.failed = Some("nothing kept under".into()),
                    None => {}
                }
                if let Some((None, _)) = over {
                    encoder.failed = Some("nothing kept over".into());
                }
                if let Some((None, ..)) = mid {
                    encoder.failed = Some("nothing kept between".into());
                }
                reused += shown.len() - jobs.len();
                let finished: usize = worked.iter().map(|(done, ..)| done.len()).sum();
                // Those made are kept for the pass that draws it
                let full = self.slice.is_some() && finished > 0 && self.may_cut && self.pass_began.elapsed() >= pass_begins();
                if finished == jobs.len() && full {
                    self.cut = true;
                    encoder.failed = Some(UNFINISHED.into());
                }
                if finished < jobs.len() {
                    #[cfg(test)]
                    SLICE_IN_TEST[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    encoder.failed = Some(UNFINISHED.into());
                }
                worked.push((quick, 0, 0));
                for (done, fell_back, inexact) in worked {
                    encoder.fell_back += fell_back;
                    encoder.inexact += inexact;
                    for (at, key, was_rough, made) in done {
                        rough |= was_rough;
                        match made {
                            Some(made) => {
                                made_count += 1;
                                fragments.insert(key, Encoded { stamp: stamped_units[at].1, made: Box::new(made), used: now });
                            }
                            None => reused += 1,
                        }
                        shown[at].1 = Some(key);
                    }
                }
                let _placing = super::span::span("place fragments");
                // The clips open around what's placed: units in the same
                // clips, one after the other, are drawn in them as one, as
                // the unit they're split from would be, so they don't show
                // where they meet along its edge
                let mut open: Vec<super::tree::Clip> = Vec::new();
                let view = vello::kurbo::Affine::translate((-from_x, -from_y)) * vello::kurbo::Affine::scale(px as f64);
                // On whole pixels, as Figma's tiles are
                plan.from_page = vello::kurbo::Affine::translate((-from_x.round(), -from_y.round()));
                let clip_to = |scene: &mut vello::Scene, open: &mut Vec<super::tree::Clip>, wanted: &[&super::tree::Clip]| {
                    let same = open.iter().zip(wanted).take_while(|(open, wanted)| *open == **wanted).count();
                    while open.len() > same {
                        scene.pop_layer();
                        open.pop();
                    }
                    for &&(fill, m, alone) in &wanted[same..] {
                        let Some(outline) = tree.outline(fill) else { continue };
                        super::vello::push_clip(scene, &outline, view * super::vello::affine(&m));
                        open.push((fill, m, alone));
                    }
                };
                #[cfg(test)]
                let had = encoder.scene.encoding().path_data.capacity();
                encoder.scene.encoding_mut().reserve(shown.iter().filter_map(|(_, key)| match &*fragments.get(key.as_ref()?)?.made {
                    Ok(fragment) => Some(fragment.scene.encoding()),
                    Err(_) => None,
                }));
                #[cfg(test)]
                SCENES_GREW.fetch_add((encoder.scene.encoding().path_data.capacity() - had) * 4, std::sync::atomic::Ordering::Relaxed);
                for &(index, key) in &shown {
                    if encoder.failed.is_some() {
                        break;
                    }
                    if let Some((Some(image), (x, y), _)) = mid.as_ref().filter(|(_, _, to)| index > *to) {
                        clip_to(&mut encoder.scene, &mut open, &[]);
                        super::vello::put_kept(&mut encoder.scene, image, *x, *y, w as u32, h as u32);
                        mid = None;
                    }
                    let unit = &units_all[index];
                    let place = &unit.place;
                    // As far as it shows: what it's drawn over is cut to its layer
                    #[cfg(test)]
                    let shows = {
                        let from = encoder.drew.len();
                        let [l, t, r, b] = [unit.bounds.left * px - left as f32, unit.bounds.top * px - top as f32, unit.bounds.right * px - left as f32, unit.bounds.bottom * px - top as f32].map(f64::from);
                        move |drew: &mut Vec<(vello::kurbo::Rect, String, u32)>| drew[from..].iter_mut().for_each(|(at, ..)| *at = at.intersect(vello::kurbo::Rect::new(l, t, r, b)))
                    };
                    let Some(key) = key else { continue };
                    let Some(encoded) = fragments.get_mut(&key) else { continue };
                    encoded.used = now;
                    match &mut *encoded.made {
                        Ok(fragment) if !near(unit) && fragment.placed_apart() => encoder.counts += fragment.counts,
                        Ok(fragment) => {
                            let wanted: Vec<&super::tree::Clip> = fragment.cuts.iter().filter_map(|&cut| place.clips.get(cut)).collect();
                            clip_to(&mut encoder.scene, &mut open, &wanted);
                            let at = fragment.at(px, from_x, from_y);
                            let timer = Instant::now();
                            // What Skia draws in it, drawn for the view, asks
                            // about images of its own
                            if let Err(why) = encoder.put(&mut plan, &mut fragment.effects, fragment.scene.encoding_mut(), at, whole, 0) {
                                encoder.failed = Some(why);
                            }
                            #[cfg(test)]
                            shows(&mut encoder.drew);
                            put_took += timer.elapsed();
                            let timer = Instant::now();
                            let unders = only.and(self.unders.get(&index)).map_or(&[][..], Vec::as_slice);
                            let ends = unders.iter().filter(|(clip, ..)| clip.is_none_or(|clip| fragment.cuts.contains(&clip)));
                            let ends = ends.map(|(_, under, m)| super::vello::push_clip(&mut encoder.scene, under, view * super::vello::affine(m))).count();
                            encoder.scene.append(&fragment.scene, Some(at));
                            (0..ends).for_each(|_| encoder.scene.pop_layer());
                            append_took += timer.elapsed();
                            if sizing() {
                                biggest.push((fragment.scene.encoding().path_data.len() as u32, place.id, tree.info(place.id).count, unit.bounds));
                            }
                            pictures.extend(encoder.drawn.drain(..));
                            widths.extend(encoder.shown.drain(..));
                            encoder.counts += fragment.counts;
                            asked.push((unit.slot, unit.bounds, Some(fragment.asked.clone()), std::mem::take(&mut encoder.asked)));
                        }
                        Err(why) => encoder.failed = Some(why.clone()),
                    }
                    units += 1;
                }
                clip_to(&mut encoder.scene, &mut open, &[]);
                if !biggest.is_empty() {
                    biggest.sort_by_key(|(paths, ..)| std::cmp::Reverse(*paths));
                    trace(|| format!("  biggest units: {}", biggest.iter().take(6).map(|(paths, id, count, b)| format!("{id} words={paths} nodes={count} at {:.0},{:.0} {:.0}x{:.0}", b.left, b.top, b.width(), b.height())).collect::<Vec<_>>().join(", ")));
                    let total: u64 = biggest.iter().map(|b| b.0 as u64).sum();
                    trace(|| format!("  biggest of {} words: {}", total, biggest.iter().take(4).map(|b| super::vello::shape_of(tree, b.1, 0).chars().take(400).collect::<String>()).collect::<Vec<_>>().join(" || ")));
                }
                if let Some((Some(image), (x, y), _)) = mid {
                    super::vello::put_kept(&mut encoder.scene, &image, x, y, w as u32, h as u32);
                }
                if let Some((Some(image), (x, y))) = over {
                    under_area += image.width as u64 * image.height as u64;
                    super::vello::put_kept(&mut encoder.scene, &image, x, y, w as u32, h as u32);
                }
                counts += encoder.counts;
                self.coarse.0 = std::mem::take(&mut encoder.coarse);
                #[cfg(test)]
                {
                    self.images_drew = std::mem::take(&mut encoder.drew);
                }
                inexact = encoder.inexact;
                skia_took = encoder.skia_took;
                kinds = format!("{:?}", encoder.kinds);
                (std::mem::take(&mut encoder.scene), encoder.failed.take(), encoder.fell_back, encoder.take_pages())
            }
        };
        // Let go of on another thread, as a zoom leaves thousands
        // unused at once, which took hundreds of milliseconds to free
        let let_go = super::span::span("let go of fragments");
        // A few times a second, as looking over tens of thousands took a
        // millisecond or more of each tile
        if self.swept.elapsed() >= FRAGMENTS_KEPT / 8 {
            self.swept = Instant::now();
            let since = self.swept.checked_sub(FRAGMENTS_KEPT);
            #[cfg(test)]
            let since = since.filter(|_| !FRAGMENTS_STAY.load(std::sync::atomic::Ordering::Relaxed));
            let gone: Vec<Encoded> = fragments.extract_if(|_, encoded| since.is_some_and(|since| encoded.used <= since)).map(|(_, encoded)| encoded).collect();
            if gone.len() > 64 {
                super::pool::later(move || drop(gone));
            }
        }
        drop(let_go);
        self.fragments = fragments;
        drop(encoding_span);
        let encoded = started.elapsed();
        let mut steps = Vec::new();
        let mut step = Instant::now();
        let mut lap = |steps: &mut Vec<f64>| {
            steps.push((step.elapsed().as_secs_f64() * 10000.0).round() / 10.0);
            step = Instant::now();
        };
        let used_pages = pages.len();
        for page in &mut pages {
            self.gpu.flush(page);
        }
        drop(pages);
        lap(&mut steps);
        self.fine_glass = plan.drew_fine;
        if let Some(why) = failed {
            vello.spare = scene;
            self.vello = Some(vello);
            return Err(why);
        }
        pictures.sort_unstable();
        pictures.dedup();
        // Past what Vello's atlas holds, it'd draw from where other images are
        let area = vello.atlas_area(&pictures, used_pages) + under_area + plan.patterns_area;
        self.atlas_used = area;
        #[cfg(test)]
        ATLAS_IN_TEST[1].fetch_max(area, std::sync::atomic::Ordering::Relaxed);
        if area > atlas_most() {
            vello.spare = scene;
            self.vello = Some(vello);
            return Err(format!("images need {}M px of Vello's atlas", area >> 20));
        }
        lap(&mut steps);
        {
            let _span = super::span::span("skia submit");
            let _ = self.gpu.context.flush_and_submit();
        }
        lap(&mut steps);
        let blurs = plan.len();
        self.blur_rows = plan.blur_rows();
        let (paths, clips) = (scene.encoding().n_paths, scene.encoding().n_clips);
        let scene_mb = {
            use std::mem::size_of_val as size;
            let e = scene.encoding();
            (size(&e.path_tags[..]) + size(&e.path_data[..]) + size(&e.draw_tags[..]) + size(&e.draw_data[..]) + size(&e.transforms[..]) + size(&e.styles[..])) as f64 / 1048576.0
        };
        // Tiles further out than the coarse level take several times what
        // the view does, all there is drawn small
        let patched = part.is_some();
        let mut parts = [[0; 4]; PARTS];
        for (at, part) in parts.iter_mut().zip(part.iter().flat_map(|(parts, _)| parts)) {
            *at = [part.left, part.top, part.right, part.bottom].map(|at| (at / PART) as u8);
        }
        let kept = super::vello::Kept { one_off: px < coarse(self.zoom.0), parts, ..super::vello::Kept::NOT };
        #[cfg(test)]
        for (count, more) in WORK.iter().zip([made_count, units, (w * h) as usize]) {
            count.fetch_add(more, std::sync::atomic::Ordering::Relaxed);
        }
        let rendered = vello.render(&self.gpu.device, &self.gpu.queue, &scene, w, h, used_pages, &pictures, &plan, kept);
        // Coarse tiles under the view draw most of the file, small
        let near_zoom = (px.max(1e-6) / self.zoom.0.max(1e-6)).log2().abs() < 1.0;
        let seen = self.view.as_ref().map(|view| Rect::from_xywh(view.x as f32, view.y as f32, view.w as f32, view.h as f32)).filter(|_| near_zoom);
        let now = Instant::now();
        for (key, width) in widths {
            let widest = noted(&mut self.vello_shown, &key, || 0.0);
            *widest = widest.max(width);
        }
        lap(&mut steps);
        drop(plan);
        vello.spare = scene;
        {
            let _span = super::span::span("keep pictures");
            vello.keep_pictures(&self.images, 0);
            self.vello_paths.prune();
        }
        lap(&mut steps);
        self.vello = Some(vello);
        let out = rendered.map_err(|error| {
            log::warn!("native renderer: Vello: {error}");
            error
        })?;
        let vello_took = started.elapsed() - encoded;
        // What Vello drew, unpremultiplied, copied into a texture of the
        // kind the present thread shows
        let tex = if !copy { out } else { self.vello_copy(&out, w, h)? };
        let asked_span = super::span::span("units asked");
        self.lacking.clear();
        // One yet to come is asked for once, as wide as any of them needs it
        let mut widest: HashMap<&str, f64> = HashMap::default();
        for (key, width) in asked.iter().flat_map(|(_, _, kept, drawn)| kept.as_deref().into_iter().chain([drawn])).flat_map(|asked| &asked.missing) {
            let wide = widest.entry(key).or_default();
            *wide = wide.max(*width);
        }
        let centre = seen.map(|seen| (seen.center_x(), seen.center_y()));
        // Zooming, those drawn sharper only in tiles around the view
        // are asked for once they're in it: zooming in, they leave it,
        // and zoomed out they show smaller, and were had at full size
        // for nothing, hundreds of MB over many images
        let zooming = !SETTLE.saturating_sub(self.zoom.1.elapsed()).is_zero();
        let in_view = self.view.as_ref().map(|view| Rect::from_xywh(view.x as f32, view.y as f32, view.w as f32, view.h as f32));
        let smaller_left = self.smaller_left();
        // As wide as at the view's zoom, as tiles a level up draw it
        // twice as wide
        let to_view = self.zoom.0 as f64 / px.max(1e-6) as f64;
        // What the zoom nearest the view's drew it with is what it
        // needs: tiles far out leave things out, and would have what's
        // in view let go and had again over and over
        let zoom = self.zoom.0;
        let off = |at: f32| (at.max(1e-6) / zoom.max(1e-6)).log2().abs();
        // Where each image's drawn in a unit, each place apart, as an
        // image used across a frame would span it, and as wide as it needs
        // each. Used again for the next unit, as far out there are hundreds
        // of an image or two each to a tile
        let mut placed: Few<(Rect, Vec<Rect>)> = Few::default();
        let mut uses: Few<f64> = Few::default();
        for (unit, bounds, kept, drawn) in &asked {
            let (unit, bounds) = (*unit, *bounds);
            // As it was encoded, then what's drawn in it for the view
            let parts = || kept.as_deref().into_iter().chain([drawn]);
            let missing = || parts().flat_map(|asked| &asked.missing);
            let sharper = || parts().flat_map(|asked| &asked.sharper);
            let used = || parts().flat_map(|asked| &asked.used);
            let images = || missing().chain(sharper());
            fn name(of: &(Name, f64)) -> &Name {
                &of.0
            }
            placed.clear();
            for (key, at) in parts().flat_map(|asked| &asked.places) {
                match placed.get_mut(key) {
                    None => placed.push(key, (*at, Vec::new())),
                    Some((first, more)) if first != at && !more.contains(at) => more.push(*at),
                    Some(_) => {}
                }
            }
            // The whole unit for those drawn without a place, as effects
            let nearest = |key: &Name| {
                let Some((first, more)) = placed.get(key) else { return bounds };
                let off = |at: &Rect| centre.map_or(0.0, |(x, y)| (at.center_x() - x).hypot(at.center_y() - y));
                more.iter().fold(*first, |best, at| if off(at) < off(&best) { *at } else { best })
            };
            let missing_count = missing().count();
            for (index, image) in images().enumerate() {
                let at = nearest(&image.0);
                if zooming && index >= missing_count && in_view.is_some_and(|view| !Rect::intersects2(&at, &view)) {
                    continue;
                }
                // Nor those let go of out of view that only show outside what
                // was drawn, as a large frame is encoded further than that.
                // They're asked for once a tile they're in is drawn
                let is_out = || placed.get(&image.0).is_some_and(|(first, more)| [first].into_iter().chain(more).all(|at| !Rect::intersects2(at, &reach)));
                if index >= missing_count && self.unseen_gone.contains(&*image.0) && is_out() {
                    continue;
                }
                match widest.get(&*image.0).filter(|wide| **wide > image.1) {
                    Some(&wide) => self.ask(&[(image.0.clone(), wide)], Some(at)),
                    None => self.ask(std::slice::from_ref(image), Some(at)),
                }
            }
            self.lacking.extend(parts().flat_map(|asked| &asked.anywhere).filter(|key| !key.starts_with(EFFECT)).map(|key| (key.to_string(), bounds)));
            for key in images().map(name) {
                if !key.starts_with(EFFECT) {
                    match placed.get(key) {
                        None => self.lacking.push((key.to_string(), bounds)),
                        Some((first, more)) => self.lacking.extend([first].into_iter().chain(more).map(|at| (key.to_string(), *at))),
                    }
                }
            }
            if missing_count > 0 {
                self.wait_for(missing().map(|image| &*image.0), bounds);
            }
            self.drew_with(used().map(|image| &*image.0), unit, DREW_WHOLE);
            self.drew_with(sharper().map(name).chain(parts().flat_map(|asked| &asked.finer)).map(|key| &**key), unit, (px, px));
            self.drew_with(missing().map(|image| &*image.0), unit, ANY_ZOOM);
            uses.clear();
            for (key, width) in used().chain(images()) {
                match uses.get_mut(key) {
                    Some(widest) => *widest = widest.max(*width),
                    None => uses.push(key, width.max(0.0)),
                }
            }
            // What's not in the part drawn asks for less than all of it does
            if let Some((_, had)) = self.vello_uses.get(&unit).filter(|(was, _)| patched && *was == px) {
                for (key, width, _) in had {
                    if let Some(widest) = uses.get_mut(key) {
                        *widest = widest.max(*width);
                    }
                }
            }
            let places = |key: &Name| {
                let (first, more) = placed.get(key).map_or((&bounds, &[][..]), |(first, more)| (first, &more[..]));
                [first].into_iter().chain(more).copied()
            };
            // Figma sends a node again as another while a file loads, and
            // till the new one's drawn nothing alive uses what the old drew
            // with, a stand-in for its custom effects among them
            for (key, width) in uses.iter() {
                if smaller_left && !self.drawn_since.contains(&***key) {
                    self.drawn_since.insert(key.to_string());
                }
                if seen.is_some_and(|seen| places(key).any(|at| Rect::intersects2(&at, &seen))) {
                    let width = width * to_view;
                    // The widest over the last `IN_VIEW`, from when that was
                    // drawn: kept from when it was last drawn at any width,
                    // it never lessened while in view, so far out after
                    // zooming in images were all kept as big as close up
                    let (widest, when) = noted(&mut self.vello_in_view, key, || (0.0, now));
                    if width as f32 >= *widest || when.elapsed() >= IN_VIEW {
                        *widest = width as f32;
                        *when = now;
                    }
                }
            }
            let (was, noted) = self.vello_uses.entry(unit).or_insert_with(|| (px, Vec::new()));
            if off(px) <= off(*was) + 0.01 {
                *was = px;
                noted.clear();
                noted.extend(uses.iter().flat_map(|(key, width)| places(key).map(move |at| ((*key).clone(), *width, at))));
            }
        }
        drop(asked_span);
        #[cfg(test)]
        std::thread::sleep(Duration::from_millis(VELLO_PACE.load(std::sync::atomic::Ordering::Relaxed)) / 2);
        let stats = format!(
            "{w}x{h} units={units} reused={reused} made={made_count} rough={rough} encoding={encoding:.1?} scene={scene_mb:.1}MB paths={} clips={} kinds={:?} sizes={:?} times={:?} blurs={blurs} inexact={inexact} pages={used_pages} fell_back={}k px encoded={:.1}ms (stamps {:.1} put {:.1} append {:.1}) skia={:.1}ms vello_cpu={:.1}ms (blurs {:.1}ms) vello={:.1}ms steps={steps:?} atlas={}k {}",
            paths,
            clips,
            super::vello::KINDS.iter().map(|n| n.swap(0, std::sync::atomic::Ordering::Relaxed)).collect::<Vec<_>>(),
            {
                let mut layers: Vec<(u32, u64)> = super::vello::LAYERS.lock().unwrap().take().unwrap_or_default().into_iter().collect();
                layers.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
                (super::vello::SIZES.iter().map(|n| n.swap(0, std::sync::atomic::Ordering::Relaxed)).collect::<Vec<_>>(), layers)
            },
            super::vello::TIMES.iter().map(|n| (n.swap(0, std::sync::atomic::Ordering::Relaxed) / 100_000) as f64 / 10.0).collect::<Vec<_>>(),
            fell_back / 1000,
            encoded.as_secs_f64() * 1000.0,
            stamped.as_secs_f64() * 1000.0,
            put_took.as_secs_f64() * 1000.0,
            append_took.as_secs_f64() * 1000.0,
            skia_took.as_secs_f64() * 1000.0,
            self.vello.as_ref().map_or(0.0, |vello| vello.took.as_secs_f64() * 1000.0),
            self.vello.as_ref().map_or(0.0, |vello| vello.took_blurs.as_secs_f64() * 1000.0),
            vello_took.as_secs_f64() * 1000.0,
            area >> 10,
            kinds.replace('"', "")
        );
        Ok((tex, counts, stats, rough))
    }

    /// Draws the whole view, (`ox`, `oy`) its corner and `width` by `height`
    /// its size in pixels at `px` a unit, with a margin for background blurs
    /// near its edges to see what they blur, for frames where tiles of the
    /// zoom aren't drawn or up to date
    fn draw_whole(&mut self, ox: i32, oy: i32, width: i32, height: i32, px: f32, quick: bool) {
        let _span = super::span::span("draw whole");
        if quick && self.tree.is_some() && self.vello_ready() && self.draw_whole_vello(ox, oy, width, height, px) {
            return;
        }
        trace(|| format!("  Skia drew the whole view px={px:.4}: quick {quick}, Vello there {}, too big before {}", self.vello.is_some(), self.too_big()));
        // What Vello drew before is shown before what Skia draws now
        self.settle_unchecked();
        let _purpose = super::gpu_census::purpose("whole");
        let started = Instant::now();
        let at = (ox, oy, px.to_bits());
        self.rasters_made = 0;
        // Over where the view is headed too, as it's shown a frame or two
        // after it's drawn
        // As far as it'll be till the next is drawn and shown, which is
        // started before the view leaves this
        let lag = (self.whole_took.as_secs_f64() + 0.03).min(0.12) * 2.0;
        let area = self.ahead(Rect::from_xywh(ox as f32 / px, oy as f32 / px, width as f32 / px, height as f32 / px), lag);
        // With a little more, for the view to move into before another's
        // drawn
        let area = if quick { area.with_outset((area.width() / 16.0, area.height() / 16.0)) } else { area };
        // While the zoom changes, drawn at the half octave at or above it,
        // which frames scale to the view: Skia keeps what it
        // works out for a scale, path masks and glyphs, for the next frame
        // at it, and the view's drawn again only once it leaves what's drawn
        let px = if quick && !SETTLE.saturating_sub(self.zoom.1.elapsed()).is_zero() { half_octave(px) } else { px };
        let (ox, oy, width, height) = {
            let (left, top) = ((area.left * px).floor() as i32, (area.top * px).floor() as i32);
            // In steps, so the texture of one is used again for the next
            let step = |size: i32| (size + 127) / 128 * 128;
            (left, top, step((area.right * px).ceil() as i32 - left), step((area.bottom * px).ceil() as i32 - top))
        };
        let view_area = Rect::from_xywh(ox as f32 / px, oy as f32 / px, width as f32 / px, height as f32 / px);
        let mut pictures = Vec::new();
        let mut counts = Counts::default();
        let (mut thumbs_took, mut drawn_took, mut slowest) = (Duration::ZERO, Duration::ZERO, (Duration::ZERO, 0));
        if quick {
            self.thumb_deadline = Some(Instant::now() + THUMB_TIME);
        }
        for unit in 0..self.units.len() {
            let bounds = self.units[unit].bounds;
            if !Rect::intersects2(&bounds, &view_area) {
                continue;
            }
            if bounds.width().max(bounds.height()) * px < 0.5 {
                continue;
            }
            if quick {
                let at = Instant::now();
                let thumb = self.thumb(unit, px);
                let took = at.elapsed();
                thumbs_took += took;
                if took > slowest.0 {
                    slowest = (took, unit);
                }
                if let Some((drawn, drawn_counts)) = thumb {
                    counts += drawn_counts;
                    pictures.push(drawn);
                    continue;
                }
                // Without its thumb yet, it's drawn as it is
                self.thumb_later = false;
            }
            let at = Instant::now();
            let level = self.level(&self.units[unit], px, false);
            if let Some((drawn, drawn_counts)) = self.drawn(unit, level, true, px, ((0.0, 0.0), 1.0)) {
                counts += drawn_counts;
                pictures.push(drawn);
            }
            let took = at.elapsed();
            drawn_took += took;
            if took > slowest.0 {
                slowest = (took, unit);
            }
        }
        let pictures = self.unpage(pictures);
        let start = Instant::now();
        let before = if tracing() { gpu_counters() } else { [0.0; 6] };
        let Some(tex) = self.tex(width, height) else {
            return;
        };
        let backend = tex.backend();
        let Some(mut surface) = self.target(&tex) else {
            return;
        };
        let recorded = start - started;
        let canvas = surface.canvas();
        canvas.clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
        play(canvas, &pictures, (-ox as f32, -oy as f32), px);
        let played = start.elapsed();
        // The GPU draws it while what's next is made ready, and it's shown
        // once the GPU's done, what's shown now till then
        let image = self.finish(&backend, false);
        drop(surface);
        if image.is_none() {
            return;
        }
        let fence = self.gpu.signal();
        let vram = if tracing() { self.gpu.used() >> 20 } else { 0 };
        trace(|| {
            format!(
                "  whole px={px:.3} pictures={} thumbs={} made={} derived={} cleared={} thumbs_took={:.1}ms drawn_took={:.1}ms slowest={:.1}ms:{} recorded={:.1}ms played={:.1}ms {:.1}ms vram={vram} gpu={}",
                pictures.len(),
                pictures.iter().filter(|item| matches!(item, Drawn::Thumb(..))).count(),
                std::mem::take(&mut self.thumbs_made),
                std::mem::take(&mut self.thumbs_derived),
                std::mem::take(&mut self.pages_cleared),
                thumbs_took.as_secs_f64() * 1000.0,
                drawn_took.as_secs_f64() * 1000.0,
                slowest.0.as_secs_f64() * 1000.0,
                self.units.get(slowest.1).map(|unit| format!("{}x{}{}", (unit.bounds.width() * px) as i32, (unit.bounds.height() * px) as i32, if unit.alone { "" } else { "+under" })).unwrap_or_default(),
                recorded.as_secs_f64() * 1000.0,
                played.as_secs_f64() * 1000.0,
                start.elapsed().as_secs_f64() * 1000.0,
                {
                    let after = gpu_counters();
                    let [made, made_ms, programs, programs_ms, ..] = std::array::from_fn::<f64, 6, _>(|i| after[i] - before[i]);
                    let usage = self.gpu.context.resource_cache_usage();
                    let purgeable = self.gpu.context.resource_cache_purgeable_bytes();
                    format!(
                        "cache={}MB/{} purgeable={}MB made={made}/{made_ms:.1} programs={programs}/{programs_ms:.1} {}",
                        usage.resource_bytes >> 20,
                        usage.resource_count,
                        purgeable >> 20,
                        super::committed::take_kinds()
                    )
                }
            )
        });
        self.hand_whole(Layer { tex, x: ox, y: oy, phase: (0.0, 0.0), px, counts, kind: LayerKind::Whole, drawn: 0, dirt: Vec::new(), edits: None, photos: None }, fence, at, false, false, self.seq);
        self.whole_took = started.elapsed();
        stats().lock().unwrap().whole_ms = self.whole_took.as_secs_f64() * 1000.0;
        self.drew = true;
    }

    /// Whether a view was too big for Vello's buffers a moment ago
    fn too_big(&self) -> bool {
        self.vello_too_big.is_some_and(|at| at.elapsed() < TOO_BIG_FOR)
    }

    /// How long ago the last edit was
    fn since_edit(&self) -> Duration {
        #[cfg(test)]
        if EDITS_LAST.lock().unwrap().is_some_and(|from| self.edited >= from) {
            return Duration::ZERO;
        }
        self.edited.elapsed()
    }

    /// The whole view's last drawing still on the GPU
    fn whole_busy(&self) -> bool {
        self.whole.as_ref().is_some_and(|whole| whole.fence > self.gpu.passed())
    }

    /// Makes `layer`, which the GPU draws till `fence` passes, the whole
    /// view of `at`
    fn hand_whole(&mut self, mut layer: Layer, fence: u64, at: (i32, i32, u32), rough: bool, vello: bool, seq: u64) {
        let _span = super::span::span("hand whole");
        self.serial += 1;
        let serial = self.serial;
        layer.drawn = serial;
        let mut older = None;
        let old = match self.whole.as_mut() {
            Some(whole) => {
                let mut old = std::mem::replace(&mut whole.layer, layer);
                old.photos = Some(whole.came);
                // Kept as the last whole view, it's retired once that lets
                // go of it, not now as well
                let old = if whole.is_right() {
                    older = self.last_whole.replace(old);
                    None
                } else {
                    Some(old)
                };
                whole.fence = fence;
                whole.serial = serial;
                whole.at = at;
                whole.stale = false;
                whole.patch.clear();
                whole.soft.clear();
                (whole.rough, whole.vello, whole.seq, whole.came) = (rough, vello, seq, self.arrivals);
                whole.blurry.clear();
                old
            }
            None => {
                self.whole = Some(Whole { layer, at, stale: false, patch: Vec::new(), soft: Vec::new(), fence, serial, rough, vello, seq, came: self.arrivals, blurry: Vec::new() });
                None
            }
        };
        if let Some(older) = older {
            self.retire(older.tex);
        }
        if let Some(old) = old {
            self.retire(old.tex);
        }
    }

    /// Tiles of the whole view's zoom under it, compared with it: drawn
    /// afresh at rest, it's what they should show. One that came out
    /// otherwise, as where its images went missing unnoticed, would show
    /// that each time the view moves, so is drawn again, and traced with
    /// how it was drawn
    fn verify_tiles(&mut self) {
        let _span = super::span::span("verify tiles");
        // Compared at half size, each pixel the average of 4, block by
        // block, so the fraction of a pixel the whole view's drawn at
        // makes no difference
        const BLOCK: usize = 16;
        const DIFFERENT: u32 = 24;
        let Some(whole) = self.whole.as_ref().filter(|whole| whole.is_done() && !whole.rough) else {
            return;
        };
        let (tex, wx, wy, pxb) = (whole.layer.tex.clone(), whole.layer.x, whole.layer.y, whole.layer.px.to_bits());
        let (w, h) = (tex.width / 2, tex.height / 2);
        let under = |key: &TileKey| key.x * TILE < wx + tex.width && (key.x + 1) * TILE > wx && key.y * TILE < wy + tex.height && (key.y + 1) * TILE > wy;
        let keys: Vec<TileKey> = self.tiles.iter().filter(|(key, tile)| key.px == pxb && !tile.stale && !tile.draft && under(key)).map(|(key, _)| *key).collect();
        if keys.is_empty() || w < BLOCK as i32 || h < BLOCK as i32 {
            return;
        }
        let started = Instant::now();
        let Some(whole_image) = gpu::images::borrow_texture_from(&mut self.gpu.context, &tex.backend(), SurfaceOrigin::TopLeft, ColorType::RGBA8888, AlphaType::Premul, None) else {
            return;
        };
        let Some(mut surface) = self.gpu.own_surface(w, h, 1) else {
            return;
        };
        let info = ImageInfo::new((w, h), ColorType::RGBA8888, AlphaType::Premul, None);
        let sampling = SamplingOptions::new(FilterMode::Linear, MipmapMode::None);
        let mut paint = Paint::default();
        paint.set_blend_mode(skia_safe::BlendMode::Src);
        let read = |surface: &mut Surface| {
            let mut pixels = vec![0u8; (w * h * 4) as usize];
            surface.read_pixels(&info, &mut pixels, (w * 4) as usize, (0, 0)).then_some(pixels)
        };
        surface.canvas().clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
        surface.canvas().draw_image_rect_with_sampling_options(&whole_image, None, Rect::from_wh(w as f32, h as f32), sampling, &paint);
        let Some(expected) = read(&mut surface) else { return };
        surface.canvas().clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
        for key in &keys {
            let at = Rect::from_xywh((key.x * TILE - wx) as f32 / 2.0, (key.y * TILE - wy) as f32 / 2.0, (TILE / 2) as f32, (TILE / 2) as f32);
            surface.canvas().draw_image_rect_with_sampling_options(&self.tiles[key].image, None, at, sampling, &paint);
        }
        let Some(drawn) = read(&mut surface) else { return };
        let (w, h) = (w as usize, h as usize);
        let mut redraw = Vec::new();
        for key in keys {
            // Blocks wholly inside both the tile and the view
            let (left, top) = ((key.x * TILE - wx) / 2, (key.y * TILE - wy) / 2);
            let (x0, y0) = (left.max(0) as usize, top.max(0) as usize);
            let (x1, y1) = (((left + TILE / 2) as usize).min(w), ((top + TILE / 2) as usize).min(h));
            let mut worst = (0, 0, 0);
            for by in (y0..y1.saturating_sub(BLOCK - 1)).step_by(BLOCK) {
                for bx in (x0..x1.saturating_sub(BLOCK - 1)).step_by(BLOCK) {
                    let mut sum = 0u32;
                    for y in by..by + BLOCK {
                        let row = (y * w + bx) * 4;
                        for i in row..row + BLOCK * 4 {
                            sum += expected[i].abs_diff(drawn[i]) as u32;
                        }
                    }
                    let mean = sum / (BLOCK * BLOCK * 4) as u32;
                    if mean > worst.0 {
                        worst = (mean, bx * 2, by * 2);
                    }
                }
            }
            if worst.0 > DIFFERENT {
                redraw.push((key, worst));
            }
        }
        for (key, (mean, x, y)) in redraw {
            let times = self.mismatched.entry(key).or_default();
            *times += 1;
            let times = *times;
            let Some(tile) = self.tiles.get_mut(&key) else { continue };
            trace(|| {
                format!(
                    "  tile {},{} px={:.4} differs from the whole view by {mean} at {x},{y} of it, drawn by {} exact={}, {}",
                    key.x,
                    key.y,
                    key.px(),
                    if tile.vello { "Vello" } else { "Skia" },
                    tile.exact,
                    if times > 2 { "left as it is, as drawing it again didn't help" } else { "drawn again" }
                )
            });
            // Drawn again twice and still otherwise, it's how the two draw
            // differently, not what was missing, so is left
            if times <= 2 {
                tile.stale = true;
                tile.dirt = vec![key.area()];
                self.dirty = true;
                self.edits += 1;
            }
        }
        trace(|| format!("  verified tiles {:.1}ms", started.elapsed().as_secs_f64() * 1000.0));
    }

    fn retire_whole(&mut self, whole: Whole) {
        self.retire(whole.layer.tex);
        self.drop_last_whole();
    }

    fn drop_last_whole(&mut self) {
        if let Some(last) = self.last_whole.take() {
            self.retire(last.tex);
        }
    }

    /// Draws again where things changed in the whole view: in place if the
    /// present thread doesn't have it, otherwise onto a copy, as snapshots
    /// handed over never change
    fn patch_whole(&mut self) {
        let _span = super::span::span("patch whole");
        let _purpose = super::gpu_census::purpose("whole");
        let started = Instant::now();
        let Some(whole) = self.whole.as_mut() else {
            return;
        };
        let areas = whole.due();
        // With too many to draw apart, all of it's drawn again, over what
        // there is of it where that's right
        if areas.len() > PATCHES && whole.is_right() {
            let (at, width, height) = (whole.at, whole.layer.tex.width, whole.layer.tex.height);
            self.draw_whole(at.0, at.1, width, height, f32::from_bits(at.2), true);
            return;
        }
        whole.patch.clear();
        whole.soft.clear();
        let by_vello = whole.vello;
        trace(|| format!("  Skia drew over parts of the whole view, Vello's {by_vello}"));
        let (tex, x, y, px, phase) = (whole.layer.tex.clone(), whole.layer.x, whole.layer.y, whole.layer.px, whole.layer.phase);
        let (width, height) = (tex.width, tex.height);
        if areas.len() > PATCHES {
            whole.stale = true;
            return;
        }
        let texture = skia_safe::IRect::from_xywh(x, y, width, height);
        let mut rects: Vec<skia_safe::IRect> = areas.iter().filter_map(|area| skia_safe::IRect::intersect(&reach_of(area, (x, y), phase, px).with_offset((x, y)), &texture)).collect();
        if rects.is_empty() {
            return;
        }
        // Areas mostly over each other are drawn as one. Each is a plain
        // rect clip, which the GPU does with a scissor, where a region of
        // them would take a mask the size of the view each time
        let size = |rect: &skia_safe::IRect| rect.width() as i64 * rect.height() as i64;
        'merge: loop {
            for i in 0..rects.len() {
                for j in i + 1..rects.len() {
                    let (a, b) = (rects[i], rects[j]);
                    let both = skia_safe::IRect::from_ltrb(a.left.min(b.left), a.top.min(b.top), a.right.max(b.right), a.bottom.max(b.bottom));
                    if size(&both) * 4 <= (size(&rects[i]) + size(&rects[j])) * 5 {
                        rects[i] = both;
                        rects.swap_remove(j);
                        continue 'merge;
                    }
                }
            }
            break;
        }
        // Units in what's drawn again, not all between, as each is cleared
        // first: all in it, not only those near what changed
        let near: Vec<Rect> = rects.iter().map(|rect| Rect::from_ltrb(rect.left as f32 / px, rect.top as f32 / px, rect.right as f32 / px, rect.bottom as f32 / px).with_outset((1.0 / px, 1.0 / px))).collect();
        let under: Vec<usize> = (0..self.units.len())
            .filter(|&unit| {
                let bounds = self.units[unit].bounds;
                bounds.width().max(bounds.height()) * px >= 0.5 && near.iter().any(|area| Rect::intersects2(&bounds, area))
            })
            .collect();
        // So many it'd take a while: the whole view's drawn again from
        // thumbs instead
        if under.len() > PATCH_UNITS {
            if let Some(whole) = self.whole.as_mut() {
                whole.stale = true;
            }
            trace(|| format!("  patch of {} units drawn from thumbs instead", under.len()));
            return;
        }
        // Rasters of units that change each frame would be made each frame
        self.rasters_made = RASTERS_A_DRAW;
        let mut recorded = 0usize;
        let mut pictures: Vec<(Rect, Drawn)> = Vec::new();
        for unit in under {
            let level = self.level(&self.units[unit], px, self.units[unit].custom);
            if !self.pictures.contains_key(&(self.units[unit].slot, level, true)) {
                recorded += 1;
            }
            if let Some((drawn, _)) = self.drawn(unit, level, true, px, ((0.0, 0.0), 1.0)) {
                pictures.push((self.units[unit].bounds, drawn));
            }
        }
        let passes: Vec<(skia_safe::IRect, Vec<Drawn>)> = rects
            .iter()
            .map(|rect| {
                let area = Rect::from_ltrb(rect.left as f32 / px, rect.top as f32 / px, rect.right as f32 / px, rect.bottom as f32 / px).with_outset((1.0 / px, 1.0 / px));
                (*rect, pictures.iter().filter(|(bounds, _)| Rect::intersects2(bounds, &area)).map(|(_, drawn)| drawn.clone()).collect())
            })
            .collect();
        let record = started.elapsed();
        // This one and the whole view's own
        let in_place = Arc::strong_count(&tex) == 2;
        let target = if in_place { Some(tex.clone()) } else { self.tex(width, height) };
        let surface = target.clone().and_then(|target| self.target(&target));
        let previous = if in_place {
            None
        } else {
            gpu::images::borrow_texture_from(&mut self.gpu.context, &tex.backend(), SurfaceOrigin::TopLeft, ColorType::RGBA8888, AlphaType::Premul, None)
        };
        let surface = surface.filter(|_| in_place || previous.is_some());
        let (Some(target), Some(mut surface)) = (target, surface) else {
            // Left as it was, so drawn again whole
            if let Some(whole) = self.whole.as_mut() {
                whole.stale = true;
            }
            return;
        };
        let backend = target.backend();
        let canvas = surface.canvas();
        if let Some(previous) = &previous {
            let mut copy = Paint::default();
            copy.set_blend_mode(skia_safe::BlendMode::Src);
            canvas.draw_image(previous, (0, 0), Some(&copy));
        }
        for (rect, drawn) in &passes {
            canvas.save();
            canvas.clip_irect(rect.with_offset((-x, -y)), skia_safe::ClipOp::Intersect);
            canvas.clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
            play(canvas, drawn, (-x as f32, -y as f32), px);
            canvas.restore();
        }
        let played = started.elapsed();
        let image = self.finish(&backend, false);
        drop(surface);
        drop(previous);
        let fence = self.gpu.signal();
        self.serial += 1;
        let serial = self.serial;
        let mut replaced = None;
        if let Some(whole) = self.whole.as_mut() {
            whole.fence = fence;
            whole.serial = serial;
            whole.came = self.arrivals;
            whole.layer.drawn = serial;
            whole.stale |= image.is_none();
            if !in_place {
                replaced = Some(std::mem::replace(&mut whole.layer.tex, target));
            }
        }
        if let Some(replaced) = replaced {
            self.retire(replaced);
        }
        trace(|| {
            format!(
                "  patch areas={} passes={} pictures={} recorded={recorded} {:.1}ms played={:.1}ms {:.1}ms",
                areas.len(),
                passes.len(),
                pictures.len(),
                record.as_secs_f64() * 1000.0,
                played.as_secs_f64() * 1000.0,
                started.elapsed().as_secs_f64() * 1000.0
            )
        });
        self.drew = true;
    }

    fn drop_strata(&mut self) {
        if self.strata.take().is_some() {
            if let Some(vello) = self.vello.as_mut() {
                vello.drop_kept();
            }
        }
    }

    /// `areas`, in units, as rects of the whole view at (`x`, `y`), `phase`
    /// and `px`, `width` by `height`, each over all it leaves out of date
    /// (see `reach_of`), snapped to `PATCH_GRID` and those mostly over each
    /// other made one
    fn patch_rects(areas: &[Rect], at: (i32, i32, (f32, f32), f32), width: i32, height: i32) -> Vec<skia_safe::IRect> {
        // Many, by the tiles' squares they're in first, as looking at each
        // two of thousands took a tenth of a second a frame
        let mut rects = match areas.len() > MERGED_MOST {
            true => Self::patch_cells(areas, at, width, height),
            false => Self::patch_snapped(areas, at, width, height),
        };
        #[cfg(test)]
        WORK[5].fetch_add(rects.len(), std::sync::atomic::Ordering::Relaxed);
        let size = |rect: &skia_safe::IRect| rect.width() as i64 * rect.height() as i64;
        'merge: loop {
            for i in 0..rects.len() {
                for j in i + 1..rects.len() {
                    let (a, b) = (rects[i], rects[j]);
                    let both = skia_safe::IRect::from_ltrb(a.left.min(b.left), a.top.min(b.top), a.right.max(b.right), a.bottom.max(b.bottom));
                    if size(&both) * 4 <= (size(&a) + size(&b)) * 5 {
                        rects[i] = both;
                        rects.swap_remove(j);
                        continue 'merge;
                    }
                }
            }
            break;
        }
        rects
    }

    /// Where `areas` reach in the view, in device pixels, on the grid
    /// patches are drawn on
    fn patch_snapped(areas: &[Rect], (x, y, phase, px): (i32, i32, (f32, f32), f32), width: i32, height: i32) -> Vec<skia_safe::IRect> {
        let snap = |at: i32, down: bool| if down { at.div_euclid(PATCH_GRID) * PATCH_GRID } else { (at + PATCH_GRID - 1).div_euclid(PATCH_GRID) * PATCH_GRID };
        let mut rects: Vec<skia_safe::IRect> = Vec::new();
        for area in areas {
            let device = reach_of(area, (x, y), phase, px);
            let snapped = skia_safe::IRect::from_ltrb(snap(device.left, true), snap(device.top, true), snap(device.right, false), snap(device.bottom, false));
            if let Some(rect) = skia_safe::IRect::intersect(&snapped, &skia_safe::IRect::from_wh(width, height)) {
                rects.push(rect);
            }
        }
        rects
    }

    /// As `patch_rects`, of each square a tile's size of the view, the part
    /// `areas` reach in it, for many areas, which would take long to merge
    fn patch_cells(areas: &[Rect], at: (i32, i32, (f32, f32), f32), width: i32, height: i32) -> Vec<skia_safe::IRect> {
        let tile = TILE;
        let columns = (width + tile - 1) / tile;
        let mut cells: Vec<Option<skia_safe::IRect>> = vec![None; (columns * ((height + tile - 1) / tile)) as usize];
        for rect in Self::patch_snapped(areas, at, width, height) {
            for row in rect.top / tile..=(rect.bottom - 1) / tile {
                for column in rect.left / tile..=(rect.right - 1) / tile {
                    let cell = skia_safe::IRect::from_xywh(column * tile, row * tile, tile, tile);
                    let Some(part) = skia_safe::IRect::intersect(&rect, &cell) else { continue };
                    let had = &mut cells[(row * columns + column) as usize];
                    *had = Some(had.map_or(part, |had| skia_safe::IRect::from_ltrb(had.left.min(part.left), had.top.min(part.top), had.right.max(part.right), had.bottom.max(part.bottom))));
                }
            }
        }
        cells.into_iter().flatten().collect()
    }

    /// The units from `from` to `to` a layer `Strata` keeps over `reach`
    /// shows
    fn members(&self, (from, to): (usize, usize), reach: Rect) -> Vec<Member> {
        self.units[from..=to]
            .iter()
            .filter(|unit| Rect::intersects2(&unit.bounds, &reach))
            .map(|unit| (unit.slot, self.mark(unit), self.sharpened.get(&unit.slot).copied()))
            .collect()
    }

    /// Layers `Strata` keeps that show what they did, though units they
    /// show were split since into others that draw all they did the same
    /// (see `regroup`), kept as `layers` now are, rather than drawn again:
    /// each unit they show now one they showed, as it was, or with the
    /// rest it's split into that show, beside each other, one they showed
    /// as it was, in the same order. `sharper` is as `fill_strata` has it
    fn regroup_strata(&mut self, at: (i32, i32, u32), phase: (f32, f32), layers: &[Option<(usize, usize, u64)>; 3], sharper: &[u64; 3], borders: &[u64; 3], reach: Rect) {
        let Some(strata) = self.strata.as_ref().filter(|strata| strata.at == at && strata.phase == phase) else { return };
        let shown = |unit: &Unit| Rect::intersects2(&unit.bounds, &reach);
        // Of each split, how many of what it's split into show
        let mut shown_parts: IdMap<usize, usize> = IdMap::default();
        for unit in self.units.iter().filter(|unit| shown(unit)) {
            if let Some((owner, _)) = self.regrouped.get(&unit.slot) {
                *shown_parts.entry(*owner).or_default() += 1;
            }
        }
        let mut kept: Vec<(usize, Vec<Member>, bool)> = Vec::new();
        for index in 0..3 {
            let (Some(was), Some((from, to, now))) = (strata.layers[index], layers[index]) else { continue };
            if was == (from, to, now) || strata.borders[index] != borders[index] {
                continue;
            }
            let members = self.members((from, to), reach);
            let mut stood: Vec<Member> = Vec::with_capacity(members.len());
            let mut parts: IdMap<usize, usize> = IdMap::default();
            for &(slot, mark, sharp) in &members {
                let split = self.regrouped.get(&slot).filter(|(_, part)| *part == mark).and_then(|&(owner, _)| self.regroups.get(&owner).map(|split| (owner, *split)));
                match split {
                    Some((owner, (owner_mark, owner_sharp, _))) => {
                        *parts.entry(owner).or_default() += 1;
                        if stood.last().map(|member| member.0) != Some(owner) {
                            stood.push((owner, owner_mark, owner_sharp));
                        }
                    }
                    None => stood.push((slot, mark, sharp)),
                }
            }
            let was_members = &strata.members[index];
            let whole = parts.iter().all(|(owner, count)| shown_parts.get(owner) == Some(count));
            if !whole || stood.len() != was_members.len() || !stood.iter().zip(was_members).all(|(now, was)| (now.0, now.1) == (was.0, was.1)) {
                continue;
            }
            // Nothing it shows came sharper since it was drawn either
            let sharp = stood.iter().zip(was_members).all(|(now, was)| now.2 == was.2);
            kept.push((index, members, sharp));
        }
        let Some(strata) = self.strata.as_mut() else { return };
        for (index, members, sharp) in kept {
            trace(|| format!("  strata layer {index} kept, units split as they were"));
            strata.layers[index] = layers[index];
            strata.members[index] = members;
            if sharp {
                strata.sharper[index] = sharper[index];
            }
        }
    }

    /// What each unit that's shown ends under, see `Under`, and by what of
    /// that, where the units are drawn in the pictures `picture` says
    fn unders(&self, px: f32, shown: impl Fn(&Unit) -> bool, picture: impl Fn(usize) -> usize) -> (IdMap<usize, Vec<Under>>, [u64; 3]) {
        let (mut unders, mut keys) = (IdMap::default(), [0; 3]);
        let Some(tree) = self.tree.as_ref() else { return (unders, keys) };
        let shown = || self.units.iter().enumerate().filter(|(_, unit)| shown(unit)).map(|(index, unit)| (index, &unit.place));
        let mut borders: HashMap<u64, Vec<(usize, super::tree::Border)>> = HashMap::default();
        for (index, place) in shown() {
            if let Some(border) = tree.border(&self.images, place, px) {
                borders.entry(border.of).or_default().push((index, border));
            }
        }
        if borders.is_empty() {
            return (unders, keys);
        }
        let mut seen = crate::native_renderer::fast::HashSet::default();
        // Cut in a layer, what blends would with nothing
        for (index, place) in shown().filter(|(index, _)| !self.units[*index].blends) {
            let within = picture(index);
            for (clip, of, at) in tree.edges(place) {
                let over = |(above, border): &&(usize, super::tree::Border)| *above > index && picture(*above) != within && super::tree::same_place(&border.at, &at);
                let Some((_, border)) = borders.get(&of).and_then(|borders| borders.iter().find(over)) else { continue };
                unders.entry(index).or_insert_with(Vec::new).push((clip, border.under.clone(), border.at));
                // Added up whichever comes first, as units come apart
                if within < keys.len() && seen.insert((within, border.key)) {
                    keys[within] = u64::wrapping_add(keys[within], border.key);
                }
            }
        }
        (unders, keys)
    }

    /// The units an edit changes and those over them drawn again where they
    /// change in the whole view, over what's under them, kept from when
    /// they started changing (see `Strata`). False where it can't, or,
    /// unless `build`, where what's under them would be drawn first
    fn fill_strata(&mut self, px: f32, (ox, oy, width, height): (i32, i32, i32, i32), phase: (f32, f32), build: bool) -> bool {
        if self.changing.is_empty() || self.tree.is_none() || (!build && self.strata.is_none()) || self.too_big() {
            return false;
        }
        let at = (ox, oy, px.to_bits());
        let fits = self.whole.as_ref().is_some_and(|whole| {
            whole.vello && !whole.stale && !whole.rough && whole.at == at && whole.layer.phase == phase && whole.layer.tex.width == width && whole.layer.tex.height == height
        });
        if !fits {
            return false;
        }
        let _span = super::span::span("fill strata");
        let started = Instant::now();
        if self.strata.as_ref().is_some_and(|strata| strata.size != (width, height)) {
            self.drop_strata();
        }
        let reach = Rect::from_xywh(ox as f32 / px, oy as f32 / px, width as f32 / px, height as f32 / px);
        let shown = |unit: &Unit| Rect::intersects2(&unit.bounds, &reach);
        let mut range: Option<(usize, usize)> = None;
        for (index, unit) in self.units.iter().enumerate() {
            if shown(unit) && self.changing.get(&unit.slot).is_some_and(|at| at.elapsed() < CHANGED_LATELY) {
                range = Some(range.map_or((index, index), |(first, _)| (first, index)));
            }
        }
        let Some((first, last)) = range else { return false };
        let (layers, sharper, unders, borders) = {
            // Kept apart from those that draw the same over what's under
            // them as over nothing, then put over that, after any that don't
            let apart = |unit: &Unit| shown(unit) && (unit.blends || unit.custom);
            let from = self.units[last + 1..].iter().rposition(apart).map_or(last + 1, |index| last + 2 + index);
            // Those between, up to the first that doesn't, kept as well, as
            // drawing them each frame took most of it
            let before = self.units[last + 1..from].iter().position(apart).map(|index| last + 1 + index).filter(|before| *before > last + 1);
            let (unders, borders) = self.unders(px, shown, |index| match index {
                _ if index < first => 0,
                _ if index >= from => 1,
                _ if index > last && before.is_some_and(|before| index < before) => 2,
                _ => 3,
            });
            let of = |units: &[Unit], borders: u64| {
                let (mut hasher, mut sharper) = (std::collections::hash_map::DefaultHasher::new(), std::collections::hash_map::DefaultHasher::new());
                let mut any = false;
                for unit in units.iter().filter(|unit| shown(unit)) {
                    any = true;
                    self.mark(unit).hash(&mut hasher);
                    self.sharpened.get(&unit.slot).hash(&mut sharper);
                }
                borders.hash(&mut hasher);
                (any.then(|| hasher.finish()), sharper.finish())
            };
            let (under, under_sharper) = of(&self.units[..first], borders[0]);
            let (over, over_sharper) = of(&self.units[from..], borders[1]);
            let (mid, mid_sharper) = match before {
                Some(before) => {
                    let (mid, sharper) = of(&self.units[last + 1..before], borders[2]);
                    (mid.map(|mid| (last + 1, before - 1, mid)), sharper)
                }
                None => (None, 0),
            };
            ([under.map(|under| (0, first - 1, under)), over.map(|over| (from, self.units.len() - 1, over)), mid], [under_sharper, over_sharper, mid_sharper], unders, borders)
        };
        let over = layers[1].map(|(from, _, over)| (from, over));
        if !self.regroups.is_empty() {
            self.regroup_strata(at, phase, &layers, &sharper, &borders, reach);
        }
        let old = self.strata.as_ref().filter(|strata| strata.at == at && strata.phase == phase).map(|strata| (strata.layers, strata.sharper, strata.built));
        let keep: [bool; 3] = std::array::from_fn(|index| old.is_some_and(|(was, was_sharper, built)| was[index] == layers[index] && (was_sharper[index] == sharper[index] || built[index].elapsed() < STRATA_SHARPER)));
        let kept = keep.iter().all(|&keep| keep);
        if !kept && !build {
            return false;
        }
        self.settle_shown();
        self.unders = unders;
        // What's drawn of it takes no more than all of it did, so Vello's
        // room shrunk by tiles drawn since doesn't run out at the start of
        // a drag
        vello::room_for_whole(px < coarse(self.zoom.0));
        let mut built = Duration::ZERO;
        if !kept {
            if let Some(strata) = &self.strata {
                trace(|| format!("  strata again: at {} phase {} layers {:?} sharper {:?}", strata.at != at, strata.phase != phase, [0, 1, 2].map(|index| strata.layers[index] != layers[index]), [0, 1, 2].map(|index| strata.sharper[index] != sharper[index])));
            }
            let (mut sharp, mut built_at) = match old {
                Some((_, sharp, built)) => (sharp, built),
                None => {
                    self.drop_strata();
                    (sharper, [Instant::now(); 3])
                }
            };
            let mut members: [Vec<Member>; 3] = self.strata.as_mut().map(|strata| std::mem::take(&mut strata.members)).unwrap_or_default();
            for (index, layer) in layers.iter().enumerate() {
                if !keep[index] {
                    members[index] = layer.map_or_else(Vec::new, |(from, to, _)| self.members((from, to), reach));
                }
            }
            self.strata = None;
            let timer = Instant::now();
            // Those with nothing to keep now. The rest keep their textures
            for index in 0..3 {
                if layers[index].is_none() {
                    (sharp[index], built_at[index]) = (sharper[index], Instant::now());
                }
                if !keep[index] && layers[index].is_none() {
                    if let Some(vello) = self.vello.as_mut() {
                        vello.drop_kept_one(index);
                    }
                }
            }
            // Two or more each handed to the GPU and kept as soon as it's
            // encoded, and checked once, so each is encoded while the GPU
            // draws the one before rather than after it. Any that ran out
            // or failed, all drawn again one at a time below
            let todo: Vec<(usize, usize, usize)> = (0..3).filter(|&index| !keep[index]).filter_map(|index| layers[index].map(|(from, to, _)| (index, from, to))).collect();
            let mut batched = [false; 3];
            if todo.len() > 1 {
                let mut sent = true;
                for &(index, from, to) in &todo {
                    self.only = Some((from, to));
                    self.blur_view = Some(vello::kurbo::Rect::new(0.0, 0.0, width as f64, height as f64));
                    let rendered = self.vello_render(ox, oy, phase, width, height, px, reach.with_outset((2.0 / px, 2.0 / px)), None, false);
                    self.blur_view = None;
                    sent = rendered.is_ok() && self.vello.as_mut().is_some_and(|vello| vello.keep(index, &self.gpu.device, width, height).is_ok());
                    if !sent {
                        break;
                    }
                }
                self.only = None;
                if sent {
                    match self.vello.as_mut().map(|vello| vello.check(usize::MAX)) {
                        Some(Ok(None)) => {
                            for &(index, ..) in &todo {
                                batched[index] = true;
                                (sharp[index], built_at[index]) = (sharper[index], Instant::now());
                            }
                        }
                        Some(Ok(Some(why))) => trace(|| format!("  vello ran out of room, drawing each layer again: {why}")),
                        _ => {}
                    }
                }
            }
            for (index, layer) in layers.iter().enumerate() {
                let Some((from, to, _)) = *layer else { continue };
                if keep[index] || batched[index] {
                    continue;
                }
                self.only = Some((from, to));
                let mut done = false;
                for _ in 0..8 {
                    self.blur_view = Some(vello::kurbo::Rect::new(0.0, 0.0, width as f64, height as f64));
                    let rendered = self.vello_render(ox, oy, phase, width, height, px, reach.with_outset((2.0 / px, 2.0 / px)), None, false);
                    self.blur_view = None;
                    if rendered.is_err() {
                        break;
                    }
                    let Some(vello) = self.vello.as_mut() else { break };
                    match vello.check(usize::MAX) {
                        Ok(None) => {
                            done = vello.keep(index, &self.gpu.device, width, height).map_err(|why| trace(|| format!("  strata can't keep a layer: {why}"))).is_ok();
                            break;
                        }
                        Ok(Some(why)) if !why.starts_with("too big") => trace(|| format!("  vello ran out of room, drawing again: {why}")),
                        _ => break,
                    }
                }
                self.only = None;
                if !done {
                    if let Some(vello) = self.vello.as_mut() {
                        vello.drop_kept();
                    }
                    return false;
                }
                (sharp[index], built_at[index]) = (sharper[index], Instant::now());
            }
            built = timer.elapsed();
            self.strata = Some(Strata { at, size: (width, height), phase, layers, sharper: sharp, built: built_at, borders, members });
        }
        // Where they were and are
        let mut areas = self.whole.as_ref().map_or_else(Vec::new, Whole::due);
        areas.extend(self.units[first..=last].iter().filter(|unit| shown(unit)).map(|unit| unit.bounds));
        let rects = Self::patch_rects(&areas, (ox, oy, phase, px), width, height);
        let to = over.map_or(self.units.len() - 1, |(from, _)| from - 1);
        let done = self.patch_whole_rects(&rects, Some((first, to, layers[0].is_some(), over.is_some(), layers[2].map(|(from, to, _)| (from, to)))), started);
        trace(|| format!("  strata units={first}..={last} of {} over={} built={:.1}ms {}", self.units.len(), over.is_some(), built.as_secs_f64() * 1000.0, if done { "drawn" } else { "failed" }));
        done
    }

    /// What to draw again of the whole view `width` by `height` for what
    /// changed in `areas`. None where it's better drawn again whole
    fn patches(areas: &[Rect], at: (i32, i32, (f32, f32), f32), width: i32, height: i32) -> Option<Vec<skia_safe::IRect>> {
        // Many, as images coming in all over the view leave, drawn again by
        // the tiles' squares they're in, as the view's drawn in parts at rest
        let rects = if areas.len() <= PATCHES { Self::patch_rects(areas, at, width, height) } else { Self::patch_cells(areas, at, width, height) };
        // Past half of it, drawing it all again takes about as long
        let area = rects.iter().map(|rect| rect.width() as i64 * rect.height() as i64).sum::<i64>();
        if rects.len() > PATCHES || area * 2 > width as i64 * height as i64 {
            trace(|| format!("  patch whole vello not: {} areas in {} rects over {area} of {} pixels", areas.len(), rects.len(), width as i64 * height as i64));
            return None;
        }
        Some(rects)
    }

    /// The whole view put together from the tiles that show it, and only
    /// what's out of date of those drawn again, for the first edit after a
    /// rest at which there's none: drawing all of a dense view for it took
    /// tens of milliseconds, where those after it took a few. False where
    /// they don't show all of it, or most of that is out of date
    fn whole_from_tiles(&mut self, (ox, oy, width, height): (i32, i32, i32, i32), pxb: u32) -> bool {
        let px = f32::from_bits(pxb);
        // Tiles are on the grid patches are, so all of this is in them
        let along = |from: i32, length: i32| {
            let start = from.div_euclid(PATCH_GRID) * PATCH_GRID;
            (start, (from + length - start + PATCH_GRID - 1) / PATCH_GRID * PATCH_GRID)
        };
        let ((x, w), (y, h)) = (along(ox, width), along(oy, height));
        let mut areas = Vec::new();
        let mut counts = Counts::default();
        let mut images = Vec::new();
        for key in Self::tiles_over(x, y, w - 1, h - 1, pxb, 0) {
            let Some(tile) = self.tiles.get(&key).filter(|tile| tile.vello && tile.exact && !tile.draft && !(tile.stale && tile.dirt.is_empty())) else { return false };
            if tile.stale {
                areas.extend_from_slice(&tile.dirt);
            }
            counts += tile.counts;
            images.push((key, tile.image.clone()));
        }
        if areas.is_empty() || Self::patches(&areas, (x, y, (0.0, 0.0), px), w, h).is_none() {
            return false;
        }
        let _span = super::span::span("whole from tiles");
        let _purpose = super::gpu_census::purpose("whole");
        self.settle_shown();
        let Some(tex) = self.tex(w, h) else { return false };
        let Some(mut surface) = self.target(&tex) else { return false };
        let mut copy = Paint::default();
        copy.set_blend_mode(skia_safe::BlendMode::Src);
        for (key, image) in &images {
            surface.canvas().draw_image(image, (key.x * TILE - x, key.y * TILE - y), Some(&copy));
        }
        drop(surface);
        if self.finish(&tex.backend(), false).is_none() {
            return false;
        }
        let fence = self.gpu.signal();
        self.hand_whole(Layer { tex, x, y, phase: (0.0, 0.0), px, counts, kind: LayerKind::Whole, drawn: 0, dirt: Vec::new(), edits: None, photos: None }, fence, (ox, oy, pxb), false, true, self.seq);
        if let Some(whole) = self.whole.as_mut() {
            whole.patch = areas;
        }
        self.dirty = true;
        trace(|| format!("  whole view of {} tiles px={px:.3} {w}x{h}", images.len()));
        self.patch_whole_vello()
    }

    /// What changed in the whole view Vello drew, drawn again by Vello alone
    /// over a copy of it, rather than all of it again, so an edit shows in
    /// a few milliseconds. False where it's better drawn again whole
    fn patch_whole_vello(&mut self) -> bool {
        let started = Instant::now();
        self.settle_shown();
        let Some(whole) = self.whole.as_ref().filter(|whole| whole.vello && !whole.stale && !whole.rough && !whole.is_done()) else {
            return false;
        };
        let (width, height, px) = (whole.layer.tex.width, whole.layer.tex.height, whole.layer.px);
        let at = (whole.layer.x, whole.layer.y, whole.layer.phase, px);
        let Some(rects) = Self::patches(&whole.due(), at, width, height) else { return false };
        // As in `fill_strata`
        vello::room_for_whole(px < coarse(self.zoom.0));
        self.patch_whole_rects(&rects, None, started)
    }

    /// The whole view drawn again at rest where it's `blurry`, about as much
    /// at once as a part of `Chunked` is. False where that's most of it, or
    /// it can't, for all of it to be drawn again
    fn sharpen_whole(&mut self) -> bool {
        let started = Instant::now();
        self.settle_shown();
        let Some(whole) = self.whole.as_ref().filter(|whole| whole.vello && !whole.rough && whole.is_done()) else { return false };
        let (width, height, px, phase) = (whole.layer.tex.width, whole.layer.tex.height, whole.layer.px, whole.layer.phase);
        let corner = (whole.layer.x, whole.layer.y);
        let Some(mut rects) = Self::patches(&whole.blurry, (corner.0, corner.1, phase, px), width, height) else { return false };
        let mut room = 4 * TILE as i64 * TILE as i64;
        let now = rects.iter().take_while(|rect| {
            room -= rect.width() as i64 * rect.height() as i64;
            room >= 0
        });
        let later = rects.split_off(now.count().max(1).min(rects.len()));
        self.finest = true;
        let drawn = rects.is_empty() || self.patch_whole_rects(&rects, None, started);
        self.finest = false;
        if let Some(whole) = self.whole.as_mut().filter(|_| drawn) {
            // Else drawn again for good where it doesn't fit any finer
            whole.blurry = later.iter().map(|rect| within_rect(rect, corner, phase, px)).collect();
        }
        drawn
    }

    /// `rects` of the whole view drawn again by Vello, over a copy of it or
    /// in place. With `strata`, only the units from the first to the last,
    /// between what `Strata` kept under and over them where it has those
    fn patch_whole_rects(&mut self, rects: &[skia_safe::IRect], strata: Option<(usize, usize, bool, bool, Option<(usize, usize)>)>, started: Instant) -> bool {
        let _span = super::span::span("patch whole vello");
        let _purpose = super::gpu_census::purpose("whole");
        let Some(whole) = self.whole.as_ref() else { return false };
        let (tex, x, y, px, phase) = (whole.layer.tex.clone(), whole.layer.x, whole.layer.y, whole.layer.px, whole.layer.phase);
        let (width, height) = (tex.width, tex.height);
        let in_place = Arc::strong_count(&tex) == 2;
        let Some(target) = (if in_place { Some(tex.clone()) } else { self.tex(width, height) }) else {
            return false;
        };
        let previous = if in_place {
            None
        } else {
            match gpu::images::borrow_texture_from(&mut self.gpu.context, &tex.backend(), SurfaceOrigin::TopLeft, ColorType::RGBA8888, AlphaType::Premul, None) {
                Some(previous) => Some(previous),
                None => return false,
            }
        };
        let Some(mut surface) = self.target(&target) else {
            return false;
        };
        let backend = target.backend();
        let mut copy = Paint::default();
        copy.set_blend_mode(skia_safe::BlendMode::Src);
        if let Some(previous) = &previous {
            // Only what the patches leave, as each is drawn over whole. Vello
            // waits for what Skia's submitted before it starts, so copying
            // all of it held up the render by the copy
            let mut left = skia_safe::Region::new();
            left.set_rect(skia_safe::IRect::from_wh(width, height));
            for rect in rects {
                left.op_rect(*rect, skia_safe::region::RegionOp::Difference);
            }
            for part in skia_safe::region::Iterator::new(&left) {
                let part = Rect::from(part);
                surface.canvas().draw_image_rect(previous, Some((&part, skia_safe::canvas::SrcRectConstraint::Fast)), part, &copy);
            }
        }
        let (mut waited, mut stats, mut coarser) = (Duration::ZERO, String::new(), false);
        for rect in rects {
            let reach = Rect::from_xywh((x + rect.left) as f32 / px, (y + rect.top) as f32 / px, rect.width() as f32 / px, rect.height() as f32 / px).with_outset((2.0 / px, 2.0 / px));
            if let Some((first, last, under, over, mid)) = strata {
                self.only = Some((first, last));
                self.under_at = under.then_some((rect.left as u32, rect.top as u32));
                self.over_at = over.then_some((rect.left as u32, rect.top as u32));
                self.mid_at = mid.map(|mid| ((rect.left as u32, rect.top as u32), mid));
            }
            let mut drawn = false;
            for _ in 0..8 {
                // Blurs are drawn from all of the whole view, the same for
                // each patch, so drawn once
                self.blur_view = Some(vello::kurbo::Rect::new(-rect.left as f64, -rect.top as f64, (width - rect.left) as f64, (height - rect.top) as f64));
                let rendered = self.vello_render(x + rect.left, y + rect.top, phase, rect.width(), rect.height(), px, reach, None, false);
                self.blur_view = None;
                let Ok((out, _, made, _)) = rendered else {
                    break;
                };
                coarser |= self.coarse.1 != (0, 0);
                // Into a copy, copied in before Vello's checked rather than
                // after: Skia's queue waits for Vello's render anyway, so the
                // GPU copies it as Vello's done, not once this thread's woken
                // and drawn it. Where it ran out of room the next try draws
                // over it, and where none fits the copy's never shown. Not
                // in place, as a whole view gone stale is still shown
                let early = !in_place && Self::blit(&mut self.gpu.context, &mut surface, &out, rect, &copy);
                let Some(vello) = self.vello.as_mut() else { break };
                let checked = vello.check(usize::MAX);
                waited += vello.waited;
                let stages = std::mem::take(&mut vello.stages);
                match checked {
                    Ok(None) => {
                        stats = format!("{made} gpu:{stages}");
                        drawn = early || Self::blit(&mut self.gpu.context, &mut surface, &out, rect, &copy);
                        break;
                    }
                    Ok(Some(why)) if !why.starts_with("too big") => trace(|| format!("  vello ran out of room, drawing again: {why}")),
                    _ => break,
                }
            }
            self.only = None;
            self.under_at = None;
            self.over_at = None;
            self.mid_at = None;
            if !drawn {
                // What's drawn into it so far is never shown
                drop(surface);
                let _ = self.gpu.context.flush_and_submit();
                if !in_place {
                    self.retire(target);
                } else if let Some(whole) = self.whole.as_mut() {
                    whole.stale = true;
                }
                return false;
            }
        }
        let image = self.finish(&backend, false);
        drop(surface);
        drop(previous);
        let fence = self.gpu.signal();
        self.serial += 1;
        let (serial, seq) = (self.serial, self.seq);
        let mut replaced = None;
        if let Some(whole) = self.whole.as_mut() {
            whole.fence = fence;
            whole.serial = serial;
            whole.came = self.arrivals;
            whole.layer.drawn = serial;
            whole.stale |= image.is_none();
            // Each area's reach is in `rects` (see `patch_rects`)
            whole.patch.clear();
            whole.soft.clear();
            whole.seq = seq;
            // Drawn again at rest where it's drawn between layers, as those
            // over the others aren't drawn as one with them, or where more
            // was drawn at once than fits as fine
            let view = skia_safe::IRect::from_wh(width, height);
            whole.blurry.retain(|area| {
                let shown = skia_safe::IRect::intersect(&reach_of(area, (x, y), phase, px), &view);
                shown.is_some_and(|shown| !rects.iter().any(|rect| skia_safe::IRect::intersect(rect, &shown) == Some(shown)))
            });
            if strata.is_some() || coarser {
                for rect in rects {
                    soil(&mut whole.blurry, within_rect(rect, (x, y), phase, px), BLURRY);
                }
            }
            if !in_place {
                replaced = Some(std::mem::replace(&mut whole.layer.tex, target));
            }
        }
        if let Some(replaced) = replaced {
            self.retire(replaced);
        }
        trace(|| {
            let rects: Vec<String> = rects.iter().map(|rect| format!("{}x{}", rect.width(), rect.height())).collect();
            format!("  patch vello rects={rects:?} over={strata:?} waited={:.1}ms {:.1}ms {stats}", waited.as_secs_f64() * 1000.0, started.elapsed().as_secs_f64() * 1000.0)
        });
        self.drew = true;
        true
    }

    /// What Vello drew into `out`, premultiplied, drawn over `rect` of
    /// `surface` and submitted, so it's read before Vello's next render
    /// draws into it. False if Skia can't read it
    fn blit(context: &mut DirectContext, surface: &mut Surface, out: &Tex, rect: &skia_safe::IRect, copy: &Paint) -> bool {
        let Some(image) = gpu::images::borrow_texture_from(context, &out.backend(), SurfaceOrigin::TopLeft, ColorType::RGBA8888, AlphaType::Premul, None) else {
            return false;
        };
        let from = Rect::from_wh(rect.width() as f32, rect.height() as f32);
        surface.canvas().draw_image_rect(&image, Some((&from, skia_safe::canvas::SrcRectConstraint::Fast)), Rect::from(*rect), copy);
        let _ = context.flush_and_submit();
        true
    }

    /// `area` of the view, with where the view is likely to be `lag`
    /// seconds from now, as far as it moves and widens meanwhile, up to a
    /// third of it each way
    fn ahead(&self, area: Rect, lag: f64) -> Rect {
        if self.moved.elapsed() > Duration::from_millis(150) {
            return area;
        }
        let grow = 2f64.powf((self.widening * lag).clamp(-1.0, 1.0)) as f32;
        let center = area.center();
        let (w, h) = (area.width() * grow, area.height() * grow);
        let (x, y) = (center.x + (self.velocity.0 * lag) as f32, center.y + (self.velocity.1 * lag) as f32);
        let mut next = Rect::from_xywh(x - w / 2.0, y - h / 2.0, w, h);
        next.join(area);
        let most = area.with_outset((area.width() / 3.0, area.height() / 3.0));
        if !next.intersect(most) {
            return area;
        }
        next
    }

    /// A texture `width` by `height`, one kept to use again if there is one
    fn tex(&mut self, width: i32, height: i32) -> Option<Arc<Tex>> {
        let _purpose = super::gpu_census::purpose("tile");
        let free = self.spare.iter().position(|tex| tex.width == width && tex.height == height && Arc::strong_count(tex) == 1);
        if let Some(free) = free {
            std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
            return Some(self.spare.swap_remove(free));
        }
        if (width, height) == (TILE, TILE) {
            if self.maker.is_none() {
                self.maker = Maker::new(&self.gpu.device);
            }
            if let Some(tex) = self.maker.as_ref().and_then(Maker::take) {
                return Some(tex);
            }
        }
        Tex::new(&self.gpu.device, width, height)
    }

    /// Dev tools: `tex`'s pixels
    fn read_tex(&mut self, tex: &Tex) -> Option<Vec<u8>> {
        let _span = super::span::span("read tex");
        let (width, height) = (tex.width, tex.height);
        let info = ImageInfo::new((width, height), ColorType::RGBA8888, AlphaType::Premul, None);
        let mut target = self.gpu.surface(width, height, 1)?;
        let image = gpu::images::borrow_texture_from(&mut self.gpu.context, &tex.backend(), SurfaceOrigin::TopLeft, ColorType::RGBA8888, AlphaType::Premul, None)?;
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        target.canvas().clear(Color4f::new(0.0, 0.0, 0.0, 0.0)).draw_image(&image, (0, 0), None).read_pixels(&info, &mut pixels, (width * 4) as usize, (0, 0)).then_some(pixels)
    }

    /// Dev tools, with LIGMA_NATIVE_VERIFY set: an exact tile just drawn
    /// against the same drawn again at once from what's kept, traced and
    /// saved where they differ: with `live`, that tells a tile drawn wrong
    /// from one whose texture changed after
    fn verify_tile(&mut self, key: TileKey) {
        let _span = super::span::span("verify tile");
        if !super::switched!("LIGMA_NATIVE_VERIFY") || self.verifying {
            return;
        }
        let Some(tile) = self.tiles.get(&key).filter(|tile| tile.exact && !tile.stale) else { return };
        let (tex, phase) = (tile.tex.clone(), tile.phase);
        let Some(had) = self.read_tex(&tex) else { return };
        self.verifying = true;
        let old = self.tiles.remove(&key);
        let pending = self.pending.take();
        let mut again = None;
        for _ in 0..1000 {
            again = self.draw_tile(key, phase, true, false);
            if again.is_some() {
                break;
            }
        }
        self.pending = pending;
        if let Some(old) = old {
            self.tiles.insert(key, old);
        }
        self.verifying = false;
        let Some(again) = again else { return };
        let fresh = self.read_tex(&again.tex);
        self.drop_tile(again);
        let Some(fresh) = fresh else { return };
        let differ = had.chunks(4).zip(fresh.chunks(4)).filter(|(a, b)| (0..4).any(|c| (a[c] as i32 - b[c] as i32).abs() > 24)).count();
        self.verified += 1;
        let n = self.verified;
        trace(|| format!("verify {n} tile {},{} px={:.3} differ={differ}", key.x, key.y, key.px()));
        if differ > 2000 {
            let dir = std::env::temp_dir().join("ligma-verify");
            let _ = std::fs::create_dir_all(&dir);
            for (name, pixels) in [("had", had), ("again", fresh)] {
                if let Some(image) = image::RgbaImage::from_raw(TILE as u32, TILE as u32, pixels) {
                    let _ = image.save(dir.join(format!("{n}-{}_{}-{name}.png", key.x, key.y)));
                }
            }
        }
    }

    fn put_tile(&mut self, key: TileKey, mut tile: Tile) {
        self.serial += 1;
        tile.drawn = self.serial;
        if let Some(old) = self.tiles.insert(key, tile) {
            self.drop_tile(old);
        }
    }

    fn drop_tile(&mut self, tile: Tile) {
        self.retire(tile.tex);
    }

    /// Keeps `tex` to use again once the present thread has let go of it
    fn retire(&mut self, tex: Arc<Tex>) {
        // Others may still show it
        if self.blank.as_ref().is_some_and(|(blank, _)| Arc::ptr_eq(blank, &tex)) {
            return;
        }
        self.spare.push(tex);
        // Others than tiles come in sizes rarely the same twice, so only the
        // latest of them are kept
        let mut odd = 0;
        for index in (0..self.spare.len()).rev() {
            let tex = &self.spare[index];
            if (tex.width, tex.height) != (TILE, TILE) {
                odd += 1;
                if odd > 2 && Arc::strong_count(tex) == 1 {
                    self.spare.remove(index);
                }
            }
        }
        if self.spare.len() > SPARE {
            let index = self.spare.iter().position(|tex| Arc::strong_count(tex) == 1).unwrap_or(0);
            self.spare.remove(index);
        }
    }

    /// Lets go of all that's drawn of the tab
    fn forget_drawn(&mut self) {
        self.clear_tiles();
        if self.last_whole.is_some() {
            self.drop_last_whole();
        }
        if let Some(last) = self.unchecked.take() {
            if let Some(vello) = self.vello.as_mut() {
                let _ = vello.check(last.renders);
            }
            self.retire(last.layer.tex);
        }
        if let Some(chunked) = self.chunked.take() {
            self.retire(chunked.tex);
        }
        self.finer = Finer::default();
        self.fragments.clear();
        self.between.clear();
    }

    /// Lets go of what's drawn of the tab drawn before, for another's
    fn leave_tab(&mut self) {
        self.tree = None;
        self.whole_sum = None;
        self.forget_drawn();
        self.sharpened.clear();
        self.versions.clear();
        self.image_units.clear();
        self.drew_bigger.clear();
        self.vello_uses.clear();
        self.vello_cant.clear();
        self.chunked_cant = None;
        // Kept by ids of nodes, which another file's have too
        self.images.retain(|key, _| !stands_in(key));
        self.effects_running.clear();
        self.effects_again.clear();
        self.effects_new.clear();
        self.effects_due.clear();
        // Asked for again if their tab's drawn again
        for (key, ..) in self.effects_waiting.drain(..).chain(self.effects_later.drain(..).map(|(key, width)| (key, width, Vec::new()))) {
            self.asked.remove(&key);
        }
        // As are images, those on their way too, as they're given up on once
        // its page isn't there to ask
        for key in self.requests.forget() {
            self.asked.remove(&key);
        }
        self.effect_nodes.clear();
        self.effect_last.clear();
        self.effect_at.clear();
    }

    /// Lets go of all that's kept of the tab drawn last, closed since with
    /// no other drawn after it. With no tab left hidden to come back to, the
    /// images go too, and it sleeps
    fn close_tab(&mut self) {
        trace(|| "the tab drawn last is closed".into());
        self.leave_tab();
        if let Some(tab) = self.tab.take() {
            self.hub.close(tab);
        }
        self.published = None;
        self.view = None;
        self.rebuild_units();
        self.looks.clear();
        self.aliases.clear();
        self.pyramid.clear();
        self.pictures.clear();
        self.unrecorded.clear();
        // Which otherwise waits for the next render
        self.vello_paths.prune();
        if !self.parked.is_empty() {
            return self.trim();
        }
        self.let_go_of_images();
    }

    /// Lets go of all images, and all that's kept to draw with
    fn let_go_of_images(&mut self) {
        let keys: Vec<String> = self.images.keys().cloned().collect();
        self.forget_images(&keys);
        self.images.clear();
        self.asked.clear();
        self.alone.clear();
        self.needed.clear();
        self.grown.clear();
        self.effects_just_came.clear();
        self.shrunk.clear();
        self.effect_images.clear();
        self.kept.lock().unwrap().outdate(|_| false);
        self.sleep();
        // What the window shows still is let go of as it shows nothing
        self.spare.clear();
        self.blank = None;
        self.freed = true;
    }

    fn clear_tiles(&mut self) {
        let _span = super::span::span("clear tiles");
        #[cfg(test)]
        self.drawn_before.clear();
        self.pending = None;
        while let Some(drawn) = self.drawn_tiles.pop_front() {
            if let Some(vello) = self.vello.as_mut() {
                let _ = vello.check(drawn.renders);
            }
            for tile in drawn.tiles {
                self.retire(tile.tex);
            }
        }
        let tiles: Vec<Tile> = self.tiles.drain().map(|(_, tile)| tile).collect();
        for tile in tiles {
            self.drop_tile(tile);
        }
        if let Some(whole) = self.whole.take() {
            self.retire_whole(whole);
        }
        self.drop_strata();
    }

    /// A surface to draw into `tex` through. What's drawn into a shared
    /// texture is submitted on its own (see `Tex`): whatever was read
    /// before, possibly from this texture as it was, is submitted first
    fn target(&mut self, tex: &Tex) -> Option<Surface> {
        let _ = self.gpu.context.flush_and_submit();
        gpu::surfaces::wrap_backend_texture(&mut self.gpu.context, &tex.backend(), SurfaceOrigin::TopLeft, 1, ColorType::RGBA8888, None, None)
    }

    /// Submits what's been drawn into a texture through `backend`, and
    /// returns it as this context's image to read it by
    fn finish(&mut self, backend: &BackendTexture, wait: bool) -> Option<Image> {
        if wait {
            let _ = self.gpu.context.flush_submit_and_sync_cpu();
        } else {
            let _ = self.gpu.context.flush_and_submit();
        }
        gpu::images::borrow_texture_from(&mut self.gpu.context, backend, SurfaceOrigin::TopLeft, ColorType::RGBA8888, AlphaType::Premul, None)
    }

    /// The whole view is drawn for `view` itself, up to date
    fn whole_at(&self, view: &View) -> bool {
        let at = view_at(view, self.gpu.size);
        let (_, _, width, height) = view.drawn(self.gpu.size);
        self.whole.as_ref().is_some_and(|whole| whole.covers(at, width, height) && whole.is_right() && !whole.rough)
    }

    /// What's drawn, with tiles being drawn again as they were if `stale`
    fn layers(&self, stale: bool) -> Vec<Layer> {
        self.layers_of(stale, |_| {})
    }

    /// `layers`, tiles first, telling `tile` which each of those is
    fn layers_of(&self, stale: bool, mut tile_of: impl FnMut(&TileKey)) -> Vec<Layer> {
        // A tile out of date since before the whole view was drawn is older
        // than it wherever they meet. Preferred anywhere it would show the
        // view as it was seconds ago, so it's under all else, there only for
        // what a pan uncovers that nothing else has, as the furthest level
        // is, which waits out a file opening and the view moving before
        // it's drawn again
        let whole_area = self.whole.as_ref().map(|whole| {
            let layer = &whole.layer;
            (Rect::from_xywh(layer.x as f32 / layer.px, layer.y as f32 / layer.px, layer.tex.width as f32 / layer.px, layer.tex.height as f32 / layer.px), layer.drawn, layer.px, whole.rough, whole.photos())
        });
        let older = |key: &TileKey, tile: &Tile| whole_area.is_some_and(|(area, drawn, ..)| tile.drawn < drawn && Rect::intersects2(&area, &key.area()));
        // One drawn before it at its zoom and wholly inside it is no newer
        // where it's up to date, and may not be where it's not marked so,
        // as for what effects drew while it was drawn. Unless it has photos
        // that came since
        let under = |key: &TileKey, tile: &Tile| {
            whole_area.is_some_and(|(area, drawn, px, rough, came)| {
                let tile_area = key.area();
                !rough && tile.came <= came && tile.drawn < drawn && key.px() == px && area.left <= tile_area.left && area.top <= tile_area.top && area.right >= tile_area.right && area.bottom >= tile_area.bottom
            })
        };
        let tiles = self.tiles.iter().filter(|(key, tile)| !under(key, tile) && (!tile.stale || stale)).map(|(key, tile)| {
            tile_of(key);
            let mut layer = Layer {
                tex: tile.tex.clone(),
                x: key.x * TILE,
                y: key.y * TILE,
                phase: tile.phase,
                px: key.px(),
                counts: tile.counts,
                drawn: tile.drawn,
                kind: if tile.stale && tile.seen && !older(key, tile) {
                    LayerKind::Stale
                } else if tile.stale {
                    LayerKind::Old
                } else if tile.draft {
                    LayerKind::Draft
                } else {
                    LayerKind::Tile
                },
                dirt: Vec::new(),
                edits: None,
                photos: if !tile.draft { Some(u64::MAX) } else { tile.exact.then_some(tile.came) },
            };
            if tile.stale {
                layer.dirt = dirt_in(&tile.dirt, &layer);
            }
            layer
        });
        let whole = self.whole.as_ref().and_then(|whole| {
            let mut layer = match whole.is_right() {
                true => whole.layer.clone(),
                false => stale.then(|| Layer { kind: LayerKind::Stale, ..whole.layer.clone() })?,
            };
            let texture = skia_safe::IRect::from_wh(layer.tex.width, layer.tex.height);
            layer.photos = Some(whole.photos());
            if whole.stale {
                layer.dirt = vec![texture];
            } else {
                layer.dirt = whole.patch.iter().filter_map(|area| skia_safe::IRect::intersect(&reach_of(area, (layer.x, layer.y), layer.phase, layer.px), &texture)).collect();
            }
            Some(layer)
        });
        let mut layers = Vec::with_capacity(self.tiles.len() + 2);
        layers.extend(tiles);
        layers.extend(whole);
        layers.extend(self.last_whole.clone());
        layers
    }

    /// `layers`, out of date too, and what tells them from others. The same
    /// list as before where nothing they're made of changed, as while the
    /// view only moves, twice each frame of it
    fn listed(&mut self) -> (Arc<Vec<Layer>>, u64) {
        let rect = |rect: &Rect| [rect.left, rect.top, rect.right, rect.bottom].map(f32::to_bits);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        // In the order the map has them, which is the layers' too
        for (key, tile) in &self.tiles {
            (Arc::as_ptr(&tile.tex) as usize, key.x, key.y, key.px, tile.drawn, tile.stale, tile.seen, tile.draft).hash(&mut hasher);
            if tile.stale {
                tile.dirt.len().hash(&mut hasher);
                tile.dirt.iter().for_each(|dirt| rect(dirt).hash(&mut hasher));
            }
        }
        for layer in self.whole.iter().map(|whole| &whole.layer).chain(&self.last_whole) {
            (Arc::as_ptr(&layer.tex) as usize, layer.x, layer.y, layer.px.to_bits(), layer.kind, layer.drawn).hash(&mut hasher);
            [layer.phase.0, layer.phase.1].map(f32::to_bits).hash(&mut hasher);
            layer.dirt.len().hash(&mut hasher);
            layer.dirt.iter().for_each(|dirt| [dirt.left, dirt.top, dirt.right, dirt.bottom].hash(&mut hasher));
        }
        if let Some(whole) = &self.whole {
            (whole.serial, whole.stale, whole.rough, whole.photos()).hash(&mut hasher);
            whole.patch.iter().for_each(|area| rect(area).hash(&mut hasher));
        }
        let made_of = hasher.finish();
        if let Some(layers) = self.listed.1.upgrade().filter(|_| self.listed.0 == made_of) {
            return (layers, self.listed.2);
        }
        #[cfg(test)]
        visual::LAYERS_LISTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let layers = Arc::new(self.layers(true));
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for layer in &*layers {
            (Arc::as_ptr(&layer.tex) as usize, layer.x, layer.y, layer.px.to_bits(), layer.kind, layer.drawn, layer.photos).hash(&mut hasher);
        }
        // Held by what's handed over only, so it's let go of with that
        self.listed = (made_of, Arc::downgrade(&layers), hasher.finish());
        (layers, self.listed.2)
    }

    /// Hands the present thread a snapshot of what's drawn and up to date,
    /// as of the latest frame of Figma's render tree, when that's changed
    fn publish(&mut self) {
        let _span = super::span::span("publish");
        // The last tab was closed, and there's nothing to show till another's
        // drawn
        if self.view.is_none() && !self.closed.is_empty() {
            return;
        }
        self.check();
        let (layers, listed) = self.listed();
        let background = self.background();
        let (transparent, dark) = match self.tree.as_ref().and_then(Tree::background) {
            Some((_, transparent, dark)) => (transparent, dark),
            None => (false, false),
        };
        let whole_at = self.whole.as_ref().filter(|whole| whole.is_right()).map(|whole| whole.at);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        listed.hash(&mut hasher);
        self.whole.as_ref().map(|whole| whole.serial).hash(&mut hasher);
        (whole_at, background.as_array().map(f32::to_bits), transparent, dark).hash(&mut hasher);
        let signature = hasher.finish();
        // Where what changed is drawn only as it was before, or not yet,
        // the frames that changed it wait, overlay and all: they're drawn
        // as of the frame the whole view's drawn as of, where it covers the
        // view, and of the latest where everything over it is up to date
        let before = if self.changes_drawn > self.seq { 0 } else { self.changes_drawn };
        let changes = if self.edited_seq <= before {
            // No change since that's waiting
            self.seq
        } else {
            let covers = |layers: &[Layer]| self.view.as_ref().is_none_or(|view| !super::present::cover(layers, self.content, view, self.gpu.size).1);
            let mut fresh = self.layers(false);
            if self.last_whole.is_some() {
                fresh.pop();
            }
            match covers(&fresh) {
                true => self.seq,
                false => before.max(self.whole.as_ref().filter(|whole| !whole.rough && covers(std::slice::from_ref(&whole.layer))).map_or(0, |whole| whole.seq)),
            }
        };
        if self.published.is_some_and(|(last, seq, _)| last == signature && seq == self.seq) && changes == self.changes_drawn {
            return;
        }
        self.changes_drawn = changes;
        // What it has is drawn once the GPU passes this
        let value = match self.published {
            Some((last, _, value)) if last == signature => value,
            _ => self.gpu.signal(),
        };
        // Only what's drawn tells snapshots apart, so one that's the same
        // as of a later frame isn't shown again
        let drawn = self.published.is_none_or(|(last, _, _)| last != signature);
        if drawn {
            self.serial += 1;
        }
        self.published = Some((signature, self.seq, value));
        let snapshot = Snapshot {
            seq: self.seq,
            changes,
            fence: self.gpu.shared_fence.clone(),
            value,
            serial: self.serial,
            layers,
            content: self.content,
            whole_at,
            background,
            transparent,
            dark,
            pending: self.dirty,
            tab: self.tab.clone(),
            edits: self.edits,
        };
        #[cfg(test)]
        super::present::HANDED_OVER.store(self.serial, std::sync::atomic::Ordering::SeqCst);
        let snapshot = Arc::new(snapshot);
        // All of the view up to date in it, kept for the present thread apart
        // from the latest, which may be the next moment one that isn't,
        // before the GPU's drawn this one. Told by what covers the view, not
        // by nothing in it being out of date: a tile of another zoom is, all
        // through an edit, under a whole view that's drawn it again, so none
        // was kept and each was replaced by the next change before it showed
        let clean = self.view.as_ref().is_none_or(|view| !super::present::cover(&snapshot.layers, snapshot.content, view, self.gpu.size).1);
        if clean {
            *self.hub.clean.lock().unwrap() = Some(snapshot.clone());
        }
        *self.hub.snapshot.lock().unwrap() = Some(snapshot);
        self.hub.poke();
        if let Some(sent) = self.sent.take() {
            trace(|| format!("  change handed over {:.1}ms after Figma sent it", since_epoch_ms() - sent));
        }
        if std::mem::take(&mut self.fresh) {
            super::mark(|| "drew new images".into());
        }
        if drawn {
            self.update_memory();
        }
    }

    /// False to stop
    fn handle(&mut self, message: Msg) -> bool {
        match message {
            Msg::Frame(frame) | Msg::Made(frame, _) => self.frame(*frame),
            Msg::Unpark(tab) => {
                trace(|| format!("{tab} unparked"));
                let parked = self.parked.len();
                self.parked.retain(|parked| parked.tab != tab);
                if self.tab.as_ref() == Some(&tab) {
                    self.park = false;
                }
                // Its scene's memory is given back too, see `Msg::Closed`
                if self.parked.len() < parked {
                    self.freed = false;
                }
            }
            Msg::Closed(tab) => {
                self.parked.retain(|parked| parked.tab != tab);
                // Let go of once nothing's been drawn for a moment, as the
                // tab shown now may be about to be. So is what's left once the
                // last one hidden goes too, with the last drawn gone before it
                let last = self.tab.is_none() && self.parked.is_empty();
                if last || self.tab.as_ref() == Some(&tab) {
                    self.park = false;
                    (self.drawn, self.released) = (Instant::now(), false);
                }
                if self.closed.len() == CLOSED {
                    self.closed.remove(0);
                }
                self.closed.push(tab);
                self.closed_since = true;
                // What it had goes though the tab shown rests already, which
                // it otherwise would only after it's next drawn
                self.freed = false;
            }
            Msg::Back(tab) => self.closed.retain(|closed| *closed != tab),
            Msg::Seeded(seeded) => {
                let seeded: HashMap<i32, Vec<f32>> = seeded.into_iter().filter(|(seed, octaves)| octaves.len() >= 36 && self.seeded.get(seed) != Some(octaves)).collect();
                self.seeded.extend(seeded.iter().map(|(seed, octaves)| (*seed, octaves.clone())));
                if let Some(tree) = self.tree.as_mut().filter(|_| !seeded.is_empty()) {
                    tree.seeded.extend(seeded.iter().map(|(seed, octaves)| (*seed, octaves.clone())));
                    // Drawn again where they're used, as they come after
                    // what has them is drawn with likely ones
                    let used = tree.forest.nodes.values().any(|node| matches!(node.op, super::rt::Op::Noise | super::rt::Op::Grain) && node.ext().seed.is_some_and(|seed| seeded.contains_key(&(seed as i32))));
                    trace(|| format!("noise octaves of seeds {:?} came, used={used}", seeded.keys().collect::<Vec<_>>()));
                    if used {
                        self.pictures.clear();
                        self.thumbs.clear();
                        self.clear_rasters();
                        self.clear_tiles();
                        self.dirty = true;
                    }
                }
            }
            Msg::Octaves(octaves) => {
                self.octaves = octaves.clone();
                if let Some(tree) = &mut self.tree {
                    if tree.octaves != octaves {
                        tree.octaves = octaves;
                        // Drawn again only where something used them, as
                        // they can come after a file that's opening is drawn
                        let used = tree.forest.nodes.values().any(|node| matches!(node.op, super::rt::Op::Noise | super::rt::Op::Grain));
                        trace(|| format!("noise octaves came after the tree, used={used}"));
                        if used {
                            self.pictures.clear();
                            self.thumbs.clear();
                            self.clear_rasters();
                            self.clear_tiles();
                            self.dirty = true;
                        }
                    }
                }
            }
            // Views come with its frames
            Msg::View(_) if self.tree.is_some() => {}
            Msg::View(view) => self.set_view(view),
            Msg::Failed(key) => {
                #[cfg(test)]
                {
                    self.effects_answered += key.starts_with(EFFECT) as u64;
                }
                self.asked.remove(&key);
                self.kept.lock().unwrap().stale.remove(&key);
                self.effects_done(&key);
                let wait = self.failed.get(&key).map_or(Duration::from_secs(1), |(_, wait)| (*wait * 2).min(FAILED_MOST));
                self.failed.insert(key.clone(), (Instant::now(), wait));
                self.lessened.remove(&key);
                self.effects_without(&key);
            }
            Msg::Skipped(key) => {
                #[cfg(test)]
                {
                    self.effects_answered += key.starts_with(EFFECT) as u64;
                }
                // An image not there to ask for as its tab was left, still
                // needed: nothing else asks for it till more is drawn
                if !key.starts_with(EFFECT) {
                    if let Some(&width) = self.asked.get(&key) {
                        self.request(&key, width, None);
                    }
                    return true;
                }
                self.asked.remove(&key);
                self.effects_done(&key);
            }
            Msg::Image(key, img, width) => {
                #[cfg(test)]
                if width.is_some() {
                    self.watch_came(&key, &img);
                }
                #[cfg(test)]
                {
                    self.effects_answered += key.starts_with(EFFECT) as u64;
                }
                self.effects_done(&key);
                if width.is_some() {
                    self.requests.taken_in(&key);
                }
                // Fetches run side by side, so one asked for before can come
                // after: it's of a view gone by, and what's asked for since
                // is on its way. It's still shown till then, unless what's
                // here is as sharp
                self.kept.lock().unwrap().stale.remove(&key);
                let fill = !key.starts_with(EFFECT);
                let same = |asked: f64, width: f64| asked == width || fill && super::run::fitted(img.original, asked) == super::run::fitted(img.original, width);
                let superseded = width.is_some_and(|width| self.asked.get(&key).is_some_and(|&asked| !same(asked, width)));
                let sharper = self.images.get(&key).is_none_or(|kept| kept.stale || kept.image.width() < img.image.width());
                if superseded && !sharper {
                    trace(|| format!("image {key} for {width:?} came after one asked since"));
                    return true;
                }
                // Of a tab left as it was on its way, so it isn't had again
                // as that's come back to
                if let Some(width) = width.filter(|_| fill) {
                    self.asked.entry(key.clone()).or_insert(width);
                }
                self.image_came(key, img);
            }
            Msg::Shared { key, others, size, shown, at } => {
                let there = |img: &&Img| !img.stale && img.image.is_texture_backed() && (img.image.width() as u32, img.image.height() as u32) == size;
                if let Some(img) = others.iter().filter_map(|other| self.images.get(other)).find(there).cloned() {
                    #[cfg(test)]
                    SHARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    return self.handle(Msg::Image(key, img, None));
                }
                #[cfg(test)]
                {
                    self.effects_answered += 1;
                }
                trace(|| format!("image {key} shared with none left"));
                // Asked for bigger since, that's on its way, and this would
                // come after it and stay
                let width = self.asked.get(&key).copied().unwrap_or(shown);
                let _ = self.effects.send(Job::Resize { key, width, gone: at });
            }
            Msg::Resize(width, height) => {
                if (width, height) != self.gpu.size && width > 0 && height > 0 {
                    let followed = self.view.as_ref().is_some_and(|view| view.canvas() == self.gpu.size && view.canvas() != (width, height));
                    self.resized = followed.then(Instant::now);
                    self.scratch.clear();
                    self.gpu.resize(width, height);
                    self.dirty = true;
                }
            }
            Msg::Offscreen { bounds, width, height, reply } => {
                let _ = reply.send(self.offscreen(bounds, width, height));
                self.release();
            }
            Msg::Probe { spec, reply } => {
                let _ = reply.send(self.probe(&spec));
            }
            Msg::Rasters(on) => {
                self.rasters_off = !on;
                self.clear_rasters();
                self.clear_tiles();
                self.dirty = true;
            }
            Msg::Gpu => {}
            Msg::Render { view, width, height, reply } => {
                let _ = reply.send(self.render_view(&view, width, height));
                self.release();
                self.dirty = true;
            }
            Msg::Shown(reply) => {
                let _ = reply.send(self.shown());
            }
            Msg::Describe { area, reply } => {
                let _ = reply.send(self.tree.as_ref().map(|tree| tree.described(area)).unwrap_or_default());
            }
            Msg::Profile { what, x, y, px, reply } => {
                let _ = reply.send(self.profile(&what, x, y, px));
                self.release();
                self.dirty = true;
            }
            Msg::Live(reply) => {
                self.live(reply);
                self.release();
                self.dirty = true;
            }
            Msg::Sample { bounds, size, reply } => reply(self.sample(bounds, size)),
            Msg::HitTest { points, reply } => {
                let _ = reply.send(points.iter().map(|&point| self.hit(point)).collect());
            }
            Msg::Purge(reply) => {
                let before = self.gpu.used();
                let _ = self.gpu.context.flush_submit_and_sync_cpu();
                self.gpu.context.purge_unlocked_resources(skia_safe::gpu::PurgeResourceOptions::AllResources);
                let purged = self.gpu.used();
                self.gpu.context.free_gpu_resources();
                let freed = self.gpu.used();
                let _ = reply.send([before, purged, freed]);
                self.dirty = true;
            }
            #[cfg(test)]
            Msg::Rest(rest) => self.rests.push(rest),
            #[cfg(test)]
            Msg::Forget => {
                let keys: Vec<String> = self.images.keys().cloned().collect();
                self.forget_images(&keys);
                self.images.clear();
                self.asked.clear();
                // Which a test may have had drawn from other images
                self.kept.lock().unwrap().outdate(|_| false);
            }
            #[cfg(test)]
            Msg::Sharpen(areas) => self.sharpen(&areas.into_iter().map(|area| (area, ANY_ZOOM)).collect::<Vec<_>>()),
            #[cfg(test)]
            Msg::Soil(areas) => self.drop_tiles(&areas),
            #[cfg(test)]
            Msg::Lessen => {
                let fills = self.images.iter().map(|(key, _)| key).filter(|key| !key.starts_with(EFFECT));
                let smaller = fills.map(|key| Smaller { asked: self.asked.get(key).copied(), key: key.clone(), width: Some(1.0), forced: true, shown: Some(f32::MAX), out_of_view: false }).collect();
                self.make_smaller(smaller, MAKE_SMALLER_A_PASS);
            }
            #[cfg(test)]
            Msg::Rerun => {
                // As wide as this zoom shows them, which may not be the one
                // they were last drawn at
                let zoom = self.zoom.0;
                let effects: Vec<(Name, f64)> = self
                    .vello_uses
                    .values()
                    .flat_map(|(px, uses)| uses.iter().map(move |(key, width, _)| (key.clone(), width * (zoom / px.max(1e-6)) as f64)))
                    .filter(|(key, _)| key.starts_with(EFFECT))
                    .collect();
                for (key, width) in effects {
                    self.kept.lock().unwrap().outdate(|kept| kept != &*key);
                    self.asked.remove(&*key);
                    self.ask(&[(key, width)], None);
                }
            }
            #[cfg(test)]
            Msg::Unshare(shown) => {
                let effects: Vec<String> = self.asked.keys().filter(|key| key.starts_with(EFFECT)).cloned().collect();
                for key in effects {
                    // Answered here, as it would have been where it's sent
                    self.kept.lock().unwrap().answered += 1;
                    self.handle(Msg::Shared { key, others: Vec::new(), size: (0, 0), shown, at: 0 });
                }
            }
            #[cfg(test)]
            Msg::Sleep(reply) => {
                self.sleep();
                let gone = self.vello.as_ref().map_or(0, |vello| vello.pictures_gone(&self.images));
                SPARES_IN_TEST.store(self.spare.len() + self.maker.as_ref().map_or(0, |maker| maker.ready.lock().unwrap().len()), std::sync::atomic::Ordering::Relaxed);
                let _ = reply.send(self.images.bytes() + gone);
            }
            #[cfg(test)]
            Msg::Later(by) => self.later(by),
            #[cfg(test)]
            Msg::Sizes(reply) => {
                let _ = reply.send(self.sizes());
            }
            Msg::Quit => return false,
        }
        true
    }

    fn set_view(&mut self, view: View) {
        let _span = super::span::span("set view");
        self.resized = None;
        if self.view.as_ref() == Some(&view) {
            return;
        }
        if self.view.as_ref().is_none_or(|was| (was.cw, was.ch, was.dpr) != (view.cw, view.ch, view.dpr)) {
            trace(|| format!("view's canvas {}x{} at {},{} dpr {} zoom {} shows {:.0}x{:.0}", view.cw, view.ch, view.cx, view.cy, view.dpr, view.zoom, view.w, view.h));
        }
        let now = Instant::now();
        let (cx, cy) = (view.x + view.w / 2.0, view.y + view.h / 2.0);
        match self.motion {
            Some((x, y, w, at)) if now - at < Duration::from_millis(150) && w > 0.0 && view.w > 0.0 => {
                let dt = (now - at).as_secs_f64().max(0.004);
                let (vx, vy) = ((cx - x) / dt, (cy - y) / dt);
                self.velocity = (self.velocity.0 * 0.5 + vx * 0.5, self.velocity.1 * 0.5 + vy * 0.5);
                self.widening = self.widening * 0.5 + (view.w / w).log2() / dt * 0.5;
            }
            _ => {
                self.velocity = (0.0, 0.0);
                self.widening = 0.0;
            }
        }
        self.motion = Some((cx, cy, view.w, now));
        self.requests.set_view(Rect::from_xywh(view.x as f32, view.y as f32, view.w as f32, view.h as f32));
        self.view = Some(view);
        self.moved = now;
        stir();
        // As many as were let go of, while the first tiles are drawn
        if std::mem::take(&mut self.asleep) {
            if let Some(maker) = &self.maker {
                let _ = maker.work.send(Making::Tiles(SPARE));
            }
        }
        (self.fitted_still, self.fit_next) = (false, true);
        self.dirty = true;
    }

    /// Gives those images in sheets that Skia was to draw textures of their
    /// own, and has what was drawn without them drawn again
    fn take_out_alone(&mut self) {
        for key in super::sheets::take_alone() {
            self.alone.insert(key.clone());
            let Some(img) = self.images.get(&key).filter(|img| img.cell.is_some()).cloned() else { continue };
            self.take_image(key, img, true);
        }
    }

    /// Image `key` came: what waited for it is drawn again
    fn image_came(&mut self, key: String, img: Img) {
        self.take_image(key, img, true);
    }

    /// Image `key` in place of what's kept of it, `upload`ed first if it
    /// came from the CPU
    fn take_image(&mut self, key: String, img: Img, upload: bool) {
        let _span = super::span::span("image came");
        // One Skia's drawn before, or effects are to run on, isn't in a sheet
        let mut img = img;
        if img.cell.is_some() && (self.alone.contains(&key) || self.effects_waiting.iter().any(|(.., on)| on.contains(&key))) {
            let Some(alone) = self.gpu.alone(&img) else {
                self.handle(Msg::Failed(key));
                return;
            };
            img = alone;
        }
        // The last tab was closed as it came, so nothing would draw it
        if self.tab.is_none() && self.parked.is_empty() && !self.closed.is_empty() {
            self.asked.remove(&key);
            return;
        }
        // Sizes asked for one after another come in any order: only the
        // last asked for is kept, or one asked for before could follow it
        if !key.starts_with(EFFECT) {
            if let Some(&width) = self.asked.get(&key) {
                let side = img.image.width().max(img.image.height()) as u32;
                if side != super::run::fitted(img.original, width) && self.images.contains_key(&key) {
                    trace(|| format!("image {key} {side} came after a size asked for since"));
                    return;
                }
            }
        }
        self.image_came_at = Instant::now();
        let side = img.image.width().max(img.image.height());
        let finer = self.finer_since();
        if finer.came.get(&key).is_none_or(|had| *had < side) {
            finer.came.insert(key.clone(), side);
            finer.begun.clear();
        }
        self.levels_begun &= !self.vello_in_view.contains_key(&key);
        if key.starts_with(EFFECT) {
            self.effects_came = true;
            self.effects_just_came.insert(key.clone(), Instant::now());
        }
        // Had bigger for an effect to run on, not by the view, which needs it
        // no bigger once that's run
        let for_effect = self.effects_waiting.iter().any(|(.., on)| on.contains(&key));
        // Nor is it back for effects that ran on it bigger than it's been
        // asked for since, which would run again on what's come
        let asked = self.asked.get(&key).copied().unwrap_or(0.0);
        let side = img.image.width().max(img.image.height()) as u32;
        let smaller_than = |width: f64| asked * 1.05 < width && side < super::run::fitted(img.original, width);
        let ran_on_bigger = || self.effect_images.values().any(|on| on.images.iter().any(|(image, width)| *image == key && smaller_than(*width)));
        let back = self.lessened.contains(&key) && !ran_on_bigger() && self.lessened.remove(&key);
        let had_room = upload && self.unseen_gone.remove(&key);
        // Nor those the levels further out have a tile at a time while the view
        // rests: as a file opened they made it half as much again, and all in
        // it was kept for as long as the view then moved
        let for_view = self.moves() || self.vello_in_view.contains_key(&key);
        if back && for_view && upload && !had_room && !for_effect && !key.starts_with(EFFECT) && self.images_back < IMAGES_BACK_MOST {
            let (used, budget) = self.gpu.used_and_budget();
            let free = budget.saturating_sub(used) as usize;
            self.images_back = (self.images_back + img.bytes() * 4).min(IMAGES_BACK_MOST).min(free / 4);
        }
        if self.images.get(&key).is_some_and(|kept| kept.image.width() < img.image.width()) {
            self.grown.insert(key.clone(), Instant::now());
            if !for_effect && self.shrunk.get(&key).is_some_and(|at| at.elapsed() < NEEDED_FOR) {
                let times = if self.vello_in_view.contains_key(&key) { FLOOR_TIMES } else { 1 };
                self.floors.entry(key.clone()).or_insert((self.zoom.0.to_bits(), 0, false)).1 += times;
            }
        }
        let couldnt = self.failed.remove(&key).is_some();

        // Asked for twice, by pictures wanting it at sizes that came
        // to the same: what's drawn with it is right as it is
        let same = self.images.get(&key).is_some_and(|kept| {
            !kept.stale && kept.area == img.area && (kept.cell.is_none() || img.cell.is_some()) && (kept.image.width(), kept.image.height()) == (img.image.width(), img.image.height())
        });
        if same && !key.starts_with(EFFECT) {
            self.wake_effects(&key);
            return;
        }
        let mut img = img;
        let uploaded = img.uploaded.take().filter(|_| upload);
        // As one others have already is
        let copied = uploaded.is_some() || img.cell.is_some() || img.image.is_texture_backed();
        if let Some(uploaded) = uploaded {
            let _span = super::span::span("upload image");
            // Its pixels are nowhere else by now, so where Skia can't draw
            // it, it's asked for again
            let Some(image) = uploaded.wrap(&mut self.gpu.context) else {
                log::warn!("native renderer: image {key} couldn't be drawn from the GPU");
                self.handle(Msg::Failed(key));
                return;
            };
            img.image = image;
        }
        // All that drew without it, or with it at another size, is drawn
        // again. The same image only sharper leaves thumbs of what drew it
        // as they are
        let sharper = !key.starts_with(EFFECT) && self.images.get(&key).is_some_and(|kept| !kept.stale && kept.area == img.area);
        // Made smaller, from what's here or had again, all that's drawn stays
        // as it is, drawn with it as big or bigger
        let photo = !key.starts_with(EFFECT) && !self.images.contains_key(&key);
        let smaller = self.for_next.remove(&key) || sharper && (!upload || self.images.get(&key).is_some_and(|kept| kept.image.width() > img.image.width()));
        if smaller {
            let had = self.images.get(&key).map_or(0, |kept| kept.image.width().max(kept.image.height()));
            if had > img.image.width().max(img.image.height()) {
                self.note_drew(&key, had);
            }
            self.note_resized(&key);
        } else {
            let drawn = self.drawn_tiles.iter_mut().flat_map(|drawn| &mut drawn.tiles).map(|tile| (&mut tile.lacks, &mut tile.lacked));
            for (lacks, lacked) in self.tiles.values_mut().map(|tile| (&mut tile.lacks, &mut tile.lacked)).chain(drawn) {
                *lacked |= lacks.remove(&key);
            }
        }
        let mut drew = if smaller { Default::default() } else { self.image_units.remove(&key).unwrap_or_default() };
        if let Some(mut before) = self.drew_bigger.remove(&key) {
            let side = img.image.width().max(img.image.height());
            before.retain(|(had, units)| {
                let stays = smaller || sharper && *had >= side;
                if !stays {
                    widen(&mut drew, units);
                }
                stays
            });
            if !before.is_empty() {
                self.drew_bigger.insert(key.clone(), before);
            }
        }
        if sharper {
            self.image_units.insert(key.clone(), drew.keys().map(|&unit| (unit, DREW_WHOLE)).collect());
            for (unit, (from, to)) in drew {
                let span = self.sharper_from.entry(unit).or_insert(DREW_WHOLE);
                *span = (span.0.min(from), span.1.max(to));
                self.version_next += 1;
                self.sharpened.insert(unit, self.version_next);
                self.touched.push(unit);
                self.revision += 1;
            }
        } else {
            self.bump(drew.into_keys(), photo);
        }
        let pictures_span = super::span::span("pictures with it");
        let waiting: Vec<(usize, i32, bool)> =
            self.pictures.iter().filter(|(_, recorded)| recorded.missing.contains(&key)).map(|(&key, _)| key).collect();
        let mut areas: Vec<Rect> = waiting
            .iter()
            .filter_map(|&(slot, _, _)| self.units.iter().find(|unit| unit.slot == slot).map(|unit| unit.bounds))
            .collect();
        for area in self.waiting_areas.remove(&key).unwrap_or_default() {
            if !areas.contains(&area) {
                areas.push(area);
            }
        }
        // And pictures holding it at another size let that go, drawn again
        // when next needed
        let unrecorded = &mut self.unrecorded;
        self.pictures.retain(|at, recorded| {
            let goes = waiting.contains(at) || recorded.uses.iter().any(|(used, _)| *used == key);
            if goes && !is_draft(at.1) {
                unrecorded.insert(at.0, (level_px(at.1), std::mem::take(&mut recorded.uses)));
            }
            !goes
        });
        if let Some(tree) = &self.tree {
            tree.forget_patterns(Some(&key));
        }
        drop(pictures_span);
        if upload && !copied {
            let _span = super::span::span("upload image");
            #[cfg(test)]
            UPLOADED_HERE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            img.image = self::upload(&mut self.gpu.context, img.image);
            // Its copy on the way up is let go once the GPU has it, not
            // with those of every other image that came in meanwhile
            if img.bytes() > 1 << 20 {
                let _ = self.gpu.context.flush_and_submit();
            }
        }
        let vram = if tracing() { self.gpu.used() >> 20 } else { 0 };
        trace(|| format!("image {key} {}x{} areas={} vram={vram}", img.image.width(), img.image.height(), areas.len()));
        // What a node's effects drew stands in for them once Figma sends it
        // again as another, which it can before they come
        if let Some(stand_in) = self.effect_nodes.get(&key) {
            self.images.insert(stand_in.clone(), Img { stale: true, ..img.clone() });
        }
        let live = tree_effect_of(&key).is_some_and(|(id, content, _)| self.tree.as_ref().is_some_and(|tree| tree.node(id).is_some() && tree.content(id) == content));
        if let Some(last) = if live { self.effect_last.get(&key).cloned() } else { self.effect_last.remove(&key) } {
            self.images.insert(last, Img { stale: true, ..img.clone() });
        }
        self.images.insert(key.clone(), img);
        if smaller {
            self.update_memory();
            return;
        }
        self.came = Instant::now();
        (self.fitted_still, self.fit_next) = (false, true);
        {
            let _span = super::span::span("drop tiles");
            match photo {
                true => self.sharpen(&areas.iter().map(|area| (*area, PHOTO_CAME)).collect::<Vec<_>>()),
                false => self.drop_tiles(&areas),
            }
        }
        if couldnt {
            self.effects_again_on(&key);
        }
        self.wake_effects(&key);
        self.fresh = true;
        self.update_memory();
        self.dirty = true;
    }

    /// Whether `message` is taken in only once the edit before it is drawn,
    /// as its effects are being waited for (see `effects_due`)
    fn holds_up(&mut self, message: &Msg) -> bool {
        // Held while the GPU's gone, it'd never be taken in
        if matches!(message, Msg::Quit) {
            return false;
        }
        if let Some((tab, wanted)) = &self.making {
            // Closed, it's not waited for, nor is what's sent of it drawn
            if matches!(message, Msg::Closed(closed) if closed == tab) {
                wanted.store(false, std::sync::atomic::Ordering::Relaxed);
                self.held.retain(|held| !matches!(held, Msg::Frame(frame) if *frame.tab == **tab));
                self.making = None;
                return true;
            }
            #[cfg(test)]
            if matches!(message, Msg::Rest(..)) {
                return false;
            }
            return !matches!(message, Msg::Gpu | Msg::Image(..) | Msg::Shared { .. } | Msg::Failed(..) | Msg::Skipped(..));
        }
        if self.effects_due.is_empty() {
            return false;
        }
        // Not for another tab
        if matches!(message, Msg::Frame(frame) if self.tab.as_deref() != Some(frame.tab.as_str())) {
            self.effects_due.clear();
            return false;
        }
        matches!(message, Msg::Frame(..) | Msg::View(..) | Msg::Resize(..) | Msg::Unpark(..) | Msg::Closed(..))
    }

    /// How long what's drawn waits at most for the effects an edit needs run
    /// (see `effects_due`), asked for now if they aren't yet. None once they
    /// have, or took too long
    fn hold_for_effects(&mut self) -> Option<Duration> {
        if self.effects_due.is_empty() {
            return None;
        }
        let due = std::mem::take(&mut self.effects_due);
        let waited = self.effects_since.elapsed();
        let left = EFFECTS_HOLD.checked_sub(waited)?;
        let soon = EFFECTS_SOON.checked_sub(waited).filter(|_| self.effects_slow.is_none_or(|slow| slow.elapsed() > EFFECTS_SLOW));
        let mut bare = false;
        let tree = self.tree.as_ref()?;
        let shown = self.zoom.0 as f64 * 1.42;
        let mut asked = Vec::new();
        for (id, fill) in due {
            let Some(effect) = tree.effect(id, fill) else { continue };
            if self.images.contains_key(&effect.key) || self.failed.contains_key(&effect.key) {
                continue;
            }
            let before = self.images.contains_key(&effect.stand_in) || self.images.contains_key(&effect.last_drawn);
            if before && waited >= EFFECTS_SOON {
                self.effects_slow = Some(Instant::now());
            }
            if !before || soon.is_some() {
                bare |= !before;
                asked.push((effect.key, effect.area.width().max(effect.area.height()) as f64 * shown));
                self.effects_due.push((id, fill));
            }
        }
        self.ask(&asked, None);
        (!asked.is_empty()).then(|| soon.filter(|_| !bare).unwrap_or(left))
    }

    /// Whether what's still to be done waits for the next pass
    fn is_pass_full(&self) -> bool {
        self.may_cut && self.pass_began.elapsed() >= pass_begins()
    }

    /// How long this pass may go on encoding units
    fn encode_slice(&self) -> Duration {
        if self.may_cut { ENCODE_SLICE.saturating_sub(self.pass_began.elapsed()).max(ENCODE_LEAST) } else { ENCODE_SLICE }
    }

    /// How long effects' inputs have taken this pass, or all they may where
    /// it's drawn for as long as it begins more
    fn inputs_spent(&self) -> Duration {
        if self.filling && self.is_pass_full() { INPUTS_A_PASS } else { self.inputs_took }
    }

    /// Whether effects put off for others' inputs can go on
    fn later_due(&self) -> bool {
        #[cfg(test)]
        if LATER_HELD.load(std::sync::atomic::Ordering::SeqCst) {
            return false;
        }
        !self.effects_later.is_empty() && self.inputs.load(std::sync::atomic::Ordering::Relaxed) <= EFFECT_INPUTS / 2
    }

    /// The run of effects `key` done, and the node's run since asked for
    /// asked for again
    fn effects_done(&mut self, key: &str) {
        let _span = super::span::span("effects done");
        if !key.starts_with(EFFECT) || self.effects_running.is_empty() {
            return;
        }
        let Some((node, _)) = self.effects_running.remove(key) else {
            return;
        };
        if self.runs_as_before(&node) {
            return;
        }
        let again: Vec<(String, f64)> = self.effects_again.extract_if(|_, (of, _)| *of == node).map(|(key, (_, width))| (key, width)).collect();
        for (key, _) in &again {
            self.asked.remove(key);
        }
        self.ask(&again, None);
    }

    /// Whether effects of `node` are running on what it was before an edit.
    /// Those of a group run on each of what's in it, all under its id, so
    /// others running are as good as not of the same node. A run that never
    /// answers holds up no more than a while
    fn runs_as_before(&self, node: &str) -> bool {
        self.effects_running.iter().any(|(key, (of, at))| of == node && at.elapsed() < EFFECT_PATIENCE && !self.tree.as_ref().is_some_and(|tree| tree.runs(key)))
    }

    /// Whether image `key` was made smaller than `width` takes, or not as it
    /// comes, and isn't back yet
    fn is_lessened(&self, key: &str, width: f64) -> bool {
        let asked = self.asked.get(key).copied().unwrap_or(0.0);
        let right = self.images.get(key).is_some_and(|img| img.image.width().max(img.image.height()) as u32 == super::run::fitted(img.original, asked));
        self.lessened.contains(key) && !(right && asked * 1.05 >= width)
    }

    /// Runs the effects that waited on image `key`, which couldn't be had, on
    /// what's kept of it or without it, but for those that have
    fn effects_without(&mut self, key: &str) {
        {
            let kept = self.kept.lock().unwrap();
            self.effects_waiting.retain_mut(|(effect, _, on)| {
                if kept.has(effect) {
                    on.retain(|image| image != key);
                }
                !on.is_empty()
            });
        }
        self.wake_effects(key);
    }

    /// Has the effects that ran without image `key`, as it couldn't be had,
    /// run again on it
    fn effects_again_on(&mut self, key: &str) {
        let ran = |effect: &str| self.effect_images.get(effect).is_some_and(|on| on.images.iter().any(|(image, _)| image == key));
        self.kept.lock().unwrap().outdate(|effect| !ran(effect));
        let waits = |effect: &str| self.effects_waiting.iter().any(|(waiting, ..)| waiting == effect);
        let again: Vec<_> = self.asked.iter().filter(|(effect, _)| ran(effect) && !waits(effect)).map(|(effect, &width)| (effect.clone(), width, vec![key.to_string()])).collect();
        self.effects_waiting.extend(again);
    }

    /// The effects that wait to run, for images or for others to run first
    fn yet_to_run(&self) -> crate::native_renderer::fast::HashSet<&str> {
        self.effects_waiting.iter().map(|(waiting, ..)| waiting.as_str()).chain(self.effects_later.iter().map(|(later, _)| later.as_str())).collect()
    }

    /// The images effects yet to run take, those they wait for and those they
    /// have. Were one's to go as the others it waits on come, it'd never run,
    /// and as it waits for its turn, they'd be fetched, decoded and copied to
    /// the GPU all over again
    fn yet_to_run_on(&self) -> crate::native_renderer::fast::HashSet<String> {
        let yet_to_run = self.yet_to_run();
        let had = yet_to_run.into_iter().filter_map(|effect| self.effect_images.get(effect)).flat_map(|on| on.images.iter().map(|(key, _)| key));
        self.effects_waiting.iter().flat_map(|(.., on)| on).chain(had).cloned().collect()
    }

    /// Runs again the effects that waited on image `key`, which may itself
    /// be another node's effects
    fn wake_effects(&mut self, key: &str) {
        let _span = super::span::span("wake effects");
        if self.effects_waiting.is_empty() {
            return;
        }
        let (ready, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.effects_waiting).into_iter().partition(|(_, _, on)| on.iter().any(|image| image == key));
        self.effects_waiting = waiting;
        for (effect, width, _) in ready {
            // Run again on what came, not only resized as it was
            self.kept.lock().unwrap().outdate(|kept| kept != effect);
            // As big as it's been asked for since
            let width = self.asked.remove(&effect).unwrap_or(width);
            self.ask(&[(effect, width)], None);
        }
    }

    /// Has a big whole scene made on another thread, which brings it back as
    /// `Msg::Made`, where there's one to draw meanwhile. Else it's for this
    /// one to take in
    fn makes_ahead(&mut self, mut frame: Frame) -> Option<Frame> {
        let Some(wake) = &self.gpu.wake else { return Some(frame) };
        let ahead = frame.ahead.is_none()
            && frame.header.mode == 0
            && frame.header.layers.is_empty()
            && frame.forest().len() >= WHOLE_AHEAD
            && self.tab.as_deref() == Some(frame.tab.as_str())
            && self.tree.as_ref().is_some_and(|tree| tree.stands_alone());
        if !ahead {
            return Some(frame);
        }
        let (wake, last) = (wake.clone(), self.whole_sum);
        let wanted = Arc::new(std::sync::atomic::AtomicBool::new(true));
        self.making = Some((frame.tab.as_str().into(), wanted.clone()));
        super::pool::later(move || {
            #[cfg(test)]
            drop(MAKING_HELD.lock());
            let is_wanted = || wanted.load(std::sync::atomic::Ordering::Relaxed);
            if !is_wanted() {
                return;
            }
            // Taken in as it came if this fails, by the thread that draws
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let sum = whole_sum(&frame);
                Ahead { sum, whole: (sum != last && is_wanted()).then(|| WholeScene::of(&frame).ok()).flatten() }
            }));
            frame.ahead = Some(made.unwrap_or_default());
            let _ = wake.send(Msg::Made(Box::new(frame), wanted));
        });
        None
    }

    /// A frame of Figma's render tree: the units it changed are drawn
    /// again, the rest kept, as a node that changes is a new node. The view
    /// comes with it, as Figma drew it
    fn frame(&mut self, frame: Frame) {
        let _span = super::span::span("apply frame");
        // On its way as its tab was closed
        if self.closed.iter().any(|tab| **tab == *frame.tab) {
            return;
        }
        let Some(mut frame) = self.makes_ahead(frame) else { return };
        self.holds.extend(frame.hold.take());
        if self.tab.as_deref() != Some(frame.tab.as_str()) {
            self.settle_units();
        }
        // Another tab's render tree: nothing drawn of the one before is kept,
        // as its units' slots would be taken for others, but its tree is
        // while it's parked (see `run::Ctx::parked`), to carry on from as
        // it's drawn again. What's shown of it stays till this one's drawn,
        // hidden while this tab is shown
        let mut restored = false;
        if self.tab.as_deref() != Some(frame.tab.as_str()) {
            let back = self.parked.iter().position(|parked| *parked.tab == *frame.tab).map(|at| self.parked.remove(at));
            if let Some(tree) = self.tree.take() {
                if let Some(tab) = self.tab.clone().filter(|_| self.park) {
                    trace(|| format!("{tab}'s tree kept"));
                    self.parked.retain(|parked| parked.tab != tab);
                    self.parked.push(Parked { tab, tree, whole_sum: self.whole_sum });
                    if self.parked.len() > super::run::PARKED {
                        self.parked.remove(0);
                    }
                }
                self.leave_tab();
            }
            self.park = true;
            self.tab = Some(frame.tab.as_str().into());
            if let Some(back) = back {
                trace(|| format!("frame {} carries on from {}'s kept tree", frame.header.seq, back.tab));
                self.tree = Some(back.tree);
                self.whole_sum = back.whole_sum;
                restored = true;
            } else {
                // Its images are yet to come
                self.levels_begun = false;
                self.opening = Some(Instant::now());
                self.image_came_at = Instant::now();
            }
        }
        // A whole scene sent again as it was, as Figma does for a new worker
        // of its own, isn't taken in again, a third of a second of a big one
        // Nor compared where parts of it are drawn apart, which move
        let ahead = frame.ahead.take().unwrap_or_default();
        let whole_sum = ahead.sum.or_else(|| whole_sum(&frame));
        let again = whole_sum.is_some() && whole_sum == self.whole_sum && self.tree.is_some();
        let page = self.page_color();
        if again && !restored {
            trace(|| format!("frame {} mode=0 the same as the last whole scene", frame.header.seq));
            self.seq = frame.header.seq;
            self.set_view(frame.view());
            self.dirty = true;
            return;
        }
        let first = restored || self.tree.is_none();
        let tree = self.tree.get_or_insert_with(|| Tree::new(super::rt::Schema::bundled()));
        if tree.octaves.is_empty() && self.octaves.len() >= 36 {
            tree.octaves = self.octaves.clone();
        }
        if tree.seeded.len() < self.seeded.len() {
            tree.seeded.extend(self.seeded.iter().map(|(seed, octaves)| (*seed, octaves.clone())));
        }
        let start = Instant::now();
        let roots = tree.roots.clone();
        let applied = match if again { Ok(Default::default()) } else { tree.apply_made(&frame, ahead.whole) } {
            Ok(applied) => applied,
            Err(error) => {
                log::warn!("native renderer: frame {} not applied: {error}", frame.header.seq);
                // What a test compares with is likely drawn without it too
                #[cfg(test)]
                super::validation::tell("FRAME", 0, &format!("frame {} not applied: {error}", frame.header.seq), "");
                // It may have taken in part of it, so the whole scene is to
                // be taken in again though it's the same as the last
                self.whole_sum = None;
                self.hub.tree_failures.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                super::run::frame_failed();
                return;
            }
        };
        self.hub.tree_failures.store(0, std::sync::atomic::Ordering::Relaxed);
        // Noise and grain of a seed the page hasn't worked out octaves for
        // are drawn with likely ones till it has, asked for again now and
        // then, as when the page loaded again meanwhile
        let unseeded: Vec<i32> = tree.unseeded(&applied.new_nodes).into_iter().filter(|seed| self.seeds_asked.get(seed).is_none_or(|at| at.elapsed() > Duration::from_secs(2))).collect();
        if !unseeded.is_empty() {
            trace(|| format!("noise octaves asked for of seeds {unseeded:?}"));
            for seed in &unseeded {
                self.seeds_asked.insert(*seed, Instant::now());
            }
            super::run::want_seeds(&unseeded);
        }
        self.whole_sum = whole_sum.or(self.whole_sum.filter(|_| !frame.edits()));
        self.seq = frame.header.seq;
        if frame.edits() {
            self.edited_seq = self.seq;
        }
        let applied_ms = start.elapsed().as_secs_f64() * 1000.0;
        // Nothing of the tree changed, as for a frame that only moves
        // Figma's overlay, so its units are as they were
        let same = !first && frame.header.mode != 0 && applied.new_nodes.is_empty() && frame.header.released.is_empty() && tree.roots == roots;
        let repainted = !first && page != tree.background().and_then(|(color, ..)| color);
        // What custom effects of nodes gone drew goes with them. That of
        // nodes that changed, as they do over and over as a file loads, is
        // kept for what they are now, shown till their effects have run
        // again, rather than the node without them meanwhile
        // Nothing to look for where no node came or went, nor what one drew,
        // as in a frame that only moves the view, of which there are
        // hundreds a second
        let sweep = !same || std::mem::take(&mut self.effects_came);
        let gone = |key: &str| tree_effect_of(key).is_some_and(|(id, content, _)| tree.node(id).is_none() || tree.content(id) != content);
        let changed: Vec<(String, Option<String>)> = sweep
            .then(|| self.images.keys())
            .into_iter()
            .flatten()
            .filter_map(|key| {
                let (id, content, fill) = tree_effect_of(key)?;
                if tree.node(id).is_none() {
                    return Some((key.clone(), None));
                }
                let now = tree.content(id);
                if now == content {
                    return None;
                }
                // Carried to what's under its id now only if that's the same
                // node, as Figma gives an id to another node at times
                let effect = tree.effect(id, fill);
                let same = effect.as_ref().is_some_and(|effect| self.effect_nodes.get(key).is_none_or(|was| *was == effect.stand_in));
                Some((key.clone(), effect.filter(|_| same).map(|effect| effect.key)))
            })
            .collect();
        // Nodes Figma sends again as others, as it does as a file loads,
        // show what their effects drew before till they've run again too
        for (key, now) in changed {
            let Some(mut img) = self.images.remove(&key) else { continue };
            if self.asked.remove(&key).is_some() {
                self.kept.lock().unwrap().stale.insert(key.clone());
            }
            img.stale = true;
            let node = self.effect_nodes.remove(&key);
            let last = self.effect_last.remove(&key);
            let images = self.effect_images.remove(&key);
            match (now, node) {
                (Some(now), node) => {
                    if let Some(node) = node {
                        self.effect_nodes.insert(now.clone(), node);
                    }
                    if let Some(last) = last {
                        self.effect_last.insert(now.clone(), last);
                    }
                    if let Some(images) = images {
                        self.effect_images.insert(now.clone(), images);
                    }
                    if !self.images.contains_key(&now) {
                        self.images.insert(now, img);
                    }
                }
                // Unless something drawn since stands in, as a node can go a
                // frame after the one it was sent again as came
                (None, Some(node)) => {
                    if !self.images.contains_key(&node) {
                        self.images.insert(node, img);
                    }
                }
                (None, None) => {}
            }
        }
        if sweep {
            let mut kept = self.kept.lock().unwrap();
            kept.part(gone);
            let asked: Vec<String> = self.asked.keys().filter(|key| gone(key)).cloned().collect();
            for key in asked {
                self.asked.remove(&key);
                kept.stale.insert(key);
            }
            self.effect_images.retain(|key, _| !gone(key));
            self.effect_at.retain(|key, _| !gone(key));
        }
        // Those of runs whose node has gone are kept a while for what they
        // draw, if they come
        if sweep && self.effect_last.len() > 512 {
            self.effect_last.retain(|key, _| !gone(key));
        }
        // What the page's color shows in is drawn again as that changes
        if repainted {
            let blending: Vec<usize> = self.units.iter().filter(|unit| unit.blends || unit.on_page).map(|unit| unit.slot).collect();
            // What's drawn with something that blends has the color under
            // all of it, not only where that is, and keeps it around what's
            // drawn again once that blends no more
            if self.page_drawn.take() || !blending.is_empty() {
                let layers = self.whole.iter().map(|whole| &whole.layer).chain(self.unchecked.iter().map(|unchecked| &unchecked.layer));
                let drawn = layers
                    .map(|layer| Rect::from_xywh(layer.x as f32 / layer.px, layer.y as f32 / layer.px, layer.tex.width as f32 / layer.px, layer.tex.height as f32 / layer.px))
                    .chain(self.tiles.keys().map(|key| key.area()))
                    .chain(self.drawn_tiles.iter().flat_map(|drawn| drawn.tiles.iter().map(|tile| tile.key.area())))
                    .reduce(|mut all, area| {
                        all.join(area);
                        all
                    });
                self.drop_tiles(drawn.as_slice());
            }
            self.bump(blending, false);
        }
        if same {
            trace(|| format!("frame {} mode={} new=0 applied={applied_ms:.1}ms units={} areas=0", frame.header.seq, frame.header.mode, self.units.len()));
            self.set_view(frame.view());
            self.dirty = true;
            return;
        }
        if first {
            self.units_due = None;
            self.rebuild_units();
            self.unmatched = None;
            self.waiting_areas.clear();
            self.pictures.clear();
            self.unrecorded.clear();
            self.thumbs.clear();
            self.clear_rasters();
            self.clear_tiles();
        } else {
            trace(|| format!("frame {} mode={} new={} applied={applied_ms:.1}ms", frame.header.seq, frame.header.mode, applied.new_nodes.len()));
            if let Some(tree) = &self.tree {
                for (&id, node) in applied.new_nodes.iter().filter_map(|id| Some((id, tree.node(*id)?))) {
                    self.effects_new.extend((node.op == super::rt::Op::CustomEffect).then_some((id, None)));
                    self.effects_new.extend((0..super::tree::custom_fills(node).count()).map(|fill| (id, Some(fill))));
                }
            }
            let (count, at) = self.units_due.map_or((0, frame.header.at), |(count, _, at)| (count, at));
            self.units_due = Some((count + 1, frame.header.seq, at));
        }
        self.set_view(frame.view());
        self.dirty = true;
    }

    /// The units of the frames taken in since they were last made, made
    /// again once for all of them, with what changed. Made for each, as it
    /// takes milliseconds in a big file, frames came faster than they were
    /// taken in while something moved, and fell further and further behind
    fn settle_units(&mut self) {
        let Some((count, seq, at)) = self.units_due.take() else { return };
        let _span = super::span::span("settle units");
        let strays = self.slot_strays;
        self.rebuild_units();
        {
            let Replaced { start, end, units: before } = std::mem::take(&mut self.replaced);
            let middle = start..self.units.len() - end;
            let was: IdSet<usize> = before.iter().map(|(slot, _)| *slot).collect();
            let now: IdSet<usize> = self.units[middle.clone()].iter().map(|unit| unit.slot).collect();
            let went: Vec<(usize, Rect)> = before.iter().filter(|(slot, _)| !now.contains(slot)).copied().collect();
            let came: Vec<usize> = middle.clone().filter(|&at| !was.contains(&self.units[at].slot)).collect();
            // Those here before too, but drawn in another order
            let old_order: Vec<usize> = before.iter().map(|(slot, _)| *slot).filter(|slot| now.contains(slot)).collect();
            let new_order: Vec<usize> = middle.filter(|&at| was.contains(&self.units[at].slot)).collect();
            let slots: Vec<usize> = new_order.iter().map(|&at| self.units[at].slot).collect();
            let reordered: Vec<usize> = matching::reordered(&old_order, &slots).into_iter().map(|index| new_order[index]).collect();
            // Those keyed by slots hold none that no unit had, so with none
            // gone there's nothing to let go of
            let any_gone = !went.is_empty();
            // Units split into others that draw all they did the same, where
            // they were, change nothing there (see `regroup`), and what
            // they're split into changes as they did
            let mut areas: Vec<Rect> = went.iter().filter(|(slot, _)| !self.regroups.contains_key(slot)).map(|(_, bounds)| *bounds).collect();
            areas.extend(came.iter().map(|&at| &self.units[at]).filter(|unit| !self.regrouped.contains_key(&unit.slot)).map(|unit| unit.bounds));
            areas.extend(reordered.iter().map(|&at| self.units[at].bounds));
            let inherited: Vec<(usize, Instant)> = self.regrouped.iter().filter_map(|(&part, (owner, _))| self.changing.get(owner).map(|&at| (part, at))).collect();
            self.changing.extend(inherited);
            if strays || any_gone {
                let _span = super::span::span("let go of units gone");
                let gone: IdSet<usize> = went.iter().map(|(slot, _)| *slot).collect();
                let all: Option<IdSet<usize>> = strays.then(|| self.units.iter().map(|unit| unit.slot).collect());
                let kept = |slot: &usize| all.as_ref().map_or_else(|| !gone.contains(slot), |all| all.contains(slot));
                self.pictures.retain(|(slot, _, _), _| kept(slot));
                self.thumbs.retain(|(slot, _), _| kept(slot));
                if strays {
                    self.versions.retain(|slot, _| kept(slot));
                    self.sharpened.retain(|slot, _| kept(slot));
                    self.vello_uses.retain(|slot, _| kept(slot));
                } else {
                    let_go(&mut self.versions, &gone);
                    let_go(&mut self.sharpened, &gone);
                    let_go(&mut self.vello_uses, &gone);
                }
                let mut unused = crate::native_renderer::fast::HashSet::default();
                self.image_units.retain(|key, units| {
                    // What a unit was split into isn't drawn again, so it
                    // waits on what that asked for
                    let split = !self.regroups.is_empty() && units.keys().any(|slot| self.regroups.contains_key(slot));
                    match strays {
                        true => units.retain(|slot, _| kept(slot)),
                        false => let_go(units, &gone),
                    }
                    if units.is_empty() && !split {
                        unused.insert(key.clone());
                    }
                    !units.is_empty()
                });
                self.drew_bigger.retain(|key, _| self.image_units.contains_key(key));
                self.forget_unused(unused);
                let gone: Vec<_> = self.rasters.keys().filter(|(slot, ..)| !kept(slot)).copied().collect();
                for key in gone {
                    if let Some(raster) = self.rasters.remove(&key) {
                        self.raster_bytes -= footprint(&raster.image);
                    }
                }
            }
            self.slot_strays = false;
            trace(|| format!("units of frame {seq} and {} before units={} areas={}", count - 1, self.units.len(), areas.len()));
            // An edit is drawn into the whole view at once, each frame. Not
            // so units Figma sends as the view pans to them, or what changes
            // out of view, whose tiles are drawn again as any are
            let seen = self.view.as_ref().is_none_or(|view| {
                let view = Rect::from_xywh(view.x as f32, view.y as f32, view.w as f32, view.h as f32);
                areas.iter().any(|area| Rect::intersects2(area, &view))
            });
            let panning = self.moved.elapsed() < PAN_STILL;
            if seen {
                self.unseen = None;
            } else if !areas.is_empty() && self.opening.is_none_or(|since| since.elapsed() >= OPENING_MOST) {
                let now = Instant::now();
                self.unseen = Some((self.unseen.map_or(now, |(first, _)| first), now));
            }
            if !areas.is_empty() && seen && !panning {
                if self.since_edit() >= EDITING {
                    self.changing.clear();
                }
                let now = Instant::now();
                self.changing.retain(|_, at| at.elapsed() < CHANGED_LATELY);
                // Not those that draw, where they're drawn, what part of a
                // unit gone drew, as what changed is beside them
                let new = came.iter().chain(&reordered).map(|&at| &self.units[at]).filter(|unit| !self.regrouped.contains_key(&unit.slot) && !self.unchanged.contains(&unit.slot));
                self.changing.extend(new.map(|unit| (unit.slot, now)).collect::<Vec<_>>());
                self.edited = Instant::now();
                self.sent = Some(at);
                if self.effects_due.is_empty() {
                    self.effects_since = Instant::now();
                }
                self.effects_due.append(&mut self.effects_new);
            }
            self.effects_new.clear();
            self.drop_tiles(&areas);
        }
    }

    /// Has images only units gone drew, `keys`, not fetched where that's yet
    /// to begin, as those of a page left are had before the next one's
    /// otherwise. They're asked for again once drawn
    fn forget_unused(&mut self, mut keys: crate::native_renderer::fast::HashSet<String>) {
        if keys.is_empty() {
            return;
        }
        for key in self.effects_waiting.iter().flat_map(|(.., on)| on).chain(self.pictures.values().flat_map(|picture| &picture.missing)) {
            keys.remove(key);
        }
        for key in self.requests.forget_only(&keys) {
            self.asked.remove(&key);
        }
    }

    /// Gives back the layers drawing took, keeping what the next draw would
    /// only make again, as an edit's first draw would wait on that
    fn trim(&mut self) {
        let _span = super::span::span("trim");
        self.images_back = 0;
        self.fit_images(false);
        // The whole view before this one only stands in while zooming, and
        // what's shown lets go of textures dropped here once it's done
        if self.last_whole.is_some() {
            self.drop_last_whole();
            self.publish();
        }
        self.drop_passed();
        self.spare.retain(|tex| (tex.width, tex.height) == (TILE, TILE));
        self.scratch.retain(|(ss, _)| *ss == 1);
        // Tiles show the view while Vello's memory is made again
        self.settle_tiles();
        if let Some(vello) = self.vello.as_mut() {
            vello.trim();
        }
        let _ = self.gpu.context.flush_and_submit();
        self.gpu.context.purge_unlocked_resources(skia_safe::gpu::PurgeResourceOptions::AllResources);
        super::committed::trim();
        self.update_memory();
        self.budget = Some(self.gpu.used() + HEADROOM);
        trace(|| format!("trimmed to {} MB in Skia's cache, {} MB used", self.gpu.context.resource_cache_usage().resource_bytes >> 20, self.gpu.used() >> 20));
    }

    /// Images take as much past the process's budget as within it: fewer
    /// has those that come back into view as it moves had again, over and
    /// over, and all that drew them drawn again each time, which takes
    /// more of the GPU, and its memory, than keeping them
    fn images_budget(&self) -> usize {
        budget_of_images() + self.images_back
    }

    /// Whether images take more than they may as the view zooms
    fn past_most(&self) -> bool {
        self.zooms() && self.images.bytes() > self.images_most()
    }

    /// Says what there's room for of sharper copies, and once the view's
    /// stopped, lets go of what it's left behind for those that waited: had
    /// first, they were there at once with it. Once those are all had there's
    /// no such limit, as the levels further out have theirs a tile at a time
    fn make_room(&mut self) {
        let moves = self.moves();
        super::vello::free_sparingly(moves);
        #[cfg(test)]
        if !moves {
            MOST_AT_REST.fetch_max(self.images.bytes() + self.requests.under_way(), std::sync::atomic::Ordering::Relaxed);
        }
        if !moves && std::mem::take(&mut self.room_due) {
            let (budget, coming) = (self.images_budget(), self.requests.sharper());
            if coming > 0 && self.images.bytes() + coming > budget {
                // Down to three quarters of what it's told
                self.fit_images_within((budget.saturating_sub(coming) / 3 * 4).clamp(1, budget), true, true);
                self.fitted_to = self.images.bytes();
                self.fitted = Instant::now();
            }
        }
        self.room_due |= moves;
        self.waited = moves || self.waited && self.requests.waits_in_view();
        let room = match (moves, self.waited) {
            (true, _) => self.images_most().saturating_sub(self.images.bytes()),
            (false, true) => (self.images_most() + ROOM_AT_REST).saturating_sub(self.images.bytes()).max(ROOM_AT_REST),
            (false, false) => usize::MAX,
        };
        self.requests.set_room(room, moves, self.zooms());
    }

    /// Whether the view zooms. A pass can take a slow computer longer than
    /// `SETTLE`, with the zoom it began with still the last there was
    fn zooms(&self) -> bool {
        self.zoom.1.elapsed() < SETTLE || self.zoom.1 >= self.pass_began
    }

    /// Whether it moves at all, as `zooms`
    fn moves(&self) -> bool {
        self.zooms() || self.moved.elapsed() < SETTLE || self.moved >= self.pass_began
    }

    fn images_most(&self) -> usize {
        self.images_budget().max(seen_most())
    }

    /// Whether images past the budget are to be let go of while the view moves
    fn fit_due(&self) -> bool {
        let since = self.fitted.elapsed();
        if since < FIT_AGAIN {
            return false;
        }
        let (held, budget) = (self.images.bytes(), self.images_budget());
        #[cfg(test)]
        if FITS_ALWAYS.load(std::sync::atomic::Ordering::Relaxed) {
            return held > budget;
        }
        if held > budget.max(seen_most()) && held > self.fitted_to + FIT_GREW {
            return true;
        }
        // What the last found goes first, as looking again finds the same,
        // and over thousands of images, which takes longer than `FIT_AGAIN`,
        // did so without end with none let go of
        held > budget && !self.smaller_left() && since > self.fit_took * FIT_SPARING && (since > FIT_SOON || self.kept_for_levels)
    }

    /// Holds the process's GPU memory to what it takes at rest and a little
    /// more: past that, what's kept only in case it's needed again goes,
    /// Skia's spares, textures kept to use again, tiles out of view and
    /// images far from it, and none of it's kept till it's back under
    fn govern(&mut self) {
        let _span = super::span::span("govern");
        let budget = self.budget;
        #[cfg(test)]
        let budget = if PRESSED_IN_TEST.load(std::sync::atomic::Ordering::Relaxed) { Some(0) } else { budget };
        let Some(budget) = budget else { return };
        let was = self.pressed;
        // At rest it takes what it takes, and the budget's set again once
        // it's let go of what moving took; letting go of what's in use
        // then would only have it made again, over and over
        let moving = self.moved.elapsed() < VELLO_STILL || !SETTLE.saturating_sub(self.zoom.1.elapsed()).is_zero();
        self.pressed = moving && self.gpu.used() as u64 > budget as u64;
        if !self.pressed {
            return;
        }
        if !was {
            trace(|| format!("past the GPU budget of {} MB", budget >> 20));
        }
        // But for a few tiles' worth, which the next tiles drawn take at
        // once, rather than each making a texture again, a millisecond each
        let mut kept = 0;
        self.spare.retain(|tex| {
            let tile = Arc::strong_count(tex) == 1 && (tex.width, tex.height) == (TILE, TILE) && kept < SPARE;
            kept += usize::from(tile);
            tile || Arc::strong_count(tex) > 1
        });
        if self.cleaned.elapsed() > Duration::from_millis(100) {
            self.cleaned = Instant::now();
            let _ = self.gpu.context.flush_and_submit();
            self.gpu.context.purge_unlocked_resources(skia_safe::gpu::PurgeResourceOptions::ScratchResourcesOnly);
            self.gpu.context.perform_deferred_cleanup(UNUSED, None);
            super::committed::tidy();
        }
        if self.fit_due() {
            self.fitted = Instant::now();
            self.fit_images(true);
        }
    }

    /// At rest for long, only what the view needs is kept, images as big as
    /// it shows them, as those of places visited since would be for good
    fn sleep(&mut self) {
        self.fit_images_to(0, false);
        self.forget_effects_gone();
        self.kept.lock().unwrap().drop_gone();
        if std::mem::take(&mut self.closed_since) {
            self.forget_images_closed();
        }
        if let Some(tree) = self.tree.as_mut() {
            tree.forest.sweep();
        }
        // Units encoded for the last views: the next view after a rest this
        // long would encode again most of them anyway
        let fragments = std::mem::take(&mut self.fragments);
        self.vello_paths.rest();
        self.release();
        #[cfg(test)]
        GIVING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let since = stirs();
        super::pool::later(move || {
            let_go_in_parts(fragments.into_values().collect(), || stirs() != since);
            super::vello::pack_simple();
            give_heaps_back(since);
        });
        self.spare.retain(|tex| Arc::strong_count(tex) > 1);
        self.asleep = true;
        self.heaps_seen = (Instant::now(), stirs());
    }

    /// Gives back the GPU memory an offscreen render took, whole views drawn
    /// supersampled, which Skia would otherwise keep for reuse
    fn release(&mut self) {
        let _span = super::span::span("release");
        self.fit_images(false);
        self.settle_tiles();
        if let Some(vello) = self.vello.as_mut() {
            vello.release(&self.images);
        }
        self.spare.retain(|tex| (tex.width, tex.height) == (TILE, TILE) || Arc::strong_count(tex) > 1);
        if let Some(maker) = &self.maker {
            maker.ready.lock().unwrap().clear();
        }
        // Surfaces drawn on are made again when next needed
        self.live = None;
        self.scratch.clear();
        let _ = self.gpu.context.flush_submit_and_sync_cpu();
        self.gpu.context.free_gpu_resources();
        super::committed::trim();
        self.update_memory();
    }

    /// Keeps images within `IMAGES_BUDGET`. An image is never made smaller
    /// while it's needed, as that draws again all that uses it, blurrier
    /// till it's had bigger again, so it'd flicker. `soon`, only those
    /// nowhere near the view go
    fn fit_images(&mut self, soon: bool) {
        let started = Instant::now();
        self.fit_images_within(self.images_budget(), soon, true);
        self.fitted_to = self.images.bytes();
        // From when it's done, or a long one would be due again at once
        (self.fitted, self.fit_took) = (Instant::now(), started.elapsed());
    }

    /// Notes in `need` how wide the furthest level and those between draw each
    /// image, and whether ones of them are yet to be drawn with it, or with
    /// others around it. Let go of before that, each was had again as those
    /// were drawn, and had the next drawn again, for good in a file of photos
    /// past the budget. By what's left to do, not for how long, as drawing
    /// and images can each take any time. Returns whether there are any such
    fn levels_draw(&self, need: &mut HashMap<Name, (f64, bool)>) -> bool {
        // Those being drawn for the first time aren't there yet, and are drawn
        // again with the photos that came meanwhile
        let drawing = || self.drawn_tiles.iter().flat_map(|drawn| &drawn.tiles).map(|tile| &tile.key);
        let furthest = self.tiles.keys().chain(drawing()).map(TileKey::px).fold(f32::INFINITY, f32::min);
        if furthest.is_infinite() {
            return false;
        }
        let uses = || self.vello_uses.values().flat_map(|(drawn_px, uses)| uses.iter().map(move |(key, width, at)| (key, *width, *at, *drawn_px)));
        let mut areas: Vec<(Rect, f32)> = Vec::new();
        // Those here that one yet to be begun draws too are kept as big as it
        // takes, as where they reach over the edge of the one just drawn. Nor
        // do any go that one waits for its turn to be drawn again with
        let mut later: Vec<(Rect, f32, bool)> = Vec::new();
        if self.moved.elapsed() >= PAN_STILL {
            if self.unfinished {
                let waits = |key: &TileKey| match self.tiles.get(key) {
                    None => Some(false),
                    Some(tile) => (tile.stale || tile.draft || !tile.lacks.is_empty()).then_some(true),
                };
                later.extend(self.between.iter().filter_map(|key| Some((key.area(), key.px(), waits(key)?))));
            }
            // Not those yet to be begun, which ask for theirs once they are
            let levels = self.between.iter().chain(self.tiles.keys().filter(|key| key.px() == furthest));
            areas.extend(levels.filter(|key| self.is_begun(key)).chain(self.begun_near()).chain(drawing()).map(|key| (key.area(), key.px())));
        }
        let mut unfinished = false;
        need.reserve(self.images.len());
        for (key, width, at, drawn_px) in uses() {
            let px = areas.iter().filter(|(area, _)| Rect::intersects2(&at, area)).map(|(_, px)| *px).reduce(f32::max);
            unfinished |= px.is_some();
            let (soon, waits) = later.iter().filter(|(area, ..)| Rect::intersects2(&at, area)).fold((furthest, false), |(most, any), (_, px, waits)| (most.max(*px), any || *waits));
            let width = width * (px.unwrap_or(furthest).max(soon) / drawn_px.max(1e-6)).min(1.0) as f64;
            match need.get_mut(&**key) {
                Some(entry) => *entry = (entry.0.max(width), entry.1 || waits || px.is_some()),
                None => _ = need.insert(key.clone(), (width, waits || px.is_some())),
            }
        }
        unfinished
    }

    /// Whether tile `key` of the levels further out has been drawn, but not
    /// with all its photos yet
    fn is_begun(&self, key: &TileKey) -> bool {
        if let Some(finishing) = self.finishing.filter(|_| self.crowded) {
            return finishing == *key && (self.unfinished || self.is_short(key));
        }
        self.is_short(key)
    }

    /// The tiles at the view's zoom that reach out of it, or are around it,
    /// drawn but not yet with all their photos. Made smaller before that, as
    /// they're out of view, each was had again for the next part of its tile
    /// drawn, over and over
    fn begun_near(&self) -> impl Iterator<Item = &TileKey> {
        self.tiles.iter().filter(|(key, tile)| key.px() == self.zoom.0 && tile.used == self.frame && self.is_short(key)).map(|(key, _)| key)
    }

    /// The tiles of the view's zoom in `fine`, around the view, that are still
    /// to be drawn, or drawn again with photos to come, and those partly in
    /// it, as an edit in the rest of one draws all it touches again. At rest
    /// those not there yet are only drawn once the view moves on to them
    fn due_near(&self, fine: Rect, seen: Option<Rect>) -> Vec<Rect> {
        let px = self.zoom.0;
        let at = |units: f32| (units * px / TILE as f32).floor() as i32;
        let (across, down) = (at(fine.left)..=at(fine.right), at(fine.top)..=at(fine.bottom));
        let around = down.flat_map(|y| across.clone().map(move |x| TileKey { px: px.to_bits(), x, y }));
        let is_due = |key: &TileKey| match self.tiles.get(key) {
            None => self.unfinished && self.moved.elapsed() < GOES_ON || self.is_drawing(key),
            Some(tile) => tile.stale && self.unfinished || self.is_short(key),
        };
        around.filter(|key| seen.is_some_and(|seen| Rect::intersects2(&key.area(), &seen)) || is_due(key)).map(|key| key.area()).collect()
    }

    /// Whether tile `key` is drawn without all its photos as fine as they'll be
    fn is_short(&self, key: &TileKey) -> bool {
        // With nothing left to draw, one's as it stays, as there's no room
        self.is_drawing(key) || self.tiles.get(key).is_some_and(|tile| self.unfinished && (tile.draft && tile.lacked || self.is_finer_due(key, tile)) || tile.lacks.iter().any(|key| self.coming(key).is_some()))
    }

    /// Whether image `key` stays as big as it is while the zoom does
    fn is_floored(&self, key: &str) -> bool {
        self.floors.get(key).is_some_and(|(_, times, _)| *times >= FLOOR_TIMES)
    }

    /// Whether Skia's to draw image `key`, which has it out of any sheet. Not
    /// only those it had to be taken out for, or made smaller at rest, those
    /// it drew before there were sheets went in one, for the next time to
    /// take them out again
    fn is_alone(&self, key: &str) -> bool {
        self.vello.is_none() || self.alone.contains(key)
    }

    /// Whether photos tile `key` was drawn without are still coming
    fn waits_for_photos(&self, key: &TileKey) -> bool {
        self.image_came_at.elapsed() < LEVELS_WAIT && self.tiles.get(key).is_some_and(|tile| !tile.stale && tile.lacks.iter().any(|key| self.coming(key).is_some()))
    }

    /// About the bytes photo `key` takes once it's come, if it's been asked
    /// for bigger than it's here
    fn coming(&self, key: &str) -> Option<usize> {
        let width = *self.asked.get(key).filter(|_| !key.starts_with(EFFECT) && !self.failed.contains_key(key))?;
        let img = self.images.get(key);
        let (side, narrow) = match img {
            Some(img) => (super::run::fitted(img.original, width) as f64, img.image.width().min(img.image.height()) as f64 / img.image.width().max(img.image.height()) as f64),
            None => (width, 1.0),
        };
        let here = img.is_some_and(|img| img.image.width().max(img.image.height()) as f64 >= side);
        (!here).then_some((side * side * narrow * 4.0 * 4.0 / 3.0) as usize)
    }

    /// `fit_images` within `budget`, which with none is what the view and
    /// what's near it need now
    fn fit_images_to(&mut self, budget: usize, soon: bool) {
        self.fit_images_within(budget, soon, false);
    }

    /// `fit_images_to`, with those to be made smaller made so a few at a time
    /// from the next pass on where that can be `later`, once what's drawn is
    /// shown, as each takes the GPU's driver a while
    fn fit_images_within(&mut self, budget: usize, soon: bool, later: bool) {
        let _span = super::span::span("fit images");
        #[cfg(test)]
        {
            FIT_LOOKS[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(FIT_LOOKS[0].load(std::sync::atomic::Ordering::Relaxed)));
        }
        // As run.rs sizes images it fetches
        let fitted = super::run::fitted;
        // Pictures of other zooms are quick to record again, and hold on to
        // images at the size those zooms took
        let px = self.zoom.0;
        let current = picture_level(px.max(1e-6));
        let exact = exact_level(px);
        if px > 0.0 {
            let unrecorded = &mut self.unrecorded;
            self.pictures.retain(|&(slot, level, _), recorded| {
                let stays = if level >= EXACT_LEVEL {
                    level == exact
                } else if is_draft(level) {
                    (level - DRAFT_LEVEL - current).abs() <= 3
                } else {
                    (level - current).abs() <= 1
                };
                if !stays && !is_draft(level) {
                    unrecorded.insert(slot, (level_px(level), std::mem::take(&mut recorded.uses)));
                }
                stays
            });
        }
        // What's near the view needs its images; elsewhere they can go, as
        // the page's encoded copy is kept, so they come back quickly
        let near: Option<Rect> = self.view.as_ref().map(|view| {
            let area = Rect::from_xywh(view.x as f32, view.y as f32, view.w as f32, view.h as f32);
            area.with_outset((area.width(), area.height()))
        });
        let seen: Option<Rect> = self.view.as_ref().map(|view| Rect::from_xywh(view.x as f32, view.y as f32, view.w as f32, view.h as f32));
        // Where tiles at this zoom are drawn as the view moves: a tile
        // around it, and where it's headed. Further out, only coarse tiles.
        // Tiles are on a grid, so those around reach up to two past its edge
        let fine: Option<Rect> = self.view.as_ref().map(|view| {
            let margin = 2.0 * TILE as f64 / px.max(1e-6) as f64;
            let moving = self.moved.elapsed() < Duration::from_millis(150);
            let (vx, vy) = if moving { (self.velocity.0 * LOOKAHEAD * 2.0, self.velocity.1 * LOOKAHEAD * 2.0) } else { (0.0, 0.0) };
            let grow = if moving { (2f64.powf((self.widening * LOOKAHEAD * 2.0).clamp(0.0, 2.0)) - 1.0) / 2.0 } else { 0.0 };
            let (gx, gy) = (view.w * grow + margin, view.h * grow + margin);
            Rect::from_ltrb((view.x - gx + vx.min(0.0)) as f32, (view.y - gy + vy.min(0.0)) as f32, (view.x + view.w + gx + vx.max(0.0)) as f32, (view.y + view.h + gy + vy.max(0.0)) as f32)
        });
        // Units near the view, whether they're in it, and whether tiles of
        // this zoom draw them
        let near_units: IdMap<usize, (bool, bool)> = self
            .units
            .iter()
            .filter(|unit| near.is_none_or(|near| Rect::intersects2(&unit.bounds, &near)))
            .map(|unit| {
                let shown = seen.is_none_or(|seen| Rect::intersects2(&unit.bounds, &seen));
                (unit.slot, (shown, shown || fine.is_none_or(|fine| Rect::intersects2(&unit.bounds, &fine))))
            })
            .collect();
        // What pictures of this zoom draw them at, those of the zooms either
        // side kept for a while would keep them twice as big
        let mut need: HashMap<Name, f64> = HashMap::with_capacity_and_hasher(self.images.len(), Default::default());
        let mut in_view: crate::native_renderer::fast::HashSet<Name> = crate::native_renderer::fast::HashSet::default();
        // Of those, what tiles of this zoom draw, and the most coarse tiles
        // draw the others at, with whether levels are yet to be drawn with them
        let mut fine_use: crate::native_renderer::fast::HashSet<Name> = crate::native_renderer::fast::HashSet::default();
        let mut coarse_need: HashMap<Name, (f64, bool)> = HashMap::default();
        let mut at_this_zoom: crate::native_renderer::fast::HashSet<usize> = Default::default();
        for (&(slot, level, _), recorded) in &self.pictures {
            let Some(&(shown, close)) = near_units.get(&slot) else {
                continue;
            };
            let this_zoom = level == current || level == exact;
            if this_zoom {
                at_this_zoom.insert(slot);
            }
            for (key, width) in &recorded.uses {
                let entry = noted(&mut need, key, || 0.0);
                if this_zoom {
                    *entry = entry.max(*width);
                }
                if shown {
                    in_view.insert(key.as_str().into());
                }
                // Those of this zoom further out are recorded again, at
                // what's had then, if the view comes back
                if close && (this_zoom || is_draft(level)) {
                    fine_use.insert(key.as_str().into());
                } else if !this_zoom && !is_draft(level) {
                    let entry = &mut noted(&mut coarse_need, key, Default::default).0;
                    *entry = entry.max(*width);
                }
            }
        }
        self.unrecorded.retain(|unit, _| near_units.contains_key(unit) && !at_this_zoom.contains(unit));
        // Till a unit's drawn at this zoom, what it's drawn with at others,
        // or photos in view would be made small just before that
        let other_zooms = self.pictures.iter().filter(|(&(slot, level, _), _)| !is_draft(level) && near_units.contains_key(&slot) && !at_this_zoom.contains(&slot));
        let other_zooms = other_zooms.map(|(&(slot, level, _), recorded)| (slot, level_px(level), &recorded.uses));
        for (unit, drawn_px, uses) in other_zooms.chain(self.unrecorded.iter().map(|(&unit, (drawn_px, uses))| (unit, *drawn_px, uses))) {
            let (shown, close) = near_units[&unit];
            for (key, width) in uses {
                let entry = noted(&mut need, key, || 0.0);
                *entry = entry.max(width * (px / drawn_px.max(1e-6)) as f64);
                if shown {
                    in_view.insert(key.as_str().into());
                }
                if close {
                    fine_use.insert(key.as_str().into());
                }
            }
        }
        // Past the budget, a photo out of view isn't needed by tiles around it
        // once they're drawn, which take several times what's in the view.
        // Those that reach further stay while the view may move on to where
        // they do
        let due = fine.filter(|_| budget > 0 && self.images.bytes() > budget).map(|fine| (fine, self.due_near(fine, seen)));
        let goes_on = self.moved.elapsed() < GOES_ON;
        let is_drawn = |at: &Rect| due.as_ref().is_some_and(|(fine, due)| !(goes_on && !skia_safe::Contains::contains(fine, *at)) && !due.iter().any(|area| Rect::intersects2(at, area)));
        // And what Vello drew them with. Out of the fine tiles' reach, the
        // nearest of the levels between it keeps at rest draw them, which
        // would have them bigger again at once if they were made smaller
        // Past the budget at rest, only those of them still to be drawn need
        // theirs, which `levels_draw` has
        let coarse_px = if due.is_some() && self.moved.elapsed() >= PAN_STILL { 0.0 } else { level_below(px) };
        for (unit, (drawn_px, uses)) in &self.vello_uses {
            if !near_units.contains_key(unit) {
                continue;
            }
            for (key, width, at) in uses {
                // Each image where it is, as a frame of many is one unit
                let shown = seen.is_none_or(|seen| Rect::intersects2(at, &seen));
                let close = shown || fine.is_none_or(|fine| Rect::intersects2(at, &fine)) && !is_drawn(at);
                // At this zoom, whichever level last drew it
                let entry = need.entry(key.clone()).or_insert(0.0);
                *entry = entry.max(width * (px / drawn_px.max(1e-6)) as f64);
                if shown {
                    in_view.insert(key.clone());
                }
                if close {
                    fine_use.insert(key.clone());
                } else {
                    let entry = &mut coarse_need.entry(key.clone()).or_default().0;
                    *entry = entry.max(width * (coarse_px / drawn_px.max(1e-6)).min(1.0) as f64);
                }
            }
        }
        // Nor what the levels further out draw, wherever that is
        self.kept_for_levels = budget > 0 && self.images.bytes() > budget && self.levels_draw(&mut coarse_need);
        // What the view needs as it is now, without what it drew moments ago
        let mut need_now = need.clone();
        let in_view_now = in_view.clone();
        // And the images effects run on, wherever those effects are needed,
        // as they run again on them each time their node changes
        self.vello_in_view.retain(|_, (_, at)| budget > 0 && at.elapsed() < IN_VIEW);
        let seen_at: HashMap<String, Instant> = self.vello_in_view.iter().map(|(key, (_, at))| (key.clone(), *at)).collect();
        for (key, (width, _)) in &self.vello_in_view {
            let entry = noted(&mut need, key, || 0.0);
            *entry = entry.max(*width as f64);
            in_view.insert(key.as_str().into());
        }
        let mut total = self.images.bytes();
        // Past the budget not once they've run, as they take them at their
        // full size however far out the view is, a file's worth of them each
        // time it's opened. They're had again first if they do run again
        let yet_to_run = self.yet_to_run();
        let ran = |effect: &str, on: &EffectImages| (budget == 0 || on.at.elapsed() >= if on.again { NEEDED_FOR } else { RAN_ONCE_FOR }) && !yet_to_run.contains(effect);
        let yet_to_run_on = self.yet_to_run_on();
        let mut waited = yet_to_run_on.clone();
        // And what those that have ran on, with how wide the view shows it,
        // as it is or through them, which ran at a pixel a unit
        let mut ran_on: HashMap<String, f64> = HashMap::default();
        for (effect, on) in &self.effect_images {
            if !ran(effect, on) {
                waited.extend(on.images.iter().map(|(key, _)| key.clone()));
                continue;
            }
            let through = if need_now.contains_key(effect.as_str()) { px as f64 } else { 0.0 };
            for (key, width) in &on.images {
                let shown = ran_on.entry(key.clone()).or_insert_with(|| need_now.get(key.as_str()).copied().unwrap_or(0.0));
                *shown = shown.max(width * through);
            }
        }
        for (effect, on) in &self.effect_images {
            if !need.contains_key(effect.as_str()) || total > budget && ran(effect, on) {
                continue;
            }
            let (shown, close) = (in_view.contains(effect.as_str()), fine_use.contains(effect.as_str()));
            for (key, width) in &on.images {
                let entry = noted(&mut need, key, || 0.0);
                *entry = entry.max(*width);
                if need_now.contains_key(effect.as_str()) {
                    let entry = noted(&mut need_now, key, || 0.0);
                    *entry = entry.max(*width);
                }
                if shown {
                    in_view.insert(key.as_str().into());
                }
                if close {
                    fine_use.insert(key.as_str().into());
                }
            }
        }
        let now = Instant::now();
        for key in need.keys() {
            self.wanted.insert(key.clone(), now);
        }
        // Those that couldn't be had are asked for again once they've
        // waited, as what drew without them doesn't ask again
        let retry: Vec<(String, f64)> = self
            .failed
            .iter()
            .filter(|(key, (at, wait))| at.elapsed() >= *wait && !self.asked.contains_key(key.as_str()))
            .filter_map(|(key, _)| need.get(key.as_str()).filter(|width| **width > 0.0).map(|width| (key.clone(), *width)))
            .collect();
        for (key, width) in retry {
            self.asked.insert(key.clone(), width);
            self.request(&key, width, None);
        }
        for (key, &width) in &need {
            if !in_view.contains(key) && !fine_use.contains(key) {
                continue;
            }
            let entry = self.needed.entry(key.clone()).or_insert((width, now));
            if width >= entry.0 || entry.1.elapsed() >= NEEDED_FOR {
                *entry = (width, now);
            }
        }
        self.needed.retain(|_, (_, at)| at.elapsed() < NEEDED_FOR);
        self.grown.retain(|_, at| at.elapsed() < NEEDED_FOR);
        self.effects_just_came.retain(|_, at| at.elapsed() < EFFECT_NEW);
        self.shrunk.retain(|_, at| at.elapsed() < NEEDED_FOR);
        let zoom = self.zoom.0.to_bits();
        self.floors.retain(|_, (at, ..)| *at == zoom);
        // Those on their way as the view zoomed out came as big as was needed
        // before, bigger than any tile at this zoom has them
        let above = (level_up(px) / px.max(1e-6)) as f64;
        for (key, (_, times, let_go)) in self.floors.iter_mut().filter(|(_, (_, times, let_go))| *times >= FLOOR_TIMES && !let_go) {
            let (Some(img), Some(&width)) = (self.images.get(key), need.get(key.as_str()).filter(|width| **width > 0.0)) else { continue };
            if img.image.width().max(img.image.height()) as u32 > fitted(img.original, width * above) {
                (*times, *let_go) = (0, true);
            }
        }
        let lately = std::mem::take(&mut self.needed);
        let mut no_longer: Vec<String> = Vec::new();
        let needed = |key: &str| lately.get(key).map_or(0.0, |(width, _)| *width);
        trace(|| format!("images {} MB, {} near the view, {} in it{}", total >> 20, need.len(), in_view.len(), if soon { ", soon" } else { "" }));
        // Let go of, once the rest is found
        let mut going: crate::native_renderer::fast::HashSet<String> = Default::default();
        if total > budget {
            // Those not in view, needed longest ago (or never) first, and of
            // those the biggest. What custom effects drew as soon as it's no
            // longer near, however lately it was needed: it's kept in memory
            // too, and comes back in no time
            let can_go = |key: &String, img: &Img| !yet_to_run_on.contains(key) && !(budget > 0 && self.effects_just_came.contains_key(key)) && !in_view.contains(key.as_str()) && !coarse_need.get(key.as_str()).is_some_and(|(_, unfinished)| *unfinished) && !((soon || budget == 0 || key.starts_with(EFFECT)) && need.contains_key(key.as_str())) && (budget == 0 || needed(key) == 0.0 || key.starts_with(EFFECT)) && img.image.width().max(img.image.height()) > PLACEHOLDER;
            // What custom effects drew is kept under more than one key: a
            // texture kept under keys still in use stays as it is, and one
            // let go is let go under each, or making it smaller under one
            // would save nothing
            let (free, kept): (Vec<_>, Vec<_>) = self.images.iter().partition(|(key, img)| can_go(key, img));
            let in_use: crate::native_renderer::fast::HashSet<u32> = kept.into_iter().map(|(_, img)| img.id()).collect();
            let mut seen = crate::native_renderer::fast::HashSet::default();
            let mut aside: Vec<(Option<Instant>, usize, &String)> = free
                .into_iter()
                .filter(|(_, img)| !in_use.contains(&img.id()) && seen.insert(img.id()))
                .map(|(key, img)| (self.wanted.get(key.as_str()).copied(), img.bytes(), key))
                .collect();
            aside.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
            // Where that's not enough, they're made as small as the view
            // needs at once below, not had again for it once this small
            let left = aside.iter().fold(total, |left, (_, bytes, _)| left.saturating_sub(bytes.saturating_sub((PLACEHOLDER * PLACEHOLDER * 4) as usize)));
            if left > budget && budget > 0 && !soon && self.zoom.1.elapsed() >= SETTLE {
                aside.clear();
            }
            for (_, _, key) in aside {
                if total <= budget * 3 / 4 {
                    break;
                }
                total = total.saturating_sub(self.shrinks_by(key));
                going.insert(key.clone());
            }
        }
        let mut halve: Vec<(String, f64, bool)> = Vec::new();
        // However much room is left, those effects have run on that are many
        // times what the view shows of them, as far out: a single one can be
        // 90 MB, for what's a few pixels wide. Closer they're kept, as there
        // effects are edited, and run again each time
        if budget > 0 {
            for (key, width) in ran_on.into_iter().filter(|(key, _)| !waited.contains(key) && !key.starts_with(EFFECT)) {
                let Some(img) = self.images.get(&key) else { continue };
                let kept = img.image.width().max(img.image.height()) as f64;
                let fits = if width > 0.0 { fitted(img.original, width) as f64 } else { PLACEHOLDER as f64 };
                if kept < fits * 4.0 {
                    continue;
                }
                if width > 0.0 {
                    total = total.saturating_sub((img.bytes() as f64 * (1.0 - (fits / kept).powi(2))) as usize);
                    halve.push((key, width, true));
                } else {
                    total = total.saturating_sub(self.shrinks_by(&key));
                    going.insert(key);
                }
            }
        }
        // Zooming, the same for those seen lately. At rest and panning they're
        // made smaller below, at less cost
        let zooming = !SETTLE.saturating_sub(self.zoom.1.elapsed()).is_zero();
        let most = budget.max(seen_most());
        if zooming && budget > 0 && total > most {
            let near = |key: &String| need_now.contains_key(key.as_str()) || waited.contains(key) || self.effects_just_came.contains_key(key) || seen_at.get(key).is_some_and(|at| at.elapsed() < JUST_SEEN);
            // What custom effects drew only with all it's kept under, as below
            let in_use: crate::native_renderer::fast::HashSet<u32> = self.images.iter().filter(|(key, _)| key.starts_with(EFFECT) && near(key)).map(|(_, img)| img.id()).collect();
            let mut once = crate::native_renderer::fast::HashSet::default();
            let mut aside: Vec<(Option<Instant>, usize, &String)> = self
                .images
                .iter()
                .filter(|(key, img)| !near(key) && !going.contains(*key) && img.image.width().max(img.image.height()) > PLACEHOLDER)
                .filter(|(key, img)| !key.starts_with(EFFECT) || !in_use.contains(&img.id()) && once.insert(img.id()))
                .map(|(key, img)| (seen_at.get(key).copied(), img.bytes(), key))
                .collect();
            aside.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
            for (_, _, key) in aside {
                if total <= most {
                    break;
                }
                total = total.saturating_sub(self.shrinks_by(key));
                no_longer.push(key.clone());
                going.insert(key.clone());
            }
        }
        // Those Vello drew far bigger than it showed them are had again at
        // what it showed them at, with a step to spare for zooming in, and
        // swapped in once here. Vello draws from a mipmap level of them as
        // big, so they look the same. While the view moves only past the
        // budget, as those made smaller zooming out are had again zooming
        // back in
        let mut shown = if budget > 0 { std::mem::take(&mut self.vello_shown) } else { HashMap::default() };
        if budget > 0 && total <= budget && self.drawn.elapsed() <= IDLE {
            self.vello_shown_before = std::mem::take(&mut shown);
        } else {
            for (key, width) in self.vello_shown_before.drain() {
                let widest = shown.entry(key).or_insert(0.0);
                *widest = widest.max(width);
            }
        }
        for (key, width) in shown {
            let Some(img) = self.images.get(&key) else { continue };
            if key.starts_with(EFFECT) || img.stale || going.contains(&key) {
                continue;
            }
            // Nor smaller than units near the view need at this zoom: views
            // drawn since may be only coarse tiles around it, which show it
            // small, while it's in view bigger, and it'd be had again and
            // again at each size
            let asked = (width as f64 * super::vello::ASKED).max(need.get(key.as_str()).copied().unwrap_or(0.0)).max(needed(&key));
            let kept = img.image.width().max(img.image.height()) as f64;
            let fits = fitted(img.original, asked) as f64;
            if kept > fits * 2.0 && self.asked.get(&key) != Some(&asked) && !self.is_floored(&key) {
                total = total.saturating_sub((img.bytes() as f64 * (1.0 - (fits / kept).powi(2))) as usize);
                halve.push((key, asked, false));
            }
        }
        // Moving, those only coarse tiles draw are had again at the size
        // they draw them, swapped in once here, so nothing shows blurrier
        if soon && total > budget {
            let mut smaller: Vec<(usize, &String, f64)> = self
                .images
                .iter()
                .filter(|(key, _)| !key.starts_with(EFFECT) && !in_view.contains(key.as_str()) && !fine_use.contains(key.as_str()) && !self.is_floored(*key) && !going.contains(*key))
                .filter_map(|(key, img)| {
                    let width = coarse_need.get(key.as_str()).map(|(width, _)| *width).filter(|width| *width > 0.0)?.max(needed(key));
                    let kept = img.image.width().max(img.image.height()) as f64;
                    let fits = fitted(img.original, width) as f64;
                    (kept > fits).then(|| ((img.bytes() as f64 * (1.0 - (fits / kept).powi(2))) as usize, key, width))
                })
                .collect();
            smaller.sort_by(|a, b| b.0.cmp(&a.0));
            for (saving, key, width) in smaller {
                if total <= budget * 3 / 4 {
                    break;
                }
                total = total.saturating_sub(saving);
                halve.push((key.clone(), width, false));
            }
        }
        // Those in view alone past it, as far out with many images each
        // zoomed in on before: each more than twice what it's drawn at is
        // had again at that, the same on screen
        if total > budget && budget > 0 {
            let mut smaller: Vec<(usize, &String, f64)> = self
                .images
                .iter()
                .filter(|(key, _)| !key.starts_with(EFFECT) && !self.is_floored(*key) && !going.contains(*key))
                .filter_map(|(key, img)| {
                    let width = need.get(key.as_str()).filter(|width| **width > 0.0)?.max(needed(key));
                    let kept = img.image.width().max(img.image.height()) as f64;
                    let fits = fitted(img.original, width) as f64;
                    (kept > fits * 2.0).then(|| ((img.bytes() as f64 * (1.0 - (fits / kept).powi(2))) as usize, key, width))
                })
                .collect();
            smaller.sort_by(|a, b| b.0.cmp(&a.0));
            for (saving, key, width) in smaller {
                if total <= budget * 3 / 4 {
                    break;
                }
                total = total.saturating_sub(saving);
                halve.push((key.clone(), width, false));
            }
        }
        // Past it still, those kept bigger than the view needs now, for the
        // view as it was moments ago, are had at what it needs now: first
        // those out of it, the biggest first, at what tiles around it or
        // coarse tiles draw them at, then those in it kept bigger than draws
        // any differently, as zooming out. Kept as big as each was
        // needed lately, zooming in and out over many images kept each as
        // big as it showed close up, many times what any one view needs.
        // While zooming only past what may be seen lately, and no further
        // than that, as those made smaller as the view zooms out are had
        // again as it zooms back in, blurry meanwhile, and all that draws
        // them drawn again. With no limit then, a quick zoom in on a file
        // of 250 had 287 MB of them at once
        let (past, down_to) = if zooming { (most, most) } else { (budget, budget * 3 / 4) };
        let mut out_of_view: crate::native_renderer::fast::HashSet<String> = Default::default();
        if total > past && budget > 0 {
            let mut smaller: Vec<(bool, usize, &String, f64)> = self
                .images
                .iter()
                .filter(|(key, img)| !key.starts_with(EFFECT) && !img.stale && !self.is_floored(*key) && !going.contains(*key) && !yet_to_run_on.contains(*key))
                .filter_map(|(key, img)| {
                    let shown = in_view_now.contains(key.as_str());
                    let width = if shown || fine_use.contains(key.as_str()) { need_now.get(key.as_str()).copied() } else { coarse_need.get(key.as_str()).map(|(width, _)| *width) };
                    let width = width.unwrap_or(0.0) * if shown { DRAWS_SAME } else { 1.0 };
                    let kept = img.image.width().max(img.image.height()) as f64;
                    let fits = fitted(img.original, width) as f64;
                    (if width == 0.0 { kept > fits * 2.0 } else { kept > fits }).then(|| (shown, (img.bytes() as f64 * (1.0 - (fits / kept).powi(2))) as usize, key, width))
                })
                .collect();
            smaller.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
            let (mut now, mut unseen) = (Vec::new(), Vec::new());
            for (shown, saving, key, width) in smaller {
                if total <= down_to {
                    break;
                }
                total = total.saturating_sub(saving);
                if !shown {
                    unseen.push(key.clone());
                }
                // On its way as small already
                if self.asked.get(key) != Some(&width) {
                    now.push((key, width));
                }
            }
            trace(|| format!("images past the budget: {} made as small as the view needs now", now.len()));
            // Back for a tile out of view is no reason to keep more of them
            out_of_view.extend(unseen.iter().cloned());
            self.unseen_gone.extend(unseen);
            let keys: crate::native_renderer::fast::HashSet<&String> = now.iter().map(|(key, _)| *key).collect();
            halve.retain(|(key, _, forced)| *forced || !keys.contains(key));
            halve.extend(now.into_iter().map(|(key, width)| (key.clone(), width, true)));
        }
        self.needed = lately;
        for key in no_longer {
            self.needed.remove(key.as_str());
        }
        let widths = halve.into_iter().map(|(key, width, forced)| (key, Some(width), forced));
        let smaller = going.into_iter().map(|key| (key, None, true)).chain(widths).map(|(key, width, forced)| Smaller { asked: self.asked.get(&key).copied(), shown: self.vello_in_view.get(&key).map(|(width, _)| *width), out_of_view: out_of_view.contains(&key), key, width, forced }).collect();
        if later {
            // What custom effects drew is left out above, and comes after
            self.effects_after = (budget > 0 && !zooming && self.images.bytes() > budget).then(|| need_now.iter().filter(|(key, _)| key.starts_with(EFFECT)).map(|(key, width)| (key.to_string(), *width)).collect::<HashMap<_, _>>()).filter(|needed| !needed.is_empty());
            self.halve_later = smaller;
            self.smaller_found = Instant::now();
            self.drawn_since.clear();
        } else {
            self.make_smaller(smaller, Duration::MAX);
        }
        if budget == 0 {
            // What custom effects drew is had back as big as the view shows
            // it, as it's kept here. Tiles from before it was made smaller
            // still show it sharp, but would be blurred once drawn again,
            // for as long as setting up to run effects takes. Not those on their
            // way already, which tiles that show them small wait for
            let back: Vec<(String, f64)> = need_now
                .iter()
                .filter(|(key, &width)| key.starts_with(EFFECT) && in_view_now.contains(*key) && self.is_lessened(key, width) && self.asked.get(&***key).is_none_or(|asked| width > asked * 1.05) && self.kept.lock().unwrap().has(key))
                .map(|(key, &width)| (key.to_string(), width))
                .collect();
            self.make_smaller_at_rest(need_now);
            self.ask(&back, None);
            self.for_next.extend(back.into_iter().map(|(key, _)| key));
        }
        let most = if budget == 0 { placeholders() } else { placeholders() * 2 };
        match later {
            true => self.small_after = Some((need, most)),
            false => self.drop_small(need, most),
        }
    }

    /// Makes images kept bigger than what's in the view has needed for
    /// `UNSEEN_FOR` as small as it does, or as the levels further out draw
    /// them, however much room there is and whether or not the view's moving. Only big ones, as
    /// small ones take little each and are soon in view again, unless there
    /// are thousands
    fn lessen_unseen(&mut self) {
        let _span = super::span::span("lessen unseen");
        let now = Instant::now();
        self.left_behind.1 = now;
        let Some(view) = self.view.as_ref().filter(|_| self.zoom.0 > 0.0) else { return };
        // Not back till all are gone: those kept smaller would then all be
        // taken for ones still to come
        let small = self.images.iter().filter(|(key, img)| !key.starts_with(EFFECT) && img.image.width().max(img.image.height()) <= SMALL_SIDE && !super::run::always_whole(img.original)).count();
        let floor = super::run::floor_of(small, many_small());
        let now_at = &super::run::IMAGE_FLOOR_NOW;
        if self.images.is_empty() {
            now_at.store(floor, std::sync::atomic::Ordering::Relaxed);
        } else if now_at.fetch_min(floor, std::sync::atomic::Ordering::Relaxed) > floor {
            trace(|| format!("{small} small images of {}, kept {floor} pixels big from now on", self.images.len()));
        }
        let many = now_at.load(std::sync::atomic::Ordering::Relaxed) < super::run::floor_of(0, 0);
        let is_big = |img: &Img| {
            let side = img.image.width().max(img.image.height());
            side > PLACEHOLDER || many && side <= SMALL_SIDE
        };
        let mut big: HashMap<&str, f64> = self.images.iter().filter(|(key, img)| !key.starts_with(EFFECT) && !img.stale && is_big(img)).map(|(key, _)| (key.as_str(), 0.0)).collect();
        // Skia's pictures and effects say otherwise what they need, and
        // they're made smaller with those, see `fit_images_within`
        let effects = self.effect_images.values().flat_map(|on| on.images.iter().map(|(key, _)| key)).chain(self.effects_waiting.iter().flat_map(|(.., on)| on));
        for key in self.pictures.values().flat_map(|recorded| recorded.uses.iter().map(|(key, _)| key)).chain(effects) {
            big.remove(key.as_str());
        }
        // Not around it, where tiles are drawn by then: that's several times
        // what's in view
        let px = self.zoom.0;
        let seen = Rect::from_xywh(view.x as f32, view.y as f32, view.w as f32, view.h as f32);
        for (drawn_px, uses) in self.vello_uses.values() {
            for (key, width, at) in uses {
                if let Some(widest) = big.get_mut(&**key).filter(|_| Rect::intersects2(at, &seen)) {
                    // Tiles are drawn a level up
                    *widest = widest.max(width * (level_up(px) / drawn_px.max(1e-6)) as f64);
                }
            }
        }
        // As wide as the levels further out draw the others, which an edit
        // out of view has drawn again: any smaller, those would be had again
        // for it, and all around them drawn again as each came
        let furthest = self.tiles.keys().map(TileKey::px).reduce(f32::min).unwrap_or(0.0);
        let levels = self.between.iter().filter(|_| self.moved.elapsed() >= PAN_STILL);
        let levels = levels.chain(self.tiles.keys().filter(|key| key.px() == furthest)).map(|key| (key.area(), key.px(), self.is_begun(key)));
        let levels: Vec<(Rect, f32, bool)> = levels.chain(self.begun_near().map(|key| (key.area(), key.px(), true))).collect();
        let mut coarse: HashMap<&str, (f64, bool)> = HashMap::default();
        for (drawn_px, uses) in self.vello_uses.values() {
            for (key, width, at) in uses.iter().filter(|(key, ..)| big.get(&**key) == Some(&0.0)) {
                let (wide, unfinished) = coarse.entry(key).or_default();
                let mut finest = furthest;
                for (_, level, begun) in levels.iter().filter(|(area, ..)| Rect::intersects2(at, area)) {
                    finest = finest.max(*level);
                    *unfinished |= begun;
                }
                *wide = wide.max(width * (finest / drawn_px.max(1e-6)).min(1.0) as f64);
            }
        }
        // Those in view that a tile's still to be drawn finer with, where they
        // came out coarser: made as small as that took, each was had again for
        // it, till the tile was left coarser for good
        let finer: Vec<Rect> = self.begun_near().map(TileKey::area).collect();
        let uses = self.vello_uses.values().flat_map(|(_, uses)| uses).filter(|_| !finer.is_empty());
        let awaited: super::fast::HashSet<&str> = uses.filter(|(key, _, at)| big.get(&**key).is_some_and(|width| *width > 0.0) && finer.iter().any(|area| Rect::intersects2(at, area))).map(|(key, ..)| &**key).collect();
        let mut since = std::mem::take(&mut self.left_behind.0);
        let mut kept_since = HashMap::default();
        let mut smaller = Vec::new();
        for (key, width) in big {
            let img = &self.images[key];
            let shown = width > 0.0;
            let width = if shown {
                if self.is_floored(key) || awaited.contains(key) {
                    continue;
                }
                width
            } else {
                let (wide, unfinished) = coarse.get(key).copied().unwrap_or_default();
                if unfinished {
                    continue;
                }
                let side = if img.image.width().max(img.image.height()) > PLACEHOLDER { UNSEEN_KEPT } else { 1.0 };
                wide.max(side * img.original.0 as f64 / img.original.0.max(img.original.1).max(1) as f64)
            };
            let kept = img.image.width().max(img.image.height()) as u32;
            if kept / super::run::fitted(img.original, width).max(1) < 2 {
                continue;
            }
            // Kept till it's made smaller, as what's left of them for later
            // passes is dropped as the view moves on
            let from = since.remove(key).unwrap_or(now);
            kept_since.insert(key.to_string(), from);
            if from.elapsed() < UNSEEN_FOR {
                continue;
            }
            smaller.push((shown, Smaller { asked: self.asked.get(key).copied(), shown: self.vello_in_view.get(key).map(|(width, _)| *width), key: key.to_string(), width: Some(width), forced: true, out_of_view: !shown }));
        }
        self.left_behind.0 = kept_since;
        self.left_behind_took = now.elapsed();
        if smaller.is_empty() {
            return;
        }
        trace(|| format!("{} images unseen as big for a while, of {} MB", smaller.len(), self.images.bytes() >> 20));
        for (_, next) in smaller.iter().filter(|(shown, _)| !shown) {
            // It came bigger soon after it was made smaller, while in view
            self.floors.remove(&next.key);
        }
        self.unseen_gone.extend(smaller.iter().map(|(_, next)| next.key.clone()));
        self.smaller_found = now;
        self.make_smaller(smaller.into_iter().map(|(_, next)| next).collect(), MAKE_SMALLER_A_PASS);
        self.update_memory();
    }

    /// Lets go of small copies of images not in `need`, past `most` bytes
    fn drop_small(&mut self, need: HashMap<Name, f64>, most: usize) {
        let images = &self.images;
        self.wanted.retain(|key, _| images.contains_key(&**key));
        // Small copies of images far off are let go past their own budget,
        // those needed longest ago first, and of those the biggest. The
        // biggest first, panning back and forth over a file of many images
        // let go of those just passed over as soon as those far off.
        // Not with tiles still to draw or images on their way, as the
        // furthest level's draw all of them: let go before that, each had
        // again draws those tiles again, which has others let go meanwhile
        // had again, over and over for as long as the file's open
        let coming = || self.asked.keys().any(|key| !key.starts_with(EFFECT) && !self.images.contains_key(key) && !self.failed.contains_key(key));
        let mut small: Vec<(Option<Instant>, String, usize)> = self
            .images
            .iter()
            .filter(|(key, img)| !key.starts_with(EFFECT) && !need.contains_key(key.as_str()) && img.image.width().max(img.image.height()) <= PLACEHOLDER)
            .map(|(key, img)| (self.wanted.get(key.as_str()).copied(), key.clone(), img.bytes()))
            .collect();
        let mut kept: usize = small.iter().map(|(.., bytes)| bytes).sum();
        if kept > most && !self.unfinished && !coming() {
            small.sort_by(|a, b| a.0.cmp(&b.0).then(b.2.cmp(&a.2)));
            let mut gone = Vec::new();
            for (_, key, bytes) in small {
                if kept <= most {
                    break;
                }
                self.images.remove(&key);
                self.asked.remove(&key);
                kept -= bytes;
                gone.push(key);
            }
            self.forget_images(&gone);
        }
        if !self.unfinished && self.effects_running.is_empty() && self.effects_waiting.is_empty() {
            self.drop_stand_ins(&need, most);
        }
    }

    /// Lets go of small copies of what custom effects drew for nodes as they
    /// were before edits, one for each step of a slider, past `most` bytes,
    /// the oldest first. Those also kept for a node that's here, or that
    /// something near the view draws, stay
    fn drop_stand_ins(&mut self, need: &HashMap<Name, f64>, most: usize) {
        let live = |key: &str| {
            need.contains_key(key) || tree_effect_of(key).is_some_and(|(id, content, _)| self.tree.as_ref().is_some_and(|tree| tree.node(id).is_some() && tree.content(id) == content))
        };
        // By texture, whose ids go up, as each is kept under up to three keys
        let mut aside: std::collections::BTreeMap<u32, (usize, bool, Vec<String>)> = Default::default();
        for (key, img) in self.images.iter().filter(|(key, _)| key.starts_with(EFFECT)) {
            let small = img.image.width().max(img.image.height()) <= PLACEHOLDER;
            let (bytes, stays, keys) = aside.entry(img.id()).or_default();
            *bytes = img.bytes();
            *stays |= !small || live(key);
            keys.push(key.clone());
        }
        aside.retain(|_, (_, stays, _)| !*stays);
        let mut kept: usize = aside.values().map(|(bytes, ..)| bytes).sum();
        let mut gone = Vec::new();
        for (bytes, _, keys) in aside.into_values() {
            if kept <= most {
                break;
            }
            kept -= bytes;
            for key in keys {
                self.images.remove(&key);
                self.asked.remove(&key);
                gone.push(key);
            }
        }
        self.forget_images(&gone);
    }

    /// Forgets what's noted of effects of nodes gone or changed since, once
    /// none's on its way that could still draw for them
    fn forget_effects_gone(&mut self) {
        let Some(tree) = self.tree.as_ref().filter(|_| self.effects_running.is_empty()) else { return };
        let images = &self.images;
        let gone = |key: &str| {
            key.starts_with(EFFECT) && !images.contains_key(key) && tree_effect_of(key).is_none_or(|(id, content, _)| tree.node(id).is_none() || tree.content(id) != content)
        };
        self.lessened.retain(|key| !gone(key));
        self.for_next.retain(|key| !gone(key));
        self.failed.retain(|key, _| !gone(key));
        self.waiting_areas.retain(|key, _| !gone(key));
        self.image_units.retain(|key, _| !gone(key));
        self.drew_bigger.retain(|key, _| !gone(key));
        self.effect_nodes.retain(|key, _| !gone(key));
        self.effect_last.retain(|key, _| !gone(key));
        // Those had already come, or there'd be runs left to skip
        self.kept.lock().unwrap().stale.clear();
    }

    /// `shrink`, with the same small copy under the other keys what custom
    /// effects drew is kept under, each noted in `gone`
    fn shrink_shared(&mut self, sheet: &mut Option<Surface>, key: &str, total: usize, gone: &mut Vec<String>) -> usize {
        let Some(id) = self.images.get(key).map(|img| img.id()) else {
            return total;
        };
        let total = self.shrink(sheet, key, total);
        if let Some(small) = self.images.get(key).filter(|_| key.starts_with(EFFECT)).cloned() {
            let others: Vec<String> = self.images.iter().filter(|(other, img)| *other != key && img.id() == id).map(|(other, _)| other.clone()).collect();
            for other in others {
                self.images.change(&other, |img| *img = Img { stale: img.stale, ..small.clone() });
                self.asked.remove(&other);
                self.lessened.insert(other.clone());
                self.note_resized(&other);
                gone.push(other);
            }
        }
        total
    }

    /// Bytes `shrink` saves with image `key`
    fn shrinks_by(&self, key: &str) -> usize {
        self.images.get(key).map_or(0, |img| {
            let scale = PLACEHOLDER as f64 / img.image.width().max(img.image.height()) as f64;
            let small = img.image.width() as f64 * img.image.height() as f64 * 4.0 * scale * scale;
            if scale < 1.0 { img.bytes().saturating_sub(small as usize) } else { 0 }
        })
    }

    /// Keeps image `key` as a small copy, shown where it's drawn till it's
    /// asked for again at the size needed, rather than nothing. Returns
    /// `total` less what that saves
    fn shrink(&mut self, sheet: &mut Option<Surface>, key: &str, total: usize) -> usize {
        let _span = super::span::span("shrink");
        let _purpose = super::gpu_census::purpose("image");
        let Some(img) = self.images.remove(key) else {
            return total;
        };
        self.asked.remove(key);
        let bytes = img.bytes();
        let (w, h) = (img.image.width(), img.image.height());
        let scale = PLACEHOLDER as f32 / w.max(h) as f32;
        if scale >= 1.0 {
            self.images.insert(key.to_string(), img);
            return total;
        }
        let (sw, sh) = (((w as f32 * scale).round() as i32).max(1), ((h as f32 * scale).round() as i32).max(1));
        let sampling = super::draw::sampled(&img.image, FilterMode::Linear, MipmapMode::Linear);
        let mut paint = Paint::default();
        paint.set_blend_mode(skia_safe::BlendMode::Src);
        // Kept on the GPU without mipmaps, as reading it back to make them
        // waits on all the GPU has to do, once per image let go, which
        // stalled moving the view (see `draw::sampled`)
        let Some(image) = drawn_smaller(&mut self.gpu, sheet, &img.image, (sw, sh), sampling, &paint) else {
            return total - bytes;
        };
        let small = Img { image, original: img.original, area: img.area, opaque: img.opaque, stale: img.stale, uploaded: None, known: None, cell: None };
        let total = total - bytes + small.bytes();
        self.images.insert(key.to_string(), small);
        self.lessened.insert(key.to_string());
        self.note_drew(key, w.max(h));
        self.note_resized(key);
        total
    }

    /// Whether there are images found to be made smaller, or small copies to
    /// let go of after
    fn smaller_left(&self) -> bool {
        !self.halve_later.is_empty() || self.effects_after.is_some() || self.small_after.is_some()
    }

    /// Makes a few milliseconds' worth of them smaller, but not of those
    /// found for a view long gone by, which are looked for again. Zooming with
    /// no room left, those out of the view still are, as each pass can take a
    /// slow computer that long
    fn make_smaller_later(&mut self) {
        let mut later = std::mem::take(&mut self.halve_later);
        if self.moved > self.smaller_found && self.smaller_found.elapsed() > FIT_SOON && !self.past_most() {
            (self.effects_after, self.small_after) = (None, None);
            return;
        }
        // Another zoom needs others, but for those out of the view, or with
        // the zoom changing each frame none ever were
        if self.zoom.1 > self.smaller_found {
            (self.effects_after, self.small_after) = (None, None);
            later.retain(|next| next.width.is_none() || next.out_of_view);
        }
        if !later.is_empty() || self.effects_after.is_some() {
            self.make_smaller(later, MAKE_SMALLER_A_PASS);
        } else if let Some((mut need, most)) = self.small_after.take() {
            need.extend(self.drawn_since.drain().map(|key| (key.into(), 0.0)));
            self.drop_small(need, most);
        }
        self.fitted_to = self.fitted_to.min(self.images.bytes());
        self.update_memory();
    }

    /// Whether small images may be spread over more heaps than they need
    fn gather_due(&self) -> bool {
        #[cfg(test)]
        if GATHERS.load(std::sync::atomic::Ordering::Relaxed) == 0 {
            return false;
        }
        !self.gathering.0.is_empty() || self.gathered.0.elapsed() > GATHER_AGAIN && self.gpu.smaller.held() != self.gathered.1
    }

    /// Moves a millisecond's worth of the small images left here and there in
    /// heaps nearly empty together, for those heaps to go. They're the same
    /// after, so nothing's drawn again
    fn gather(&mut self) {
        let _span = super::span::span("gather images");
        let _purpose = super::gpu_census::purpose("image");
        let started = Instant::now();
        if self.gathering.0.is_empty() {
            let from = self.gpu.smaller.gather();
            if from.is_empty() {
                self.gathered = (started, self.gpu.smaller.held());
                return;
            }
            trace(|| format!("small images to move together out of {} textures, of {:?} heaps and sheets with them", from.len(), self.gpu.smaller.held()));
            self.gathering = (self.images.keys().filter(|key| !key.starts_with(EFFECT)).cloned().collect(), from);
        }
        let moved = |vello: &mut Option<super::vello::Vello>, images: &Images, key: &str| {
            #[cfg(test)]
            GATHERED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if let (Some(vello), Some(img)) = (vello.as_mut(), images.get(key)) {
                vello.moved(key, img);
            }
        };
        // Skia's pictures would hold on to where they were
        let used: crate::native_renderer::fast::HashSet<&String> = self.pictures.values().flat_map(|recorded| recorded.uses.iter().map(|(key, _)| key)).collect();
        while !self.gathering.0.is_empty() && started.elapsed() < GATHER_A_PASS {
            let mut moving: Vec<(String, Image)> = Vec::new();
            while moving.len() < GATHERED_AT_ONCE && started.elapsed() < GATHER_A_PASS {
                let Some(key) = self.gathering.0.pop() else { break };
                let Some(img) = self.images.get(&key).filter(|img| img.cell.is_some() || !used.contains(&key)) else { continue };
                if let Some(cell) = &img.cell {
                    if self.gathering.1.contains(&(cell.texture.as_raw() as usize)) {
                        if let Some(cell) = self.gpu.to_cell(img, 0) {
                            self.images.change(&key, |img| img.cell = Some(cell));
                            moved(&mut self.vello, &self.images, &key);
                        }
                    }
                    continue;
                }
                let at = gpu::images::get_backend_texture_from_image(&img.image, false).and_then(|(backend, _)| backend.d3d_texture_resource_info()).map(|info| info.resource.as_raw() as usize);
                if at.is_some_and(|at| self.gathering.1.contains(&at)) {
                    moving.push((key, img.image.clone()));
                }
            }
            if moving.is_empty() {
                continue;
            }
            let Some(again) = self.gpu.again(&moving.iter().map(|(_, image)| image).collect::<Vec<_>>()) else {
                self.gathering = Default::default();
                break;
            };
            for ((key, _), image) in moving.iter().zip(again) {
                let Some(image) = image else { continue };
                self.images.moved(key, image);
                moved(&mut self.vello, &self.images, key);
                if let Some(tree) = &self.tree {
                    tree.forget_patterns(Some(key));
                }
            }
        }
        if self.gathering.0.is_empty() {
            self.gathering.1 = Default::default();
            if let Some(vello) = self.vello.as_mut() {
                vello.drop_sheets();
            }
            self.gathered = (Instant::now(), self.gpu.smaller.held());
        }
    }

    /// Has images `smaller` kept at what each width takes. Where that's a
    /// mipmap level of what's kept, the level is copied on the GPU, so it's
    /// at once and draws as it did, rather than fetched, decoded and
    /// uploaded again behind the images still loading. Others are asked for
    /// again. Those not needed are let go of, see `shrink`. What takes longer
    /// than `most` is left for the passes after, and what's been asked for at
    /// another size by then, shown wider, or drawn with where it was to be let
    /// go of, stays
    fn make_smaller(&mut self, smaller: Vec<Smaller>, most: Duration) {
        let _span = super::span::span("make smaller");
        let _purpose = super::gpu_census::purpose("image");
        let started = Instant::now();
        #[cfg(test)]
        let most = if most < Duration::MAX && MADE_SMALLER.no_time.load(std::sync::atomic::Ordering::Relaxed) { Duration::ZERO } else { most };
        let mut made = 0;
        // What they're made from, kept till the GPU has read them (see
        // `Gpu::flush`)
        let mut from: Vec<Image> = Vec::new();
        let (mut recorded, mut gone) = (0, Vec::new());
        let mut sheet = None;
        let yet_to_run_on = self.yet_to_run_on();
        let mut smaller = smaller.into_iter();
        while let Some(next) = smaller.next() {
            if recorded == MADE_SMALLER_AT_ONCE {
                let _ = self.gpu.context.flush_and_submit();
                from.clear();
                recorded = 0;
            }
            // A few milliseconds' worth a pass, the rest at the next
            if recorded == 0 && made + gone.len() > 0 && started.elapsed() >= most {
                self.halve_later = std::iter::once(next).chain(smaller).collect();
                break;
            }
            let Smaller { key, width, forced, shown, asked, .. } = next;
            let needed = match width {
                None => self.drawn_since.contains(&key),
                Some(_) => self.vello_in_view.get(&key).is_some_and(|(width, _)| shown.is_none_or(|shown| *width > shown)),
            };
            if needed || self.asked.get(&key) != asked.as_ref() {
                continue;
            }
            // Nor one effects wait to have bigger, which on its way would be
            // taken for one of a view gone by, and they'd never run
            if yet_to_run_on.contains(&key) {
                continue;
            }
            let Some(width) = width else {
                self.shrink_shared(&mut sheet, &key, self.images.bytes(), &mut gone);
                gone.push(key);
                recorded += 1;
                continue;
            };
            if self.is_floored(&key) || (!forced && self.grown.get(&key).is_some_and(|at| at.elapsed() < NEEDED_FOR)) {
                continue;
            }
            let Some(img) = self.images.get(&key) else { continue };
            let kept = img.image.width().max(img.image.height()) as u32;
            let fits = super::run::fitted(img.original, width).max(1);
            let halvings = (kept / fits).max(1).ilog2();
            // One nothing shows isn't had again to be a little smaller yet,
            // as what stands in for it, which isn't one of its levels
            let level = halvings > 0 && (width == 0.0 || kept >> halvings == fits);
            // On its way as big already. One that's here to be made smaller is
            // all the same, as it was asked for before so many had each kept
            // smaller, see `floor_of`, and stayed twice as big for good
            if asked == Some(width) && !level {
                continue;
            }
            self.asked.insert(key.clone(), width);
            if kept == fits || width == 0.0 && !level {
                continue;
            }
            self.shrunk.insert(key.clone(), Instant::now());
            let alone = self.is_alone(&key);
            match level.then(|| halved(&mut self.gpu, &mut sheet, img, halvings, alone)).flatten() {
                Some(small) => {
                    from.push(img.image.clone());
                    (made, recorded) = (made + 1, recorded + 1);
                    self.take_image(key.clone(), small, false);
                    self.lessened.insert(key);
                }
                None => self.request(&key, width, None),
            }
        }
        if recorded > 0 {
            let _ = self.gpu.context.flush_and_submit();
        }
        if made + gone.len() > 0 {
            #[cfg(test)]
            if most < Duration::MAX {
                MADE_SMALLER.most.fetch_max(made + gone.len(), std::sync::atomic::Ordering::Relaxed);
                MADE_SMALLER.all.fetch_add(made + gone.len(), std::sync::atomic::Ordering::Relaxed);
            }
            trace(|| format!("made {made} images smaller on the GPU, let go of {}, in {:.1}ms, {} left", gone.len(), started.elapsed().as_secs_f64() * 1000.0, self.halve_later.len()));
        }
        drop(from);
        self.forget_images(&gone);
        if self.halve_later.is_empty() {
            if let Some(needed) = self.effects_after.take().filter(|_| self.images.bytes() > self.images_budget()) {
                self.make_effects_smaller(&needed);
            }
        }
    }

    /// Has what custom effects drew kept no bigger than it comes for tiles a
    /// level above the view, which `needed` is for. What's asked for bigger
    /// again after isn't made smaller again at this zoom, see `floors`
    fn make_effects_smaller(&mut self, needed: &HashMap<String, f64>) {
        let _purpose = super::gpu_census::purpose("image");
        let above = (level_up(self.zoom.0) / self.zoom.0.max(1e-6)) as f64;
        // By texture, as each is kept under up to three keys
        let mut shared: HashMap<u32, (f64, Vec<String>)> = HashMap::default();
        for (key, img) in self.images.iter().filter(|(key, _)| key.starts_with(EFFECT)) {
            let (width, keys) = shared.entry(img.id()).or_default();
            *width = width.max(needed.get(key).copied().unwrap_or(0.0) * above);
            keys.push(key.clone());
        }
        let started = Instant::now();
        // Kept till the GPU has read them, as in `make_smaller`
        let mut from: Vec<Image> = Vec::new();
        let mut sheet = None;
        for (width, keys) in shared.into_values() {
            if width <= 0.0 || keys.iter().any(|key| self.is_floored(key)) {
                continue;
            }
            if started.elapsed() >= MAKE_SMALLER_A_PASS {
                break;
            }
            let Some(img) = self.images.get(&keys[0]) else { continue };
            let halvings = super::effects::halvings_left(img.original, img.image.width().max(img.image.height()) as u32, width);
            if halvings == 0 {
                continue;
            }
            let Some(small) = halved(&mut self.gpu, &mut sheet, img, halvings, true) else { continue };
            from.push(img.image.clone());
            for key in keys {
                self.images.change(&key, |img| img.image = small.image.clone());
                // Never as more than was: what's on its way may be smaller
                // than this, and would never be had bigger
                if let Some(asked) = self.asked.get_mut(&key) {
                    *asked = asked.min(width);
                }
                self.note_resized(&key);
                self.shrunk.insert(key, Instant::now());
            }
        }
        if !from.is_empty() {
            let _ = self.gpu.context.flush_and_submit();
            self.update_memory();
            trace(|| format!("made {} effects' images smaller, {} MB left", from.len(), self.images.bytes() >> 20));
        }
    }

    /// Has images kept no more than twice as big as the tiles a level above
    /// the view, which `needed` is for, take them, for those not to have them
    /// again as it moves on. Each is a mipmap level of what's kept, and what's
    /// drawn with them stays as it is, as drawn again it could ask for them
    /// bigger, over and over
    fn make_smaller_at_rest(&mut self, needed: HashMap<Name, f64>) {
        let _purpose = super::gpu_census::purpose("image");
        // Kept till the GPU has read them, as in `make_smaller`
        let mut from: Vec<Image> = Vec::new();
        let mut sheet = None;
        let mut resized = Vec::new();
        let was = self.images.bytes();
        let above = (level_up(self.zoom.0) / self.zoom.0.max(1e-6)) as f64;
        // What custom effects drew is kept under more than one key
        let mut shared: HashMap<u32, Vec<String>> = HashMap::default();
        for (key, img) in self.images.iter().filter(|(key, _)| key.starts_with(EFFECT)) {
            shared.entry(img.id()).or_default().push(key.clone());
        }
        for (key, &width) in &needed {
            let Some(img) = self.images.get(&**key).filter(|img| width > 0.0 && !img.stale) else { continue };
            let others = shared.get(&img.id()).map_or(&[][..], Vec::as_slice);
            // The one that needs it the biggest makes it smaller for all
            if others.iter().any(|other| needed.get(other.as_str()).is_some_and(|&wider| wider > width || wider == width && other.as_str() > &**key)) {
                continue;
            }
            let kept = img.image.width().max(img.image.height()) as u32;
            let fits = |width: f64| super::run::fitted(img.original, width).max(1);
            let mut halvings = (kept / fits(width * above)).max(1).ilog2();
            if halvings == 0 {
                continue;
            }
            // Without mipmaps itself, it's sampled well up to 4 texels a pixel
            if kept >> halvings > fits(width) && (kept >> halvings) as f64 > 4.0 / super::vello::ASKED * width {
                halvings += 1;
            }
            let on_its_own = self.is_alone(key);
            let Some(small) = halved(&mut self.gpu, &mut sheet, img, halvings, on_its_own) else { continue };
            from.push(img.image.clone());
            let alone = [key.to_string()];
            for key in if others.is_empty() { &alone[..] } else { others } {
                self.images.change(key, |img| (img.image, img.cell) = (small.image.clone(), small.cell.clone()));
                self.asked.remove(key);
                self.lessened.insert(key.clone());
                self.note_drew(key, kept as i32);
                resized.push(key.clone());
            }
        }
        resized.iter().for_each(|key| self.note_resized(key));
        if !from.is_empty() {
            let _ = self.gpu.context.flush_and_submit();
            trace(|| format!("made {} images smaller at rest, {} MB rather than {}", from.len(), self.images.bytes() >> 20, was >> 20));
        }
    }

    /// Pictures hold on to images they drew, so those that drew one of
    /// `keys` go, drawn again with what's kept of it when next needed
    fn forget_images(&mut self, keys: &[String]) {
        if keys.is_empty() {
            return;
        }
        self.pictures.retain(|_, recorded| !recorded.uses.iter().any(|(used, _)| keys.contains(used)));
        for key in keys {
            if let Some(tree) = &self.tree {
                tree.forget_patterns(Some(key));
            }
        }
    }

    /// Lets go of images no tab that's left has, whose small copies stayed
    /// for as long as any was open
    fn forget_images_closed(&mut self) {
        let trees = self.parked.iter().map(|parked| &parked.tree).chain(&self.tree);
        let mut drawn: crate::native_renderer::fast::HashSet<String> = trees.flat_map(Tree::images).collect();
        drawn.extend(self.effect_images.values().flat_map(|on| on.images.iter().map(|(key, _)| key.clone())));
        let gone = |key: &String| !key.starts_with(EFFECT) && !drawn.contains(key);
        let images: Vec<String> = self.images.keys().filter(|key| gone(key)).cloned().collect();
        for key in &images {
            self.images.remove(key);
        }
        self.asked.retain(|key, _| !gone(key));
        self.failed.retain(|key, _| !gone(key));
        self.lessened.retain(|key| !gone(key));
        self.unseen_gone.retain(|key| !gone(key));
        self.forget_images(&images);
    }

    fn update_memory(&mut self) {
        let _span = super::span::span("update memory");
        #[cfg(test)]
        visual::MEMORY_LOOKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut stats = stats().lock().unwrap();
        stats.image_bytes = self.images.bytes();
        stats.tiles = self.tiles.len();
        #[cfg(test)]
        {
            stats.tile_bytes = self.drawn_count() * (TILE * TILE * 4) as usize;
        }
    }

    /// Unit `unit`'s version, see `versions`
    fn version(&self, slot: usize) -> u64 {
        self.versions.get(&slot).copied().unwrap_or(0)
    }

    /// Unit `unit`'s version, with where it's drawn and what clips it, as
    /// its parents place it: all that makes what it draws, with its slot,
    /// which is what it draws itself
    fn mark(&self, unit: &Unit) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.version(unit.slot).hash(&mut hasher);
        // By what its nodes draw and where, not their ids, as Figma sends
        // what's over an edit again under new ids each frame, the same
        // otherwise
        unit.slot.hash(&mut hasher);
        hasher.finish()
    }

    /// What fragments of `unit` are stamped with, see `usable`, its node
    /// drawing `content`
    fn stamp(&self, unit: &Unit, content: Option<u64>) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.mark(unit).hash(&mut hasher);
        self.sharpened.get(&unit.slot).hash(&mut hasher);
        if let Some(content) = content {
            content.hash(&mut hasher);
        }
        hasher.finish()
    }

    /// The levels to look for what's encoded of `count` units at: of
    /// thousands, only those any unit's encoded at
    fn levels_for(&self, count: usize) -> Vec<i32> {
        if count * 33 < self.fragments.len() {
            return (-16..=16).collect();
        }
        let any: std::collections::BTreeSet<i32> = self.fragments.keys().map(|(.., level)| *level).collect();
        any.into_iter().collect()
    }

    /// Hands units `moved` drew from, as they were, what was encoded of
    /// them, which draws just what they do now but for where: the unit at
    /// each index, the slot of the one gone, and how far it moved
    fn take_moved(&mut self, olds: &[Unit], moved: &[(usize, usize, ((f32, f32), bool))]) {
        if moved.is_empty() {
            return;
        }
        let Some(tree) = &self.tree else { return };
        let old_at: super::rt::IdMap<usize, usize> = olds.iter().enumerate().map(|(index, old)| (old.slot, index)).collect();
        let mut handed = Vec::new();
        for &(index, from, by) in moved {
            let (Some(unit), Some(&old)) = (self.units.get(index), old_at.get(&from)) else { continue };
            let place = &unit.place;
            handed.push((from, unit.slot, by, place.clips.len(), self.stamp(&olds[old], Some(olds[old].content)), self.stamp(unit, Some(tree.content(place.id)))));
        }
        let levels = self.levels_for(handed.len());
        let mut count = 0;
        for (from, to, ((x, y), stays), clips, was, now) in handed {
            for &level in &levels {
                let Some(encoded) = self.fragments.get(&(from, level)) else { continue };
                // One that blends has the clips it's in drawn in it
                if encoded.stamp != was || encoded.made.as_ref().as_ref().map_or(true, |fragment| stays && fragment.soft) {
                    continue;
                }
                let Some(mut encoded) = self.fragments.remove(&(from, level)) else { continue };
                if let Ok(fragment) = &mut *encoded.made {
                    fragment.origin = (fragment.origin.0 + x, fragment.origin.1 + y);
                    for (_, place) in &mut Arc::make_mut(&mut fragment.asked).places {
                        place.offset((x, y));
                    }
                    // Moved in them, those that didn't cut it may now
                    if !fragment.soft {
                        fragment.cuts = (0..clips).collect();
                    }
                }
                encoded.stamp = now;
                self.fragments.insert((to, level), encoded);
                count += 1;
            }
        }
        trace(|| format!("  {} units moved, {count} of their fragments kept", moved.len()));
    }

    /// Hands units at `new` what was encoded of one of `gone` that draws the
    /// same but for how opaque the layer it's in is or how far it's blurred,
    /// as a frame does while either's dragged, all of which was encoded again
    /// for each step
    fn take_worn(&mut self, gone: &[Unit], new: &[usize]) {
        let Some(tree) = &self.tree else { return };
        let worn: Vec<_> = new.iter().filter_map(|&index| Some((index, tree.worn(&self.units[index].place)?))).collect();
        if worn.is_empty() {
            return;
        }
        let levels = self.levels_for(gone.len());
        let mut olds: IdMap<(u64, i32), usize> = IdMap::default();
        for (index, old) in gone.iter().enumerate() {
            for &level in &levels {
                let was = self.fragments.get(&(old.slot, level)).and_then(|encoded| encoded.made.as_ref().as_ref().ok()?.worn);
                olds.extend(was.map(|(what, _)| ((what, level), index)));
            }
        }
        for (index, worn) in worn {
            let unit = &self.units[index];
            let clips = unit.place.clips.len();
            let bounds = tree.info(worn.node).bounds;
            for &level in &levels {
                let Some(old) = olds.get(&(worn.what, level)).map(|&old| &gone[old]) else { continue };
                let was = self.stamp(old, Some(old.content));
                let now = self.stamp(unit, Some(unit.content));
                let Some(mut encoded) = self.fragments.remove(&(old.slot, level)).filter(|encoded| encoded.stamp == was) else { continue };
                let Ok(fragment) = &mut *encoded.made else { continue };
                if !fragment.wear(&worn, bounds) {
                    continue;
                }
                // Blurred further, those that didn't cut it may now
                if !fragment.soft && matches!(worn.by, super::tree::Wear::Blur(_)) {
                    fragment.cuts = (0..clips).collect();
                }
                encoded.stamp = now;
                self.fragments.insert((unit.slot, level), encoded);
            }
        }
    }

    /// What units `keys` draw changed, though they're the same units, or a
    /// `photo` they drew without came
    fn bump(&mut self, keys: impl IntoIterator<Item = usize>, photo: bool) {
        for key in keys {
            *self.photos_came.entry(key).or_insert(true) &= photo;
            self.version_next += 1;
            self.versions.insert(key, self.version_next);
            self.touched.push(key);
            self.revision += 1;
            self.slot_strays = true;
        }
    }

    /// Compares every unit with what it was at the last check, and wherever
    /// one came, went, moved, changed, or is drawn in another order, what's
    /// drawn there is out of date: tiles over it are drawn again and the
    /// whole view patched. Everything drawn is drawn from units as they are,
    /// so this finds every change, whatever brought it, and what's out of
    /// date is never shown
    fn check(&mut self) {
        let _span = super::span::span("check changes");
        if self.revision == self.checked_revision {
            return;
        }
        self.checked_revision = self.revision;
        let bits = |r: &Rect| [r.left.to_bits(), r.top.to_bits(), r.right.to_bits(), r.bottom.to_bits()];
        let rect = |b: &[u32; 4]| Rect::from_ltrb(f32::from_bits(b[0]), f32::from_bits(b[1]), f32::from_bits(b[2]), f32::from_bits(b[3]));
        // The units the same, only those whose version changed are looked
        // at, as images coming in had all of tens of thousands marked again
        // each, a millisecond a pass
        let touched = std::mem::take(&mut self.touched);
        let from = std::mem::take(&mut self.sharper_from);
        let photos = std::mem::take(&mut self.photos_came);
        // Where a unit's drawn only with photos that came or came sharper
        // since, the zoom it's drawn otherwise from
        let from = |old: &Mark, mark: &Mark| match old.1 == mark.1 {
            true if old.2 == mark.2 => Some(from.get(&mark.0).copied().unwrap_or(ANY_ZOOM)),
            true if photos.get(&mark.0) == Some(&true) => Some(PHOTO_CAME),
            _ => None,
        };
        let rebuilt = std::mem::take(&mut self.units_rebuilt) || self.checked.len() != self.units.len();
        // Made again, only those between the ones left as they were at either
        // end are compared otherwise, see `rebuild_units`
        let (start, end) = match (rebuilt, self.unmatched.take()) {
            (true, Some((start, end, of))) if self.checked.len() == of => (start, end),
            _ => (0, 0),
        };
        let (mut areas, mut sharper) = (Vec::new(), Vec::new());
        if !rebuilt || start + end > 0 {
            for key in touched {
                let Some(&at) = self.checked_at.get(&key) else { continue };
                let at = match at {
                    _ if !rebuilt || at < start => at,
                    _ if at >= self.checked.len() - end => at + self.units.len() - self.checked.len(),
                    _ => continue,
                };
                let unit = &self.units[at];
                let mark = (unit.slot, bits(&unit.bounds), self.mark(unit), self.sharpened.get(&unit.slot).copied().unwrap_or(0));
                let old_at = if at < start { at } else { at + self.checked.len() - self.units.len() };
                let old = &self.checked[old_at];
                if *old == mark {
                    continue;
                }
                if let Some(from) = from(old, &mark) {
                    sharper.push((rect(&mark.1), from));
                } else {
                    areas.push(rect(&old.1));
                    areas.push(rect(&mark.1));
                }
                self.checked[old_at] = mark;
            }
        }
        if !rebuilt {
            areas.retain(|area: &Rect| area.width() > 0.0 || area.height() > 0.0);
            trace(|| format!("  check found {} areas changed, {} sharper", areas.len(), sharper.len()));
            self.drop_tiles(&areas);
            self.sharpen(&sharper);
            return;
        }
        let now: Vec<Mark> = self.units[start..self.units.len() - end]
            .iter()
            .map(|unit| (unit.slot, bits(&unit.bounds), self.mark(unit), self.sharpened.get(&unit.slot).copied().unwrap_or(0)))
            .collect();
        #[cfg(test)]
        WORK[4].fetch_add(now.len(), std::sync::atomic::Ordering::Relaxed);
        // Those between as they were, in place of which they're kept, with
        // where each is
        let was: Vec<Mark> = self.checked.splice(start..self.checked.len() - end, now.iter().copied()).collect();
        let same_order = now.len() == was.len() && now.iter().zip(&was).all(|(new, old)| new.0 == old.0);
        if now.len() != was.len() || start + end == 0 && !same_order {
            self.checked_at = self.checked.iter().enumerate().map(|(at, mark)| (mark.0, at)).collect();
        } else if !same_order {
            for mark in &was {
                self.checked_at.remove(&mark.0);
            }
            self.checked_at.extend(now.iter().enumerate().map(|(at, mark)| (mark.0, start + at)));
        }
        // The same units in the same order, as when images come, compared
        // in place, as maps of tens of thousands took milliseconds each
        if same_order {
            for (old, mark) in was.iter().zip(&now) {
                if old == mark {
                    continue;
                }
                if let Some(from) = from(old, mark) {
                    sharper.push((rect(&mark.1), from));
                } else {
                    areas.push(rect(&old.1));
                    areas.push(rect(&mark.1));
                }
            }
            areas.retain(|area| area.width() > 0.0 || area.height() > 0.0);
            trace(|| format!("  check found {} areas changed, {} sharper", areas.len(), sharper.len()));
            self.drop_tiles(&areas);
            self.sharpen(&sharper);
            return;
        }
        let before_at: IdMap<usize, usize> = was.iter().enumerate().map(|(at, mark)| (mark.0, at)).collect();
        let before = |key: &usize| before_at.get(key).map(|&at| &was[at]);
        let after: IdSet<usize> = now.iter().map(|mark| mark.0).collect();
        // Units split into others that draw all they did the same, where
        // they were, change nothing there (see `regroup`), when the check
        // before saw them as they were then, and what they're split into is
        // as it was then too
        let mut split: super::rt::IdMap<usize, usize> = Default::default();
        if self.regroups_checked {
            for mark in &now {
                let Some(&(owner, part)) = self.regrouped.get(&mark.0) else { continue };
                let same = self.regroups.get(&owner).is_some_and(|(owner_mark, ..)| before(&owner).is_some_and(|old| old.2 == *owner_mark));
                if same && mark.2 == part && !after.contains(&owner) {
                    *split.entry(owner).or_default() += 1;
                }
            }
            split.retain(|owner, parts| self.regroups.get(owner).is_some_and(|regroup| regroup.2 == *parts));
        }
        let split_into = |slot: &usize| self.regrouped.get(slot).is_some_and(|(owner, _)| split.contains_key(owner));
        for mark in &now {
            match before(&mark.0) {
                Some(old) if *old == *mark => {}
                Some(old) => match from(old, mark) {
                    Some(from) => sharper.push((rect(&mark.1), from)),
                    None => {
                        areas.push(rect(&old.1));
                        areas.push(rect(&mark.1));
                    }
                },
                None if split_into(&mark.0) => {}
                None => areas.push(rect(&mark.1)),
            }
        }
        for mark in &was {
            if !after.contains(&mark.0) && !split.contains_key(&mark.0) {
                areas.push(rect(&mark.1));
            }
        }
        // Of those here before and now, any drawn in another order
        let old_order: Vec<_> = was.iter().map(|mark| mark.0).filter(|key| after.contains(key)).collect();
        let (new_order, new_bounds): (Vec<_>, Vec<_>) = now.iter().filter(|mark| before(&mark.0).is_some()).map(|mark| (mark.0, mark.1)).unzip();
        areas.extend(matching::reordered(&old_order, &new_order).into_iter().map(|index| rect(&new_bounds[index])));
        areas.retain(|area| area.width() > 0.0 || area.height() > 0.0);
        trace(|| format!("  check found {} areas changed, {} sharper", areas.len(), sharper.len()));
        self.drop_tiles(&areas);
        self.sharpen(&sharper);
    }

    /// What's drawn over `areas`, where images came sharper, drawn again
    /// at the zooms each says, and shown as it is meanwhile. What the
    /// GPU still draws too, as images come while it does, which otherwise
    /// stayed blurry for good. As far in as the view, all of it, for the view
    /// to come out the same whichever size of an image came first
    fn sharpen(&mut self, areas: &[(Rect, (f32, f32))]) {
        let _span = super::span::span("sharpen");
        if areas.is_empty() {
            return;
        }
        self.arrivals += 1;
        let zoom = self.zoom.0;
        let photos = areas.iter().all(|(_, from)| *from == PHOTO_CAME);
        let drawn_otherwise = |px: f32, (from, to): (f32, f32)| px >= from.min(zoom) * 0.999 && (px <= to * 1.001 || px >= zoom * 0.999);
        let reaches = |at: &Rect, px: f32| areas.iter().any(|(area, from)| drawn_otherwise(px, *from) && Rect::intersects2(at, area));
        // The levels further out were drawn with all but those they lacked,
        // let go of since, as together they need more than there's room for
        let had_it = |key: TileKey| {
            let drawn = || self.drawn_tiles.iter().flat_map(|drawn| &drawn.tiles).any(|tile| tile.key == key && tile.lacked);
            key.px != self.level && self.tiles.get(&key).is_none_or(|tile| !tile.lacked && tile.vello && tile.exact) && !drawn()
        };
        let otherwise = |key: TileKey| {
            let had = had_it(key);
            move |from: (f32, f32)| drawn_otherwise(key.px(), from) && (from == ANY_ZOOM || !had)
        };
        let hits = |key: TileKey| {
            let otherwise = otherwise(key);
            Some((key, dirt_of(key, areas.iter().filter(|(_, from)| otherwise(*from)).map(|(area, _)| area))?))
        };
        let tiles: Vec<(TileKey, Vec<Rect>)> = self.tiles.keys().filter_map(|key| hits(*key)).collect();
        let mut hit: IdMap<TileKey, Vec<Rect>> = self.drawn_tiles.iter().flat_map(|drawn| drawn.tiles.iter().map(|tile| tile.key)).filter_map(hits).collect();
        let pending = self.pending.as_ref().is_some_and(|pending| hits(pending.key).is_some());
        // Those further out that show the same but for how it's averaged
        let same = |key: TileKey| {
            let otherwise = otherwise(key);
            Some((key, dirt_of(key, areas.iter().filter(|(_, from)| !otherwise(*from)).map(|(area, _)| area))?))
        };
        let resized = self.tile_keys().filter_map(same).collect();
        self.soil_resized(resized);
        for (key, new) in tiles {
            if let Some(tile) = self.tiles.get_mut(&key) {
                tile.photos = photos && (!tile.draft || tile.photos);
                soil_tile(&mut tile.soft, tile.draft, new, TILE_SOFT);
                tile.draft = true;
            }
        }
        for tile in self.drawn_tiles.iter_mut().flat_map(|drawn| &mut drawn.tiles) {
            if let Some(new) = hit.remove(&tile.key) {
                tile.photos = photos && (!tile.draft || tile.photos);
                soil_tile(&mut tile.soft, tile.draft, new, TILE_SOFT);
                tile.draft = true;
            }
        }
        if let Some(pending) = self.pending.as_mut().filter(|_| pending) {
            pending.blurry = true;
        }
        let over = |layer: &Layer| {
            let at = Rect::from_xywh(layer.x as f32 / layer.px, layer.y as f32 / layer.px, layer.tex.width as f32 / layer.px, layer.tex.height as f32 / layer.px);
            reaches(&at, layer.px)
        };
        let blur = |blurry: &mut Vec<Rect>, px: f32| areas.iter().filter(|(_, from)| drawn_otherwise(px, *from)).for_each(|(area, _)| soil(blurry, *area, BLURRY));
        if let Some(whole) = self.whole.as_mut().filter(|whole| over(&whole.layer)) {
            blur(&mut whole.blurry, whole.layer.px);
        }
        if let Some(unchecked) = self.unchecked.as_mut().filter(|unchecked| over(&unchecked.layer)) {
            blur(&mut unchecked.blurry, unchecked.layer.px);
        }
        if let Some(chunked) = self.chunked.as_mut().filter(|chunked| chunked.next > 0) {
            blur(&mut chunked.blurry, f32::from_bits(chunked.at.2));
        }
        // Photos that came show in the whole view at once, not at rest
        let photos: Vec<Rect> = areas.iter().filter(|(_, from)| *from == PHOTO_CAME).map(|(area, _)| *area).collect();
        if !photos.is_empty() {
            self.vello_cant.retain(|key, _| !photos.iter().any(|area| Rect::intersects2(&key.area(), area)));
            self.soften_whole(&photos);
        }
        self.dirty = true;
    }

    /// Image `key`, `side` pixels on its longer side, is about to be made
    /// smaller, see `drew_bigger`
    fn note_drew(&mut self, key: &str, side: i32) {
        let Some(units) = self.image_units.get_mut(key) else { return };
        let drew: HashMap<usize, (f32, f32)> = units.iter_mut().filter(|(_, span)| **span != DREW_WHOLE).map(|(unit, span)| (*unit, std::mem::replace(span, DREW_WHOLE))).collect();
        if drew.is_empty() {
            return;
        }
        let before = noted(&mut self.drew_bigger, key, Vec::new);
        match before.iter_mut().find(|(had, _)| *had == side) {
            Some((_, units)) => widen(units, &drew),
            None => before.push((side, drew)),
        }
    }

    /// Image `key` was swapped for another size, which tiles that drew it stay
    /// as they are for, but what's drawn again of them later is drawn with
    fn note_resized(&mut self, key: &str) {
        let Some(units) = self.image_units.get(key) else { return };
        let bounds = |mark: &Mark| Rect::from_ltrb(f32::from_bits(mark.1[0]), f32::from_bits(mark.1[1]), f32::from_bits(mark.1[2]), f32::from_bits(mark.1[3]));
        let areas: Vec<Rect> = units.keys().filter_map(|unit| self.checked.get(*self.checked_at.get(unit)?)).map(bounds).collect();
        let hits = |key: TileKey| Some((key, dirt_of(key, areas.iter())?));
        let hit = self.tile_keys().filter_map(hits).collect();
        self.soil_resized(hit);
    }

    /// The tiles there are and those the GPU draws
    fn tile_keys(&self) -> impl Iterator<Item = TileKey> + '_ {
        self.tiles.keys().copied().chain(self.drawn_tiles.iter().flat_map(|drawn| &drawn.tiles).map(|tile| tile.key))
    }

    fn soil_resized(&mut self, hit: IdMap<TileKey, Vec<Rect>>) {
        let drawn = self.drawn_tiles.iter_mut().flat_map(|drawn| &mut drawn.tiles).map(|tile| (tile.key, &mut tile.resized));
        for (key, resized) in self.tiles.iter_mut().map(|(key, tile)| (*key, &mut tile.resized)).chain(drawn) {
            for area in hit.get(&key).into_iter().flatten() {
                soil(resized, *area, TILE_SOFT);
            }
        }
    }

    fn drop_tiles(&mut self, areas: &[Rect]) {
        let _span = super::span::span("drop tiles");
        if areas.is_empty() {
            return;
        }
        self.edits += 1;
        // What Vello couldn't draw there may have changed, so it tries again
        self.vello_cant.retain(|key, _| !areas.iter().any(|area| Rect::intersects2(&key.area(), area)));
        let hits = |key: TileKey| Some((key, dirt_of(key, areas.iter())?));
        let stale: Vec<(TileKey, Vec<Rect>)> = self.tiles.keys().filter_map(|key| hits(*key)).collect();
        let mut hit: IdMap<TileKey, Vec<Rect>> = self.drawn_tiles.iter().flat_map(|drawn| drawn.tiles.iter().map(|tile| tile.key)).filter_map(hits).collect();
        let view = self.view_area().map(|(view, _)| view);
        for (key, dirt) in stale {
            if let Some(tile) = self.tiles.get_mut(&key) {
                tile.seen = (tile.seen || !tile.stale) && view.is_some_and(|view| Rect::intersects2(&view, &key.area()));
                soil_tile(&mut tile.dirt, tile.stale, dirt, TILE_DIRT);
                tile.stale = true;
            }
        }
        for tile in self.drawn_tiles.iter_mut().flat_map(|drawn| &mut drawn.tiles) {
            if let Some(new) = hit.remove(&tile.key) {
                tile.seen = (tile.seen || !tile.stale) && view.is_some_and(|view| Rect::intersects2(&view, &tile.key.area()));
                soil_tile(&mut tile.dirt, tile.stale, new, TILE_DIRT);
                tile.stale = true;
            }
        }
        if let Some(pending) = &self.pending {
            let area = pending.key.area();
            if areas.iter().any(|other| Rect::intersects2(&area, other)) {
                self.pending = None;
            }
        }
        self.soil_whole(areas);
        self.drop_last_whole();
    }

    /// Has the whole view's parts in `areas` drawn again, over what there is
    fn soil_whole(&mut self, areas: &[Rect]) {
        if let Some(whole) = &mut self.whole {
            whole.patch.extend(within_whole(areas, &whole.layer));
        }
        if let Some(unchecked) = &mut self.unchecked {
            unchecked.patch.extend(within_whole(areas, &unchecked.layer));
        }
    }

    /// `soil_whole` where only photos came, see `Whole::soft`
    fn soften_whole(&mut self, areas: &[Rect]) {
        if let Some(whole) = &mut self.whole {
            whole.soft.extend(within_whole(areas, &whole.layer));
        }
        if let Some(unchecked) = &mut self.unchecked {
            unchecked.soft.extend(within_whole(areas, &unchecked.layer));
        }
        if let Some(chunked) = &mut self.chunked {
            let came: Vec<Rect> = areas.iter().filter(|area| chunked.has_drawn(area)).copied().collect();
            chunked.soft.extend(came);
        }
    }

    /// Notes in `regrouped` and `regroups` the units just made split from
    /// one before that draw all it drew the same (see
    /// `TreeUnit::regroups`), `owners` that one's slot for each: where it's
    /// gone, all it's split into new, beside each other where it was among
    /// the rest. What's drawn there is the same, though the units aren't
    /// `gone` are those of the units before that aren't as they were, between
    /// as many at either `end` that are
    fn regroup(&mut self, gone: &[Unit], ends: (usize, usize), owners: &[Option<usize>]) {
        let olds: Vec<&Unit> = self.units[..ends.0].iter().chain(gone).chain(&self.units[self.units.len() - ends.1..]).collect();
        let old_at: IdMap<usize, usize> = olds.iter().enumerate().map(|(index, old)| (old.slot, index)).collect();
        let now: IdSet<usize> = self.units.iter().map(|unit| unit.slot).collect();
        // By the slot of the one split, the first and last index of what
        // it's split into, and whether that can stand for it
        let mut blocks: IdMap<usize, (usize, usize, bool)> = IdMap::default();
        for (index, (unit, owner)) in self.units.iter().zip(owners).enumerate() {
            let Some(owner) = *owner else { continue };
            let fits = old_at.contains_key(&owner) && !now.contains(&owner) && !old_at.contains_key(&unit.slot);
            let block = blocks.entry(owner).or_insert((index, index, true));
            block.2 &= fits && index <= block.1 + 1;
            block.1 = index;
        }
        blocks.retain(|_, block| block.2);
        if blocks.is_empty() {
            return;
        }
        // All here before and now in the same order, what's split into
        // standing for what it's split from, or none of it stands for it
        let before = olds.iter().map(|old| old.slot).filter(|slot| old_at.contains_key(slot) && (now.contains(slot) || blocks.contains_key(slot)));
        let mut after: Vec<usize> = Vec::with_capacity(self.units.len());
        for (unit, owner) in self.units.iter().zip(owners) {
            let slot = owner.filter(|owner| blocks.contains_key(owner)).unwrap_or(unit.slot);
            if old_at.contains_key(&slot) && !(after.last() == Some(&slot) && blocks.contains_key(&slot)) {
                after.push(slot);
            }
        }
        if !before.eq(after.iter().copied()) {
            trace(|| format!("  {} units split the same, but others moved", blocks.len()));
            return;
        }
        let parts: Vec<(usize, (usize, u64))> =
            self.units.iter().zip(owners).filter_map(|(unit, owner)| owner.filter(|owner| blocks.contains_key(owner)).map(|owner| (unit.slot, (owner, self.mark(unit))))).collect();
        let split: Vec<(usize, (u64, Option<u64>, usize))> = blocks
            .iter()
            .map(|(&owner, &(first, last, _))| (owner, (self.mark(olds[old_at[&owner]]), self.sharpened.get(&owner).copied(), last + 1 - first)))
            .collect();
        trace(|| format!("  {} units split into {} that draw the same", split.len(), parts.len()));
        self.regrouped.extend(parts);
        self.regroups.extend(split);
    }

    fn rebuild_units(&mut self) {
        let _span = super::span::span("rebuild units");
        self.revision += 1;
        let checked = !self.units_rebuilt;
        self.units_rebuilt = true;
        self.slot_strays = true;
        self.regrouped.clear();
        self.regroups.clear();
        self.unchanged.clear();
        if let Some(tree) = &self.tree {
            // Figma sends a node's place a float's last bit off now and then,
            // as it works it out again, and what's in a group again in another
            // space as an edit moves the group's bounds, which would make it
            // new and drawn again, so a unit that draws the same as one before
            // keeps being that one
            let olds = std::mem::take(&mut self.units);
            let (tree_units, since) = {
                let _span = super::span::span("tree units");
                tree.units()
            };
            let page = self.page_color().is_some();
            let clear = !page;
            let slot_of = |key: usize| if self.aliases.is_empty() { key } else { self.aliases.get(&key).copied().unwrap_or(key) };
            // Those the same as before at either end, nearly all of a big
            // file's as something small in it is edited, go on as they were,
            // and only those between are matched with those between before.
            // Not where one of those is known by what one outside is
            let as_was = |(unit, old): &(&super::tree::TreeUnit, &Unit)| unit.regroups.is_none() && slot_of(unit.key) == old.slot;
            let whole = self.repeats || self.looks.len() != olds.len();
            // Of those, the ones the tree left as they were needn't be looked at
            let (first, last) = if !whole && page && self.units_of == since.of { (since.first, since.last) } else { (0, 0) };
            self.units_of = if page { since.serial } else { 0 };
            #[cfg(test)]
            if visual::units_checked() {
                let same = |(unit, old): (&super::tree::TreeUnit, &Unit)| {
                    let place = (old.place.id, old.place.at) == (unit.place.id, unit.place.at) && old.place.clips.shares(&unit.place.clips);
                    let drawn = (old.custom, old.on_page, old.content, old.blends) == (unit.custom, unit.on_page, unit.content, unit.blends || unit.on_page && clear);
                    as_was(&(unit, old)) && place && drawn && old.alone != old.blends && (old.slot != unit.key || old.bounds == unit.bounds)
                };
                assert!(tree_units[..first].iter().zip(&olds).all(same) && tree_units.iter().rev().zip(olds.iter().rev()).take(last).all(same), "units said to be as they were aren't");
            }
            #[cfg(test)]
            super::tree::UNITS_GONE_THROUGH.fetch_add(tree_units.len() - first - last, std::sync::atomic::Ordering::Relaxed);
            let (between, were) = (&tree_units[first..tree_units.len() - last], &olds[first..olds.len() - last]);
            let start = if whole { 0 } else { between.iter().zip(were).take_while(as_was).count() };
            let end = if whole { 0 } else { between[start..].iter().rev().zip(were[start..].iter().rev()).take_while(as_was).count() };
            let (start, end) = (first + start, last + end);
            let apart = {
                let was: IdSet<usize> = olds[start..olds.len() - end].iter().map(|old| old.slot).collect();
                tree_units[start..tree_units.len() - end].iter().all(|unit| {
                    let slot = slot_of(unit.key);
                    (was.contains(&unit.key) || !self.looks.contains_key(&unit.key)) && (slot == unit.key || was.contains(&slot))
                }) && (self.aliases.is_empty() || !was.iter().any(|slot| self.aliases.contains_key(slot)))
            };
            let (start, end) = if apart { (start, end) } else { (0, 0) };
            let middle = start..tree_units.len() - end;
            let gone = &olds[start..olds.len() - end];
            #[cfg(test)]
            WORK[3].fetch_add(middle.len() + gone.len(), std::sync::atomic::Ordering::Relaxed);
            let fresh: IdSet<usize> = tree_units[middle.clone()].iter().map(|unit| unit.key).collect();
            // Keys repeat only where a hash collides, and then a key's look,
            // once a unit took it, is gone for those after it
            let repeats = fresh.len() != middle.len();
            // Looks stay where they are as units take them, and the slots not
            // in `fresh` taken are noted, as none after may take those again
            let mut taken: IdSet<usize> = IdSet::default();
            // Old units by what they draw, made once a unit's look is first
            // made, before any look's added: of each look, how many old units
            // have it, and of those the ones not in `fresh`, which alone can
            // be taken, with their place among them all. A list of all those
            // took over a millisecond a frame while something's dragged, and
            // places kept as in it pick the same one it did
            let mut was: Option<IdMap<u64, matching::Gone>> = None;
            // An alias's slot is in `was` till a near match takes it, which
            // takes its look too, so it's never an alias after
            let mut was_at: Option<IdMap<usize, Rect>> = None;
            let mut aliases = IdMap::default();
            let mut units: Vec<Unit> = Vec::with_capacity(middle.len());
            // Over nothing but the page, glass and background blurs are put
            // in place of what's under them, see `Drawer::replaced`
            let made = |unit: &super::tree::TreeUnit, slot: usize, bounds: Rect| {
                let blends = unit.blends || unit.on_page && clear;
                Unit { slot, bounds, custom: unit.custom, alone: !blends, place: unit.place.clone(), blends, on_page: unit.on_page, content: unit.content }
            };
            // Of each, the slot of the unit before it's split from, see
            // `regroup`, and whether it draws what part of one gone drew
            let mut owners: Vec<Option<usize>> = Vec::with_capacity(middle.len());
            let mut kept_parts: Vec<bool> = Vec::with_capacity(middle.len());
            // Units that draw what one gone drew, moved, see `take_moved`
            let mut moved: Vec<(usize, usize, ((f32, f32), bool))> = Vec::new();
            // And those that draw what none before did, see `take_worn`
            let mut new: Vec<usize> = Vec::new();
            let looks_span = super::span::span("unit looks");
            for unit in &tree_units[middle.clone()] {
                owners.push(unit.regroups.map(|key| self.aliases.get(&key).copied().unwrap_or(key)));
                kept_parts.push(unit.kept_part);
                let (mut slot, mut bounds) = (unit.key, unit.bounds);
                let alias = self.aliases.get(&unit.key).copied().filter(|slot| !fresh.contains(slot) && !taken.contains(slot) && self.looks.contains_key(slot));
                if let Some(alias) = alias {
                    slot = alias;
                    let was_at = was_at.get_or_insert_with(|| {
                        let mut was_at = IdMap::default();
                        for old in gone.iter().filter(|old| !fresh.contains(&old.slot) && self.looks.contains_key(&old.slot)) {
                            was_at.entry(old.slot).or_insert(old.bounds);
                        }
                        was_at
                    });
                    bounds = was_at.get(&alias).copied().unwrap_or(bounds);
                }
                let kept = !taken.contains(&slot) && self.looks.contains_key(&slot);
                if repeats || slot != unit.key {
                    taken.insert(slot);
                }
                if !kept {
                    let look = tree.look(&unit.place);
                    let by_what = was.get_or_insert_with(|| {
                        let mut was: IdMap<u64, matching::Gone> = IdMap::default();
                        for old in gone.iter().filter(|old| !fresh.contains(&old.slot)) {
                            if let Some(look) = self.looks.get(&old.slot) {
                                was.entry(look.what).or_default();
                            }
                        }
                        if !was.is_empty() {
                            for old in gone {
                                let Some(all) = self.looks.get(&old.slot).and_then(|look| was.get_mut(&look.what)) else { continue };
                                all.add((!fresh.contains(&old.slot)).then_some((old.slot, old.bounds)));
                            }
                        }
                        was
                    });
                    // Else one that draws the same but moved, as what's
                    // dragged does, a new unit, whose fragments it takes
                    let near = by_what.get_mut(&look.what).and_then(|gone| gone.take(&look, &self.looks, &taken, unit.custom));
                    match near {
                        Some((near, near_bounds, None)) => {
                            (slot, bounds) = (near, near_bounds);
                            taken.insert(slot);
                        }
                        Some((from, _, Some(by))) => {
                            taken.insert(from);
                            moved.push((start + units.len(), from, by));
                            self.looks.insert(slot, look);
                        }
                        None => {
                            self.looks.insert(slot, look);
                            new.push(start + units.len());
                        }
                    }
                }
                if slot != unit.key {
                    aliases.insert(unit.key, slot);
                }
                units.push(made(unit, slot, bounds));
            }
            drop(looks_span);
            // Those at either end stay where they are, tens of thousands of a
            // big file's, each with what's new of it
            let was_many = olds.len();
            let mut all = olds;
            let gone = super::tree::put_between(&mut all, start..was_many - end, units);
            let mut units = all;
            let (from, tail) = (units.len() - end, tree_units.len() - end);
            let mut in_place = true;
            let (first, last) = (first.min(start), last.min(end));
            for (range, of) in [(first..start, first..start), (from..units.len() - last, tail..tree_units.len() - last)] {
                for (old, unit) in units[range].iter_mut().zip(&tree_units[of]) {
                    // What's shared by many is counted by each holding it
                    if old.place.clips.shares(&unit.place.clips) {
                        (old.place.id, old.place.at) = (unit.place.id, unit.place.at);
                    } else {
                        #[cfg(test)]
                        super::tree::UNITS_COPIED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        old.place = unit.place.clone();
                    }
                    if old.slot == unit.key {
                        in_place &= old.bounds == unit.bounds;
                        old.bounds = unit.bounds;
                    }
                    (old.custom, old.on_page, old.content) = (unit.custom, unit.on_page, unit.content);
                    old.blends = unit.blends || unit.on_page && clear;
                    old.alone = !old.blends;
                }
            }
            let gone = &gone[..];
            {
                let _span = super::span::span("drop looks");
                // The looks of old units none took go, and of keys whose
                // units took others' looks. Every unit's slot has a look, so
                // as many looks as units are theirs alone
                if !repeats {
                    for old in gone {
                        if !fresh.contains(&old.slot) && !taken.contains(&old.slot) {
                            self.looks.remove(&old.slot);
                        }
                    }
                    for key in aliases.keys() {
                        self.looks.remove(key);
                    }
                    for (_, from, _) in &moved {
                        self.looks.remove(from);
                    }
                }
                if repeats || self.looks.len() != units.len() {
                    #[cfg(test)]
                    WORK[6].fetch_add(self.looks.len(), std::sync::atomic::Ordering::Relaxed);
                    let slots: IdSet<usize> = units.iter().map(|unit| unit.slot).collect();
                    self.looks.retain(|slot, _| slots.contains(slot));
                }
            }
            if start + end > 0 && !self.aliases.is_empty() {
                let went: IdSet<usize> = gone.iter().map(|old| old.slot).collect();
                self.aliases.retain(|_, slot| !went.contains(slot));
                self.aliases.extend(aliases);
            } else {
                self.aliases = aliases;
            }
            self.repeats = repeats;
            self.unmatched = checked.then_some((start, end, was_many));
            self.replaced = Replaced { start, end, units: gone.iter().map(|old| (old.slot, old.bounds)).collect() };
            let alone_span = super::span::span("units alone");
            for i in 0..if page { 0 } else { units.len() } {
                if !units[i].alone {
                    let area = units[i].bounds;
                    // Nearest first, as what's under a unit is mostly just below it
                    units[i].alone = !units[..i].iter().rev().any(|lower| Rect::intersects2(&lower.bounds, &area));
                }
            }
            drop(alone_span);
            let same = if in_place { (start, end) } else { (0, 0) };
            self.runs.update(units.len(), |at| units[at].bounds, same.0, same.1);
            #[cfg(test)]
            if visual::units_checked() {
                assert!(self.runs.are_of(units.len(), |at| units[at].bounds), "units aren't where they're said to be");
            }
            self.content = self.runs.content();
            self.units = units;
            self.take_moved(gone, &moved);
            self.take_worn(gone, &new);
            if kept_parts.contains(&true) {
                let was: IdSet<usize> = gone.iter().map(|old| old.slot).collect();
                self.unchanged = self.units[middle.clone()].iter().zip(&kept_parts).filter(|(unit, &kept)| kept && !was.contains(&unit.slot)).map(|(unit, _)| unit.slot).collect();
            }
            if owners.iter().any(Option::is_some) {
                let owners: Vec<Option<usize>> = std::iter::repeat_n(None, start).chain(owners).chain(std::iter::repeat_n(None, end)).collect();
                self.regroup(gone, (start, end), &owners);
            }
            self.regroups_checked = checked;
            return;
        }
        self.unmatched = None;
        self.units_of = 0;
        self.replaced = Replaced { start: 0, end: 0, units: self.units.iter().map(|unit| (unit.slot, unit.bounds)).collect() };
        self.units.clear();
        self.runs.update(0, |_| Rect::default(), 0, 0);
        self.content = self.runs.content();
    }

    /// Samples a side exact tiles of `px` pixels a unit take
    fn supersample(&self, px: f32) -> i32 {
        if px > SUPERSAMPLE_UNTIL { 1 } else { self.config.supersample }
    }

    /// The zoom level unit `unit` is recorded at for tiles of `px` pixels a
    /// unit: the nearest power of two, or for exact tiles `px` itself where
    /// it matters: custom effects work in whole pixels, a pattern's tile has 2
    /// texels for each, and images take the texels at just where Figma does in
    /// each pixel
    fn level(&self, unit: &Unit, px: f32, exact: bool) -> i32 {
        let placed = || self.tree.as_ref().is_some_and(|tree| tree.draws_patterns(unit.place.id) || tree.draws_images(unit.place.id) || tree.draws_glass(unit.place.id));
        if exact && (unit.custom || px > SUPERSAMPLE_UNTIL || placed()) {
            exact_level(px)
        } else {
            picture_level(px)
        }
    }

    /// Unit `unit`'s picture for zoom `level`, recorded if it isn't yet,
    /// with anti-aliased edges if `aa`
    fn picture(&mut self, unit: usize, level: i32, aa: bool) -> Option<&Recorded> {
        self.picture_from(unit, level, aa, (0.0, 0.0))
    }

    /// `picture`, to be drawn from `phase` of a pixel
    fn picture_from(&mut self, unit: usize, level: i32, aa: bool, phase: (f32, f32)) -> Option<&Recorded> {
        let _span = super::span::span("record picture");
        let (slot, bounds) = (self.units[unit].slot, self.units[unit].bounds);
        let key = (slot, level, aa);
        if !self.pictures.get(&key).is_some_and(|recorded| recorded.phase.is_none_or(|drawn| drawn == phase)) {
            let started = Instant::now();
            let slow = |pictures: &IdMap<_, Recorded>| {
                let took = started.elapsed();
                if took > Duration::from_millis(15) {
                    let counts = pictures.get(&key).map(|recorded: &Recorded| recorded.counts).unwrap_or_default();
                    trace(|| format!("  picture slot={slot} level={level} took {:.1}ms native={} approximate={} {:.0}x{:.0}", took.as_secs_f64() * 1000.0, counts.native, counts.approximate, bounds.width(), bounds.height()));
                }
            };
            let tree = self.tree.as_ref()?;
            let place = &self.units[unit].place;
            let mut recorder = PictureRecorder::new();
            // Skia's index of where each call draws, which a tile plays
            // only its own by, leaves out what's clipped in a plane with
            // a perspective, so a unit with one is played whole
            let canvas = recorder.begin_recording(bounds.with_outset((1.0, 1.0)), !tree.has_perspective(place.id));
            let mut drawer = Drawer::new(tree, &self.images, &self.kit, canvas, level_px(level));
            drawer.page = self.page_color().filter(|_| !self.off_page);
            drawer.draft = is_draft(level);
            drawer.aa = aa;
            drawer.phase = (level >= EXACT_LEVEL).then_some(phase);
            drawer.place(place);
            let counts = drawer.counts;
            let phase = drawer.phased.then_some(phase);
            let drew: Vec<String> = drawer.used_images.iter().chain(&drawer.missing_images).chain(&drawer.sharper_images).map(|(key, _)| key.clone()).collect();
            if drawer.draft {
                drawer.missing_images.clear();
                drawer.sharper_images.clear();
            }
            let waiting = drawer.missing_images.len();
            let images: Vec<(String, f64)> = drawer.missing_images.drain(..).chain(drawer.sharper_images.drain(..)).collect();
            let mut uses = std::mem::take(&mut drawer.used_images);
            uses.extend(images.iter().cloned());
            drop(drawer);
            let picture = recorder.finish_recording_as_picture(None)?;
            self.ask(&images, Some(bounds));
            let missing: Vec<String> = images.into_iter().map(|(key, _)| key).collect();
            self.wait_for(missing.iter().map(String::as_str), bounds);
            self.drew_with(drew.iter().map(String::as_str), slot, ANY_ZOOM);
            self.pictures.insert(key, Recorded { picture, phase, counts, missing, waiting, uses });
            slow(&self.pictures);
        }
        self.pictures.get(&key)
    }

    /// Notes that unit `unit` drew with images `keys`, which bigger would be
    /// drawn otherwise from zoom `from` to `to`, see `image_units`
    fn drew_with<'a>(&mut self, keys: impl IntoIterator<Item = &'a str>, unit: usize, (from, to): (f32, f32)) {
        for key in keys {
            let span = noted(&mut self.image_units, key, HashMap::default).entry(unit).or_insert(DREW_WHOLE);
            *span = (span.0.min(from), span.1.max(to));
        }
    }

    /// Notes that what's drawn over `bounds` waits on `missing`
    fn wait_for<'a>(&mut self, missing: impl IntoIterator<Item = &'a str>, bounds: Rect) {
        let _span = super::span::span("wait for");
        for key in missing {
            let areas = noted(&mut self.waiting_areas, key, Vec::new);
            if !areas.contains(&bounds) {
                areas.push(bounds);
            }
        }
    }

    /// Unit `unit` as drawn at `scale` device pixels a unit, with its
    /// picture for `level`: an image of it drawn once for that scale where
    /// that comes out the same, so a unit over several tiles, or tiles and
    /// whole views, is drawn once rather than for each. `phase` is how far
    /// into a pixel of `level`'s zoom it's drawn from, `ss` times bigger
    fn drawn(&mut self, unit: usize, level: i32, aa: bool, scale: f32, (phase, ss): ((f32, f32), f32)) -> Option<(Drawn, Counts)> {
        let recorded = self.picture_from(unit, level, aa, phase)?;
        let from = (phase.0 * ss, phase.1 * ss);
        let (picture, counts) = (recorded.picture.clone(), recorded.counts);
        let (slot, bounds, alone) = (self.units[unit].slot, self.units[unit].bounds, self.units[unit].alone);
        let device: skia_safe::IRect = Rect::from_ltrb(bounds.left * scale, bounds.top * scale, bounds.right * scale, bounds.bottom * scale).with_offset((-from.0, -from.1)).round_out();
        let device = device.with_outset((1, 1));
        if self.rasters_off || !alone || device.width() > RASTER_SIDE || device.height() > RASTER_SIDE || device.width().max(device.height()) < RASTER_MIN {
            return Some((Drawn::Picture(picture), counts));
        }
        let key = (slot, level, aa, scale.to_bits());
        let frame = self.frame;
        if let Some(raster) = self.rasters.get_mut(&key).filter(|raster| raster.picture == picture.unique_id() && raster.phase == phase) {
            raster.used = frame;
            return Some((Drawn::Image(raster.image.clone(), (raster.at.0 as f32 + from.0, raster.at.1 as f32 + from.1)), counts));
        }
        if self.rasters_made >= RASTERS_A_DRAW {
            return Some((Drawn::Picture(picture), counts));
        }
        self.rasters_made += 1;
        let _purpose = super::gpu_census::purpose("raster");
        let Some(mut surface) = self.gpu.own_surface(device.width(), device.height(), self.config.samples) else {
            return Some((Drawn::Picture(picture), counts));
        };
        let canvas = surface.canvas();
        canvas.clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
        canvas.translate((-device.left as f32 - from.0, -device.top as f32 - from.1));
        canvas.scale((scale, scale));
        canvas.draw_picture(&picture, None, None);
        let image = surface.image_snapshot();
        let bytes = footprint(&image);
        if let Some(old) = self.rasters.insert(key, Raster { image: image.clone(), at: (device.left, device.top), phase, picture: picture.unique_id(), used: frame }) {
            self.raster_bytes -= footprint(&old.image);
        }
        self.raster_bytes += bytes;
        // The least lately used go past the budget
        if self.raster_bytes > RASTER_BUDGET {
            let mut by_use: Vec<_> = self.rasters.iter().map(|(key, raster)| (raster.used, *key)).collect();
            by_use.sort_by_key(|(used, _)| *used);
            for (_, gone) in by_use {
                if self.raster_bytes <= RASTER_BUDGET * 3 / 4 {
                    break;
                }
                if gone == key {
                    continue;
                }
                if let Some(raster) = self.rasters.remove(&gone) {
                    self.raster_bytes -= footprint(&raster.image);
                }
            }
        }
        Some((Drawn::Image(image, (device.left as f32 + from.0, device.top as f32 + from.1)), counts))
    }

    /// Unit `unit` as a thumb, for drawing at `scale` while the view moves:
    /// drawn at the power of two at or above `scale` onto a page of thumbs,
    /// and kept while its picture is. Made from a sharper thumb where there
    /// is one, which is quick, or else from its picture while there's time
    /// this draw, or else a thumb of another power stands in. None where it
    /// isn't drawn the same alone, is too big for one, or there's none yet
    fn thumb(&mut self, unit: usize, scale: f32) -> Option<(Drawn, Counts)> {
        let _span = super::span::span("thumb");
        if self.rasters_off || !(scale > 0.0) {
            return None;
        }
        let (slot, bounds) = (self.units[unit].slot, self.units[unit].bounds);
        let power = scale.log2().ceil() as i32;
        let side = 2f32.powi(power);
        let (width, height) = ((bounds.width() * side).ceil() as i32 + 2, (bounds.height() * side).ceil() as i32 + 2);
        if width.max(height) > THUMB_SIDE || width <= 2 || height <= 2 {
            return None;
        }
        if let Some(found) = self.kept_thumb(unit, power) {
            return Some(found);
        }
        let key = (slot, power);
        // From a sharper one drawn before this draw, halved
        for sharper in power + 1..=power + 3 {
            if self.kept_thumb(unit, sharper).is_none() {
                continue;
            }
            let Some(source) = self.thumbs.get(&(slot, sharper)) else { continue };
            let (source_page, source_from, serial) = (source.page, source.from, source.serial);
            let (picture, picture_level, waiting, counts, under, version) = (source.picture, source.picture_level, source.waiting, source.counts, source.under, source.version);
            let Some(image) = self.page_image(source_page, serial) else { continue };
            let Some((page, at)) = self.thumb_space(width, height) else { return None };
            let from = Rect::from_xywh(at.left as f32 + 1.0, at.top as f32 + 1.0, bounds.width() * side, bounds.height() * side);
            let canvas = self.thumb_pages[page].surface.canvas();
            canvas.save();
            canvas.clip_rect(Rect::from(at), None, false);
            canvas.clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
            let mut paint = Paint::default();
            paint.set_blend_mode(skia_safe::BlendMode::Src);
            let sampling = SamplingOptions::new(FilterMode::Linear, MipmapMode::None);
            canvas.draw_image_rect_with_sampling_options(&image, Some((&source_from, skia_safe::canvas::SrcRectConstraint::Strict)), from, sampling, &paint);
            canvas.restore();
            let generation = self.thumb_pages[page].generation;
            self.thumb_serial += 1;
            let serial = self.thumb_serial;
            self.thumbs.insert(key, Thumb { page, generation, from, to: bounds, picture, picture_level, waiting, counts, serial, under, version });
            self.thumbs_derived += 1;
            return Some((Drawn::Paged(page, from, bounds, under != 0), counts));
        }
        // From its picture, while there's time
        if self.thumb_deadline.is_some_and(|deadline| Instant::now() > deadline) {
            for other in [power + 1, power - 1, power + 2, power - 2, power + 3, power - 3] {
                if let Some(found) = self.kept_thumb(unit, other) {
                    return Some(found);
                }
            }
            self.thumb_later = true;
            return None;
        }
        // Any picture of it kept will do, the more detailed the better
        let level = self.level(&self.units[unit], side, false);
        let kept = (level..=level + 4).chain((level - 2..level).rev()).find(|&other| self.pictures.contains_key(&(slot, other, true)));
        let picture_level = kept.unwrap_or(level);
        // One not drawn the same alone is drawn over the thumbs of what's
        // under it, made before this draw
        let under = if self.units[unit].alone { 0 } else { self.under(unit) };
        let mut backdrop: Vec<(Image, Rect, Rect, bool)> = Vec::new();
        if under != 0 {
            for lower in 0..unit {
                if !Rect::intersects2(&self.units[lower].bounds, &bounds) {
                    continue;
                }
                let lower_key = (self.units[lower].slot, power);
                let found = self.kept_thumb(lower, power).is_some().then(|| self.thumbs.get(&lower_key)).flatten().map(|thumb| (thumb.page, thumb.serial, thumb.from, thumb.to, thumb.under != 0));
                let Some((lower_page, serial, from, to, over)) = found else {
                    // Later, once that has a thumb, unless it can't have one
                    let lower_bounds = self.units[lower].bounds;
                    let (lw, lh) = ((lower_bounds.width() * side).ceil() as i32 + 2, (lower_bounds.height() * side).ceil() as i32 + 2);
                    self.thumb_later = lw.max(lh) <= THUMB_SIDE;
                    return None;
                };
                let Some(image) = self.page_image(lower_page, serial) else {
                    self.thumb_later = true;
                    return None;
                };
                backdrop.push((image, from, to, over));
            }
        }
        let color = self.page_under([&self.units[unit]]).unwrap_or(Color4f::new(0.0, 0.0, 0.0, 0.0));
        let recorded = self.picture(unit, picture_level, true)?;
        let (picture, waiting, counts) = (recorded.picture.clone(), recorded.waiting > 0, recorded.counts);
        let (page, at) = self.thumb_space(width, height)?;
        let _purpose = super::gpu_census::purpose("raster");
        let canvas = self.thumb_pages[page].surface.canvas();
        canvas.save();
        canvas.clip_rect(Rect::from(at), None, false);
        canvas.clear(color);
        canvas.translate((at.left as f32 + 1.0 - bounds.left * side, at.top as f32 + 1.0 - bounds.top * side));
        let sampling = SamplingOptions::new(FilterMode::Linear, MipmapMode::None);
        for (image, from, to, over) in &backdrop {
            let mut paint = Paint::default();
            paint.set_anti_alias(true);
            if *over {
                paint.set_blend_mode(skia_safe::BlendMode::Src);
            }
            let to = Rect::from_ltrb(to.left * side, to.top * side, to.right * side, to.bottom * side);
            canvas.draw_image_rect_with_sampling_options(image, Some((from, skia_safe::canvas::SrcRectConstraint::Strict)), to, sampling, &paint);
        }
        canvas.scale((side, side));
        canvas.draw_picture(&picture, None, None);
        canvas.restore();
        // Skia does the work of drawing it once flushed, so where time's
        // short it's flushed now, for the time it takes to count
        if self.thumb_deadline.is_some() {
            self.gpu.flush(&mut self.thumb_pages[page].surface);
        }
        let from = Rect::from_xywh(at.left as f32 + 1.0, at.top as f32 + 1.0, bounds.width() * side, bounds.height() * side);
        let generation = self.thumb_pages[page].generation;
        self.thumb_serial += 1;
        let serial = self.thumb_serial;
        let version = self.mark(&self.units[unit]);
        self.thumbs.insert(key, Thumb { page, generation, from, to: bounds, picture: picture.unique_id(), picture_level, waiting, counts, serial, under, version });
        self.thumbs_made += 1;
        Some((Drawn::Paged(page, from, bounds, under != 0), counts))
    }

    /// What's under unit `unit`, as the units it's drawn over and where,
    /// hashed, never 0
    fn under(&self, unit: usize) -> u64 {
        let bounds = self.units[unit].bounds;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for lower in &self.units[..unit] {
            if Rect::intersects2(&lower.bounds, &bounds) {
                (lower.slot, lower.bounds.left.to_bits(), lower.bounds.top.to_bits(), lower.bounds.right.to_bits(), lower.bounds.bottom.to_bits()).hash(&mut hasher);
                self.mark(lower).hash(&mut hasher);
            }
        }
        hasher.finish().max(1)
    }

    /// Unit `unit`'s thumb for `power`, if it's kept and still as the unit
    /// is drawn
    fn kept_thumb(&mut self, unit: usize, power: i32) -> Option<(Drawn, Counts)> {
        let (slot, bounds) = (self.units[unit].slot, self.units[unit].bounds);
        let thumb = self.thumbs.get(&(slot, power))?;
        let page = self.thumb_pages.get(thumb.page)?;
        if page.generation != thumb.generation || thumb.to != bounds || thumb.version != self.mark(&self.units[unit]) {
            return None;
        }
        if thumb.under != 0 && thumb.under != self.under(unit) {
            return None;
        }
        let fine = match self.pictures.get(&(slot, thumb.picture_level, true)) {
            Some(recorded) => recorded.picture.unique_id() == thumb.picture,
            None => !thumb.waiting,
        };
        if !fine {
            return None;
        }
        let drawn = (Drawn::Paged(thumb.page, thumb.from, thumb.to, thumb.under != 0), thumb.counts);
        self.thumb_pages[thumb.page].used = self.frame;
        Some(drawn)
    }

    /// Page `page` as it was before this draw drew on it, if thumb `serial`
    /// is on it: what's drawn on it from it then draws from that, rather
    /// than Skia copying the page each time
    fn page_image(&mut self, page: usize, serial: u64) -> Option<Image> {
        let _span = super::span::span("page image");
        if self.page_images.len() < self.thumb_pages.len() {
            self.page_images.resize(self.thumb_pages.len(), None);
        }
        if self.page_images[page].is_none() {
            let image = self.thumb_pages[page].surface.image_snapshot();
            self.page_images[page] = Some((image, self.thumb_serial));
        }
        let (image, upto) = self.page_images[page].as_ref()?;
        (serial <= *upto).then(|| image.clone())
    }

    /// Makes thumbs ahead, a little at a time, for the view as it is and
    /// zoomed out up to 16 times, so zooming out has them. True if there's
    /// more to make
    fn prewarm(&mut self, view: &View, px: f32, levels: &[(Rect, f32)]) -> bool {
        let _span = super::span::span("prewarm");
        let start = Instant::now();
        let (cx, cy) = ((view.x + view.w / 2.0) as f32, (view.y + view.h / 2.0) as f32);
        self.thumbs_ahead = true;
        self.thumb_deadline = Some(start + Duration::from_millis(4));
        let mut more = false;
        // The levels further out first, then as the view is and zoomed out
        // a little
        let near = (0..=1).map(|n| {
            let grow = (1 << n) as f32;
            let (w, h) = (view.w as f32 * grow, view.h as f32 * grow);
            (Rect::from_xywh(cx - w / 2.0, cy - h / 2.0, w, h), px / grow)
        });
        let targets: Vec<(Rect, f32)> = levels.iter().copied().chain(near).collect();
        'out: for (area, scale) in targets {
            let power = scale.log2().ceil() as i32;
            let mut near: Vec<(f32, usize)> = (0..self.units.len())
                .filter(|&unit| Rect::intersects2(&self.units[unit].bounds, &area))
                .filter(|&unit| !self.thumbs.contains_key(&(self.units[unit].slot, power)))
                .map(|unit| {
                    let center = self.units[unit].bounds.center();
                    ((center.x - cx).hypot(center.y - cy), unit)
                })
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, unit) in near {
                if start.elapsed() > Duration::from_millis(4) {
                    more = true;
                    break 'out;
                }
                if self.thumb(unit, scale).is_none() && self.thumbs_full {
                    break 'out;
                }
            }
        }
        self.thumbs_ahead = false;
        self.thumbs_full = false;
        self.thumb_deadline = None;
        self.thumb_later = false;
        self.page_images.clear();
        // Drawn now, rather than with what's drawn next
        if std::mem::take(&mut self.thumbs_made) + std::mem::take(&mut self.thumbs_derived) > 0 {
            let _ = self.gpu.context.flush_and_submit();
        }
        if more {
            self.drew = true;
        }
        more
    }

    /// Room for a thumb `width` by `height` pixels: on a page with room, a
    /// new page, or else the page least lately used, cleared, unless that's
    /// in use for this draw, or the thumb is made ahead
    fn thumb_space(&mut self, width: i32, height: i32) -> Option<(usize, skia_safe::IRect)> {
        let frame = self.frame;
        for (index, page) in self.thumb_pages.iter_mut().enumerate() {
            if let Some(at) = page.place(width, height) {
                page.used = frame;
                return Some((index, at));
            }
        }
        if self.thumb_pages.len() < THUMB_PAGES {
            let _purpose = super::gpu_census::purpose("raster");
            let mut surface = self.gpu.own_surface(THUMB_PAGE, THUMB_PAGE, 1)?;
            surface.canvas().clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
            self.thumb_pages.push(ThumbPage { surface, rows: Vec::new(), bottom: 0, used: frame, generation: 0 });
            let index = self.thumb_pages.len() - 1;
            return self.thumb_pages[index].place(width, height).map(|at| (index, at));
        }
        if self.thumbs_ahead {
            self.thumbs_full = true;
            return None;
        }
        let (index, page) = self.thumb_pages.iter_mut().enumerate().filter(|(_, page)| page.used != frame).min_by_key(|(_, page)| page.used)?;
        page.rows.clear();
        page.bottom = 0;
        page.generation += 1;
        self.pages_cleared += 1;
        page.used = frame;
        page.surface.canvas().clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
        self.thumbs.retain(|_, thumb| thumb.page != index);
        page.place(width, height).map(|at| (index, at))
    }

    /// Thumbs as they're drawn, once all that's drawn of them for a view is
    fn unpage(&mut self, drawn: Vec<Drawn>) -> Vec<Drawn> {
        let _span = super::span::span("unpage");
        self.page_images.clear();
        self.thumb_deadline = None;
        if !drawn.iter().any(|item| matches!(item, Drawn::Paged(..))) {
            return drawn;
        }
        let images: Vec<Image> = self.thumb_pages.iter_mut().map(|page| page.surface.image_snapshot()).collect();
        drawn
            .into_iter()
            .map(|item| match item {
                Drawn::Paged(page, from, to, over) => Drawn::Thumb(images[page].clone(), from, to, over),
                other => other,
            })
            .collect()
    }

    fn clear_rasters(&mut self) {
        self.rasters.clear();
        self.raster_bytes = 0;
    }

    fn ask<K: AsRef<str>>(&mut self, images: &[(K, f64)], at: Option<Rect>) {
        for (key, width) in images {
            let key = key.as_ref();
            self.for_next.remove(key);
            if self.failed.get(key).is_some_and(|(at, wait)| at.elapsed() < *wait) {
                continue;
            }
            let asked = self.asked.get(key).copied().unwrap_or(0.0);
            if *width > asked * 1.05 {
                self.asked.insert(key.to_string(), *width);
                // Kept in halvings, what's here may be as big as that takes
                let fill = !key.starts_with(EFFECT);
                let fits = |img: &Img| !img.stale && img.image.width().max(img.image.height()) as u32 == super::run::fitted(img.original, *width);
                let awaited = || self.lessened.contains(key) || self.effects_waiting.iter().any(|(.., on)| on.iter().any(|on| on == key));
                if fill && asked > 0.0 && self.images.get(key).is_some_and(fits) && !awaited() {
                    continue;
                }
                self.request(key, *width, at);
            }
        }
    }

    /// Asks for `images` effect `key` runs on. Where that's in view they're
    /// had before what's only drawn there, as it shows nothing till it's run
    fn ask_for_effect(&mut self, key: &str, images: &[(String, f64)]) {
        let at = self.effect_at.get(key).copied();
        let view = self.view.as_ref().map(|view| Rect::from_xywh(view.x as f32, view.y as f32, view.w as f32, view.h as f32));
        let first = view.filter(|view| at.is_some_and(|at| Rect::intersects2(&at, view)));
        for image in images {
            let at = if image.0.starts_with(EFFECT) { at } else { first.or(at) };
            self.ask(std::slice::from_ref(image), at);
        }
    }

    /// Asks the page for image `key` about `width` pixels wide, or runs a
    /// node's effects for it
    fn request(&mut self, key: &str, width: f64, at: Option<Rect>) {
        if key.starts_with(EFFECT) {
            let began = Instant::now();
            if let Some(at) = at {
                self.effect_at.insert(key.to_string(), at);
            }
            self.effect(key, width);
            self.inputs_took += began.elapsed();
        } else {
            let here = self.images.get(key).filter(|_| !self.effects_waiting.iter().any(|(.., on)| on.iter().any(|on| on == key)));
            let sharper = here.map(|img| image_takes(img.original, super::run::fitted(img.original, width)));
            self.requests.send(Request { key: key.to_string(), width, at, tab: self.tab.clone(), sharper });
        }
    }

    /// Runs the custom effects or shader fill `key` names, see `tree_effect`
    fn effect(&mut self, key: &str, width: f64) {
        let _span = super::span::span("effect input");
        let _purpose = super::gpu_census::purpose("effect input");
        // Put off before, it'd be made as small as it was asked for then once
        // it's come as big as it is now
        self.effects_later.retain(|(later, _)| later != key);
        if let Some((id, _, fill)) = tree_effect_of(key) {
            self.tree_effect(key, id, fill, width);
        }
    }

    /// Hands what's drawn on `surface` to the effects' thread, which reads it
    /// once the GPU has drawn it. Read here, this thread waited for the GPU
    /// to draw all it had been given first, tens of milliseconds with tiles
    /// drawn in the same pass, as nodes with effects came into view, and
    /// Skia took as long again to make room to read a big one into
    fn read_for_effects(&mut self, surface: Surface, run: Run) {
        let _span = super::span::span("submit effect input");
        let Some(drawn) = self.gpu.hand_over(surface) else {
            log::warn!("native renderer: couldn't read the input of {}'s effects", run.key);
            self.kept.lock().unwrap().end(&run.key, run.number);
            // Asked for again later, as one that couldn't be run
            self.handle(Msg::Failed(run.key));
            return;
        };
        let input = super::effects::Input::new((run.width * run.height * 4) as usize, &self.inputs);
        let _ = self.effects.send(Job::Run(Run { drawn: Some(drawn), _input: Some(input), ..run }));
    }

    /// Runs the custom effects of render tree node `id`, or its shader fill
    /// `fill`, as Figma's canvas does: at a pixel a unit, on the node's
    /// content as drawn over the box they cover, in the node's own space
    fn tree_effect(&mut self, key: &str, id: u32, fill: Option<usize>, width: f64) {
        let _span = super::span::span("effect input");
        let began = Instant::now();
        let Some(tree) = &self.tree else {
            return;
        };
        // Gone since, while the node's run before was waited for
        let Some(effect) = tree.effect(id, fill) else {
            self.asked.remove(key);
            return;
        };
        let of = std::sync::Arc::new(super::effects::RanOn {
            tab: self.tab.clone(),
            content: effect.child.map_or(0, |child| tree.content(child)),
            chain: effect.chain.clone(),
            area: [effect.area.left, effect.area.top, effect.area.right, effect.area.bottom].map(f32::to_bits),
            to: super::tree::bits(&effect.to),
        });
        let kept = {
            let mut kept = self.kept.lock().unwrap();
            kept.has(key) || kept.has_as_another(key, &of)
        };
        if self.runs_as_before(&effect.node) && !kept {
            // Asked for again once it's done, so not asked for meanwhile
            self.effects_again.retain(|key, (node, _)| *node != effect.node || tree.runs(key));
            self.effects_again.insert(key.to_string(), (effect.node.clone(), width));
            self.asked.remove(key);
            return;
        }
        self.effect_nodes.insert(key.to_string(), effect.stand_in.clone());
        self.effect_last.insert(key.to_string(), effect.last_drawn.clone());
        if kept {
            let _ = self.effects.send(Job::Resize { key: key.to_string(), width, gone: 0 });
            return;
        }
        let Some(inverse) = effect.to.invert() else {
            return;
        };
        let area = effect.area;
        let scale = (RENDER_LIMIT as f32 / area.width().max(area.height())).min(1.0);
        let (pw, ph) = ((area.width() * scale).ceil().max(1.0) as i32, (area.height() * scale).ceil().max(1.0) as i32);
        if effect.child.is_some() && inputs_full(&self.inputs, (pw * ph * 4) as usize, self.inputs_spent(), &mut self.effects_later, key, width) {
            return;
        }
        let mut same = true;
        // A shader fill runs on nothing
        let surface = match effect.child {
            None => None,
            Some(child) => {
                let making = super::span::span("make its surface");
                let Some(mut surface) = self.gpu.own_surface(pw, ph, 1) else {
                    return;
                };
                drop(making);
                let canvas = surface.canvas();
                canvas.scale((scale, scale));
                canvas.translate((-area.left, -area.top));
                canvas.concat(&inverse);
                // The surface's own pixels, which its matrix already maps to
                let drawing = super::span::span("record effect input");
                let input = |fitted: &Fitted| {
                    canvas.clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
                    let mut drawer = Drawer::new(tree, &self.images, &self.kit, canvas, 1.0);
                    drawer.fitted = Some(fitted);
                    drawer.draw(child);
                    (drawer.missing_images, drawer.sharper_images, drawer.used_images, drawer.bigger_images)
                };
                let mut fitted = Fitted::default();
                let (mut missing, mut sharp, mut used, bigger) = input(&fitted);
                // Drawn again with those bigger than it takes, as something
                // close up had them, made as small as they'd have come for it
                if missing.is_empty() && !bigger.is_empty() {
                    let mut sheet = None;
                    for (image, fits) in bigger {
                        let Some(img) = self.images.get(&image) else { continue };
                        let halvings = (img.image.width().max(img.image.height()) as u32 / fits.max(1)).ilog2();
                        if let Some(small) = halved(&mut self.gpu, &mut sheet, img, halvings, true) {
                            fitted.insert((image, fits), small);
                        }
                    }
                    (missing, sharp, used, _) = input(&fitted);
                }
                let others = |mut images: Vec<(String, f64)>| {
                    images.retain(|(image, _)| image != key);
                    images
                };
                let (images, mut used) = (others(missing), others(used));
                drop(drawing);
                // Images let go of since it last ran are had again first, and
                // what it drew then is shown till they're back, rather than
                // what it draws on small copies of them
                let gone: Vec<(String, f64)> = used.iter().filter(|(image, width)| self.is_lessened(image, *width)).cloned().collect();
                let again = self.images.contains_key(key);
                // Those that couldn't be had aren't waited for, or it would
                // never run. It runs again if they do come
                let (lost, mut images): (Vec<_>, Vec<_>) = images.into_iter().partition(|(image, _)| self.failed.contains_key(image));
                // What nodes and other effects drew can change under its key
                same = lost.is_empty() && !used.iter().any(|(image, _)| image.starts_with(EFFECT));
                used.extend(lost);
                // Nor does it run on copies smaller than it takes, as an
                // image's thumbnail drew, to run again once those come
                images.extend(others(sharp).into_iter().filter(|(image, _)| !self.failed.contains_key(image)));
                // Those it waits for are its too, kept from when they come till
                // it runs, which others may put off
                used.extend(images.iter().cloned());
                self.effect_images.insert(key.to_string(), EffectImages { at: Instant::now(), again, images: used });
                let images = if images.is_empty() && self.images.contains_key(key) { gone } else { images };
                if !images.is_empty() {
                    // Asked for still: run again once one of those images comes,
                    // not each time what draws it is recorded or another image comes
                    let on: Vec<String> = images.iter().map(|(image, _)| image.clone()).collect();
                    self.effects_waiting.retain(|(waiting, _, _)| waiting != key);
                    self.effects_waiting.push((key.to_string(), width, on));
                    self.ask_for_effect(key, &images);
                    return;
                }
                Some(surface)
            }
        };
        #[cfg(test)]
        EFFECTS_RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        trace(|| format!("effect input {key} {pw}x{ph} took={:.1}", began.elapsed().as_secs_f64() * 1000.0));
        self.effects_running.retain(|_, (node, at)| *node != effect.node || at.elapsed() < EFFECT_PATIENCE);
        self.effects_running.insert(key.to_string(), (effect.node.clone(), Instant::now()));
        self.effects_again.remove(key);
        // Wanted again if it's been let go of since it last ran, as by an
        // undo or another tab, which would have it skipped
        let mut kept = self.kept.lock().unwrap();
        kept.stale.remove(key);
        let number = kept.ask(key);
        drop(kept);
        let run = Run { key: key.to_string(), number, tab: self.tab.clone(), node: effect.node, chain: effect.chain, drawn: None, pixels: Vec::new(), width: pw as u32, height: ph as u32, scale, of: same.then_some(of), shown: width, _input: None };
        match surface {
            Some(surface) => self.read_for_effects(surface, run),
            None => {
                let _ = self.effects.send(Job::Run(run));
            }
        }
    }

    /// Draws tile `key`: every unit over it, in order. Exact tiles take
    /// Figma's 16 samples a pixel, others one with anti-aliased edges, which
    /// is many times quicker
    fn draw_tile(&mut self, key: TileKey, phase: (f32, f32), exact: bool, draft: bool) -> Option<Tile> {
        let _span = super::span::span("draw tile");
        let _purpose = super::gpu_census::purpose("drawing tiles");
        let exact = exact && !draft;
        if let Some(pending) = self.pending.take_if(|pending| (pending.key, pending.phase, pending.exact, pending.draft) == (key, phase, exact, draft)) {
            return self.step_tile(pending);
        }
        self.rasters_made = 0;
        let ss = if exact { self.supersample(key.px()) } else { 1 };
        // Exact tiles not supersampled take 4 samples a pixel instead of
        // smoothing each shape's edges alone, which where shapes share an
        // edge lets what's under them show through as a seam
        let msaa = exact && ss == 1 && self.config.samples < 4;
        let samples = if msaa { 4 } else { self.config.samples };
        // Skia takes the samples only for what's drawn anti-aliased
        let aa = ss < 4;
        // Scratch surfaces are told apart by `ss`, multisampled ones as 0
        let kind = if msaa { 0 } else { ss };
        let area = key.area();
        let px = key.px();
        let units: Vec<usize> = (0..self.units.len()).filter(|&i| Rect::intersects2(&self.units[i].bounds, &area)).collect();
        let mut counts = Counts::default();
        let mut pictures: Vec<Drawn> = Vec::new();
        let mut whole = Vec::new();
        // Timing waits for the GPU, so only some tiles are timed
        self.made += 1;
        let timing = super::dev() && (self.made % 8 == 0 || tracing());
        let start = Instant::now();
        // Thumbs a tile needs are all made: they cost about what playing
        // the unit would, and later tiles and views use them again
        self.thumb_deadline = None;
        let page = self.page_under(units.iter().map(|&unit| &self.units[unit])).unwrap_or(Color4f::new(0.0, 0.0, 0.0, 0.0));
        for unit in units {
            // Too small to see: left out, as the drawer would
            let bounds = self.units[unit].bounds;
            if bounds.width().max(bounds.height()) * px < if draft { DRAFT_SMALLEST } else { 0.5 } {
                continue;
            }
            // Quick tiles while the view moves draw what thumbs there are
            if !exact {
                if let Some((drawn, drawn_counts)) = self.thumb(unit, px) {
                    counts += drawn_counts;
                    pictures.push(drawn);
                    whole.push(true);
                    continue;
                }
                self.thumb_later = false;
            }
            let level = self.level(&self.units[unit], px, exact);
            let level = if draft { DRAFT_LEVEL + level } else { level };
            if let Some((drawn, drawn_counts)) = self.drawn(unit, level, aa, px * ss as f32, (phase, ss as f32)) {
                counts += drawn_counts;
                let unit = &self.units[unit];
                whole.push(!exact || !matches!(drawn, Drawn::Picture(_)) || unit.blends || unit.on_page);
                pictures.push(drawn);
            }
        }
        let pictures = self.unpage(pictures);
        let recorded = start.elapsed();
        let before = if tracing() { gpu_counters() } else { [0.0; 6] };
        let scratch = match self.scratch.iter().position(|(of, _)| *of == kind) {
            Some(found) => self.scratch.swap_remove(found).1,
            // Outside Skia's cache, so its memory goes as soon as it does
            None => self.gpu.own_surface(TILE * ss, TILE * ss, samples)?,
        };
        let offset = ((-key.x * TILE * ss) as f32 - phase.0 * ss as f32, (-key.y * TILE * ss) as f32 - phase.1 * ss as f32);
        let side = TILE * ss;
        let parts = pictures.iter().zip(whole).map(|(drawn, whole)| (weight(drawn, offset, px * ss as f32, (side, side)), !whole)).collect();
        let mut pending = Pending {
            key,
            phase,
            exact,
            draft,
            blurry: false,
            pictures,
            parts,
            next: 0,
            rows: 0,
            group: pace::FIRST,
            shrunk: None,
            scratch,
            ss,
            msaa,
            offset,
            counts,
            timing,
            started: start,
            recorded,
            played: Duration::ZERO,
            flushed: Duration::ZERO,
            before,
            steps: 0,
            longest: Duration::ZERO,
        };
        pending.scratch.canvas().clear(page);
        self.step_tile(pending)
    }

    /// Draws more of tile `pending`: a quick one all at once, an exact one
    /// for about `TILE_SLICE`, then the rest later, so the view is never
    /// held up long by it. Returns the tile once it's all drawn
    fn step_tile(&mut self, mut pending: Pending) -> Option<Tile> {
        let _span = super::span::span("step tile");
        let began = Instant::now();
        let scale = pending.key.px() * pending.ss as f32;
        let mut groups = 0;
        #[cfg(test)]
        SLICES[0].fetch_add(pending.exact as usize, std::sync::atomic::Ordering::Relaxed);
        self.sliced = 0;
        // Nor less at once for how long it takes to tell the GPU, or a busy
        // processor would have it take forever
        let all: usize = pending.parts.iter().map(|(weight, _)| weight).sum();
        let (least, most) = (all.div_ceil(pace::SLICES), self.pace.most(all));
        while pending.next < pending.pictures.len() {
            if !pending.exact {
                let at = Instant::now();
                play(pending.scratch.canvas(), &pending.pictures, pending.offset, scale);
                pending.next = pending.pictures.len();
                self.sliced = all;
                pending.played += at.elapsed();
                if pending.timing {
                    let at = Instant::now();
                    self.gpu.flush(&mut pending.scratch);
                    pending.flushed += at.elapsed();
                }
                break;
            }
            if groups > 0 && (self.sliced >= most || began.elapsed() >= tile_slice()) {
                // What's drawn so far goes to the GPU meanwhile
                self.gpu.context.submit(None);
                pending.steps += 1;
                self.pending = Some(pending);
                return None;
            }
            let room = pending.group.max(least).min(most - self.sliced);
            let (next, height) = (pending.next, pending.scratch.height());
            let (whole, strips) = pending.parts[next];
            #[cfg(test)]
            let at_once = AT_ONCE.load(std::sync::atomic::Ordering::Relaxed);
            #[cfg(test)]
            let strips = strips && at_once == 0;
            let at = Instant::now();
            let canvas = pending.scratch.canvas();
            let (end, drawn) = if strips && (pending.rows > 0 || whole > room) {
                // Of the rows it's in. The first and last strip go on to the
                // edges, should any of it be past its bounds
                let at = placed(&pending.pictures[next], pending.offset, scale).unwrap_or_default();
                let [first, last] = [at.top, at.bottom].map(|y| y.clamp(0.0, height as f32) as i32);
                let all = (last - first).max(1);
                let top = pending.rows.max(first);
                let rows = ((all as f64 * room as f64 / whole as f64) as i32).max(STRIP);
                let bottom = if top + rows + STRIP / 2 >= last { height } else { top + rows };
                canvas.save();
                canvas.clip_irect(skia_safe::IRect::new(0, pending.rows, height, bottom), None);
                play(canvas, &pending.pictures[next..next + 1], pending.offset, scale);
                canvas.restore();
                let drawn = (whole as f64 * (bottom.min(last) - top).max(1) as f64 / all as f64).ceil() as usize;
                pending.rows = if bottom == height { 0 } else { bottom };
                (if bottom == height { next + 1 } else { next }, drawn)
            } else {
                let mut drawn = whole;
                let mut end = next + 1;
                while let Some((more, _)) = pending.parts.get(end).filter(|(more, _)| drawn + more <= room) {
                    drawn += more;
                    end += 1;
                }
                #[cfg(test)]
                if at_once > 0 {
                    end = next.saturating_add(at_once).min(pending.pictures.len());
                }
                play(canvas, &pending.pictures[next..end], pending.offset, scale);
                (end, drawn)
            };
            let flushing = Instant::now();
            // Skia does most of the work of drawing here, not as it's told
            // what to draw, so what it's given at once is kept to a slice
            self.gpu.flush(&mut pending.scratch);
            let took = at.elapsed();
            pending.played += flushing - at;
            pending.flushed += flushing.elapsed();
            self.sliced += drawn;
            pending.next = end;
            pending.longest = pending.longest.max(took);
            groups += 1;
            if took > TILE_SLICE {
                pending.group = (pending.group / 2).max(1);
            } else if took < TILE_SLICE / 4 {
                pending.group = (pending.group * 2).min(pace::ALL);
            }
        }
        // Nor is it made as small as the tile along with that where it's slow,
        // but in two
        let slow = pending.exact && self.pace.slow();
        if slow && groups > 0 {
            self.gpu.context.submit(None);
            pending.steps += 1;
            self.pending = Some(pending);
            return None;
        }
        let tail = Instant::now();
        if pending.timing && pending.shrunk.is_none() {
            self.gpu.context.submit(Some(SyncCpu::Yes));
        }
        let (tex, backend, mut target, from) = match pending.shrunk.take() {
            Some(shrunk) => shrunk,
            None => {
                let tex = self.tex(TILE, TILE)?;
                let backend = tex.backend();
                let target = self.target(&tex)?;
                (tex, backend, target, 0)
            }
        };
        let to = if slow && from == 0 { TILE / 2 } else { TILE };
        {
            let drawn = pending.scratch.image_snapshot();
            let source = skia_safe::IRect::from_wh(TILE * pending.ss, TILE * pending.ss);
            target.canvas().save();
            target.canvas().clip_irect(skia_safe::IRect::new(0, from, TILE, to), None);
            if pending.ss == 1 {
                let mut paint = Paint::default();
                paint.set_blend_mode(skia_safe::BlendMode::Src);
                let whole = Rect::from_iwh(TILE, TILE);
                let from = Rect::from(source);
                target.canvas().draw_image_rect(&drawn, Some((&from, skia_safe::canvas::SrcRectConstraint::Strict)), whole, &paint);
            } else {
                shrink(&mut target, &drawn, source, self.average.as_ref());
            }
            target.canvas().restore();
        }
        if to < TILE {
            self.gpu.flush(&mut target);
            pending.steps += 1;
            pending.shrunk = Some((tex, backend, target, to));
            self.pending = Some(pending);
            return None;
        }
        let image = self.finish(&backend, false);
        drop(target);
        let image = image?;
        let Pending { key, phase, exact, draft, blurry, pictures, scratch, ss, msaa, counts, timing, started, recorded, played, flushed, before, steps, longest, .. } = pending;
        let px = key.px();
        if timing {
            let gpu = tail.elapsed();
            let mut stats = stats().lock().unwrap();
            let mix = |mean: &mut f64, ms: f64| *mean = if *mean == 0.0 { ms } else { *mean * 0.9 + ms * 0.1 };
            mix(&mut stats.tile_record_ms, recorded.as_secs_f64() * 1000.0);
            mix(&mut stats.tile_play_ms, (played + flushed).as_secs_f64() * 1000.0);
            mix(&mut stats.tile_gpu_ms, gpu.as_secs_f64() * 1000.0);
            drop(stats);
            let vram = if tracing() { self.gpu.used() >> 20 } else { 0 };
            let wall = started.elapsed();
            trace(|| {
                let ms = |d: Duration| d.as_secs_f64() * 1000.0;
                let after = gpu_counters();
                let [made, made_ms, programs, programs_ms, pipelines, pipelines_ms] = std::array::from_fn(|i| after[i] - before[i]);
                let kinds = super::committed::take_kinds();
                format!(
                    "  tile {},{} px={px:.4} draft={draft} exact={exact} units={} record={:.1} play={:.1} flush={:.1} gpu={:.1} steps={steps} longest={:.1} wall={:.1} vram={vram} made={made}/{made_ms:.1} programs={programs}/{programs_ms:.1} pipelines={pipelines}/{pipelines_ms:.1} kinds: {kinds}",
                    key.x,
                    key.y,
                    pictures.len(),
                    ms(recorded),
                    ms(played),
                    ms(flushed),
                    ms(gpu),
                    ms(longest),
                    ms(wall)
                )
            });
        }
        self.scratch.push((if msaa { 0 } else { ss }, scratch));
        #[cfg(test)]
        if exact {
            EXACT_DRAWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            *LAST_EXACT.lock().unwrap() = Some(Instant::now());
        }
        Some(Tile { image, tex, phase, used: self.frame, counts, stale: false, dirt: Vec::new(), seen: false, exact, draft: draft || blurry, photos: false, soft: Vec::new(), lacks: Default::default(), lacked: false, resized: Vec::new(), coarse: Coarse::default(), #[cfg(test)] drew: Vec::new(), vello: false, drawn: 0, came: if blurry { 0 } else { self.arrivals } })
    }

    /// The color of the page, which what's right on it and blends blends
    /// with. None where it's hidden or see-through, as Figma blends with
    /// nothing there
    fn page_color(&self) -> Option<Color4f> {
        self.tree.as_ref().and_then(Tree::background)?.0
    }

    /// What's under units `shown`: the page's color where any of them
    /// blends, and nothing where none does, as the page's color is put under
    /// what's drawn as it's shown
    fn page_under<'a>(&self, shown: impl IntoIterator<Item = &'a Unit>) -> Option<Color4f> {
        let page = self.page_color().filter(|_| !self.off_page)?;
        let blends = shown.into_iter().any(|unit| unit.blends);
        self.page_drawn.set(self.page_drawn.get() || blends);
        blends.then_some(page)
    }

    fn background(&self) -> Color4f {
        match self.tree.as_ref().and_then(Tree::background) {
            Some((Some(background), ..)) => background,
            Some((None, _, true)) => Color4f::new(31.0 / 255.0, 31.0 / 255.0, 31.0 / 255.0, 1.0),
            _ => Color4f::new(1.0, 1.0, 1.0, 1.0),
        }
    }

    /// Figma's checkerboard for a page with its background hidden. It's
    /// anchored to the canvas, its squares 8 units wide at 100% and halved or
    /// doubled at each power of two of zoom, so they stay 5.7 to 11.3 points
    /// `origin` is the view's corner in device pixels, unrounded, as Figma
    /// places the pattern
    fn checker(&self, origin: (f64, f64), px: f32, zoom: f64) -> Option<Paint> {
        let (transparent, dark) = match self.tree.as_ref().and_then(Tree::background) {
            Some((_, transparent, dark)) => (transparent, dark),
            None => (false, false),
        };
        if !transparent {
            return None;
        }
        checker_paint(self.checker.as_ref()?, dark, origin, px, zoom)
    }

    /// Figma's pixel grid, see `present::grid_paint`
    fn pixel_grid(&self, canvas: &skia_safe::Canvas, origin: (f64, f64), px: f32, width: i32, height: i32) {
        if let Some(paint) = self.grid.as_ref().and_then(|grid| grid_paint(grid, origin, px)) {
            canvas.draw_rect(Rect::from_iwh(width, height), &paint);
        }
    }

    /// Draws `view` onto `target`, for the dev tools and where Vello can't,
    /// with the tiles it's missing drawn first
    fn compose(&mut self, target: &mut Surface, view: &View) {
        let size = (target.width() as u32, target.height() as u32);
        if let Some(color) = view.outline() {
            target.canvas().clear(color);
            return;
        }
        let (drawn, preview, width, height) = view.drawn(size);
        if !preview {
            return self.compose_at(target, view);
        }
        // A pixel preview: the view drawn at its pixels from the one the
        // corner is in, then magnified, each pixel a square
        let (cx, cy) = ((view.x * drawn as f64).floor(), (view.y * drawn as f64).floor());
        let small = View { x: cx / drawn as f64, y: cy / drawn as f64, w: width as f64 / drawn as f64, h: height as f64 / drawn as f64, preview: 0.0, ..view.clone() };
        let Some(mut surface) = self.gpu.surface(width, height, 1) else {
            return;
        };
        self.compose_at(&mut surface, &small);
        let px = view.px(size.0);
        let scale = px / drawn;
        let image = surface.image_snapshot();
        // Its corner lands on a whole pixel, as the view's does
        let at = (small.x * px as f64 - (view.x * px as f64).round()) as f32;
        let at_y = (small.y * px as f64 - (view.y * px as f64).round()) as f32;
        let dest = Rect::from_xywh(at, at_y, width as f32 * scale, height as f32 * scale);
        let canvas = target.canvas();
        canvas.draw_image_rect_with_sampling_options(&image, None, dest, SamplingOptions::new(FilterMode::Nearest, MipmapMode::None), &Paint::default());
        if view.grid {
            self.pixel_grid(canvas, (view.x * px as f64, view.y * px as f64), px, size.0 as i32, size.1 as i32);
        }
    }

    /// `compose` at the window's own pixels
    fn compose_at(&mut self, target: &mut Surface, view: &View) {
        let _span = super::span::span("compose at");
        self.check();
        self.frame += 1;
        let (width, height) = (target.width(), target.height());
        let px = (width as f64 / view.w) as f32;
        // Tiles land on whole pixels, as Figma's do, which keeps them sharp
        let ox = (view.x * px as f64).round() as i32;
        let oy = (view.y * px as f64).round() as i32;
        if self.tiles.values().any(|tile| tile.phase != (0.0, 0.0)) {
            self.clear_tiles();
        }
        let pxb = px.to_bits();
        let mut needed: Vec<TileKey> = Vec::new();
        for y in oy.div_euclid(TILE)..=(oy + height).div_euclid(TILE) {
            for x in ox.div_euclid(TILE)..=(ox + width).div_euclid(TILE) {
                needed.push(TileKey { px: pxb, x, y });
            }
        }
        // Nearest the middle first
        let (mx, my) = ((ox + width / 2) as f32 / TILE as f32, (oy + height / 2) as f32 / TILE as f32);
        needed.sort_by(|a, b| {
            let da = (a.x as f32 + 0.5 - mx).powi(2) + (a.y as f32 + 0.5 - my).powi(2);
            let db = (b.x as f32 + 0.5 - mx).powi(2) + (b.y as f32 + 0.5 - my).powi(2);
            da.total_cmp(&db)
        });
        // Missing tiles first, then out of date ones, and one drawn quickly
        // while the view moved
        let mut order: Vec<TileKey> = needed.iter().copied().filter(|key| !self.tiles.contains_key(key)).collect();
        order.extend(needed.iter().copied().filter(|key| self.tiles.get(key).is_some_and(|tile| tile.stale)));
        if self.moved.elapsed() >= REFINE_AFTER {
            order.extend(needed.iter().copied().find(|key| self.tiles.get(key).is_some_and(|tile| !tile.stale && !tile.exact)));
        }
        for key in order {
            let mut tile = self.draw_tile(key, (0.0, 0.0), true, false);
            // It's drawn a slice at a time, and here there's no next frame for
            // the rest
            while tile.is_none() && self.pending.is_some() {
                tile = self.draw_tile(key, (0.0, 0.0), true, false);
            }
            if let Some(tile) = tile {
                self.put_tile(key, tile);
            }
        }
        let checker = self.checker((view.x * px as f64, view.y * px as f64), px, view.zoom);
        let canvas = target.canvas();
        canvas.clear(self.background());
        if let Some(checker) = &checker {
            canvas.draw_paint(checker);
        }
        // Where a tile couldn't be drawn, the pictures are played straight
        // onto the view at this zoom
        let missing: Vec<TileKey> = needed.iter().copied().filter(|key| !self.tiles.contains_key(key)).collect();
        let live_start = Instant::now();
        if !missing.is_empty() {
            let mut holes = skia_safe::Region::new();
            for key in &missing {
                holes.op_rect(skia_safe::IRect::from_xywh(key.x * TILE - ox, key.y * TILE - oy, TILE, TILE), skia_safe::region::RegionOp::Union);
            }
            let view_area = Rect::from_xywh(view.x as f32, view.y as f32, width as f32 / px, height as f32 / px);
            // Background blurs read what's drawn around them, so the whole
            // view is drawn, and then the holes taken from it. Drawn in the
            // holes alone, a blur would see nothing past their edges and show
            // a seam there
            let mut pictures = Vec::new();
            for unit in 0..self.units.len() {
                let bounds = self.units[unit].bounds;
                if !Rect::intersects2(&bounds, &view_area) || bounds.width().max(bounds.height()) * px < 0.5 {
                    continue;
                }
                let level = self.level(&self.units[unit], px, false);
                if let Some(recorded) = self.picture(unit, level, true) {
                    pictures.push(recorded.picture.clone());
                }
            }
            let play = |canvas: &skia_safe::Canvas, x: i32, y: i32| {
                canvas.translate((x as f32, y as f32));
                canvas.scale((px, px));
                for picture in &pictures {
                    canvas.draw_picture(picture, None, None);
                }
            };
            // Drawn whole onto a surface kept while the view
            // and what's in it stay the same, as they do while tiles fill in
            let size = (width, height);
            let drawn = (ox, oy, pxb, pictures.iter().map(|picture| picture.unique_id()).collect::<Vec<u32>>());
            if self.live.as_ref().is_none_or(|(surface, _)| (surface.width(), surface.height()) != size) {
                self.live = self.gpu.surface(size.0, size.1, self.config.samples).map(|surface| (surface, None));
            }
            if let Some((surface, shows)) = self.live.as_mut() {
                if shows.as_ref() != Some(&drawn) {
                    let live_canvas = surface.canvas();
                    live_canvas.clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
                    live_canvas.save();
                    play(live_canvas, -ox, -oy);
                    live_canvas.restore();
                    *shows = Some(drawn);
                }
                let image = surface.image_snapshot();
                canvas.save();
                canvas.clip_region(&holes, skia_safe::ClipOp::Intersect);
                canvas.draw_image(&image, (0.0, 0.0), None);
                canvas.restore();
            }
            trace(|| format!("  live holes={} pictures={} {:.1}ms", missing.len(), pictures.len(), live_start.elapsed().as_secs_f64() * 1000.0));
        }
        let frame = self.frame;
        for key in &needed {
            if let Some(tile) = self.tiles.get_mut(key) {
                tile.used = frame;
                let at = ((key.x * TILE - ox) as f32, (key.y * TILE - oy) as f32);
                canvas.draw_image(&tile.image, at, None);
            }
        }
        if view.grid {
            self.pixel_grid(canvas, (view.x * px as f64, view.y * px as f64), px, width, height);
        }
        self.evict(pxb, coarse(px).to_bits());
    }

    /// Keeps the most recently shown tiles. Quick tiles of zooms passed
    /// through go soon, as they only stand in for a moment
    fn evict(&mut self, current: u32, coarse: u32) {
        let _span = super::span::span("evict");
        let frame = self.frame;
        let gone: Vec<TileKey> =
            self.tiles.iter().filter(|(key, tile)| !(tile.exact || key.px == current || key.px == coarse || self.pyramid.contains(&key.px) || frame - tile.used < PASSING)).map(|(key, _)| *key).collect();
        for key in gone {
            if let Some(tile) = self.tiles.remove(&key) {
                self.drop_tile(tile);
            }
        }
        // As do the levels further out
        let pyramid = std::mem::take(&mut self.pyramid);
        let own = |key: &TileKey| key.px == coarse || (key.px != current && pyramid.contains(&key.px));
        let mut kept: Vec<(u64, TileKey)> = self.tiles.iter().filter(|(key, _)| key.px != coarse && own(key)).map(|(key, tile)| (tile.used, *key)).collect();
        if kept.len() > PYRAMID_TILES {
            kept.sort_unstable_by_key(|(used, _)| std::cmp::Reverse(*used));
            for (_, key) in kept.split_off(PYRAMID_TILES) {
                if let Some(tile) = self.tiles.remove(&key) {
                    self.drop_tile(tile);
                }
            }
        }
        // The coarse level has room of its own, and more on the biggest
        // screens, or one the view needs would go to be drawn again for good
        let mut kept: Vec<(u64, TileKey)> = self.tiles.iter().filter(|(key, _)| key.px == coarse).map(|(key, tile)| (tile.used, *key)).collect();
        let most = COARSE_TILES.max(kept.iter().filter(|(used, _)| *used == frame).count());
        if kept.len() > most {
            kept.sort_unstable_by_key(|(used, _)| std::cmp::Reverse(*used));
            for (_, key) in kept.split_off(most) {
                if let Some(tile) = self.tiles.remove(&key) {
                    self.drop_tile(tile);
                }
            }
        }
        // Scratch layers and images not used for a while
        if self.cleaned.elapsed() > Duration::from_secs(2) {
            self.cleaned = Instant::now();
            self.gpu.context.perform_deferred_cleanup(Duration::from_secs(5), None);
        }
        let fine = self.tiles.keys().filter(|key| !own(key)).count();
        let shown = self.tiles.iter().filter(|(key, tile)| !own(key) && tile.used == frame).count();
        let max = FINE_TILES.max(shown + PANNED_TILES);
        if fine <= max {
            self.pyramid = pyramid;
            return;
        }
        let mut used: Vec<u64> = self.tiles.iter().filter(|(key, _)| !own(key)).map(|(_, tile)| tile.used).collect();
        used.sort_unstable();
        let cutoff = used[fine - max];
        let gone: Vec<TileKey> = self.tiles.iter().filter(|(key, tile)| !own(key) && tile.used < cutoff).map(|(key, _)| *key).collect();
        self.pyramid = pyramid;
        for key in gone {
            if let Some(tile) = self.tiles.remove(&key) {
                self.drop_tile(tile);
            }
        }
        // Pictures of zoom levels far from any tile kept go too
        let mut levels: Vec<i32> = self.tiles.keys().map(|key| picture_level(key.px())).collect();
        if let Some(whole) = &self.whole {
            levels.push(picture_level(whole.layer.px));
        }
        // Thumbs stay as they are only while the pictures they're of do
        let thumbed: crate::native_renderer::fast::HashSet<(usize, i32)> = self.thumbs.iter().map(|(&(slot, _), thumb)| (slot, thumb.picture_level)).collect();
        let exact: Vec<i32> = self.tiles.keys().map(|key| exact_level(key.px())).collect();
        self.pictures.retain(|&(slot, level, aa), _| {
            if aa && thumbed.contains(&(slot, level)) {
                return true;
            }
            if level >= EXACT_LEVEL {
                exact.contains(&level)
            } else if is_draft(level) {
                levels.iter().any(|&kept| (kept - (level - DRAFT_LEVEL)).abs() <= 1)
            } else {
                levels.iter().any(|&kept| (kept - level).abs() <= 1)
            }
        });
    }

    fn offscreen(&mut self, bounds: Rect, width: u32, height: u32) -> Option<Offscreen> {
        let _span = super::span::span("offscreen");
        if self.tree.is_none() || !self.vello_ready() {
            return None;
        }
        self.off_page = true;
        let drawn = self.vello_offscreen(bounds, width, height);
        self.off_page = false;
        drawn
    }

    fn sample(&mut self, bounds: Rect, size: u32) -> Option<Vec<u8>> {
        let under = self.tree.as_ref()?.header.as_ref()?.bg;
        let mut pixels = match self.vello_ready() {
            true => self.vello_offscreen(bounds, size, size)?.pixels,
            false => {
                let view = View { x: bounds.left as f64, y: bounds.top as f64, w: bounds.width() as f64, h: bounds.height() as f64, ..self.view.clone()? };
                self.render_view(&view, size, size)?.0
            }
        };
        for pixel in pixels.chunks_exact_mut(4) {
            let over = pixel[3] as f32 / 255.0;
            let alpha = over + under[3] * (1.0 - over);
            for c in 0..3 {
                let color = pixel[c] as f32 * over + under[c] * 255.0 * under[3] * (1.0 - over);
                pixel[c] = (color / alpha.max(1e-6)).round() as u8;
            }
            pixel[3] = (alpha * 255.0).round() as u8;
        }
        Some(pixels)
    }

    /// `bounds` as Vello draws the view, `width` by `height` from exactly
    /// its corner, as Figma renders a node there
    fn vello_offscreen(&mut self, bounds: Rect, width: u32, height: u32) -> Option<Offscreen> {
        let _span = super::span::span("vello offscreen");
        let px = width as f32 / bounds.width().max(1e-6);
        let (x, y) = (bounds.left as f64 * px as f64, bounds.top as f64 * px as f64);
        let (left, top) = (x.floor() as i32, y.floor() as i32);
        let phase = ((x - left as f64) as f32, (y - top as f64) as f32);
        self.settle_unchecked();
        let mut drawn = None;
        // Again where it ran out of room in Vello's buffers, which then
        // have more
        for _ in 0..8 {
            let (tex, ..) = self.vello_render(left, top, phase, width as i32, height as i32, px, bounds, None, true).ok()?;
            let short = self.vello.as_mut()?.check(usize::MAX).ok()?;
            if short.is_none() {
                drawn = Some(tex);
                break;
            }
            self.retire(tex);
        }
        let tex = drawn?;
        let pixels = self.read_tex(&tex);
        self.retire(tex);
        let mut pixels = pixels?;
        for pixel in pixels.chunks_exact_mut(4) {
            let alpha = pixel[3] as u32;
            if alpha > 0 && alpha < 255 {
                for c in 0..3 {
                    pixel[c] = ((pixel[c] as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        let waiting = self.waiting_areas.values().flatten().filter(|at| Rect::intersects2(at, &bounds)).count();
        Some(Offscreen { pixels, waiting })
    }

    fn render_view(&mut self, view: &View, width: u32, height: u32) -> Option<(Vec<u8>, usize)> {
        let _span = super::span::span("render view");
        let mut target = self.gpu.surface(width as i32, height as i32, 1)?;
        self.compose(&mut target, view);
        let px = (width as f64 / view.w) as f32;
        let aa = self.supersample(px) < 4;
        let area = Rect::from_xywh(view.x as f32, view.y as f32, view.w as f32, view.h as f32);
        let waiting = self
            .units
            .iter()
            .filter(|unit| Rect::intersects2(&unit.bounds, &area))
            .filter_map(|unit| self.pictures.get(&(unit.slot, self.level(unit, px, true), aa)))
            .map(|recorded| recorded.waiting)
            .sum();
        let info = ImageInfo::new((width as i32, height as i32), ColorType::RGBA8888, AlphaType::Unpremul, None);
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        if !target.canvas().read_pixels(&info, &mut pixels, (width * 4) as usize, (0, 0)) {
            return None;
        }
        Some((pixels, waiting))
    }

    /// Dev tools: for `*`, how long each unit takes to draw over a view at
    /// (`x`, `y`) at `px` pixels a unit, and for `*draft`, a draft of each;
    /// `#images`, the images kept; `#compact`, GPU memory used as tiles,
    /// pictures and images are let go
    fn profile(&mut self, what: &str, x: f32, y: f32, px: f32) -> String {
        if what == "#compact" {
            let before = self.gpu.used();
            self.clear_tiles();
            self.pictures.clear();
            self.thumbs.clear();
            self.clear_rasters();
            self.live = None;
            self.scratch.clear();
            let _ = self.gpu.context.flush_submit_and_sync_cpu();
            self.gpu.context.free_gpu_resources();
            let without_tiles = self.gpu.used();
            self.images.clear();
            self.asked.clear();
            let _ = self.gpu.context.flush_submit_and_sync_cpu();
            self.gpu.context.free_gpu_resources();
            return format!("{} MB, without tiles and pictures {} MB, without images {} MB", before / 1_000_000, without_tiles / 1_000_000, self.gpu.used() / 1_000_000);
        }
        if what == "#images" {
            let mut rows: Vec<_> = self.images.iter().map(|(key, img)| (img.bytes(), format!("{} {}x{} of {:?} {:?}", key, img.image.width(), img.image.height(), img.original, img.area))).collect();
            rows.sort_by(|a, b| b.0.cmp(&a.0));
            return rows.iter().map(|(bytes, row)| format!("{:.1}MB {row}\n", *bytes as f64 / 1e6)).collect();
        }
        if what == "*" || what == "*draft" {
            let draft = what == "*draft";
            // Every unit over a 1200 by 800 view there, played as live
            let area = Rect::from_xywh(x, y, 1200.0 / px, 800.0 / px);
            let Some(mut surface) = self.gpu.surface(1200, 800, 1) else {
                return "no surface".into();
            };
            let resources = super::committed::made();
            let programs = super::shader_cache::ASKED.load(std::sync::atomic::Ordering::Relaxed);
            let compiling = super::shader_cache::ASKED_NS.load(std::sync::atomic::Ordering::Relaxed);
            let pipelines = super::gpu_census::PIPELINES.load(std::sync::atomic::Ordering::Relaxed);
            let piping = super::gpu_census::PIPELINES_NS.load(std::sync::atomic::Ordering::Relaxed);
            let mut rows = Vec::new();
            for unit in 0..self.units.len() {
                if !Rect::intersects2(&self.units[unit].bounds, &area) {
                    continue;
                }
                let level = self.level(&self.units[unit], px, false);
                let level = if draft { DRAFT_LEVEL + level } else { level };
                let made = Instant::now();
                let Some(picture) = self.picture(unit, level, true).map(|recorded| recorded.picture.clone()) else { continue };
                let made = made.elapsed().as_secs_f64() * 1000.0;
                let mut best = f64::MAX;
                let mut first = 0.0;
                for _ in 0..3 {
                    let canvas = surface.canvas();
                    canvas.save();
                    canvas.scale((px, px));
                    canvas.translate((-x, -y));
                    let start = Instant::now();
                    canvas.draw_picture(&picture, None, None);
                    canvas.restore();
                    let _ = self.gpu.context.flush_submit_and_sync_cpu();
                    let ms = start.elapsed().as_secs_f64() * 1000.0;
                    if first == 0.0 {
                        first = ms;
                    }
                    best = best.min(ms);
                }
                let name = self.tree.as_ref().map_or_else(String::new, |tree| tree.census(self.units[unit].place.id));
                rows.push((best, name, picture.approximate_op_count(), first, made));
            }
            rows.sort_by(|a, b| b.3.total_cmp(&a.3));
            let first: f64 = rows.iter().map(|row| row.3).sum();
            let best: f64 = rows.iter().map(|row| row.0).sum();
            let made: f64 = rows.iter().map(|row| row.4).sum();
            let head = format!("first {first:.1}ms, best {best:.1}ms, recorded {made:.1}ms, {} resources made in {:.1}ms\n", super::committed::made().0 - resources.0, super::committed::made().1 - resources.1) + &format!(
                "{} programs compiled in {:.1}ms, {} pipelines made in {:.1}ms
",
                super::shader_cache::ASKED.load(std::sync::atomic::Ordering::Relaxed) - programs,
                (super::shader_cache::ASKED_NS.load(std::sync::atomic::Ordering::Relaxed) - compiling) as f64 / 1e6,
                super::gpu_census::PIPELINES.load(std::sync::atomic::Ordering::Relaxed) - pipelines,
                (super::gpu_census::PIPELINES_NS.load(std::sync::atomic::Ordering::Relaxed) - piping) as f64 / 1e6
            );
            return head + &rows.iter().map(|(ms, name, ops, first, made)| format!("{first:.2}ms first {ms:.2}ms best {made:.2}ms recorded {name} ops={ops}\n")).collect::<String>();
        }
        "* or *draft, #images or #compact".into()
    }

    /// What the window shows now, but for what Figma draws over it: the
    /// latest snapshot at the latest view
    fn shown(&mut self) -> Option<(Vec<u8>, u32, u32)> {
        let view = self.view.clone()?;
        let pixels = self.snapshot_at(&view)?;
        Some((pixels, self.gpu.size.0, self.gpu.size.1))
    }

    /// The latest snapshot composed at `view`, as the present thread does,
    /// RGBA
    fn snapshot_at(&mut self, view: &View) -> Option<Vec<u8>> {
        let snapshot = self.hub.snapshot.lock().unwrap().clone()?;
        let size = self.gpu.size;
        let (pieces, _) = cover(&snapshot.layers, snapshot.content, view, size);
        let mut images: Vec<Option<Image>> = vec![None; snapshot.layers.len()];
        let mut wrapped: HashMap<*const Tex, Image> = HashMap::default();
        for piece in &pieces {
            let tex = &snapshot.layers[piece.layer].tex;
            // Once each, though layers with nothing in them share one, as
            // Skia keeps track of a texture's state by the wrap
            images[piece.layer] = match wrapped.get(&Arc::as_ptr(tex)) {
                Some(image) => Some(Image::clone(image)),
                None => gpu::images::borrow_texture_from(&mut self.gpu.context, &tex.backend(), SurfaceOrigin::TopLeft, ColorType::RGBA8888, AlphaType::Premul, None)
                    .inspect(|image| _ = wrapped.insert(Arc::as_ptr(tex), image.clone())),
            };
        }
        let mut target = self.gpu.surface(size.0 as i32, size.1 as i32, 1)?;
        #[cfg(test)]
        visual::made_of(pieces.iter().map(|piece| {
            let layer = &snapshot.layers[piece.layer];
            let of = |tex: &Arc<Tex>| Arc::ptr_eq(tex, &layer.tex);
            let by = match self.tiles.values().find(|tile| of(&tile.tex)) {
                Some(tile) => format!("a tile, by Vello {}, exact {}", tile.vello, tile.exact),
                None if self.whole.as_ref().is_some_and(|whole| of(&whole.layer.tex)) => self.whole.as_ref().map_or(String::new(), |whole| format!("the whole view, by Vello {}, rough {}", whole.vello, whole.rough)),
                None => "something let go of since".into(),
            };
            format!("{by}, {:?} px={} phase {:?} for {} at {},{}", layer.kind, layer.px, layer.phase, view.drawn(size).0, view.x, view.y)
        }));
        self.patterns.paint(target.canvas(), &snapshot, &images, &pieces, view, size);
        let info = ImageInfo::new((size.0 as i32, size.1 as i32), ColorType::RGBA8888, AlphaType::Unpremul, None);
        let mut pixels = vec![0u8; (size.0 * size.1 * 4) as usize];
        target.canvas().read_pixels(&info, &mut pixels, (size.0 * 4) as usize, (0, 0)).then_some(pixels)
    }

    /// Each layer of the latest snapshot against the same drawn again from
    /// nothing, traced, and saved where they differ, for finding which holds
    /// something out of date
    fn check_layers(&mut self, view: &View) {
        let Some(snapshot) = self.hub.snapshot.lock().unwrap().clone() else { return };
        let dir = std::env::temp_dir().join("ligma-layers");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let background = self.background();
        // Each layer as shown, drawn again with all but tiles kept as they
        // are, and drawn again from nothing: where only the first differs,
        // its texture changed after it was drawn
        let mut had: Vec<Option<Vec<u8>>> = Vec::new();
        let mut cached: Vec<Option<Vec<u8>>> = Vec::new();
        for pass in 0..2 {
            for (index, layer) in snapshot.layers.iter().enumerate() {
                let (width, height) = (layer.tex.width, layer.tex.height);
                let info = ImageInfo::new((width, height), ColorType::RGBA8888, AlphaType::Premul, None);
                let Some(mut target) = self.gpu.surface(width, height, 1) else {
                    had.push(None);
                    cached.push(None);
                    continue;
                };
                if pass == 0 {
                    let Some(image) = gpu::images::borrow_texture_from(&mut self.gpu.context, &layer.tex.backend(), SurfaceOrigin::TopLeft, ColorType::RGBA8888, AlphaType::Premul, None) else {
                        had.push(None);
                        cached.push(None);
                        continue;
                    };
                    let mut pixels = vec![0u8; (width * height * 4) as usize];
                    let read = target.canvas().clear(background).draw_image(&image, (0, 0), None).read_pixels(&info, &mut pixels, (width * 4) as usize, (0, 0));
                    had.push(read.then_some(pixels));
                    self.clear_tiles();
                } else {
                    self.clear_tiles();
                    self.pictures.clear();
                    self.thumbs.clear();
                    self.clear_rasters();
                }
                let px = layer.px as f64;
                let at = View { x: layer.x as f64 / px, y: layer.y as f64 / px, w: width as f64 / px, h: height as f64 / px, preview: 0.0, ..view.clone() };
                target.canvas().clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
                self.compose_at(&mut target, &at);
                let mut drawn = vec![0u8; (width * height * 4) as usize];
                let read = target.canvas().read_pixels(&info, &mut drawn, (width * 4) as usize, (0, 0));
                if pass == 0 {
                    cached.push(read.then_some(drawn));
                    continue;
                }
                let (Some(had), Some(cached)) = (&had[index], &cached[index]) else { continue };
                if !read {
                    continue;
                }
                let count = |a: &[u8], b: &[u8]| a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| (0..4).any(|c| (a[c] as i32 - b[c] as i32).abs() > 24)).count();
                let (differ, cached_differ) = (count(had, &drawn), count(cached, &drawn));
                trace(|| format!("layer {index} kind={:?} px={:.3} x={} y={} {}x{} differ={differ} cached={cached_differ}", layer.kind, layer.px, layer.x, layer.y, width, height));
                if differ > 2000 || cached_differ > 2000 {
                    for (name, pixels) in [("had", had), ("cached", cached), ("fresh", &drawn)] {
                        if let Some(image) = image::RgbaImage::from_raw(width as u32, height as u32, pixels.clone()) {
                            let _ = image.save(dir.join(format!("{index}-{name}.png")));
                        }
                    }
                }
            }
        }
    }

    /// Has what the window shows drawn again from nothing, as whichever
    /// renderer's in use draws it once it rests, and `reply` sent what it
    /// showed and shows then: any difference is something out of date in what
    /// it showed. Both without what Figma draws over them
    fn live(&mut self, reply: Sender<Option<Redrawn>>) {
        let Some((view, shown)) = self.view.clone().and_then(|view| self.snapshot_at(&view).map(|shown| (view, shown))) else {
            let _ = reply.send(None);
            return;
        };
        if self.vello.is_none() {
            self.check_layers(&view);
        }
        self.forget_drawn();
        self.pictures.clear();
        self.thumbs.clear();
        self.clear_rasters();
        if let Some(tree) = &self.tree {
            tree.forget_patterns(None);
        }
        self.redrawing = Some((shown, view, self.edits, reply));
    }

    /// Sends what `live` was asked for once it's drawn, or nothing where the
    /// view moved or something was edited meanwhile
    fn redrawn(&mut self, next: Option<Duration>) {
        let drawing = next.is_some() || self.dirty || self.whole_busy() || self.unchecked.is_some() || !self.drawn_tiles.is_empty() || !self.images_later.is_empty();
        if self.redrawing.is_none() || drawing {
            return;
        }
        if let Some((shown, view, edits, reply)) = self.redrawing.take() {
            let same = self.view.as_ref() == Some(&view) && self.edits == edits;
            let fresh = same.then(|| self.shown()).flatten();
            let _ = reply.send(fresh.map(|(fresh, width, height)| (shown, fresh, width, height)));
        }
    }

    /// The nodes under `point`, the topmost at each level
    fn hit(&self, point: (f32, f32)) -> Vec<String> {
        self.tree.as_ref().map_or_else(Vec::new, |tree| tree.hit(point))
    }

    /// Draws each view `spec` gives, `;` between them, each
    /// `px,x,y,width,height[,samples[,thumbs[,alone]]]`: `px` pixels a unit
    /// centered on (`x`, `y`) in units, `width` by `height` pixels, with
    /// `samples` MSAA samples, from thumbs where there are any if `thumbs`
    /// is 1, as while the zoom changes, and the `alone` slowest units timed
    /// each on its own. As JSON, a line a view
    fn probe(&mut self, spec: &str) -> String {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let mut out = Vec::new();
        for one in spec.split(';').map(str::trim).filter(|one| !one.is_empty()) {
            let v: Vec<f64> = one.split(',').filter_map(|value| value.trim().parse().ok()).collect();
            if v.len() < 5 {
                out.push(format!("{{\"error\":\"{one}\"}}"));
                continue;
            }
            let (px, cx, cy, w, h) = (v[0] as f32, v[1] as f32, v[2] as f32, v[3] as i32, v[4] as i32);
            let samples = v.get(5).copied().unwrap_or(1.0) as usize;
            let thumbs = v.get(6).copied().unwrap_or(0.0) > 0.0;
            let alone = v.get(7).copied().unwrap_or(0.0) as usize;
            // What's left out is recorded afresh, and those pictures let go
            // after, never drawn in the window
            let mut skip = v.get(8).copied().unwrap_or(0.0) as u32;
            for (which, at) in [11, 12].into_iter().enumerate() {
                let px = v.get(at).copied().unwrap_or(0.0) as f32;
                super::tree::SMALL[which].store(px.to_bits(), std::sync::atomic::Ordering::Relaxed);
                if px > 0.0 {
                    skip |= 1 << 30;
                }
            }
            let emit = v.get(13).copied().unwrap_or(0.0) > 0.0;
            if emit {
                skip |= 1 << 30;
                super::emit::start();
            }
            if skip != 0 {
                self.pictures.clear();
            }
            super::tree::SKIP.store(skip, std::sync::atomic::Ordering::Relaxed);
            for counted in &super::tree::COUNTED {
                counted.store(0, std::sync::atomic::Ordering::Relaxed);
            }
            let area = Rect::from_xywh(cx - w as f32 / px / 2.0, cy - h as f32 / px / 2.0, w as f32 / px, h as f32 / px);
            let offset = (-(area.left * px).floor(), -(area.top * px).floor());
            let started = Instant::now();
            let before = gpu_counters();
            let _ = super::committed::take_kinds();
            let (mut pictures, mut units, mut thumbed) = (Vec::new(), Vec::new(), 0);
            for unit in 0..self.units.len() {
                let bounds = self.units[unit].bounds;
                if !Rect::intersects2(&bounds, &area) || bounds.width().max(bounds.height()) * px < 0.5 {
                    continue;
                }
                if thumbs {
                    if let Some((drawn, _)) = self.thumb(unit, px) {
                        pictures.push(drawn);
                        units.push(unit);
                        thumbed += 1;
                        continue;
                    }
                }
                let level = self.level(&self.units[unit], px, false);
                if emit {
                    let mut post = skia_safe::Matrix::translate(offset);
                    post.pre_scale((px, px), None);
                    super::emit::unit(post);
                }
                if let Some((drawn, _)) = self.drawn(unit, level, true, px, ((0.0, 0.0), 1.0)) {
                    pictures.push(drawn);
                    units.push(unit);
                }
            }
            let pictures = self.unpage(pictures);
            let recorded = started.elapsed();
            if emit {
                let _ = std::fs::write(std::env::temp_dir().join(format!("ligma-emit-{px}.bin")), super::emit::finish());
            }
            super::tree::SKIP.store(0, std::sync::atomic::Ordering::Relaxed);
            for small in &super::tree::SMALL {
                small.store(0, std::sync::atomic::Ordering::Relaxed);
            }
            let counted: Vec<u64> = super::tree::COUNTED.iter().map(|counted| counted.load(std::sync::atomic::Ordering::Relaxed)).collect();
            // The view's drawing saved, to replay elsewhere
            if v.get(9).copied().unwrap_or(0.0) > 0.0 {
                let mut recorder = PictureRecorder::new();
                play(recorder.begin_recording(Rect::from_wh(w as f32, h as f32), false), &pictures, offset, px);
                if let Some(picture) = recorder.finish_recording_as_picture(None) {
                    let _ = std::fs::write(std::env::temp_dir().join(format!("ligma-view-{px}.skp")), picture.serialize().as_bytes());
                }
            }
            let Some(mut surface) = self.gpu.own_surface(w, h, samples) else {
                out.push(format!("{{\"error\":\"no surface for {one}\"}}"));
                continue;
            };
            let at = Instant::now();
            surface.canvas().clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
            // Each unit drawn by Skia at exactly this zoom, nothing kept
            if v.get(15).copied().unwrap_or(0.0) > 0.0 {
                if let Some(tree) = &self.tree {
                    let canvas = surface.canvas();
                    let mut post = skia_safe::Matrix::translate(offset);
                    post.pre_scale((px, px), None);
                    for &unit in &units {
                        canvas.save();
                        canvas.concat(&post);
                        let mut drawer = Drawer::new(tree, &self.images, &self.kit, canvas, 1.0);
                        drawer.place(&self.units[unit].place);
                        drop(drawer);
                        canvas.restore();
                    }
                }
            } else {
                play(surface.canvas(), &pictures, offset, px);
            }
            let played = at.elapsed();
            let _ = self.gpu.context.flush_and_submit_surface(&mut surface, Some(SyncCpu::Yes));
            let flushed = at.elapsed() - played;
            let after = gpu_counters();
            // What it drew, to compare
            if v.get(10).copied().unwrap_or(0.0) > 0.0 {
                let image = surface.image_snapshot();
                if let Some(png) = image.encode(Some(&mut self.gpu.context), skia_safe::EncodedImageFormat::PNG, None) {
                    let _ = std::fs::write(std::env::temp_dir().join(format!("ligma-probe-{px}-{skip}-{samples}-{}-{}{}.png", v.get(11).copied().unwrap_or(0.0), v.get(12).copied().unwrap_or(0.0), if v.get(15).copied().unwrap_or(0.0) > 0.0 { "-exact" } else { "" })), png.as_bytes());
                }
            }
            let frames = v.get(16).copied().unwrap_or(0.0) as usize;
            let vello = match v.get(14).copied().unwrap_or(0.0) > 0.0 && self.vello_ready() {
                false => String::new(),
                // Frames zooming in a little each, each drawn while the GPU
                // draws the last, as the window draws them
                true if frames > 0 => {
                    self.settle_unchecked();
                    let at = Instant::now();
                    let (mut last, mut short, mut failed): (Option<(Arc<Tex>, usize)>, usize, Option<String>) = (None, 0, None);
                    let mut seen = String::new();
                    for frame in 0..frames {
                        let px = px * (1.0 + frame as f32 * 0.002);
                        let (left, top) = ((cx * px - w as f32 / 2.0).floor() as i32, (cy * px - h as f32 / 2.0).floor() as i32);
                        match self.vello_view_once(left, top, w, h, px, area, None) {
                            Ok((tex, _, stats, _)) => {
                                seen = stats;
                                let renders = self.vello.as_ref().map_or(0, |vello| vello.renders);
                                if let Some((tex, renders)) = last.replace((tex, renders)) {
                                    if self.vello.as_mut().map(|vello| vello.check(renders)).is_some_and(|checked| !matches!(checked, Ok(None))) {
                                        short += 1;
                                    }
                                    self.retire(tex);
                                }
                            }
                            Err(why) => {
                                failed = Some(why);
                                break;
                            }
                        }
                    }
                    if let Some((tex, renders)) = last.take() {
                        if self.vello.as_mut().map(|vello| vello.check(renders)).is_some_and(|checked| !matches!(checked, Ok(None))) {
                            short += 1;
                        }
                        self.retire(tex);
                    }
                    if let Some(vello) = self.vello.as_ref() {
                        seen += " gpu ";
                        seen += &vello.stages;
                    }
                    let _ = self.gpu.context.flush_submit_and_sync_cpu();
                    match failed {
                        Some(why) => format!("can't: {why}"),
                        None => format!("pipelined {frames} frames {:.1}ms each, {short} short, last {seen}", at.elapsed().as_secs_f64() * 1000.0 / frames as f64),
                    }
                }
                true => {
                    let at = Instant::now();
                    match self.vello_view(-offset.0 as i32, -offset.1 as i32, w, h, px, area) {
                        Ok((tex, _, stats)) => {
                            let _ = self.gpu.context.flush_submit_and_sync_cpu();
                            let took = at.elapsed();
                            if let Some(pixels) = self.read_tex(&tex) {
                                let info = ImageInfo::new((tex.width, tex.height), ColorType::RGBA8888, AlphaType::Premul, None);
                                let image = skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&pixels), (tex.width * 4) as usize);
                                if let Some(png) = image.and_then(|image| image.encode(None, skia_safe::EncodedImageFormat::PNG, None)) {
                                    let _ = std::fs::write(std::env::temp_dir().join(format!("ligma-vello-{px}.png")), png.as_bytes());
                                }
                            }
                            format!("{stats} all={:.1}ms", took.as_secs_f64() * 1000.0)
                        }
                        Err(why) => format!("can't: {why}"),
                    }
                }
            };
            let kinds = super::committed::take_kinds();
            let usage = self.gpu.context.resource_cache_usage();
            let mut slow = Vec::new();
            if alone > 0 {
                for (picture, &unit) in pictures.iter().zip(&units) {
                    surface.canvas().clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
                    let at = Instant::now();
                    let made = gpu_counters()[0];
                    play(surface.canvas(), std::slice::from_ref(picture), offset, px);
                    let _ = self.gpu.context.flush_and_submit_surface(&mut surface, Some(SyncCpu::Yes));
                    slow.push((at.elapsed(), unit, gpu_counters()[0] - made));
                }
                slow.sort_by(|a, b| b.0.cmp(&a.0));
                slow.truncate(alone);
            }
            drop(pictures);
            if skip != 0 {
                self.pictures.clear();
            }
            let slow: Vec<String> = slow
                .iter()
                .map(|(took, unit, made)| {
                    let u = &self.units[*unit];
                    let id = self.tree.as_ref().map_or_else(String::new, |tree| tree.census(u.place.id));
                    format!("{{\"ms\":{:.2},\"made\":{made},\"node\":\"{id}\",\"px\":\"{}x{}\",\"alone\":{}}}", ms(*took), (u.bounds.width() * px) as i32, (u.bounds.height() * px) as i32, u.alone)
                })
                .collect();
            out.push(format!(
                "{{\"view\":\"{one}\",\"vello\":\"{vello}\",\"counted\":\"mask layers {} mask clips {} blends {} blurs {} silhouettes {} paths {} points {}\",\"units\":{},\"thumbs\":{thumbed},\"record_ms\":{:.1},\"play_ms\":{:.1},\"gpu_ms\":{:.1},\"made\":{},\"made_ms\":{:.1},\"programs\":{},\"cache_mb\":{},\"kinds\":\"{}\",\"slowest\":[{}]}}",
                counted[0],
                counted[1],
                counted[2],
                counted[3],
                counted[4],
                counted[5],
                counted[6],
                units.len(),
                ms(recorded),
                ms(played),
                ms(flushed),
                after[0] - before[0],
                after[1] - before[1],
                after[2] - before[2],
                usage.resource_bytes >> 20,
                kinds.replace('"', "'"),
                slow.join(",")
            ));
        }
        out.join("\n")
    }
}

/// Each pixel, the average of the 4 by 4 samples drawn for it
const AVERAGE: &str = "
uniform shader image;
uniform float2 origin;
half4 main(float2 p) {
    float2 base = origin + floor(p) * 4.0 + 0.5;
    float4 sum = float4(0);
    for (int y = 0; y < 4; y++) {
        for (int x = 0; x < 4; x++) {
            sum += float4(image.eval(base + float2(float(x), float(y))));
        }
    }
    return half4(sum / 16.0);
}
";

/// Draws `source` of `image` over all of `target`, scaled down: exactly
/// averaged when it's 4 times bigger, otherwise filtered
fn shrink(target: &mut Surface, image: &Image, source: skia_safe::IRect, average: Option<&skia_safe::RuntimeEffect>) {
    let (width, height) = (target.width(), target.height());
    let canvas = target.canvas();
    canvas.clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
    let mut paint = Paint::default();
    paint.set_blend_mode(skia_safe::BlendMode::Src);
    if let (Some(average), true) = (average, source.width() == width * 4) {
        let samples = image.to_shader(None, SamplingOptions::new(FilterMode::Nearest, MipmapMode::None), None);
        let mut uniforms = Vec::with_capacity(8);
        for value in [source.left as f32, source.top as f32] {
            uniforms.extend_from_slice(&value.to_le_bytes());
        }
        if let Some(shader) = samples.and_then(|samples| average.make_shader(Data::new_copy(&uniforms), &[samples.into()], None)) {
            paint.set_shader(shader);
            canvas.draw_rect(Rect::from_iwh(width, height), &paint);
            return;
        }
    }
    let mipmap = if source.width() > width * 2 { MipmapMode::Linear } else { MipmapMode::None };
    canvas.draw_image_rect_with_sampling_options(
        image,
        Some((&Rect::from(source), skia_safe::canvas::SrcRectConstraint::Strict)),
        Rect::from_iwh(width, height),
        super::draw::sampled(image, FilterMode::Linear, mipmap),
        &paint,
    );
}

/// A parked tab's render tree, see `Painter::parked`
struct Parked {
    tab: Arc<str>,
    tree: Tree,
    whole_sum: Option<(usize, u64)>,
}

/// `forest_sum` of a whole scene with the page's color, but of one that has
/// parts drawn apart, which move
fn whole_sum(frame: &Frame) -> Option<(usize, u64)> {
    (frame.header.mode == 0 && frame.header.layers.is_empty()).then(|| {
        let (length, sum) = forest_sum(frame.forest(), frame.header.root);
        (length, frame.header.bg.iter().fold(sum ^ frame.header.checker as u64, |sum, part| sum.rotate_left(7) ^ part.to_bits() as u64))
    })
}

/// A whole scene's forest and root, summed, a word at a time, as hashing it
/// as bytes took tens of milliseconds
fn forest_sum(forest: &[u8], root: u32) -> (usize, u64) {
    let (mut a, mut b) = (0x9e37_79b9_7f4a_7c15u64 ^ root as u64, 0xc2b2_ae3d_27d4_eb4fu64);
    let mut words = forest.chunks_exact(16);
    for pair in &mut words {
        let (x, y) = (u64::from_le_bytes(pair[..8].try_into().unwrap()), u64::from_le_bytes(pair[8..].try_into().unwrap()));
        a = (a ^ x).wrapping_mul(0x9fb2_1c65_1e98_df25).rotate_left(29);
        b = (b ^ y).wrapping_mul(0xd6e8_feb8_6659_fd93).rotate_left(31);
    }
    for (index, &byte) in words.remainder().iter().enumerate() {
        a = (a ^ ((byte as u64) << (index % 8 * 8))).wrapping_mul(0x9fb2_1c65_1e98_df25);
    }
    (forest.len(), a ^ b.rotate_left(17))
}
