//! Figma flags (Settings > Figma Flags): every feature flag Figma sends an
//! account, each switched on or off as the user likes
//!
//! Figma turns its features on and off per account with flags, many of
//! them experiments, and puts their values in the page it serves, in
//! `INITIAL_OPTIONS`: `labmate_data.statsig` has every flag's value and
//! `feature_flags` the ones that are on. Its code reads one or the other
//! (`labmate_data` once `labmate_data_statsig_client_reads` is on) the
//! first time any flag is asked for, then keeps that copy. The page sets
//! `INITIAL_OPTIONS` itself, with `Object.assign(window, …)`, so `PAGE_JS`
//! puts a setter there and writes the user's choices into both before
//! anything reads them. Signed in, most gates are asked of Statsig's client
//! instead, which starts from `statsig_bootstrap_values` in the same
//! object, keyed by a hash of each name, so the setter writes them there
//! too. That makes a change apply when a page loads
//!
//! Experiments are apart from the gates, in `dynamic_configs` there. One
//! named after a flag (`exp_one_agent_ergonomics`) decides in its place
//! for an account that's in it, whatever the flag says, so a change is
//! written into both. `LINKED` has those named otherwise. The rest are set
//! by themselves, a part of their value at a time: on or off, or for some
//! text or a number that picks a version (`figmaVariants`). One Figma sends
//! empty, or not at all, as it isn't running for the account, is put there.
//! Statsig only sends hashes of their names, which come from figma-flags'
//! list, through Settings, and the code Figma has loaded
//!
//! The settings window lists the flags a loaded Figma page found before
//! any change (`get_figma_flags`), so it shows what Figma gave this
//! account. The last list read is kept in the cache folder for when no
//! file is open

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Webview};

use crate::settings::Settings;

/// Runs in Figma tabs. `__LIGMA_FIGMA_FLAGS__` is `{ flags, variants, rev }`:
/// the flags switched and the versions picked in Settings, by name, when the
/// tab was made. A page loaded
/// later in the same tab may find a newer one in `localStorage`; the higher
/// `rev` wins
///
/// `window.__ligmaFigmaFlags` has `read(known)`, Figma's own values from
/// before the page's changes, with the experiments among the names `known`
/// and those its code has, `set(state)`, for a change in Settings, and
/// `reload()`, which reloads the page if it loaded with other changes: now
/// if it's on screen, otherwise once it is
const PAGE_JS: &str = r##"(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window || window.__ligmaFigmaFlags) return;
  const KEY = "ligma-figma-flags";
  let state = __LIGMA_FIGMA_FLAGS__;
  try {
    const stored = JSON.parse(localStorage.getItem(KEY));
    if (stored?.rev > state.rev) state = stored;
  } catch {}

  // Figma's values before any change, and the changes the page loaded with
  let figma = null;
  // Figma's experiments before any change, by key: `{ value, enrolled }`
  const experiments = new Map();
  // The experiments each flag switches, by the flag's name. It and others
  // by name have no prototype, whose properties a flag may be named after
  const switches = Object.create(null);
  // The flag each of those goes with, by the name of its part (`rowOf`)
  const linkedTo = Object.create(null);
  let hashUsed = null;
  let signedIn = false;
  let applied = null;
  const isObject = (value) => value !== null && typeof value === "object";
  // Statsig's key for a gate's name in `statsig_bootstrap_values`, with
  // its `hash_used` (its JavaScript client's `_DJB2`)
  const gateKey = (name, hash) => {
    if (hash === "none") return name;
    if (hash !== "djb2") return null;
    let key = 0;
    for (let i = 0; i < name.length; i++) {
      key = (key << 5) - key + name.charCodeAt(i);
      key &= key;
    }
    return String(key >>> 0);
  };
  // Flags whose feature an experiment of another name turns on too, and
  // the part of its value that does. This one puts the agent and its
  // search box in the toolbar, and Figma's agent toolbar needs it
  const LINKED = { uxp_ai_agent_in_quick_actions: ["GM-TierUpgrades-2026Q3-XP-AutoOpenQuickAction", "aqua_enabled"] };
  const booleansOf = (value) => Object.keys(value ?? {}).filter((part) => typeof value[part] === "boolean");
  // The part of its experiment's value a flag switches: `enabled`, as in
  // most and those not started yet, which have none, or its only part, if
  // that's a boolean
  const switchOf = (value) => {
    if (!isObject(value)) return null;
    const parts = Object.keys(value);
    if (!parts.length || typeof value.enabled === "boolean") return "enabled";
    return parts.length === 1 ? (booleansOf(value)[0] ?? null) : null;
  };
  // The experiments a name switches, each with the part of its value, or
  // null for `switchOf`: those that go with a flag, or only the one named.
  // A name with no flag is its experiment's `enabled`, and `name.part` any
  // other part, whatever else is in the value, which can change
  const pairsOf = (name) => {
    if (Object.hasOwn(figma, name)) {
      const pairs = [name, `exp_${name}`, `${name}_experiment`].map((each) => [each, null]);
      if (Object.hasOwn(LINKED, name)) pairs.push(LINKED[name]);
      return pairs;
    }
    const pairs = [[name, "enabled"]];
    const dot = name.lastIndexOf(".");
    if (dot > 0) pairs.push([name.slice(0, dot), name.slice(dot + 1)]);
    return pairs;
  };
  // A part of an experiment, as Settings names it
  const rowOf = (name, part) => (part === "enabled" ? name : `${name}.${part}`);
  // The flag an experiment goes with by name
  const flagOf = (name) => [name, name.replace(/^exp_/, ""), name.replace(/_experiment$/, "")].find((each) => Object.hasOwn(figma, each));
  const isExperiment = (config) => isObject(config) && "is_user_in_experiment" in config;
  const changesOf = ({ flags, variants = {} }) => JSON.stringify([flags, variants]);
  const patch = (options) => {
    if (!isObject(options)) return;
    const flags = isObject(options.feature_flags) ? options.feature_flags : null;
    const statsig = isObject(options.labmate_data?.statsig) ? options.labmate_data.statsig : null;
    if (!flags && !statsig) return;
    if (!figma) {
      // Read from where Figma's code will read them (see the module's notes)
      const labmate = flags?.labmate_data_statsig_client_reads === true && statsig;
      figma = Object.create(null);
      for (const name of new Set([...Object.keys(statsig ?? {}), ...Object.keys(flags ?? {})])) {
        figma[name] = (labmate ? statsig[name] : flags?.[name]) === true;
      }
      signedIn = !!options.user_data?.id;
      // The changes are written whether or not these can be read
      try {
        readExperiments(options.statsig_bootstrap_values);
      } catch {}
    }
    // Signed in, Statsig's client starts from these and Figma asks it for
    // most of its gates (`getFeatureGate`)
    const boot = options.statsig_bootstrap_values;
    const sets = [boot].flat().filter(isObject);
    const gateSets = sets.filter((values) => isObject(values.feature_gates));
    const isFlag = (name) => Object.hasOwn(figma, name);
    // An experiment set by itself has the last word over a flag's
    const changes = [...Object.entries(state.flags), ...Object.entries(state.variants ?? {})].sort(([a], [b]) => isFlag(b) - isFlag(a));
    for (const [name, on] of changes) {
      // The sets `readExperiments` reads, so a flag switches every one it names
      for (const values of sets) {
        if (!isObject(values.dynamic_configs)) continue;
        const configOf = (each) => values.dynamic_configs[gateKey(each, values.hash_used)];
        let pairs = pairsOf(name).filter(([each]) => isExperiment(configOf(each)));
        if (!isFlag(name) && !pairs.length) {
          // Figma sent none, so it's made
          const pair = pairsOf(name).at(-1);
          const key = gateKey(pair[0], values.hash_used);
          if (key == null || values.dynamic_configs[key]) continue;
          values.dynamic_configs[key] = { name: key, value: {}, rule_id: "", group: "", is_device_based: false, is_user_in_experiment: false, is_experiment_active: false, secondary_exposures: [] };
          pairs = [pair];
        }
        for (const [each, linked] of pairs) {
          const config = configOf(each);
          const part = linked ?? switchOf(config.value);
          if (!part) continue;
          // How Statsig marks a value set by hand, which Figma takes from
          // an account that isn't in the experiment too. It then takes every
          // part, so the one a flag decided until now gets the flag's value
          if (!String(config.rule_id).endsWith(":id_override")) {
            const flag = flagOf(each);
            const its = flag && switchOf(config.value);
            if (its && typeof config.value[its] === "boolean") config.value = { ...config.value, [its]: figma[flag] };
            config.rule_id = `${config.rule_id}:id_override`;
          }
          config.value = { ...config.value, [part]: on };
          // `name.part` is one experiment's, and `name` is another's only
          // if it has a dot itself
          if (!isFlag(name)) break;
        }
      }
      if (typeof on !== "boolean") continue;
      if (flags) flags[name] = on;
      if (statsig) statsig[name] = on;
      for (const values of gateSets) {
        const key = gateKey(name, values.hash_used);
        if (key == null) continue;
        const gate = values.feature_gates[key];
        if (isObject(gate)) gate.value = on;
        else values.feature_gates[key] = { name: key, value: on, rule_id: "default", id_type: "userID", secondary_exposures: [] };
      }
    }
    applied = changesOf(state);
  };
  const readExperiments = (boot) => {
    for (const values of [boot].flat()) {
      if (!isObject(values?.dynamic_configs)) continue;
      hashUsed = values.hash_used;
      for (const [key, config] of Object.entries(values.dynamic_configs)) {
        if (!isExperiment(config)) continue;
        // In it, or put in a group of it by hand
        const enrolled = (config.is_experiment_active === true && config.is_user_in_experiment === true) || String(config.rule_id).endsWith(":id_override");
        experiments.set(key, { value: isObject(config.value) ? { ...config.value } : null, enrolled });
      }
    }
    for (const name of Object.keys(figma)) {
      for (const [each, linked] of pairsOf(name)) {
        const experiment = experiments.get(gateKey(each, hashUsed));
        const part = experiment && (linked ?? switchOf(experiment.value));
        if (!part) continue;
        (switches[name] ??= []).push(each);
        linkedTo[rowOf(each, part)] = name;
        const on = experiment.value?.[part];
        // A linked one adds to its flag, any other replaces it
        if (linked) figma[name] ||= on === true;
        else if (experiment.enrolled && typeof on === "boolean") figma[name] = on;
      }
    }
  };
  // The experiments' parts with no flag, by name, and whether they're on,
  // and the names of the experiments they're from. A name is one of
  // `known`, found on another page, or in a module loaded since the last
  // time, and an experiment's if its hash is
  const alone = Object.create(null);
  const names = new Set();
  const searched = new Set();
  const findExperiments = (known) => {
    if (!experiments.size) return;
    const paired = new Set(Object.keys(figma).flatMap((name) => pairsOf(name).map(([each, part]) => (part ? `${each}.${part}` : each))));
    const seen = new Set();
    const look = (name) => {
      if (seen.has(name)) return;
      seen.add(name);
      const experiment = experiments.get(gateKey(name, hashUsed));
      if (!experiment) return;
      names.add(name);
      const flags = paired.has(name) ? switchOf(experiment.value) : null;
      for (const part of booleansOf(experiment.value)) {
        if (part === flags || paired.has(`${name}.${part}`)) continue;
        alone[rowOf(name, part)] = experiment.value[part];
      }
    };
    for (const name of known) {
      look(name);
      // Or a row's, `name.part`
      if (name.includes(".")) look(name.slice(0, name.lastIndexOf(".")));
    }
    let modules = null;
    window.rspackChunk_figma_web_bundler?.push([[Symbol("ligma")], {}, (require) => (modules = require.m)]);
    for (const id in modules) {
      if (searched.has(id)) continue;
      searched.add(id);
      for (const [, name] of Function.prototype.toString.call(modules[id]).matchAll(/"([A-Za-z0-9][\w.-]{4,127})"/g)) look(name);
    }
  };
  // Those of `known` whose experiment is here without the part they name,
  // as before it starts
  const unsetOf = (known) =>
    known.filter((name) => {
      if (Object.hasOwn(figma, name)) return false;
      const here = pairsOf(name)
        .map(([each, part]) => [experiments.get(gateKey(each, hashUsed)), part])
        .filter(([experiment]) => experiment);
      return here.length > 0 && !here.some(([{ value }, part]) => typeof value?.[part] === "boolean");
    });
  // What Figma sent for each experiment found, the parts Settings can show
  const sentParts = () =>
    Object.fromEntries(
      [...names].map((name) => {
        const parts = Object.entries(experiments.get(gateKey(name, hashUsed))?.value ?? {});
        return [name, Object.fromEntries(parts.filter(([, value]) => typeof value === "boolean" || Number.isFinite(value) || (typeof value === "string" && value.length <= 128)))];
      }),
    );
  let options = window.INITIAL_OPTIONS;
  try {
    patch(options);
    Object.defineProperty(window, "INITIAL_OPTIONS", {
      configurable: true,
      enumerable: true,
      get: () => options,
      set: (next) => {
        options = next;
        try {
          patch(next);
        } catch {}
      },
    });
  } catch {}

  let reloading = false;
  let reloadWhenShown = false;
  const stale = () => figma && applied !== changesOf(state);
  // Says what it did, for Ligma's log
  const reload = () => {
    if (!figma) return "no flags";
    if (reloading) return "reloading";
    if (!stale()) return "up to date";
    if (document.visibilityState !== "visible") {
      reloadWhenShown = true;
      return "once shown";
    }
    reloading = true;
    location.reload();
    return "reloading";
  };
  const sync = () => {
    try {
      const stored = JSON.parse(localStorage.getItem(KEY));
      if (stored?.rev > state.rev) state = stored;
    } catch {}
  };
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState !== "visible") return;
    sync();
    if (reloadWhenShown) reload();
  });
  // For the page's next load too
  const set = (next) => {
    state = next;
    try {
      localStorage.setItem(KEY, JSON.stringify(next));
    } catch {}
  };
  Object.defineProperty(window, "__ligmaFigmaFlags", {
    value: {
      read: (known = []) => {
        if (!figma) return null;
        try {
          findExperiments(known);
        } catch {}
        return { flags: { ...alone, ...figma }, experiments: Object.keys(alone), experimentNames: [...names], switches: { ...switches }, linked: { ...linkedTo }, sent: sentParts(), unset: unsetOf(known), signedIn };
      },
      set,
      reload,
      // Loaded with other flags, and not yet asked to reload
      waiting: () => !!stale() && !reloadWhenShown && !reloading,
      // As the tab is shown: `next` may be newer than what it has, if it
      // was suspended, and files were asked to reload with `requested`
      shown: (next, requested) => {
        if (next.rev > state.rev) set(next);
        if (requested >= state.rev) reload();
      },
    },
  });
})()"##;

/// What a part of an experiment can be: on or off, or what picks a version
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Part {
    Switch(bool),
    Number(serde_json::Number),
    Text(String),
}

/// A version picked in Settings, for a part that isn't on or off
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Variant {
    Number(serde_json::Number),
    Text(String),
}

/// The flags switched in Settings,
static FLAGS: Mutex<BTreeMap<String, bool>> = Mutex::new(BTreeMap::new());
/// the versions picked,
static VARIANTS: Mutex<BTreeMap<String, Variant>> = Mutex::new(BTreeMap::new());
/// and when they last changed, for `PAGE_JS` to tell them from older ones
/// in `localStorage`. Launch counts as a change
static REV: AtomicU64 = AtomicU64::new(0);
/// The `REV` files were last asked to reload with, for those that couldn't
/// be told then (see `on_shown`)
static RELOAD_REV: AtomicU64 = AtomicU64::new(0);

/// Where the last list read is kept
const CACHE: &str = "figma-flags.json";
/// How long a tab has to answer
const READ_TIMEOUT: Duration = Duration::from_secs(2);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}

fn state() -> String {
    let flags = serde_json::to_string(&*FLAGS.lock().unwrap()).unwrap();
    let variants = serde_json::to_string(&*VARIANTS.lock().unwrap()).unwrap();
    format!(r#"{{"flags":{flags},"variants":{variants},"rev":{}}}"#, REV.load(Ordering::Relaxed))
}

/// Flags Figma would never name: kept out of the settings, in case the page
/// that sent them isn't Figma's. `__proto__` can't be set by name in the
/// pages' scripts
fn is_flag_name(name: &str) -> bool {
    (1..=128).contains(&name.len()) && name != "__proto__" && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

/// Call at launch, before any tab
pub fn init(settings: &Settings) {
    *FLAGS.lock().unwrap() = settings.figma_flags.clone();
    *VARIANTS.lock().unwrap() = settings.figma_variants.clone();
    REV.store(now(), Ordering::Relaxed);
}

/// `PAGE_JS`, for a new Figma tab
pub fn page_js() -> String {
    PAGE_JS.replace("__LIGMA_FIGMA_FLAGS__", &state())
}

/// Sends changed flags to every loaded tab, for its next load
pub fn apply_settings(app: &AppHandle, settings: &Settings) {
    {
        let mut flags = FLAGS.lock().unwrap();
        let mut variants = VARIANTS.lock().unwrap();
        if *flags == settings.figma_flags && *variants == settings.figma_variants {
            return;
        }
        *flags = settings.figma_flags.clone();
        *variants = settings.figma_variants.clone();
    }
    REV.store(now(), Ordering::Relaxed);
    let script = format!("window.__ligmaFigmaFlags?.set({})", state());
    for webview in crate::tabs::scriptable_tabs(app) {
        let _ = webview.eval(&script);
    }
}

/// For a tab as it's shown. One suspended when files were asked to reload,
/// which can't run scripts, missed it, and its flags too
pub fn on_shown(webview: &Webview) {
    let script = format!("window.__ligmaFigmaFlags?.shown({}, {})", state(), RELOAD_REV.load(Ordering::Relaxed));
    let _ = webview.eval(&script);
}

/// Figma's flags for this account, before Ligma's changes
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub flags: BTreeMap<String, bool>,
    /// Those of `flags` that are experiments with no flag of their own
    #[serde(default)]
    pub experiments: Vec<String>,
    /// Every experiment's name found so far. A page only has the names in
    /// the code it's loaded, so it's given these too
    #[serde(default)]
    pub experiment_names: BTreeSet<String>,
    /// The experiments a flag switches too, by the flag's name
    #[serde(default)]
    pub switches: BTreeMap<String, Vec<String>>,
    /// The flag that goes with each of those, by the name of the part it
    /// switches, as in `experiments`
    #[serde(default)]
    pub linked: BTreeMap<String, String>,
    /// The parts Figma sent of each experiment found on the page
    #[serde(default)]
    pub sent: BTreeMap<String, BTreeMap<String, Part>>,
    /// Read from a signed-in page: the account's own values. Otherwise
    /// those Figma gives everyone signed out
    pub signed_in: bool,
    /// When, in milliseconds since 1970
    #[serde(default)]
    pub read_at: u64,
}

/// What the settings window gets: the list, and whether an open file is
/// still to reload for changes made to it
#[derive(Serialize)]
pub struct Listed {
    #[serde(flatten)]
    catalog: Catalog,
    /// Names asked about that are experiments' here, with no value to
    /// switch yet
    unset: Vec<String>,
    waiting: bool,
}

/// What a tab's `read()` sends
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Read {
    flags: BTreeMap<String, bool>,
    experiments: Vec<String>,
    experiment_names: Vec<String>,
    switches: BTreeMap<String, Vec<String>>,
    linked: BTreeMap<String, String>,
    sent: BTreeMap<String, BTreeMap<String, Part>>,
    unset: Vec<String>,
    signed_in: bool,
}

/// Asks a page for its flags, and for the experiments among `known`
fn read_script(known: &BTreeSet<String>) -> String {
    let known: Vec<&String> = known.iter().filter(|name| is_flag_name(name)).collect();
    format!("window.__ligmaFigmaFlags?.read({}) ?? null", serde_json::to_string(&known).unwrap())
}

/// Figma's flags from the first loaded tab that has them, the active
/// file's first, and the experiments among `known`. Blocks for each tab's
/// answer. With those of `known` that are `Listed::unset`
fn read_from_tabs(app: &AppHandle, known: &BTreeSet<String>) -> Option<(Catalog, Vec<String>)> {
    let script = read_script(known);
    let mut tabs = crate::tabs::scriptable_tabs(app);
    if let Some(active) = crate::tabs::active_file(app) {
        tabs.retain(|webview| webview.label() != active.webview.label());
        tabs.insert(0, active.webview);
    }
    for webview in tabs {
        let (tx, rx) = std::sync::mpsc::channel();
        if webview.eval_with_callback(&script, move |json| drop(tx.send(json))).is_err() {
            continue;
        }
        let Ok(json) = rx.recv_timeout(READ_TIMEOUT) else {
            continue;
        };
        let Ok(Some(read)) = serde_json::from_str::<Option<Read>>(&json) else {
            continue;
        };
        let flags: BTreeMap<String, bool> = read.flags.into_iter().filter(|(name, _)| is_flag_name(name)).collect();
        if !flags.is_empty() {
            let experiments = read.experiments.into_iter().filter(|name| flags.contains_key(name)).collect();
            let experiment_names = read.experiment_names.into_iter().filter(|name| is_flag_name(name)).collect();
            let mut switches = read.switches;
            switches.retain(|flag, experiments| flags.contains_key(flag) && experiments.iter().all(|name| is_flag_name(name)));
            let mut linked = read.linked;
            linked.retain(|part, flag| is_flag_name(part) && flags.contains_key(flag));
            let mut sent = read.sent;
            sent.retain(|name, parts| {
                parts.retain(|part, _| is_flag_name(part));
                is_flag_name(name)
            });
            return Some((Catalog { flags, experiments, experiment_names, switches, linked, sent, signed_in: read.signed_in, read_at: now() }, read.unset));
        }
    }
    None
}

/// Whether a loaded tab has other flags than Settings has now, and hasn't
/// been asked to reload yet. Tabs are asked together, and have
/// `READ_TIMEOUT` between them to answer
fn waiting_in_tabs(app: &AppHandle) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut asked = 0;
    for webview in crate::tabs::scriptable_tabs(app) {
        let tx = tx.clone();
        if webview.eval_with_callback("window.__ligmaFigmaFlags?.waiting() ?? false", move |json| drop(tx.send(json))).is_ok() {
            asked += 1;
        }
    }
    drop(tx);
    let deadline = Instant::now() + READ_TIMEOUT;
    for _ in 0..asked {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        match rx.recv_timeout(left) {
            Ok(json) if json == "true" => return true,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    false
}

fn cache_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    Some(app.path().app_cache_dir().ok()?.join(CACHE))
}

fn read_cache(app: &AppHandle) -> Option<Catalog> {
    serde_json::from_str(&std::fs::read_to_string(cache_path(app)?).ok()?).ok()
}

fn write_cache(app: &AppHandle, catalog: &Catalog) {
    let Some(path) = cache_path(app) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(error) = std::fs::write(&path, serde_json::to_string(catalog).unwrap()) {
        log::warn!("Couldn't keep Figma's flags: {error}");
    }
}

/// Figma's flags, for the settings window: from a loaded tab, or the last
/// ones read when no tab has them. None before any Figma page has loaded.
/// `names`, from figma-flags or a file being imported, may have experiments
/// not found yet
#[tauri::command]
pub async fn get_figma_flags(app: AppHandle, webview: Webview, names: Option<Vec<String>>) -> Option<Listed> {
    if !crate::settings::from_settings_window(&webview) {
        return None;
    }
    let (read, waiting) = {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let found = read_cache(&app).map(|catalog| catalog.experiment_names).unwrap_or_default();
            let mut known = found.clone();
            known.extend(FLAGS.lock().unwrap().keys().cloned());
            known.extend(VARIANTS.lock().unwrap().keys().cloned());
            known.extend(names.unwrap_or_default());
            let read = read_from_tabs(&app, &known).map(|(mut catalog, unset)| {
                catalog.experiment_names.extend(found);
                (catalog, unset)
            });
            (read, waiting_in_tabs(&app))
        })
        .await
        .ok()?
    };
    let (catalog, unset) = match read {
        Some((catalog, unset)) => {
            write_cache(&app, &catalog);
            (catalog, unset)
        }
        None => (read_cache(&app)?, Vec::new()),
    };
    Some(Listed { catalog, unset, waiting })
}

/// Reloads each Figma page that loaded with other flags than Settings has
/// now, once it's on screen
#[tauri::command]
pub async fn reload_figma_flags(app: AppHandle, webview: Webview) {
    if !crate::settings::from_settings_window(&webview) {
        return;
    }
    RELOAD_REV.store(REV.load(Ordering::Relaxed), Ordering::Relaxed);
    for webview in crate::tabs::scriptable_tabs(&app) {
        let label = webview.label().to_owned();
        let _ = webview.eval_with_callback("window.__ligmaFigmaFlags?.reload() ?? null", move |did| {
            log::debug!("Figma flags in {label}: {did}");
        });
    }
}

/// Flags and versions in a file, or picked in Settings
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Exported {
    flags: BTreeMap<String, bool>,
    variants: BTreeMap<String, Variant>,
}

/// The file for `exported`: each flag's name and value, or with versions
/// too, both as in `settings.json`, where a Ligma that doesn't know them
/// still finds the flags
fn export_json(exported: &Exported) -> String {
    let Exported { flags, variants } = exported;
    if variants.is_empty() { serde_json::to_string_pretty(flags) } else { serde_json::to_string_pretty(&serde_json::json!({ "figmaFlags": flags, "figmaVariants": variants })) }.unwrap()
}

/// Saves `flags` and `variants`, the ones changed in Settings or all of
/// them, as a JSON file, where the user picks, suggesting `file` as its
/// name. Ok(false) if the dialog was cancelled
#[tauri::command]
pub async fn export_figma_flags(webview: Webview, flags: BTreeMap<String, bool>, variants: BTreeMap<String, Variant>, file: String) -> Result<bool, String> {
    if !crate::settings::from_settings_window(&webview) {
        return Err("not allowed".into());
    }
    let picked = rfd::AsyncFileDialog::new()
        .set_parent(&webview.window())
        .set_title("Export Figma Flags")
        .set_file_name(file)
        .add_filter("JSON", &["json"])
        .save_file()
        .await;
    let Some(picked) = picked else {
        return Ok(false);
    };
    let json = export_json(&Exported { flags, variants });
    std::fs::write(picked.path(), json + "\n").map_err(|error| format!("Couldn't save the file: {error}"))?;
    Ok(true)
}

/// The flags in an exported file, or in a `settings.json` under
/// `figmaFlags`, and the versions under `figmaVariants`
fn parse_export(json: &str) -> Option<Exported> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let variants = value.get("figmaVariants");
    let flags = match value.get("figmaFlags") {
        Some(flags) => flags.as_object()?.clone(),
        None if variants.is_some() => serde_json::Map::new(),
        None => value.as_object()?.clone(),
    };
    let variants: BTreeMap<String, Variant> = variants.map_or(Some(BTreeMap::new()), |variants| serde_json::from_value(variants.clone()).ok())?;
    let flags = flags.into_iter().map(|(name, on)| Some((name, on.as_bool()?))).collect::<Option<BTreeMap<_, _>>>()?;
    flags.keys().chain(variants.keys()).all(|name| is_flag_name(name)).then_some(Exported { flags, variants })
}

/// Asks for a file Export Figma Flags saved and returns its flags, for
/// Settings to switch. Ok(None) if the dialog was cancelled
#[tauri::command]
pub async fn import_figma_flags(webview: Webview) -> Result<Option<Exported>, String> {
    if !crate::settings::from_settings_window(&webview) {
        return Err("not allowed".into());
    }
    let picked = rfd::AsyncFileDialog::new()
        .set_parent(&webview.window())
        .set_title("Import Figma Flags")
        .add_filter("JSON", &["json"])
        .pick_file()
        .await;
    let Some(picked) = picked else {
        return Ok(None);
    };
    let json = std::fs::read_to_string(picked.path()).map_err(|error| format!("Couldn't read the file: {error}"))?;
    parse_export(&json).map(Some).ok_or_else(|| "That file isn't a list of Figma flags".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_exports_and_settings() {
        let flags = BTreeMap::from([("ai_assistant_nux".to_owned(), true), ("cmd_f_search_worker".to_owned(), false)]);
        let only_flags = Exported { flags: flags.clone(), ..Exported::default() };
        let exported = export_json(&only_flags);
        assert_eq!(exported, serde_json::to_string_pretty(&flags).unwrap());
        assert_eq!(parse_export(&exported).as_ref(), Some(&only_flags));
        let settings = format!(r#"{{"theme":"grove","figmaFlags":{exported}}}"#);
        assert_eq!(parse_export(&settings), Some(only_flags));
        let variants = BTreeMap::from([("exp_a.variant".to_owned(), Variant::Text("banner".into())), ("exp_b.ms".to_owned(), Variant::Number(300.into()))]);
        let both = Exported { flags, variants };
        assert_eq!(parse_export(&export_json(&both)), Some(both));
        assert_eq!(parse_export(r#"{"figmaVariants":{"exp_a.variant":true}}"#), None);
        assert_eq!(parse_export(r#"{"figmaVariants":{"<script>":"a"}}"#), None);
        assert_eq!(parse_export(r#"{"ai_assistant_nux":"yes"}"#), None);
        assert_eq!(parse_export(r#"{"<script>":true}"#), None);
        assert_eq!(parse_export("[]"), None);
    }

    #[test]
    fn asks_for_known_names() {
        let known = ["exp_a", "GM-Q3.part", "\"]);alert(1)//"].map(str::to_owned).into();
        assert_eq!(read_script(&known), r#"window.__ligmaFigmaFlags?.read(["GM-Q3.part","exp_a"]) ?? null"#);
        assert_eq!(read_script(&BTreeSet::new()), "window.__ligmaFigmaFlags?.read([]) ?? null");
    }

    #[test]
    fn reads_a_cache_without_experiments() {
        let kept: Catalog = serde_json::from_str(r#"{"flags":{"a":true},"signedIn":true,"readAt":1}"#).unwrap();
        assert!(kept.experiments.is_empty() && kept.experiment_names.is_empty() && kept.switches.is_empty() && kept.linked.is_empty() && kept.sent.is_empty());
        let next = serde_json::to_string(&Catalog { experiment_names: ["exp_a".to_owned()].into(), ..kept }).unwrap();
        assert!(serde_json::from_str::<Catalog>(&next).unwrap().experiment_names.contains("exp_a"));
    }

    #[test]
    fn flag_names_are_figmas() {
        assert!(is_flag_name("ai_assistant_nux"));
        assert!(is_flag_name("ui3p_collab_tool_shortcuts_in_fd"));
        assert!(!is_flag_name(""));
        assert!(!is_flag_name("<script>"));
        assert!(!is_flag_name("__proto__"));
        assert!(!is_flag_name(&"a".repeat(129)));
    }
}
