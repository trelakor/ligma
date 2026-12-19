//! The X server (Linux only): the app in front, for game mode. Games mostly
//! run through XWayland on Wayland, which then says which window is in
//! front of them, as an X server does
//!
//! A connection of Ligma's own, through x11rb, so this works off the main
//! thread. x11rb returns X errors, like a window that's gone, rather than
//! ending the process as Xlib does

use std::sync::{Mutex, OnceLock};

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

type Window = u32;

struct Connection {
    connection: RustConnection,
    root: Window,
}

static CONNECTION: OnceLock<Option<Mutex<Connection>>> = OnceLock::new();

/// Runs `f` with the connection, if there's an X server to connect to
fn with<T>(f: impl FnOnce(&Connection) -> Option<T>) -> Option<T> {
    let connection = CONNECTION.get_or_init(|| {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        Some(Mutex::new(Connection { connection, root }))
    });
    let connection = connection.as_ref()?.lock().unwrap();
    f(&connection)
}

/// The first 32-bit value of property `name` on `window`
fn cardinal(x: &Connection, window: Window, name: &str) -> Option<u32> {
    let atom = x.connection.intern_atom(true, name.as_bytes()).ok()?.reply().ok()?.atom;
    if atom == 0 {
        return None;
    }
    let property = x.connection.get_property(false, window, atom, xproto::AtomEnum::ANY, 0, 1).ok()?.reply().ok()?;
    let value = property.value32()?.next();
    value
}

/// The process ID of the window in front (`_NET_ACTIVE_WINDOW`'s
/// `_NET_WM_PID`), if the window manager says
pub fn front_pid() -> Option<u32> {
    with(|x| {
        let window = cardinal(x, x.root, "_NET_ACTIVE_WINDOW").filter(|&window| window != 0)?;
        cardinal(x, window, "_NET_WM_PID").filter(|&pid| pid != 0)
    })
}
