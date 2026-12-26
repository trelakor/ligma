//! Ligma's own MCP server, which will take the place of Figwright's (see
//! mcp_bridge.rs). Being built: nothing sets it up in AI tools yet. By
//! hand: `claude mcp add ligma -- <path to Ligma> mcp`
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
//! call in the tab with `page.js`
//!
//! Changing a file needs the user's approval, once per task, and can be
//! undone after (`tasks.rs`, with `edit.js` and `card.js` in the
//! page). A file can have a guide too, rules of the user's that agents get
//! with it (`guides.rs`)

mod guides;
pub mod launcher;
mod page;
mod protocol;
mod socket;
mod tasks;
mod tools;

pub use guides::{open as open_guide, shows as shows_guide};
pub use tasks::CARD_JS;

/// Lets agents take screenshots of tabs that aren't shown
pub const FRAMES_JS: &str = include_str!("frames.js");

/// Call once tabs are restored, so the first call finds them
pub fn start(app: &tauri::AppHandle) {
    guides::start(app);
    tasks::start(app);
    socket::start(app);
}

/// A click on a card of card.js
pub fn on_signal(app: &tauri::AppHandle, url: &tauri::Url) {
    match url.path() {
        "/task" => tasks::on_signal(app, url),
        "/guide" => guides::on_signal(app, url),
        _ => {}
    }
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
