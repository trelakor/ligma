//! Tab previews, like the Figma app's: resting the pointer on a tab shows
//! its last image and its name in a card under it (`tabPreviews`). The card
//! is a small frameless window (`dist/preview.html`), made on first use and
//! hidden in between. It never takes focus and lets the mouse through to
//! the page below
//!
//! The tab bar asks for a card with `show_tab_preview` and drops it with
//! `hide_tab_preview`. Like the tab menu, the page then fetches what to
//! draw (`get_tab_preview`) and reports its size (`tab_preview_ready`);
//! only then is the window placed under the tab and shown. Images come
//! from `tabs::capture`, taken while a tab was last on screen

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, Webview, WebviewUrl, WebviewWindowBuilder, Window};

pub const WINDOW: &str = "tab-preview";
const TITLE: &str = "Tab Preview";

/// Space between the tab bar and the card, in CSS pixels
const GAP: f64 = 4.0;

/// The card being opened or shown
struct Open {
    tab: u32,
    /// Tells a page's answer for this card from one for an earlier card
    seq: u64,
    /// The tab's left edge in the tab bar, in CSS pixels
    left: f64,
    /// The tab's window
    owner: Window,
}

static OPEN: Mutex<Option<Open>> = Mutex::new(None);
static SEQ: AtomicU64 = AtomicU64::new(0);
/// Held while the window is looked up and made. Tauri only registers a
/// window once it's built, so two tabs pointed at quickly could each build
/// one, and the one it doesn't keep is never hidden again
static MAKING: Mutex<()> = Mutex::new(());

/// Opens the card of tab `tab`, whose left edge is `left` CSS pixels into
/// the tab bar
fn show(app: &AppHandle, tab: u32, left: f64) -> tauri::Result<()> {
    // Not over a tab's menu or emoji picker
    if !crate::tabs::can_preview(app, tab) || crate::tab_menu::is_open() || crate::emoji_picker::is_open() {
        hide(app);
        return Ok(());
    }
    let Some(owner) = crate::tabs::window_of(app, tab) else {
        return Ok(());
    };
    let seq = SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    *OPEN.lock().unwrap() = Some(Open { tab, seq, left, owner: owner.clone() });
    let _making = MAKING.lock().unwrap();
    if let Some(window) = app.get_webview_window(WINDOW) {
        window.set_zoom(crate::tabs::scale(app))?;
        return window.eval("window.refresh?.()");
    }
    // The page fetches the card once it has loaded
    let main = owner;
    #[allow(unused_mut)]
    let mut builder = WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("preview.html".into()))
        .title(TITLE)
        .inner_size(264.0, 220.0)
        .visible(false)
        .focused(false)
        .focusable(false)
        .decorations(false)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .skip_taskbar(true);
    // Windows gives a window the mouse goes through neither rounded corners
    // nor a shadow, so there it's see-through and the page draws both
    // (`drawn` in preview.html). It's also kept above the tab's window, and
    // closed with it
    #[cfg(windows)]
    {
        builder = builder.transparent(true).shadow(false).owner_raw(main.hwnd()?);
    }
    #[cfg(not(windows))]
    {
        let color = crate::tabs::theme(app).and_then(|theme| crate::settings::theme_color(&theme, "bg"));
        if let Some(color) = color {
            builder = builder.background_color(color);
        }
    }
    // Not a child window on macOS until shown (`tab_menu::set_owner`):
    // AppKit puts a child on screen as soon as it's attached, so the card
    // would show empty, mid-screen
    #[cfg(target_os = "macos")]
    {
        builder = builder.shadow(true);
    }
    #[cfg(not(windows))]
    let _ = main;
    let window = builder.build()?;
    // Clicks and hovers go to whatever is under the card
    window.set_ignore_cursor_events(true)?;
    #[cfg(windows)]
    crate::frame::refresh(&window);
    #[cfg(target_os = "macos")]
    {
        let ns_window = window.clone();
        window.run_on_main_thread(move || {
            if let Ok(ns_window) = ns_window.ns_window() {
                unsafe { crate::tab_menu::round_corners(ns_window.cast()) };
            }
        })?;
    }
    Ok(())
}

/// Hides the card. Whether or not one is open: a card shown just as it
/// was dropped would otherwise stay on screen
pub fn hide(app: &AppHandle) {
    OPEN.lock().unwrap().take();
    if let Some(window) = app.get_webview_window(WINDOW) {
        crate::tab_menu::release(&window);
        #[cfg(windows)]
        crate::frame::show_inactive(&window, false);
        #[cfg(not(windows))]
        let _ = window.hide();
    }
    // And any card window Tauri lost track of
    #[cfg(windows)]
    crate::frame::hide_titled(TITLE);
}

/// Closes the card's window, for when the main window goes
pub fn close(app: &AppHandle) {
    OPEN.lock().unwrap().take();
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.destroy();
    }
}

fn from_preview(webview: &Webview) -> bool {
    webview.label() == WINDOW
}

/// The tab bar's pointer rests on tab `id`, `left` CSS pixels into the bar
#[tauri::command]
pub async fn show_tab_preview(app: AppHandle, webview: Webview, id: u32, left: f64) {
    if crate::tabs::from_tab_bar(&webview) {
        let _ = show(&app, id, left);
    }
}

#[tauri::command]
pub async fn hide_tab_preview(app: AppHandle, webview: Webview) {
    if crate::tabs::from_tab_bar(&webview) {
        hide(&app);
    }
}

/// The pointer came into the tab bar, likely on its way to another tab:
/// keep an image of the tab it would leave
#[tauri::command]
pub async fn capture_active_tab(app: AppHandle, webview: Webview) {
    if crate::tabs::from_tab_bar(&webview) {
        crate::tabs::capture_active(&app);
    }
}

#[derive(Serialize)]
pub struct Card {
    seq: u64,
    #[serde(flatten)]
    tab: crate::tabs::Preview,
    theme: Option<serde_json::Value>,
}

/// The card's image in CSS pixels, as preview.html lays it out
const IMAGE: (f64, f64) = (248.0, 139.5);

/// What a card shows of a tab's image: the part `draw` in preview.html
/// would take of it whole, at twice the pixels that fills on the screen, so
/// it looks the same
pub struct Cut {
    /// The image's open canvas (see `CROP_JS` in tabs.rs)
    pub crop: Option<[f64; 4]>,
    /// Pixels to a CSS pixel of the card's
    pub px: f64,
}

impl Cut {
    /// The part of an image `size` pixels large, whose rows of RGB `row`
    /// writes, as a JPEG `data:` URL
    pub fn of(&self, size: (u32, u32), mut row: impl FnMut(u32, &mut [u8])) -> Option<String> {
        // The image's outermost rows, as in preview.html
        const EDGE: f64 = 2.0;
        let (width, height) = (f64::from(size.0), f64::from(size.1));
        let [x, y, w, h] = self.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let (mut x, mut y) = (x * width + EDGE, y * height + EDGE);
        let (mut w, mut h) = (w * width - 2.0 * EDGE, h * height - 2.0 * EDGE);
        let fit = IMAGE.0 / IMAGE.1;
        if w / h > fit {
            x += (w - h * fit) / 2.0;
            w = h * fit;
        } else {
            y += (h - w / fit) / 2.0;
            h = w / fit;
        }
        if !(w >= 1.0 && h >= 1.0 && x >= 0.0 && y >= 0.0 && x + w <= width && y + h <= height) {
            return None;
        }
        let across = (IMAGE.0 * self.px * 2.0).min(w).round() as usize;
        let down = (IMAGE.1 * self.px * 2.0).min(h).round() as usize;
        let (columns, rows) = (shares(x, w, across), shares(y, h, down));
        let mut from = vec![0; size.0 as usize * 3];
        let mut sums = vec![0f32; across * 3];
        let mut small = Vec::with_capacity(across * down * 3);
        // The last row read, which two rows made can share
        let mut narrow = (usize::MAX, vec![0f32; across * 3]);
        for (first, parts) in rows {
            sums.fill(0.0);
            for (y, part) in (first..).zip(parts) {
                if narrow.0 != y {
                    row(y as u32, &mut from);
                    for ((first, parts), to) in columns.iter().zip(narrow.1.chunks_exact_mut(3)) {
                        let mut sum = [0f32; 3];
                        for (pixel, part) in from[first * 3..].chunks_exact(3).zip(parts) {
                            for nth in 0..3 {
                                sum[nth] += f32::from(pixel[nth]) * part;
                            }
                        }
                        to.copy_from_slice(&sum);
                    }
                    narrow.0 = y;
                }
                sums.iter_mut().zip(&narrow.1).for_each(|(sum, value)| *sum += value * part);
            }
            small.extend(sums.iter().map(|sum| sum.round() as u8));
        }
        let mut jpeg = Vec::new();
        let encoder = &mut image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90);
        encoder.encode(&small, across as u32, down as u32, image::ExtendedColorType::Rgb8).ok()?;
        Some(data_url(&jpeg))
    }

    /// The part of the image at `url`, a JPEG `data:` URL, as another
    pub fn of_url(&self, url: &str) -> Option<String> {
        use base64::Engine;
        let jpeg = base64::engine::general_purpose::STANDARD.decode(url.strip_prefix(DATA_URL)?).ok()?;
        let whole = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).ok()?.into_rgb8();
        let wide = whole.width() as usize * 3;
        self.of(whole.dimensions(), |y, to| to.copy_from_slice(&whole.as_raw()[y as usize * wide..][..wide]))
    }
}

const DATA_URL: &str = "data:image/jpeg;base64,";

pub fn data_url(jpeg: &[u8]) -> String {
    use base64::Engine;
    format!("{DATA_URL}{}", base64::engine::general_purpose::STANDARD.encode(jpeg))
}

/// For each of `count` pixels made of `length` ones from `start`, the first
/// it's made of and how much each from there counts
fn shares(start: f64, length: f64, count: usize) -> Vec<(usize, Vec<f32>)> {
    let step = length / count as f64;
    let share = |nth: usize| {
        let (from, to) = (start + nth as f64 * step, start + (nth + 1) as f64 * step);
        let first = from.floor() as usize;
        let part = |pixel: usize| ((to.min((pixel + 1) as f64) - from.max(pixel as f64)) / step) as f32;
        (first, (first..((to - 1e-6).ceil() as usize).max(first + 1)).map(part).collect())
    };
    (0..count).map(share).collect()
}

/// The card to draw, if one is being opened
#[tauri::command]
pub async fn get_tab_preview(app: AppHandle, webview: Webview) -> Option<Card> {
    if !from_preview(&webview) {
        return None;
    }
    let (tab, seq) = OPEN.lock().unwrap().as_ref().map(|open| (open.tab, open.seq))?;
    let Some(preview) = crate::tabs::preview(&app, tab) else {
        hide(&app);
        return None;
    };
    // A zoom set before the page loaded doesn't last
    let _ = webview.set_zoom(crate::tabs::scale(&app));
    Some(Card { seq, tab: preview, theme: crate::tabs::theme(&app) })
}

/// The page has drawn card `seq` at `width` by `height` CSS pixels, `inset`
/// pixels into the page on every side (room for the shadow it draws on
/// Windows): place the card under its tab, inside the tab's window, and
/// show it
#[tauri::command]
pub async fn tab_preview_ready(app: AppHandle, webview: Webview, seq: u64, width: f64, height: f64, inset: f64) {
    if !from_preview(&webview) {
        return;
    }
    let open = OPEN.lock().unwrap().as_ref().filter(|open| open.seq == seq).map(|open| (open.left, open.owner.clone()));
    let Some((left, main)) = open else {
        return;
    };
    let Some(window) = app.get_webview_window(WINDOW) else {
        return;
    };
    let (Ok(origin), Ok(size), Ok(scale)) = (main.inner_position(), main.inner_size(), main.scale_factor()) else {
        return;
    };
    // CSS pixels at the interface scale, to screen pixels
    let px = scale * crate::tabs::scale(&app);
    let (w, h) = ((width * px).round(), (height * px).round());
    let margin = (GAP * px).round();
    let right = origin.x as f64 + size.width as f64 - margin - w;
    let x = (origin.x as f64 + left * px).min(right).max(origin.x as f64 + margin);
    let y = origin.y as f64 + ((crate::tabs::TAB_BAR_HEIGHT + GAP) * px).round();
    let inset = (inset * px).round();
    let _ = window.set_size(PhysicalSize::new((w + 2.0 * inset) as u32, (h + 2.0 * inset) as u32));
    let _ = window.set_position(PhysicalPosition::new((x.round() - inset) as i32, (y - inset) as i32));
    crate::tab_menu::set_owner(&window, &main);
    #[cfg(windows)]
    crate::frame::show_inactive(&window, true);
    #[cfg(not(windows))]
    let _ = window.show();
    // Dropped while it was being shown
    if !is_open(seq) {
        hide(&app);
        return;
    }
    std::thread::spawn(move || watch(&app, seq, &main));
}

fn is_open(seq: u64) -> bool {
    OPEN.lock().unwrap().as_ref().is_some_and(|open| open.seq == seq)
}

/// Hides card `seq` once the pointer is off the tab bar of `main`. The tab
/// bar drops it as the pointer leaves, but misses that when the pointer
/// goes too fast, or the window moves or minimizes under it
fn watch(app: &AppHandle, seq: u64, main: &Window) {
    loop {
        std::thread::sleep(std::time::Duration::from_millis(150));
        if !is_open(seq) {
            return;
        }
        if !over_tab_bar(app, main) {
            hide(app);
            return;
        }
    }
}

fn over_tab_bar(app: &AppHandle, main: &Window) -> bool {
    if main.is_minimized().unwrap_or(true) || !main.is_visible().unwrap_or(false) {
        return false;
    }
    let (Ok(at), Ok(origin), Ok(size), Ok(scale)) =
        (app.cursor_position(), main.inner_position(), main.inner_size(), main.scale_factor())
    else {
        return false;
    };
    let px = scale * crate::tabs::scale(app);
    let (x, y) = (at.x - origin.x as f64, at.y - origin.y as f64);
    x >= 0.0 && x < size.width as f64 && y >= 0.0 && y < crate::tabs::TAB_BAR_HEIGHT * px
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red across, green down
    fn ramp(width: u32) -> impl FnMut(u32, &mut [u8]) {
        move |y, to| {
            for (x, to) in (0..width).zip(to.chunks_exact_mut(3)) {
                to.copy_from_slice(&[(x * 255 / width) as u8, (y * 255 / 900) as u8, 40]);
            }
        }
    }

    fn decoded(url: &str) -> image::RgbImage {
        use base64::Engine;
        let jpeg = base64::engine::general_purpose::STANDARD.decode(url.strip_prefix(DATA_URL).unwrap()).unwrap();
        image::load_from_memory(&jpeg).unwrap().into_rgb8()
    }

    #[test]
    fn a_cut_is_what_the_card_shows() {
        // As wide as the canvas allows, from its middle down
        let crop = Some([0.25, 0.0, 0.5, 1.0]);
        let made = decoded(&Cut { crop, px: 1.0 }.of((1600, 900), ramp(1600)).unwrap());
        assert_eq!(made.dimensions(), (496, 279));
        let near = |x: u32, y: u32, is: [i32; 3]| {
            let pixel = made.get_pixel(x, y).0;
            assert!(pixel.iter().zip(is).all(|(&a, b)| (i32::from(a) - b).abs() <= 3), "{pixel:?} at {x}, {y}, not {is:?}");
        };
        // 796 pixels of the canvas's 800, and the 448 rows that go with them
        near(0, 0, [64, 64, 40]);
        near(495, 278, [191, 190, 40]);
        near(248, 139, [127, 127, 40]);
    }

    #[test]
    fn a_small_image_is_not_made_larger() {
        let made = decoded(&Cut { crop: None, px: 3.0 }.of((400, 300), ramp(400)).unwrap());
        assert_eq!(made.dimensions(), (396, 223));
        assert!(Cut { crop: Some([0.0; 4]), px: 1.0 }.of((400, 300), ramp(400)).is_none());
    }

    #[test]
    fn shares_make_a_whole() {
        for (start, length, count) in [(2.5, 700.3, 496), (0.0, 10.0, 10), (3.0, 7.0, 3)] {
            for (nth, (first, parts)) in shares(start, length, count).into_iter().enumerate() {
                assert!((parts.iter().sum::<f32>() - 1.0).abs() < 1e-3 && parts.iter().all(|&part| part >= 0.0), "{nth}: {parts:?}");
                assert_eq!(first, (start + nth as f64 * length / count as f64).floor() as usize);
            }
        }
    }
}
