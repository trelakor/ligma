//! The X server, through Xlib loaded at runtime (Linux only): whether the
//! mouse button is down, for dragging tabs, the app in front, for game
//! mode, and the shape of split tabs. Ligma runs under X11, through
//! XWayland on Wayland, as CEF embeds webviews as X windows (see `engine` in
//! main.rs). There this sees the apps that run through XWayland too, which
//! is most games
//!
//! A connection of Ligma's own, apart from the windowing library's, so
//! these work off the main thread

use std::ffi::{c_int, c_uint, c_ulong};
use std::sync::{Mutex, OnceLock};

// x11-dl names the XFixes bindings `Xlib` too
use x11_dl::xfixes::Xlib as XFixes;
use x11_dl::xlib::{self, Xlib};

struct Connection {
    xlib: Xlib,
    display: *mut xlib::Display,
    /// For shaping windows, if the server has the extension
    xfixes: Option<XFixes>,
}

// Only ever used under `CONNECTION`'s lock
unsafe impl Send for Connection {}

static CONNECTION: OnceLock<Option<Mutex<Connection>>> = OnceLock::new();

/// Runs `f` with the connection, if there's an X server to connect to
fn with<T>(f: impl FnOnce(&Connection) -> Option<T>) -> Option<T> {
    let connection = CONNECTION.get_or_init(|| {
        let xlib = Xlib::open().ok()?;
        let display = unsafe { (xlib.XOpenDisplay)(std::ptr::null()) };
        if display.is_null() {
            return None;
        }
        // XFixes needs its version asked before it's used
        let xfixes = XFixes::open().ok().filter(|xfixes| unsafe {
            let (mut major, minor) = (5, 0);
            (xfixes.XFixesQueryVersion)(display, &mut major, &minor) != 0
        });
        Some(Mutex::new(Connection { xlib, display, xfixes }))
    });
    let connection = connection.as_ref()?.lock().unwrap();
    f(&connection)
}

/// Shows only part of X window `window`, and takes clicks only there: the
/// union of the first rects less the second, each `[x, y, width, height]`
/// in pixels from its top left. None shows all of it again
pub fn shape(window: c_ulong, shape: Option<(Vec<[i32; 4]>, Vec<[i32; 4]>)>) {
    const SHAPE_BOUNDING: c_int = 0;
    const SHAPE_INPUT: c_int = 2;
    let rectangles = |rects: &[[i32; 4]]| -> Vec<xlib::XRectangle> {
        rects
            .iter()
            .filter(|r| r[2] > 0 && r[3] > 0)
            .map(|&[x, y, width, height]| xlib::XRectangle {
                x: x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                y: y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                width: width.min(u16::MAX as i32) as u16,
                height: height.min(u16::MAX as i32) as u16,
            })
            .collect()
    };
    with(|connection| unsafe {
        let (xlib, display) = (&connection.xlib, connection.display);
        let xfixes = connection.xfixes.as_ref()?;
        let region = shape.map(|(add, cut)| {
            let (mut add, mut cut) = (rectangles(&add), rectangles(&cut));
            let region = (xfixes.XFixesCreateRegion)(display, add.as_mut_ptr(), add.len() as c_int);
            let cut_region = (xfixes.XFixesCreateRegion)(display, cut.as_mut_ptr(), cut.len() as c_int);
            (xfixes.XFixesSubtractRegion)(display, region, region, cut_region);
            (xfixes.XFixesDestroyRegion)(display, cut_region);
            region
        });
        for kind in [SHAPE_BOUNDING, SHAPE_INPUT] {
            (xfixes.XFixesSetWindowShapeRegion)(display, window, kind, 0, 0, region.unwrap_or(0));
        }
        if let Some(region) = region {
            (xfixes.XFixesDestroyRegion)(display, region);
        }
        (xlib.XFlush)(display);
        Some(())
    });
}

/// True while the main mouse button is held down, anywhere
pub fn left_button_down() -> bool {
    with(|&Connection { ref xlib, display, .. }| unsafe {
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
    with(|&Connection { ref xlib, display, .. }| unsafe {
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
