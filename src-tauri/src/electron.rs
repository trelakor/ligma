//! Chromium (Electron) on Linux: the tab shortcuts, tab preview images,
//! freezing hidden tabs, popups drawn in their window, and the pointer. What
//! WebView2 does natively on Windows (see webview2.rs), Electron does
//! through its key events and the DevTools protocol

use serde_json::{json, Value};
use tauri::{AppHandle, EventLoopMessage, Webview, WebviewWindow, Window};
use tauri_runtime_electron::tauri_runtime::dynamic::DynWebviewAttributes;
use tauri_runtime_electron::{
    AsElectronWebviewAttributes, AsElectronWebviewDispatcher, DragDropEvent, ElectronWebviewDispatcher, KeyEvent,
    KeyEventKind,
};

/// What a dragged tab carries, its ID (see `dropsTabs` in index.html)
const TAB_TYPE: &str = "application/x-ligma-tab";

/// The engine Ligma's windows run on. The app ID names Ligma's windows on
/// Wayland and X11 (`ligma`), which the taskbar matches to Ligma's desktop
/// entry (see desktop_entry.rs)
pub fn engine() -> tauri_runtime_electron::Electron {
    std::thread::spawn(remove_cef_profile);
    let electron = tauri_runtime_electron::Electron::default().name("Ligma").desktop_name("ligma.desktop");
    // In development, the copy the build made (see build.rs)
    #[cfg(debug_assertions)]
    let electron = {
        let dev = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("gen/electron/electron");
        if dev.is_file() && std::env::var_os("TAURI_ELECTRON_PATH").is_none() { electron.executable(dev) } else { electron }
    };
    // WebGPU runs on Vulkan, whose NVIDIA driver can't be loaded anymore once
    // Chromium has sandboxed its GPU process. WebGL on Vulkan too has it
    // loaded before that
    if nvidia_vulkan() { electron.arg("--use-angle=vulkan") } else { electron }
}

/// Whether every GPU here runs on NVIDIA's own driver, with Vulkan. Only
/// then, as without a GPU's Vulkan driver Chromium on Vulkan draws on the
/// CPU, and with another GPU the desktop may run on that one
fn nvidia_vulkan() -> bool {
    let Ok(nodes) = std::fs::read_dir("/sys/class/drm") else {
        return false;
    };
    let mut drivers = nodes
        .flatten()
        .filter(|node| node.file_name().to_string_lossy().starts_with("renderD"))
        .map(|node| std::fs::read_link(node.path().join("device/driver")))
        .peekable();
    let nvidia = drivers.peek().is_some() && drivers.all(|driver| driver.is_ok_and(|driver| driver.ends_with("nvidia")));
    let installed = |dir: &str| {
        std::fs::read_dir(dir).is_ok_and(|files| {
            files.flatten().any(|file| {
                let name = file.file_name().to_string_lossy().into_owned();
                // 32-bit apps have their own
                name.starts_with("nvidia_icd") && name.ends_with(".json") && !name.contains("i686")
            })
        })
    };
    nvidia && ["/usr/share/vulkan/icd.d", "/etc/vulkan/icd.d"].into_iter().any(installed)
}

/// The profile Ligma kept when it ran on CEF, which Electron
/// can't read: its cookies were encrypted with a key in the desktop's keyring
fn remove_cef_profile() {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".cache")));
    if let Some(cache) = cache {
        let _ = std::fs::remove_dir_all(cache.join("dev.ligma.client").join("cef"));
    }
}

fn dispatcher(webview: &Webview) -> Option<ElectronWebviewDispatcher<EventLoopMessage>> {
    webview.dispatcher().as_electron().cloned()
}

/// Puts `text` on the clipboard through Electron's (see clipboard.rs)
pub fn write_clipboard(app: &AppHandle, text: &str) -> Result<(), String> {
    use tauri::Manager;
    let dispatcher = app.webviews().values().find_map(dispatcher).ok_or_else(|| "no window".to_owned())?;
    dispatcher.write_clipboard(text);
    Ok(())
}

/// The tab shortcuts macOS has in its menu bar, as `webview2::add_tab_shortcuts`
/// adds them on Windows: `Ctrl+T` new tab, `Ctrl+W` close tab (or the
/// settings window, when that has focus), `Ctrl+Tab` / `Ctrl+Shift+Tab`
/// switch tabs. Taken before the page sees them. Held keys repeat, as menu
/// shortcuts do on macOS, except closing, which would take every tab with it
pub fn add_tab_shortcuts(attributes: &mut DynWebviewAttributes, app: &AppHandle) {
    const VK_TAB: i32 = 0x09;
    const VK_T: i32 = 0x54;
    const VK_W: i32 = 0x57;
    let Some(attributes) = attributes.as_electron_mut() else {
        return;
    };
    let app = app.clone();
    attributes.on_pre_key_event(move |event: KeyEvent| {
        if event.kind != KeyEventKind::KeyDown || !event.ctrl || event.alt || event.meta {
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
            // Electron waits for the answer, so the shortcut runs after it
            let app = app.clone();
            std::thread::spawn(move || crate::tabs::run_shortcut(&app, action));
        }
        true
    });
}

/// Takes tabs dragged over webview `label`, a tab's page or the split hint
/// over one, from its page, for Ligma to split the window with or open in
/// a window of its own (see `tabs::tab_dropped`)
pub fn add_tab_drops(attributes: &mut DynWebviewAttributes, app: &AppHandle, label: &str) {
    let Some(attributes) = attributes.as_electron_mut() else {
        return;
    };
    let (app, label) = (app.clone(), label.to_owned());
    attributes.on_drag_drop(vec![TAB_TYPE.to_owned()], move |event| {
        use tauri::Manager;
        // In screen pixels, as split zones are, with the window it's in
        let on_screen = |position: tauri::LogicalPosition<f64>| {
            let window = app.get_webview(&label)?.window();
            let (origin, factor) = (window.inner_position().ok()?, window.scale_factor().ok()?);
            let at = tauri::PhysicalPosition::new(origin.x as f64 + position.x * factor, origin.y as f64 + position.y * factor);
            Some((window.label().to_owned(), at))
        };
        match event {
            DragDropEvent::Over { position } => crate::tabs::tab_dragged_over(&app, &label, on_screen(position)),
            DragDropEvent::Leave => crate::tabs::tab_dragged_over(&app, &label, None),
            DragDropEvent::Drop { position, data } => {
                let id = data.get(TAB_TYPE).and_then(|id| id.parse().ok());
                if let (Some(id), Some((window, at))) = (id, on_screen(position)) {
                    crate::tabs::tab_dropped(&app, id, &window, at);
                }
            }
        }
    });
}

/// Sends DevTools command `method` to `webview`; `done` gets its result,
/// or None if it failed. Off the main thread, as it waits for Electron
fn call(webview: &Webview, method: &'static str, params: Value, done: impl FnOnce(Option<Value>) + Send + 'static) {
    let Some(dispatcher) = dispatcher(webview) else {
        return done(None);
    };
    std::thread::spawn(move || done(dispatcher.devtools(method, params).ok()));
}

/// Takes an image of what `webview` shows now, for its tab's preview.
/// `done` gets it as a JPEG `data:` URL; it isn't called if the image
/// can't be had
pub fn capture(webview: &Webview, done: impl FnOnce(String) + Send + 'static) {
    call(webview, "Page.captureScreenshot", json!({ "format": "jpeg", "quality": 60 }), move |result| {
        if let Some(data) = result.as_ref().and_then(|result| result.get("data")).and_then(Value::as_str) {
            done(format!("data:image/jpeg;base64,{data}"));
        }
    });
}

/// Freezes a hidden tab: scripts and timers stop, as WebView2's
/// `TrySuspend` and WebKit's `_suspendPage:` do. `done` gets whether it
/// worked
pub fn try_suspend(webview: &Webview, done: impl FnOnce(bool) + Send + 'static) {
    call(webview, "Page.setWebLifecycleState", json!({ "state": "frozen" }), move |result| done(result.is_some()));
}

/// Undoes `try_suspend` for a tab that's shown again
pub fn resume(webview: &Webview) {
    call(webview, "Page.setWebLifecycleState", json!({ "state": "active" }), |_| {});
}

/// Draws `window`, a tab menu, preview or picker, inside `owner` from now
/// on, above its tabs. Wayland lets only the desktop place windows, which
/// it does by its own rules, so a popup window wouldn't show where Ligma
/// puts it. Its position stays on screen, as other windows' do
pub fn overlay(window: &WebviewWindow, owner: &Window) {
    let Some(owner) = owner.webviews().into_iter().next() else {
        return;
    };
    if let (Some(popup), Some(owner)) = (window.as_ref().dispatcher().as_electron(), owner.dispatcher().as_electron()) {
        let _ = popup.overlay_in(owner);
    }
}

/// Whether the primary mouse button is down. Wayland only tells Ligma
/// while the pointer is over its windows, so this is what it was last there
pub fn left_button_down(app: &AppHandle) -> bool {
    use tauri::Manager;
    app.webviews()
        .values()
        .find_map(dispatcher)
        .is_some_and(|dispatcher| dispatcher.buttons() & 1 != 0)
}

/// Shows only `region` of tab `webview`, in logical pixels from its top
/// left, or all of it with None (see split.rs). The pointer elsewhere goes
/// to the page beneath, the split's other tab or the tab bar
pub fn clip(webview: &Webview, region: Option<crate::split::Region>) {
    let region = region.map(|region| tauri_runtime_electron::Region { add: region.add, cut: region.cut });
    if let Some(dispatcher) = dispatcher(webview) {
        let _ = dispatcher.clip(region.as_ref());
    }
}
