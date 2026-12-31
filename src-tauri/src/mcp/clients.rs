//! Quick connect: finds the AI tools installed on this computer and adds
//! Ligma's MCP server to their MCP settings, or removes it, from a switch in
//! Settings
//!
//! Each tool keeps its MCP servers in a file of its own. Ligma only changes
//! its own entry, and those earlier versions added for Figwright and Figma
//! MCP Bridge, and keeps everything else as it was, including the order of
//! keys. A file it can't read is left alone, with an error. Claude Code's
//! file is written by Claude Code all the time, so its own command changes
//! that one, and Settings shows the command if Ligma can't find it. Claude
//! Code can have more than one folder of settings (`CLAUDE_CONFIG_DIR`), as
//! T3 Code gives each account its own, and each one is listed

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Map, Value};
use tauri::{AppHandle, Webview};
use tauri_plugin_clipboard_manager::ClipboardExt;

/// The server's name in each tool. Debug builds have their own, so trying
/// one doesn't take an installed Ligma's place
pub const NAME: &str = if cfg!(debug_assertions) { "ligma-debug" } else { "ligma" };

/// What Ligma added before it had a server of its own, and the npm package
/// of each. The switch replaces or removes them, if they're still as Ligma
/// wrote them (see `by_ligma`)
const OLD: [(&str, &str); 2] = [("figwright", "@figwright/mcp"), ("figma-bridge", "@gethopp/figma-mcp-bridge")];

/// Has Claude Code keep its settings in another folder
const CLAUDE_DIR: &str = "CLAUDE_CONFIG_DIR";

/// Longest wait for Claude Code's command
const CLAUDE_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy)]
enum Format {
    /// `{ "mcpServers": { NAME: { "command", "args" } } }`, like Claude
    /// Desktop's
    McpServers,
    /// VS Code's `{ "servers": { NAME: { "type": "stdio", ... } } }`
    VsCode,
    /// Codex's config.toml, `[mcp_servers.NAME]`
    Toml,
    /// Claude Code: read here, and changed with its command
    ClaudeCode,
}

/// An AI tool with settings of its own on this computer
struct Found {
    id: String,
    name: String,
    format: Format,
    path: PathBuf,
    /// Claude Code's `CLAUDE_CONFIG_DIR` for these, if not its usual place
    profile: Option<PathBuf>,
}

struct Client {
    id: &'static str,
    name: &'static str,
    format: Format,
    /// Where its settings file is, if it's installed
    find: fn() -> Option<PathBuf>,
}

const CLIENTS: &[Client] = &[
    Client { id: "claude-desktop", name: "Claude Desktop", format: Format::McpServers, find: claude_desktop },
    Client { id: "codex", name: "Codex", format: Format::Toml, find: codex },
    Client { id: "cursor", name: "Cursor", format: Format::McpServers, find: cursor },
    Client { id: "vscode", name: "Visual Studio Code", format: Format::VsCode, find: vscode },
    Client { id: "windsurf", name: "Windsurf", format: Format::McpServers, find: windsurf },
    Client { id: "gemini", name: "Gemini CLI", format: Format::McpServers, find: gemini },
    Client { id: "antigravity", name: "Antigravity", format: Format::McpServers, find: antigravity },
];

/// The AI tools on this computer, in the order Settings lists them
fn found() -> Vec<Found> {
    let mut all: Vec<Found> = CLIENTS
        .iter()
        .filter_map(|client| Some(Found { id: client.id.into(), name: client.name.into(), format: client.format, path: (client.find)()?, profile: None }))
        .collect();
    let place = usize::from(all.first().is_some_and(|first| first.id == "claude-desktop"));
    let dir = std::env::var_os(CLAUDE_DIR).map(PathBuf::from).filter(|dir| dir.is_absolute());
    let code = home().map(|home| claude_code(&home, dir)).unwrap_or_default();
    all.splice(place..place, code);
    all
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// `file` in `dir`, if the tool made `dir`
fn in_dir(dir: PathBuf, file: &str) -> Option<PathBuf> {
    dir.is_dir().then(|| dir.join(file))
}

/// Folders an app keeps its settings in: %APPDATA% on Windows, Application
/// Support on macOS, ~/.config (`XDG_CONFIG_HOME`) on Linux
fn app_data(name: &str) -> Option<PathBuf> {
    if cfg!(windows) {
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join(name))
    } else if cfg!(target_os = "macos") {
        Some(home()?.join("Library/Application Support").join(name))
    } else {
        let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|dir| dir.is_absolute());
        Some(config.or_else(|| Some(home()?.join(".config")))?.join(name))
    }
}

fn claude_desktop() -> Option<PathBuf> {
    const FILE: &str = "claude_desktop_config.json";
    let mut dirs = Vec::new();
    // The Microsoft Store app keeps its settings under its package, and
    // newer versions of it in Claude-Data
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|_| cfg!(windows)).map(PathBuf::from) {
        dirs.extend(subdirs(&local.join("Claude-Data"), "claude_"));
        dirs.extend(subdirs(&local.join("Packages"), "Claude_").into_iter().map(|dir| dir.join("LocalCache").join("Roaming").join("Claude")));
    }
    dirs.extend(app_data("Claude"));
    dirs.iter()
        .find(|dir| dir.join(FILE).is_file())
        .or_else(|| dirs.iter().find(|dir| dir.is_dir()))
        .map(|dir| dir.join(FILE))
}

/// Folders in `dir` whose names start with `prefix`, ignoring case
fn subdirs(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().to_lowercase().starts_with(&prefix.to_lowercase()))
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect()
}

/// Claude Code's settings in `home`: the usual ones, those of `dir`, which
/// `CLAUDE_CONFIG_DIR` names, and those of folders beside ~/.claude, where
/// apps that keep more than one account put them. ~/.claude itself has the
/// file only if `CLAUDE_CONFIG_DIR` was once set to it
fn claude_code(home: &Path, dir: Option<PathBuf>) -> Vec<Found> {
    const FILE: &str = ".claude.json";
    let usual = home.join(".claude");
    let mut out = Vec::new();
    if home.join(FILE).is_file() || usual.is_dir() {
        out.push(Found { id: "claude-code".into(), name: "Claude Code".into(), format: Format::ClaudeCode, path: home.join(FILE), profile: None });
    }
    let mut dirs = subdirs(home, ".claude");
    dirs.retain(|dir| *dir != usual && dir.join(FILE).is_file());
    dirs.extend(dir.filter(|dir| dir.is_dir()));
    dirs.sort();
    dirs.dedup();
    out.extend(dirs.into_iter().map(|dir| {
        let name = dir.strip_prefix(home).unwrap_or(&dir).display().to_string();
        Found { id: format!("claude-code:{name}"), name: format!("Claude Code ({name})"), format: Format::ClaudeCode, path: dir.join(FILE), profile: Some(dir) }
    }));
    out
}

fn codex() -> Option<PathBuf> {
    let dir = std::env::var_os("CODEX_HOME").map(PathBuf::from).or_else(|| Some(home()?.join(".codex")))?;
    in_dir(dir, "config.toml")
}

fn cursor() -> Option<PathBuf> {
    in_dir(home()?.join(".cursor"), "mcp.json")
}

fn vscode() -> Option<PathBuf> {
    in_dir(app_data("Code")?.join("User"), "mcp.json")
}

fn windsurf() -> Option<PathBuf> {
    in_dir(home()?.join(".codeium").join("windsurf"), "mcp_config.json")
}

fn gemini() -> Option<PathBuf> {
    // Antigravity makes ~/.gemini too, so only Gemini CLI's own files count
    let dir = home()?.join(".gemini");
    ["settings.json", "oauth_creds.json", "google_accounts.json"]
        .iter()
        .any(|file| dir.join(file).is_file())
        .then(|| dir.join("settings.json"))
}

fn antigravity() -> Option<PathBuf> {
    in_dir(home()?.join(".gemini").join("antigravity"), "mcp_config.json")
}

/// Where AI tools start Ligma from
fn executable() -> Result<String, String> {
    #[cfg(target_os = "linux")]
    let exe = crate::desktop_entry::executable();
    #[cfg(not(target_os = "linux"))]
    let exe = std::env::current_exe().ok();
    let exe = exe.ok_or("Ligma couldn't find where it's installed")?.display().to_string();
    // macOS runs an app opened where it was downloaded from a folder made
    // for that one time
    if exe.contains("/AppTranslocation/") {
        return Err("Move Ligma to your Applications folder first, then open it from there".into());
    }
    Ok(exe)
}

fn entry(format: Format, command: &str) -> Value {
    match format {
        Format::VsCode => json!({ "type": "stdio", "command": command, "args": ["mcp"] }),
        _ => json!({ "command": command, "args": ["mcp"] }),
    }
}

/// What Settings shows for a tool
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientState {
    id: String,
    name: String,
    /// "off", "on", or "outdated": an entry for a Ligma that was elsewhere, or
    /// for a server Ligma used before
    state: &'static str,
    /// Whether it has only the command to show, as Ligma can't find Claude
    /// Code's own
    manual: bool,
    path: String,
    /// Why its settings couldn't be read
    error: Option<String>,
}

fn servers_key(format: Format) -> &'static str {
    match format {
        Format::VsCode => "servers",
        _ => "mcpServers",
    }
}

/// The file's JSON, or an empty object if there's no file yet
fn read_json(path: &Path) -> Result<Value, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        Err(error) => return Err(format!("Couldn't read {}: {error}", path.display())),
    };
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    match serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
        Ok(value) if value.is_object() => Ok(value),
        _ => Err(format!("{} isn't JSON Ligma can read, so it was left as it is", path.display())),
    }
}

/// The entry named `name` in the file, if it has one
fn current(format: Format, path: &Path, name: &str) -> Result<Option<String>, String> {
    if let Format::Toml = format {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        return Ok(toml_section(&text, name).map(|(start, end)| text[start..end].to_string()));
    }
    let config = read_json(path)?;
    Ok(config.get(servers_key(format)).and_then(|servers| servers.get(name)).map(Value::to_string))
}

/// The servers Ligma added before that are still there as it wrote them
fn old(format: Format, path: &Path) -> Result<Vec<&'static str>, String> {
    let mut names = Vec::new();
    for (name, package) in OLD {
        if current(format, path, name)?.is_some_and(|entry| by_ligma(format, &entry, package)) {
            names.push(name);
        }
    }
    Ok(names)
}

/// Whether `found`, the entry named `NAME`, starts `command`
fn is_latest(format: Format, found: &str, command: &str) -> bool {
    match format {
        Format::Toml => found.contains(toml_entry(command).trim_end()),
        // Claude Code adds fields of its own
        _ => serde_json::from_str::<Value>(found).is_ok_and(|found| found["command"] == command && found["args"] == json!(["mcp"])),
    }
}

/// "off", "on" or "outdated", for a server started with `command`
fn connected(format: Format, path: &Path, command: &str) -> Result<&'static str, String> {
    let old = !old(format, path)?.is_empty();
    let Some(found) = current(format, path, NAME)? else { return Ok(if old { "outdated" } else { "off" }) };
    Ok(if is_latest(format, &found, command) && !old { "on" } else { "outdated" })
}

fn state(client: Found) -> ClientState {
    let found = executable().and_then(|command| connected(client.format, &client.path, &command));
    let (state, error) = match found {
        Ok(state) => (state, None),
        Err(error) => ("off", Some(error)),
    };
    let manual = matches!(client.format, Format::ClaudeCode) && claude().is_none();
    ClientState { id: client.id, name: client.name, state, manual, path: client.path.display().to_string(), error }
}

/// The AI tools found on this computer
#[tauri::command]
pub async fn get_mcp_clients(webview: Webview) -> Vec<ClientState> {
    if !crate::settings::from_settings_window(&webview) {
        return Vec::new();
    }
    found().into_iter().map(state).collect()
}

/// Adds the server to a tool's MCP settings (`on`), or updates it, or
/// removes it
#[tauri::command]
pub async fn set_mcp_client(webview: Webview, id: String, on: bool) -> Result<ClientState, String> {
    if !crate::settings::from_settings_window(&webview) {
        return Err("not allowed".into());
    }
    let client = found().into_iter().find(|client| client.id == id).ok_or("That AI tool isn't on this computer anymore")?;
    set(&client, on)?;
    log::info!("{} {NAME} for {}", if on { "added" } else { "removed" }, client.name);
    Ok(state(client))
}

fn set(client: &Found, on: bool) -> Result<(), String> {
    let (format, path) = (client.format, client.path.as_path());
    // Removing works from anywhere
    let command = if on { executable()? } else { String::new() };
    let old = old(format, path)?;
    let there = current(format, path, NAME)?;
    // Nothing to remove, and no file made for it
    if !on && old.is_empty() && there.is_none() {
        return Ok(());
    }
    let text = match format {
        Format::ClaudeCode => {
            let claude = claude().ok_or("Ligma couldn't find the claude command. Copy the command below and run it in a terminal.")?;
            return set_claude(&command, there, &old, |args| run(&claude, args, client.profile.as_deref()));
        }
        Format::Toml => set_toml(&std::fs::read_to_string(path).unwrap_or_default(), on.then_some(&command), &old),
        format => set_json(path, format, on.then_some(&command), &old)?,
    };
    super::write(path, &text).map_err(|error| format!("Couldn't save {}: {error}", path.display()))
}

/// Has Claude Code start `command`, or nothing if it's empty. `there` is the
/// entry it has now, and `run` its command. It has no way to replace one, so
/// if adding fails the last one is put back, and the `old` ones only go once
/// the new one is there
fn set_claude(command: &str, there: Option<String>, old: &[&str], run: impl Fn(&[&str]) -> Result<(), String>) -> Result<(), String> {
    let remove = |name: &str| run(&["mcp", "remove", "--scope", "user", name]);
    let latest = there.as_ref().is_some_and(|there| !command.is_empty() && is_latest(Format::ClaudeCode, there, command));
    if !latest {
        if there.is_some() {
            remove(NAME)?;
        }
        if !command.is_empty() {
            if let Err(error) = run(&["mcp", "add", "--scope", "user", NAME, "--", command, "mcp"]) {
                if let Some(there) = there {
                    if let Err(error) = run(&["mcp", "add-json", "--scope", "user", NAME, &there]) {
                        log::warn!("Couldn't put back Claude Code's entry for {NAME}: {error}");
                    }
                }
                return Err(error);
            }
        }
    }
    old.iter().try_for_each(|name| remove(name))
}

/// Claude Code's command, where its installers put it. An app has less in
/// its PATH than a terminal
fn claude() -> Option<PathBuf> {
    let home = home()?;
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect()).unwrap_or_default();
    dirs.extend([".local/bin", ".claude/local", ".npm-global/bin", ".bun/bin", ".volta/bin"].map(|dir| home.join(dir)));
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    if let Some(data) = std::env::var_os("APPDATA").filter(|_| cfg!(windows)) {
        dirs.push(PathBuf::from(data).join("npm"));
    }
    // Node.js versions side by side, the newest last
    let mut versions = subdirs(&home.join(".nvm/versions/node"), "v");
    versions.sort();
    dirs.extend(versions.into_iter().rev().map(|dir| dir.join("bin")));
    let names: &[&str] = if cfg!(windows) { &["claude.exe", "claude.cmd"] } else { &["claude"] };
    dirs.iter().filter(|dir| dir.is_absolute()).flat_map(|dir| names.iter().map(|name| dir.join(name))).find(|path| path.is_file())
}

/// Runs Claude Code's command, which changes its settings, in `profile` or
/// the usual place, and ends
fn run(claude: &Path, args: &[&str], profile: Option<&Path>) -> Result<(), String> {
    let mut command = std::process::Command::new(claude);
    match profile {
        Some(dir) => command.env(CLAUDE_DIR, dir),
        None => command.env_remove(CLAUDE_DIR),
    };
    command.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    // One from npm needs the Node.js beside it
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = claude.parent().map(PathBuf::from).into_iter().chain(std::env::split_paths(&path));
    if let Ok(path) = std::env::join_paths(dirs) {
        command.env("PATH", path);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let fail = |why: String| format!("Claude Code couldn't change its settings: {why}");
    let mut child = command.spawn().map_err(|error| fail(error.to_string()))?;
    let until = Instant::now() + CLAUDE_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(fail("it took too long".into()));
            }
        }
    };
    if status.success() {
        return Ok(());
    }
    let mut said = String::new();
    let _ = child.stderr.take().map(|mut stderr| stderr.read_to_string(&mut said));
    Err(fail(said.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("it didn't say why").trim().to_owned()))
}

/// Gives AI tools Ligma set up for Figwright its own server instead, once
/// after the update that has one, as theirs would find no files. Only
/// entries as Ligma wrote them, pinned to a version
pub fn migrate() {
    // Not to a debug build's
    if cfg!(debug_assertions) {
        return;
    }
    let Ok(command) = executable() else { return };
    for client in found() {
        if !migrates(client.format, &client.path, &command).unwrap_or(false) {
            continue;
        }
        match set(&client, true) {
            Ok(()) => log::info!("{} now has Ligma's own MCP server", client.name),
            Err(error) => log::warn!("Couldn't give {} Ligma's own MCP server: {error}", client.name),
        }
    }
}

/// Whether the file has what Ligma wrote before, and no other server under
/// `NAME`, which only the user's own click in Settings may replace
fn migrates(format: Format, path: &Path, command: &str) -> Result<bool, String> {
    let free = current(format, path, NAME)?.is_none_or(|there| is_latest(format, &there, command));
    Ok(free && !old(format, path)?.is_empty())
}

/// Whether `entry` is exactly what Ligma wrote for `package`: started with
/// npx, pinned to a version, and nothing else. One the user changed or set
/// up is theirs
fn by_ligma(format: Format, entry: &str, package: &str) -> bool {
    let parts = match format {
        Format::Toml => {
            let mut lines = entry.lines().map(str::trim).filter(|line| !line.is_empty()).skip(1);
            let mut value = |key: &str| serde_json::from_str::<Value>(lines.next()?.strip_prefix(key)?.trim_start().strip_prefix('=')?).ok();
            let parts = value("command").zip(value("args"));
            parts.filter(|_| lines.next().is_none())
        }
        _ => serde_json::from_str::<Map<String, Value>>(entry).ok().and_then(|mut entry| {
            let (command, args) = (entry.remove("command")?, entry.remove("args")?);
            // What VS Code's have, and what Claude Code adds
            let plain = entry.iter().all(|(key, value)| (key == "type" && value == "stdio") || (key == "env" && *value == json!({})));
            plain.then_some((command, args))
        }),
    };
    let Some((command, args)) = parts else { return false };
    let args = super::tasks::words(&args);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let pinned = match (command.as_str(), args.as_slice()) {
        (Some("npx"), ["-y", pinned]) | (Some("cmd"), ["/c", "npx", "-y", pinned]) => pinned,
        _ => return false,
    };
    let version = pinned.strip_prefix(package).and_then(|rest| rest.strip_prefix('@'));
    version.is_some_and(|version| version.starts_with(|c: char| c.is_ascii_digit()) && version.contains('.'))
}

/// What to add by hand: the JSON most AI tools take (`"json"`), or Claude
/// Code's command, by its id in `found`
fn by_hand(kind: &str) -> Result<String, String> {
    let command = executable()?;
    if kind.starts_with("claude-code") {
        let clients = found();
        let several = clients.iter().any(|client| client.profile.is_some());
        let profile = clients.into_iter().find(|client| client.id == kind).and_then(|client| client.profile);
        return Ok(claude_by_hand(&command, profile.as_deref(), several));
    }
    let servers = json!({ "mcpServers": { NAME: entry(Format::McpServers, &command) } });
    serde_json::to_string_pretty(&servers).map_err(|error| error.to_string())
}

/// For the settings in `profile`, or the usual ones, which it says too if
/// there are `several`, as the terminal may be set to others
fn claude_by_hand(command: &str, profile: Option<&Path>, several: bool) -> String {
    let add = format!("claude mcp add --scope user {NAME} -- \"{command}\" mcp");
    if profile.is_none() && !several {
        return add;
    }
    // For PowerShell, which Windows opens, where it'd stay set
    if cfg!(windows) {
        let dir = profile.map_or("$null".into(), |dir| format!("'{}'", dir.display().to_string().replace('\'', "''")));
        return format!("& {{ $was = $env:{CLAUDE_DIR}; $env:{CLAUDE_DIR} = {dir}; try {{ {add} }} finally {{ $env:{CLAUDE_DIR} = $was }} }}");
    }
    match profile {
        Some(dir) => format!("{CLAUDE_DIR}=\"{}\" {add}", dir.display()),
        None => format!("env -u {CLAUDE_DIR} {add}"),
    }
}

#[tauri::command]
pub async fn get_mcp_config(webview: Webview, kind: String) -> Option<String> {
    crate::settings::from_settings_window(&webview).then(|| by_hand(&kind).unwrap_or_else(|error| error))
}

#[tauri::command]
pub async fn copy_mcp_config(app: AppHandle, webview: Webview, kind: String) -> Result<(), String> {
    if !crate::settings::from_settings_window(&webview) {
        return Err("not allowed".into());
    }
    app.clipboard().write_text(by_hand(&kind)?).map_err(|error| error.to_string())
}

/// The file with the server, started with `command`, or without it, and
/// without the `old` ones
fn set_json(path: &Path, format: Format, command: Option<&String>, old: &[&str]) -> Result<String, String> {
    let original = std::fs::read_to_string(path).unwrap_or_default();
    let mut config = read_json(path)?;
    let root = config.as_object_mut().unwrap();
    let key = servers_key(format);
    if let Some(command) = command {
        let servers = root.entry(key).or_insert_with(|| Value::Object(Map::new()));
        if !servers.is_object() {
            return Err(format!("\"{key}\" in {} isn't an object, so it was left as it is", path.display()));
        }
        let servers = servers.as_object_mut().unwrap();
        // One that starts it already stays, with what the user added to it
        if !servers.get(NAME).is_some_and(|there| is_latest(format, &there.to_string(), command)) {
            // In the old entry's place, if there is one
            let place = servers.keys().position(|name| old.contains(&name.as_str()));
            match place.filter(|_| !servers.contains_key(NAME)) {
                Some(index) => servers.shift_insert(index, NAME.into(), entry(format, command)),
                None => servers.insert(NAME.into(), entry(format, command)),
            };
        }
        for name in old {
            servers.shift_remove(*name);
        }
    } else if let Some(servers) = root.get_mut(key).and_then(Value::as_object_mut) {
        for name in old.iter().chain([&NAME]) {
            servers.shift_remove(*name);
        }
    }
    // In the file's own indentation
    let indent = original
        .lines()
        .skip(1)
        .find(|line| !line.trim().is_empty())
        .map(|line| &line[..line.len() - line.trim_start().len()])
        .filter(|indent| !indent.is_empty())
        .unwrap_or("  ");
    let mut out = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(indent.as_bytes());
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, formatter);
    serde::Serialize::serialize(&config, &mut serializer).map_err(|error| error.to_string())?;
    let mut text = String::from_utf8(out).map_err(|error| error.to_string())?;
    if original.ends_with('\n') || original.is_empty() {
        text.push('\n');
    }
    Ok(text)
}

/// The byte range of `[mcp_servers.<name>]` in config.toml, with its own
/// subtables like `[mcp_servers.<name>.env]`, up to the next other table or
/// the comments before that
fn toml_section(text: &str, name: &str) -> Option<(usize, usize)> {
    let is_ours = |header: &str| {
        let header = header.trim().trim_start_matches('[').trim_end_matches(']').trim();
        let header = header.replace(&format!("\"{name}\""), name);
        header == format!("mcp_servers.{name}") || header.starts_with(&format!("mcp_servers.{name}."))
    };
    let mut start = None;
    // After its last line, and the blank ones following it
    let mut end = 0;
    let mut commented = false;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            match (start, is_ours(trimmed.split('#').next().unwrap_or(""))) {
                (None, true) => start = Some(offset),
                (Some(_), false) => break,
                _ => {}
            }
        }
        offset += line.len();
        commented = trimmed.starts_with('#') || (commented && trimmed.is_empty());
        if !commented {
            end = offset;
        }
    }
    start.map(|start| (start, end))
}

/// `command` quoted as JSON does, which TOML reads the same
fn toml_entry(command: &str) -> String {
    format!("[mcp_servers.{NAME}]\ncommand = {}\nargs = [\"mcp\"]\n", json!(command))
}

fn set_toml(text: &str, command: Option<&String>, old: &[&str]) -> String {
    let mut text = text.to_string();
    // As in `set_json`
    let there = command.is_some_and(|command| toml_section(&text, NAME).is_some_and(|(start, end)| is_latest(Format::Toml, &text[start..end], command)));
    for name in old.iter().chain(Some(&NAME).filter(|_| !there)) {
        if let Some((start, end)) = toml_section(&text, name) {
            text.replace_range(start..end, "");
        }
    }
    if let Some(command) = command.filter(|_| !there) {
        let trimmed = text.trim_end().len();
        text.truncate(trimmed);
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&toml_entry(command));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r#"C:\Users\a "b"\ligma.exe"#;

    fn exe() -> String {
        EXE.into()
    }

    /// `text` in a file of its own, for as long as `check` runs
    fn with_file<T>(name: &str, text: &str, check: impl FnOnce(&Path) -> T) -> T {
        let path = std::env::temp_dir().join(format!("ligma-mcp-{name}-{}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        let result = check(&path);
        let _ = std::fs::remove_file(&path);
        result
    }

    #[test]
    fn toml_adds_and_removes_only_its_section() {
        let before = "model = \"o3\"\n\n[mcp_servers.other]\ncommand = \"x\"\n";
        let added = set_toml(before, Some(&exe()), &[]);
        assert!(added.starts_with(before.trim_end()) && added.contains(r#"command = "C:\\Users\\a \"b\"\\ligma.exe""#));
        let again = set_toml(&added, Some(&exe()), &[]);
        assert_eq!(again, added);
        with_file("a.toml", &added, |path| {
            assert_eq!(connected(Format::Toml, path, EXE), Ok("on"));
            assert_eq!(connected(Format::Toml, path, "/elsewhere"), Ok("outdated"));
        });
        let removed = set_toml(&format!("{added}[mcp_servers.{NAME}.env]\nA = \"1\"\n\n# Mine\n[profiles.x]\nmodel = \"y\"\n"), None, &[]);
        assert!(removed.contains("[mcp_servers.other]") && removed.contains("# Mine\n[profiles.x]") && removed.contains("[profiles.x]") && !removed.contains(NAME));
    }

    const FIGWRIGHT: &str = r#"{"command":"npx","args":["-y","@figwright/mcp@0.8.1"]}"#;

    #[test]
    fn toml_replaces_what_ligma_used_before() {
        let before = "[mcp_servers.figwright]\ncommand = \"npx\"\nargs = [\"-y\", \"@figwright/mcp@0.8.1\"]\n\n[mcp_servers.other]\ncommand = \"x\"\n";
        let names = with_file("b.toml", before, |path| old(Format::Toml, path)).unwrap();
        assert_eq!(names, ["figwright"]);
        assert_eq!(with_file("c.toml", before, |path| connected(Format::Toml, path, EXE)), Ok("outdated"));
        let added = set_toml(before, Some(&exe()), &names);
        assert!(!added.contains("figwright") && added.contains("[mcp_servers.other]"));
        assert!(!set_toml(before, None, &names).contains("figwright"));
        // One the user added to
        let theirs = before.replace("\n\n", "\nenv = { A = \"1\" }\n\n");
        assert!(with_file("e.toml", &theirs, |path| old(Format::Toml, path)).unwrap().is_empty());
        let subtable = before.replace("\n\n", "\n\n[mcp_servers.figwright.env]\nA = \"1\"\n\n");
        assert!(with_file("f.toml", &subtable, |path| old(Format::Toml, path)).unwrap().is_empty());
    }

    #[test]
    fn json_replaces_what_ligma_used_before_in_place() {
        let before = format!(
            r#"{{"mcpServers":{{"a":{{}},"figwright":{FIGWRIGHT},"figma-bridge":{{"command":"cmd","args":["/c","npx","-y","@gethopp/figma-mcp-bridge@0.4.0"]}},"b":{{}}}}}}"#
        );
        with_file("d.json", &before, |path| {
            let names = old(Format::McpServers, path).unwrap();
            assert_eq!(names, ["figwright", "figma-bridge"]);
            let text = set_json(path, Format::McpServers, Some(&exe()), &names).unwrap();
            let config: Value = serde_json::from_str(&text).unwrap();
            let names: Vec<&String> = config["mcpServers"].as_object().unwrap().keys().collect();
            assert_eq!(names, ["a", NAME, "b"]);
            std::fs::write(path, text).unwrap();
            assert_eq!(connected(Format::McpServers, path, EXE), Ok("on"));
            let without: Value = serde_json::from_str(&set_json(path, Format::McpServers, None, &[]).unwrap()).unwrap();
            assert_eq!(without, json!({ "mcpServers": { "a": {}, "b": {} } }));
        });
    }

    #[test]
    fn leaves_figwright_set_up_by_hand() {
        let ours = |entry: &str| by_ligma(Format::McpServers, entry, "@figwright/mcp");
        assert!(ours(FIGWRIGHT));
        assert!(ours(r#"{"type":"stdio","command":"npx","args":["-y","@figwright/mcp@0.7.0"],"env":{}}"#));
        for theirs in [
            r#"{"command":"npx","args":["-y","@figwright/mcp@latest"]}"#,
            r#"{"command":"npx","args":["-y","@figwright/mcp"]}"#,
            r#"{"command":"npx","args":["-y","@figwright/mcp@0.8.1","--port","1"]}"#,
            r#"{"command":"npx","args":["-y","@figwright/mcp@0.8.1"],"env":{"A":"1"}}"#,
            r#"{"command":"npx","args":["-y","@figwright/mcp@0.8.1"],"disabled":true}"#,
            r#"{"command":"bunx","args":["-y","@figwright/mcp@0.8.1"]}"#,
            r#"{"url":"http://localhost"}"#,
        ] {
            assert!(!ours(theirs), "{theirs}");
        }
        // It stays, and doesn't make the tool look set up
        let config = r#"{"mcpServers":{"figwright":{"command":"npx","args":["-y","@figwright/mcp@latest"]}}}"#;
        with_file("g.json", config, |path| {
            assert_eq!(connected(Format::McpServers, path, EXE), Ok("off"));
            let text = set_json(path, Format::McpServers, Some(&exe()), &old(Format::McpServers, path).unwrap()).unwrap();
            assert!(text.contains("@latest"));
        });
    }

    #[test]
    fn migrates_nothing_over_a_server_of_the_same_name() {
        let migrates = |ligma: &str| {
            let config = format!(r#"{{"mcpServers":{{"figwright":{FIGWRIGHT}{ligma}}}}}"#);
            with_file("h.json", &config, |path| migrates(Format::McpServers, path, EXE)).unwrap()
        };
        assert!(migrates(""));
        assert!(migrates(&format!(r#","{NAME}":{}"#, entry(Format::McpServers, EXE))));
        assert!(!migrates(&format!(r#","{NAME}":{{"url":"http://localhost"}}"#)));
        assert!(!with_file("i.json", "{}", |path| super::migrates(Format::McpServers, path, EXE)).unwrap());
    }

    #[test]
    fn migrating_keeps_what_was_added_to_ligmas_own() {
        let ours = json!({ "command": EXE, "args": ["mcp"], "env": { "A": "1" }, "timeout": 5 });
        let config = format!(r#"{{"mcpServers":{{"figwright":{FIGWRIGHT},"{NAME}":{ours}}}}}"#);
        with_file("j.json", &config, |path| {
            assert!(super::migrates(Format::McpServers, path, EXE).unwrap());
            let text = set_json(path, Format::McpServers, Some(&exe()), &["figwright"]).unwrap();
            assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), json!({ "mcpServers": { NAME: ours } }));
        });

        let figwright = "[mcp_servers.figwright]\ncommand = \"npx\"\nargs = [\"-y\", \"@figwright/mcp@0.8.1\"]\n\n";
        let ours = format!("{}startup_timeout_sec = 5\n\n[mcp_servers.{NAME}.env]\nA = \"1\"\n", toml_entry(EXE));
        let config = format!("{figwright}{ours}");
        assert!(with_file("k.toml", &config, |path| super::migrates(Format::Toml, path, EXE)).unwrap());
        assert_eq!(set_toml(&config, Some(&exe()), &["figwright"]), ours);
        // Another command's is replaced
        assert_eq!(set_toml(&config, Some(&"/new".to_string()), &["figwright"]), toml_entry("/new"));
    }

    #[test]
    fn finds_each_of_claude_codes_folders() {
        let home = std::env::temp_dir().join(format!("ligma-home-{}", std::process::id()));
        for dir in [".claude", ".claude-main", ".claude-pool", ".claude-empty", "elsewhere"] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        for file in [".claude.json", ".claude/.claude.json", ".claude-main/.claude.json", ".claude-pool/.claude.json"] {
            std::fs::write(home.join(file), "{}").unwrap();
        }
        let ids = |dir: Option<&str>| claude_code(&home, dir.map(|dir| home.join(dir))).into_iter().map(|one| one.id).collect::<Vec<_>>();
        assert_eq!(ids(None), ["claude-code", "claude-code:.claude-main", "claude-code:.claude-pool"]);
        assert_eq!(ids(Some(".claude-main")), ids(None));
        assert_eq!(ids(Some(".claude"))[1], "claude-code:.claude");
        assert_eq!(ids(Some("elsewhere")).last().unwrap(), "claude-code:elsewhere");
        let main = &claude_code(&home, None)[1];
        assert_eq!((main.name.as_str(), main.path.clone()), ("Claude Code (.claude-main)", home.join(".claude-main/.claude.json")));
        assert!(claude_by_hand("/ligma", main.profile.as_deref(), true).contains(".claude-main"));
        assert!(claude_by_hand("/ligma", None, true).contains(CLAUDE_DIR));
        assert!(!claude_by_hand("/ligma", None, false).contains(CLAUDE_DIR));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn claude_code_keeps_what_it_had_if_adding_fails() {
        let ran = |command: &str, there: Option<&str>, fails: &str| {
            let calls = std::cell::RefCell::new(Vec::new());
            let result = set_claude(command, there.map(str::to_owned), &["figwright"], |args| {
                calls.borrow_mut().push(args[1].to_owned() + " " + args[4]);
                if args[1] == fails { Err("no".into()) } else { Ok(()) }
            });
            (result.is_ok(), calls.into_inner())
        };
        let entry = r#"{"command":"/old","args":["mcp"]}"#;
        let (add, remove, back) = (format!("add {NAME}"), format!("remove {NAME}"), format!("add-json {NAME}"));
        let figwright = "remove figwright".to_owned();
        assert_eq!(ran("/new", None, ""), (true, vec![add.clone(), figwright.clone()]));
        assert_eq!(ran("/new", Some(entry), ""), (true, vec![remove.clone(), add.clone(), figwright.clone()]));
        assert_eq!(ran("/old", Some(entry), ""), (true, vec![figwright.clone()]));
        assert_eq!(ran("/new", None, "add"), (false, vec![add.clone()]));
        assert_eq!(ran("/new", Some(entry), "add"), (false, vec![remove.clone(), add, back]));
        assert_eq!(ran("", Some(entry), ""), (true, vec![remove, figwright]));
    }

    /// Runs the installed Claude Code on settings in a folder of its own:
    /// `LIGMA_CLAUDE_TEST=<empty folder> cargo test claude_code_adds -- --ignored`
    #[test]
    #[ignore = "needs Claude Code"]
    fn claude_code_adds_and_removes_it() {
        let dir = PathBuf::from(std::env::var_os("LIGMA_CLAUDE_TEST").expect("a folder to try it in"));
        let path = dir.join(".claude.json");
        let servers = json!({ "mcpServers": { "figwright": serde_json::from_str::<Value>(FIGWRIGHT).unwrap(), NAME: { "command": "/old", "args": ["mcp"] } } });
        std::fs::write(&path, servers.to_string()).unwrap();
        let client = Found { id: "test".into(), name: "Test".into(), format: Format::ClaudeCode, path: path.clone(), profile: Some(dir) };
        let exe = executable().unwrap();
        assert_eq!(connected(Format::ClaudeCode, &path, &exe), Ok("outdated"));
        set(&client, true).unwrap();
        assert_eq!(connected(Format::ClaudeCode, &path, &exe), Ok("on"));
        set(&client, false).unwrap();
        assert_eq!(connected(Format::ClaudeCode, &path, &exe), Ok("off"));
    }
}
