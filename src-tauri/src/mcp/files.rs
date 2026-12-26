//! `open_file`: files that aren't in a tab. The user is asked for each one,
//! by the name Figma has for it rather than one the agent gives, and it
//! opens in a tab behind the one they're on. A new file is the agent's to
//! fill, so making one allows edits in it too, as "Don't ask again" does

use std::collections::HashMap;
use std::sync::{mpsc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{AppHandle, Webview};

use super::tasks::{client_title, tidy, Caller, PATIENCE};

/// How long a no stands, so an agent that asks again doesn't ask the user
const DECLINED_FOR: Duration = Duration::from_secs(60);

/// Longest wait for Figma to say what a file is
const FIGMA_TIMEOUT: Duration = Duration::from_secs(15);

/// Asks Figma about a file, or for a new one, with the user's session, in
/// any page of Figma's that's loaded. As the home page does (dist/home.html)
const FIGMA_JS: &str = r##"(async ({ key, name, make }) => {
  const api = async (path, json) => {
    const answer = await fetch(path, {
      method: json ? "POST" : "GET",
      credentials: "include",
      headers: { Accept: "application/json", "X-Csrf-Bypass": "yes", ...(json ? { "Content-Type": "application/json" } : {}) },
      body: json && JSON.stringify(json),
    });
    const body = await answer.json().catch(() => null);
    if (!answer.ok || body?.error === true) throw Object.assign(new Error(body?.message || `Figma answered ${answer.status}`), { status: answer.status });
    return body?.meta ?? body;
  };
  const PATHS = { design: "design", whiteboard: "board", slides: "slides", cooper: "buzz", sites: "site", figmake: "make", figspec: "spec" };
  const said = (file) => ({ key: file.key, name: file.name, editor: PATHS[file.editor_type] ?? "design" });
  const recent = async () => (await api("/api/recent_files")).recent_files ?? [];
  try {
    if (make) {
      const drafts = new Set(((await api("/api/user/state")).team_users ?? []).map((one) => one.drafts_folder_id).filter(Boolean));
      // Where the user last worked
      const folder = (await recent().catch(() => [])).find((file) => drafts.has(file.folder_id))?.folder_id ?? [...drafts][0];
      if (!folder) return { error: "Figma has no drafts folder for the user" };
      const made = await api("/api/files/create", { folder_id: folder, editor_type: make, name });
      return said(made.fig_file ?? made);
    }
    if (key) return said(await api(`/api/files/${key}`));
    const wanted = name.toLowerCase();
    const files = (await recent()).filter((file) => !file.trashed_at);
    const exact = files.filter((file) => file.name.toLowerCase() === wanted);
    const found = exact.length ? exact : files.filter((file) => file.name.toLowerCase().includes(wanted));
    if (found.length === 1) return said(found[0]);
    return { error: found.length ? "More than one of the user's recent files is named like that. Ask them for its link." : "None of the user's recent files is named that. Ask them for its link." };
  } catch (error) {
    if ([401, 403, 404].includes(error?.status)) return { error: "Figma has no such file for the user's account, or they can't open it" };
    return { error: `Figma didn't answer: ${error?.message ?? error}` };
  }
})"##;

struct Asked {
    /// None until the user answers
    allowed: Option<bool>,
    /// Allowed, and opened or being made
    done: Option<Result<Value, String>>,
    at: Instant,
}

/// What the user was asked, by what the agent wants
fn asked() -> &'static (Mutex<HashMap<String, Asked>>, Condvar) {
    static ASKED: OnceLock<(Mutex<HashMap<String, Asked>>, Condvar)> = OnceLock::new();
    ASKED.get_or_init(Default::default)
}

/// `FIGMA_JS`'s answer to `args`
fn figma(app: &AppHandle, args: &Value) -> Result<Value, String> {
    let page = crate::tabs::scriptable_tabs(app).into_iter().find(|webview| webview.url().is_ok_and(|url| url.host_str() == Some("www.figma.com")));
    let page = page.ok_or("Ligma has no page of Figma's loaded. Ask the user to open the file in a tab.")?;
    let id = super::tasks::random_id();
    let start = format!("window.__ligmaFiles ??= {{}}; ({FIGMA_JS})({args}).then((said) => {{ window.__ligmaFiles[{id:?}] = said; }}); null");
    let take = format!("((said) => {{ if (said) delete window.__ligmaFiles[{id:?}]; return said ?? null; }})(window.__ligmaFiles?.[{id:?}])");
    eval(&page, &start);
    let until = Instant::now() + FIGMA_TIMEOUT;
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
        let Some(said) = eval(&page, &take).filter(|said| !said.is_null()) else { continue };
        return match said["error"].as_str() {
            Some(error) => Err(error.to_owned()),
            None => Ok(said),
        };
    }
    Err("Figma took too long to answer. Try again.".into())
}

fn eval(page: &Webview, script: &str) -> Option<Value> {
    let (send, receive) = mpsc::channel();
    page.eval_with_callback(script, move |result| {
        let _ = send.send(result);
    })
    .ok()?;
    serde_json::from_str(&receive.recv_timeout(Duration::from_secs(5)).ok()?).ok()
}

fn is_key(text: &str) -> bool {
    text.len() >= 20 && text.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Figma's name for each editor a file can be made in, and what people call
/// a file of it
fn kind(editor: &str) -> Option<(&'static str, &'static str)> {
    match editor {
        "design" => Some(("design", "design file")),
        "figjam" => Some(("whiteboard", "FigJam board")),
        "slides" => Some(("slides", "Slides deck")),
        "buzz" => Some(("cooper", "Buzz file")),
        _ => None,
    }
}

/// `open_file`
pub fn open(app: &AppHandle, caller: &Caller, wanted: &str, new: Option<&str>, name: &str) -> Result<Value, String> {
    let started = Instant::now();
    let client = client_title(caller.client.as_deref());
    let (id, title, message, args, button) = if let Some(new) = new {
        let (editor, called) = kind(new).ok_or("new can be design, figjam, slides or buzz")?;
        let name = tidy(name, 100);
        if name.is_empty() {
            return Err("A new file needs a name.".into());
        }
        (
            format!("new {new} {name}"),
            format!("{client} wants to make a {called}"),
            format!("“{name}” goes in your drafts, and {client} can edit it without asking"),
            json!({ "make": editor, "name": name }),
            "Make File",
        )
    } else {
        let wanted = wanted.trim();
        if wanted.is_empty() {
            return Err("Pass file, a link, key or name, or new and name to make one.".into());
        }
        let key = wanted.parse().ok().and_then(|url| crate::tabs::file_key(&url)).or_else(|| is_key(wanted).then(|| wanted.to_owned()));
        let file = figma(app, &if let Some(key) = &key { json!({ "key": key }) } else { json!({ "name": wanted }) })?;
        if !super::tools::readable(file["editor"].as_str().unwrap_or_default()) {
            return Err("Figma has no plugin API in that file's editor, so Ligma can't read it.".into());
        }
        if crate::tabs::file_tabs(app).iter().any(|open| file["key"] == open.key.as_str()) {
            return Ok(json!({ "status": "open", "key": file["key"], "name": file["name"] }));
        }
        let name = tidy(file["name"].as_str().unwrap_or_default(), 100);
        (
            file["key"].as_str().unwrap_or_default().to_owned(),
            format!("{client} wants to open a file"),
            format!("It can read “{name}” once it's open in a tab, and asks there before it edits"),
            file,
            "Open File",
        )
    };
    let (state, answered) = asked();
    let mut waiting = state.lock().unwrap();
    waiting.retain(|_, asked| asked.allowed != Some(false) || asked.at.elapsed() < DECLINED_FOR);
    if !waiting.contains_key(&id) {
        if waiting.values().any(|asked| asked.allowed.is_none()) {
            return Err("Ligma is asking the user about another file. Try again once they've answered.".into());
        }
        waiting.insert(id.clone(), Asked { allowed: None, done: None, at: Instant::now() });
        let (app, id) = (app.clone(), id.clone());
        crate::tabs::ask_attention(&app);
        crate::prompt::show_unasked(&app.clone(), &title, message, &["Don't Allow", button], move |choice| {
            // Off the main thread, which opening waits for
            std::thread::spawn(move || answer(&app, &id, &args, choice == Some(1)));
        });
    }
    loop {
        let Some(found) = waiting.get(&id) else { return Err("Ligma lost track of that. Try again.".into()) };
        if let Some(done) = found.done.clone() {
            waiting.remove(&id);
            return done;
        }
        if found.allowed == Some(false) {
            return Ok(json!({ "status": "declined", "next": "The user said no. Ask them what they'd like instead." }));
        }
        let left = PATIENCE.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Ok(json!({ "status": "waiting", "next": "The user hasn't answered yet. Tell them Ligma is asking, then call open_file again with the same arguments." }));
        }
        waiting = answered.wait_timeout(waiting, left).unwrap().0;
    }
}

fn answer(app: &AppHandle, id: &str, args: &Value, allowed: bool) {
    let (state, answered) = asked();
    let settle = |allowed: bool, done: Option<Result<Value, String>>| {
        if let Some(asked) = state.lock().unwrap().get_mut(id) {
            *asked = Asked { allowed: Some(allowed), done, at: Instant::now() };
        }
        answered.notify_all();
    };
    if !allowed {
        return settle(false, None);
    }
    let new = args["make"].is_string();
    let opened = if new { figma(app, args) } else { Ok(args.clone()) }.and_then(|file| {
        let (key, editor) = (file["key"].as_str().unwrap_or_default(), file["editor"].as_str().unwrap_or("design"));
        let url = format!("https://www.figma.com/{editor}/{key}").parse().map_err(|_| "Figma gave no link to the file")?;
        if new {
            super::tasks::trust(app, key);
        }
        crate::tabs::open_behind(app, url, file["name"].as_str().unwrap_or_default()).map_err(|error| format!("Ligma couldn't open it: {error}"))?;
        Ok(json!({
            "status": "open", "key": key, "name": file["name"],
            "next": if new { "It's empty. Propose a task for it, which the user has allowed already unless it deletes." } else { "Read it with get_file." },
        }))
    });
    settle(true, Some(opened));
}
