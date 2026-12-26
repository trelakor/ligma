//! Ligma MCP (`ligmaMcp`): AI tools read and edit the files open in tabs,
//! through an MCP server of Ligma's own rather than Figma's, which counts
//! calls against the plan. `clients.rs` sets it up in AI tools
//!
//! AI tools start Ligma's own executable as `ligma mcp` (`launcher.rs`), so
//! there's no Node.js to install and no version to match. It speaks MCP over
//! stdio (`protocol.rs`) and passes tool calls to the running Ligma over a
//! socket only the user can open (`socket.rs`), one JSON message per line.
//! It opens Ligma if need be, but only for a tool call: AI tools start
//! their servers in every session, used or not
//!
//! Every call names its file (`tools.rs`), so switching tabs never changes
//! where it goes, and AI tools can work in several at once. A file whose
//! tab is asleep or frozen is woken without being shown. `page.rs` runs the
//! call in the tab with `page.js`. `files.rs` opens others, which the user is
//! asked for
//!
//! Changing a file needs the user's approval, once per task, and can be
//! undone after (`tasks.rs`, with `edit.js` in the page). A file can have a
//! guide too, rules of the user's that agents get with it (`guides.rs`).
//! `window.js` shows all of it over the file's canvas

mod caller;
pub mod clients;
mod files;
mod guides;
pub mod launcher;
mod page;
mod protocol;
mod socket;
mod tasks;
mod tools;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Manager, Webview};

pub use tasks::open;

/// Shows what AI tools ask, do and did in Figma tabs
pub const WINDOW_JS: &str = include_str!("window.js");

/// Puts "Ligma MCP" in place of Figma's MCP section in the right panel
pub const SIDEBAR_JS: &str = include_str!("sidebar.js");

/// Lets agents take screenshots of tabs that aren't shown
pub const FRAMES_JS: &str = include_str!("frames.js");

/// Origin of the links window.js opens, to tell Ligma of clicks
pub const SIGNAL_HOST: &str = "mcp.ligma.invalid";

static ENABLED: AtomicBool = AtomicBool::new(false);

pub fn init(settings: &crate::settings::Settings) {
    ENABLED.store(settings.ligma_mcp, Ordering::Relaxed);
}

/// Whether AI tools may use files
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn apply_settings(app: &AppHandle, settings: &crate::settings::Settings) {
    init(settings);
    tasks::push(app);
    tell_settings(app);
    push_sidebar(app);
}

/// Sends each Figma tab's right panel whether Ligma MCP is on and which AI
/// tools are connected (see sidebar.js)
fn push_sidebar(app: &AppHandle) {
    let script = format!("window.__ligmaMcpSidebar?.({})", json!(status()));
    for file in crate::tabs::editor_files(app) {
        if let Some(webview) = crate::tabs::scriptable(app, file.tab) {
            let _ = webview.eval(&script);
        }
    }
}

/// Call once tabs are restored, so the first call finds them
pub fn start(app: &AppHandle) {
    guides::start(app);
    tasks::start(app);
    socket::start(app);
    if enabled() {
        std::thread::spawn(clients::migrate);
    }
}

/// A click in the window of window.js. Not handled within the webview's own
/// callback, which is still deciding on the page
pub fn on_signal(app: &AppHandle, url: &tauri::Url) {
    match url.path() {
        "/task" => tasks::on_signal(app, url),
        "/guide" => guides::on_signal(app, url),
        "/settings" => {
            let app = app.clone();
            std::thread::spawn(move || {
                if let Err(error) = crate::settings::open_window_at(&app, Some("ai-tools")) {
                    log::warn!("Couldn't open Settings: {error}");
                }
            });
        }
        _ => {}
    }
}

/// What Settings shows under the switch
#[derive(Clone, PartialEq, Serialize)]
pub struct Status {
    on: bool,
    /// AI tools connected now
    clients: Vec<String>,
}

fn status() -> Status {
    let on = enabled();
    Status { on, clients: if on { socket::clients() } else { Vec::new() } }
}

/// Sends Settings the status if it's another than before
fn tell_settings(app: &AppHandle) {
    static TOLD: Mutex<Option<Status>> = Mutex::new(None);
    let status = status();
    if TOLD.lock().unwrap().replace(status.clone()).as_ref() == Some(&status) {
        return;
    }
    if let Some(window) = app.get_webview_window(crate::settings::WINDOW) {
        let _ = window.eval(format!("window.showMcpStatus?.({})", json!(status)));
    }
}

#[tauri::command]
pub async fn get_mcp_status(webview: Webview) -> Option<Status> {
    crate::settings::from_settings_window(&webview).then(status)
}

/// Replaces the file at `path` in one go
fn write(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let temp = path.with_extension("json.tmp");
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(&temp, text)?;
    std::fs::rename(&temp, path)
}
