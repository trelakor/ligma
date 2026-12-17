//! The Electron process the runtime runs its windows and webviews in, and the two channels to
//! it (see host/main.js): messages both ways on one, Electron's questions on the other

use std::{
  collections::HashMap,
  io::{Read, Write},
  os::{
    fd::AsRawFd,
    unix::{net::UnixStream, process::CommandExt},
  },
  path::{Path, PathBuf},
  process::{Child, Command, Stdio},
  sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
    mpsc,
  },
  time::Duration,
};

use serde_json::{Value, json};

const MAIN_JS: &str = include_str!("../host/main.js");
const PRELOAD_JS: &str = include_str!("../host/preload.js");
const PACKAGE_JSON: &str = include_str!("../host/package.json");
const KEYS_JS: &str = include_str!("../host/keys.js");

/// How long the app waits for Electron to answer, so a stuck Electron can't hang it
const REPLY_TIMEOUT: Duration = Duration::from_secs(10);

type Replies = Mutex<HashMap<u64, mpsc::Sender<std::result::Result<(Value, Vec<u8>), String>>>>;

/// The Electron process and the app's end of the channels to it
pub(crate) struct Host {
  writer: Mutex<UnixStream>,
  replies: Replies,
  next_rid: AtomicU64,
  child: Mutex<Option<Child>>,
}

impl std::fmt::Debug for Host {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("Host").finish_non_exhaustive()
  }
}

/// What starting Electron gives back: the host, its messages and its questions
pub(crate) struct Started {
  pub host: Arc<Host>,
  pub messages: UnixStream,
  pub questions: UnixStream,
}

/// Writes the host's script where Electron can load it, once per version of it
fn host_directory() -> std::io::Result<PathBuf> {
  use std::hash::{Hash, Hasher};
  use std::os::unix::fs::{DirBuilderExt, MetadataExt};
  let mut hasher = std::collections::hash_map::DefaultHasher::new();
  (MAIN_JS, PRELOAD_JS, PACKAGE_JSON, KEYS_JS).hash(&mut hasher);
  let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
  let directory = base.join(format!("tauri-runtime-electron-{:016x}", hasher.finish()));
  // Without a runtime directory it's in one all users share, where another may have put their own
  // scripts under the name
  // SAFETY: geteuid only reads this process's user
  let ours = |path: &Path| {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o022 == 0)
  };
  if !ours(&directory) || !directory.join("package.json").exists() {
    let partial = base.join(format!("tauri-runtime-electron-{}", std::process::id()));
    // One left by an earlier process of this ID
    let _ = std::fs::remove_dir_all(&partial);
    std::fs::DirBuilder::new().mode(0o700).create(&partial)?;
    std::fs::write(partial.join("main.js"), MAIN_JS)?;
    std::fs::write(partial.join("preload.js"), PRELOAD_JS)?;
    std::fs::write(partial.join("package.json"), PACKAGE_JSON)?;
    std::fs::write(partial.join("keys.js"), KEYS_JS)?;
    if std::fs::rename(&partial, &directory).is_err() {
      // Another instance put it there first, or it isn't ours to use
      if !ours(&directory) {
        return Ok(partial);
      }
      let _ = std::fs::remove_dir_all(&partial);
    }
  }
  Ok(directory)
}

impl Host {
  /// Starts Electron at `executable` with `config` (read by host/main.js) and Chromium `args`,
  /// through `wrapper` if there's one
  pub fn start(wrapper: Option<&Path>, executable: &Path, config: Value, args: &[String]) -> std::io::Result<Started> {
    let (messages, theirs) = UnixStream::pair()?;
    let (questions, their_questions) = UnixStream::pair()?;
    let directory = host_directory()?;
    let mut command = match wrapper {
      Some(wrapper) => {
        let mut command = Command::new(wrapper);
        command.arg(executable);
        command
      }
      None => Command::new(executable),
    };
    command
      .arg(&directory)
      .args(args)
      .env("TAURI_ELECTRON_CONFIG", config.to_string())
      .env_remove("ELECTRON_RUN_AS_NODE")
      .stdin(Stdio::null());
    let fds = (theirs.as_raw_fd(), their_questions.as_raw_fd());
    // SAFETY: only async-signal-safe calls between fork and exec
    unsafe {
      command.pre_exec(move || {
        // Out of the way first, as either may already be 3 or 4
        let high = [libc::fcntl(fds.0, libc::F_DUPFD, 10), libc::fcntl(fds.1, libc::F_DUPFD, 10)];
        for (from, to) in [(high[0], 3), (high[1], 4)] {
          if from < 0 || libc::dup2(from, to) < 0 {
            return Err(std::io::Error::last_os_error());
          }
        }
        Ok(())
      });
    }
    let child = command.spawn()?;
    drop(theirs);
    drop(their_questions);
    let host = Arc::new(Host {
      writer: Mutex::new(messages.try_clone()?),
      replies: Mutex::new(HashMap::new()),
      next_rid: AtomicU64::new(1),
      child: Mutex::new(Some(child)),
    });
    Ok(Started { host, messages, questions })
  }

  /// Sends `message` with `body` to Electron
  pub fn send(&self, message: &Value, body: &[u8]) {
    let json = serde_json::to_vec(message).expect("messages serialize");
    let mut frame = Vec::with_capacity(8 + json.len() + body.len());
    frame.extend_from_slice(&(json.len() as u32).to_le_bytes());
    frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
    frame.extend_from_slice(&json);
    frame.extend_from_slice(body);
    let mut writer = self.writer.lock().unwrap();
    if let Err(error) = writer.write_all(&frame) {
      log::debug!("tauri-runtime-electron: Electron is gone ({error})");
    }
  }

  /// Asks Electron for `method` and waits for its answer and body
  pub fn request(&self, method: &str, mut message: Value) -> crate::Result<(Value, Vec<u8>)> {
    let rid = self.next_rid.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    self.replies.lock().unwrap().insert(rid, tx);
    message["op"] = json!("request");
    message["method"] = json!(method);
    message["rid"] = json!(rid);
    self.send(&message, &[]);
    let reply = rx.recv_timeout(REPLY_TIMEOUT);
    self.replies.lock().unwrap().remove(&rid);
    match reply {
      Ok(Ok(reply)) => Ok(reply),
      Ok(Err(error)) => {
        log::warn!("tauri-runtime-electron: {method} failed: {error}");
        Err(tauri_runtime::Error::FailedToReceiveMessage)
      }
      Err(_) => Err(tauri_runtime::Error::FailedToReceiveMessage),
    }
  }

  /// Hands a reply from Electron to the request waiting on it
  pub fn reply(&self, message: &Value, body: Vec<u8>) {
    let Some(rid) = message["rid"].as_u64() else { return };
    let Some(tx) = self.replies.lock().unwrap().remove(&rid) else { return };
    let reply = match message.get("error").and_then(Value::as_str) {
      Some(error) => Err(error.to_owned()),
      None => Ok((message["value"].clone(), body)),
    };
    let _ = tx.send(reply);
  }

  /// Stops Electron
  pub fn quit(&self, code: i32) {
    self.send(&json!({ "op": "quit", "code": code }), &[]);
    if let Some(mut child) = self.child.lock().unwrap().take() {
      for _ in 0..50 {
        if matches!(child.try_wait(), Ok(Some(_))) {
          return;
        }
        std::thread::sleep(Duration::from_millis(20));
      }
      let _ = child.kill();
      let _ = child.wait();
    }
  }
}

/// Reads one message and its body
pub(crate) fn read_message(stream: &mut UnixStream) -> std::io::Result<(Value, Vec<u8>)> {
  let mut header = [0u8; 8];
  stream.read_exact(&mut header)?;
  let json_length = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
  let body_length = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
  let mut json = vec![0; json_length];
  stream.read_exact(&mut json)?;
  let mut body = vec![0; body_length];
  stream.read_exact(&mut body)?;
  let message = serde_json::from_slice(&json).map_err(std::io::Error::other)?;
  Ok((message, body))
}

/// Reads one of Electron's questions
pub(crate) fn read_question(stream: &mut UnixStream) -> std::io::Result<Value> {
  let mut header = [0u8; 4];
  stream.read_exact(&mut header)?;
  let mut json = vec![0; u32::from_le_bytes(header) as usize];
  stream.read_exact(&mut json)?;
  serde_json::from_slice(&json).map_err(std::io::Error::other)
}

/// Answers Electron's question
pub(crate) fn answer(stream: &mut UnixStream, answer: &Value) -> std::io::Result<()> {
  let json = serde_json::to_vec(answer).expect("answers serialize");
  let mut frame = Vec::with_capacity(4 + json.len());
  frame.extend_from_slice(&(json.len() as u32).to_le_bytes());
  frame.extend_from_slice(&json);
  stream.write_all(&frame)
}
