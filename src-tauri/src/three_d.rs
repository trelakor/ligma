//! 3D models (Settings > Images > 3D models): GLB, glTF, OBJ and STL files
//! dropped on the canvas are placed as a layer with an image of the model,
//! which can be turned, scaled and lit as After Effects does its 3D layers.
//! On by default
//!
//! Figma can't draw models, so the page draws them itself with WebGL 2 and
//! puts the picture in the layer's image fill, 1 to 4 times the layer's
//! size as the panel's Resolution says (2 by default), up to the 4096
//! pixels Figma keeps. The model and the files it names (a
//! glTF's .bin and textures, an OBJ's .mtl and textures) are kept on the
//! layer, gzipped in shared plugin data `ligma`/`3d-model-<n>`, with what
//! the picture was made with in `ligma`/`3d`, so anyone with Ligma can edit
//! it again, in any copy of the file. Without Ligma it's a plain image
//!
//! Selecting a 3D layer opens a panel, as After Effects' Effect Controls
//! do, until its X or Escape closes it; Edit 3D in the image bar opens or
//! closes it too. For OBJ and STL files, which don't carry their textures,
//! its list starts with a Texture row to pick or drop an image as the
//! model's texture, kept with it. The
//! panel has a preview, dragged to orbit the model, with a handle for the
//! light, dragged around it independently of the model, and After
//! Effects' controls: X, Y and Z Rotation and Scale (with Keep in frame,
//! scaling resizes the layer rather than cropping the model),
//! the camera's Angle of View, a parallel light's intensity, color, angle
//! and elevation, an ambient light and the material's specular and
//! shininess. While a control moves, the model is drawn over its layer on
//! the canvas; once it's let go, the picture is made and swapped in as one
//! undo step. Resizing the layer makes it again at the new size

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::AppHandle;

use crate::settings::Settings;

/// Runs in Figma tabs (three_d.js). `__LIGMA_3D__` is `{ on, rev }`: the
/// setting when the tab was made. A page loaded later in the same tab may
/// find a newer one in `localStorage`; the higher `rev` wins
const PAGE_JS: &str = include_str!("three_d.js");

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
    ON.store(settings.three_d, Ordering::Relaxed);
    REV.store(now(), Ordering::Relaxed);
}

/// `PAGE_JS`, for a new Figma tab
pub fn page_js() -> String {
    PAGE_JS.replace("__LIGMA_3D__", &state())
}

/// Sends a changed setting to every loaded tab
pub fn apply_settings(app: &AppHandle, settings: &Settings) {
    if ON.swap(settings.three_d, Ordering::Relaxed) == settings.three_d {
        return;
    }
    REV.store(now(), Ordering::Relaxed);
    let script = format!("window.__ligma3d?.set({})", state());
    for webview in crate::tabs::scriptable_tabs(app) {
        let _ = webview.eval(&script);
    }
}
