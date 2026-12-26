//! What AI tools may change, and what they did. An agent proposes a task,
//! naming the files, the layers in them and the kinds of change. The user
//! allows it once, on a card in any of its files, and the agent then works
//! freely within it. Anything beyond asks again. When it's done the user
//! keeps or undoes the changes, file by file
//!
//! It's all decided here rather than in the page. The page shows the cards
//! (`window.js`) and reports clicks through `on_signal`
//! with the file's `nonce`, which only Figma's own page is sent, so a
//! plugin's iframe can't allow anything
//!
//! No call waits long for the user, as AI tools give up on slow ones: after
//! `PATIENCE` it answers that they haven't decided, for the agent to ask
//! again with `check_task`
//!
//! Changes not kept or undone yet are saved with what's needed to undo
//! them, so they're still there after a restart

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::tabs::FileTab;

/// Longest a call waits for the user, from its start
pub(super) const PATIENCE: Duration = Duration::from_secs(25);

/// An allowed task nothing was done in for this long ends, so what the user
/// allowed doesn't stay open for hours
const IDLE: Duration = Duration::from_secs(10 * 60);

/// How often the cards are sent to the tabs, as pages reload
const PUSH_EVERY: Duration = Duration::from_secs(2);

/// Longest an edit may take in the page before it's taken back
const EDIT_TIME: Duration = Duration::from_secs(15);

/// How long a page that's loading has to open the window it was asked to
const OPENING: Duration = Duration::from_secs(30);

/// Settled tasks remembered, for agents that ask about them
const REMEMBERED: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Add,
    Change,
    Delete,
}

/// A layer or page, and what may be done in it
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Area {
    id: String,
    name: String,
    #[serde(rename = "type")]
    node_type: String,
    #[serde(default)]
    kinds: Vec<Kind>,
}

/// Something the user has to answer about a file, beyond the task itself
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Ask {
    outside: Vec<Area>,
    /// Layers to delete at once, many counting those in them
    deletes: Vec<Area>,
    count: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Settled {
    Kept,
    Undone,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TaskFile {
    key: String,
    name: String,
    nonce: String,
    areas: Vec<Area>,
    #[serde(skip)]
    ask: Option<Ask>,
    /// Layers the task made, which it may do anything with
    created: Vec<String>,
    /// How to undo each edit, for edit.js
    journal: Vec<Value>,
    added: Vec<Value>,
    changed: Vec<Value>,
    removed: Vec<Value>,
    /// Layers the user agreed to delete with many others, and how many went
    /// without asking since
    deletes: Vec<String>,
    deleted: u64,
    settled: Option<Settled>,
    /// Being kept or undone now
    #[serde(skip)]
    settling: bool,
    #[serde(skip)]
    error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Asking,
    Working,
    Declined,
    /// By the agent, the user, or as the agent went away
    Ended,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Task {
    id: String,
    client: String,
    goal: String,
    kinds: Vec<Kind>,
    phase: Phase,
    files: Vec<TaskFile>,
    summary: String,
    /// The user ended it
    stopped: bool,
    /// What the user wrote on the card, until the agent has read it
    note: Option<String>,
    /// The last thing asked beyond the task was declined, until the agent
    /// has read it
    #[serde(skip)]
    refused: bool,
    /// The launcher's connection, whose end ends the task
    #[serde(skip)]
    connection: u64,
    #[serde(skip)]
    used: Option<Instant>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// Oldest first
    tasks: Vec<Task>,
    /// Keys of files AI tools may add to and change without asking
    trusted: HashSet<String>,
    /// Whether anything was ever to show, so tabs get nothing until then
    #[serde(skip)]
    used: bool,
    /// The file whose window was opened from its tab's menu, with an id for
    /// each time
    #[serde(skip)]
    opening: Option<(String, String, Instant)>,
}

/// Who makes a call
pub struct Caller {
    pub client: Option<String>,
    pub connection: u64,
}

fn shared() -> &'static (Mutex<State>, Condvar) {
    static STATE: OnceLock<(Mutex<State>, Condvar)> = OnceLock::new();
    STATE.get_or_init(Default::default)
}

fn lock() -> MutexGuard<'static, State> {
    shared().0.lock().unwrap()
}

/// 128 random bits, from the hasher keys the system seeds
pub(super) fn random_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64;
    let part = || {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(nanos);
        hasher.finish()
    };
    format!("{:016x}{:016x}", part(), part())
}

/// `text` on one line, without control characters, cut to `most`
pub(super) fn tidy(text: &str, most: usize) -> String {
    let words: Vec<&str> = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|word| !word.is_empty()).collect();
    let text = words.join(" ");
    if text.chars().count() <= most {
        return text;
    }
    format!("{}…", text.chars().take(most).collect::<String>().trim_end())
}

/// "claude-code" as "Claude Code". Names already written for people stay
pub(super) fn client_title(client: Option<&str>) -> String {
    let name = tidy(client.unwrap_or_default(), 40);
    if name.is_empty() {
        return "An AI tool".into();
    }
    // Claude Code names itself after how it was started, as "cli" from a
    // terminal or an app that runs it, or "sdk-ts" and the like
    if matches!(name.to_lowercase().as_str(), "cli" | "sdk-cli" | "sdk-ts" | "sdk-py" | "claude-vscode") {
        return "Claude Code".into();
    }
    if name.contains(char::is_uppercase) || name.contains(' ') {
        return name;
    }
    let capital = |word: &str| {
        let mut letters = word.chars();
        letters.next().map(|first| first.to_uppercase().chain(letters).collect::<String>()).unwrap_or_default()
    };
    name.split(['-', '_']).filter(|word| !word.is_empty()).map(capital).collect::<Vec<_>>().join(" ")
}

impl TaskFile {
    fn has_changes(&self) -> bool {
        !self.journal.is_empty()
    }

    fn open(&self) -> bool {
        self.has_changes() && self.settled.is_none()
    }

    /// Adds what the user allowed to what the task may do
    fn allow(&mut self, ask: Ask) {
        for area in ask.outside {
            match self.areas.iter_mut().find(|known| known.id == area.id) {
                Some(known) => known.kinds.extend(area.kinds),
                None => self.areas.push(area),
            }
        }
        if !ask.deletes.is_empty() {
            self.deletes.extend(ask.deletes.into_iter().map(|area| area.id));
            self.deleted = 0;
        }
    }

    fn record(&mut self, mut result: Value) {
        let mut take = |field: &str| match result[field].take() {
            Value::Array(items) => items,
            _ => Vec::new(),
        };
        let gone: HashSet<String> = take("gone").iter().filter_map(|id| id.as_str().map(str::to_owned)).collect();
        for (list, items) in [(&mut self.added, take("added")), (&mut self.changed, take("changed")), (&mut self.removed, take("removed"))] {
            for item in items {
                if !list.iter().any(|known| known["id"] == item["id"]) {
                    list.push(item);
                }
            }
        }
        let is_gone = |item: &Value| item["id"].as_str().is_some_and(|id| gone.contains(id));
        self.added.retain(|item| !is_gone(item));
        let removed = &self.removed;
        self.changed.retain(|item| !removed.iter().any(|one| one["id"] == item["id"]));
        self.created.extend(take("made").iter().filter_map(|id| id.as_str().map(str::to_owned)));
        self.deleted += result["removedCount"].as_u64().unwrap_or(0);
        self.journal.push(result["journal"].take());
    }
}

impl Task {
    fn live(&self) -> bool {
        matches!(self.phase, Phase::Asking | Phase::Working)
    }

    /// Whether the user still has something to see or do
    fn matters(&self) -> bool {
        self.live() || self.files.iter().any(TaskFile::open)
    }

    fn end(&mut self) {
        if self.live() {
            self.phase = Phase::Ended;
        }
        for file in &mut self.files {
            file.ask = None;
        }
    }

    /// Where the task stands, for the agent
    fn report(&mut self) -> Value {
        self.used = Some(Instant::now());
        let asking = self.files.iter().any(|file| file.ask.is_some());
        let (status, next) = match self.phase {
            Phase::Asking => (
                "waiting",
                "The user hasn't answered yet. Tell them Ligma is asking in the file's tab, then call check_task. Don't propose it again.",
            ),
            Phase::Declined => ("declined", "The user said no. Do what their note says, or ask them what they'd like instead."),
            Phase::Working if asking => (
                "waiting",
                "That change goes beyond what the user allowed, so it wasn't made and Ligma is asking them. Call check_task, then send the edit again once it's allowed.",
            ),
            Phase::Working if self.refused => ("declined_change", "The user didn't allow that change. The rest of the task is still allowed."),
            Phase::Working => ("allowed", "Make the changes with edit, then call finish_task."),
            Phase::Ended if self.stopped => ("stopped", "The user stopped this task. Don't carry on with it unless they ask."),
            Phase::Ended => ("ended", "This task is over. Propose another for more changes."),
        };
        let mut out = json!({ "task": self.id, "status": status, "next": next });
        self.refused = false;
        if let Some(note) = self.note.take() {
            out["userNote"] = json!(note);
        }
        let settled: Vec<Value> = self
            .files
            .iter()
            .filter(|file| file.has_changes())
            .map(|file| {
                let review = match file.settled {
                    Some(Settled::Kept) => "kept",
                    Some(Settled::Undone) => "undone",
                    None => "not reviewed yet",
                };
                json!({ "file": file.key, "added": file.added.len(), "changed": file.changed.len(), "removed": file.removed.len(), "review": review })
            })
            .collect();
        if !settled.is_empty() {
            out["files"] = json!(settled);
        }
        out
    }

    /// Whether the user has yet to answer something
    fn waiting(&self) -> bool {
        self.phase == Phase::Asking || (self.live() && self.files.iter().any(|file| file.ask.is_some()))
    }

    /// What the task's card in `file` is for, if it has one there
    fn phase_in(&self, file: &TaskFile) -> Option<&'static str> {
        match self.phase {
            Phase::Asking => Some("asking"),
            Phase::Working if file.ask.is_some() => Some("asking"),
            Phase::Working => Some("working"),
            _ if file.open() => Some("review"),
            _ => None,
        }
    }

    fn card(&self, file: &TaskFile) -> Option<Value> {
        let phase = self.phase_in(file)?;
        let others: Vec<&str> = self.files.iter().filter(|other| other.key != file.key).map(|other| other.name.as_str()).collect();
        let mut card = json!({
            "task": self.id, "nonce": file.nonce, "client": self.client, "goal": self.goal, "phase": phase,
            "added": file.added, "changed": file.changed, "removed": file.removed,
            "summary": self.summary, "stopped": self.stopped, "settling": file.settling, "error": file.error,
        });
        if phase == "asking" {
            card["ask"] = match &file.ask {
                Some(ask) => json!({ "more": true, "areas": ask.outside, "deletes": ask.deletes, "count": ask.count }),
                None => json!({ "more": false, "areas": file.areas, "deletes": [], "count": 0, "kinds": self.kinds, "others": others }),
            };
        }
        Some(card)
    }
}

impl State {
    fn task(&mut self, id: &str) -> Result<&mut Task, String> {
        let task = self.tasks.iter_mut().find(|task| task.id == id);
        task.ok_or_else(|| "There's no such task. Propose one with propose_task.".into())
    }

    /// Forgets the oldest settled tasks past `REMEMBERED`
    fn prune(&mut self) {
        let mut over = self.tasks.iter().filter(|task| !task.matters()).count().saturating_sub(REMEMBERED);
        self.tasks.retain(|task| {
            let forget = over > 0 && !task.matters();
            over -= usize::from(forget);
            !forget
        });
    }

    /// Whether `ask` needs no answer, as the file is trusted. Deleting
    /// always asks
    fn trusts(&self, key: &str, kinds: &[Kind], deletes: bool) -> bool {
        self.trusted.contains(key) && !deletes && !kinds.contains(&Kind::Delete)
    }

    fn answer(&mut self, answer: &Answer) -> Option<Job> {
        let task = self.tasks.iter_mut().find(|task| task.id == answer.task)?;
        let at = task.files.iter().position(|file| file.nonce == answer.nonce)?;
        let note = Some(tidy(&answer.note, 500)).filter(|note| !note.is_empty());
        match answer.action.as_str() {
            "allow" | "always" if task.live() => {
                if answer.action == "always" {
                    self.trusted.insert(task.files[at].key.clone());
                }
                match task.files[at].ask.take() {
                    Some(ask) => task.files[at].allow(ask),
                    None => task.phase = Phase::Working,
                }
                task.refused = false;
                task.note = note;
                task.used = Some(Instant::now());
            }
            "decline" if task.live() => {
                if task.files[at].ask.take().is_some() {
                    task.refused = true;
                } else if task.phase == Phase::Asking {
                    task.phase = Phase::Declined;
                } else {
                    return None;
                }
                task.note = note;
            }
            "stop" if task.live() => {
                task.stopped = true;
                task.end();
            }
            "keep" | "undo" if !task.live() && task.files[at].open() && !task.files[at].settling => {
                let undo = answer.action == "undo";
                let file = &mut task.files[at];
                file.settling = true;
                file.error = None;
                return Some(Job {
                    task: task.id.clone(),
                    key: file.key.clone(),
                    undo,
                    args: if undo {
                        json!({ "journal": file.journal, "client": task.client })
                    } else {
                        json!({ "ids": file.removed.iter().map(|item| &item["id"]).collect::<Vec<_>>() })
                    },
                });
            }
            _ => return None,
        }
        None
    }
}

/// A click on a card
struct Answer {
    task: String,
    nonce: String,
    action: String,
    note: String,
}

/// Keeping or undoing a file's changes, which the page does
struct Job {
    task: String,
    key: String,
    undo: bool,
    args: Value,
}

// --- The tools ---

pub(super) fn words(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(|item| item.as_str().map(str::to_owned)).collect()
}

/// `propose_task`, with each file's tab and the layers to work in
pub fn propose(app: &AppHandle, caller: &Caller, args: &Value, files: &[(&FileTab, Vec<String>)]) -> Result<Value, String> {
    let started = Instant::now();
    let kinds: Vec<Kind> = serde_json::from_value(args["kinds"].clone()).map_err(|error| error.to_string())?;
    let goal = tidy(args["goal"].as_str().unwrap_or_default(), 200);
    if goal.is_empty() || kinds.is_empty() || files.is_empty() {
        return Err("A task needs a goal, at least one file and at least one of kinds.".into());
    }
    let mut task_files: Vec<TaskFile> = Vec::new();
    for (file, ids) in files {
        if task_files.iter().any(|known| known.key == file.key) {
            return Err(format!("{} is listed twice. Put all its areas in one entry.", file.name));
        }
        // Their names come from the file, not from the agent
        let mut found = super::page::run(app, file, "areas", &json!({ "ids": ids }))?;
        let mut areas: Vec<Area> = serde_json::from_value(found["areas"].take()).map_err(|error| error.to_string())?;
        for area in &mut areas {
            area.kinds = kinds.clone();
        }
        task_files.push(TaskFile {
            key: file.key.clone(),
            name: file.name.clone(),
            nonce: random_id(),
            areas,
            ask: None,
            created: Vec::new(),
            journal: Vec::new(),
            added: Vec::new(),
            changed: Vec::new(),
            removed: Vec::new(),
            deletes: Vec::new(),
            deleted: 0,
            settled: None,
            settling: false,
            error: None,
        });
    }
    let id = random_id();
    {
        let mut state = lock();
        let trusted = task_files.iter().all(|file| state.trusts(&file.key, &kinds, false));
        state.used = true;
        state.prune();
        state.tasks.push(Task {
            id: id.clone(),
            client: client_title(caller.client.as_deref()),
            goal,
            kinds,
            phase: if trusted { Phase::Working } else { Phase::Asking },
            files: task_files,
            summary: String::new(),
            stopped: false,
            note: None,
            refused: false,
            connection: caller.connection,
            used: Some(Instant::now()),
        });
    }
    changed(app);
    if lock().task(&id)?.waiting() {
        crate::tabs::ask_attention(app);
    }
    wait(&id, started)
}

/// `check_task`
pub fn check(id: &str) -> Result<Value, String> {
    wait(id, Instant::now())
}

/// Where task `id` stands once the user has answered, or `PATIENCE` after
/// `started`
fn wait(id: &str, started: Instant) -> Result<Value, String> {
    let (state, answered) = shared();
    let mut state = state.lock().unwrap();
    loop {
        let task = state.task(id)?;
        let left = PATIENCE.saturating_sub(started.elapsed());
        if !task.waiting() || left.is_zero() {
            return Ok(task.report());
        }
        // The agent is there, so the task isn't idle
        task.used = Some(Instant::now());
        state = answered.wait_timeout(state, left).unwrap().0;
    }
}

/// Edits and undoing in file `key` take turns
fn turns(key: &str) -> Arc<Mutex<()>> {
    static TURNS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    TURNS.get_or_init(Mutex::default).lock().unwrap().entry(key.to_owned()).or_default().clone()
}

/// `edit`
pub fn edit(app: &AppHandle, id: &str, file: &FileTab, changes: &Value) -> Result<Value, String> {
    let started = Instant::now();
    loop {
        let turn = turns(&file.key);
        let needs = {
            let _turn = turn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut args = {
                let mut state = lock();
                let task = state.task(id)?;
                if task.phase != Phase::Working || task.waiting() {
                    return Ok(task.report());
                }
                task.used = Some(Instant::now());
                let found = task.files.iter().find(|one| one.key == file.key);
                let file = found.ok_or("This file isn't in the task. Propose another task for it.")?;
                json!({ "scope": file.areas, "created": file.created, "deletes": file.deletes, "deleted": file.deleted, "client": task.client })
            };
            args["changes"] = changes.clone();
            // By the clock the page reads too
            let until = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default() + EDIT_TIME;
            args["deadline"] = json!(until.as_millis() as u64);
            let mut result = super::page::run(app, file, "edit", &args)?;
            match result["needs"].take() {
                Value::Null => {
                    let answer = json!({ "created": result["created"], "changed": result["changed"], "deleted": result["removed"] });
                    {
                        let mut state = lock();
                        let task = state.task(id)?;
                        task.used = Some(Instant::now());
                        // Also if the user stopped it meanwhile, to undo it
                        if let Some(file) = task.files.iter_mut().find(|one| one.key == file.key) {
                            file.record(result);
                        }
                    }
                    save(app);
                    changed(app);
                    return Ok(answer);
                }
                needs => needs,
            }
        };
        let ask = Ask {
            outside: serde_json::from_value(needs["outside"].clone()).unwrap_or_default(),
            deletes: serde_json::from_value(needs["deletes"].clone()).unwrap_or_default(),
            count: needs["count"].as_u64().unwrap_or(0),
        };
        let trusted = {
            let mut state = lock();
            let kinds: Vec<Kind> = ask.outside.iter().flat_map(|area| area.kinds.clone()).collect();
            let trusted = state.trusts(&file.key, &kinds, !ask.deletes.is_empty());
            let task = state.task(id)?;
            // Stopped, or another edit asks something already
            if task.phase != Phase::Working || task.waiting() {
                return Ok(task.report());
            }
            let Some(found) = task.files.iter_mut().find(|one| one.key == file.key) else { continue };
            if trusted {
                found.allow(ask);
            } else {
                found.ask = Some(ask);
            }
            trusted
        };
        if trusted {
            continue;
        }
        changed(app);
        crate::tabs::ask_attention(app);
        // Goes ahead by itself if the user is quick
        let report = wait(id, started)?;
        if report["status"] != "allowed" || started.elapsed() > PATIENCE {
            return Ok(report);
        }
    }
}

/// `finish_task`
pub fn finish(app: &AppHandle, id: &str, summary: &str) -> Result<Value, String> {
    let report = {
        let mut state = lock();
        let task = state.task(id)?;
        if task.live() {
            task.summary = tidy(summary, 400);
            task.end();
        }
        let mut report = task.report();
        if task.matters() {
            report["next"] = json!("The user can now keep or undo the changes in Ligma. Tell them what you did.");
        }
        report
    };
    save(app);
    changed(app);
    Ok(report)
}

/// The launcher on `connection` is gone, and its agent with it
pub fn disconnected(app: &AppHandle, connection: u64) {
    let ended = {
        let mut state = lock();
        let mut ended = false;
        for task in state.tasks.iter_mut().filter(|task| task.live() && task.connection == connection) {
            task.end();
            ended = true;
        }
        ended
    };
    if ended {
        save(app);
        changed(app);
    }
}

// --- The cards ---

/// A click on a task's card, on Ask again, or on another file. `url` is
/// what `window.js` loads
pub fn on_signal(app: &AppHandle, url: &tauri::Url) {
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let field = |name: &str| query.get(name).cloned().unwrap_or_default();
    let answer = Answer { task: field("task"), nonce: field("nonce"), action: field("action"), note: field("note") };
    let app = app.clone();
    // Not from within the webview's own callback
    std::thread::spawn(move || {
        // Only takes a permission back, so it needs no nonce
        if answer.action == "ask-again" {
            lock().trusted.remove(&answer.task);
        }
        // Only files the window lists, and it changes nothing, so no nonce
        // either
        if answer.action == "show" && lock().tasks.iter().any(|task| task.files.iter().any(|file| file.key == answer.task && task.phase_in(file).is_some())) {
            if let Some(file) = crate::tabs::file_tabs(&app).iter().find(|file| file.key == answer.task) {
                let _ = crate::tabs::select(&app, file.tab);
            }
            return;
        }
        let job = lock().answer(&answer);
        save(&app);
        changed(&app);
        if let Some(job) = job {
            settle(&app, &job);
            save(&app);
            changed(&app);
        }
    });
}

fn settle(app: &AppHandle, job: &Job) {
    let turn = turns(&job.key);
    let _turn = turn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let files = crate::tabs::file_tabs(app);
    let outcome = match files.iter().find(|file| file.key == job.key) {
        Some(file) => super::page::run(app, file, if job.undo { "undo" } else { "keep" }, &job.args),
        None => Err("The file isn't open anymore".into()),
    };
    let mut state = lock();
    let Ok(task) = state.task(&job.task) else { return };
    let Some(file) = task.files.iter_mut().find(|file| file.key == job.key) else { return };
    file.settling = false;
    match outcome {
        Ok(_) => {
            file.settled = Some(if job.undo { Settled::Undone } else { Settled::Kept });
            // Nothing needs it anymore, and it's large. One entry stays to
            // tell it had changes
            file.journal = vec![Value::Null];
        }
        Err(error) => {
            log::warn!("Ligma MCP: couldn't settle a task: {error}");
            file.error = Some(if job.undo { "Couldn't undo. Try again." } else { "Couldn't finish. Try again." }.into());
        }
    }
}

/// Tells waiting calls and the tabs that something changed
fn changed(app: &AppHandle) {
    shared().1.notify_all();
    push(app);
}

/// Lets AI tools add to and change file `key` without asking
pub(super) fn trust(app: &AppHandle, key: &str) {
    lock().trusted.insert(key.to_owned());
    save(app);
}

/// Opens the window in file `key`, once its page can
pub fn open(app: &AppHandle, key: &str) {
    lock().opening = Some((key.to_owned(), random_id(), Instant::now()));
    push(app);
}

/// Sends each open file what its window shows, and the tab bar which files
/// ask
pub(super) fn push(app: &AppHandle) {
    let on = super::enabled();
    let files = crate::tabs::editor_files(app);
    let (sent, asking) = {
        let mut state = lock();
        if state.opening.as_ref().is_some_and(|(_, _, at)| at.elapsed() > OPENING) {
            state.opening = None;
        }
        state.used |= state.opening.is_some() || super::guides::offered();
        if !state.used {
            return;
        }
        // Each file's cards, the oldest first
        let cards: Vec<(&Task, &TaskFile, &str)> = state
            .tasks
            .iter()
            .flat_map(|task| task.files.iter().filter_map(move |file| Some((task, file, task.phase_in(file)?))))
            .collect();
        let sent: Vec<(u32, Value)> = files
            .iter()
            .map(|open| {
                let own: Vec<Value> = cards.iter().filter(|(_, file, _)| file.key == open.key).filter_map(|(task, file, _)| task.card(file)).collect();
                let others = files.iter().filter(|other| other.key != open.key).filter_map(|other| {
                    let phases = cards.iter().filter(|(_, file, _)| file.key == other.key).map(|&(_, _, phase)| phase);
                    // What needs the user first
                    let phase = phases.min_by_key(|phase| ["asking", "review", "working"].iter().position(|one| one == phase))?;
                    Some(json!({ "key": other.key, "name": other.name, "phase": phase }))
                });
                let opening = state.opening.as_ref().filter(|(key, ..)| *key == open.key).map(|(_, id, _)| id);
                (
                    open.tab,
                    json!({
                        "on": on, "key": open.key, "trusted": state.trusted.contains(&open.key), "cards": own, "others": others.collect::<Vec<_>>(),
                        "guide": super::guides::card(&open.key), "open": opening,
                    }),
                )
            })
            .collect();
        let asking: HashSet<String> = cards.iter().filter(|(.., phase)| *phase == "asking").map(|(_, file, _)| file.key.clone()).collect();
        (sent, asking)
    };
    for (tab, shown) in sent {
        if let Some(webview) = crate::tabs::scriptable(app, tab) {
            let _ = webview.eval(format!("window.__ligmaMcpTasks?.({shown})"));
        }
    }
    crate::tabs::set_asking(app, &asking);
}

/// Loads what wasn't kept or undone, and keeps the tabs up to date
pub fn start(app: &AppHandle) {
    if let Some(mut saved) = path(app).and_then(|path| std::fs::read(path).ok()).and_then(|json| serde_json::from_slice::<State>(&json).ok()) {
        for task in &mut saved.tasks {
            // Its agent's connection is gone
            task.end();
        }
        saved.used = !saved.tasks.is_empty() || !saved.trusted.is_empty();
        *lock() = saved;
    }
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(PUSH_EVERY);
        let ended = {
            let mut state = lock();
            let idle = |task: &&mut Task| task.phase == Phase::Working && !task.waiting() && task.used.is_none_or(|used| used.elapsed() > IDLE);
            state.tasks.iter_mut().filter(idle).map(Task::end).count()
        };
        if ended > 0 {
            save(&app);
            shared().1.notify_all();
        }
        push(&app);
        super::push_sidebar(&app);
    });
}

fn path(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_config_dir().ok()?.join("mcp-tasks.json"))
}

/// Saves the trusted files and the tasks with changes to review
fn save(app: &AppHandle) {
    // One at a time, and each with the state as it is by then
    static SAVING: Mutex<()> = Mutex::new(());
    let _saving = SAVING.lock().unwrap();
    let Some(path) = path(app) else { return };
    let json = {
        let state = lock();
        let open: Vec<&Task> = state.tasks.iter().filter(|task| task.files.iter().any(TaskFile::open)).collect();
        json!({ "tasks": open, "trusted": state.trusted }).to_string()
    };
    if let Err(error) = super::write(&path, &json) {
        log::warn!("Ligma MCP: couldn't save the tasks: {error}");
    }
}

/// The layer ids in `value`, an entry of `propose_task`'s files
pub fn area_ids(value: &Value) -> Vec<String> {
    words(&value["areas"])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(id: &str, kinds: &[Kind]) -> Area {
        Area { id: id.into(), name: id.into(), node_type: "FRAME".into(), kinds: kinds.to_vec() }
    }

    fn file(key: &str) -> TaskFile {
        serde_json::from_value(json!({
            "key": key, "name": key, "nonce": format!("nonce-{key}"), "areas": [], "created": [], "journal": [],
            "added": [], "changed": [], "removed": [], "deletes": [], "deleted": 0, "settled": null,
        }))
        .unwrap()
    }

    fn state(phase: Phase, keys: &[&str]) -> State {
        let task = Task {
            id: "t".into(),
            client: "Claude Code".into(),
            goal: "Goal".into(),
            kinds: vec![Kind::Change],
            phase,
            files: keys.iter().map(|key| file(key)).collect(),
            summary: String::new(),
            stopped: false,
            note: None,
            refused: false,
            connection: 1,
            used: None,
        };
        State { tasks: vec![task], ..State::default() }
    }

    fn click(state: &mut State, key: &str, action: &str, note: &str) -> Option<Job> {
        state.answer(&Answer { task: "t".into(), nonce: format!("nonce-{key}"), action: action.into(), note: note.into() })
    }

    fn edited(ids: [&str; 3]) -> Value {
        let item = |id: &str| json!([{ "id": id, "name": id, "type": "FRAME" }]);
        json!({
            "journal": { "made": [ids[0]] }, "added": item(ids[0]), "changed": item(ids[1]), "removed": item(ids[2]),
            "removedCount": 3, "made": [ids[0]], "gone": [],
        })
    }

    #[test]
    fn one_answer_allows_every_file() {
        let mut state = state(Phase::Asking, &["a", "b"]);
        assert_eq!(state.tasks[0].report()["status"], "waiting");
        assert!(state.tasks[0].card(&state.tasks[0].files[1]).unwrap()["ask"]["others"] == json!(["a"]));
        click(&mut state, "b", "allow", "  mind the\n header ");
        let report = state.tasks[0].report();
        assert_eq!((&report["status"], &report["userNote"]), (&json!("allowed"), &json!("mind the header")));
        assert!(state.tasks[0].report().get("userNote").is_none());
        assert!(state.trusted.is_empty());
    }

    #[test]
    fn needs_the_nonce() {
        let mut state = state(Phase::Asking, &["a"]);
        click(&mut state, "forged", "allow", "");
        assert_eq!(state.tasks[0].phase, Phase::Asking);
    }

    #[test]
    fn declining_ends_the_task_but_not_for_a_further_ask() {
        let mut declined = state(Phase::Asking, &["a"]);
        click(&mut declined, "a", "decline", "");
        assert_eq!(declined.tasks[0].report()["status"], "declined");
        click(&mut declined, "a", "allow", "");
        assert_eq!(declined.tasks[0].phase, Phase::Declined);

        let mut further = state(Phase::Working, &["a"]);
        further.tasks[0].files[0].ask = Some(Ask { outside: vec![area("1:2", &[Kind::Change])], ..Ask::default() });
        assert!(further.tasks[0].waiting());
        click(&mut further, "a", "decline", "");
        assert_eq!(further.tasks[0].report()["status"], "declined_change");
        assert_eq!(further.tasks[0].report()["status"], "allowed");
        assert!(further.tasks[0].files[0].areas.is_empty());
    }

    #[test]
    fn allowing_more_adds_only_that() {
        let mut state = state(Phase::Working, &["a"]);
        state.tasks[0].files[0].areas = vec![area("1:1", &[Kind::Change])];
        state.tasks[0].files[0].deleted = 19;
        state.tasks[0].files[0].ask =
            Some(Ask { outside: vec![area("1:1", &[Kind::Delete]), area("1:2", &[Kind::Add])], deletes: vec![area("1:3", &[])], count: 40 });
        click(&mut state, "a", "allow", "");
        let file = &state.tasks[0].files[0];
        assert_eq!(file.areas, [area("1:1", &[Kind::Change, Kind::Delete]), area("1:2", &[Kind::Add])]);
        assert_eq!((file.deletes.as_slice(), file.deleted), (["1:3".to_owned()].as_slice(), 0));
    }

    #[test]
    fn trusted_files_still_ask_to_delete() {
        let mut state = state(Phase::Asking, &["a"]);
        click(&mut state, "a", "always", "");
        assert!(state.trusts("a", &[Kind::Add, Kind::Change], false));
        assert!(!state.trusts("a", &[Kind::Delete], false));
        assert!(!state.trusts("a", &[Kind::Change], true));
        assert!(!state.trusts("b", &[Kind::Change], false));
    }

    #[test]
    fn keeps_or_undoes_each_file_once_the_task_is_over() {
        let mut state = state(Phase::Working, &["a", "b"]);
        state.tasks[0].files[0].record(edited(["1:1", "1:2", "1:3"]));
        assert!(click(&mut state, "a", "undo", "").is_none());
        click(&mut state, "a", "stop", "");
        assert_eq!(state.tasks[0].report()["status"], "stopped");
        assert!(state.tasks[0].card(&state.tasks[0].files[1]).is_none());
        let job = click(&mut state, "a", "undo", "").unwrap();
        assert!(job.undo && job.args["journal"].as_array().unwrap().len() == 1);
        // Not twice
        assert!(click(&mut state, "a", "keep", "").is_none());
    }

    #[test]
    fn counts_each_layer_once() {
        let mut file = file("a");
        file.record(edited(["1:1", "1:2", "1:3"]));
        file.record(json!({
            "journal": {}, "added": [], "changed": [{ "id": "1:2" }, { "id": "1:4" }], "removed": [{ "id": "1:2" }], "gone": ["1:1"],
        }));
        assert_eq!((file.added.len(), file.changed.len(), file.removed.len()), (0, 1, 2));
        assert_eq!((file.journal.len(), file.deleted), (2, 3));
    }

    #[test]
    fn saved_tasks_can_still_be_undone() {
        let mut state = state(Phase::Working, &["a"]);
        state.tasks[0].files[0].record(edited(["1:1", "1:2", "1:3"]));
        let mut back: State = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        back.tasks[0].end();
        assert_eq!(back.tasks[0].card(&back.tasks[0].files[0]).unwrap()["phase"], "review");
        assert!(click(&mut back, "a", "undo", "").is_some());
    }

    #[test]
    fn names_ai_tools_as_people_know_them() {
        assert_eq!(client_title(Some("claude-code")), "Claude Code");
        assert_eq!(client_title(Some("Codex CLI")), "Codex CLI");
        assert_eq!(client_title(Some("cli")), "Claude Code");
        assert_eq!(client_title(None), "An AI tool");
        assert_eq!(tidy("a\u{0}b\n\n c", 10), "a b c");
        assert_eq!(tidy("abcdef", 3), "abc…");
    }
}
