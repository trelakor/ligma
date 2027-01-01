//! Experimental native renderer (`nativeRenderer`, off by default, Windows
//! only): Ligma draws the canvas of Figma Design files itself, in place of
//! Figma's renderer, under the tab in Ligma's window. Figma's web app still
//! does everything else
//!
//! - `page_hook.js` takes over as a Figma tab starts: each frame Figma's
//!   main thread sends its render worker comes to Ligma instead, the scene
//!   and what goes over it. Where it can't, Figma draws as always
//! - `rt.rs` reads the scene, Figma's render tree, and `tree.rs` keeps it
//!   and draws its nodes. `overlay.rs` draws what goes over it: selection,
//!   handles, labels, rulers
//! - `render.rs` draws the view on the GPU, all of it at once with Vello
//!   (`vello.rs`), or in tiles with Skia on D3D12 where Vello can't
//! - `present.rs` shows it every frame, wherever the view is
//! - `effects.rs` runs custom effects, the file's own code, natively:
//!   `effect_host.rs` runs that code in QuickJS and its WebGPU calls
//!   (`effect_host.js`) through wgpu
//! - `adjust.rs` applies image adjustments (exposure, contrast and so on)
//! - `shader_cache.rs` and `dxc_cache.rs` keep compiled GPU programs on disk
//! - `hud.rs` is Settings' Show stats, with `gpu_memory.rs` reading Windows'
//!   GPU memory counters
//! - `run.rs` ties it together
//!
//! For development, `LIGMA_NATIVE_RENDERER=1` turns it on whatever the
//! setting, and `LIGMA_NATIVE_DEV=1` offers the dev tools in `run::action`,
//! which write what they find to Ligma's log folder. `LIGMA_IMAGE_FILES=1`
//! has Figma's pages let go of image files Ligma has too (`image_files.rs`),
//! and `LIGMA_IDLE_WORKER=1` has Figma's canvas worker set up only once it's
//! to draw (`idle_worker.js`)

use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::{Mutex, OnceLock};

use tauri::{AppHandle, Webview};

use crate::settings::Settings;

#[cfg(windows)]
mod adjust;
#[cfg(all(test, windows))]
mod broken_images;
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
mod fast;
#[cfg(windows)]
mod hud;
#[cfg(windows)]
mod gpu_census;
#[cfg(windows)]
mod hung;
#[cfg(windows)]
pub(crate) mod image_files;
#[cfg(windows)]
mod images;
#[cfg(windows)]
mod monitor;
#[cfg(windows)]
mod outline_layers;
#[cfg(windows)]
mod outlines;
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
mod sheets;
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
mod runs;
#[cfg(windows)]
mod tree;
#[cfg(windows)]
mod texels;
#[cfg(windows)]
mod told;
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

static ON: AtomicBool = AtomicBool::new(false);

/// Whether the renderer's meant to be running, as it's turned on or off
#[cfg(windows)]
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Settings' Show stats: frame times and GPU memory over the canvas, of
/// Ligma's renderer or Figma's
static SHOW_STATS: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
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

#[cfg(all(test, windows))]
pub use run::{lose_gpu, now};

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

/// Whether the dev tools are offered
pub fn dev() -> bool {
    std::env::var("LIGMA_NATIVE_DEV").is_ok_and(|value| value == "1")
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
#[cfg(windows)]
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
#[cfg(windows)]
pub const PAGE_HOOK_JS: &str = concat!(
    "(() => {\nconst findSchema = ",
    include_str!("native_renderer/rt_schema.js"),
    ";\n",
    include_str!("native_renderer/page_hook.js"),
    "\n})();\n",
);

/// And after that, how it goes about outline mode
#[cfg(windows)]
pub const OUTLINES_JS: &str = include_str!("native_renderer/outlines.js");

/// And after that, where it `lets_go_of_image_files`
#[cfg(windows)]
pub const IMAGE_FILES_JS: &str = include_str!("native_renderer/image_files.js");

#[cfg(windows)]
pub fn lets_go_of_image_files() -> bool {
    switched!("LIGMA_IMAGE_FILES")
}

/// And before it, where it `leaves_worker_idle`
#[cfg(windows)]
pub const IDLE_WORKER_JS: &str = include_str!("native_renderer/idle_worker.js");

#[cfg(windows)]
pub fn leaves_worker_idle() -> bool {
    switched!("LIGMA_IDLE_WORKER")
}

/// Counts what Figma's own renderer holds in GPU memory, for the stats
#[cfg(windows)]
pub const GPU_COUNT_JS: &str = include_str!("native_renderer/gpu_count.js");

/// Whether Figma tabs opened now are made ready for the renderer to take
/// over their canvas. Tabs opened before it was turned on are reloaded
pub fn hooks_tabs(app: &AppHandle) -> bool {
    cfg!(windows) && enabled(&crate::settings::current(app))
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

/// Opens the GPU for `init`, if it's to start the renderer, while the window
/// and its webviews are made, which it takes about as long as
pub fn open_gpu_ahead(settings: &Settings) {
    #[cfg(windows)]
    if enabled(settings) {
        run::open_gpu_ahead();
    }
    #[cfg(not(windows))]
    let _ = settings;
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
        stop();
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
fn stop() {
    run::stop();
}

#[cfg(not(windows))]
fn start(_app: &AppHandle) {
    log::info!("The native renderer is Windows only for now");
}

#[cfg(not(windows))]
fn stop() {}

/// For Show stats and the dev tools
#[cfg(windows)]
#[derive(Default)]
pub struct Stats {
    /// In the last frame: nodes drawn, and those of them only drawn close to
    /// Figma's look
    pub native: u32,
    pub approximate: u32,
    /// Last frame's encoding and rendering until the GPU finished, in ms
    pub frame_ms: f64,
    pub zoom: f64,
    pub image_bytes: usize,
    /// Tiles of the view kept on the GPU
    pub tiles: usize,
    #[cfg(test)]
    pub tile_bytes: usize,
    /// Time to draw a tile, mean over the last ones, in ms: recording its
    /// pictures, playing them back, and the GPU's work
    pub tile_record_ms: f64,
    pub tile_play_ms: f64,
    pub tile_gpu_ms: f64,
    /// The last tiles drawn with Vello, all together, and the last whole
    /// view, from starting till the GPU was done, in ms
    pub vello_tiles_ms: f64,
    pub whole_ms: f64,
    /// Longest the view went with part of it not drawn yet, in ms, since
    /// the renderer started or `holes` was reset
    pub longest_hole_ms: f64,
    pub holes_since: Option<std::time::Instant>,
    /// Dev tools: ms frames have shown holes for, all told, and the last
    /// frame shown and whether it had any
    pub hole_total_ms: f64,
    pub last_frame: Option<(std::time::Instant, bool)>,
}

#[cfg(windows)]
impl Stats {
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

#[cfg(windows)]
pub fn stats() -> &'static Mutex<Stats> {
    static STATS: OnceLock<Mutex<Stats>> = OnceLock::new();
    STATS.get_or_init(Mutex::default)
}

/// A dev tool, which Ligma's own tab bar can use in a dev build
#[tauri::command]
pub async fn native_action(app: AppHandle, webview: Webview, action: String) -> Result<String, String> {
    if !dev() || webview.label() != crate::tabs::MAIN {
        return Err("not allowed".into());
    }
    // As the settings window does
    if action == "switch" {
        let switched = move || crate::settings::update_blocking(&app, |settings| {
            settings.native_renderer = !settings.native_renderer;
            true
        });
        let settings = tauri::async_runtime::spawn_blocking(switched).await.map_err(|error| error.to_string())??;
        return Ok(settings.is_some_and(|settings| settings.native_renderer).to_string());
    }
    #[cfg(windows)]
    return run::action(&action);
    #[cfg(not(windows))]
    {
        let _ = (app, action);
        Err("Windows only".into())
    }
}
