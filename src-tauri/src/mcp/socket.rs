//! The socket `ligma mcp` reaches the running Ligma through: a Unix socket
//! in a folder only the user can open, or a named pipe on Windows. Not a
//! TCP port, which web pages and other users could try
//!
//! Each line is a JSON message. The launcher sends `{ id, tool, args,
//! client }` and gets `{ id, content }` or `{ id, error }` back, in the
//! order they're done

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
#[cfg(not(windows))]
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use interprocess::local_socket::{prelude::*, ListenerOptions, Name, Stream};
use serde_json::{json, Value};
use tauri::AppHandle;

/// Debug builds have their own, so they don't answer for an installed Ligma
const NAME: &str = if cfg!(debug_assertions) { "ligma-mcp-debug" } else { "ligma-mcp" };

#[cfg(windows)]
fn name() -> std::io::Result<Name<'static>> {
    // Pipes share one namespace on the computer, so each user's has their
    // name in it
    let user = std::env::var("USERNAME").unwrap_or_default();
    format!("{NAME}-{user}").to_ns_name::<interprocess::local_socket::GenericNamespaced>()
}

#[cfg(not(windows))]
fn name() -> std::io::Result<Name<'static>> {
    path()?.to_fs_name::<interprocess::local_socket::GenericFilePath>()
}

/// The user's folder for sockets. Many AI tools start their servers with
/// little more than HOME and PATH, so without its variable it's where
/// systemd makes it
#[cfg(not(windows))]
pub fn runtime_dir() -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|dir| dir.is_absolute()).or_else(|| {
        let user = std::fs::metadata("/proc/self").ok()?.uid();
        Some(PathBuf::from(format!("/run/user/{user}"))).filter(|dir| std::fs::metadata(dir).is_ok_and(|dir| dir.uid() == user))
    })
}

#[cfg(not(windows))]
fn path() -> std::io::Result<PathBuf> {
    let dir = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|dir| dir.is_absolute());
    let folder = if cfg!(target_os = "macos") {
        dir("HOME").map(|home| home.join("Library/Application Support/dev.ligma.client/mcp"))
    } else {
        runtime_dir().or_else(|| Some(dir("HOME")?.join(".cache"))).map(|dir| dir.join("ligma-mcp"))
    };
    let folder = folder.ok_or_else(|| std::io::Error::other("there's no home folder"))?;
    Ok(folder.join(format!("{NAME}.sock")))
}

pub fn connect() -> std::io::Result<Stream> {
    Stream::connect(name()?)
}

/// Answers launchers until Ligma quits
pub fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(error) = listen(&app) {
            log::error!("Ligma MCP: couldn't listen: {error}");
        }
    });
}

fn listen(app: &AppHandle) -> std::io::Result<()> {
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let path = path()?;
        let folder = path.parent().expect("the socket is in a folder");
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
        // Left by a Ligma that didn't quit cleanly, unless one answers
        if connect().is_ok() {
            return Err(std::io::Error::other("another Ligma has the socket"));
        }
        let _ = std::fs::remove_file(&path);
    }
    let listener = ListenerOptions::new().name(name()?).create_sync()?;
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let app = app.clone();
                std::thread::spawn(move || serve(&app, stream));
            }
            Err(error) => {
                log::warn!("Ligma MCP: couldn't take a connection: {error}");
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
    Ok(())
}

/// The AI tool on each connection that made a call
static CLIENTS: Mutex<BTreeMap<u64, String>> = Mutex::new(BTreeMap::new());

/// The AI tools connected, each once
pub fn clients() -> Vec<String> {
    let mut names: Vec<String> = CLIENTS.lock().unwrap().values().cloned().collect();
    names.sort();
    names.dedup();
    names
}

/// Answers one launcher, each call on a thread of its own, so a slow file
/// doesn't hold up the others
fn serve(app: &AppHandle, stream: Stream) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let connection = NEXT.fetch_add(1, Ordering::Relaxed);
    let stream = Arc::new(stream);
    // One answer at a time
    let sending = Arc::new(Mutex::new(()));
    for line in BufReader::new(&*stream).lines() {
        let Ok(line) = line else { break };
        let Ok(call) = serde_json::from_str::<Value>(&line) else { continue };
        let name = super::tasks::client_title(call["client"].as_str());
        if CLIENTS.lock().unwrap().insert(connection, name.clone()).as_ref() != Some(&name) {
            super::tell_settings(app);
        }
        let (app, stream, sending) = (app.clone(), stream.clone(), sending.clone());
        std::thread::spawn(move || {
            let tool = call["tool"].as_str().unwrap_or_default();
            let outcome = if super::enabled() {
                let caller = super::tasks::Caller { client: call["client"].as_str().map(str::to_owned), connection };
                super::guides::offer(&app);
                super::tools::call(&app, &caller, tool, &call["args"])
            } else {
                Err("Ligma MCP is off. The user can turn it on in Ligma's Settings > AI Tools.".into())
            };
            let answer = match outcome {
                Ok(content) => json!({ "id": call["id"], "content": content }),
                Err(error) => json!({ "id": call["id"], "error": error }),
            };
            // The launcher is gone if this fails, and its caller with it
            let _sending = sending.lock().unwrap();
            let _ = send_line(&mut &*stream, &answer);
        });
    }
    CLIENTS.lock().unwrap().remove(&connection);
    super::tell_settings(app);
    super::tasks::disconnected(app, connection);
    super::guides::disconnected(connection);
}

/// Sends `message` in one write, as lines from other threads may follow
pub fn send_line(to: &mut impl Write, message: &Value) -> std::io::Result<()> {
    to.write_all(format!("{message}\n").as_bytes())?;
    to.flush()
}
