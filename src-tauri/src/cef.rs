//! Chromium (CEF) on Linux: the tab shortcuts, tab preview images, freezing
//! hidden tabs, and split view's clipping. What WebView2 does natively on
//! Windows (see webview2.rs), CEF does through the DevTools protocol, and
//! the shortcuts through a page script, as the runtime has no keyboard hook

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Url, Webview};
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
/// - Moving the window by its `data-tauri-drag-region`s, Ligma's own title
///   bars, as Tauri's window drag can't start from a press CEF's window has
///   taken (see `tabs::drag_window`). Double-clicks still go to Tauri
pub const PAGE_JS: &str = r#"(() => {
  if (window.top !== window) return;
  // Figma pages see Tauri's IPC too, but may not use it: they signal
  // through `window.open` instead
  const ipc = /^https?:$/.test(location.protocol) && location.hostname !== "tauri.localhost" ? null : window.__TAURI_INTERNALS__;
  const signal = (path) => window.open(`https://shortcuts.ligma.invalid/${path}`, "_blank");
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
    else signal(action);
  }, true);
  addEventListener("keyup", (e) => { if (e.code === "KeyW") held = false; }, true);
  // Within this of the page's edge, a press resizes the window, if that's
  // the window's edge too (see `tabs::resize_window`)
  const EDGE = 5;
  const edgeAt = (e) =>
    (e.clientY < EDGE ? "n" : e.clientY >= innerHeight - EDGE ? "s" : "") +
    (e.clientX < EDGE ? "w" : e.clientX >= innerWidth - EDGE ? "e" : "");
  const CURSORS = { n: "ns-resize", s: "ns-resize", e: "ew-resize", w: "ew-resize", ne: "nesw-resize", sw: "nesw-resize", nw: "nwse-resize", se: "nwse-resize" };
  let cursorSet = false;
  addEventListener("mousemove", (e) => {
    const edge = e.buttons ? "" : edgeAt(e);
    if (!edge && !cursorSet) return;
    document.documentElement.style.setProperty("cursor", edge ? CURSORS[edge] : "", edge ? "important" : "");
    cursorSet = !!edge;
  }, true);
  addEventListener("mousedown", (e) => {
    if (e.button !== 0) return;
    const edge = edgeAt(e);
    if (edge) {
      if (ipc) ipc.invoke("resize_window", { edge });
      else signal(`resize/${edge}`);
      return;
    }
    if (ipc && e.detail === 1 && e.target.hasAttribute?.("data-tauri-drag-region")) ipc.invoke("drag_window");
  }, true);
})();"#;

/// A shortcut, or a press on the window's edge, from tab `id`'s Figma page
pub fn on_signal(app: &AppHandle, id: u32, url: &Url) {
    let path = url.path().trim_start_matches('/');
    match path.strip_prefix("resize/") {
        Some(edge) => {
            if let Some(webview) = app.get_webview(&crate::tabs::label(id)) {
                crate::tabs::resize_with_pointer(app, &webview, edge);
            }
        }
        None => crate::tabs::run_shortcut(app, path),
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

/// The windows CEF draws Ligma's pages in, with when each was last chosen
/// to have the keyboard (see `keep_keyboard_on_pages`)
static PAGES: Mutex<Vec<(crate::x11::Window, u64)>> = Mutex::new(Vec::new());

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_micros() as u64)
}

/// Gives `webview` the keyboard, now and whenever its window gets it next:
/// a tab once it's selected, and the pages of Settings, prompts, the tab
/// menu and the emoji picker
pub fn focus(webview: &Webview) {
    let _ = webview.with_cef_webview(|cef| {
        use cef::{ImplBrowser, ImplBrowserHost};
        let Some(host) = cef.browser().host() else {
            return;
        };
        host.set_focus(1);
        let page = host.window_handle() as crate::x11::Window;
        if page == 0 {
            return;
        }
        {
            let mut pages = PAGES.lock().unwrap();
            pages.retain(|(window, _)| *window != page);
            pages.push((page, now()));
        }
        crate::x11::focus(page);
    });
}

/// A small window's page has the keyboard (see `focus`)
pub fn pass_focus_to_page(window: &tauri::WebviewWindow) {
    focus(window.as_ref());
}

/// Keeps the keyboard on Ligma's pages. X gives it to the window, which GTK
/// passes to a focus window of its own on every click, while CEF draws each
/// page in a child window, which never sees a key unless the X focus is
/// there. So whenever the keyboard is in one of Ligma's windows but not in
/// a page, it goes to the page of that window last chosen (`focus`), or
/// last clicked into, like the other half of a split. Checked every few
/// milliseconds, as GTK moves it without a sign Ligma could catch
pub fn keep_keyboard_on_pages() {
    std::thread::spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_millis(30));
        let Some(focused) = crate::x11::focused() else {
            continue;
        };
        let Some(inside) = crate::x11::ancestors(focused) else {
            continue;
        };
        let pages: Vec<(crate::x11::Window, u64)> = PAGES.lock().unwrap().clone();
        let mut gone = Vec::new();
        let mut best: Option<(crate::x11::Window, u64)> = None;
        let mut in_page = None;
        for (page, chosen) in pages {
            let Some(around) = crate::x11::ancestors(page) else {
                gone.push(page);
                continue;
            };
            if inside.contains(&page) {
                in_page = Some(page);
                break;
            }
            // In the same window: they share a window short of the root
            let same_window = around.iter().any(|window| inside.contains(window));
            if same_window && best.is_none_or(|(_, latest)| chosen > latest) {
                best = Some((page, chosen));
            }
        }
        let mut list = PAGES.lock().unwrap();
        list.retain(|(window, _)| !gone.contains(window));
        if let Some(page) = in_page {
            // Clicked into, or chosen: this one has it from now on
            if let Some(entry) = list.iter_mut().find(|(window, _)| *window == page) {
                entry.1 = now();
            }
            continue;
        }
        drop(list);
        if let Some((page, _)) = best {
            crate::x11::focus(page);
        }
    });
}

/// Leaves `window`, still hidden, to Ligma rather than the window manager,
/// as a tooltip is: it never takes the keyboard, which would close it (a
/// tab's preview card follows its window's focus), and shows exactly where
/// Ligma puts it. Under GTK 4 a window can't just decline the keyboard
pub fn unmanaged(window: &tauri::WebviewWindow) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = window.window_handle() else {
        return;
    };
    if let RawWindowHandle::Xlib(handle) = handle.as_raw() {
        crate::x11::set_override_redirect(handle.window as crate::x11::Window);
    }
}
