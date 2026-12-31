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
//! `window.js` shows all of it over the file's canvas, and `canvas.js` on it,
//! where the layers are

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

/// Shows on the canvas where AI tools read and edit. Before `WINDOW_JS`,
/// which tells it
pub const CANVAS_JS: &str = concat!(include_str!("../../../dist/agents.js"), include_str!("canvas.js"));

/// Puts "Ligma MCP" in place of Figma's MCP section in the right panel
pub const SIDEBAR_JS: &str = include_str!("sidebar.js");

/// Lets agents take screenshots of tabs that aren't shown, and work in them
/// as fast as in others
pub const FRAMES_JS: &str = include_str!("frames.js");

/// Origin of the links window.js opens, to tell Ligma of clicks
pub const SIGNAL_HOST: &str = "mcp.ligma.invalid";

static ENABLED: AtomicBool = AtomicBool::new(false);
static ON_CANVAS: AtomicBool = AtomicBool::new(true);
static FOLLOWS: AtomicBool = AtomicBool::new(false);

pub fn init(settings: &crate::settings::Settings) {
    ENABLED.store(settings.ligma_mcp, Ordering::Relaxed);
    ON_CANVAS.store(settings.ligma_mcp_canvas, Ordering::Relaxed);
    FOLLOWS.store(settings.ligma_mcp_follow, Ordering::Relaxed);
}

/// Whether AI tools may use files
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Whether the canvas shows what they do (see canvas.js)
fn on_canvas() -> bool {
    enabled() && ON_CANVAS.load(Ordering::Relaxed)
}

/// Whether the canvas goes along with them without being asked
fn follows() -> bool {
    FOLLOWS.load(Ordering::Relaxed)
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
    for webview in crate::tabs::editor_tabs(app) {
        let _ = webview.eval(&script);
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
    // Until it's sent, so another call can't send an older one after it
    let mut told = TOLD.lock().unwrap();
    let status = status();
    if told.replace(status.clone()).as_ref() == Some(&status) {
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

/// Replaces the file at `path` in one go, or the one it links to. It keeps
/// who may read it, and a new one is the user's alone
fn write(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.tmp", tasks::random_id()));
    let temp = path.with_file_name(name);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options.open(&temp).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        #[cfg(unix)]
        if let Ok(old) = std::fs::metadata(&path) {
            file.set_permissions(old.permissions())?;
        }
        Ok(())
    });
    written.and_then(|()| std::fs::rename(&temp, &path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn writing_keeps_links_and_who_may_read() {
        let folder = std::env::temp_dir().join(format!("ligma-write-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (file, link) = (folder.join("file.json"), folder.join("link.json"));
        let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        super::write(&file, "1").unwrap();
        assert_eq!(mode(&file), 0o600);
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        super::write(&link, "2").unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!((std::fs::read_to_string(&file).unwrap().as_str(), mode(&file)), ("2", 0o640));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
