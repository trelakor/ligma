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

fn write(message: &Value) {
    // The AI tool is gone if this fails, and its input ends too
    let _ = send_line(&mut std::io::stdout().lock(), message);
}

pub fn run() {
    let launcher = Arc::new(Launcher::default());
    let mut session = Session::default();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { return };
        if line.trim().is_empty() {
            continue;
        }
        match session.handle(&line) {
            Action::Reply(reply) => write(&reply),
            Action::Cancel(id) => launcher.state.lock().unwrap().pending.retain(|_, call| call.id != id),
            Action::Nothing => {}
            Action::Call { id, tool, args, client, modern } => {
                let number = {
                    let mut state = launcher.state.lock().unwrap();
                    state.next_call += 1;
                    let number = state.next_call;
                    state.pending.insert(number, Pending { id, modern, connection: 0 });
                    number
                };
                let message = json!({ "id": number, "tool": tool, "args": args, "client": client });
                let launcher = launcher.clone();
                // Opening Ligma takes a while, and other messages may come
                std::thread::spawn(move || {
                    if let Err(error) = launcher.send(number, &message) {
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
            write(&answer(&call.id, outcome, call.modern));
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
        let lost: Vec<u64> = {
            let state = self.state.lock().unwrap();
            state.pending.iter().filter(|(_, call)| call.connection == connection).map(|(&number, _)| number).collect()
        };
        for number in lost {
            self.finish(number, Err(CLOSED.into()));
        }
        let mut link = self.link.lock().unwrap();
        if link.as_ref().is_some_and(|(number, _)| *number == connection) {
            *link = None;
        }
    }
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

fn executable() -> std::io::Result<std::path::PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(exe) = crate::desktop_entry::executable() {
        return Ok(exe);
    }
    std::env::current_exe()
}
