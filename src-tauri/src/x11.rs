//! The X server (Linux only): whether the mouse button is down, for
//! dragging tabs, the app in front, for game mode, the shape of split tabs,
//! and which window has the keyboard (see `cef::keep_keyboard_on_pages`).
//! Ligma runs under X11, through XWayland on Wayland, as CEF embeds webviews
//! as X windows (see `engine` in main.rs). There this sees the apps that run
//! through XWayland too, which is most games
//!
//! A connection of Ligma's own, through x11rb, apart from the windowing
//! library's, so these work off the main thread. x11rb returns X errors,
//! like a window that's gone, rather than ending the process as Xlib does

use std::sync::{Mutex, OnceLock};

use x11rb::connection::Connection as _;
use x11rb::protocol::shape::SK;
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

pub type Window = u32;

struct Connection {
    connection: RustConnection,
    root: Window,
    /// For shaping windows, if the server has the extension
    xfixes: bool,
}

static CONNECTION: OnceLock<Option<Mutex<Connection>>> = OnceLock::new();

/// Runs `f` with the connection, if there's an X server to connect to
fn with<T>(f: impl FnOnce(&Connection) -> Option<T>) -> Option<T> {
    let connection = CONNECTION.get_or_init(|| {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        // XFixes needs its version asked before it's used
        let xfixes = connection.xfixes_query_version(5, 0).ok().and_then(|cookie| cookie.reply().ok()).is_some();
        Some(Mutex::new(Connection { connection, root, xfixes }))
    });
    let connection = connection.as_ref()?.lock().unwrap();
    f(&connection)
}

/// True while the main mouse button is held down, anywhere
pub fn left_button_down() -> bool {
    with(|x| {
        let pointer = x.connection.query_pointer(x.root).ok()?.reply().ok()?;
        Some(pointer.mask.contains(xproto::KeyButMask::BUTTON1))
    })
    .unwrap_or(false)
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

/// Shows only part of X window `window`, and takes clicks only there: the
/// union of the first rects less the second, each `[x, y, width, height]`
/// in pixels from its top left. None shows all of it again
pub fn shape(window: Window, shape: Option<(Vec<[i32; 4]>, Vec<[i32; 4]>)>) {
    let rectangles = |rects: &[[i32; 4]]| -> Vec<xproto::Rectangle> {
        rects
            .iter()
            .filter(|r| r[2] > 0 && r[3] > 0)
            .map(|&[x, y, width, height]| xproto::Rectangle {
                x: x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                y: y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                width: width.min(u16::MAX as i32) as u16,
                height: height.min(u16::MAX as i32) as u16,
            })
            .collect()
    };
    with(|x| {
        if !x.xfixes {
            return None;
        }
        let c = &x.connection;
        let region = match &shape {
            Some((add, cut)) => {
                let (region, cut_region) = (c.generate_id().ok()?, c.generate_id().ok()?);
                c.xfixes_create_region(region, &rectangles(add)).ok()?;
                c.xfixes_create_region(cut_region, &rectangles(cut)).ok()?;
                c.xfixes_subtract_region(region, cut_region, region).ok()?;
                c.xfixes_destroy_region(cut_region).ok()?;
                region
            }
            None => x11rb::NONE,
        };
        for kind in [SK::BOUNDING, SK::INPUT] {
            c.xfixes_set_window_shape_region(window, kind, 0, 0, region).ok()?;
        }
        if region != x11rb::NONE {
            c.xfixes_destroy_region(region).ok()?;
        }
        c.flush().ok()
    });
}

/// The window with the keyboard focus, unless it's none or the root
pub fn focused() -> Option<Window> {
    with(|x| {
        let focus = x.connection.get_input_focus().ok()?.reply().ok()?.focus;
        (focus > 1 && focus != x.root).then_some(focus)
    })
}

/// Gives X window `window` the keyboard focus
pub fn focus(window: Window) {
    with(|x| {
        x.connection.set_input_focus(xproto::InputFocus::PARENT, window, x11rb::CURRENT_TIME).ok()?;
        x.connection.flush().ok()
    });
}

/// `window` and the windows it's in, innermost first, up to the root. None
/// if it's gone
pub fn ancestors(window: Window) -> Option<Vec<Window>> {
    with(|x| {
        let mut chain = vec![window];
        let mut current = window;
        loop {
            let parent = x.connection.query_tree(current).ok()?.reply().ok()?.parent;
            if parent == x.root || parent == x11rb::NONE {
                return Some(chain);
            }
            chain.push(parent);
            current = parent;
        }
    })
}

/// Has the window manager leave `window` alone from when it's next shown
pub fn set_override_redirect(window: Window) {
    with(|x| {
        let attributes = xproto::ChangeWindowAttributesAux::new().override_redirect(1);
        x.connection.change_window_attributes(window, &attributes).ok()?;
        x.connection.flush().ok()
    });
}
