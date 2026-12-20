//! Ligma adjustments (Settings > Images > Adjustments): a stack of
//! Photoshop's and Camera Raw's adjustments for image fills and strokes,
//! which Figma's picker doesn't have, in a section of its own under its
//! seven sliders, marked as Ligma's. On by default
//!
//! The section lists only what's been added, from its + menu, grouped as
//! Photoshop's Adjustments menu: Levels and Curves; Presence (Texture,
//! Clarity, Dehaze) and Sharpen; Vibrance, Hue/Saturation, Color Balance,
//! Black & White, Photo Filter, Channel Mixer, Color Lookup and Selective
//! Color; Vignette and Invert. Each can be hidden, removed or dragged to
//! another place, and one at a time shows its controls. As in Photoshop's
//! Layers, the image is made from the bottom of the list up. Each slider's
//! value is a field, typed in or dragged across as Figma's
//!
//! Figma can't run code on an image as it draws it, so the image is made
//! again with them, on the GPU, and put in the paint in place of the
//! original. The original is kept as a hidden paint right below it, so the
//! layer stays a plain image fill anyone can edit, with or without Ligma.
//! Which image each one was made from, and with what, is kept on the layer
//! (shared plugin data `ligma`/`color`), keyed by the made image's hash,
//! so the controls open where they were left and are always applied to the
//! original, never to an image already adjusted
//!
//! A change shows at once, drawn over the picker's thumbnail and, where
//! Ligma can draw the layer exactly as Figma would, over the canvas. The
//! file follows with the full size image once a control's let go. Where
//! Ligma can't draw it over the canvas, the file also gets an image 768
//! pixels across once a second while a control moves. Every image made
//! stays in the file's version history, so no more are made than that.
//! Each change let go is an undo step of its own. Pictures are made in a
//! worker, with WebGL on an OffscreenCanvas, so the page's thread stays
//! free for Figma; where it can't start, the page makes them. The worker
//! ends a while after the last picker closes, so its pictures don't stay
//! in memory. Each new image is loaded on a tiny layer before it's swapped
//! in, so the fill never shows empty. The hidden original is put below
//! once the picker closes, as adding a paint while it's open would move
//! the picker to another one, and only those Ligma put there are ever
//! taken away again. GIFs and 3D layers are left alone
//!
//! Cmd+C and Cmd+V (Ctrl+C and Ctrl+V) copy the rows picked and paste them
//! onto another image, as Ligma's own type in the clipboard. Copy and paste
//! adjustments (adjustments.rs) carry these too, through
//! `window.__ligmaColor`

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::AppHandle;

use crate::settings::Settings;

/// Runs in Figma tabs (color_adjustments.js). `__LIGMA_COLOR__` is `{ on,
/// rev }`: the setting when the tab was made. A page loaded later in the
/// same tab may find a newer one in `localStorage`; the higher `rev` wins.
/// `__LIGMA_LUTS__` names Photoshop's 3D LUTs, if it's installed
const PAGE_JS: &str = include_str!("color_adjustments.js");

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
    ON.store(settings.color_adjustments, Ordering::Relaxed);
    REV.store(now(), Ordering::Relaxed);
}

/// `PAGE_JS`, for a new Figma tab
pub fn page_js() -> String {
    let luts = serde_json::to_string(&photoshop_luts().1).unwrap_or_else(|_| "[]".into());
    PAGE_JS.replace("__LIGMA_COLOR__", &state()).replace("__LIGMA_LUTS__", &luts)
}

/// Photoshop's 3D LUTs, as Color Lookup lists them: the newest Photoshop's
/// `Presets/3DLUTs` folder and its .cube, .3dl and .look files, sorted as
/// Photoshop sorts them. Read where they are, never copied into Ligma, so
/// only someone with Photoshop has them
fn photoshop_luts() -> &'static (Option<PathBuf>, Vec<String>) {
    static LUTS: OnceLock<(Option<PathBuf>, Vec<String>)> = OnceLock::new();
    LUTS.get_or_init(|| {
        let roots: Vec<PathBuf> = if cfg!(target_os = "macos") {
            vec![PathBuf::from("/Applications")]
        } else {
            [std::env::var_os("ProgramW6432"), std::env::var_os("ProgramFiles")].into_iter().flatten().map(|root| PathBuf::from(root).join("Adobe")).collect()
        };
        let mut folders: Vec<PathBuf> = roots
            .iter()
            .filter_map(|root| std::fs::read_dir(root).ok())
            .flatten()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("Adobe Photoshop"))
            .map(|entry| entry.path().join("Presets").join("3DLUTs"))
            .filter(|folder| folder.is_dir())
            .collect();
        // By version, not as text, where "CC 2019" would come after "2026"
        folders.sort_by_key(|folder| version(folder));
        let Some(folder) = folders.pop() else {
            return (None, Vec::new());
        };
        let mut names: Vec<String> = std::fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().is_file())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| {
                let lower = name.to_lowercase();
                lower.ends_with(".cube") || lower.ends_with(".3dl") || lower.ends_with(".look")
            })
            .collect();
        names.sort_by_key(|name| name.to_lowercase());
        (Some(folder), names)
    })
}

/// A Photoshop folder's version, for the newest to win: its year, as in
/// "Adobe Photoshop 2026" or "Adobe Photoshop CC 2019", or for "CS6" and
/// older, its number, below every year
fn version(folder: &std::path::Path) -> (u32, String) {
    let name = folder.parent().and_then(|presets| presets.parent()).and_then(|app| app.file_name()).map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let year = name.split(|c: char| !c.is_ascii_digit()).filter_map(|digits| digits.parse::<u32>().ok()).filter(|n| (1990..3000).contains(n)).max();
    let cs = name.split_whitespace().find_map(|word| word.strip_prefix("CS")).and_then(|n| n.parse::<u32>().ok());
    (year.or(cs).unwrap_or(0), name)
}

/// The largest 3D LUT file read
const LUT_MAX: u64 = 8 << 20;

/// The text of Photoshop's 3D LUT named by `bytes`, for a tab that picked
/// it (see handoff.rs). Only one listed by `photoshop_luts`
pub fn photoshop_lut(bytes: &[u8]) -> Result<String, &'static str> {
    let (Some(folder), names) = photoshop_luts() else {
        return Err("missing");
    };
    let name = std::str::from_utf8(bytes).map_err(|_| "failed")?;
    if !names.iter().any(|each| each == name) {
        return Err("missing");
    }
    // Read no further than the most a table takes, plus one to tell
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(folder.join(name)).and_then(|file| file.take(LUT_MAX + 1).read_to_end(&mut bytes)).map_err(|_| "failed")?;
    if bytes.len() as u64 > LUT_MAX {
        return Err("failed");
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Sends a changed setting to every loaded tab
pub fn apply_settings(app: &AppHandle, settings: &Settings) {
    if ON.swap(settings.color_adjustments, Ordering::Relaxed) == settings.color_adjustments {
        return;
    }
    REV.store(now(), Ordering::Relaxed);
    let script = format!("window.__ligmaColor?.set({})", state());
    for webview in crate::tabs::scriptable_tabs(app) {
        let _ = webview.eval(&script);
    }
}

#[cfg(test)]
mod tests {
    use super::version;
    use std::path::PathBuf;

    fn newest(names: &[&str]) -> String {
        let mut folders: Vec<PathBuf> = names.iter().map(|name| PathBuf::from("/Applications").join(name).join("Presets").join("3DLUTs")).collect();
        folders.sort_by_key(|folder| version(folder));
        version(folders.last().unwrap()).1
    }

    #[test]
    fn newest_photoshop_wins() {
        assert_eq!(newest(&["Adobe Photoshop 2026", "Adobe Photoshop CC 2019"]), "Adobe Photoshop 2026");
        assert_eq!(newest(&["Adobe Photoshop CC 2019", "Adobe Photoshop CS6"]), "Adobe Photoshop CC 2019");
        assert_eq!(newest(&["Adobe Photoshop 2025", "Adobe Photoshop 2024"]), "Adobe Photoshop 2025");
    }
}
