//! Chromium (CEF) on Linux: the tab shortcuts, tab preview images, freezing
//! hidden tabs, and split view's clipping. What WebView2 does natively on
//! Windows (see webview2.rs), CEF does through the DevTools protocol, and
//! the shortcuts through a page script, as the runtime has no keyboard hook

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{json, Value};
use tauri::{AppHandle, Url, Webview};
use tauri_runtime_cef::{DevToolsProtocol, WebviewCefExt};

// Ligma's small windows (settings, prompts, menus, the preview card) are
// built resizable on Linux, though nothing lets users resize them: under
// GTK 4 a window that isn't keeps the size it was built with, and those
// windows are sized to their content once it's drawn

/// CEF's lighter style, without Chrome's own shortcuts. Chrome style takes
/// `Ctrl+T`, `Ctrl+W` and `Ctrl+Tab` for its tab strip before the page sees
/// them, and the runtime drops them, as an app window has no tab strip
pub const STYLE: tauri_runtime_cef::RuntimeStyle = tauri_runtime_cef::RuntimeStyle::Alloy;

/// Where Figma pages send the tab shortcuts, as they have no IPC
pub const SHORTCUT_HOST: &str = "shortcuts.ligma.invalid";

/// What Ligma's pages and Figma's need on Linux:
///
/// - The tab shortcuts macOS has in its menu bar, as on Windows: `Ctrl+T`
///   new tab, `Ctrl+W` close tab (or the settings window, when that has
///   focus), `Ctrl+Tab` / `Ctrl+Shift+Tab` switch tabs. Taken before the
///   page sees them, by the key's position so any layout works. Ligma's own
///   pages ask through IPC, Figma pages through `window.open` (see
///   `on_signal`)
/// - Where Ligma's own pages' title bars are, their `data-tauri-drag-region`s
///   less what's on them, whenever that changes, for the window frame
///   (`tabs::set_title_bars`, x11_frame.rs)
pub const PAGE_JS: &str = r#"(() => {
  if (window.top !== window) return;
  // Figma pages see Tauri's IPC too, but may not use it: they signal
  // through `window.open` instead
  const ipc = /^https?:$/.test(location.protocol) && location.hostname !== "tauri.localhost" ? null : window.__TAURI_INTERNALS__;
  const SHORTCUTS = { KeyT: "new", KeyW: "close", Tab: "next" };
  let held = false;
  addEventListener("keydown", (e) => {
    if (!e.ctrlKey || e.altKey || e.metaKey) return;
    let action = SHORTCUTS[e.code];
    if (!action || (e.shiftKey && action !== "next")) return;
    if (action === "next" && e.shiftKey) action = "previous";
    e.preventDefault();
    e.stopImmediatePropagation();
    // Held keys repeat, as menu shortcuts do on macOS, except closing,
    // which would take every tab with it
    if (action === "close" && (e.repeat || held)) return;
    held = action === "close";
    if (ipc) ipc.invoke("tab_shortcut", { action });
    else window.open(`https://shortcuts.ligma.invalid/${action}`, "_blank");
  }, true);
  addEventListener("keyup", (e) => { if (e.code === "KeyW") held = false; }, true);
  if (!ipc) return;
  // In device pixels from the page's top left
  const rect = (element) => {
    const r = element.getBoundingClientRect();
    return [r.left, r.top, r.width, r.height].map((v) => Math.round(v * devicePixelRatio));
  };
  let sent = "";
  const report = () => {
    const bars = [...document.querySelectorAll("[data-tauri-drag-region]")]
      .filter((bar) => bar.getClientRects().length)
      .map((bar) => [rect(bar), [...bar.children].filter((child) => !child.hasAttribute("data-tauri-drag-region")).map(rect)]);
    const json = JSON.stringify(bars);
    if (json === sent) return;
    sent = json;
    ipc.invoke("set_title_bars", { bars });
  };
  let queued = false;
  const queue = () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => { queued = false; report(); });
  };
  addEventListener("resize", queue);
  addEventListener("DOMContentLoaded", () => {
    new MutationObserver(queue).observe(document.documentElement, { subtree: true, childList: true, attributes: true });
    new ResizeObserver(queue).observe(document.documentElement);
    queue();
  });
})();"#;

/// A shortcut from a Figma page
pub fn on_signal(app: &AppHandle, url: &Url) {
    crate::tabs::run_shortcut(app, url.path().trim_start_matches('/'));
}

type Reply = Box<dyn FnOnce(bool, Value) + Send>;

/// DevTools requests waiting for their result, by message ID
static PENDING: Mutex<Option<HashMap<i32, Reply>>> = Mutex::new(None);

/// Listens for the DevTools results of tab `webview`. Call once, when it's
/// made. The runtime's DevTools calls wait for the main thread, so they're
/// made off it, as tabs are also made on it
pub fn prepare_tab(webview: &Webview) {
    let webview = webview.clone();
    std::thread::spawn(move || {
        let _ = webview.on_dev_tools_protocol(|message| {
            let DevToolsProtocol::MethodResult { message_id, success, result } = message else {
                return;
            };
            let reply = PENDING.lock().unwrap().as_mut().and_then(|pending| pending.remove(&message_id));
            if let Some(reply) = reply {
                reply(success, serde_json::from_slice(&result).unwrap_or(Value::Null));
            }
        });
    });
}

/// Sends DevTools command `method` to `webview`; `done` gets whether it
/// worked and its result
fn call(webview: &Webview, method: &str, params: Value, done: impl FnOnce(bool, Value) + Send + 'static) {
    let Ok(id) = tauri_runtime_cef::allocate_devtools_message_id() else {
        return;
    };
    PENDING.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, Box::new(done));
    let message = json!({ "id": id, "method": method, "params": params }).to_string();
    // Off the main thread, see `prepare_tab`
    let webview = webview.clone();
    std::thread::spawn(move || {
        if webview.send_dev_tools_message(message.as_bytes()).is_err() {
            PENDING.lock().unwrap().as_mut().and_then(|pending| pending.remove(&id));
        }
    });
}

/// Takes an image of what `webview` shows now, for its tab's preview.
/// `done` gets it as a JPEG `data:` URL; it isn't called if the image
/// can't be had
pub fn capture(webview: &Webview, done: impl FnOnce(String) + Send + 'static) {
    call(webview, "Page.captureScreenshot", json!({ "format": "jpeg", "quality": 60 }), move |ok, result| {
        if let Some(data) = result.get("data").and_then(Value::as_str).filter(|_| ok) {
            done(format!("data:image/jpeg;base64,{data}"));
        }
    });
}

/// Freezes a hidden tab: scripts and timers stop, as WebView2's
/// `TrySuspend` and WebKit's `_suspendPage:` do. `done` gets whether it
/// worked
pub fn try_suspend(webview: &Webview, done: impl FnOnce(bool) + Send + 'static) {
    call(webview, "Page.setWebLifecycleState", json!({ "state": "frozen" }), move |ok, _| done(ok));
}

/// Undoes `try_suspend` for a tab that's shown again
pub fn resume(webview: &Webview) {
    call(webview, "Page.setWebLifecycleState", json!({ "state": "active" }), |_, _| {});
}

/// Shows only `region` of tab `webview`, in logical pixels from its top
/// left, or all of it with None (see split.rs). The rest, clicks included,
/// goes to the tab below. Through the X window CEF draws the tab in
pub fn clip(webview: &Webview, region: Option<crate::split::Region>) {
    let factor = webview.window().scale_factor().unwrap_or(1.0);
    let region = region.map(|region| crate::split::Region {
        add: region.add.iter().map(|s| s.map(|v| v * factor)).collect(),
        cut: region.cut.iter().map(|s| s.map(|v| v * factor)).collect(),
    });
    let _ = webview.with_cef_webview(move |cef| {
        use cef::{ImplBrowser, ImplBrowserHost};
        let Some(host) = cef.browser().host() else {
            return;
        };
        let window = host.window_handle() as crate::x11::Window;
        if window != 0 {
            crate::x11::shape(window, region.as_ref().map(rects));
        }
    });
}

/// A region as whole-pixel `[x, y, width, height]` rects: rounded corners
/// a row at a time
fn rects(region: &crate::split::Region) -> (Vec<[i32; 4]>, Vec<[i32; 4]>) {
    fn rows(&[left, top, right, bottom, radius]: &crate::split::Shape) -> Vec<[i32; 4]> {
        let (l, t, r, b) = (left.round() as i32, top.round() as i32, right.round() as i32, bottom.round() as i32);
        let radius = radius.max(0.0).min(((r - l).min(b - t) as f64) / 2.0);
        let corner = radius.ceil() as i32;
        let mut rects = vec![[l, t + corner, r - l, (b - t - 2 * corner).max(0)]];
        for row in 0..corner {
            let dy = radius - (row as f64 + 0.5);
            let inset = (radius - (radius * radius - dy * dy).max(0.0).sqrt()).round() as i32;
            let width = r - l - 2 * inset;
            if width > 0 {
                rects.push([l + inset, t + row, width, 1]);
                rects.push([l + inset, b - 1 - row, width, 1]);
            }
        }
        rects
    }
    (region.add.iter().flat_map(rows).collect(), region.cut.iter().flat_map(rows).collect())
}

/// The X window CEF draws `webview`'s page in, given to `f` on the main
/// thread
fn with_page(webview: &Webview, f: impl FnOnce(crate::x11::Window) + Send + 'static) {
    let _ = webview.with_cef_webview(|cef| {
        use cef::{ImplBrowser, ImplBrowserHost};
        if let Some(host) = cef.browser().host() {
            let page = host.window_handle() as crate::x11::Window;
            if page != 0 {
                f(page);
            }
        }
    });
}

/// Gives `webview` the keyboard, now and whenever its window gets it next
/// (see x11_frame.rs): a tab once it's selected, and the pages of Settings,
/// prompts, the tab menu and the emoji picker
pub fn focus(webview: &Webview) {
    let _ = webview.with_cef_webview(|cef| {
        use cef::{ImplBrowser, ImplBrowserHost};
        if let Some(host) = cef.browser().host() {
            host.set_focus(1);
        }
    });
    with_page(webview, crate::x11_frame::set_page);
}

/// The X window of a Tauri window
pub fn x_window(window: &tauri::Window) -> Option<crate::x11::Window> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(handle) => Some(handle.window as crate::x11::Window),
        _ => None,
    }
}

/// Gives `window` what a frame does (see x11_frame.rs): moving by its
/// title bars, resizing by its edges if `resizable`, and the keyboard for
/// its pages
pub fn frame(window: &tauri::Window, resizable: bool) {
    if let Some(window) = x_window(window) {
        crate::x11_frame::attach(window, resizable);
    }
}

/// A small window, its page with the keyboard and its title bar moving it
/// (see `frame`)
pub fn pass_focus_to_page(window: &tauri::WebviewWindow) {
    frame(&window.as_ref().window(), false);
    focus(window.as_ref());
}

/// Where the title bars of `webview`'s page are (see `PAGE_JS`)
pub fn set_title_bars(webview: &Webview, bars: Vec<([i32; 4], Vec<[i32; 4]>)>) {
    with_page(webview, move |page| crate::x11_frame::set_title_bars(page, bars));
}

/// Leaves `window`, still hidden, to Ligma rather than the window manager,
/// as a tooltip is: it never takes the keyboard, which would close it (a
/// tab's preview card follows its window's focus), and shows exactly where
/// Ligma puts it. Under GTK 4 a window can't just decline the keyboard
pub fn unmanaged(window: &tauri::WebviewWindow) {
    if let Some(window) = x_window(&window.as_ref().window()) {
        crate::x11::set_override_redirect(window);
    }
}
