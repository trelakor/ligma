//! Chromium (CEF) on Linux: the tab shortcuts, tab preview images, freezing
//! hidden tabs, and split view's clipping. What WebView2 does natively on
//! Windows (see webview2.rs), CEF does through its key events and the
//! DevTools protocol

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{json, Value};
use tauri::{AppHandle, Webview};
use tauri_runtime_cef::{DevToolsProtocol, PreKeyEvent, PreKeyEventKind, WebviewCefExt};

// Ligma's small windows (settings, prompts, menus, the preview card) are
// built resizable on Linux, though nothing lets users resize them: under
// GTK 4 a window that isn't keeps the size it was built with, and those
// windows are sized to their content once it's drawn

/// CEF's embedded style, as WebView2 and WKWebView are: a page in Ligma's
/// window, without Chrome's own UI and accelerators
pub const STYLE: tauri_runtime_cef::RuntimeStyle = tauri_runtime_cef::RuntimeStyle::Alloy;

/// The tab shortcuts macOS has in its menu bar, as `webview2::add_tab_shortcuts`
/// adds them on Windows: `Ctrl+T` new tab, `Ctrl+W` close tab (or the
/// settings window, when that has focus), `Ctrl+Tab` / `Ctrl+Shift+Tab`
/// switch tabs. Taken before the page sees them. Held keys repeat, as menu
/// shortcuts do on macOS, except closing, which would take every tab with it
pub fn tab_shortcuts(app: &AppHandle) -> impl Fn(PreKeyEvent) -> bool + Send + Sync + 'static {
    const VK_TAB: i32 = 0x09;
    const VK_T: i32 = 0x54;
    const VK_W: i32 = 0x57;
    let app = app.clone();
    move |event| {
        if event.kind != PreKeyEventKind::KeyDown || !event.ctrl || event.alt || event.meta {
            return false;
        }
        let action = match event.key_code {
            VK_T if !event.shift => "new",
            VK_W if !event.shift => "close",
            VK_TAB if event.shift => "previous",
            VK_TAB => "next",
            _ => return false,
        };
        if !(event.repeat && action == "close") {
            crate::tabs::run_shortcut(&app, action);
        }
        true
    }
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

/// The X window of a Tauri window
pub fn x_window(window: &tauri::Window) -> Option<crate::x11::Window> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(handle) => Some(handle.window as crate::x11::Window),
        _ => None,
    }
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
