//! Ligma gradients (Settings > Fills): multi-point gradients, as After
//! Effects' 4-Color Gradient, and grain for Figma's own gradients, in the
//! fill picker. On by default
//!
//! Multi-point is an entry in the gradient type menu, after Diamond. It
//! starts from the gradient's stops, each a point where it fell, shown in a
//! pad the layer's shape and as handles over the canvas, with a Blend
//! slider for how far each one reaches
//!
//! Grain, a switch under a gradient's stops, makes the gradient of pixels,
//! each one of the colors around it, the nearer more often, so the colors
//! thin out into each other rather than blur. Amount mixes it with the
//! smooth gradient and Size sets how big a grain is. Multi-point has it too
//!
//! Figma can't draw either, so each ends up as an image in the paint, which
//! anyone sees, with or without Ligma. What it was made from is kept on the
//! layer (shared plugin data `ligma`/`gradient`), keyed by the image's hash
//!
//! Figma's picker can't change an image, so while it's open the paint is
//! one of Figma's own gradients, and its editor, color picker and canvas
//! handles work on it as on any other. A multi-point one's colors are the
//! stops of a linear gradient. Ligma draws the real look over the layer
//! with WebGL, and the same shader makes the image once the picker closes,
//! so the two match grain for grain. Its drawing is left open wherever
//! Figma's canvas shows more than the plain gradient, so Figma's handles,
//! guides and selection stay in view. The
//! edit is kept on the layer too (`ligma`/`gradient-open`), so one cut
//! short is finished later. See gradients.js

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::AppHandle;

use crate::settings::Settings;

/// Runs in Figma tabs (gradients.js). `__LIGMA_GRADIENTS__` is `{ on, rev
/// }`: the setting when the tab was made. A page loaded later in the same
/// tab may find a newer one in `localStorage`; the higher `rev` wins
const PAGE_JS: &str = include_str!("gradients.js");

/// The setting,
static ON: AtomicBool = AtomicBool::new(true);
/// and when it last changed, for `PAGE_JS` to tell it from an older one in
/// `localStorage`. Launch counts as a change
static REV: AtomicU64 = AtomicU64::new(0);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}

fn state() -> String {
    let (on, rev) = (ON.load(Ordering::Relaxed), REV.load(Ordering::Relaxed));
    format!(r#"{{"on":{on},"rev":{rev}}}"#)
}

/// Call at launch, before any tab
pub fn init(settings: &Settings) {
    ON.store(settings.ligma_gradients, Ordering::Relaxed);
    REV.store(now(), Ordering::Relaxed);
}

/// `PAGE_JS`, for a new Figma tab
pub fn page_js() -> String {
    PAGE_JS.replace("__LIGMA_GRADIENTS__", &state())
}

/// Sends a changed setting to every loaded tab
pub fn apply_settings(app: &AppHandle, settings: &Settings) {
    if ON.swap(settings.ligma_gradients, Ordering::Relaxed) == settings.ligma_gradients {
        return;
    }
    REV.store(now(), Ordering::Relaxed);
    let script = format!("window.__ligmaGradients?.set({})", state());
    for webview in crate::tabs::scriptable_tabs(app) {
        let _ = webview.eval(&script);
    }
}
