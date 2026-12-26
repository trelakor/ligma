//! A file's guide: rules the user wants AI tools to follow in it, kept from
//! one session to the next. AI tools can suggest rules, and only the user
//! saves them, on a card in the file (`window.js`), or writes the guide
//! there. As with tasks, clicks come with a `nonce` only Figma's own page
//! is sent
//!
//! An agent needn't ask for a guide: it's added to the answer of its first
//! call for the file, and again once it changed (`attach`). A guide never
//! allows anything a task would ask about
//!
//! Guides stay on this computer, in `mcp-guides.json`

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use super::tasks::{client_title, random_id, Caller};
use crate::tabs::FileTab;

/// Longest guide, in characters. AI tools read all of it. window.js holds the
/// user to it too
const LONGEST: usize = 4000;

/// Longest rule an AI tool can suggest, and the most waiting for the user
const LONGEST_RULE: usize = 300;
const MOST_SUGGESTED: usize = 10;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Suggestion {
    /// Another for each change to it, so the user only saves what they saw
    id: String,
    client: String,
    add: Vec<String>,
    remove: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Guide {
    rules: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    suggestion: Option<Suggestion>,
    /// Rules the user dismissed since Ligma started, not to suggest again
    #[serde(skip)]
    dismissed: Vec<String>,
    #[serde(skip)]
    nonce: String,
    /// Goes up as the user saves, for the page to close its editor
    #[serde(skip)]
    saves: u64,
    /// Why what the user picked wasn't saved
    #[serde(skip)]
    error: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// Whether an AI tool ever used Ligma's server, so tabs get nothing until
    /// then
    offered: bool,
    /// By file key
    files: BTreeMap<String, Guide>,
    /// The rules each agent was last sent, by connection and file key
    #[serde(skip)]
    sent: HashMap<(u64, String), Vec<String>>,
}

fn lock() -> MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(Mutex::default).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Characters that don't show, which could hide words from the user in a
/// rule they save. Emoji need the joiners
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{AD}' | '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}' | '\u{E0000}'..='\u{E007F}')
}

/// `text` as a rule: on one line, without a bullet
fn rule(text: &str) -> String {
    let seen: String = text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|&c| !unseen(c)).collect();
    let words = seen.split_whitespace().collect::<Vec<_>>().join(" ");
    ["- ", "* ", "• "].iter().find_map(|bullet| words.strip_prefix(bullet)).unwrap_or(&words).to_owned()
}

/// The rules in what the user wrote, one per line
fn rules(text: &str) -> Vec<String> {
    let mut left = LONGEST;
    let lines = text.lines().map(rule).filter(|rule| !rule.is_empty());
    lines
        .take_while(|rule| {
            let fits = rule.chars().count() <= left;
            left = left.saturating_sub(rule.chars().count() + 1);
            fits
        })
        .collect()
}

fn length(rules: &[String]) -> usize {
    rules.iter().map(|rule| rule.chars().count() + 1).sum()
}

fn position(rules: &[String], rule: &str) -> Option<usize> {
    let rule = rule.to_lowercase();
    rules.iter().position(|known| known.to_lowercase() == rule)
}

impl Guide {
    /// Takes out of the suggestion what the guide has already, or no longer
    /// has to remove
    fn settle(&mut self) {
        let Some(suggestion) = &mut self.suggestion else { return };
        let before = suggestion.add.len() + suggestion.remove.len();
        suggestion.add.retain(|rule| position(&self.rules, rule).is_none());
        suggestion.remove.retain(|rule| self.rules.contains(rule));
        if suggestion.add.is_empty() && suggestion.remove.is_empty() {
            self.suggestion = None;
        } else if suggestion.add.len() + suggestion.remove.len() != before {
            suggestion.id = random_id();
        }
    }

    fn suggest(&mut self, client: String, add: &[String], remove: &[String]) -> Result<Value, String> {
        let add: Vec<String> = add.iter().map(|text| rule(text)).filter(|rule| !rule.is_empty()).collect();
        if let Some(long) = add.iter().find(|rule| rule.chars().count() > LONGEST_RULE) {
            return Err(format!("A rule can have {LONGEST_RULE} characters. This one is longer: {long}"));
        }
        let mut next = self.suggestion.clone().unwrap_or_default();
        for text in remove {
            let Some(at) = position(&self.rules, &rule(text)) else {
                return Err(format!("The guide has no rule \"{text}\". Its rules: {}", json!(self.rules)));
            };
            if !next.remove.contains(&self.rules[at]) {
                next.remove.push(self.rules[at].clone());
            }
        }
        let mut dismissed = Vec::new();
        for rule in add {
            if position(&self.dismissed, &rule).is_some() {
                dismissed.push(rule);
            } else if position(&self.rules, &rule).is_none() && position(&next.add, &rule).is_none() {
                next.add.push(rule);
            }
        }
        if next.add.len() + next.remove.len() > MOST_SUGGESTED {
            return Err(format!("At most {MOST_SUGGESTED} suggestions can wait for the user. Suggest fewer, or wait until they've answered."));
        }
        let kept: Vec<String> = self.rules.iter().filter(|rule| !next.remove.contains(rule)).cloned().collect();
        if length(&kept) + length(&next.add) > LONGEST {
            return Err(format!("A guide can have {LONGEST} characters, and this would be longer. Suggest shorter rules, or some to remove."));
        }
        let mut out = json!({});
        if !dismissed.is_empty() {
            out["dismissed"] = json!(dismissed);
            out["note"] = json!("The user dismissed these before. If they want them now, they can add them to the guide themselves.");
        }
        let before = self.suggestion.as_ref().map(|one| (&one.add, &one.remove));
        let nothing = next.add.is_empty() && next.remove.is_empty();
        if nothing || before == Some((&next.add, &next.remove)) {
            out["status"] = json!(if nothing { "nothing_new" } else { "waiting" });
            return Ok(out);
        }
        next.id = random_id();
        next.client = client;
        self.error = None;
        self.suggestion = Some(next);
        out["status"] = json!("suggested");
        out["next"] = json!("The user can save it in the file's tab in Ligma. Go on without waiting, and mention it to them.");
        Ok(out)
    }

    /// What the user did on the card. Returns whether it was anything
    fn answer(&mut self, field: impl Fn(&str) -> String) -> bool {
        if self.nonce.is_empty() || field("nonce") != self.nonce {
            return false;
        }
        match field("action").as_str() {
            "write" => self.rules = rules(&field("text")),
            "choose" => {
                let Some(suggestion) = self.suggestion.as_ref().filter(|one| one.id == field("suggestion")) else { return false };
                let picked = field("picked");
                let picked: Vec<&str> = picked.split(',').collect();
                let is_picked = |kind: &str, at: usize| picked.contains(&format!("{kind}{at}").as_str());
                let removed: Vec<&String> = suggestion.remove.iter().enumerate().filter(|&(at, _)| is_picked("remove", at)).map(|(_, rule)| rule).collect();
                let mut rules: Vec<String> = self.rules.iter().filter(|rule| !removed.contains(rule)).cloned().collect();
                let mut dismissed = Vec::new();
                for (at, rule) in suggestion.add.iter().enumerate() {
                    if is_picked("add", at) { &mut rules } else { &mut dismissed }.push(rule.clone());
                }
                // It fit with all of it, but not without what it removes, or
                // the user wrote more since
                if length(&rules) > LONGEST && length(&rules) > length(&self.rules) {
                    self.error = Some(format!("That's {} characters over what a guide can have. Pick fewer to add, or remove some.", length(&rules) - LONGEST));
                    return true;
                }
                self.rules = rules;
                self.dismissed.extend(dismissed);
                self.suggestion = None;
            }
            _ => return false,
        }
        self.error = None;
        self.settle();
        self.saves += 1;
        true
    }
}

impl State {
    /// The guide of file `key` for the agent on `connection`, if it hasn't
    /// had it as it is now, or if `again` and there is one
    fn unsent(&mut self, connection: u64, key: &str, again: bool) -> Option<Value> {
        let rules = self.files.get(key).map(|guide| guide.rules.clone()).unwrap_or_default();
        let sent = self.sent.insert((connection, key.to_owned()), rules.clone());
        if sent.unwrap_or_default() == rules && !(again && !rules.is_empty()) {
            return None;
        }
        let note = if rules.is_empty() { "The user removed this file's guide." } else { "The user's rules for this file. Follow them." };
        Some(json!({ "guide": { "file": key, "rules": rules }, "note": note }))
    }

    /// What window.js shows of file `key`'s guide
    fn card(&mut self, key: &str) -> Value {
        let guide = self.files.entry(key.to_owned()).or_default();
        if guide.nonce.is_empty() {
            guide.nonce = random_id();
        }
        json!({
            "nonce": guide.nonce, "rules": guide.rules, "suggestion": guide.suggestion, "saves": guide.saves, "longest": LONGEST, "error": guide.error,
        })
    }
}

/// `suggest_guide`
pub fn suggest(app: &AppHandle, caller: &Caller, file: &FileTab, add: &[String], remove: &[String]) -> Result<Value, String> {
    if add.is_empty() && remove.is_empty() {
        return Err("Pass the rules to add, to remove, or both.".into());
    }
    let client = client_title(caller.client.as_deref());
    let result = lock().files.entry(file.key.clone()).or_default().suggest(client, add, remove)?;
    save(app);
    super::tasks::push(app);
    Ok(result)
}

/// Adds the guides of `keys` the caller hasn't had to a tool's `content`
pub fn attach(caller: &Caller, keys: &[String], again: bool, content: &mut Value) {
    let mut state = lock();
    let guides = keys.iter().filter_map(|key| state.unsent(caller.connection, key, again));
    if let Some(content) = content.as_array_mut() {
        content.extend(guides.map(|guide| json!({ "type": "text", "text": guide.to_string() })));
    }
}

/// An AI tool used Ligma's server, so guides are of use from now on
pub fn offer(app: &AppHandle) {
    if !std::mem::replace(&mut lock().offered, true) {
        save(app);
    }
}

pub fn disconnected(connection: u64) {
    lock().sent.retain(|(one, _), _| *one != connection);
}

pub fn offered() -> bool {
    lock().offered
}

pub fn card(key: &str) -> Value {
    lock().card(key)
}

/// A click on the guide's card. `url` is what `window.js` loads
pub fn on_signal(app: &AppHandle, url: &tauri::Url) {
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let app = app.clone();
    // Not from within the webview's own callback
    std::thread::spawn(move || {
        let field = |name: &str| query.get(name).cloned().unwrap_or_default();
        let answered = lock().files.get_mut(&field("file")).is_some_and(|guide| guide.answer(field));
        if answered {
            save(&app);
            super::tasks::push(&app);
        }
    });
}

fn path(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_config_dir().ok()?.join("mcp-guides.json"))
}

pub fn start(app: &AppHandle) {
    let Some(path) = path(app) else { return };
    let Ok(json) = std::fs::read(&path) else { return };
    match serde_json::from_slice(&json) {
        Ok(saved) => *lock() = saved,
        Err(error) => {
            // The user wrote these, so they're not saved over
            log::warn!("Ligma MCP: couldn't read the guides: {error}");
            let _ = std::fs::rename(&path, path.with_extension("broken.json"));
        }
    }
}

fn save(app: &AppHandle) {
    // One at a time, and each with the state as it is by then
    static SAVING: Mutex<()> = Mutex::new(());
    let _saving = SAVING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(path) = path(app) else { return };
    let json = {
        let state = lock();
        let files: BTreeMap<&String, &Guide> = state.files.iter().filter(|(_, guide)| !guide.rules.is_empty() || guide.suggestion.is_some()).collect();
        json!({ "offered": state.offered, "files": files }).to_string()
    };
    if let Err(error) = super::write(&path, &json) {
        log::warn!("Ligma MCP: couldn't save the guides: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guide(rules: &[&str]) -> Guide {
        Guide { rules: strings(rules), nonce: "n".into(), ..Guide::default() }
    }

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|&word| word.to_owned()).collect()
    }

    fn click(guide: &mut Guide, fields: &[(&str, &str)]) -> bool {
        let fields: HashMap<&str, &str> = fields.iter().copied().collect();
        guide.answer(|name| fields.get(name).copied().unwrap_or(if name == "nonce" { "n" } else { "" }).to_owned())
    }

    fn suggest(guide: &mut Guide, add: &[&str], remove: &[&str]) -> Result<Value, String> {
        guide.suggest("Claude Code".into(), &strings(add), &strings(remove))
    }

    #[test]
    fn reads_what_the_user_wrote() {
        assert_eq!(rules("- Use tokens\n\n  * 8 px   grid \r\nKeep 1.5-2 gaps\n"), ["Use tokens", "8 px grid", "Keep 1.5-2 gaps"]);
        assert_eq!(length(&rules(&"a b c\n".repeat(2000))).div_ceil(1000), 4);
    }

    #[test]
    fn hides_nothing_from_the_user() {
        assert_eq!(rule("Use\u{202E} tok\u{200B}ens\u{E0041}\n👩‍🎨"), "Use tokens 👩‍🎨");
    }

    #[test]
    fn saves_only_what_the_user_picked() {
        let mut guide = guide(&["Old", "Stays"]);
        assert_eq!(suggest(&mut guide, &["One", "Two", "stays"], &["old"]).unwrap()["status"], "suggested");
        assert_eq!(guide.rules, ["Old", "Stays"]);
        let id = guide.suggestion.clone().unwrap().id;
        assert!(!click(&mut guide, &[("action", "choose"), ("suggestion", "other"), ("picked", "add0")]));
        assert!(!click(&mut guide, &[("action", "choose"), ("suggestion", &id), ("picked", "add0"), ("nonce", "forged")]));
        assert!(click(&mut guide, &[("action", "choose"), ("suggestion", &id), ("picked", "add1,remove0")]));
        assert_eq!(guide.rules, ["Stays", "Two"]);
        assert!(guide.suggestion.is_none());
        // One was turned down, so it doesn't come back
        let again = suggest(&mut guide, &["one"], &[]).unwrap();
        assert_eq!((&again["status"], &again["dismissed"]), (&json!("nothing_new"), &json!(["one"])));
    }

    #[test]
    fn more_suggestions_join_those_waiting() {
        let mut guide = guide(&[]);
        suggest(&mut guide, &["One"], &[]).unwrap();
        let first = guide.suggestion.clone().unwrap();
        assert_eq!(suggest(&mut guide, &["one"], &[]).unwrap()["status"], "waiting");
        assert_eq!(guide.suggestion, Some(first.clone()));
        suggest(&mut guide, &["Two"], &[]).unwrap();
        let second = guide.suggestion.clone().unwrap();
        assert_eq!(second.add, ["One", "Two"]);
        assert_ne!(second.id, first.id);
        // The user writes one of them on their own
        click(&mut guide, &[("action", "write"), ("text", "- one\nThree")]);
        assert_eq!(guide.rules, ["one", "Three"]);
        assert_eq!(guide.suggestion.unwrap().add, ["Two"]);
    }

    #[test]
    fn holds_agents_to_the_limits() {
        let mut full = guide(&["x".repeat(LONGEST - 100).as_str()]);
        assert!(suggest(&mut full, &["y".repeat(301).as_str()], &[]).unwrap_err().contains("300"));
        assert!(suggest(&mut full, &["y".repeat(200).as_str()], &[]).unwrap_err().contains("4000"));
        assert!(suggest(&mut full, &[], &["nope"]).unwrap_err().contains("no rule"));
        let many: Vec<String> = (0..11).map(|n| format!("Rule {n}")).collect();
        assert!(full.suggest("a".into(), &many, &[]).unwrap_err().contains("At most 10"));
        assert!(full.suggestion.is_none());
    }

    #[test]
    fn stays_within_the_limit_with_what_the_user_picked() {
        let long = "x".repeat(LONGEST - 100);
        let mut guide = guide(&[&long]);
        // It only fits without the rule it removes
        suggest(&mut guide, &["y".repeat(200).as_str(), "Short"], &[&long]).unwrap();
        let id = guide.suggestion.clone().unwrap().id;
        assert!(click(&mut guide, &[("action", "choose"), ("suggestion", &id), ("picked", "add0,add1")]));
        assert_eq!((guide.rules.len(), guide.saves), (1, 0));
        assert!(guide.error.as_ref().unwrap().contains("over") && guide.suggestion.is_some() && guide.dismissed.is_empty());
        assert!(click(&mut guide, &[("action", "choose"), ("suggestion", &id), ("picked", "add1")]));
        assert_eq!(guide.rules, [long.as_str(), "Short"]);
        assert!(guide.error.is_none() && guide.suggestion.is_none() && length(&guide.rules) <= LONGEST);
    }

    #[test]
    fn each_agent_gets_a_guide_once_and_when_it_changes() {
        let mut state = State::default();
        assert!(state.unsent(1, "a", true).is_none());
        state.files.insert("a".into(), guide(&["One"]));
        assert_eq!(state.unsent(1, "a", false).unwrap()["guide"]["rules"], json!(["One"]));
        assert!(state.unsent(1, "a", false).is_none());
        assert!(state.unsent(1, "a", true).is_some());
        assert!(state.unsent(2, "a", false).is_some());
        state.files.insert("a".into(), guide(&[]));
        assert!(state.unsent(1, "a", false).unwrap()["note"].as_str().unwrap().contains("removed"));
        assert!(state.unsent(1, "a", true).is_none());
    }
}
