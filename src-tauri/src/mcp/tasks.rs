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
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tauri::{AppHandle, Manager};

use crate::tabs::{Agent, FileTab};

/// Longest a call waits for the user, from its start
pub(super) const PATIENCE: Duration = Duration::from_secs(25);

/// An allowed task nothing was done in for this long ends, so what the user
/// allowed doesn't stay open for hours
const IDLE: Duration = Duration::from_secs(10 * 60);

/// How often the cards are sent to the tabs, as pages reload
const PUSH_EVERY: Duration = Duration::from_secs(2);

/// Longest an edit may take in the page before it's taken back
const EDIT_TIME: Duration = Duration::from_secs(15);

/// Longest a call that changes a file takes, below the minute some AI tools
/// give one. What isn't done by then goes on without it
const CHANGE_TIME: Duration = Duration::from_secs(50);

/// How long a tab shows an AI tool after it read its file, as it thinks
/// between calls. As `PAUSE` in canvas.js
const READ_PAUSE: Duration = Duration::from_secs(5);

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
    /// The card sends it back, so an answer is never taken for a later ask
    id: String,
    outside: Vec<Area>,
    /// Layers to delete at once, many counting those in them
    deletes: Vec<Area>,
    count: u64,
    /// The ids of all of those, which is what the user allows
    layers: Vec<String>,
    /// The call that asks
    call: Call,
}

/// A connection, and the number of a call on it
type Call = (u64, u64);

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
    /// Layers the user agreed to delete, each one of them, and how many went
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
    /// The call that proposed it
    #[serde(skip)]
    call: Call,
    #[serde(skip)]
    used: Option<Instant>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// Oldest first
    tasks: Vec<Task>,
    /// Keys of files AI tools may do anything in without asking, deleting too,
    /// as that can be undone like the rest
    trusted: HashSet<String>,
    /// Whether anything was ever to show, so tabs get nothing until then
    #[serde(skip)]
    used: bool,
    /// The file whose window was opened from its tab's menu, with an id for
    /// each time
    #[serde(skip)]
    opening: Option<(String, String, Instant)>,
    /// Calls being answered, without those their agent cancelled or went away
    /// during
    #[serde(skip)]
    calls: HashSet<Call>,
    /// Reads, which need no task, for the tabs to show
    #[serde(skip)]
    reads: Vec<Read>,
}

/// An AI tool reading a file, or just done with it
struct Read {
    call: Call,
    key: String,
    client: String,
    ended: Option<Instant>,
}

/// Who makes a call
pub struct Caller {
    pub client: Option<String>,
    pub connection: u64,
    /// The launcher's number for the call
    pub number: u64,
}

impl Caller {
    fn call(&self) -> Call {
        (self.connection, self.number)
    }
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

    /// What each edit's journal entry has in `field`, by id, the oldest first
    fn each<'a>(&'a self, field: &'a str) -> impl Iterator<Item = (&'a String, &'a Value)> {
        self.journal.iter().filter_map(move |entry| entry[field].as_object()).flatten()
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
            self.deletes.extend(ask.layers);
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
            Phase::Working => ("allowed", "Make the changes with edit, look at them with get_screenshot, then call finish_task."),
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
                Some(ask) => json!({ "id": ask.id, "more": true, "areas": ask.outside, "deletes": ask.deletes, "count": ask.count }),
                None => json!({ "id": self.id, "more": false, "areas": file.areas, "deletes": [], "count": 0, "kinds": self.kinds, "others": others }),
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
        // One just stopped may still have an edit under way to take down
        let old = |task: &Task| !task.matters() && task.used.is_none_or(|used| used.elapsed() > CHANGE_TIME);
        let mut over = self.tasks.iter().filter(|task| old(task)).count().saturating_sub(REMEMBERED);
        self.tasks.retain(|task| {
            let forget = over > 0 && old(task);
            over -= usize::from(forget);
            !forget
        });
    }

    /// Trusts files `keys`, and allows what tasks ask that needs no answer by
    /// that
    fn trust(&mut self, keys: Vec<String>) {
        self.trusted.extend(keys);
        for task in self.tasks.iter_mut().filter(|task| task.live()) {
            if task.phase == Phase::Asking && task.files.iter().all(|file| self.trusted.contains(&file.key)) {
                task.phase = Phase::Working;
                task.used = Some(Instant::now());
            }
            for file in task.files.iter_mut().filter(|file| self.trusted.contains(&file.key)) {
                if let Some(ask) = file.ask.take() {
                    file.allow(ask);
                    task.used = Some(Instant::now());
                }
            }
        }
    }

    fn answer(&mut self, answer: &Answer) -> Option<Job> {
        let task = self.tasks.iter_mut().find(|task| task.id == answer.task)?;
        let at = task.files.iter().position(|file| file.nonce == answer.nonce)?;
        // What it asks now. A card drawn before may have asked something else
        let asks = match &task.files[at].ask {
            Some(ask) => Some(&ask.id),
            None => (task.phase == Phase::Asking).then_some(&task.id),
        };
        if matches!(answer.action.as_str(), "allow" | "always" | "decline") && asks != Some(&answer.ask) {
            return None;
        }
        let note = Some(tidy(&answer.note, 500)).filter(|note| !note.is_empty());
        match answer.action.as_str() {
            "allow" | "always" if task.live() => {
                // The files the answer is for
                let mut keys = vec![task.files[at].key.clone()];
                match task.files[at].ask.take() {
                    Some(ask) => task.files[at].allow(ask),
                    None => {
                        task.phase = Phase::Working;
                        keys = task.files.iter().map(|file| file.key.clone()).collect();
                    }
                }
                task.refused = false;
                task.note = note;
                task.used = Some(Instant::now());
                if answer.action == "always" {
                    self.trust(keys);
                }
            }
            "decline" if task.live() => {
                if task.files[at].ask.take().is_some() {
                    task.refused = true;
                } else {
                    task.phase = Phase::Declined;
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
                });
            }
            _ => return None,
        }
        None
    }

    fn file(&mut self, task: &str, key: &str) -> Option<&mut TaskFile> {
        self.task(task).ok()?.files.iter_mut().find(|file| file.key == key)
    }

    /// What `job` needs in the page. Once the file is its to change, as an
    /// edit under way when the task was stopped still adds to it
    fn args(&mut self, job: &Job) -> Option<Value> {
        let client = self.task(&job.task).ok()?.client.clone();
        let file = self.file(&job.task, &job.key)?;
        Some(if job.undo {
            json!({ "journal": file.journal, "client": client })
        } else {
            let inside: Map<String, Value> = file.each("inside").map(|(id, layers)| (id.clone(), layers.clone())).collect();
            json!({ "ids": file.removed.iter().map(|item| &item["id"]).collect::<Vec<_>>(), "inside": inside })
        })
    }

    fn settled(&mut self, job: &Job, outcome: Result<Value, String>) {
        let Some(file) = self.file(&job.task, &job.key) else { return };
        file.settling = false;
        match outcome {
            // What's left of it can still be undone
            Ok(mut result) if result["stuck"].as_array().is_some_and(|stuck| !stuck.is_empty()) => {
                log::warn!("Ligma MCP: couldn't undo all of a task");
                if let Value::Array(journal) = result["journal"].take() {
                    file.journal = journal;
                }
                file.error = Some("Couldn't undo all of it. Try again, or keep what's left.".into());
            }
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

    /// The agent gave up on `call`, so what it still asks the user is moot.
    /// Returns whether it asked anything
    fn cancel(&mut self, call: Call) -> bool {
        self.calls.remove(&call);
        let mut moot = false;
        for task in &mut self.tasks {
            if task.phase == Phase::Asking && task.call == call {
                task.end();
                moot = true;
            }
            for file in &mut task.files {
                moot |= file.ask.take_if(|ask| ask.call == call).is_some();
            }
        }
        moot
    }
}

/// A click on a card
struct Answer {
    task: String,
    nonce: String,
    action: String,
    note: String,
    /// The id of what the card asked
    ask: String,
}

/// Keeping or undoing a file's changes, which the page does
#[derive(Clone)]
struct Job {
    task: String,
    key: String,
    undo: bool,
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
        // Its agent went away while the file loaded, so nothing would end it
        if !state.calls.contains(&caller.call()) {
            return Err(CANCELLED.into());
        }
        let trusted = task_files.iter().all(|file| state.trusted.contains(&file.key));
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
            call: caller.call(),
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

const CANCELLED: &str = "The call was cancelled.";

/// A call began, until `ended` or `cancelled`
pub fn began(caller: &Caller) {
    lock().calls.insert(caller.call());
}

pub fn ended(call: Call) {
    let mut state = lock();
    state.calls.remove(&call);
    for read in state.reads.iter_mut().filter(|read| read.call == call) {
        read.ended = Some(Instant::now());
    }
}

/// A call reads the files with these keys
pub fn reading(app: &AppHandle, caller: &Caller, keys: &[String]) {
    let mut state = lock();
    let shown = keys.iter().all(|key| state.reads.iter().any(|read| read.key == *key));
    let client = client_title(caller.client.as_deref());
    state.reads.extend(keys.iter().map(|key| Read { call: caller.call(), key: key.clone(), client: client.clone(), ended: None }));
    state.used = true;
    drop(state);
    if !shown {
        push(app);
    }
}

pub fn cancelled(app: &AppHandle, connection: u64, number: u64) {
    if lock().cancel((connection, number)) {
        changed(app);
    }
}

/// Edits and undoing in a file take turns, for as long as this is there
struct Turn(String);

fn turns() -> &'static (Mutex<HashSet<String>>, Condvar) {
    static TURNS: OnceLock<(Mutex<HashSet<String>>, Condvar)> = OnceLock::new();
    TURNS.get_or_init(Default::default)
}

impl Turn {
    /// The turn in file `key` once no other has it, or None at `until`
    fn take(key: &str, until: Instant) -> Option<Self> {
        let (taken, over) = turns();
        let left = until.saturating_duration_since(Instant::now());
        let (mut taken, _) = over.wait_timeout_while(taken.lock().unwrap(), left, |taken| taken.contains(key)).unwrap();
        taken.insert(key.to_owned()).then(|| Self(key.to_owned()))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let (taken, over) = turns();
        taken.lock().unwrap().remove(&self.0);
        over.notify_all();
    }
}

/// What came of an edit in the page
enum Edited {
    Made(Value),
    /// It goes beyond the task, by what it needs
    Needs(Value),
}

/// Takes down what an edit did, for the user to keep or undo
fn edited(app: &AppHandle, id: &str, key: &str, mut result: Value) -> Result<Edited, String> {
    match result["needs"].take() {
        Value::Null => {}
        needs => return Ok(Edited::Needs(needs)),
    }
    let failed = result["failed"].as_str().map(str::to_owned);
    let answer = json!({ "created": result["created"], "changed": result["changed"], "deleted": result["removed"] });
    {
        let mut state = lock();
        state.task(id)?.used = Some(Instant::now());
        // Also if the user stopped it meanwhile, to undo it
        if let Some(file) = state.file(id, key) {
            file.record(result);
        }
    }
    save(app);
    changed(app);
    failed.map_or(Ok(Edited::Made(answer)), Err)
}

/// The models Ligma's image tools need for `changes`, as `models` names
/// them
fn models(app: &AppHandle, changes: &Value) -> Vec<&'static str> {
    let named = changes.as_array().into_iter().flatten().filter(|change| change["op"] == "image").filter_map(|change| {
        Some(match (change["do"].as_str()?, change["quality"].as_str()) {
            ("remove_background", _) if crate::background::uses_model(app) => "background",
            ("isolate" | "erase", _) => "objects",
            ("upscale", Some("fast")) => "upscale-fast",
            ("upscale", Some("illustration")) => "upscale-art",
            ("upscale", _) => "upscale",
            _ => return None,
        })
    });
    named.collect()
}

/// `edit`
pub fn edit(app: &AppHandle, caller: &Caller, id: &str, file: &FileTab, changes: &Value) -> Result<Value, String> {
    let started = Instant::now();
    let until = started + CHANGE_TIME;
    loop {
        let turn = Turn::take(&file.key, until).ok_or("Figma is still busy with another change in this file. Try again in a moment.")?;
        let mut args = {
            let mut state = lock();
            // It may have waited long
            if !state.calls.contains(&caller.call()) {
                return Err(CANCELLED.into());
            }
            let task = state.task(id)?;
            if task.phase != Phase::Working || task.waiting() {
                return Ok(task.report());
            }
            task.used = Some(Instant::now());
            let found = task.files.iter().find(|one| one.key == file.key);
            let file = found.ok_or("This file isn't in the task. Propose another task for it.")?;
            let removed: Vec<&Value> = file.removed.iter().map(|item| &item["id"]).collect();
            // How the task last left what it made, to tell what someone
            // changed before deleting it
            let deletes = changes.as_array().is_some_and(|changes| changes.iter().any(|change| change["op"] == "delete" || change["op"] == "effect"));
            let marks: Map<String, Value> =
                if deletes { file.each("marks").chain(file.each("thingMarks")).map(|(id, mark)| (id.clone(), mark.clone())).collect() } else { Map::new() };
            json!({
                "scope": file.areas, "created": file.created, "removed": removed, "deletes": file.deletes, "deleted": file.deleted,
                "client": task.client, "time": EDIT_TIME.as_millis() as u64, "marks": marks,
            })
        };
        if let Some(Err(missing)) = models(app, changes).into_iter().map(|model| crate::models::offer(app, model)).find(Result::is_err) {
            crate::tabs::ask_attention(app);
            return Err(missing);
        }
        args["changes"] = changes.clone();
        let (at, task, key) = (app.clone(), id.to_owned(), file.key.clone());
        let outcome = super::page::change(app, file, "edit", args, until, move |outcome| {
            let _turn = turn;
            edited(&at, &task, &key, outcome?)
        });
        let needs = match outcome?? {
            Edited::Made(answer) => return Ok(answer),
            Edited::Needs(needs) => needs,
        };
        let ask = Ask {
            id: random_id(),
            outside: serde_json::from_value(needs["outside"].clone()).unwrap_or_default(),
            deletes: serde_json::from_value(needs["deletes"].clone()).unwrap_or_default(),
            count: needs["count"].as_u64().unwrap_or(0),
            layers: words(&needs["layers"]),
            call: caller.call(),
        };
        let trusted = {
            let mut state = lock();
            if !state.calls.contains(&caller.call()) {
                return Err(CANCELLED.into());
            }
            let trusted = state.trusted.contains(&file.key);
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
        state.calls.retain(|call| call.0 != connection);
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
    let answer = Answer { task: field("task"), nonce: field("nonce"), action: field("action"), note: field("note"), ask: field("ask") };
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
        }
    });
}

fn settle(app: &AppHandle, job: &Job) {
    let settled = {
        let (app, job) = (app.clone(), job.clone());
        move |outcome| {
            lock().settled(&job, outcome);
            save(&app);
            changed(&app);
        }
    };
    let until = Instant::now() + CHANGE_TIME;
    let Some(turn) = Turn::take(&job.key, until) else { return settled(Err("another change is still being made".into())) };
    let Some(args) = lock().args(job) else { return };
    let files = crate::tabs::file_tabs(app);
    let Some(file) = files.iter().find(|file| file.key == job.key) else { return settled(Err("the file isn't open anymore".into())) };
    // The card stays as it is until Figma is done
    let _ = super::page::change(app, file, if job.undo { "undo" } else { "keep" }, args, until, move |outcome| {
        settled(outcome);
        drop(turn);
    });
}

/// Tells waiting calls and the tabs that something changed
fn changed(app: &AppHandle) {
    shared().1.notify_all();
    push(app);
}

/// Lets AI tools edit file `key` without asking
pub(super) fn trust(app: &AppHandle, key: &str) {
    lock().trust(vec![key.to_owned()]);
    save(app);
    changed(app);
}

pub(super) fn trusts(key: &str) -> bool {
    lock().trusted.contains(key)
}

/// Opens the window in file `key`, once its page can
pub fn open(app: &AppHandle, key: &str) {
    lock().opening = Some((key.to_owned(), random_id(), Instant::now()));
    push(app);
}

/// Sends each open file what its window shows, and the tab bar the AI tools
/// in each
pub(super) fn push(app: &AppHandle) {
    let on = super::enabled();
    let files = crate::tabs::editor_files(app);
    // Those that rest too
    let known = crate::tabs::file_tabs(app);
    let (sent, agents) = {
        let mut state = lock();
        if state.opening.as_ref().is_some_and(|(_, _, at)| at.elapsed() > OPENING) {
            state.opening = None;
        }
        state.used |= state.opening.is_some() || super::guides::offered();
        if !state.used {
            return;
        }
        state.reads.retain(|read| read.ended.is_none_or(|at| at.elapsed() < READ_PAUSE));
        // Each file's cards, the oldest first
        let cards: Vec<(&Task, &TaskFile, &'static str)> = state
            .tasks
            .iter()
            .flat_map(|task| task.files.iter().filter_map(move |file| Some((task, file, task.phase_in(file)?))))
            .collect();
        let mut agents: HashMap<String, Agent> = HashMap::new();
        // What needs the user first
        for wanted in ["asking", "review", "working"].iter().filter(|_| on) {
            for (task, file, phase) in cards.iter().filter(|(.., phase)| phase == wanted) {
                agents.entry(file.key.clone()).or_insert_with(|| Agent { client: task.client.clone(), phase });
            }
        }
        let sent: Vec<(u32, Value)> = files
            .iter()
            .map(|open| {
                let own: Vec<Value> = cards.iter().filter(|(_, file, _)| file.key == open.key).filter_map(|(task, file, _)| task.card(file)).collect();
                let others = known.iter().filter(|other| other.key != open.key).filter_map(|other| {
                    let agent = agents.get(&other.key)?;
                    Some(json!({ "key": other.key, "name": other.name, "phase": agent.phase, "client": agent.client }))
                });
                let opening = state.opening.as_ref().filter(|(key, ..)| *key == open.key).map(|(_, id, _)| id);
                (
                    open.tab,
                    json!({
                        "on": on, "canvas": super::on_canvas(), "follow": super::follows(), "key": open.key, "trusted": state.trusted.contains(&open.key), "cards": own, "others": others.collect::<Vec<_>>(),
                        "guide": super::guides::card(&open.key), "open": opening,
                    }),
                )
            })
            .collect();
        // Changes to review can wait
        for read in state.reads.iter().filter(|_| on) {
            if agents.get(&read.key).is_none_or(|agent| agent.phase == "review") {
                agents.insert(read.key.clone(), Agent { client: read.client.clone(), phase: "reading" });
            }
        }
        (sent, agents)
    };
    for (tab, shown) in sent {
        if let Some(webview) = crate::tabs::scriptable(app, tab) {
            let _ = webview.eval(format!("window.__ligmaMcpTasks?.({shown})"));
        }
    }
    crate::tabs::set_agents(app, &agents);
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
            call: (1, 1),
            used: None,
        };
        State { tasks: vec![task], ..State::default() }
    }

    /// On the card as it is now
    fn click(state: &mut State, key: &str, action: &str, note: &str) -> Option<Job> {
        let ask = state.file("t", key).and_then(|file| file.ask.as_ref()).map_or("t".into(), |ask| ask.id.clone());
        click_old(state, key, action, note, &ask)
    }

    fn click_old(state: &mut State, key: &str, action: &str, note: &str, ask: &str) -> Option<Job> {
        state.answer(&Answer { task: "t".into(), nonce: format!("nonce-{key}"), action: action.into(), note: note.into(), ask: ask.into() })
    }

    fn ask(id: &str) -> Ask {
        Ask { id: id.into(), outside: vec![area("1:2", &[Kind::Change])], call: (1, 2), ..Ask::default() }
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
        further.tasks[0].files[0].ask = Some(ask("more"));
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
        state.tasks[0].files[0].ask = Some(Ask {
            outside: vec![area("1:1", &[Kind::Delete]), area("1:2", &[Kind::Add])],
            deletes: vec![area("1:3", &[])],
            count: 40,
            layers: vec!["1:3".into(), "1:4".into()],
            ..ask("more")
        });
        click(&mut state, "a", "allow", "");
        let file = &state.tasks[0].files[0];
        assert_eq!(file.areas, [area("1:1", &[Kind::Change, Kind::Delete]), area("1:2", &[Kind::Add])]);
        assert_eq!((file.deletes.as_slice(), file.deleted), (["1:3".to_owned(), "1:4".to_owned()].as_slice(), 0));
    }

    #[test]
    fn answers_only_what_the_card_asked() {
        let mut state = state(Phase::Asking, &["a", "b"]);
        click(&mut state, "a", "allow", "");
        state.tasks[0].files[1].ask = Some(ask("later"));
        // On the first card, still in b's tab
        for action in ["allow", "always", "decline"] {
            click_old(&mut state, "b", action, "", "t");
            assert!(state.tasks[0].waiting() && state.trusted.is_empty(), "{action}");
        }
        click_old(&mut state, "b", "allow", "", "later");
        assert!(!state.tasks[0].waiting());
        // And not again
        state.tasks[0].files[1].ask = Some(ask("last"));
        click_old(&mut state, "b", "allow", "", "later");
        assert!(state.tasks[0].waiting());
    }

    #[test]
    fn a_cancelled_call_asks_nothing() {
        let mut proposed = state(Phase::Asking, &["a"]);
        assert!(!proposed.cancel((1, 2)));
        assert!(!proposed.cancel((2, 1)));
        assert!(proposed.tasks[0].waiting());
        assert!(proposed.cancel((1, 1)));
        assert_eq!(proposed.tasks[0].phase, Phase::Ended);

        let mut working = state(Phase::Working, &["a"]);
        working.tasks[0].files[0].ask = Some(ask("more"));
        // The proposal was answered long ago
        assert!(!working.cancel((1, 1)));
        assert!(working.cancel((1, 2)));
        assert!(!working.tasks[0].waiting() && working.tasks[0].live());
    }

    #[test]
    fn changes_in_a_file_take_turns() {
        let soon = || Instant::now() + Duration::from_millis(20);
        let turn = Turn::take("turns", soon()).unwrap();
        assert!(Turn::take("turns", soon()).is_none());
        assert!(Turn::take("another", soon()).is_some());
        let waiting = std::thread::spawn(|| Turn::take("turns", Instant::now() + Duration::from_secs(10)).is_some());
        drop(turn);
        assert!(waiting.join().unwrap());
    }

    #[test]
    fn trusting_goes_for_every_file_asked_about() {
        let mut proposed = state(Phase::Asking, &["a", "b"]);
        click(&mut proposed, "a", "always", "");
        assert_eq!(proposed.trusted, HashSet::from(["a".into(), "b".into()]));

        // What goes beyond a task is about one file
        let mut further = state(Phase::Working, &["a", "b"]);
        further.tasks[0].files[0].ask = Some(ask("more"));
        click(&mut further, "a", "always", "");
        assert_eq!(further.trusted, HashSet::from(["a".into()]));
    }

    #[test]
    fn trusting_answers_what_other_tasks_ask_there() {
        let mut state = state(Phase::Asking, &["a"]);
        let another = |id: &str, phase: Phase, keys: &[&str]| Task { id: id.into(), phase, files: keys.iter().map(|key| file(key)).collect(), ..state.tasks[0].clone() };
        let (alone, both, mut further) = (another("alone", Phase::Asking, &["a"]), another("both", Phase::Asking, &["a", "b"]), another("further", Phase::Working, &["a"]));
        further.files[0].ask = Some(Ask { deletes: vec![area("1:3", &[])], layers: vec!["1:3".into()], ..ask("more") });
        state.tasks.extend([alone, both, further]);
        click(&mut state, "a", "always", "");
        let waiting: Vec<&str> = state.tasks.iter().filter(|task| task.waiting()).map(|task| task.id.as_str()).collect();
        assert_eq!(waiting, ["both"]);
        assert_eq!(state.tasks[3].files[0].deletes, ["1:3"]);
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
        // Not twice
        assert!(click(&mut state, "a", "keep", "").is_none());
        // With an edit that was still being made as the user stopped it
        state.tasks[0].files[0].record(edited(["1:4", "1:5", "1:6"]));
        assert!(job.undo && state.args(&job).unwrap()["journal"].as_array().unwrap().len() == 2);
        // What Figma wouldn't undo stays to try again
        state.settled(&job, Ok(json!({ "left": [], "stuck": [{ "id": "1:2" }] })));
        assert!(state.tasks[0].card(&state.tasks[0].files[0]).unwrap()["error"].as_str().unwrap().contains("all of it"));
        // From where it got to
        state.settled(&job, Ok(json!({ "left": [], "stuck": [{ "id": "1:2" }], "journal": [{ "rest": 1 }, { "rest": 2 }] })));
        let job = click(&mut state, "a", "undo", "").unwrap();
        assert_eq!(state.args(&job).unwrap()["journal"], json!([{ "rest": 1 }, { "rest": 2 }]));
        state.settled(&job, Ok(json!({ "left": [], "stuck": [] })));
        assert_eq!(state.tasks[0].report()["files"][0]["review"], "undone");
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
        assert_eq!(client_title(None), "An AI tool");
        assert_eq!(tidy("a\u{0}b\n\n c", 10), "a b c");
        assert_eq!(tidy("abcdef", 3), "abc…");
    }
}
