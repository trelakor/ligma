//! WebKitGTK and GTK on Linux: placing tab webviews, resizing the frameless
//! window from its edges, the tab shortcuts, sending pages that leave Figma
//! to the browser, tab preview images, split view's clipping, reloading a
//! tab whose web process ended, and keeping Ligma's small windows above the
//! window they're for
//!
//! Tauri packs every webview in a window into the window's GtkBox, which
//! splits the window between them, and ignores where they're put. So each
//! webview is moved into a GtkLayout in that box the first time it's
//! placed, and placed there by hand. A GtkLayout rather than a GtkFixed, as
//! its size doesn't grow with what's in it, which would keep the window
//! from shrinking

use std::sync::atomic::{AtomicBool, Ordering};

use gtk::gdk::{EventMask, ModifierType};
use gtk::glib::Propagation;
use gtk::prelude::*;
use tauri::{AppHandle, Manager, Rect, Webview};
use webkit2gtk::{
    PolicyDecisionExt, PolicyDecisionType, ResponsePolicyDecision, ResponsePolicyDecisionExt, SnapshotOptions, SnapshotRegion,
    URIRequestExt, WebProcessTerminationReason, WebViewExt,
};

/// Puts `webview` at `bounds` in its window, as `Webview::set_bounds` does
/// on the other platforms. Also after a `reparent`, which puts the webview
/// back in its new window's box
pub fn set_bounds(webview: &Webview, bounds: Rect) -> tauri::Result<()> {
    let factor = webview.window().scale_factor()?;
    let position = bounds.position.to_logical::<f64>(factor);
    let size = bounds.size.to_logical::<f64>(factor);
    let (x, y) = (position.x.round() as i32, position.y.round() as i32);
    let (width, height) = ((size.width.round() as i32).max(1), (size.height.round() as i32).max(1));
    webview.with_webview(move |platform| {
        let widget = platform.inner();
        let Some(layout) = layout_of(&widget) else {
            return;
        };
        widget.set_size_request(width, height);
        layout.move_(&widget, x, y);
    })
}

/// The GtkLayout `widget` is placed in, moving it there from the window's
/// box if it isn't yet
fn layout_of(widget: &webkit2gtk::WebView) -> Option<gtk::Layout> {
    let parent = widget.parent()?;
    if let Ok(layout) = parent.clone().downcast::<gtk::Layout>() {
        return Some(layout);
    }
    let vbox = parent.downcast::<gtk::Box>().ok()?;
    let layout = vbox.children().into_iter().find_map(|child| child.downcast::<gtk::Layout>().ok()).unwrap_or_else(|| {
        let layout = gtk::Layout::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        vbox.pack_start(&layout, true, true, 0);
        layout.show();
        layout
    });
    vbox.remove(widget);
    layout.put(widget, 0, 0);
    Some(layout)
}

/// How far in from the window's edges a drag resizes it, in logical pixels
const RESIZE_INSET: i32 = 5;

/// Lets the window be resized from its edges over tab `webview`, as Tauri
/// lets it over the tab bar. The window has no frame of its own
fn allow_resizing(webview: &Webview) -> tauri::Result<()> {
    webview.with_webview(|platform| {
        let widget = platform.inner();
        widget.add_events(EventMask::POINTER_MOTION_MASK | EventMask::BUTTON_PRESS_MASK);
        widget.connect_motion_notify_event(|widget, event| {
            let Some((_, edge)) = edge_at(widget, event.root()) else {
                return Propagation::Proceed;
            };
            if let Some(window) = widget.window() {
                let cursor = gtk::gdk::Cursor::for_display(&window.display(), cursor_for(edge));
                window.set_cursor(cursor.as_ref());
            }
            Propagation::Stop
        });
        widget.connect_button_press_event(|widget, event| {
            if event.button() != 1 {
                return Propagation::Proceed;
            }
            let (root_x, root_y) = event.root();
            let Some((window, edge)) = edge_at(widget, (root_x, root_y)) else {
                return Propagation::Proceed;
            };
            window.begin_resize_drag(edge, 1, root_x as i32, root_y as i32, event.time());
            Propagation::Stop
        });
    })
}

/// The edge of `widget`'s frameless, resizable window at screen point
/// `(x, y)`, if it's within `RESIZE_INSET` of one
fn edge_at(widget: &webkit2gtk::WebView, (x, y): (f64, f64)) -> Option<(gtk::Window, gtk::gdk::WindowEdge)> {
    use gtk::gdk::WindowEdge;

    let window = widget.toplevel()?.downcast::<gtk::Window>().ok()?;
    if window.is_decorated() || !window.is_resizable() || window.is_maximized() {
        return None;
    }
    let gdk_window = window.window()?;
    let (left, top) = gdk_window.position();
    let (x, y) = (x - left as f64, y - top as f64);
    let (width, height) = (gdk_window.width() as f64, gdk_window.height() as f64);
    let inset = (gdk_window.scale_factor() * RESIZE_INSET) as f64;
    let (west, east) = (x < inset, x >= width - inset);
    let (north, south) = (y < inset, y >= height - inset);
    let edge = match (north, south, west, east) {
        (true, _, true, _) => WindowEdge::NorthWest,
        (true, _, _, true) => WindowEdge::NorthEast,
        (_, true, true, _) => WindowEdge::SouthWest,
        (_, true, _, true) => WindowEdge::SouthEast,
        (true, ..) => WindowEdge::North,
        (_, true, ..) => WindowEdge::South,
        (_, _, true, _) => WindowEdge::West,
        (_, _, _, true) => WindowEdge::East,
        _ => return None,
    };
    Some((window, edge))
}

fn cursor_for(edge: gtk::gdk::WindowEdge) -> gtk::gdk::CursorType {
    use gtk::gdk::{CursorType, WindowEdge};

    match edge {
        WindowEdge::NorthWest => CursorType::TopLeftCorner,
        WindowEdge::NorthEast => CursorType::TopRightCorner,
        WindowEdge::SouthWest => CursorType::BottomLeftCorner,
        WindowEdge::SouthEast => CursorType::BottomRightCorner,
        WindowEdge::North => CursorType::TopSide,
        WindowEdge::South => CursorType::BottomSide,
        WindowEdge::West => CursorType::LeftSide,
        _ => CursorType::RightSide,
    }
}

/// What tab `webview` needs on Linux once it's placed: resizing from the
/// window's edges, the tab shortcuts, a reload if its web process ends,
/// and leaving Figma in the browser
pub fn prepare_tab(webview: &Webview) -> tauri::Result<()> {
    allow_resizing(webview)?;
    add_tab_shortcuts(webview);
    reload_when_terminated(webview);
    open_other_sites_in_browser(webview)
}

/// Sends the page to the browser when it would leave Figma, as on the
/// other platforms. `tabs::on_navigation` can't: WebKitGTK reports iframe
/// loads there too, without saying which they are, so it lets other sites
/// through. Their response says, and only the page's own goes to the
/// browser (`tabs::leaves_figma`), so iframes, like the ad trackers on
/// Figma's sign-in page, stay in it
fn open_other_sites_in_browser(webview: &Webview) -> tauri::Result<()> {
    let app = webview.app_handle().clone();
    webview.with_webview(move |platform| {
        platform.inner().connect_decide_policy(move |_, decision, kind| {
            if kind != PolicyDecisionType::Response {
                return false;
            }
            let Some(response) = decision.downcast_ref::<ResponsePolicyDecision>() else {
                return false;
            };
            if !response.is_main_frame_main_resource() {
                return false;
            }
            let url = response.request().and_then(|request| request.uri()).and_then(|uri| tauri::Url::parse(&uri).ok());
            if url.is_some_and(|url| crate::tabs::leaves_figma(&app, &url)) {
                decision.ignore();
                return true;
            }
            false
        });
    })
}

/// Set while Ctrl+W is held, so its key repeat doesn't close every tab
static CLOSE_HELD: AtomicBool = AtomicBool::new(false);

/// The tab shortcuts macOS has in its menu bar, as on Windows: `Ctrl+T` new
/// tab, `Ctrl+W` close tab (or the settings window, when that has focus),
/// `Ctrl+Tab` / `Ctrl+Shift+Tab` switch tabs. Added to every webview that
/// can have keyboard focus, before the page sees the keys
pub fn add_tab_shortcuts(webview: &Webview) {
    let app = webview.app_handle().clone();
    let _ = webview.with_webview(move |platform| {
        let widget = platform.inner();
        widget.connect_key_press_event(move |_, event| {
            let state = event.state() & gtk::accelerator_get_default_mod_mask();
            let shift = state.contains(ModifierType::SHIFT_MASK);
            if !state.contains(ModifierType::CONTROL_MASK) || state.contains(ModifierType::MOD1_MASK) {
                return Propagation::Proceed;
            }
            let key = base_key(event);
            let action: fn(&AppHandle) -> tauri::Result<()> = match key {
                gtk::gdk::keys::constants::t if !shift => crate::tabs::new_tab,
                gtk::gdk::keys::constants::w if !shift => |app| match crate::settings::close_if_focused(app) {
                    true => Ok(()),
                    false => crate::tabs::close_active(app),
                },
                gtk::gdk::keys::constants::Tab | gtk::gdk::keys::constants::ISO_Left_Tab if shift => {
                    |app| crate::tabs::cycle(app, -1)
                }
                gtk::gdk::keys::constants::Tab => |app| crate::tabs::cycle(app, 1),
                _ => return Propagation::Proceed,
            };
            if key == gtk::gdk::keys::constants::w && CLOSE_HELD.swap(true, Ordering::Relaxed) {
                return Propagation::Stop;
            }
            // Off the main thread: opening or waking a tab creates a
            // webview, which would block on itself here
            let app = app.clone();
            std::thread::spawn(move || {
                let _ = action(&app);
            });
            Propagation::Stop
        });
        widget.connect_key_release_event(|_, event| {
            if base_key(event) == gtk::gdk::keys::constants::w {
                CLOSE_HELD.store(false, Ordering::Relaxed);
            }
            Propagation::Proceed
        });
    });
}

/// The key pressed, lowercase and in the keyboard's first layout, so the
/// shortcuts work the same on any layout, as they do on Windows
fn base_key(event: &gtk::gdk::EventKey) -> gtk::gdk::keys::Key {
    let keymap = gtk::gdk::Keymap::for_display(&gtk::gdk::Display::default().expect("a display"));
    let first = keymap.and_then(|keymap| {
        keymap.translate_keyboard_state(u32::from(event.hardware_keycode()), ModifierType::empty(), 0)
    });
    first.map(|(key, ..)| gtk::gdk::keys::Key::from(key)).unwrap_or_else(|| event.keyval()).to_lower()
}

/// Takes an image of what `webview` shows now, for its tab's preview.
/// `done` gets it as a JPEG `data:` URL, off the main thread; it isn't
/// called if the image can't be had
pub fn capture(webview: &Webview, done: impl FnOnce(String) + Send + 'static) {
    let _ = webview.with_webview(move |platform| {
        platform.inner().snapshot(SnapshotRegion::Visible, SnapshotOptions::NONE, None::<&gtk::gio::Cancellable>, move |surface| {
            let Some((width, height, rgb)) = surface.ok().and_then(|surface| rgb_pixels(&surface)) else {
                return;
            };
            // Encoding takes a moment, so not on the main thread
            std::thread::spawn(move || {
                if let Some(url) = jpeg_data_url(width, height, rgb) {
                    done(url);
                }
            });
        });
    });
}

/// The pixels of `surface` as RGB, row by row, with its size
fn rgb_pixels(surface: &cairo::Surface) -> Option<(u32, u32, Vec<u8>)> {
    let image = cairo::ImageSurface::try_from(surface.clone()).ok()?;
    let (width, height) = (image.width(), image.height());
    if width <= 0 || height <= 0 {
        return None;
    }
    // Drawn into a surface of Ligma's own, whose bytes it can read
    let copy = cairo::ImageSurface::create(cairo::Format::Rgb24, width, height).ok()?;
    {
        let context = cairo::Context::new(&copy).ok()?;
        context.set_source_surface(&image, 0.0, 0.0).ok()?;
        context.paint().ok()?;
    }
    copy.flush();
    let stride = copy.stride() as usize;
    let data = copy.take_data().ok()?;
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for row in data.chunks_exact(stride).take(height as usize) {
        // Native-endian xRGB words, so B, G, R, x in memory here
        for pixel in row[..width as usize * 4].chunks_exact(4) {
            let word = u32::from_ne_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
            rgb.extend_from_slice(&[(word >> 16) as u8, (word >> 8) as u8, word as u8]);
        }
    }
    Some((width as u32, height as u32, rgb))
}

fn jpeg_data_url(width: u32, height: u32, rgb: Vec<u8>) -> Option<String> {
    use base64::Engine;
    use image::ImageEncoder;

    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 60)
        .write_image(&rgb, width, height, image::ExtendedColorType::Rgb8)
        .ok()?;
    let base64 = base64::engine::general_purpose::STANDARD.encode(jpeg);
    Some(format!("data:image/jpeg;base64,{base64}"))
}

/// Shows only `region` of tab `webview`, in logical pixels from its top
/// left, or all of it with None (see split.rs). Clicks outside it go to
/// the tab below
pub fn clip(webview: &Webview, region: Option<crate::split::Region>) {
    let _ = webview.with_webview(move |platform| {
        let widget = platform.inner();
        // Its own window, so the shape doesn't clip the tabs beside it
        if !widget.has_window() {
            return;
        }
        let Some(window) = widget.window() else {
            return;
        };
        let shape = region.map(|region| {
            let shape = cairo::Region::create();
            for part in region.add.iter().flat_map(rows) {
                let _ = shape.union_rectangle(&part);
            }
            for part in region.cut.iter().flat_map(rows) {
                let _ = shape.subtract_rectangle(&part);
            }
            shape
        });
        window.shape_combine_region(shape.as_ref(), 0, 0);
        // Unclipped, the input shape covers more than the window can
        let everywhere = cairo::Region::create_rectangle(&cairo::RectangleInt::new(0, 0, 1 << 16, 1 << 16));
        window.input_shape_combine_region(shape.as_ref().unwrap_or(&everywhere), 0, 0);
    });
}

/// A rounded rect as whole-pixel rects: the middle, then a row at a time
/// through its corners
fn rows(&[left, top, right, bottom, radius]: &crate::split::Shape) -> Vec<cairo::RectangleInt> {
    let (l, t, r, b) = (left.round() as i32, top.round() as i32, right.round() as i32, bottom.round() as i32);
    let radius = radius.max(0.0).min(((r - l).min(b - t) as f64) / 2.0);
    let corner = radius.ceil() as i32;
    let mut rects = vec![cairo::RectangleInt::new(l, t + corner, r - l, (b - t - 2 * corner).max(0))];
    for row in 0..corner {
        // How far in the corner's curve is at the middle of this row
        let dy = radius - (row as f64 + 0.5);
        let inset = (radius - (radius * radius - dy * dy).max(0.0).sqrt()).round() as i32;
        let width = r - l - 2 * inset;
        if width > 0 {
            rects.push(cairo::RectangleInt::new(l + inset, t + row, width, 1));
            rects.push(cairo::RectangleInt::new(l + inset, b - 1 - row, width, 1));
        }
    }
    rects
}

/// Reloads or puts to sleep a webview whose web process ended (a crash, or
/// over its memory limit), as macOS does (`tabs::on_process_terminated`).
/// wry leaves it blank otherwise
pub fn reload_when_terminated(webview: &Webview) {
    let tauri_webview = webview.clone();
    let _ = webview.with_webview(move |platform| {
        platform.inner().connect_web_process_terminated(move |_, reason| {
            if reason != WebProcessTerminationReason::TerminatedByApi {
                log::warn!("The web process of {} ended: {reason:?}", tauri_webview.label());
                crate::tabs::on_process_terminated(&tauri_webview);
            }
        });
    });
}

/// What one of Ligma's small windows is, so the window manager treats it
/// as such: no taskbar entry, no window animations, kept above its owner
#[derive(Clone, Copy)]
pub enum Popup {
    /// The tab menu and emoji picker, which take the keyboard
    Menu,
    /// The tab preview card, which never takes focus
    Card,
    /// Split view's hint, where a dragged tab would go: like a card, and
    /// faded as on macOS
    Hint,
    /// A prompt
    Dialog,
}

/// Marks `window`, still hidden, as `kind`. Call before it's first shown
pub fn prepare_popup(window: &tauri::WebviewWindow, kind: Popup) {
    use gtk::gdk::WindowTypeHint;

    let target = window.clone();
    let _ = window.run_on_main_thread(move || {
        let Ok(window) = target.gtk_window() else {
            return;
        };
        window.set_type_hint(match kind {
            Popup::Menu => WindowTypeHint::Utility,
            Popup::Card | Popup::Hint => WindowTypeHint::Tooltip,
            Popup::Dialog => WindowTypeHint::Dialog,
        });
        window.set_skip_pager_hint(true);
        // Clicks and hovers go to whatever is under the card. Its X window
        // is made now, as Tauri's `set_ignore_cursor_events` would need it
        // shown first
        if let Popup::Hint = kind {
            window.set_opacity(0.3);
        }
        if let Popup::Card | Popup::Hint = kind {
            window.set_accept_focus(false);
            window.set_focus_on_map(false);
            window.realize();
            if let Some(gdk_window) = window.window() {
                gdk_window.input_shape_combine_region(&cairo::Region::create(), 0, 0);
            }
        }
    });
}

/// Keeps `window` above `owner` (`tab_menu::set_owner`)
pub fn set_owner(window: &tauri::WebviewWindow, owner: &tauri::Window) {
    let (child, parent) = (window.clone(), owner.clone());
    let _ = window.run_on_main_thread(move || {
        if let (Ok(child), Ok(parent)) = (child.gtk_window(), parent.gtk_window()) {
            child.set_transient_for(Some(&parent));
        }
    });
}
