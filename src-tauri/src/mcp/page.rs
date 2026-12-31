//! Runs a tool in its file's tab with `page.js`, waking the tab if it's
//! asleep or frozen. The page's answer is polled for, as `eval` can't wait
//! for a promise

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tauri::AppHandle;

use crate::tabs::FileTab;

/// Longest wait for a file to be drawn, and for an answer. Together under
/// the minute some AI tools give a call
const LOADING_TIMEOUT: Duration = Duration::from_secs(35);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(20);

/// Drawing a large page takes long. It gets what's left of the minute
const DRAWN_TIMEOUT: Duration = Duration::from_secs(55);

/// Changes are waited for much longer, as giving up on them wouldn't undo
/// them. edit.js takes back what isn't done in time well before this, so
/// it's for a page that hangs
const STUCK: Duration = Duration::from_secs(10 * 60);

/// Figma makes its plugin API a moment after it draws the file
const API_TIMEOUT: Duration = Duration::from_secs(8);

fn script() -> &'static str {
    static SCRIPT: OnceLock<String> = OnceLock::new();
    SCRIPT.get_or_init(|| {
        let editing = include_str!("edit.js").replace("__LIBRARY__", include_str!("library.js")).replace("__MOTION__", include_str!("motion.js"));
        include_str!("page.js").replace("__FIND_HOST__", crate::plugins::FIND_HOST_JS).replace("__LIGMA__", include_str!("ligma.js")).replace("__EDITING__", &editing)
    })
}

/// What came of a script in a tab
enum Said {
    Answer(String),
    /// The page can't run it now, or is changing
    Nothing,
    /// It may have run, or still may, but didn't answer in time
    Unknown,
}

/// What `script` returns in tab `tab`, a string
fn eval(app: &AppHandle, tab: u32, script: &str) -> Said {
    let Some(webview) = crate::tabs::scriptable(app, tab) else { return Said::Nothing };
    let (send, receive) = mpsc::channel();
    let sent = webview.eval_with_callback(script, move |result| {
        let _ = send.send(result);
    });
    if sent.is_err() {
        return Said::Nothing;
    }
    match receive.recv_timeout(Duration::from_secs(10)) {
        Ok(result) => serde_json::from_str::<Option<String>>(&result).ok().flatten().map_or(Said::Nothing, Said::Answer),
        Err(_) => Said::Unknown,
    }
}

/// The result of `tool`, which only reads, in `file`, or why there's none
pub fn run(app: &AppHandle, file: &FileTab, tool: &str, args: &Value) -> Result<Value, String> {
    let _held = crate::tabs::hold(app, file.tab);
    let began = Instant::now();
    let id = start(app, file, tool, args, false)?;
    let until = match tool {
        "get_screenshot" | "export_nodes" => began + DRAWN_TIMEOUT,
        _ => Instant::now() + ANSWER_TIMEOUT,
    };
    answer(app, file, &id, until, false).unwrap_or_else(|| Err("That took too long. Ask for less at once: fewer layers, a lower depth or one page.".into()))
}

/// Changes `file` with `tool`, and returns what `settle` makes of how it
/// went, by `until`. `settle` runs once Figma is done with it even if that's
/// later, as the changes are made all the same. What it owns, such as the
/// file's turn, is kept until then
pub fn change<T: Send + 'static>(
    app: &AppHandle,
    file: &FileTab,
    tool: &'static str,
    args: Value,
    until: Instant,
    settle: impl FnOnce(Result<Value, String>) -> T + Send + 'static,
) -> Result<T, String> {
    let (send, receive) = mpsc::channel();
    let (app, file) = (app.clone(), file.clone());
    std::thread::spawn(move || {
        let held = crate::tabs::hold(&app, file.tab);
        let gone = || Err("Figma stopped answering, so some of this may have been done. Look at the file with get_nodes before going on.".into());
        let outcome = start(&app, &file, tool, &args, true).and_then(|id| answer(&app, &file, &id, Instant::now() + STUCK, true).unwrap_or_else(gone));
        drop(held);
        let _ = send.send(settle(outcome));
    });
    receive
        .recv_timeout(until.saturating_duration_since(Instant::now()))
        .map_err(|_| "Figma is still busy with this. It may be done in a moment, so look at the file with get_nodes before going on.".into())
}

/// Starts `tool` in `file` once its page can, and returns the call's id
fn start(app: &AppHandle, file: &FileTab, tool: &str, args: &Value, changes: bool) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = format!("agent-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    crate::tabs::wake_hidden(app, file.tab)?;
    let began = Instant::now();
    let loading_until = began + LOADING_TIMEOUT;
    // By the clock the page reads too
    let until = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default() + LOADING_TIMEOUT;
    let call = json!({ "id": id, "key": file.key, "tool": tool, "args": args, "canvas": super::on_canvas(), "until": until.as_millis() as u64 });
    let start = format!("window.__ligmaAgent?.start({call}) ?? \"missing\"");
    let mut unavailable_since = None;
    // It may have started, though the page didn't say so
    let mut unknown = false;
    loop {
        let mut said = eval(app, file.tab, &start);
        if matches!(&said, Said::Answer(said) if said == "missing") {
            if unknown && changes {
                return Err(RELOADED.into());
            }
            said = eval(app, file.tab, &format!("{}\n{start}", script()));
        }
        match said {
            Said::Answer(said) => {
                unknown = false;
                match said.as_str() {
                    "ok" => return Ok(id),
                    "unavailable" => {
                        if unavailable_since.get_or_insert_with(Instant::now).elapsed() > API_TIMEOUT {
                            return Err("AI tools can only use files the user can edit, and they can't edit this one, or another plugin is running in it.".into());
                        }
                    }
                    "closed" => {
                        return Err("Figma closed its plugin API in this tab. Ask the user to right-click the tab in Ligma, then Reload.".into());
                    }
                    "effects" => {
                        if let Some(webview) = crate::tabs::scriptable(app, file.tab) {
                            crate::effects::add(&webview, file.tab);
                        }
                        unavailable_since = None;
                    }
                    // Still loading
                    _ => unavailable_since = None,
                }
            }
            Said::Nothing => {
                unavailable_since = None;
                // The user may have put it to sleep or closed it since
                if crate::tabs::is_asleep(app, file.tab).ok_or(CLOSED)? {
                    crate::tabs::wake_hidden(app, file.tab)?;
                }
            }
            Said::Unknown => unknown = true,
        }
        // One that may have started has to say whether it did
        let over = if unknown && changes { began + STUCK } else { loading_until };
        if Instant::now() > over {
            return Err("This file is still loading in Ligma. Try again in a moment.".into());
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

const RELOADED: &str = "The file's tab reloaded before it answered, so some of this may have been done. Look at the file with get_nodes before going on.";
const CLOSED: &str = "That file's tab was closed";

/// What came of call `id`, or None if there's no answer by `until`
fn answer(app: &AppHandle, file: &FileTab, id: &str, until: Instant, changes: bool) -> Option<Result<Value, String>> {
    let take = format!("window.__ligmaAgent ? window.__ligmaAgent.take({}) : \"missing\"", json!(id));
    let mut wait = Duration::from_millis(5);
    while Instant::now() < until {
        std::thread::sleep(wait);
        wait = (wait * 2).min(Duration::from_millis(50));
        let Said::Answer(answer) = eval(app, file.tab, &take) else {
            match crate::tabs::is_asleep(app, file.tab) {
                Some(false) => continue,
                Some(true) => return Some(Err(if changes { RELOADED } else { "The file's tab went to sleep before it answered. Try again." }.into())),
                None => return Some(Err(CLOSED.into())),
            }
        };
        if answer == "missing" {
            return Some(Err(if changes { RELOADED } else { "The file's tab reloaded before it answered. Try again." }.into()));
        }
        if let Some(webview) = crate::tabs::scriptable(app, file.tab) {
            let _ = webview.eval(format!("window.__ligmaAgent?.done({})", json!(id)));
        }
        return Some(match serde_json::from_str::<Value>(&answer) {
            Ok(mut answer) => match answer["error"].as_str() {
                Some(error) => Err(error.to_owned()),
                None => Ok(answer["result"].take()),
            },
            Err(error) => Err(format!("The answer couldn't be read: {error}")),
        });
    }
    None
}
