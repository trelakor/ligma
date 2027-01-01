//! Connection to the Discord client's IPC socket (a named pipe on
//! Windows). `discord-rich-presence` only writes to it, but invites need
//! Discord's events too (`ACTIVITY_JOIN`, `ACTIVITY_JOIN_REQUEST`), read
//! here without blocking so one thread can both send and receive
//!
//! Each frame is an opcode and a length, both little-endian u32, then that
//! many bytes of JSON

use std::io::{self, Read, Write};

use serde_json::{json, Value};

const HANDSHAKE: u32 = 0;
pub const FRAME: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;

/// Discord's own frames are 64 KB at most
const MOST: usize = 1 << 20;

#[cfg(windows)]
type Socket = std::fs::File;
#[cfg(unix)]
type Socket = std::os::unix::net::UnixStream;

pub struct Ipc {
    socket: Socket,
}

#[cfg(windows)]
fn open(i: u32) -> io::Result<Socket> {
    // Never the user's own in tests
    let name = if cfg!(test) { format!("ligma-tests-{}-{i}", std::process::id()) } else { format!("discord-ipc-{i}") };
    std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\?\pipe\{name}"))
}

/// Where Discord puts its socket: the runtime folder, or on Linux the
/// Flatpak's or Snap's folder within it, or Vesktop's
#[cfg(unix)]
fn open(i: u32) -> io::Result<Socket> {
    let dir = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
        .iter()
        .find_map(std::env::var_os)
        .unwrap_or_else(|| "/tmp".into());
    let dir = std::path::Path::new(&dir);
    let name = format!("discord-ipc-{i}");
    let sandboxes: &[&str] = if cfg!(target_os = "linux") {
        &["app/com.discordapp.Discord", "snap.discord", ".flatpak/dev.vencord.Vesktop/xdg-run", "app/dev.vencord.Vesktop"]
    } else {
        &[]
    };
    let mut result = Socket::connect(dir.join(&name));
    for sandbox in sandboxes {
        if result.is_ok() {
            break;
        }
        result = Socket::connect(dir.join(sandbox).join(&name));
    }
    result
}

fn nonce() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed).to_string()
}

impl Ipc {
    /// Connects as application `client_id` and waits for Discord's READY
    pub fn connect(client_id: &str) -> io::Result<Self> {
        let socket = (0..10)
            .find_map(|i| open(i).ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Discord isn't running"))?;
        let mut ipc = Ipc { socket };
        ipc.send(HANDSHAKE, &json!({ "v": 1, "client_id": client_id }))?;
        match ipc.read_frame()? {
            (FRAME, ready) if ready["evt"] == "READY" => Ok(ipc),
            _ => Err(io::Error::new(io::ErrorKind::ConnectionRefused, "handshake rejected")),
        }
    }

    fn send(&mut self, op: u32, payload: &Value) -> io::Result<()> {
        let body = payload.to_string();
        let mut frame = Vec::with_capacity(8 + body.len());
        frame.extend_from_slice(&op.to_le_bytes());
        frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
        frame.extend_from_slice(body.as_bytes());
        self.socket.write_all(&frame)
    }

    /// Sends RPC command `cmd`. Its response arrives later from `poll`
    pub fn command(&mut self, cmd: &str, args: Value) -> io::Result<()> {
        self.send(FRAME, &json!({ "cmd": cmd, "args": args, "nonce": nonce() }))
    }

    /// Asks Discord to send event `evt`
    pub fn subscribe(&mut self, evt: &str) -> io::Result<()> {
        self.send(FRAME, &json!({ "cmd": "SUBSCRIBE", "evt": evt, "nonce": nonce() }))
    }

    /// Next message from Discord, if one has arrived. Answers pings itself
    pub fn poll(&mut self) -> io::Result<Option<Value>> {
        while let Some(header) = self.try_header()? {
            match self.read_body(header)? {
                (FRAME, message) => return Ok(Some(message)),
                (PING, data) => self.send(PONG, &data)?,
                (CLOSE, _) => return Err(io::ErrorKind::ConnectionAborted.into()),
                _ => {}
            }
        }
        Ok(None)
    }

    fn read_frame(&mut self) -> io::Result<(u32, Value)> {
        let mut header = [0; 8];
        self.socket.read_exact(&mut header)?;
        self.read_body(header)
    }

    fn read_body(&mut self, header: [u8; 8]) -> io::Result<(u32, Value)> {
        let op = u32::from_le_bytes(header[..4].try_into().unwrap());
        let len = u32::from_le_bytes(header[4..].try_into().unwrap());
        if len as usize > MOST {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut body = vec![0; len as usize];
        self.socket.read_exact(&mut body)?;
        Ok((op, serde_json::from_slice(&body).unwrap_or(Value::Null)))
    }

    /// The next frame's header, if one has arrived. Discord writes a frame
    /// in one go, so its body follows right away
    #[cfg(windows)]
    fn try_header(&mut self) -> io::Result<Option<[u8; 8]>> {
        use std::os::windows::io::AsRawHandle;

        #[link(name = "kernel32")]
        extern "system" {
            fn PeekNamedPipe(
                pipe: *mut std::ffi::c_void,
                buffer: *mut std::ffi::c_void,
                size: u32,
                read: *mut u32,
                available: *mut u32,
                left: *mut u32,
            ) -> i32;
        }
        let mut available = 0;
        let ok = unsafe {
            PeekNamedPipe(
                self.socket.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if available < 8 {
            return Ok(None);
        }
        let mut header = [0; 8];
        self.socket.read_exact(&mut header)?;
        Ok(Some(header))
    }

    #[cfg(unix)]
    fn try_header(&mut self) -> io::Result<Option<[u8; 8]>> {
        let mut header = [0; 8];
        self.socket.set_nonblocking(true)?;
        let read = self.socket.read(&mut header);
        self.socket.set_nonblocking(false)?;
        let read = match read {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(read) => read,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) => return Err(e),
        };
        self.socket.read_exact(&mut header[read..])?;
        Ok(Some(header))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// As from something else that took Discord's pipe
    #[test]
    fn no_room_made_for_what_is_not_a_frame() {
        let path = std::env::temp_dir().join(format!("ligma-discord-test-{}", std::process::id()));
        std::fs::write(&path, [FRAME.to_le_bytes(), (64u32 << 20).to_le_bytes(), *b"{}  "].concat()).unwrap();
        let read = Ipc { socket: std::fs::File::open(&path).unwrap() }.read_frame();
        let _ = std::fs::remove_file(&path);
        assert_eq!(read.unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}
