//! `ligma mcp`, which AI tools start and talk to over stdio. It answers
//! what it can itself, and passes tool calls to the running Ligma, which it
//! opens for the first one if it isn't. Ends when the AI tool closes its
//! input. No window, and nothing but MCP messages on stdout

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use interprocess::local_socket::Stream;
use serde_json::{json, Value};

use super::protocol::{answer, Action, Session};
use super::socket::{connect, send_line};

/// Longest wait for Ligma to open and take calls. Below the minute some
/// AI tools give a call
const OPEN_TIMEOUT: Duration = Duration::from_secs(30);

const CLOSED: &str = "Ligma closed before it answered. Try again to open it.";

/// A call Ligma hasn't answered yet
struct Pending {
    /// The client's id for it
    id: Value,
    modern: bool,
    /// Where the files in its answer go
    folder: Option<String>,
    /// Connection it went over, to fail it if that one ends
    connection: u64,
}

#[derive(Default)]
struct State {
    /// By the number it's sent to Ligma under
    pending: HashMap<u64, Pending>,
    next_call: u64,
    next_connection: u64,
}

#[derive(Default)]
struct Launcher {
    state: Mutex<State>,
    /// The connection to Ligma, if there's one, and its number. Held while
    /// connecting, so calls made meanwhile wait for the same one
    link: Mutex<Option<(u64, Arc<Stream>)>>,
}

impl State {
    /// Forgets the client's call `id`, and returns its number
    fn cancel(&mut self, id: &Value) -> Option<u64> {
        let number = self.pending.iter().find(|(_, call)| call.id == *id).map(|(&number, _)| number)?;
        self.pending.remove(&number);
        Some(number)
    }

    /// Takes the calls that went over `connection`, which ended
    fn lost(&mut self, connection: u64) -> Vec<Pending> {
        self.pending.extract_if(|_, call| call.connection == connection).map(|(_, call)| call).collect()
    }
}

fn write(message: &Value) {
    // The AI tool is gone if this fails, and its input ends too
    let _ = send_line(&mut std::io::stdout().lock(), message);
}

pub fn run() {
    let launcher = Arc::new(Launcher::default());
    let mut session = Session::default();
    // The program that started this, over the name it gives itself
    let started_by = super::caller::ai_tool();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { return };
        if line.trim().is_empty() {
            continue;
        }
        match session.handle(&line) {
            Action::Reply(reply) => write(&reply),
            Action::Cancel(id) => {
                let launcher = launcher.clone();
                let number = launcher.state.lock().unwrap().cancel(&id);
                if let Some(number) = number {
                    // Another call may be opening Ligma, which holds the link
                    std::thread::spawn(move || launcher.tell_cancelled(number));
                }
            }
            Action::Nothing => {}
            Action::Call { id, tool, args, client, modern } => {
                let number = {
                    let mut state = launcher.state.lock().unwrap();
                    state.next_call += 1;
                    let number = state.next_call;
                    state.pending.insert(number, Pending { id, modern, folder: args["folder"].as_str().map(str::to_owned), connection: 0 });
                    number
                };
                let client = started_by.or(client.as_deref());
                let mut message = json!({ "id": number, "tool": tool, "args": args, "client": client });
                let launcher = launcher.clone();
                // Opening Ligma takes a while, and other messages may come
                std::thread::spawn(move || {
                    // Ligma says so if the arguments aren't an object
                    let changes = message["args"].get_mut("changes");
                    let ready = changes.map_or(Ok(()), |changes| attach_images(changes, &mut MAX_IMAGES.clone()));
                    if let Err(error) = ready.and_then(|()| launcher.send(number, &message)) {
                        launcher.finish(number, Err(error));
                    }
                });
            }
        }
    }
}

impl Launcher {
    /// Answers call `number`, unless it was cancelled or answered already
    fn finish(&self, number: u64, outcome: Result<Value, String>) {
        let call = self.state.lock().unwrap().pending.remove(&number);
        if let Some(call) = call {
            let outcome = outcome.and_then(|content| save(content, call.folder.as_deref()));
            write(&answer(&call.id, outcome, call.modern));
        }
    }

    /// Tells Ligma, so it stops asking the user what the call wanted. After
    /// the call itself, as both hold the link
    fn tell_cancelled(&self, number: u64) {
        let link = self.link.lock().unwrap();
        if let Some((_, to)) = link.as_ref() {
            let _ = send_line(&mut &**to, &json!({ "cancel": number }));
        }
    }

    fn send(self: &Arc<Self>, number: u64, message: &Value) -> Result<(), String> {
        let mut link = self.link.lock().unwrap();
        // Ligma may have quit since the last call, so once more on a new
        // connection
        for _ in 0..2 {
            if link.is_none() {
                *link = Some(self.open()?);
            }
            let (connection, to) = link.as_ref().unwrap();
            match self.state.lock().unwrap().pending.get_mut(&number) {
                Some(call) => call.connection = *connection,
                None => return Ok(()),
            }
            if send_line(&mut &**to, message).is_ok() {
                return Ok(());
            }
            *link = None;
        }
        Err("Ligma stopped taking calls. Try again.".into())
    }

    /// Connects to Ligma, opening it if it isn't running
    fn open(self: &Arc<Self>) -> Result<(u64, Arc<Stream>), String> {
        let stream = match connect() {
            Ok(stream) => stream,
            Err(_) => {
                open_ligma().map_err(|error| format!("Ligma isn't running and couldn't be opened: {error}"))?;
                wait_for_ligma()?
            }
        };
        let stream = Arc::new(stream);
        let receive = stream.clone();
        let number = {
            let mut state = self.state.lock().unwrap();
            state.next_connection += 1;
            state.next_connection
        };
        let launcher = self.clone();
        std::thread::spawn(move || launcher.listen(number, &*receive));
        Ok((number, stream))
    }

    /// Passes on Ligma's answers until the connection ends
    fn listen(&self, connection: u64, receive: impl std::io::Read) {
        for line in BufReader::new(receive).lines().map_while(Result::ok) {
            let Ok(mut reply) = serde_json::from_str::<Value>(&line) else { continue };
            let Some(number) = reply["id"].as_u64() else { continue };
            let outcome = match reply["error"].as_str() {
                Some(error) => Err(error.to_owned()),
                None => Ok(reply["content"].take()),
            };
            self.finish(number, outcome);
        }
        // In one go, as a call may be going over another connection by now
        let lost = self.state.lock().unwrap().lost(connection);
        for call in lost {
            write(&answer(&call.id, Err(CLOSED.into()), call.modern));
        }
        let mut link = self.link.lock().unwrap();
        if link.as_ref().is_some_and(|(number, _)| *number == connection) {
            *link = None;
        }
    }
}

/// Of all the images from files in one edit, in bytes
const MAX_IMAGES: usize = 40_000_000;

/// Puts images in place of their paths wherever `changes` has `"image"`, as
/// `data:` links. They're read here for the same reason files are saved here
fn attach_images(changes: &mut Value, left: &mut usize) -> Result<(), String> {
    use base64::Engine;
    // Their fields have the file's own names, which may be "image" too
    const NAMED: [&str; 3] = ["properties", "modes", "value"];
    match changes {
        Value::Array(items) => items.iter_mut().try_for_each(|item| attach_images(item, left)),
        Value::Object(fields) => fields.iter_mut().filter(|(name, _)| !NAMED.contains(&name.as_str())).try_for_each(|(name, value)| match value.as_str() {
            Some(image) if name == "image" && is_path(image) => {
                let path = file_path(image);
                let shown = path.display();
                let data = read_file(&path, *left).map_err(|error| format!("Couldn't read the image {shown}: {error}"))?;
                *left = left.checked_sub(data.len()).ok_or("The images are over 40 MB together. Use fewer in one edit, or smaller ones.")?;
                // By what's in it, so no other file ends up in Figma
                let kind = match data.as_slice() {
                    [0x89, b'P', b'N', b'G', ..] => "png",
                    [0xff, 0xd8, 0xff, ..] => "jpeg",
                    [b'G', b'I', b'F', b'8', ..] => "gif",
                    _ => return Err(format!("{shown} isn't a PNG, JPG or GIF, the images Figma takes.")),
                };
                *value = json!(format!("data:image/{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(data)));
                Ok(())
            }
            _ => attach_images(value, left),
        }),
        _ => Ok(()),
    }
}

/// The file at `path`, up to just past `most` bytes. Only one on this
/// computer, as Windows signs in to the one a network path names, and not a
/// device or pipe, which may never end
fn read_file(path: &std::path::Path, most: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    use std::path::{Component, Prefix};
    let elsewhere = match path.components().next() {
        Some(Component::Prefix(prefix)) => !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        // Windows takes \\\\host and \??\UNC\host for network paths too, which
        // Rust sees no prefix in
        Some(Component::RootDir) => cfg!(windows) && path.to_string_lossy()[1..].starts_with(['\\', '/', '?']),
        _ => false,
    };
    if elsewhere {
        return Err(std::io::Error::other("it isn't on this computer"));
    }
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::other("it isn't a file"));
    }
    let mut data = Vec::new();
    std::fs::File::open(path)?.take(most as u64 + 1).read_to_end(&mut data)?;
    Ok(data)
}

/// Rather than a link, or the hash of an image in the file
fn is_path(image: &str) -> bool {
    let link = ["http://", "https://", "data:"].iter().any(|scheme| image.starts_with(scheme));
    !link && !(image.len() == 40 && image.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn file_path(image: &str) -> std::path::PathBuf {
    if let Some(path) = image.starts_with("file:").then(|| tauri::Url::parse(image).ok()?.to_file_path().ok()).flatten() {
        return path;
    }
    match image.strip_prefix("~/").zip(std::env::home_dir()) {
        Some((rest, home)) => home.join(rest),
        None => image.into(),
    }
}

/// The kind of content in Ligma's answers that holds files, by name and in
/// base64. They're saved here, as this runs in the agent's folder and with
/// its permissions, and the agent gets where they are
pub const FILES: &str = "ligma/files";

const EXPORTS: [&str; 6] = ["svg", "png", "jpg", "pdf", "gif", "webp"];

fn save(mut content: Value, folder: Option<&str>) -> Result<Value, String> {
    use base64::Engine;
    let Some(at) = content.as_array().and_then(|parts| parts.iter().position(|part| part["type"] == FILES)) else { return Ok(content) };
    let files = content.as_array_mut().unwrap().remove(at);
    let folder = std::path::PathBuf::from(folder.unwrap_or_default());
    let here = std::env::current_dir().map_err(|error| error.to_string())?;
    // Where AI tools that have no folder of their own start it
    if !folder.is_absolute() && here.parent().is_none() {
        return Err("Pass folder as an absolute path.".into());
    }
    let folder = here.join(folder);
    let failed = |error: std::io::Error| format!("Couldn't save to {}: {error}", folder.display());
    std::fs::create_dir_all(&folder).map_err(failed)?;
    let mut paths = Vec::new();
    for file in files["files"].as_array().into_iter().flatten() {
        let name = file["name"].as_str().unwrap_or_default();
        let plain = !name.starts_with('.') && !name.contains(['/', '\\', ':', '\0']);
        if !plain || !name.rsplit_once('.').is_some_and(|(_, extension)| EXPORTS.contains(&extension)) {
            return Err(format!("Ligma can't save a file named {name}"));
        }
        let data = base64::engine::general_purpose::STANDARD.decode(file["data"].as_str().unwrap_or_default()).map_err(|error| error.to_string())?;
        let path = folder.join(name);
        replace(&path, &data).map_err(failed)?;
        paths.push(json!({ "node": file["node"], "path": path }));
    }
    content.as_array_mut().unwrap().push(json!({ "type": "text", "text": json!({ "saved": paths }).to_string() }));
    Ok(content)
}

/// Writes `data` to a new file and puts that at `path`. Over a link there it
/// replaces the link, rather than writing to where that goes
fn replace(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let temp = path.with_file_name(format!(".ligma-{}.tmp", super::tasks::random_id()));
    let made = std::fs::OpenOptions::new().write(true).create_new(true).open(&temp).and_then(|mut file| file.write_all(data));
    made.and_then(|()| std::fs::rename(&temp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })
}

fn wait_for_ligma() -> Result<Stream, String> {
    let until = Instant::now() + OPEN_TIMEOUT;
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(250));
        if let Ok(stream) = connect() {
            return Ok(stream);
        }
    }
    Err("Ligma is taking long to open. Try again in a moment.".into())
}

/// Opens Ligma apart from this process, which the AI tool ends whenever it
/// likes. On macOS through the system, which keeps it behind the AI tool
fn open_ligma() -> std::io::Result<()> {
    let exe = executable()?;
    #[cfg(target_os = "macos")]
    if let Some(bundle) = exe.ancestors().find(|path| path.extension().is_some_and(|extension| extension == "app")) {
        let opened = Command::new("/usr/bin/open").arg("-g").arg(bundle).stdin(Stdio::null()).stdout(Stdio::null()).status()?;
        return if opened.success() { Ok(()) } else { Err(std::io::Error::other("macOS couldn't open it")) };
    }
    let mut command = Command::new(exe);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(target_os = "linux")]
    command.envs(session());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        // AI tools may end what they started as a group, which not every
        // group lets a process leave
        if command.creation_flags(DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB).spawn().is_ok() {
            return Ok(());
        }
        command.creation_flags(DETACHED_PROCESS);
    }
    command.spawn().map(|_| ())
}

/// What Ligma's windows need from the desktop session, from systemd, where
/// desktops keep it. Many AI tools don't pass it on to their servers
#[cfg(target_os = "linux")]
fn session() -> Vec<(String, String)> {
    let missing = |name: &str| std::env::var_os(name).is_none_or(|value| value.is_empty());
    if !missing("XDG_RUNTIME_DIR") && !(missing("DISPLAY") && missing("WAYLAND_DISPLAY")) {
        return Vec::new();
    }
    let Some(runtime) = super::socket::runtime_dir() else { return Vec::new() };
    let output = Command::new("systemctl").args(["--user", "show-environment"]).env("XDG_RUNTIME_DIR", &runtime).stdin(Stdio::null()).output();
    let mut session = output.map(|output| variables(&String::from_utf8_lossy(&output.stdout))).unwrap_or_default();
    session.push(("XDG_RUNTIME_DIR".into(), runtime.display().to_string()));
    session.retain(|(name, _)| missing(name));
    session
}

/// The `NAME=value` lines about the session. Values systemd quoted, for
/// characters these don't have, are left out
#[cfg(any(target_os = "linux", test))]
fn variables(listed: &str) -> Vec<(String, String)> {
    const PASSED: [&str; 6] = ["DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "DBUS_SESSION_BUS_ADDRESS", "GTK_IM_MODULE", "XMODIFIERS"];
    listed
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(name, value)| (PASSED.contains(name) || name.starts_with("XDG_")) && !value.starts_with("$'"))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

fn executable() -> std::io::Result<std::path::PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(exe) = crate::desktop_entry::executable() {
        return Ok(exe);
    }
    std::env::current_exe()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_session_from_systemd() {
        let listed = "HOME=/home/a\nDISPLAY=:0\nXDG_CURRENT_DESKTOP=ubuntu:GNOME\nXDG_DATA_DIRS=$'/a b'\nDBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus\n";
        let expected = [("DISPLAY", ":0"), ("XDG_CURRENT_DESKTOP", "ubuntu:GNOME"), ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus")];
        assert_eq!(variables(listed), expected.map(|(name, value)| (name.to_owned(), value.to_owned())));
    }

    #[test]
    fn loses_only_the_calls_of_a_connection() {
        let mut state = State::default();
        for (number, connection) in [(1, 1), (2, 2), (3, 1), (4, 0)] {
            state.pending.insert(number, Pending { id: json!(format!("call-{number}")), modern: true, folder: None, connection });
        }
        // Sent again over the next connection before the last one's end was
        // noticed
        state.pending.get_mut(&3).unwrap().connection = 2;
        assert_eq!(state.lost(1).len(), 1);
        assert_eq!(state.cancel(&json!("call-3")), Some(3));
        assert_eq!(state.cancel(&json!("call-3")), None);
        assert!(state.pending.contains_key(&2) && state.pending.contains_key(&4) && state.pending.len() == 2);
    }

    #[test]
    fn attaches_only_images() {
        let folder = std::env::temp_dir().join(format!("ligma-images-{}", super::super::tasks::random_id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (photo, notes) = (folder.join("a photo.png"), folder.join("notes.png"));
        std::fs::write(&photo, b"\x89PNG\r\n").unwrap();
        std::fs::write(&notes, b"secret").unwrap();
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let mut changes = json!([
            { "op": "create", "children": [{ "fills": [{ "image": photo }, "#fff"] }] },
            { "op": "set", "fills": [{ "image": "https://example.com/a.png" }, { "image": hash }], "name": "image", "properties": { "image": "Large" }, "modes": { "image": "Dark" } },
        ]);
        let other = changes[1].clone();
        attach_images(&mut changes, &mut 100).unwrap();
        assert_eq!(changes[0]["children"][0]["fills"], json!([{ "image": "data:image/png;base64,iVBORw0K" }, "#fff"]));
        assert_eq!(changes[1], other);
        let link = tauri::Url::from_file_path(&photo).unwrap();
        assert_eq!(file_path(link.as_str()), photo);
        let attach = |path: &std::path::Path, mut left: usize| attach_images(&mut json!([{ "image": path }]), &mut left).unwrap_err();
        assert!(attach(&notes, 100).contains("isn't a PNG"));
        assert!(attach(&photo, 5).contains("40 MB"));
        assert!(attach(&folder.join("none.png"), 100).contains("Couldn't read"));
        assert!(attach(&folder, 100).contains("isn't a file"));
        #[cfg(unix)]
        assert!(attach("/dev/zero".as_ref(), 100).contains("isn't a file"));
        #[cfg(windows)]
        for path in [r"\\host\share\a.png", "//host/share/a.png", r"\\\host\share\a.png", r"\\\\host\share\a.png", r"\\?\UNC\host\share\a.png", r"\??\UNC\host\share\a.png", r"\\.\pipe\a.png"] {
            assert!(attach(path.as_ref(), 100).contains("isn't on this computer"), "{path}");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn saves_files_only_in_the_folder() {
        let folder = std::env::temp_dir().join(format!("ligma-export-{}", std::process::id()));
        let content = |name: &str| json!([{ "type": "text", "text": "{}" }, { "type": FILES, "files": [{ "node": "1:2", "name": name, "data": "aGk=" }] }]);
        let saved = save(content("icon.svg"), folder.to_str()).unwrap();
        assert!(saved[1]["text"].as_str().unwrap().contains("icon.svg"));
        assert_eq!(saved.as_array().unwrap().len(), 2);
        assert_eq!(std::fs::read(folder.join("icon.svg")).unwrap(), b"hi");
        for name in ["../icon.svg", ".svg", "a/b.svg", "a\\b.svg", "run.sh", "svg"] {
            assert!(save(content(name), folder.to_str()).is_err(), "{name}");
        }
        // Again, and over a link to another file
        #[cfg(unix)]
        {
            let other = folder.join("other.txt");
            std::fs::write(&other, "keep").unwrap();
            std::fs::remove_file(folder.join("icon.svg")).unwrap();
            std::os::unix::fs::symlink(&other, folder.join("icon.svg")).unwrap();
            save(content("icon.svg"), folder.to_str()).unwrap();
            assert_eq!(std::fs::read(&other).unwrap(), b"keep");
        }
        save(content("icon.svg"), folder.to_str()).unwrap();
        assert_eq!(std::fs::read(folder.join("icon.svg")).unwrap(), b"hi");
        assert!(std::fs::read_dir(&folder).unwrap().flatten().all(|file| !file.file_name().to_string_lossy().ends_with(".tmp")));
        std::fs::remove_dir_all(folder).unwrap();
        let text = json!([{ "type": "text", "text": "{}" }]);
        assert_eq!(save(text.clone(), None).unwrap(), text);
    }
}
