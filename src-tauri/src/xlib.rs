//! The X server, through Xlib loaded at runtime as wry loads it (Linux
//! only): whether the mouse button is down, for dragging tabs, and the app
//! in front, for game mode. Ligma runs through XWayland on Wayland (see
//! `pick_display_backend` in main.rs), where this sees the apps that do too,
//! which is most games
//!
//! A connection of Ligma's own, apart from GTK's, so these work off the
//! main thread

use std::ffi::{c_int, c_uint, c_ulong};
use std::sync::{Mutex, OnceLock};

use x11_dl::xlib::{self, Xlib};

struct Connection {
    xlib: Xlib,
    display: *mut xlib::Display,
}

// Only ever used under `CONNECTION`'s lock
unsafe impl Send for Connection {}

static CONNECTION: OnceLock<Option<Mutex<Connection>>> = OnceLock::new();

/// Runs `f` with the connection, if there's an X server to connect to
fn with<T>(f: impl FnOnce(&Xlib, *mut xlib::Display) -> Option<T>) -> Option<T> {
    let connection = CONNECTION.get_or_init(|| {
        let xlib = Xlib::open().ok()?;
        let display = unsafe { (xlib.XOpenDisplay)(std::ptr::null()) };
        (!display.is_null()).then(|| Mutex::new(Connection { xlib, display }))
    });
    let connection = connection.as_ref()?.lock().unwrap();
    f(&connection.xlib, connection.display)
}

/// True while the main mouse button is held down, anywhere
pub fn left_button_down() -> bool {
    with(|xlib, display| unsafe {
        let root = (xlib.XDefaultRootWindow)(display);
        let (mut root_return, mut child) = (0, 0);
        let (mut root_x, mut root_y, mut x, mut y): (c_int, c_int, c_int, c_int) = (0, 0, 0, 0);
        let mut mask: c_uint = 0;
        let found = (xlib.XQueryPointer)(
            display,
            root,
            &mut root_return,
            &mut child,
            &mut root_x,
            &mut root_y,
            &mut x,
            &mut y,
            &mut mask,
        );
        (found != 0).then_some(mask & xlib::Button1Mask != 0)
    })
    .unwrap_or(false)
}

/// The process ID of the window in front (`_NET_ACTIVE_WINDOW`'s
/// `_NET_WM_PID`), if the window manager says
pub fn front_pid() -> Option<u32> {
    with(|xlib, display| unsafe {
        let root = (xlib.XDefaultRootWindow)(display);
        let window = cardinal(xlib, display, root, c"_NET_ACTIVE_WINDOW")?;
        if window == 0 {
            return None;
        }
        let pid = cardinal(xlib, display, window, c"_NET_WM_PID")?;
        u32::try_from(pid).ok().filter(|&pid| pid != 0)
    })
}

/// The first 32-bit value of property `name` on `window`
unsafe fn cardinal(xlib: &Xlib, display: *mut xlib::Display, window: c_ulong, name: &std::ffi::CStr) -> Option<c_ulong> {
    let atom = (xlib.XInternAtom)(display, name.as_ptr(), xlib::True);
    if atom == 0 {
        return None;
    }
    let (mut kind, mut format, mut items, mut after) = (0, 0, 0, 0);
    let mut data: *mut u8 = std::ptr::null_mut();
    let status = (xlib.XGetWindowProperty)(
        display,
        window,
        atom,
        0,
        1,
        xlib::False,
        xlib::AnyPropertyType as c_ulong,
        &mut kind,
        &mut format,
        &mut items,
        &mut after,
        &mut data,
    );
    if data.is_null() {
        return None;
    }
    // Format 32 properties come as longs
    let value = (status == xlib::Success as c_int && format == 32 && items > 0).then(|| *(data as *const c_ulong));
    (xlib.XFree)(data.cast());
    value
}
