//! Experimental native renderer (`nativeRenderer`, off by default, Windows
//! only for now): Ligma draws the open file's current page itself, with
//! Skia on D3D12, in a window of its own that follows Figma's viewport. Figma's web app still does everything else. It's a spike to
//! find out whether drawing the canvas natively uses less GPU memory and
//! draws faster than Figma's own renderer, and how close it gets
//!
//! - `page.js` reads the page's scene through the plugin API Figma's editor
//!   offers on the page, `window.figma`, streaming it in nearest the view
//!   first, and its changes, in bulk strings read back in slices, as `eval`
//!   can't wait or carry much at once
//! - `scene.rs` mirrors it: transforms, outlines (`fillGeometry`,
//!   `strokeGeometry`, glyph outlines for text), paints, effects, masks
//! - `draw.rs` draws it with Skia, effects included. What it only gets
//!   close to is counted as approximate
//! - `effects.rs` runs custom effects, the file's own code, natively:
//!   `effect_host.rs` runs that code in QuickJS and its WebGPU calls
//!   (`effect_host.js`) through wgpu
//! - `adjust.rs` applies image adjustments (exposure, contrast and so on)
//! - `render.rs` draws the view in tiles kept on the GPU, 16 samples a pixel
//! - `present.rs` shows them in the window every frame, wherever the view is
//! - `shader_cache.rs` keeps the GPU programs Skia and wgpu compile on disk
//! - `gpu_memory.rs` reads Windows' GPU memory counters for the overlay
//! - `run.rs` ties it together, and holds the parity harness and benchmark
//!
//! The overlay (`dist/native.html`) shows frame time, GPU memory and what's
//! drawn natively. With `LIGMA_NATIVE_DEV=1` it also runs the parity harness
//! and benchmark, and `LIGMA_NATIVE_AUTORUN=1` runs both once the page has
//! loaded and writes the results to Ligma's log folder.
//! `LIGMA_NATIVE_RENDERER=1` turns it on whatever the setting

#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use tauri::{AppHandle, Webview};

use crate::settings::Settings;

#[cfg(windows)]
mod adjust;
#[cfg(windows)]
mod clocks;
#[cfg(windows)]
mod committed;
#[cfg(windows)]
mod draw;
#[cfg(windows)]
mod dxc_cache;
#[cfg(windows)]
mod effect_host;
#[cfg(windows)]
mod effects;
#[cfg(windows)]
mod emit;
#[cfg(windows)]
mod gpu_memory;
#[cfg(windows)]
mod hud;
#[cfg(windows)]
mod gpu_census;
#[cfg(windows)]
mod hung;
#[cfg(windows)]
mod images;
#[cfg(windows)]
mod monitor;
#[cfg(windows)]
mod overlay;
#[cfg(windows)]
mod overlay_icons;
#[cfg(windows)]
mod packed;
#[cfg(windows)]
mod pool;
#[cfg(windows)]
mod present;
#[cfg(windows)]
mod profile;
#[cfg(windows)]
mod rest;
#[cfg(windows)]
mod shader_cache;
#[cfg(windows)]
mod shrink;
#[cfg(windows)]
mod span;
#[cfg(windows)]
mod spares;
#[cfg(windows)]
mod spatial;
#[cfg(windows)]
mod render;
#[cfg(windows)]
mod replay;
#[cfg(windows)]
mod rt;
#[cfg(windows)]
mod run;
#[cfg(windows)]
mod scene;
#[cfg(windows)]
mod tree;
#[cfg(windows)]
mod texels;
#[cfg(windows)]
mod uploads;
#[cfg(windows)]
mod validation;
#[cfg(windows)]
mod vello;
#[cfg(windows)]
mod vello_blur;
#[cfg(windows)]
mod vello_glass;

/// The native renderer's window, and the overlay webview in it
pub const WINDOW: &str = "native-renderer";
pub const OVERLAY: &str = "native-overlay";

static ON: AtomicBool = AtomicBool::new(false);

/// Whether the renderer's meant to be running, as it's turned on or off
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Settings' Show stats: frame times and GPU memory over the canvas, of
/// Ligma's renderer or Figma's
static SHOW_STATS: AtomicBool = AtomicBool::new(false);

pub fn show_stats() -> bool {
    SHOW_STATS.load(Ordering::Relaxed)
}

fn show_stats_if(app: &AppHandle, settings: &Settings) {
    SHOW_STATS.store(cfg!(windows) && settings.experimental && settings.renderer_stats, Ordering::Relaxed);
    #[cfg(windows)]
    hud::follow(app);
    #[cfg(not(windows))]
    let _ = app;
}

/// Call once another tab's shown, for the canvas drawn under the window's
/// tabs to show only under the tab it's drawn for
pub fn tab_shown() {
    #[cfg(windows)]
    run::tab_shown();
}

/// Call once a tab's closed for good, not asleep, hidden or loading again,
/// for nothing to be kept of what was drawn of it
pub fn tab_closed(label: &str) {
    #[cfg(windows)]
    run::tab_closed(label);
    #[cfg(not(windows))]
    let _ = label;
}

/// Call once tabs' webviews were moved in their windows, for the canvas drawn
/// under them to go with them
pub fn tabs_placed() {
    #[cfg(windows)]
    run::tabs_placed();
}

#[cfg(windows)]
pub use {present::Canvas, run::canvas_shown};

/// Call as a tab's page loads and once it has, for the renderer to find it
pub fn page_loads() {
    #[cfg(windows)]
    run::page_loads();
}

/// A tab's webview was made, maybe again under the same label, with Ligma's
/// hook in its pages or not
#[cfg(windows)]
pub fn webview_made(label: &str, hooked: bool) {
    run::webview_made(label, hooked);
}

fn enabled(settings: &Settings) -> bool {
    (settings.experimental && settings.native_renderer) || std::env::var("LIGMA_NATIVE_RENDERER").is_ok_and(|value| value == "1")
}

/// Whether the parity harness and benchmark are offered
pub fn dev() -> bool {
    std::env::var("LIGMA_NATIVE_DEV").is_ok_and(|value| value == "1") || autorun()
}

/// Whether dev switch `$name` is set, looked up once, as some ask each frame
#[cfg(windows)]
macro_rules! switched {
    ($name:literal) => {{
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var_os($name).is_some())
    }};
}
#[cfg(windows)]
use switched;

/// How many threads run at once, asked once, as Windows clears and fills in
/// tens of KB about each core
#[cfg(windows)]
fn cores() -> usize {
    static CORES: OnceLock<usize> = OnceLock::new();
    *CORES.get_or_init(|| std::thread::available_parallelism().map_or(4, |cores| cores.get()))
}

/// In a dev build, logs `what` with the milliseconds since the renderer
/// started, a timeline of loading
pub fn mark(what: impl FnOnce() -> String) {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    let start = *START.get_or_init(std::time::Instant::now);
    if dev() {
        let what = what();
        #[cfg(windows)]
        render::trace(|| format!("mark: {what}"));
        log::info!("native renderer @{}: {}", start.elapsed().as_millis(), what);
    }
}

/// What a Figma tab runs as it starts while the renderer is on, so Ligma can
/// take over Figma's canvas renderer in it (see page_hook.js), with
/// `findSchema` (rt_schema.js) in its scope
pub const PAGE_HOOK_JS: &str = concat!(
    "(() => {\nconst findSchema = ",
    include_str!("native_renderer/rt_schema.js"),
    ";\n",
    include_str!("native_renderer/page_hook.js"),
    "\n})();\n",
    include_str!("native_renderer/rows.js"),
);

/// Counts what Figma's own renderer holds in GPU memory, for the stats
pub const GPU_COUNT_JS: &str = include_str!("native_renderer/gpu_count.js");

/// Whether Figma tabs opened now are made ready for the renderer to take
/// over their canvas. Tabs opened before it was turned on are reloaded
pub fn hooks_tabs(app: &AppHandle) -> bool {
    cfg!(windows) && enabled(&crate::settings::current(app))
}

pub fn autorun() -> bool {
    std::env::var("LIGMA_NATIVE_AUTORUN").is_ok_and(|value| value == "1")
}

/// Call once the main window is up
pub fn init(app: &AppHandle, settings: &Settings) {
    show_stats_if(app, settings);
    #[cfg(windows)]
    present::hold_for_page(settings.overlay_sync);
    if enabled(settings) {
        ON.store(true, Ordering::Relaxed);
        start(app);
    }
}

/// Call as Ligma quits
#[cfg(windows)]
pub fn quit() {
    run::remove_originals();
}

pub fn apply_settings(app: &AppHandle, settings: &Settings) {
    show_stats_if(app, settings);
    #[cfg(windows)]
    present::hold_for_page(settings.overlay_sync);
    let on = enabled(settings);
    if ON.swap(on, Ordering::Relaxed) == on {
        return;
    }
    if on {
        start(app);
    } else {
        stop(app);
    }
    #[cfg(windows)]
    run::reload_tabs(app, on);
}

#[cfg(windows)]
fn start(app: &AppHandle) {
    mark(|| format!("starting, {} ms after 1970", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis()));
    run::start(app);
}

#[cfg(windows)]
fn stop(app: &AppHandle) {
    run::stop(app);
}

#[cfg(not(windows))]
fn start(_app: &AppHandle) {
    log::info!("The native renderer is Windows only for now");
}

#[cfg(not(windows))]
fn stop(_app: &AppHandle) {}

/// For the overlay
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub status: String,
    pub adapter: String,
    pub dev: bool,
    pub page: String,
    /// Nodes in the mirrored scene
    pub nodes: usize,
    /// In the last frame: nodes drawn, those of them only drawn close to
    /// Figma's look, and those left out as too small to see
    pub native: u32,
    pub approximate: u32,
    pub skipped: u32,
    /// Why the first approximate node in view is
    pub approximate_reason: Option<String>,
    /// Last frame's encoding, and its encoding and rendering until the GPU
    /// finished, in ms
    pub encode_ms: f64,
    pub frame_ms: f64,
    /// Over the last 120 frames
    pub frame_p50: f64,
    pub frame_p95: f64,
    pub frames: u64,
    /// Parts of the view still being encoded
    pub pending: bool,
    pub zoom: f64,
    pub images: usize,
    pub image_bytes: usize,
    /// Tiles of the view kept on the GPU, and Skia's own GPU cache
    pub tiles: usize,
    pub tile_bytes: usize,
    pub cache_bytes: usize,
    /// Time to draw a tile, mean over the last ones, in ms: recording its
    /// pictures, playing them back, and the GPU's work
    pub tile_record_ms: f64,
    pub tile_play_ms: f64,
    pub tile_gpu_ms: f64,
    pub tiles_drawn: u64,
    /// The last tiles drawn with Vello, all together, and the last whole
    /// view, from starting till the GPU was done, in ms
    pub vello_tiles_ms: f64,
    pub whole_ms: f64,
    /// GPU memory on the card of Ligma's own process (the native renderer)
    /// and of WebView2's (Figma), in bytes
    pub vram_ligma: u64,
    pub vram_webview: u64,
    /// The renderer's own use of the GPU's memory, as D3D12 counts it
    pub vram_device: u64,
    /// Reading the page: until its first part was in, in the page, moving
    /// it over, and parsing it
    pub first_batch_ms: f64,
    pub snapshot_ms: f64,
    pub transfer_ms: f64,
    pub parse_ms: f64,
    pub snapshot_bytes: usize,
    /// Longest the view went with part of it not drawn yet, in ms, since
    /// the renderer started or `holes` was reset
    pub longest_hole_ms: f64,
    #[serde(skip)]
    pub holes_since: Option<std::time::Instant>,
    /// Dev tools: ms frames have shown holes for, all told, and the last
    /// frame shown and whether it had any
    #[serde(skip)]
    pub hole_total_ms: f64,
    #[serde(skip)]
    pub last_frame: Option<(std::time::Instant, bool)>,
    /// Where the last parity or benchmark report went
    pub report: Option<String>,
    #[serde(skip)]
    pub recent: std::collections::VecDeque<f64>,
    /// Frame times kept while a benchmark runs
    #[serde(skip)]
    pub log: Option<Vec<f64>>,
}

impl Stats {
    #[allow(clippy::too_many_arguments)]
    pub fn record_frame(&mut self, encode_ms: f64, frame_ms: f64, native: u32, approximate: u32, skipped: u32, zoom: f64, pending: bool) {
        self.encode_ms = encode_ms;
        self.frame_ms = frame_ms;
        self.native = native;
        self.approximate = approximate;
        self.skipped = skipped;
        self.zoom = zoom;
        self.pending = pending;
        self.frames += 1;
        self.recent.push_back(frame_ms);
        if self.recent.len() > 120 {
            self.recent.pop_front();
        }
        if let Some(log) = &mut self.log {
            log.push(frame_ms);
        }
    }

    /// With how long the last frames took, which is only worked out when
    /// it's asked for
    fn timed(mut self) -> Self {
        let mut sorted: Vec<f64> = self.recent.iter().copied().collect();
        sorted.sort_by(f64::total_cmp);
        self.frame_p50 = percentile(&sorted, 0.5);
        self.frame_p95 = percentile(&sorted, 0.95);
        self
    }

    /// Whether the frame just shown has parts of the view not drawn yet
    pub fn holes(&mut self, holes: bool) {
        let now = std::time::Instant::now();
        if let Some((at, true)) = self.last_frame {
            self.hole_total_ms += (now - at).as_secs_f64() * 1000.0;
        }
        self.last_frame = Some((now, holes));
        match (holes, self.holes_since) {
            (true, None) => self.holes_since = Some(std::time::Instant::now()),
            (_, Some(since)) => {
                self.longest_hole_ms = self.longest_hole_ms.max(since.elapsed().as_secs_f64() * 1000.0);
                if !holes {
                    self.holes_since = None;
                }
            }
            (false, None) => {}
        }
    }
}

/// `p` (0 to 1) of `sorted`
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

pub fn stats() -> &'static Mutex<Stats> {
    static STATS: OnceLock<Mutex<Stats>> = OnceLock::new();
    STATS.get_or_init(|| Mutex::new(Stats { dev: dev(), ..Default::default() }))
}

fn from_overlay(webview: &Webview) -> bool {
    webview.label() == OVERLAY
}

#[tauri::command]
pub async fn get_native_stats(webview: Webview) -> Option<Stats> {
    from_overlay(&webview).then(|| stats().lock().unwrap().clone().timed())
}

/// An overlay button: "tint" or "untint" the nodes only drawn close to
/// Figma's look, read the page again ("resync"), or with `LIGMA_NATIVE_DEV`,
/// run the "parity" harness or the "bench"mark, or "compare:<id>" one node
#[tauri::command]
pub async fn native_action(app: AppHandle, webview: Webview, action: String) -> Result<String, String> {
    // Ligma's own tab bar too in a dev build, for its dev tools
    if !from_overlay(&webview) && !(dev() && webview.label() == crate::tabs::MAIN) {
        return Err("not allowed".into());
    }
    // Dev tools: as the settings window does
    if dev() && action == "switch" {
        let switched = move || crate::settings::update_blocking(&app, |settings| {
            settings.native_renderer = !settings.native_renderer;
            true
        });
        let settings = tauri::async_runtime::spawn_blocking(switched).await.map_err(|error| error.to_string())??;
        return Ok(settings.is_some_and(|settings| settings.native_renderer).to_string());
    }
    #[cfg(windows)]
    return run::action(&app, &action);
    #[cfg(not(windows))]
    {
        let _ = (app, action);
        Err("Windows only".into())
    }
}
