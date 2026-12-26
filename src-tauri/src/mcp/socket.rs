//! The socket `ligma mcp` reaches the running Ligma through: a Unix socket
//! in a folder only the user can open, or a named pipe on Windows. Not a
//! TCP port, which web pages and other users could try
//!
//! Each line is a JSON message. The launcher sends `{ id, tool, args,
//! client }` and gets `{ id, content }` or `{ id, error }` back, in the
//! order they're done. `{ cancel }` with a call's id takes it back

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
    let stream = Stream::connect(name()?);
    #[cfg(target_os = "linux")]
    let stream = stream.or_else(|error| {
        // Ligma may have been started with another `XDG_RUNTIME_DIR`
        let noted = noted().and_then(|note| std::fs::read_to_string(note).ok()).map(PathBuf::from).filter(|path| path.is_absolute());
        Stream::connect(noted.ok_or(error)?.to_fs_name::<interprocess::local_socket::GenericFilePath>()?)
    });
    #[cfg(windows)]
    if let Ok(stream) = &stream {
        check_owner(stream)?;
    }
    stream
}

/// Where Ligma writes the path of its socket, which every process of the
/// user's finds the same way
#[cfg(target_os = "linux")]
fn noted() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|home| home.is_absolute())?;
    Some(home.join(".cache/ligma-mcp").join(format!("{NAME}.path")))
}

/// Writes it, in a folder only the user can open
#[cfg(target_os = "linux")]
fn note(socket: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let Some(note) = noted() else { return Ok(()) };
    let folder = note.parent().expect("the note is in a folder");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
    super::write(&note, &socket.display().to_string())
}

/// Any user can make a pipe with Ligma's name before Ligma does, and would
/// get what AI tools send. So its owner has to be the user, or the
/// administrators, who own what a Ligma run as administrator makes
#[cfg(windows)]
fn check_owner(stream: &Stream) -> std::io::Result<()> {
    use std::os::windows::io::{AsHandle, AsRawHandle};
    use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
    use windows::Win32::Security::{
        EqualSid, GetTokenInformation, IsWellKnownSid, TokenUser, WinBuiltinAdministratorsSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, TOKEN_QUERY,
        TOKEN_USER,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let Stream::NamedPipe(pipe) = stream;
    let pipe = HANDLE(pipe.inner().as_handle().as_raw_handle());
    unsafe {
        let mut owner = PSID::default();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        GetSecurityInfo(pipe, SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION, Some(&mut owner), None, None, None, Some(&mut descriptor)).ok()?;
        let ours = (|| {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
            // Of `u64`s, as it starts with a pointer
            let mut user = [0u64; 32];
            let mut size = 0;
            let read = GetTokenInformation(token, TokenUser, Some(user.as_mut_ptr().cast()), size_of_val(&user) as u32, &mut size);
            let _ = CloseHandle(token);
            read?;
            let user = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;
            Ok::<_, windows::core::Error>(EqualSid(owner, user).is_ok() || IsWellKnownSid(owner, WinBuiltinAdministratorsSid).as_bool())
        })();
        LocalFree(Some(HLOCAL(descriptor.0)));
        if ours? {
            return Ok(());
        }
    }
    Err(std::io::Error::other("another user's program has taken Ligma's place"))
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
    #[cfg(target_os = "linux")]
    if let Err(error) = note(&path()?) {
        log::warn!("Ligma MCP: couldn't note where its socket is: {error}");
    }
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
        if let Some(number) = call["cancel"].as_u64() {
            super::tasks::cancelled(app, connection, number);
            continue;
        }
        let name = super::tasks::client_title(call["client"].as_str());
        if CLIENTS.lock().unwrap().insert(connection, name.clone()).as_ref() != Some(&name) {
            super::tell_settings(app);
        }
        let (app, stream, sending) = (app.clone(), stream.clone(), sending.clone());
        let number = call["id"].as_u64().unwrap_or_default();
        let caller = super::tasks::Caller { client: call["client"].as_str().map(str::to_owned), connection, number };
        // Before the next line, which may cancel it
        super::tasks::began(&caller);
        std::thread::spawn(move || {
            let tool = call["tool"].as_str().unwrap_or_default();
            let outcome = if super::enabled() {
                super::guides::offer(&app);
                super::tools::call(&app, &caller, tool, &call["args"])
            } else {
                Err("Ligma MCP is off. The user can turn it on in Ligma's Settings > AI Tools.".into())
            };
            super::tasks::ended((connection, number));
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
