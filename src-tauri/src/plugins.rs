//! Development plugins: Figma plugins on this computer, imported from their
//! `manifest.json` like the Figma desktop app's Plugins > Development >
//! Import plugin from manifest…, which figma.com doesn't have
//!
//! The list is `plugins.json` next to `settings.json`, and Settings >
//! Plugins (`dist/settings.html`) imports, switches on and off, and removes
//! them. Enabled plugins show in Figma's own Actions panel, under Plugins &
//! widgets, like in the desktop app: marked Development, with a Development
//! filter that lists only them and Import from manifest…, and Remove in
//! their … menu. `PAGE_JS` draws them there and reports clicks by opening
//! `SIGNAL_HOST` links, which `on_signal` handles. It also puts them, and
//! the plugins and widgets saved to the user's Figma account, in the
//! editor's left rail
//!
//! Figma's web editor offers its plugin API on the page as `window.figma`,
//! for the developer console, in files the user can edit. `RUNNER_JS` runs
//! the plugin's `main` against it, with `__html__` and `__uiFiles__` from
//! its `ui`, so `figma.showUI` and messages to and from the UI work as in
//! the desktop app. Unlike there, the code isn't sandboxed: it runs with
//! the page's own access, which Settings says. The files are read on every
//! run, so a rebuilt plugin runs its new code

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager, Url, Webview, Window};
use tauri_plugin_opener::OpenerExt;

const FILE: &str = "plugins.json";

/// An imported plugin, as kept in `plugins.json`
#[derive(Clone, Deserialize, Serialize)]
struct Entry {
    /// Its `manifest.json`
    manifest: PathBuf,
    enabled: bool,
}

/// What a manifest says, with paths resolved next to it
struct Manifest {
    name: String,
    id: Option<String>,
    main: PathBuf,
    ui: Ui,
    /// Editors it runs in: "figma", "figjam", "dev", "slides", "buzz"
    editor_types: Vec<String>,
    /// Its menu's commands as (text, command), submenus flattened into
    /// "Submenu › Command", and None for a separator. Empty if it has no
    /// menu
    commands: Vec<Option<(String, String)>>,
}

enum Ui {
    None,
    /// One page, the plugin's `__html__`
    Page(PathBuf),
    /// Named pages, its `__uiFiles__`
    Pages(Vec<(String, PathBuf)>),
}

/// Reads and checks the manifest at `path`
fn read_manifest(path: &Path) -> Result<Manifest, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("Can't read manifest.json: {error}"))?;
    let json: Value = serde_json::from_str(&text).map_err(|error| format!("manifest.json isn't valid JSON: {error}"))?;
    let dir = path.parent().unwrap_or(Path::new(""));
    let name = json["name"].as_str().filter(|name| !name.trim().is_empty());
    let name = name.ok_or("manifest.json has no name")?.trim().to_owned();
    if json["containsWidget"].as_bool() == Some(true) || json.get("widgetApi").is_some() {
        return Err("Widgets aren't supported, only plugins".into());
    }
    let main = json["main"].as_str().ok_or("manifest.json has no main")?;
    let ui = match &json["ui"] {
        Value::String(page) => Ui::Page(dir.join(page)),
        Value::Object(pages) => Ui::Pages(
            pages
                .iter()
                .filter_map(|(name, page)| Some((name.clone(), dir.join(page.as_str()?))))
                .collect(),
        ),
        _ => Ui::None,
    };
    let editor_types = match json["editorType"].as_array() {
        Some(types) => types.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect(),
        None => vec!["figma".to_owned()],
    };
    let mut commands = Vec::new();
    if let Some(menu) = json["menu"].as_array() {
        flatten_menu(menu, "", &mut commands);
    }
    Ok(Manifest {
        name,
        id: json["id"].as_str().map(str::to_owned),
        main: dir.join(main),
        ui,
        editor_types,
        commands,
    })
}

fn flatten_menu(menu: &[Value], prefix: &str, commands: &mut Vec<Option<(String, String)>>) {
    for item in menu {
        if item["separator"].as_bool() == Some(true) {
            commands.push(None);
            continue;
        }
        let Some(name) = item["name"].as_str() else {
            continue;
        };
        let text = format!("{prefix}{name}");
        if let Some(submenu) = item["menu"].as_array() {
            flatten_menu(submenu, &format!("{text} › "), commands);
        } else if let Some(command) = item["command"].as_str() {
            commands.push(Some((text, command.to_owned())));
        }
    }
}

/// Why a readable manifest's plugin can't run yet, if it can't
fn problem(manifest: &Manifest) -> Option<String> {
    let file = |path: &Path| path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    if !manifest.main.is_file() {
        return Some(format!("{} not found. Build the plugin first.", file(&manifest.main)));
    }
    let pages = match &manifest.ui {
        Ui::None => vec![],
        Ui::Page(page) => vec![page],
        Ui::Pages(pages) => pages.iter().map(|(_, page)| page).collect(),
    };
    pages.into_iter().find(|page| !page.is_file()).map(|page| format!("{} not found", file(page)))
}

fn path(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_config_dir().ok()?.join(FILE))
}

fn load(app: &AppHandle) -> Vec<Entry> {
    path(app)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, entries: &[Entry]) -> Result<(), String> {
    let path = path(app).ok_or("No config folder")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    crate::whole::write(&path, &serde_json::to_string_pretty(entries).unwrap()).map_err(|e| e.to_string())?;
    push(app);
    // Settings, if open, lists them too
    if let Some(window) = app.get_webview_window(crate::settings::WINDOW) {
        let _ = window.eval("window.showPlugins?.()");
    }
    Ok(())
}

/// Origin of the links `PAGE_JS` opens to report a click
pub const SIGNAL_HOST: &str = "plugins.ligma.invalid";

/// A secret for this run of Ligma, in `PAGE_JS` and every link it opens, so
/// only that script can run or remove plugins: other frames, like plugin
/// UIs, can open links too but can't read it
fn token() -> &'static str {
    static TOKEN: OnceLock<String> = OnceLock::new();
    TOKEN.get_or_init(|| {
        use std::hash::{BuildHasher, Hasher};
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_nanos());
        (0..2)
            .map(|round| {
                let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
                hasher.write_u128(nanos + round);
                format!("{:016x}", hasher.finish())
            })
            .collect()
    })
}

/// Initialization script for Figma tabs (see `PAGE_JS`)
pub fn page_js() -> String {
    PAGE_JS.replace("__LIGMA_TOKEN__", token())
}

/// What `PAGE_JS` shows of the enabled plugins
fn page_list(app: &AppHandle) -> Value {
    let plugins = load(app)
        .into_iter()
        .filter(|entry| entry.enabled)
        .map(|entry| {
            let plugin = describe(&entry);
            let (editor_types, commands) = match read_manifest(&entry.manifest) {
                Ok(manifest) => (manifest.editor_types, manifest.commands),
                Err(_) => (vec!["figma".to_owned()], vec![]),
            };
            serde_json::json!({
                "manifest": plugin.manifest,
                "name": plugin.name,
                "folder": plugin.folder,
                "editorTypes": editor_types,
                "commands": commands,
                "problem": plugin.problem,
            })
        })
        .collect();
    Value::Array(plugins)
}

/// The script sending `PAGE_JS` the enabled plugins, what the left rail
/// shows and which tab the Actions panel opens on
fn page_update(app: &AppHandle) -> String {
    let list = page_list(app);
    let settings = crate::settings::current(app);
    let rail = serde_json::json!({ "plugins": settings.rail_plugins, "widgets": settings.rail_widgets });
    let plugins_tab = settings.actions_plugins_tab;
    format!("window.__ligmaDevPlugins?.set({list}, {rail}, {plugins_tab})")
}

/// Sends them to Figma tab `webview`
pub fn push_to(webview: &Webview) {
    let _ = webview.eval(page_update(webview.app_handle()));
}

/// Sends them to every loaded Figma tab
pub fn push(app: &AppHandle) {
    let script = page_update(app);
    for webview in crate::tabs::scriptable_tabs(app) {
        let _ = webview.eval(&script);
    }
}

/// A click in the Actions panel, from `PAGE_JS` in tab `tab`:
/// `/run?manifest=…&command=…`, `/remove?manifest=…` or `/import`
pub fn on_signal(app: &AppHandle, tab: u32, url: &Url) {
    let param = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    if param("token").as_deref() != Some(token()) {
        return;
    }
    let manifest = param("manifest").map(PathBuf::from);
    match url.path() {
        "/run" => {
            let known = load(app).into_iter().any(|entry| entry.enabled && Some(&entry.manifest) == manifest.as_ref());
            if let (true, Some(manifest)) = (known, manifest) {
                run(app, tab, &manifest, param("command").filter(|command| !command.is_empty()));
            }
        }
        "/remove" => {
            let mut entries = load(app);
            entries.retain(|entry| Some(&entry.manifest) != manifest.as_ref());
            if let Err(error) = save(app, &entries) {
                log::error!("Couldn't remove plugin: {error}");
            }
        }
        "/import" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let Some(window) = crate::tabs::focused_window(&app) else {
                    return;
                };
                if let Err(error) = import(&app, &window).await {
                    crate::prompt::show(&app, "Couldn't import plugin", error, &["OK"], |_| {});
                }
            });
        }
        _ => {}
    }
}

/// The script that runs a plugin, from `RUNNER_JS`, its code and what it's
/// given
fn script(manifest: &Manifest, command: Option<String>) -> Result<String, String> {
    let read = |path: &Path| {
        std::fs::read_to_string(path).map_err(|error| format!("Can't read {}: {error}", path.display()))
    };
    let code = read(&manifest.main)?;
    let (html, ui_files) = match &manifest.ui {
        Ui::None => (Value::Null, Value::Null),
        Ui::Page(page) => (Value::String(read(page)?), Value::Null),
        Ui::Pages(pages) => {
            let mut files = serde_json::Map::new();
            for (name, page) in pages {
                files.insert(name.clone(), Value::String(read(page)?));
            }
            (Value::Null, Value::Object(files))
        }
    };
    let spec = serde_json::json!({
        "name": manifest.name,
        // Keeps each plugin's `figma.clientStorage` apart
        "storage": manifest.id.clone().unwrap_or_else(|| manifest.name.clone()),
        "editorTypes": manifest.editor_types,
        "command": command.unwrap_or_default(),
        "html": html,
        "uiFiles": ui_files,
    });
    // The code goes in as written, not through `eval`, which Figma's
    // content security policy may block. A new line ends a last `//`
    // comment
    let runner = RUNNER_JS.replace("__FIND_HOST__", FIND_HOST_JS);
    Ok(format!(
        "({runner})({spec}, function (figma, __html__, __uiFiles__, setTimeout, setInterval, clearTimeout, clearInterval) {{\n{code}\n}})"
    ))
}

/// Runs the plugin at `manifest` in tab `tab`, with menu command `command`
fn run(app: &AppHandle, tab: u32, manifest_path: &Path, command: Option<String>) {
    let manifest = match read_manifest(manifest_path) {
        Ok(manifest) => manifest,
        Err(error) => return fail(app, "this plugin", &error),
    };
    if let Some(problem) = problem(&manifest) {
        return fail(app, &manifest.name, &problem);
    }
    let script = match script(&manifest, command) {
        Ok(script) => script,
        Err(error) => return fail(app, &manifest.name, &error),
    };
    let Some(webview) = crate::tabs::scriptable(app, tab) else {
        return;
    };
    let (handle, name) = (app.clone(), manifest.name.clone());
    let result = webview.eval_with_callback(script, move |result| {
        let message = match serde_json::from_str::<Value>(&result).ok().as_ref().and_then(Value::as_str) {
            Some("ok") => return,
            Some("unavailable") => "Plugins run in files you can edit, once they've loaded, and not while another plugin is running.",
            Some("reload") => "Figma's plugin connection in this tab was closed. Reload the tab (right-click it, then Reload) and try again.",
            // A syntax error stops the whole script, so nothing comes back
            _ => "Its code couldn't be loaded. Check that main in manifest.json points to built JavaScript.",
        };
        fail(&handle, &name, message);
    });
    if let Err(error) = result {
        log::error!("Couldn't run plugin {}: {error}", manifest.name);
    }
}

fn fail(app: &AppHandle, name: &str, message: &str) {
    log::warn!("Plugin {name} didn't run: {message}");
    crate::prompt::show(app, &format!("Couldn't run {name}"), message, &["OK"], |_| {});
}

/// Finds Figma's own code that closes the console plugin API and makes a
/// new one, by text in its modules, as `{ isConsole, close, reset }`, or
/// null. Pages keep it in `window.__ligmaPluginHost`
pub const FIND_HOST_JS: &str = r#"() => {
  const chunks = globalThis.rspackChunk_figma_web_bundler ?? globalThis.webpackChunk_figma_web_bundler;
  let require;
  try {
    chunks?.push([[Symbol("ligma")], {}, (r) => { require = r; }]);
  } catch {}
  if (!require?.m) return null;
  const id = Object.keys(require.m).find((id) => String(require.m[id].__ligmaFactory ?? require.m[id]).includes("Did not close the previous plugin"));
  if (id == null) return null;
  const fns = Object.values(require(id)).filter((v) => typeof v === "function");
  const text = (fn) => Function.prototype.toString.call(fn);
  const host = {
    isConsole: fns.find((fn) => /^function \w*\(\)\{return \w+\?\.type==="global"\}$/.test(text(fn))),
    close: fns.find((fn) => text(fn).includes("closePluginFunc") && text(fn).includes('"global"===')),
    reset: fns.find((fn) => text(fn).includes("resetGlobalPluginAPI?.(")),
  };
  return host.isConsole && host.close && host.reset ? host : null;
}"#;

/// Runs a plugin's code against Figma's console plugin API, `window.figma`,
/// and returns "ok", "unavailable" (no API: the file can't be edited, isn't
/// loaded, or another plugin is running) or "reload" (the API was closed
/// and can't be had again)
///
/// The API lasts until a plugin closes it, and closing the plugin window's
/// X closes it for good, so each run starts on a new one: Figma's own code
/// closes the old one and makes another, as it does after a plugin from its
/// menu ends. Ligma finds that code by text in Figma's modules, and without
/// it falls back on the API as it is. While a plugin from Figma's menu is
/// open, `window.figma` is instead a stand-in for debugging that plugin
/// (Figma's "CONSOLE_SHIM", which refuses `figma.ui.onmessage`), so that
/// plugin is closed first, as Figma does when another plugin starts
///
/// The plugin gets the API with `figma.command`, the `run` and `close`
/// events, `closePlugin`, its own `clientStorage` and timers that stop when
/// it closes. `showUI` titles the window with the plugin's name
const RUNNER_JS: &str = r#"(spec, main) => {
  const host = window.__ligmaPluginHost ??= (__FIND_HOST__)();
  const alive = (api) => {
    try {
      return api != null && api.currentPage != null;
    } catch {
      return false;
    }
  };
  // A new API, unless a plugin from Figma's menu holds it
  const renew = () => {
    if (!host?.isConsole()) return;
    host.close();
    host.reset();
  };

  // The stand-in for a running plugin from Figma's menu
  const isStandIn = (api) => {
    try {
      api.ui.onmessage;
      return false;
    } catch (error) {
      return /developer tools console/.test(error?.message ?? "");
    }
  };

  const begin = (api) => {
  const PRODUCTS = { figma: "Figma Design", figjam: "FigJam", dev: "Dev Mode", slides: "Figma Slides", buzz: "Figma Buzz" };
  if (!spec.editorTypes.includes(api.editorType)) {
    api.notify(`${spec.name} doesn't run in ${PRODUCTS[api.editorType] ?? api.editorType}`, { error: true });
    return "ok";
  }

  const handlers = { run: new Set(), close: new Set() };
  const forwarded = [];
  const timers = new Set();
  let closed = false;
  let watch;
  const close = () => {
    if (closed) return;
    closed = true;
    clearInterval(watch);
    if (window.__ligmaClosePlugin === close) delete window.__ligmaClosePlugin;
    for (const handler of handlers.close) {
      try { handler(); } catch (error) { console.error(error); }
    }
    for (const [type, handler] of forwarded) {
      try { api.off(type, handler); } catch {}
    }
    for (const [id, clear] of timers) clear(id);
    try { api.ui.close(); } catch {}
    renew();
  };
  window.__ligmaClosePlugin = close;
  // Closing the plugin's window closes the API. Its close handlers still
  // run, and its timers stop
  watch = setInterval(() => { if (!alive(api)) close(); }, 1000);

  const listen = (type, handler, once) => {
    if (type in handlers) {
      const wrapped = once ? (...args) => { handlers[type].delete(wrapped); handler(...args); } : handler;
      wrapped.original = handler;
      handlers[type].add(wrapped);
      return;
    }
    if (once) api.once(type, handler);
    else api.on(type, handler);
    forwarded.push([type, handler]);
  };
  // The console API has no `clientStorage` (it has no plugin ID). Keep
  // each plugin's in figma.com's IndexedDB instead, which clones values
  // like Figma does
  const storagePrefix = `${spec.storage}:`;
  const storage = (mode, use) =>
    new Promise((resolve, reject) => {
      const open = indexedDB.open("ligma-plugins", 1);
      open.onupgradeneeded = () => open.result.createObjectStore("clientStorage");
      open.onerror = () => reject(open.error);
      open.onsuccess = () => {
        const db = open.result;
        const request = use(db.transaction("clientStorage", mode).objectStore("clientStorage"));
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
        request.transaction.oncomplete = () => db.close();
      };
    });
  const failed = (error) => {
    console.error(error);
    api.notify(`${spec.name}: ${error?.message ?? error}`, { error: true });
  };
  const overrides = {
    command: spec.command,
    parameters: { on() {}, off() {}, once() {} },
    closePlugin(message) {
      if (message) api.notify(String(message));
      close();
    },
    showUI(html, options) {
      return api.showUI(html, { title: spec.name, ...options });
    },
    on: (type, handler) => listen(type, handler, false),
    once: (type, handler) => listen(type, handler, true),
    off(type, handler) {
      if (type in handlers) {
        for (const wrapped of handlers[type]) if (wrapped.original === handler) handlers[type].delete(wrapped);
        return;
      }
      api.off(type, handler);
    },
    clientStorage: {
      getAsync: (key) => storage("readonly", (store) => store.get(storagePrefix + key)),
      setAsync: async (key, value) => {
        await storage("readwrite", (store) => store.put(value, storagePrefix + key));
      },
      deleteAsync: async (key) => {
        await storage("readwrite", (store) => store.delete(storagePrefix + key));
      },
      keysAsync: async () => {
        const keys = await storage("readonly", (store) => store.getAllKeys());
        return keys.filter((key) => String(key).startsWith(storagePrefix)).map((key) => key.slice(storagePrefix.length));
      },
    },
  };
  // Over an empty object: the API's own properties are frozen, and a proxy
  // of it would have to return them unchanged
  const figma = new Proxy({}, {
    get(_, key) {
      if (Object.hasOwn(overrides, key)) return overrides[key];
      const value = Reflect.get(api, key);
      return typeof value === "function" ? value.bind(api) : value;
    },
    set: (_, key, value) => Reflect.set(api, key, value),
    has: (_, key) => Object.hasOwn(overrides, key) || Reflect.has(api, key),
  });
  const timer = (start, clear) => (...args) => {
    const id = start(...args);
    timers.add([id, clear]);
    return id;
  };

  try {
    main(
      figma,
      spec.html ?? undefined,
      spec.uiFiles ?? undefined,
      timer(window.setTimeout.bind(window), window.clearTimeout.bind(window)),
      timer(window.setInterval.bind(window), window.clearInterval.bind(window)),
      window.clearTimeout.bind(window),
      window.clearInterval.bind(window),
    );
  } catch (error) {
    failed(error);
    close();
    return "ok";
  }
  // Like Figma: `run` comes after the code has set up its handlers
  window.setTimeout(() => {
    for (const handler of handlers.run) {
      try {
        Promise.resolve(handler({ command: spec.command, parameters: undefined })).catch(failed);
      } catch (error) {
        failed(error);
      }
    }
  });
  return "ok";
  };

  let api = window.figma;
  if (api == null) return "unavailable";
  window.__ligmaClosePlugin?.();
  if (isStandIn(api)) {
    if (!host) return "unavailable";
    // Its closing finishes later; then a new API takes its place. Of those
    // started meanwhile, only the last has it, as one more made would leave
    // the first's running for good
    window.__ligmaStarting = spec;
    (async () => {
      try {
        await (window.__ligmaClosing ??= host.close({}));
      } catch {}
      window.__ligmaClosing = null;
      if (window.__ligmaStarting !== spec) return console.warn(`Ligma: ${spec.name} didn't start, as another plugin was started after it`);
      host.reset();
      const fresh = window.figma;
      if (alive(fresh) && !isStandIn(fresh)) begin(fresh);
      else console.error(`Ligma: couldn't start ${spec.name} after closing the open plugin`);
    })();
    return "ok";
  }
  if (host) {
    renew();
    api = window.figma;
  }
  if (!alive(api)) return host ? "unavailable" : "reload";
  return begin(api);
}"#;

/// Shows the enabled plugins (sent by `push`) in Figma's Actions panel,
/// under Plugins & widgets, the way the desktop app shows development
/// plugins: each with a Development badge, its commands in a menu when it
/// has some, and Remove in its … menu. The panel's filter gets a
/// Development option that lists only them, with Import from manifest…
/// A search on All shows the ones that match first among its results,
/// where Figma lists the saved plugins that match
///
/// Figma's panel is React's, so this only adds its own nodes next to
/// Figma's and styles them with the class names Figma's rows use (taken
/// from a row on screen when there is one). The Development filter hides
/// Figma's rows and relabels the filter button with CSS, leaving Figma's
/// nodes alone. Clicks go to Ligma as `SIGNAL_HOST` links: through
/// `window.open` (`on_new_window`) on Windows and Linux, and on macOS as an iframe
/// load, which WKWebView reports to `on_navigation`
///
/// The editor's left rail gets a button under Figma's for each of these
/// plugins and each plugin and widget saved to the user's account. Clicking
/// one runs it, opens its commands or puts the widget on the canvas;
/// right-clicking opens its … menu: Remove, and for saved ones View
/// details; Ctrl-dragging one moves it, and the order is kept. Saved ones
/// come from Figma's live view of the user's saves (its store until that
/// loads) and run, show their details and are removed through Figma's own
/// code, found by text in its modules
const PAGE_JS: &str = r##"(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window) return;
  const TOKEN = "__LIGMA_TOKEN__";
  const signal = (action, params = {}) => {
    const url = `https://plugins.ligma.invalid/${action}?` + new URLSearchParams({ token: TOKEN, ...params });
    if (navigator.userAgent.includes("Mac")) {
      const frame = document.createElement("iframe");
      frame.style.display = "none";
      frame.src = url;
      document.documentElement.appendChild(frame);
      setTimeout(() => frame.remove(), 1000);
    } else {
      window.open(url, "_blank");
    }
  };

  let plugins = [];
  // What the left rail shows, from Settings
  let railShows = { plugins: true, widgets: true };
  // The Actions panel opens on Plugins & widgets, from Settings
  let pluginsTab = false;
  // The panel was open at the last render
  let actionsOpen = false;
  // The Development filter is on
  let devOnly = false;
  // The rows are among the results of a search on All
  let onAll = false;
  // Figma's own filter: 0 All, 1 Plugins, 2 Widgets
  let figmaFilter = 0;

  // Figma's class names, as seen on 2026-10-24. Rows take theirs from a
  // Figma row on screen, if there is one, in case these change
  const CLASSES = {
    row: "cx_flex--tV5oZ cx_alignCenter--1v4xl cx_bRadius5--JCLrp cx_ml8--SwsTN cx_mr8--aRua- cx_p4--Ckaol cx_flexGrow1--IRFtW cx_flexShrink1--HTMk6 cx_flexBasis0--xUinj",
    rowHover: "cx_colorBgHover--S-Hsw",
    column: "x78zum5 xdt5ytf xh8yej3",
    line: "x78zum5 x6s0dn4 x1qughib xh8yej3",
    button: "x78zum5 x6s0dn4 x1md70p1 x1iyjqo2",
    nameWrap: "x163pfp xy13l1i xw5ewwj",
    name: "xuxw1ft xb3r6kr xlyipyv",
    chevron: "xjbqb8w x1bawvfr",
    menu: "base--dropdown--fDh-M _overlayBase--_overlayBase--lIllh pointing--content--5emtR",
    option: "multilevel--option--6Kfme multilevel--optionBase--9MgmU base--_optionBase--elGk- text--ui2FontSize12--AJ7ld text--_fontBase--Qq3Bi",
    optionActive: "multilevel--optionActive--fVOZg multilevel--optionBase--9MgmU base--_optionBase--elGk- text--ui2FontSize12--AJ7ld text--_fontBase--Qq3Bi",
    optionName: "multilevel--name--XnFDS ellipsis--ellipsis--IdJAr",
    separator: "base--separator--F9VEK",
    separatorLine: "base--separatorLine--7cveq",
    filterOption: "base--option--6qoop base--_optionBase--elGk- text--ui2FontSize12--AJ7ld text--_fontBase--Qq3Bi base--checkableOption--onu9O",
    filterHover: "base--optionHover--2xcwm",
    filterLabel: "xb3r6kr xlyipyv x1lliihq",
    check: "base--check--OK8b1",
  };
  // The Actions panel's list in `root`, which holds its sections of plugins
  // (saved, suggested, from Community) and, first, Ligma's
  const actionsList = (root) => root?.querySelector('[data-testid$="-extensions-section"]')?.parentElement ?? null;
  // The list of results of a search on All, its rows Figma's menu items
  const allResults = (root) => root?.querySelector('[data-testid^="fullscreen-menu-item-"]')?.parentElement?.parentElement ?? null;
  // Plugins & widgets, there while the panel's open
  const TAB = '[data-testid="tab-extensions"]';
  // Figma's rows in either list
  const FIGMA_ROW = '[data-testid="extension-list-item"], button:has(> [data-testid^="fullscreen-menu-item-"])';
  const harvest = (list) => {
    const row = list.querySelector('div[data-testid="extension-list-item"]');
    const button = row?.querySelector("button");
    const name = button?.querySelector("div[aria-label]");
    if (!row || !button || !name) return;
    const tokens = row.className.split(/\s+/);
    CLASSES.row = tokens.filter((token) => !token.includes("colorBgHover")).join(" ");
    CLASSES.column = row.firstElementChild?.className || CLASSES.column;
    CLASSES.line = row.firstElementChild?.firstElementChild?.className || CLASSES.line;
    CLASSES.button = button.className;
    CLASSES.nameWrap = name.parentElement.className;
    CLASSES.name = name.className;
  };

  const ICONS = {
    plugin: '<svg class="ligma-icon" width="20" height="20" viewBox="0 0 20 20" fill="none" stroke="currentColor"><rect x=".5" y=".5" width="19" height="19" rx="4.5" stroke-dasharray="2.5 2"/><path d="M8 7 5 10l3 3M12 7l3 3-3 3" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    import: '<svg class="ligma-icon ligma-glyph" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2.5v7M5.5 7 8 9.5 10.5 7"/><path d="M3.5 9.5v2.5a1.5 1.5 0 0 0 1.5 1.5h6a1.5 1.5 0 0 0 1.5-1.5V9.5"/></svg>',
    chevron: '<svg width="16" height="16" fill="none" viewBox="0 0 16 16"><path fill="var(--fpl-icon-color, var(--color-icon))" d="M9.768 6.768a.5.5 0 0 1 .707.707l-2.12 2.121a.5.5 0 0 1-.708 0L5.525 7.475a.5.5 0 0 1 .708-.707l1.768 1.767z"/></svg>',
    dots: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" fill-rule="evenodd" d="M7 11.5a1.5 1.5 0 1 1-3 0 1.5 1.5 0 0 1 3 0m6 0a1.5 1.5 0 1 1-3 0 1.5 1.5 0 0 1 3 0m4.5 1.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3" clip-rule="evenodd"/></svg>',
    check: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" d="M15.584 7.722a.5.5 0 0 1 .832.555l-5 7.5a.502.502 0 0 1-.77.076l-3-3a.5.5 0 0 1 .708-.707l2.568 2.569z"/></svg>',
  };

  // No rule here can have :has() on any element: the browser would work out
  // the whole page's styles again for each element added or removed, as a
  // comment pin coming into view is (see scripts/feel/t_restyle.py)
  const STYLE = `
    #ligma-dev-plugins { display: flex; flex-direction: column; }
    /* It's the first in the list */
    html.ligma-dev-filter #ligma-dev-plugins.ligma-only ~ * { display: none !important; }
    html.ligma-dev-filter #extensions-filter-dropdown-button div > span:first-child { display: none; }
    html.ligma-dev-filter #extensions-filter-dropdown-button div::before { content: "Development"; white-space: nowrap; }
    html.ligma-dev-filter #extensions-filter-dropdown-menu [role="menuitem"][aria-checked="true"]:not([data-ligma-dev]) > svg { visibility: hidden; }
    /* Where Figma's 20px plugin icons go, with their 2px margin */
    .ligma-icon { flex: none; box-sizing: border-box; width: 20px; height: 20px; margin: 2px; color: var(--color-icon-tertiary, var(--color-text-tertiary)); }
    .ligma-icon.ligma-glyph { padding: 2px; color: var(--color-icon-secondary, var(--color-text-secondary)); }
    .ligma-text { min-width: 0; }
    .ligma-name-line { display: flex; align-items: center; gap: 6px; min-width: 0; }
    .ligma-name-line > :first-child { min-width: 0; }
    .ligma-badge { flex: none; padding: 0 4px; border: 1px solid var(--color-border); border-radius: 4px; font-size: 11px; line-height: 14px; color: var(--color-text-secondary); }
    .ligma-path { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; font-size: 11px; line-height: 16px; color: var(--color-text-secondary); }
    .ligma-trail { flex: none; display: flex; align-items: center; }
    .ligma-kind { font-size: 11px; line-height: 16px; color: var(--color-text-tertiary); }
    .ligma-options { display: grid; place-items: center; width: 24px; height: 24px; padding: 0; border: 0; border-radius: 5px; background: none; }
    .ligma-options:hover { background: var(--color-bg-hover, rgba(127, 127, 127, 0.15)); }
    .ligma-row:not(:hover):not(.ligma-open):not(.ligma-selected) .ligma-options { display: none; }
    .ligma-row:hover .ligma-kind, .ligma-row.ligma-open .ligma-kind, .ligma-row.ligma-selected .ligma-kind { display: none; }
    html.ligma-selecting :is(${FIGMA_ROW})[class*="colorBgHover"] { background-color: transparent !important; }
    html.ligma-selecting [data-testid="extension-list-item"] [data-testid="extension-options-button"] { visibility: hidden; }
    .ligma-menu { position: fixed; z-index: 2147483000; max-width: 400px; }
    /* Under Figma's rail buttons, scrolling if they don't fit */
    #ligma-rail { display: flex; flex-direction: column; align-items: center; flex: 0 1 auto; min-height: 0; margin-bottom: auto; overflow-y: auto; scrollbar-width: none; }
    #ligma-rail > button { flex: none; }
    #ligma-rail .ligma-icon { width: 24px; height: 24px; margin: 0; }
    #ligma-rail button.ligma-open > div { background: var(--color-bg-hover, rgba(127, 127, 127, 0.15)); }
    /* Icons grow a little under the pointer, and while picked up */
    #ligma-rail > button > div > * { transition: transform 120ms ease-out; }
    #ligma-rail > button:hover > div > *, #ligma-rail > button.ligma-open > div > *, #ligma-rail > button.ligma-dragging > div > * { transform: scale(1.12); }
    #ligma-rail > button.ligma-dragging { position: relative; z-index: 1; }
    html.ligma-ctrl #ligma-rail > button { cursor: grab; }
    html.ligma-rail-dragging, html.ligma-rail-dragging * { cursor: grabbing !important; }
    @media (prefers-reduced-motion: reduce) { #ligma-rail > button > div > * { transition: none; } }
    .ligma-rail-image { display: block; width: 24px; height: 24px; border-radius: 6px; object-fit: cover; }
    html.ligma-hide-options [data-testid="extensionOptionsDropdown"] { opacity: 0 !important; pointer-events: none !important; }
  `;

  const el = (tag, className = "", html = "") => {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (html) node.innerHTML = html;
    return node;
  };
  const rowButton = (icon) => el("button", CLASSES.button, icon);

  // Which plugins run in this file's editor
  const editorTypes = () =>
    ({ design: ["figma", "dev"], file: ["figma", "dev"], board: ["figjam"], slides: ["slides"], buzz: ["buzz"] })[location.pathname.split("/")[1]] ?? [];

  // Closes the Actions panel, as Figma does when a plugin starts
  const closeActions = () => {
    const button = [...document.querySelectorAll('[aria-label="Actions"]')].find((button) => button.offsetParent);
    if (document.querySelector('[data-testid="tab-extensions"]')) button?.click();
  };

  // A menu like Figma's (the … and command menus) under `anchor`, an
  // element or a rect, or `beside` it, to its right. `items` are [text,
  // action], or null for a separator
  let menu = null;
  let menuOptions = [];
  let menuIndex = -1;
  const activate = (index) => {
    menuIndex = index;
    menuOptions.forEach((option, i) => (option.className = i === index ? CLASSES.optionActive : CLASSES.option));
  };
  const closeMenu = () => {
    menu?.remove();
    menu = null;
    menuOptions = [];
    menuIndex = -1;
    for (const node of document.querySelectorAll(".ligma-open")) node.classList.remove("ligma-open");
  };
  const openMenu = (anchor, items, owner, { alignEnd = false, byKeyboard = false, beside = false } = {}) => {
    closeMenu();
    menu = el("div", `${CLASSES.menu} ligma-menu`);
    menu.setAttribute("role", "menu");
    const list = el("div");
    // No separator first, last or after another
    items = items.filter((item, i) => item || (i > 0 && items[i - 1] && items.slice(i + 1).some(Boolean)));
    for (const item of items) {
      if (!item) {
        list.append(el("div", CLASSES.separator, `<div class="${CLASSES.separatorLine}"></div>`));
        continue;
      }
      const [text, action] = item;
      const option = el("div", CLASSES.option, `<div class="${CLASSES.optionName}"></div>`);
      option.setAttribute("role", "menuitem");
      option.firstChild.textContent = text;
      const index = menuOptions.length;
      option.addEventListener("mouseenter", () => activate(index));
      option.addEventListener("mouseleave", () => activate(-1));
      option.addEventListener("click", (e) => {
        e.stopPropagation();
        closeMenu();
        action();
      });
      list.append(option);
      menuOptions.push(option);
    }
    menu.append(list);
    document.body.append(menu);
    const at = anchor.getBoundingClientRect?.() ?? anchor;
    const size = menu.getBoundingClientRect();
    const below = at.bottom + 4 + size.height > innerHeight ? at.top - size.height - 4 : at.bottom + 4;
    const top = beside ? Math.min(at.top, innerHeight - size.height - 8) : below;
    menu.style.top = `${Math.max(8, top)}px`;
    const left = beside ? at.right + 4 : alignEnd ? at.right - size.width : at.left;
    menu.style.left = `${Math.max(8, Math.min(left, innerWidth - size.width - 8))}px`;
    owner?.classList.add("ligma-open");
    if (byKeyboard) activate(0);
  };
  // A press in the menu mustn't reach Figma or move focus out of its
  // panel, which closes it
  for (const type of ["pointerdown", "mousedown"]) {
    addEventListener(type, (e) => {
      if (!menu) return;
      if (menu.contains(e.target)) {
        e.stopPropagation();
        e.preventDefault();
      } else if (type === "pointerdown") {
        closeMenu();
      }
    }, true);
  }

  // The rows take part in Figma's keyboard selection: Figma selects its
  // first row when the panel opens, ↑ and ↓ move through the rows and
  // Enter runs the selected one. Ligma's rows come first, so they get the
  // selection first, and give it back to Figma's first row past their last
  // (Figma keeps its selection there meanwhile, its highlight hidden). ↑
  // from Figma's first row, or with nothing selected, comes back to them.
  // On All, Figma selects nothing until ↓, so ↓ past their last goes to it
  let selected = -1;
  const rows = () => [...(document.getElementById("ligma-dev-plugins")?.querySelectorAll(".ligma-row") ?? [])];
  const figmaRows = () => [...document.querySelectorAll(FIGMA_ROW)].filter((node) => node.offsetParent);
  const select = (index) => {
    selected = index;
    rows().forEach((node, i) => {
      node.classList.toggle("ligma-selected", i === index);
      node.classList.toggle(CLASSES.rowHover, i === index);
    });
    document.documentElement.classList.toggle("ligma-selecting", index >= 0);
    if (index >= 0) rows()[index]?.scrollIntoView({ block: "nearest" });
  };
  // Pointing at one of Figma's rows selects it, in Figma
  addEventListener("mouseover", (e) => {
    if (selected >= 0 && e.target.closest?.(FIGMA_ROW)) select(-1);
  }, true);

  addEventListener("keydown", (e) => {
    const stop = () => {
      e.preventDefault();
      e.stopPropagation();
    };
    if (menu) {
      if (e.key === "Escape") {
        stop();
        closeMenu();
      } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        stop();
        const step = e.key === "ArrowDown" ? 1 : -1;
        activate(menuIndex < 0 ? (step > 0 ? 0 : menuOptions.length - 1) : (menuIndex + step + menuOptions.length) % menuOptions.length);
      } else if (e.key === "Enter" && menuIndex >= 0) {
        stop();
        menuOptions[menuIndex].click();
      }
      return;
    }
    if (!["ArrowDown", "ArrowUp", "Enter"].includes(e.key)) return;
    if (!onAll && window.__ligmaDom.find(TAB)?.getAttribute("aria-selected") !== "true") return;
    const mine = rows();
    if (!mine.length) return;
    if (selected >= 0) {
      const theirs = figmaRows();
      if (e.key === "ArrowDown" && selected === mine.length - 1 && !devOnly && theirs.length) {
        select(-1);
        if (theirs.some((node) => /colorBgHover/.test(node.className))) stop();
        return;
      }
      stop();
      if (e.key === "Enter") mine[selected].querySelector("button")?.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 0 }));
      else if (e.key === "ArrowUp") select(Math.max(0, selected - 1));
      else if (selected < mine.length - 1) select(selected + 1);
      return;
    }
    if (e.key === "ArrowUp") {
      const theirs = figmaRows();
      const at = theirs.findIndex((node) => /colorBgHover/.test(node.className));
      if (at <= 0) {
        stop();
        select(mine.length - 1);
      }
    }
  }, true);

  const run = (plugin, command) => {
    signal("run", { manifest: plugin.manifest, command: command ?? "" });
    closeActions();
  };
  const commandItems = (plugin) => (plugin.commands ?? []).map((command) => command && [command[0], () => run(plugin, command[1])]);
  const devOptions = (plugin) => [["Remove", () => signal("remove", { manifest: plugin.manifest })]];

  const selectable = (node) => {
    node.addEventListener("mouseenter", () => select(rows().indexOf(node)));
    return node;
  };

  const row = (plugin) => {
    const node = selectable(el("div", `${CLASSES.row} ligma-row`));
    const column = el("div", CLASSES.column);
    const line = el("div", CLASSES.line);
    const button = rowButton(ICONS.plugin);
    const text = el("div", `${CLASSES.nameWrap} ligma-text`);
    const nameLine = el("div", "ligma-name-line");
    const name = el("div", CLASSES.name);
    name.textContent = plugin.problem ? `⚠  ${plugin.name}` : plugin.name;
    if (plugin.problem) node.title = plugin.problem;
    nameLine.append(name, Object.assign(el("span", "ligma-badge"), { textContent: "Development" }));
    const commands = plugin.commands ?? [];
    if (commands.length) nameLine.append(el("span", CLASSES.chevron, ICONS.chevron));
    text.append(nameLine);
    if (devOnly) text.append(Object.assign(el("div", "ligma-path"), { textContent: plugin.folder, title: plugin.folder }));
    button.append(text);
    button.addEventListener("click", (e) => {
      e.stopPropagation();
      if (!commands.length) return run(plugin);
      // From Enter (no mouse), with the first command active
      openMenu(text, commandItems(plugin), node, { byKeyboard: e.detail === 0 });
    });
    const trail = el("div", "ligma-trail");
    if (!devOnly && !onAll) trail.append(Object.assign(el("span", "ligma-kind"), { textContent: "Plugin" }));
    const options = el("button", "ligma-options", ICONS.dots);
    options.setAttribute("aria-label", `More options for ${plugin.name}`);
    options.addEventListener("click", (e) => {
      e.stopPropagation();
      openMenu(options, devOptions(plugin), node, { alignEnd: true });
    });
    trail.append(options);
    line.append(button, trail);
    column.append(line);
    node.append(column);
    return node;
  };

  const importRow = () => {
    const node = selectable(el("div", `${CLASSES.row} ligma-row`));
    const button = rowButton(ICONS.import);
    const text = el("div", CLASSES.nameWrap);
    text.append(Object.assign(el("div", CLASSES.name), { textContent: "Import from manifest…" }));
    button.append(text);
    button.addEventListener("click", (e) => {
      e.stopPropagation();
      signal("import");
    });
    const line = el("div", CLASSES.line);
    line.append(button);
    node.append(line);
    return node;
  };

  // The Development option in the filter's menu, while it's open
  const filterOption = () => {
    const items = document.getElementById("extensions-filter-dropdown-menu")?.firstElementChild;
    if (!items) return;
    let option = items.querySelector("[data-ligma-dev]");
    if (!option) {
      option = el("a", CLASSES.filterOption);
      option.dataset.ligmaDev = "";
      option.setAttribute("role", "menuitem");
      option.tabIndex = -1;
      option.addEventListener("mouseenter", () => option.classList.add(CLASSES.filterHover));
      option.addEventListener("mouseleave", () => option.classList.remove(CLASSES.filterHover));
      option.addEventListener("click", (e) => {
        e.preventDefault();
        e.stopPropagation();
        devOnly = true;
        document.getElementById("extensions-filter-dropdown-button")?.click();
        schedule();
      });
      items.append(option);
    }
    if (option.getAttribute("aria-checked") !== String(devOnly) || !option.firstChild) {
      option.setAttribute("aria-checked", String(devOnly));
      option.innerHTML = (devOnly ? ICONS.check : `<span class="${CLASSES.check}"></span>`) + `<div class="${CLASSES.filterLabel}">Development</div>`;
    }
  };
  // Figma's own filter options turn Development off
  addEventListener("click", (e) => {
    const item = e.target.closest?.('#extensions-filter-dropdown-menu [role="menuitem"]:not([data-ligma-dev])');
    if (!item) return;
    figmaFilter = [...item.parentElement.querySelectorAll('[role="menuitem"]:not([data-ligma-dev])')].indexOf(item);
    devOnly = false;
    schedule();
  }, true);

  // Figma's own code for saved plugins, found by text in its modules like
  // `RUNNER_JS` finds its plugin host. Each piece is looked up when first
  // needed, as some load with the panels that use them, in the page's idle
  // time unless `now`, for a click
  const SIGNS = {
    store: "This API is intended only for debugging",
    runner: "runExtensionMenuAction: Expected PluginsMenuArgs",
    shortcuts: "[CustomKeyboardShortcuts] no menu action found",
    setup: "is disabled in release builds",
    // Not Figma's whole plugins menu, which builds the same submenus inline
    manifestMenu: 'return{type:"submenu",subtype:"manifest",name:',
    unsave: '"UNSAVE_EXTENSION"',
    options: '"EXTENSION_OPTIONS_DROPDOWN"',
    saves: '"manifest schema parse error"',
    livegraph: "[livegraph] userId changed after",
    views: '"SavedResources",["orgId"]',
  };
  const modules = {};
  let looking = null;
  const visit = (source, id, require) => {
    for (const name of Object.keys(SIGNS)) {
      if (modules[name] || !source.includes(SIGNS[name])) continue;
      // What the module calls `alias.name`, imported from another
      const load = source.match(/^[^(]*\([\w$]+,[\w$]+,([\w$]+)\)/)?.[1];
      const quote = (name) => name.replace(/\$/g, "\\$");
      const resolve = (alias, name) => {
        const module = load && source.match(new RegExp(`[,;\\s]${quote(alias)}=${quote(load)}\\((\\d+)\\)`))?.[1];
        return module && require(module)[name];
      };
      // What the module calls `(0,alias.name)(…)` in the part matching
      // `pattern`, with the alias and name captured in pairs
      const imported = (pattern) => {
        const match = source.match(pattern);
        if (!match) return [];
        const values = [];
        for (let i = 1; i < match.length; i += 2) values.push(resolve(match[i], match[i + 1]));
        return values;
      };
      modules[name] = { exports: require(id), source, resolve, imported };
      schedule();
    }
  };
  const figmaModule = (key, now = false) => {
    if (modules[key]) return modules[key];
    looking ??= window.__ligmaModules?.look(visit);
    if (now) looking?.now();
    else looking?.soon();
    return modules[key] ?? null;
  };
  const functionText = (fn) => Function.prototype.toString.call(fn);
  // The store (not `window.store`, which is for debugging and stalls the
  // page), running a plugin and its menu, as Figma's keyboard shortcuts for
  // plugins do
  let figmaCore = null;
  const internals = () => {
    if (figmaCore) return figmaCore;
    const store = figmaModule("store")?.exports;
    const runner = figmaModule("runner");
    const manifestMenu = figmaModule("manifestMenu");
    if (!store || !runner || !manifestMenu) return null;
    const fns = (module) => Object.values(module.exports).filter((value) => typeof value === "function");
    // The Redux store, whose export Figma no longer names. `window.store`
    // has no `subscribe`, so it never matches
    const reduxStore = Object.values(store).find((value) => typeof value?.getState === "function" && typeof value.subscribe === "function");
    // Figma's shortcuts run `run(context(state, editor(), ...extra),
    // "quick-actions", action)`, set up with the app in newer builds and in
    // the shortcuts module in older ones. Newer builds also pass values
    // read from atoms, `atoms.get(atom)`
    const setup = figmaModule("setup");
    const call = setup?.source.match(
      /\(0,[\w$]+\.[\w$]+\)\(\(0,([\w$]+)\.([\w$]+)\)\([\w$]+\.getState\(\),\(0,([\w$]+)\.([\w$]+)\)\(\)((?:,[\w$]+\.[\w$]+\.get\([\w$]+\.[\w$]+\))*)\),"quick-actions",/,
    );
    let context = call && setup.resolve(call[1], call[2]);
    let editor = call && setup.resolve(call[3], call[4]);
    const extra = [...(call?.[5] ?? "").matchAll(/([\w$]+)\.([\w$]+)\.get\(([\w$]+)\.([\w$]+)\)/g)].map(([, a, b, c, d]) => [
      setup.resolve(a, b),
      setup.resolve(c, d),
    ]);
    if (!context || !editor) {
      [context, editor] = figmaModule("shortcuts")?.imported(/\(0,([\w$]+)\.([\w$]+)\)\([\w$]+,\(0,([\w$]+)\.([\w$]+)\)\(\)\)/) ?? [];
    }
    if (!reduxStore || extra.some(([atoms, atom]) => typeof atoms?.get !== "function" || atom == null)) return null;
    const core = {
      store: () => reduxStore,
      context: context && ((state, view) => context(state, view, ...extra.map(([atoms, atom]) => atoms.get(atom)))),
      editor,
      run: fns(runner).find((fn) => functionText(fn).includes("runExtensionMenuAction")),
      menuItem: fns(runner).find((fn) => functionText(fn).includes('case"run-menu-action":return{displayText:')),
      menu: fns(manifestMenu).find((fn) => functionText(fn).includes('subtype:"manifest"')),
    };
    if (Object.values(core).some((value) => typeof value !== "function")) return null;
    return (figmaCore = core);
  };

  // Which plugins go in the rail: the editor's, Dev Mode's in Dev Mode
  const railTypes = () =>
    document.body?.dataset.editorTheme === "dev-handoff" ? ["dev"] : editorTypes().filter((type) => type !== "dev");
  // The saved plugins and widgets, as the Actions panel has them: from
  // Figma's live view of what the user (and their org) saved. The store's
  // `installedPluginVersions` is older and misses newer saves, so it only
  // stands in until the view loads
  let saves = {};
  // Found once, as each takes reading all of a module
  let holder = null;
  let view = null;
  let convert = null;
  const watchSaves = (core) => {
    holder ??= figmaModule("livegraph")?.imported(/let [\w$]+=([\w$]+)\.([\w$]+)\.get\(\);if\([\w$]+\)\{[^]{0,400}?===[\w$]+\.userId/)[0];
    view ??= Object.values(figmaModule("views")?.exports ?? {}).find((value) => value?._name === "SavedResources");
    const client = holder?.get?.();
    if (!client || !view) return;
    const orgId = core.store().getState().currentUserOrgId ?? null;
    if (saves.client === client && saves.orgId === orgId) return;
    saves.unsubscribe?.();
    const query = view({ orgId });
    const mine = (saves = { client, orgId, data: null });
    try {
      mine.unsubscribe = client.subscribe(query.view, query.args, (result) => {
        if (saves !== mine || result?.status !== "loaded") return;
        mine.data = result.data;
        schedule();
      });
    } catch (error) {
      console.error("Ligma: couldn't watch saved plugins", error);
    }
  };
  const same = (a, b) => a.length === b.length && a.every((value, i) => value === b[i]);
  // What was last given, and what it was made from
  const NONE = [];
  let savedList = NONE;
  let savedFrom = [];
  const savedPlugins = (core, types) => {
    const state = core.store()?.getState();
    convert ??= Object.values(figmaModule("saves")?.exports ?? {}).find(
      (value) => typeof value === "function" && functionText(value).includes("/community/icon"),
    );
    const from = [convert, saves.data, state?.installedPluginVersions, state?.currentUserOrgId, state?.user?.id, types.join()];
    if (same(from, savedFrom)) return savedList;
    let saved;
    if (saves.data && convert) {
      // Figma's own conversion, into what the store has for each
      saved = [["user", saves.data.currentUser], ["org", saves.data.org]].flatMap(([source, owner]) =>
        (owner?.resourceSaves ?? []).map(({ resource }) => {
          const plugin = resource?.resourceToPluginContent?.plugin;
          if (!["plugin", "widget"].includes(resource?.resourceType) || !plugin?.viewableInEditor) return null;
          try {
            return convert(plugin, state.currentUserOrgId, state.user?.id, source, resource.communityPublishers ?? undefined);
          } catch {
            return null;
          }
        }),
      );
    } else if (state?.installedPluginVersions?.loaded) {
      saved = Object.values(state.installedPluginVersions.plugins);
    } else {
      return NONE;
    }
    const seen = new Set();
    savedFrom = from;
    return (savedList = saved.filter(
      (plugin) => plugin && !seen.has(plugin.plugin_id) && seen.add(plugin.plugin_id) && (plugin.manifest?.editorType ?? ["figma"]).some((type) => types.includes(type)),
    ));
  };
  const isWidget = (plugin) => !!plugin.manifest?.containsWidget;
  // Runs a menu action of a saved plugin, which Figma looks for in the saved
  // plugins it was given
  const runSaved = (plugin, action) => {
    const core = internals();
    try {
      const context = core.context(core.store().getState(), core.editor());
      core.run({ ...context, allSavedPlugins: { [plugin.plugin_id]: plugin, ...context.allSavedPlugins } }, "quick-actions", action);
    } catch (error) {
      console.error("Ligma: couldn't run plugin", error);
    }
  };
  // Puts a saved widget on the canvas, as its row in the Actions panel does
  // Figma fetches the widget's details first if it hasn't yet
  const insertWidget = async (core, widget) => {
    const store = core.store();
    const fetched = () => store.getState().publishedWidgets?.[widget.plugin_id];
    if (!fetched()) {
      const [fetch] = figmaModule("saves", true)?.imported(/\(0,([\w$]+)\.([\w$]+)\)\(\{widgetIds:/) ?? [];
      if (fetch) store.dispatch(fetch({ widgetIds: [widget.plugin_id] }));
      if (!(await until(fetched, 5000))) return console.error("Ligma: couldn't insert widget");
    }
    runSaved(widget, { type: "insert-installed-widget", pluginId: widget.plugin_id });
  };
  // A saved plugin's menu as [text, action] items, or null if it has none
  const savedCommands = (core, plugin) => {
    if (!plugin.manifest?.menu?.length) return null;
    const flatten = (items, prefix = "") =>
      items.flatMap((item) =>
        item.separator ? [null]
        : item.header ? []
        : item.children ? flatten(item.children, `${prefix}${item.displayText} › `)
        : [[prefix + item.displayText, item.callback]],
      );
    return flatten(core.menu(plugin.manifest.menu, plugin).map((item) => core.menuItem(item, ({ menuAction }) => () => runSaved(plugin, menuAction))));
  };
  // Running a saved plugin without a menu, as its row in the Actions panel
  // does (plugins with parameters ask for them there)
  const savedAction = (core, plugin) => {
    const { parameters, parameterOnly } = plugin.manifest ?? {};
    return core.menu([{ name: plugin.name, command: "", parameters, parameterOnly }], plugin)[0].menuAction;
  };
  const removeSaved = (plugin) => {
    const unsave = figmaModule("unsave", true);
    const action = unsave && Object.values(unsave.exports).find((value) => value?.matches?.({ type: "UNSAVE_EXTENSION" }));
    if (!action) return console.error("Ligma: couldn't remove plugin");
    internals().store().dispatch(action({ id: plugin.plugin_id, resourceType: isWidget(plugin) ? "widget" : "plugin", source: "inserts_modal" }));
  };

  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  // A press, the way Figma's menus take one: all at once, it closes the
  // menu without choosing
  const press = async (node) => {
    const at = node.getBoundingClientRect();
    const init = { bubbles: true, cancelable: true, button: 0, clientX: at.x + 4, clientY: at.y + 4, pointerId: 1, pointerType: "mouse", isPrimary: true };
    for (const [Type, type] of [[PointerEvent, "pointerover"], [MouseEvent, "mouseover"], [PointerEvent, "pointermove"], [MouseEvent, "mousemove"], [PointerEvent, "pointerdown"], [MouseEvent, "mousedown"], [PointerEvent, "pointerup"], [MouseEvent, "mouseup"], [MouseEvent, "click"]]) {
      node.dispatchEvent(new Type(type, init));
      await wait(20);
    }
  };
  const until = async (find, ms) => {
    for (let waited = 0; waited <= ms; waited += 50) {
      const found = find();
      if (found) return found;
      await wait(50);
    }
    return null;
  };
  const panelRoot = (tab) => {
    let root = tab;
    while (root && !(root.querySelector("input") && actionsList(root))) root = root.parentElement;
    return root;
  };
  // View details: Figma's details view lives in the Actions panel, so this
  // opens Plugins & widgets there and picks View details from the plugin's
  // own … menu, kept out of sight. If its row isn't in the list, it
  // searches for it first
  let viewing = false;
  const viewDetails = async (plugin) => {
    if (viewing) return;
    viewing = true;
    const root = document.documentElement;
    root.classList.add("ligma-hide-options");
    try {
      const actions = () => [...document.querySelectorAll('[aria-label="Actions"]')].find((button) => button.offsetParent)?.click();
      // Another plugin's details are open, which has no way to the list
      // but back: close it to start over
      const details = () => document.querySelector('[data-testid="extension-details-view"]');
      if (details()) {
        actions();
        await until(() => !details(), 1000);
      }
      if (!document.querySelector('[data-testid="tab-extensions"]')) actions();
      // The first time, the panel's code loads first
      const tab = await until(() => document.querySelector('[data-testid="tab-extensions"]'), 5000);
      if (!tab) return;
      if (tab.getAttribute("aria-selected") !== "true") tab.click();
      if (!(await until(() => tab.getAttribute("aria-selected") === "true", 2000))) return;
      const rows = () => document.querySelector('[data-testid="extension-list-item"]');
      if (!(await until(rows, 5000))) return;
      const options = figmaModule("options", true);
      const [show] = options?.imported(/\(0,([\w$]+)\.([\w$]+)\)\(\{type:[\w$]+,data:\{extensionId:/) ?? [];
      const [translate] = options?.imported(/\(0,([\w$]+)\.([\w$]+)\)\("qa\.extensions\.view_details"\)/) ?? [];
      if (!show) return console.error("Ligma: couldn't open plugin details");
      const label = translate?.("qa.extensions.view_details") ?? "View details";
      for (const search of [false, true]) {
        if (search) {
          const input = panelRoot(tab)?.querySelector("input");
          if (!input) return;
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(input, plugin.name);
          input.dispatchEvent(new Event("input", { bubbles: true }));
          await wait(500);
          await until(rows, 3000);
        }
        internals().store().dispatch(show({ type: "EXTENSION_OPTIONS_DROPDOWN", data: { extensionId: plugin.plugin_id, localFileId: null, targetRect: new DOMRect() } }));
        const option = await until(
          () => [...document.querySelectorAll('[data-testid="extensionOptionsDropdown"] [role="menuitem"]')].find((node) => node.textContent.trim() === label),
          1000,
        );
        if (option) return await press(option);
      }
    } finally {
      root.classList.remove("ligma-hide-options");
      viewing = false;
    }
  };

  // The left rail: under Figma's buttons, a button for each plugin, the
  // development plugins first, then the saved ones, in Figma's order.
  // Clicking runs it (or opens its commands), right-clicking opens its …
  // menu. Its buttons take their class names from Figma's
  const RAIL = {
    button: "_19xx72g0 x78zum5 x6s0dn4 xl56j7k xh8yej3 xbspwgj xd2jme7 xy8ggh3 xdt5ytf x1dbijih x1ned7t2",
    box: "x1467cpc xej7rzx x7r0jtz x78zum5 x6s0dn4 xl56j7k xkt69y7",
    separator: "xso031l x1q0q8m5 x1hxpj6c xtaulvc x5yfwti x15g3bpb",
  };
  // How often, and how many times, an icon that didn't load is tried again
  const ICON_RETRY_DELAY = 3000;
  const ICON_RETRIES = 20;
  const harvestRail = (top) => {
    // The box of a button that isn't selected: the most common one
    const buttons = [...top.querySelectorAll(":scope > button")].filter((button) => button.firstElementChild?.tagName === "DIV");
    const count = (className) => buttons.filter((button) => button.firstElementChild.className === className).length;
    const usual = buttons.sort((a, b) => count(b.firstElementChild.className) - count(a.firstElementChild.className))[0];
    if (usual) {
      RAIL.button = usual.className;
      RAIL.box = usual.firstElementChild.className;
    }
    RAIL.separator = top.querySelector('[role="separator"]')?.className || RAIL.separator;
  };
  const railButton = (name, icon, onClick, options) => {
    const button = el("button", RAIL.button);
    button.type = "button";
    button.setAttribute("aria-label", name);
    // Figma's tooltips, as on its own rail buttons
    Object.assign(button.dataset, { tooltip: name, tooltipType: "text", tooltipShowRight: "true", tooltipOffsetY: "0", tooltipTimeoutDelay: "500", showTooltip: "true" });
    const box = el("div", RAIL.box);
    box.append(icon);
    button.append(box);
    button.addEventListener("click", (e) => {
      e.stopPropagation();
      onClick(button, e.detail === 0);
    });
    button.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      e.stopPropagation();
      // At the pointer, or beside the button from the keyboard
      const at = e.clientX || e.clientY ? new DOMRect(e.clientX - 4, e.clientY, 0, 0) : button;
      openMenu(at, options(), button, { beside: true, byKeyboard: !(e.clientX || e.clientY) });
    });
    return button;
  };
  const devRailButton = (plugin) => {
    const icon = el("span", "", ICONS.plugin).firstChild;
    const name = plugin.problem ? `⚠  ${plugin.name}` : plugin.name;
    return railButton(name, icon, (button, byKeyboard) => {
      if (!plugin.commands?.length) return run(plugin);
      openMenu(button, commandItems(plugin), button, { beside: true, byKeyboard });
    }, () => devOptions(plugin));
  };
  const savedRailButton = (core, plugin) => {
    const image = () => {
      const icon = el("img", "ligma-rail-image");
      icon.alt = "";
      icon.draggable = false;
      icon.src = plugin.redirect_icon_url;
      return icon;
    };
    const icon = image();
    icon.addEventListener("error", () => {
      const placeholder = el("span", "", ICONS.plugin).firstChild;
      icon.replaceWith(placeholder);
      // Community icons sometimes fail to load at first, so keep trying for a
      // while and swap the real one in once it comes. Stops if the rail
      // redraws this button away
      let tries = 0;
      const retry = () => {
        if (!placeholder.isConnected || ++tries > ICON_RETRIES) return;
        const next = image();
        next.addEventListener("load", () => placeholder.isConnected && placeholder.replaceWith(next), { once: true });
        next.addEventListener("error", () => setTimeout(retry, ICON_RETRY_DELAY), { once: true });
      };
      setTimeout(retry, ICON_RETRY_DELAY);
    }, { once: true });
    return railButton(plugin.name, icon, (button, byKeyboard) => {
      if (isWidget(plugin)) return insertWidget(core, plugin);
      const commands = savedCommands(core, plugin);
      if (!commands) return runSaved(plugin, savedAction(core, plugin));
      openMenu(button, commands, button, { beside: true, byKeyboard });
    }, () => [
      ["View details", () => viewDetails(plugin)],
      ...(plugin.installed_by === "user" ? [null, ["Remove", () => removeSaved(plugin)]] : []),
    ]);
  };
  let railDrawn = "";
  // What the rail was last seen to be right for
  let railFrom = [];
  let watchedStore = null;
  const renderRail = () => {
    const top = window.__ligmaDom.find('[data-testid="navigation-bar"] > [data-testid="navigation-bar-top-section"]');
    let rail = document.getElementById("ligma-rail");
    if (!top) {
      rail?.remove();
      railDrawn = "";
      return;
    }
    const core = internals();
    const store = core?.store();
    if (core) watchSaves(core);
    if (store && store !== watchedStore) {
      // Saving or removing a plugin shows it here, and switching orgs
      // changes which are saved
      watchedStore = store;
      const watched = (state) => [state.installedPluginVersions, state.currentUserOrgId];
      let last = watched(store.getState());
      store.subscribe(() => {
        const now = watched(store.getState());
        if (now.some((value, i) => value !== last[i])) {
          last = now;
          schedule();
        }
      });
    }
    // Not while a button is being dragged
    if (dragging) return;
    const types = railTypes();
    const all = core ? savedPlugins(core, types) : NONE;
    const from = [top, all, plugins, railShows, types.join(), storedOrder(), rail?.childElementCount];
    if (rail?.previousElementSibling === top && same(from, railFrom)) return;
    const dev = railShows.plugins ? plugins.filter((plugin) => plugin.editorTypes.some((type) => types.includes(type))) : [];
    const saved = all.filter((plugin) => railShows[isWidget(plugin) ? "widgets" : "plugins"]);
    const state = JSON.stringify([dev, saved.map((plugin) => [plugin.plugin_id, plugin.name, plugin.redirect_icon_url, plugin.installed_by, plugin.current_plugin_version_id])]);
    const entries = [
      ...dev.map((plugin) => [`dev:${plugin.manifest}`, () => devRailButton(plugin)]),
      ...saved.map((plugin) => [`saved:${plugin.plugin_id}`, () => savedRailButton(core, plugin)]),
    ];
    // In the order the user dragged them into, ones they haven't placed
    // (like newly saved plugins) first. Sorting keeps their own order
    const order = railOrder();
    entries.sort(([a], [b]) => order.indexOf(a) - order.indexOf(b));
    // Nothing to show (or all turned off in Settings): no rail, nor its
    // separator
    if (!entries.length) {
      rail?.remove();
      railDrawn = "";
      return;
    }
    const keys = entries.map(([key]) => key);
    const shown = rail ? railButtons(rail).map((button) => button.dataset.ligmaKey) : [];
    if (rail?.previousElementSibling === top && state === railDrawn && JSON.stringify(shown) === JSON.stringify(keys)) {
      railFrom = from;
      return;
    }
    railDrawn = state;
    harvestRail(top);
    if (!rail) {
      rail = el("div");
      rail.id = "ligma-rail";
    }
    const buttons = entries.map(([key, make]) => {
      const button = make();
      button.dataset.ligmaKey = key;
      return button;
    });
    rail.replaceChildren(Object.assign(el("div", RAIL.separator), { role: "separator" }), ...buttons);
    if (rail.previousElementSibling !== top) top.after(rail);
  };

  // Ctrl-dragging a rail button moves it. The order is kept in figma.com's
  // storage, for every file and tab; plugins not in this editor keep their
  // places after the ones in it
  const ORDER_KEY = "ligma-rail-order";
  const storedOrder = () => {
    try {
      return localStorage.getItem(ORDER_KEY);
    } catch {
      return null;
    }
  };
  const railOrder = () => {
    try {
      const order = JSON.parse(storedOrder());
      return Array.isArray(order) ? order : [];
    } catch {
      return [];
    }
  };
  const railButtons = (rail) => [...rail.querySelectorAll(":scope > button")];
  addEventListener("storage", (e) => {
    if (e.key === ORDER_KEY) schedule();
  });
  const still = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
  let dragging = null;
  let swallowClick = false;
  addEventListener("pointerdown", (e) => {
    swallowClick = false;
    const button = e.target.closest?.("#ligma-rail > button");
    if (!button || !e.ctrlKey || e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    closeMenu();
    dragging = { button, pointer: e.pointerId, startY: e.clientY, startTop: button.offsetTop, moved: false };
    try {
      button.setPointerCapture(e.pointerId);
    } catch {}
  }, true);
  addEventListener("pointermove", (e) => {
    if (dragging?.pointer !== e.pointerId) return;
    const { button } = dragging;
    if (!dragging.moved) {
      if (Math.abs(e.clientY - dragging.startY) < 3) return;
      dragging.moved = true;
      button.classList.add("ligma-dragging");
      document.documentElement.classList.add("ligma-rail-dragging");
    }
    // Its place: after every other button whose middle it's past
    const rail = button.parentElement;
    const others = railButtons(rail).filter((other) => other !== button);
    const index = others.filter((other) => {
      const at = other.getBoundingClientRect();
      return e.clientY > at.top + at.height / 2;
    }).length;
    if (railButtons(rail).indexOf(button) !== index) {
      // The others slide into their new places
      const before = new Map(others.map((other) => [other, other.getBoundingClientRect().top]));
      if (others[index]) rail.insertBefore(button, others[index]);
      else rail.append(button);
      if (!still()) {
        for (const [other, top] of before) {
          const by = top - other.getBoundingClientRect().top;
          if (by) other.animate([{ transform: `translateY(${by}px)` }, { transform: "none" }], { duration: 150, easing: "ease-out" });
        }
      }
    }
    // It follows the pointer, from wherever its place now is
    button.style.transform = `translateY(${e.clientY - dragging.startY - (button.offsetTop - dragging.startTop)}px)`;
  }, true);
  const drop = (e) => {
    if (dragging?.pointer !== e.pointerId) return;
    const { button, moved } = dragging;
    dragging = null;
    if (!moved) return;
    // Not a click on the button too
    swallowClick = true;
    button.classList.remove("ligma-dragging");
    document.documentElement.classList.remove("ligma-rail-dragging");
    const offset = button.style.transform;
    button.style.transform = "";
    if (!still()) button.animate([{ transform: offset }, { transform: "none" }], { duration: 150, easing: "ease-out" });
    const placed = railButtons(button.parentElement).map((other) => other.dataset.ligmaKey);
    localStorage.setItem(ORDER_KEY, JSON.stringify([...placed, ...railOrder().filter((key) => !placed.includes(key))]));
  };
  addEventListener("pointerup", drop, true);
  addEventListener("pointercancel", drop, true);
  addEventListener("click", (e) => {
    if (!swallowClick) return;
    swallowClick = false;
    e.preventDefault();
    e.stopPropagation();
  }, true);
  // With Ctrl held, the buttons show they can be picked up
  const ctrl = (e) => document.documentElement.classList.toggle("ligma-ctrl", e.ctrlKey);
  addEventListener("keydown", ctrl, true);
  addEventListener("keyup", ctrl, true);
  addEventListener("blur", () => document.documentElement.classList.remove("ligma-ctrl"));

  let drawn = "";
  const render = () => {
    if (!document.getElementById("ligma-dev-style") && document.head) {
      document.head.append(Object.assign(el("style"), { id: "ligma-dev-style", textContent: STYLE }));
    }
    renderRail();
    const tab = window.__ligmaDom.find(TAB);
    // Just opened on All: over to Plugins & widgets, if so set. Opened on
    // another tab (Assets), it stays there
    const opened = !!tab && !actionsOpen;
    actionsOpen = !!tab;
    if (opened && pluginsTab && document.querySelector('[data-testid="tab-all"]')?.getAttribute("aria-selected") === "true") {
      tab.click();
    }
    const active = tab?.getAttribute("aria-selected") === "true";
    if (!active) {
      devOnly = false;
      figmaFilter = tab ? figmaFilter : 0;
    }
    document.documentElement.classList.toggle("ligma-dev-filter", devOnly);
    filterOption();
    let box = document.getElementById("ligma-dev-plugins");
    // The tabs are radio inputs, the search box the first other one
    const SEARCH = 'input:not([type="radio"])';
    let root = tab;
    while (root && !root.querySelector(SEARCH)) root = root.parentElement;
    const query = (root?.querySelector(SEARCH)?.value ?? "").trim().toLowerCase();
    // A search on All lists the saved plugins that match among its results,
    // so the development ones that match go first there
    onAll = !active && !!query && document.querySelector('[data-testid="tab-all"]')?.getAttribute("aria-selected") === "true";
    if (!active && !onAll) {
      box?.remove();
      drawn = "";
      if (selected >= 0) select(-1);
      return;
    }
    while (root && !(onAll ? allResults(root) : actionsList(root))) root = root.parentElement;
    const list = onAll ? allResults(root) : actionsList(root);
    if (!list) {
      // Rows from the last query mustn't stay, or stay selected
      box?.remove();
      drawn = "";
      if (selected >= 0) select(-1);
      return;
    }
    const types = editorTypes();
    const shown = devOnly || figmaFilter !== 2 || onAll
      ? plugins.filter((plugin) => plugin.editorTypes.some((type) => types.includes(type)) && (!query || plugin.name.toLowerCase().includes(query)))
      : [];
    const state = JSON.stringify([onAll, devOnly, query, shown]);
    if (box?.parentElement === list && list.firstElementChild === box && state === drawn) return;
    drawn = state;
    harvest(list);
    if (!box) {
      box = el("div");
      box.id = "ligma-dev-plugins";
    }
    box.classList.toggle("ligma-only", devOnly);
    box.replaceChildren(...shown.map(row), ...(devOnly && !query ? [importRow()] : []));
    if (list.firstElementChild !== box) list.prepend(box);
    select(rows().length ? 0 : -1);
  };
  let scheduled = false;
  const schedule = () => {
    if (scheduled) return;
    scheduled = true;
    requestAnimationFrame(() => {
      scheduled = false;
      render();
    });
  };
  new MutationObserver((mutations) => {
    // Not for its own changes
    if (mutations.every((m) => m.target.closest?.("#ligma-dev-plugins, #ligma-rail, .ligma-menu, [data-ligma-dev]"))) return;
    schedule();
  }).observe(document, { childList: true, subtree: true, attributes: true, attributeFilter: ["aria-selected"] });
  addEventListener("input", schedule, true);

  Object.defineProperty(window, "__ligmaDevPlugins", {
    value: {
      set(list, rail, opensOnPlugins) {
        plugins = list;
        if (rail) railShows = rail;
        pluginsTab = !!opensOnPlugins;
        drawn = "";
        schedule();
      },
    },
  });
})();"##;

// Settings > Plugins

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plugin {
    /// Its `manifest.json`, which identifies it here
    manifest: String,
    /// The folder it's in, to show
    folder: String,
    name: String,
    enabled: bool,
    /// Editors it runs in, by name
    editors: Vec<&'static str>,
    /// Why it can't run, if it can't
    problem: Option<String>,
}

fn describe(entry: &Entry) -> Plugin {
    let folder = entry.manifest.parent().map_or_else(String::new, |dir| dir.display().to_string());
    let fallback_name = entry
        .manifest
        .parent()
        .and_then(Path::file_name)
        .map_or_else(|| "Plugin".to_owned(), |name| name.to_string_lossy().into_owned());
    let (name, editors, problem) = match read_manifest(&entry.manifest) {
        Ok(manifest) => {
            let editors = manifest
                .editor_types
                .iter()
                .filter_map(|t| match t.as_str() {
                    "figma" => Some("Design"),
                    "figjam" => Some("FigJam"),
                    "dev" => Some("Dev Mode"),
                    "slides" => Some("Slides"),
                    "buzz" => Some("Buzz"),
                    _ => None,
                })
                .collect();
            let problem = problem(&manifest);
            (manifest.name, editors, problem)
        }
        Err(error) => (fallback_name, vec![], Some(error)),
    };
    Plugin {
        manifest: entry.manifest.display().to_string(),
        folder,
        name,
        enabled: entry.enabled,
        editors,
        problem,
    }
}

fn from_settings_window(webview: &Webview) -> bool {
    webview.label() == crate::settings::WINDOW
}

#[tauri::command]
pub async fn get_plugins(app: AppHandle, webview: Webview) -> Vec<Plugin> {
    if !from_settings_window(&webview) {
        return vec![];
    }
    load(&app).iter().map(describe).collect()
}

/// Asks for a plugin's `manifest.json`, over `window`, and adds it,
/// enabled. Ok(false) if the dialog was cancelled
async fn import(app: &AppHandle, window: &Window) -> Result<bool, String> {
    let picked = rfd::AsyncFileDialog::new()
        .set_parent(window)
        .set_title("Import Plugin from Manifest")
        .add_filter("Plugin manifest", &["json"])
        .pick_file()
        .await;
    let Some(picked) = picked else {
        return Ok(false);
    };
    let manifest = picked.path().to_path_buf();
    if manifest.file_name().is_some_and(|name| name != "manifest.json") {
        return Err("Pick the plugin's manifest.json".into());
    }
    let name = read_manifest(&manifest)?.name;
    let mut entries = load(app);
    match entries.iter_mut().find(|entry| entry.manifest == manifest) {
        Some(entry) if entry.enabled => return Err(format!("{name} is already imported")),
        // Imported but switched off: switch it back on
        Some(entry) => entry.enabled = true,
        None => entries.push(Entry { manifest, enabled: true }),
    }
    save(app, &entries)?;
    Ok(true)
}

/// Asks for a plugin's `manifest.json` and adds it, enabled. Ok(false) if
/// the dialog was cancelled
#[tauri::command]
pub async fn import_plugin(app: AppHandle, webview: Webview) -> Result<bool, String> {
    if !from_settings_window(&webview) {
        return Err("not allowed".into());
    }
    import(&app, &webview.window()).await
}

#[tauri::command]
pub async fn set_plugin_enabled(app: AppHandle, webview: Webview, manifest: String, enabled: bool) -> Result<(), String> {
    if !from_settings_window(&webview) {
        return Err("not allowed".into());
    }
    let mut entries = load(&app);
    for entry in entries.iter_mut().filter(|entry| entry.manifest == Path::new(&manifest)) {
        entry.enabled = enabled;
    }
    save(&app, &entries)
}

#[tauri::command]
pub async fn remove_plugin(app: AppHandle, webview: Webview, manifest: String) -> Result<(), String> {
    if !from_settings_window(&webview) {
        return Err("not allowed".into());
    }
    let mut entries = load(&app);
    entries.retain(|entry| entry.manifest != Path::new(&manifest));
    save(&app, &entries)
}

/// Shows the plugin's manifest in Explorer or the Finder
#[tauri::command]
pub async fn reveal_plugin(app: AppHandle, webview: Webview, manifest: String) {
    let known = load(&app).iter().any(|entry| entry.manifest == Path::new(&manifest));
    if from_settings_window(&webview) && known {
        let _ = app.opener().reveal_item_in_dir(&manifest);
    }
}

#[cfg(test)]
mod tests {
    /// A rule with `:has()` on any element, not on a kind of element, has
    /// the browser work out every element's styles again whenever one's added
    /// to Figma's page or removed, 15 ms and more each time
    #[test]
    fn no_rule_has_any_element_with() {
        let mut folders = vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))];
        let mut found = Vec::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|kind| kind == "rs" || kind == "js" || kind == "css") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    for (number, line) in text.lines().enumerate().filter(|(_, line)| line.contains(" {")) {
                        // On its own, what's before is a space, a combinator,
                        // a comma or a quote
                        let alone = |at: usize| line[..at].chars().next_back().is_none_or(|before| " \t>+~,*'\"`".contains(before));
                        if line.match_indices(concat!(":", "has(")).any(|(at, _)| alone(at)) {
                            found.push(format!("{}:{}: {}", path.display(), number + 1, line.trim()));
                        }
                    }
                }
            }
        }
        assert!(found.is_empty(), "{}", found.join("\n"));
    }
}
