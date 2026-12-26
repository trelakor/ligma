//! Quick connect: finds the AI tools installed on this computer and adds
//! Ligma's MCP server to their MCP settings, or removes it, from a switch in
//! Settings
//!
//! Each tool keeps its MCP servers in a file of its own. Ligma only changes
//! its own entry, and those earlier versions added for Figwright and Figma
//! MCP Bridge, and keeps everything else as it was, including the order of
//! keys. A file it can't read is left alone, with an error. Claude Code's
//! file is written by Claude Code all the time, so its own command changes
//! that one, and Settings shows the command if Ligma can't find it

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

/// What Ligma added before it had a server of its own. The switch replaces
/// or removes them
const OLD_NAMES: [&str; 2] = ["figwright", "figma-bridge"];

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

struct Client {
    id: &'static str,
    name: &'static str,
    format: Format,
    /// Where its settings file is, if it's installed
    find: fn() -> Option<PathBuf>,
}

const CLIENTS: &[Client] = &[
    Client { id: "claude-desktop", name: "Claude Desktop", format: Format::McpServers, find: claude_desktop },
    Client { id: "claude-code", name: "Claude Code", format: Format::ClaudeCode, find: claude_code },
    Client { id: "codex", name: "Codex", format: Format::Toml, find: codex },
    Client { id: "cursor", name: "Cursor", format: Format::McpServers, find: cursor },
    Client { id: "vscode", name: "Visual Studio Code", format: Format::VsCode, find: vscode },
    Client { id: "windsurf", name: "Windsurf", format: Format::McpServers, find: windsurf },
    Client { id: "gemini", name: "Gemini CLI", format: Format::McpServers, find: gemini },
    Client { id: "antigravity", name: "Antigravity", format: Format::McpServers, find: antigravity },
];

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

fn claude_code() -> Option<PathBuf> {
    let home = home()?;
    let file = home.join(".claude.json");
    (file.is_file() || home.join(".claude").is_dir()).then_some(file)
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
    id: &'static str,
    name: &'static str,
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

/// "off", "on" or "outdated", for a server started with `command`
fn connected(format: Format, path: &Path, command: &str) -> Result<&'static str, String> {
    let old = OLD_NAMES.iter().try_fold(false, |old, name| Ok::<_, String>(old || current(format, path, name)?.is_some()))?;
    let Some(found) = current(format, path, NAME)? else { return Ok(if old { "outdated" } else { "off" }) };
    let latest = match format {
        Format::Toml => found.contains(&toml_entry(command)),
        // Claude Code adds fields of its own
        _ => serde_json::from_str::<Value>(&found).is_ok_and(|found| found["command"] == command && found["args"] == json!(["mcp"])),
    };
    Ok(if latest && !old { "on" } else { "outdated" })
}

fn state(client: &Client, path: &Path) -> ClientState {
    let found = executable().and_then(|command| connected(client.format, path, &command));
    let (state, error) = match found {
        Ok(state) => (state, None),
        Err(error) => ("off", Some(error)),
    };
    let manual = matches!(client.format, Format::ClaudeCode) && claude().is_none();
    ClientState { id: client.id, name: client.name, state, manual, path: path.display().to_string(), error }
}

/// The AI tools found on this computer
#[tauri::command]
pub async fn get_mcp_clients(webview: Webview) -> Vec<ClientState> {
    if !crate::settings::from_settings_window(&webview) {
        return Vec::new();
    }
    CLIENTS.iter().filter_map(|client| Some(state(client, &(client.find)()?))).collect()
}

/// Adds the server to a tool's MCP settings (`on`), or updates it, or
/// removes it
#[tauri::command]
pub async fn set_mcp_client(webview: Webview, id: String, on: bool) -> Result<ClientState, String> {
    if !crate::settings::from_settings_window(&webview) {
        return Err("not allowed".into());
    }
    let client = CLIENTS.iter().find(|client| client.id == id).ok_or("No such AI tool")?;
    let path = (client.find)().ok_or_else(|| format!("{} isn't installed", client.name))?;
    set(client.format, &path, on)?;
    log::info!("{} {NAME} for {}", if on { "added" } else { "removed" }, client.name);
    Ok(state(client, &path))
}

fn set(format: Format, path: &Path, on: bool) -> Result<(), String> {
    // Removing works from anywhere
    let command = if on { executable()? } else { String::new() };
    let mut names = OLD_NAMES.to_vec();
    names.push(NAME);
    let mut there = Vec::new();
    for name in names {
        if current(format, path, name)?.is_some() {
            there.push(name);
        }
    }
    // Nothing to remove, and no file made for it
    if !on && there.is_empty() {
        return Ok(());
    }
    let text = match format {
        Format::ClaudeCode => {
            let claude = claude().ok_or("Ligma couldn't find the claude command. Copy the command below and run it in a terminal.")?;
            // It has no way to replace one
            for name in there {
                run(&claude, &["mcp", "remove", "--scope", "user", name])?;
            }
            return if on { run(&claude, &["mcp", "add", "--scope", "user", NAME, "--", &command, "mcp"]) } else { Ok(()) };
        }
        Format::Toml => set_toml(&std::fs::read_to_string(path).unwrap_or_default(), on.then_some(&command)),
        format => set_json(path, format, on.then_some(&command))?,
    };
    write(path, &text)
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

/// Runs Claude Code's command, which changes its settings and ends
fn run(claude: &Path, args: &[&str]) -> Result<(), String> {
    let mut command = std::process::Command::new(claude);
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
    if cfg!(debug_assertions) || executable().is_err() {
        return;
    }
    for client in CLIENTS {
        let Some(path) = (client.find)() else { continue };
        let ours = matches!(current(client.format, &path, OLD_NAMES[0]), Ok(Some(found)) if by_ligma(&found));
        if !ours {
            continue;
        }
        match set(client.format, &path, true) {
            Ok(()) => log::info!("{} now has Ligma's own MCP server", client.name),
            Err(error) => log::warn!("Couldn't give {} Ligma's own MCP server: {error}", client.name),
        }
    }
}

fn by_ligma(entry: &str) -> bool {
    let version = entry.split_once("@figwright/mcp@").map(|(_, rest)| rest.split('"').next().unwrap_or_default());
    entry.contains("npx") && version.is_some_and(|version| version.starts_with(|c: char| c.is_ascii_digit()))
}

/// What to add by hand: the JSON most AI tools take (`"json"`), or Claude
/// Code's command (`"claude"`)
fn by_hand(kind: &str) -> Result<String, String> {
    let command = executable()?;
    if kind == "claude" {
        return Ok(format!("claude mcp add --scope user {NAME} -- \"{command}\" mcp"));
    }
    let servers = json!({ "mcpServers": { NAME: entry(Format::McpServers, &command) } });
    serde_json::to_string_pretty(&servers).map_err(|error| error.to_string())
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

/// The file with the server, started with `command`, or without it
fn set_json(path: &Path, format: Format, command: Option<&String>) -> Result<String, String> {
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
        // In the old entry's place, if there is one
        let place = servers.keys().position(|name| OLD_NAMES.contains(&name.as_str()));
        match place.filter(|_| !servers.contains_key(NAME)) {
            Some(index) => servers.shift_insert(index, NAME.into(), entry(format, command)),
            None => servers.insert(NAME.into(), entry(format, command)),
        };
        for old in OLD_NAMES {
            servers.shift_remove(old);
        }
    } else if let Some(servers) = root.get_mut(key).and_then(Value::as_object_mut) {
        for name in OLD_NAMES.iter().chain([&NAME]) {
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
/// subtables like `[mcp_servers.<name>.env]`, up to the next other table
fn toml_section(text: &str, name: &str) -> Option<(usize, usize)> {
    let is_ours = |header: &str| {
        let header = header.trim().trim_start_matches('[').trim_end_matches(']').trim();
        let header = header.replace(&format!("\"{name}\""), name);
        header == format!("mcp_servers.{name}") || header.starts_with(&format!("mcp_servers.{name}."))
    };
    let mut start = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') {
            match (start, is_ours(trimmed.split('#').next().unwrap_or(""))) {
                (None, true) => start = Some(offset),
                (Some(start), false) => return Some((start, offset)),
                _ => {}
            }
        }
        offset += line.len();
    }
    start.map(|start| (start, text.len()))
}

/// `command` quoted as JSON does, which TOML reads the same
fn toml_entry(command: &str) -> String {
    format!("[mcp_servers.{NAME}]\ncommand = {}\nargs = [\"mcp\"]\n", json!(command))
}

fn set_toml(text: &str, command: Option<&String>) -> String {
    let mut text = text.to_string();
    for name in OLD_NAMES.iter().chain([&NAME]) {
        if let Some((start, end)) = toml_section(&text, name) {
            text.replace_range(start..end, "");
        }
    }
    if let Some(command) = command {
        let trimmed = text.trim_end().len();
        text.truncate(trimmed);
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&toml_entry(command));
    }
    text
}

/// Writes the file whole or not at all
fn write(path: &Path, text: &str) -> Result<(), String> {
    let fail = |error: std::io::Error| format!("Couldn't save {}: {error}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let temp = path.with_extension("ligma-tmp");
    std::fs::write(&temp, text).map_err(fail)?;
    std::fs::rename(&temp, path).map_err(|error| {
        let _ = std::fs::remove_file(&temp);
        fail(error)
    })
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
        let added = set_toml(before, Some(&exe()));
        assert!(added.starts_with(before.trim_end()) && added.contains(r#"command = "C:\\Users\\a \"b\"\\ligma.exe""#));
        let again = set_toml(&added, Some(&exe()));
        assert_eq!(again, added);
        with_file("a.toml", &added, |path| {
            assert_eq!(connected(Format::Toml, path, EXE), Ok("on"));
            assert_eq!(connected(Format::Toml, path, "/elsewhere"), Ok("outdated"));
        });
        let removed = set_toml(&format!("{added}[mcp_servers.{NAME}.env]\nA = \"1\"\n\n[profiles.x]\nmodel = \"y\"\n"), None);
        assert!(removed.contains("[mcp_servers.other]") && removed.contains("[profiles.x]") && !removed.contains(NAME));
    }

    #[test]
    fn toml_replaces_what_ligma_used_before() {
        let before = "[mcp_servers.figwright]\ncommand = \"npx\"\nargs = [\"-y\", \"@figwright/mcp@0.8.1\"]\n\n[mcp_servers.other]\ncommand = \"x\"\n";
        assert!(with_file("b.toml", before, |path| current(Format::Toml, path, "figwright").unwrap().is_some_and(|entry| by_ligma(&entry))));
        assert_eq!(with_file("c.toml", before, |path| connected(Format::Toml, path, EXE)), Ok("outdated"));
        let added = set_toml(before, Some(&exe()));
        assert!(!added.contains("figwright") && added.contains("[mcp_servers.other]"));
        assert!(!set_toml(before, None).contains("figwright"));
    }

    #[test]
    fn json_replaces_what_ligma_used_before_in_place() {
        let before = r#"{"mcpServers":{"a":{},"figwright":{"command":"npx"},"figma-bridge":{"command":"npx"},"b":{}}}"#;
        with_file("d.json", before, |path| {
            let text = set_json(path, Format::McpServers, Some(&exe())).unwrap();
            let config: Value = serde_json::from_str(&text).unwrap();
            let names: Vec<&String> = config["mcpServers"].as_object().unwrap().keys().collect();
            assert_eq!(names, ["a", NAME, "b"]);
            std::fs::write(path, text).unwrap();
            assert_eq!(connected(Format::McpServers, path, EXE), Ok("on"));
            let without: Value = serde_json::from_str(&set_json(path, Format::McpServers, None).unwrap()).unwrap();
            assert_eq!(without, json!({ "mcpServers": { "a": {}, "b": {} } }));
        });
    }

    #[test]
    fn leaves_figwright_set_up_by_hand() {
        assert!(by_ligma(r#"{"command":"npx","args":["-y","@figwright/mcp@0.8.1"]}"#));
        assert!(!by_ligma(r#"{"command":"npx","args":["-y","@figwright/mcp@latest"]}"#));
        assert!(!by_ligma(r#"{"command":"npx","args":["-y","@figwright/mcp"]}"#));
    }

    /// Runs the installed Claude Code on settings in a folder of its own:
    /// `CLAUDE_CONFIG_DIR=<empty folder> cargo test claude_code -- --ignored`
    #[test]
    #[ignore = "needs Claude Code"]
    fn claude_code_adds_and_removes_it() {
        let path = PathBuf::from(std::env::var_os("CLAUDE_CONFIG_DIR").expect("a folder to try it in")).join(".claude.json");
        let old = json!({ "mcpServers": { "figwright": { "type": "stdio", "command": "npx", "args": ["-y", "@figwright/mcp@0.8.1"] } } });
        std::fs::write(&path, old.to_string()).unwrap();
        let exe = executable().unwrap();
        assert_eq!(connected(Format::ClaudeCode, &path, &exe), Ok("outdated"));
        set(Format::ClaudeCode, &path, true).unwrap();
        assert_eq!(connected(Format::ClaudeCode, &path, &exe), Ok("on"));
        set(Format::ClaudeCode, &path, false).unwrap();
        assert_eq!(connected(Format::ClaudeCode, &path, &exe), Ok("off"));
    }
}
