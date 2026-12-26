//! Runs a tool in its file's tab with `page.js`, waking the tab if it's
//! asleep or frozen. The page's answer is polled for, as `eval` can't wait
//! for a promise

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::AppHandle;

use crate::tabs::FileTab;

/// Longest wait for a file to be drawn, and for an answer. Together under
/// the minute some AI tools give a call
const LOADING_TIMEOUT: Duration = Duration::from_secs(35);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(20);

/// Drawing a large page takes long. It gets what's left of the minute
const DRAWN_TIMEOUT: Duration = Duration::from_secs(55);

/// Longer for what changes the file, as giving up on it wouldn't undo it.
/// edit.js takes back what isn't done in time well before this
const CHANGE_TIMEOUT: Duration = Duration::from_secs(50);

/// Figma makes its plugin API a moment after it draws the file
const API_TIMEOUT: Duration = Duration::from_secs(8);

fn script() -> &'static str {
    static SCRIPT: OnceLock<String> = OnceLock::new();
    SCRIPT.get_or_init(|| {
        let editing = include_str!("edit.js").replace("__LIBRARY__", include_str!("library.js")).replace("__MOTION__", include_str!("motion.js"));
        include_str!("page.js").replace("__FIND_HOST__", crate::plugins::FIND_HOST_JS).replace("__EDITING__", &editing)
    })
}

/// What `script` returns in tab `tab`, a string, or None if it returned
/// none or the page can't run it now
fn eval(app: &AppHandle, tab: u32, script: &str) -> Option<String> {
    let webview = crate::tabs::scriptable(app, tab)?;
    let (send, receive) = mpsc::channel();
    webview
        .eval_with_callback(script, move |result| {
            let _ = send.send(result);
        })
        .ok()?;
    serde_json::from_str::<Option<String>>(&receive.recv_timeout(Duration::from_secs(10)).ok()?).ok()?
}

/// The result of `tool` in `file`, or why there's none
pub fn run(app: &AppHandle, file: &FileTab, tool: &str, args: &Value) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = format!("agent-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    crate::tabs::wake_hidden(app, file.tab)?;
    let call = json!({ "id": id, "key": file.key, "tool": tool, "args": args });
    let start = format!("window.__ligmaAgent?.start({call}) ?? \"missing\"");
    let began = Instant::now();
    let loading_until = began + LOADING_TIMEOUT;
    let mut unavailable_since = None;
    loop {
        let mut started = eval(app, file.tab, &start);
        if started.as_deref() == Some("missing") {
            started = eval(app, file.tab, &format!("{}\n{start}", script()));
        }
        match started.as_deref() {
            Some("ok") => break,
            Some("unavailable") => {
                if unavailable_since.get_or_insert_with(Instant::now).elapsed() > API_TIMEOUT {
                    return Err("AI tools can only use files the user can edit, and they can't edit this one, or another plugin is running in it.".into());
                }
            }
            Some("closed") => {
                return Err("Figma closed its plugin API in this tab. Ask the user to right-click the tab in Ligma, then Reload.".into());
            }
            // Still loading, or the page is changing, when nothing answers
            _ => unavailable_since = None,
        }
        if Instant::now() > loading_until {
            return Err("This file is still loading in Ligma. Try again in a moment.".into());
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let take = format!("window.__ligmaAgent ? window.__ligmaAgent.take({}) : \"missing\"", json!(id));
    let changes = matches!(tool, "edit" | "undo" | "keep");
    let deadline = match tool {
        _ if changes => Instant::now() + CHANGE_TIMEOUT,
        "get_screenshot" | "export_nodes" => began + DRAWN_TIMEOUT,
        _ => Instant::now() + ANSWER_TIMEOUT,
    };
    let mut wait = Duration::from_millis(5);
    while Instant::now() < deadline {
        std::thread::sleep(wait);
        wait = (wait * 2).min(Duration::from_millis(50));
        let Some(answer) = eval(app, file.tab, &take) else { continue };
        if answer == "missing" {
            return Err(if changes {
                "The file's tab reloaded before it answered, so some of this may have been done. Look at the file with get_nodes before going on."
            } else {
                "The file's tab reloaded before it answered. Try again."
            }
            .into());
        }
        let mut answer: Value = serde_json::from_str(&answer).map_err(|error| format!("The answer couldn't be read: {error}"))?;
        return match answer["error"].as_str() {
            Some(error) => Err(error.to_owned()),
            None => Ok(answer["result"].take()),
        };
    }
    if changes {
        return Err("Figma didn't answer in time, so some of this may have been done. Look at the file with get_nodes before going on.".into());
    }
    Err("That took too long. Ask for less at once: fewer layers, a lower depth or one page.".into())
}
