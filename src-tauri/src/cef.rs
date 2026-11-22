//! Chromium (CEF) on Linux: the tab shortcuts, tab preview images, freezing
//! hidden tabs, and split view's clipping. What WebView2 does natively on
//! Windows (see webview2.rs), CEF does through the DevTools protocol, and
//! the shortcuts through a page script, as the runtime has no keyboard hook

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{json, Value};
use tauri::{AppHandle, Url, Webview};
use tauri_runtime_cef::{DevToolsProtocol, WebviewCefExt};

/// CEF's lighter style, without Chrome's own shortcuts. Chrome style takes
/// `Ctrl+T`, `Ctrl+W` and `Ctrl+Tab` for its tab strip before the page sees
/// them, and the runtime drops them, as an app window has no tab strip
pub const STYLE: tauri_runtime_cef::RuntimeStyle = tauri_runtime_cef::RuntimeStyle::Alloy;

/// Where Figma pages send the tab shortcuts, as they have no IPC
pub const SHORTCUT_HOST: &str = "shortcuts.ligma.invalid";

/// The tab shortcuts macOS has in its menu bar, as on Windows: `Ctrl+T` new
/// tab, `Ctrl+W` close tab (or the settings window, when that has focus),
/// `Ctrl+Tab` / `Ctrl+Shift+Tab` switch tabs. Taken before the page sees
/// them, by the key's position so any layout works. Ligma's own pages ask
/// through IPC, Figma pages through `window.open` (see `on_signal`)
pub const SHORTCUTS_JS: &str = r#"(() => {
  if (window.top !== window) return;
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
    // Figma pages see Tauri's IPC too, but may not use it
    const ipc = /^https?:$/.test(location.protocol) && location.hostname !== "tauri.localhost" ? null : window.__TAURI_INTERNALS__;
    if (ipc) ipc.invoke("tab_shortcut", { action });
    else window.open(`https://shortcuts.ligma.invalid/${action}`, "_blank");
  }, true);
  addEventListener("keyup", (e) => { if (e.code === "KeyW") held = false; }, true);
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
        let window = host.window_handle() as std::ffi::c_ulong;
        if window != 0 {
            crate::xlib::shape(window, region.as_ref().map(rects));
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
