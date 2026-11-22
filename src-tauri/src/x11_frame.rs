//! What a window frame does for Ligma's frameless windows on Linux, through
//! the X11 protocols a frame uses. Ligma runs under X11 there (XWayland on
//! Wayland), as CEF embeds each page as an X window of its own inside the
//! app's window (see `engine` in main.rs)
//!
//! - Moving and resizing: title bars (the `data-tauri-drag-region`s of
//!   Ligma's pages, see `cef::PAGE_JS`) and window edges are covered by
//!   input-only windows of Ligma's, so a press there is Ligma's to hand to
//!   the window manager with `_NET_WM_MOVERESIZE`, as GTK and Chromium do
//!   for their own title bars. The window manager moves or resizes the
//!   window itself, snapping and tiling as it does any other. A press on a
//!   page itself is the page's, so it can't be handed over from there.
//!   Double-clicking a title bar maximizes, with `_NET_WM_STATE`
//! - The keyboard: X gives it to the app's window (or GTK's focus window in
//!   it, on a click), not to the page's window inside, which would then
//!   never see a key. When it lands in a window of Ligma's outside its
//!   pages, it goes to the page that should have it (`set_page`), as an
//!   embedder passes focus to what it embeds
//!
//! A connection of Ligma's own, with a thread waiting on its events. x11rb
//! returns X errors, like a window that's gone, rather than ending the
//! process as Xlib does

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use x11rb::connection::Connection as _;
use x11rb::protocol::shape::SK;
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::{self, ConnectionExt as _, EventMask};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

pub use crate::x11::Window;

/// How far in from the window's edges a press resizes it, in pixels
const EDGE: i32 = 5;

/// `_NET_WM_MOVERESIZE` directions, as the spec numbers them
const MOVE: u32 = 8;
/// The edges, clockwise from the top left corner: their direction, and the
/// cursor font glyph for it
const EDGES: [(u32, u16); 8] = [(0, 134), (1, 138), (2, 136), (3, 96), (4, 14), (5, 16), (6, 12), (7, 70)];

/// The longest gap between the presses of a double-click, in milliseconds
const DOUBLE_CLICK: u32 = 400;
/// How far a press on a title bar moves before it drags the window, in
/// pixels, as GTK's default drag threshold
const DRAG: i32 = 8;

struct X {
    connection: RustConnection,
    root: Window,
    move_resize: u32,
    wm_state: u32,
    maximized: [u32; 2],
    /// Cursors for `EDGES`
    cursors: [u32; 8],
}

#[derive(Default)]
struct Frame {
    /// The window's edges, from `EDGES`, while it can be resized
    edges: Vec<Window>,
    /// Its title bars, by the page they're in
    title_bars: HashMap<Window, Vec<Window>>,
    /// The page windows in it, and the one that has the keyboard, or gets
    /// it next
    pages: Vec<Window>,
    page: Option<Window>,
    resizable: bool,
}

static X: OnceLock<Option<Arc<X>>> = OnceLock::new();
static FRAMES: Mutex<Option<HashMap<Window, Frame>>> = Mutex::new(None);
/// The last press on a title bar, for double-clicks
static LAST_PRESS: Mutex<Option<(Window, u32)>> = Mutex::new(None);
/// A press on a title bar that drags the window once it moves, as a press
/// alone could be the start of a double-click: the app window, and where
static PRESSED: Mutex<Option<(Window, i16, i16)>> = Mutex::new(None);
/// Ligma's own input windows, which take presses rather than being
/// watched for the keyboard
static OURS: Mutex<Vec<Window>> = Mutex::new(Vec::new());

fn ours(window: Window) -> bool {
    OURS.lock().unwrap().contains(&window)
}

fn x() -> Option<Arc<X>> {
    X.get_or_init(|| {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        connection.xfixes_query_version(5, 0).ok()?.reply().ok()?;
        let atom = |name: &str| Some(connection.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom);
        let (move_resize, wm_state) = (atom("_NET_WM_MOVERESIZE")?, atom("_NET_WM_STATE")?);
        let maximized = [atom("_NET_WM_STATE_MAXIMIZED_VERT")?, atom("_NET_WM_STATE_MAXIMIZED_HORZ")?];
        let font = connection.generate_id().ok()?;
        connection.open_font(font, b"cursor").ok()?;
        let mut cursors = [0; 8];
        for (cursor, (_, glyph)) in cursors.iter_mut().zip(EDGES) {
            *cursor = connection.generate_id().ok()?;
            connection.create_glyph_cursor(*cursor, font, font, glyph, glyph + 1, 0, 0, 0, 0xffff, 0xffff, 0xffff).ok()?;
        }
        connection.close_font(font).ok()?;
        let x = Arc::new(X { connection, root, move_resize, wm_state, maximized, cursors });
        let events = x.clone();
        std::thread::spawn(move || events.run());
        Some(x)
    })
    .clone()
}

/// The windows from `window` up to the root, innermost first
fn ancestors(x: &X, window: Window) -> Vec<Window> {
    let mut chain = vec![window];
    let mut current = window;
    while let Some(tree) = x.connection.query_tree(current).ok().and_then(|cookie| cookie.reply().ok()) {
        if tree.parent == x.root || tree.parent == x11rb::NONE {
            break;
        }
        chain.push(tree.parent);
        current = tree.parent;
    }
    chain
}

/// Gives `window`, one of Ligma's app windows, a frame's moving, resizing
/// and keyboard handling. `resizable` gives it edges
pub fn attach(window: Window, resizable: bool) {
    let Some(x) = x() else {
        return;
    };
    {
        let mut frames = FRAMES.lock().unwrap();
        let frames = frames.get_or_insert_with(HashMap::new);
        if frames.contains_key(&window) {
            return;
        }
        frames.insert(window, Frame { resizable, ..Frame::default() });
    }
    let events = EventMask::FOCUS_CHANGE | EventMask::STRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE;
    let _ = x.connection.change_window_attributes(window, &xproto::ChangeWindowAttributesAux::new().event_mask(events));
    // GTK's focus window, which a click gives the keyboard to
    x.watch_children(window);
    if resizable {
        let edges: Vec<Window> = (0..EDGES.len()).filter_map(|edge| x.input_window(window, Some(x.cursors[edge]))).collect();
        with_frame(window, |frame| frame.edges = edges);
        x.layout(window);
    }
    let _ = x.connection.flush();
}

/// Forgets a window that's gone
pub fn detach(window: Window) {
    FRAMES.lock().unwrap().as_mut().and_then(|frames| frames.remove(&window));
}

fn with_frame<T>(window: Window, f: impl FnOnce(&mut Frame) -> T) -> Option<T> {
    FRAMES.lock().unwrap().as_mut()?.get_mut(&window).map(f)
}

/// The app window `window` is in, if it's one of Ligma's
fn frame_of(x: &X, window: Window) -> Option<Window> {
    let frames = FRAMES.lock().unwrap();
    let frames = frames.as_ref()?;
    ancestors(x, window).into_iter().find(|window| frames.contains_key(window))
}

/// Page window `page` gets the keyboard, now if its app window has it, and
/// from now on when its app window gets it
pub fn set_page(page: Window) {
    let Some(x) = x() else {
        return;
    };
    let Some(window) = frame_of(&x, page) else {
        return;
    };
    with_frame(window, |frame| {
        if !frame.pages.contains(&page) {
            frame.pages.push(page);
        }
        frame.page = Some(page);
    });
    x.pass_focus(window);
}

/// The title bars of page window `page`: rects, `[x, y, width, height]` in
/// pixels from the page's top left, each less the rects of what's on it
pub fn set_title_bars(page: Window, bars: Vec<([i32; 4], Vec<[i32; 4]>)>) {
    let Some(x) = x() else {
        return;
    };
    let Some(window) = frame_of(&x, page) else {
        return;
    };
    // Where the page is in its app window
    let Some(offset) = x.offset(page, window) else {
        return;
    };
    let old = with_frame(window, |frame| frame.title_bars.remove(&page)).flatten().unwrap_or_default();
    OURS.lock().unwrap().retain(|window| !old.contains(window));
    for old in old {
        let _ = x.connection.destroy_window(old);
    }
    let mut windows = Vec::new();
    for ([left, top, width, height], holes) in bars {
        if width <= 0 || height <= 0 {
            continue;
        }
        let Some(bar) = x.input_window(window, None) else {
            continue;
        };
        let geometry = xproto::ConfigureWindowAux::new()
            .x(offset.0 + left)
            .y(offset.1 + top)
            .width(width as u32)
            .height(height as u32)
            .stack_mode(xproto::StackMode::ABOVE);
        let _ = x.connection.configure_window(bar, &geometry);
        // Clicks on what's on it, like tabs, go through to the page
        if !holes.is_empty() {
            x.cut_input(bar, &holes, left, top);
        }
        let _ = x.connection.map_window(bar);
        windows.push(bar);
    }
    with_frame(window, |frame| frame.title_bars.insert(page, windows));
    x.raise(window);
    let _ = x.connection.flush();
}

impl X {
    /// An input-only window over `parent`, taking presses, with `cursor`
    fn input_window(&self, parent: Window, cursor: Option<u32>) -> Option<Window> {
        let window = self.connection.generate_id().ok()?;
        let events = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::BUTTON1_MOTION;
        let mut attributes = xproto::CreateWindowAux::new().event_mask(events);
        if let Some(cursor) = cursor {
            attributes = attributes.cursor(cursor);
        }
        OURS.lock().unwrap().push(window);
        self.connection
            .create_window(0, window, parent, 0, 0, 1, 1, 0, xproto::WindowClass::INPUT_ONLY, 0, &attributes)
            .ok()?;
        Some(window)
    }

    /// Takes `holes`, in the same coordinates as a bar at `left`, `top`, out
    /// of where `bar` takes presses
    fn cut_input(&self, bar: Window, holes: &[[i32; 4]], left: i32, top: i32) {
        let rect = |[x, y, width, height]: [i32; 4]| xproto::Rectangle {
            x: (x - left) as i16,
            y: (y - top) as i16,
            width: width.max(0) as u16,
            height: height.max(0) as u16,
        };
        let (Ok(all), Ok(cut)) = (self.connection.generate_id(), self.connection.generate_id()) else {
            return;
        };
        let everything = [xproto::Rectangle { x: 0, y: 0, width: u16::MAX, height: u16::MAX }];
        let holes: Vec<xproto::Rectangle> = holes.iter().copied().map(rect).collect();
        let _ = self.connection.xfixes_create_region(all, &everything);
        let _ = self.connection.xfixes_create_region(cut, &holes);
        let _ = self.connection.xfixes_subtract_region(all, cut, all);
        let _ = self.connection.xfixes_set_window_shape_region(bar, SK::INPUT, 0, 0, all);
        let _ = self.connection.xfixes_destroy_region(all);
        let _ = self.connection.xfixes_destroy_region(cut);
    }

    /// Where `page` is inside app window `window`, in pixels
    fn offset(&self, page: Window, window: Window) -> Option<(i32, i32)> {
        let translated = self.connection.translate_coordinates(page, window, 0, 0).ok()?.reply().ok()?;
        Some((translated.dst_x as i32, translated.dst_y as i32))
    }

    /// Keeps Ligma's input windows above the pages in `window`, which CEF
    /// adds as tabs open
    fn raise(&self, window: Window) {
        let ours: Vec<Window> = with_frame(window, |frame| {
            frame.edges.iter().chain(frame.title_bars.values().flatten()).copied().collect()
        })
        .unwrap_or_default();
        for input in ours {
            let _ = self.connection.configure_window(input, &xproto::ConfigureWindowAux::new().stack_mode(xproto::StackMode::ABOVE));
        }
    }

    /// Watches the windows directly in `window` for the keyboard, GTK's
    /// focus window among them
    fn watch_children(&self, window: Window) {
        let Some(tree) = self.connection.query_tree(window).ok().and_then(|cookie| cookie.reply().ok()) else {
            return;
        };
        for child in tree.children.into_iter().filter(|child| !ours(*child)) {
            let _ = self.connection.change_window_attributes(child, &xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::FOCUS_CHANGE));
        }
    }

    /// Lays the edges along `window`, or takes them off while it's
    /// maximized, when it can't be resized
    fn layout(&self, window: Window) {
        let Some(geometry) = self.connection.get_geometry(window).ok().and_then(|cookie| cookie.reply().ok()) else {
            return;
        };
        let maximized = self.is_maximized(window);
        let Some(edges) = with_frame(window, |frame| frame.edges.clone()) else {
            return;
        };
        let (width, height) = (geometry.width as i32, geometry.height as i32);
        // Clockwise from the top left corner, as `EDGES`
        let places = [
            (0, 0, EDGE, EDGE),
            (EDGE, 0, width - 2 * EDGE, EDGE),
            (width - EDGE, 0, EDGE, EDGE),
            (width - EDGE, EDGE, EDGE, height - 2 * EDGE),
            (width - EDGE, height - EDGE, EDGE, EDGE),
            (EDGE, height - EDGE, width - 2 * EDGE, EDGE),
            (0, height - EDGE, EDGE, EDGE),
            (0, EDGE, EDGE, height - 2 * EDGE),
        ];
        for (edge, (x, y, w, h)) in edges.into_iter().zip(places) {
            if maximized {
                let _ = self.connection.unmap_window(edge);
                continue;
            }
            let geometry = xproto::ConfigureWindowAux::new()
                .x(x)
                .y(y)
                .width(w.max(1) as u32)
                .height(h.max(1) as u32)
                .stack_mode(xproto::StackMode::ABOVE);
            let _ = self.connection.configure_window(edge, &geometry);
            let _ = self.connection.map_window(edge);
        }
    }

    fn is_maximized(&self, window: Window) -> bool {
        let Some(state) = self
            .connection
            .get_property(false, window, self.wm_state, xproto::AtomEnum::ATOM, 0, 32)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            return false;
        };
        state.value32().is_some_and(|mut atoms| atoms.any(|atom| self.maximized.contains(&atom)))
    }

    /// Asks the window manager to move or resize `window` from where the
    /// pointer was pressed, as a frame does
    fn move_resize(&self, window: Window, root_x: i16, root_y: i16, direction: u32, time: u32) {
        // The press was Ligma's; the window manager takes the pointer now
        let _ = self.connection.ungrab_pointer(time);
        let message = xproto::ClientMessageEvent::new(
            32,
            window,
            self.move_resize,
            [root_x as i32 as u32, root_y as i32 as u32, direction, 1, 1],
        );
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        let _ = self.connection.send_event(false, self.root, mask, message);
        let _ = self.connection.flush();
    }

    /// Maximizes `window`, or restores it, through the window manager
    fn toggle_maximized(&self, window: Window) {
        // 2: toggle
        let message = xproto::ClientMessageEvent::new(32, window, self.wm_state, [2, self.maximized[0], self.maximized[1], 1, 0]);
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        let _ = self.connection.send_event(false, self.root, mask, message);
        let _ = self.connection.flush();
    }

    /// Gives the keyboard to `window`'s page, if it's in `window` but not in
    /// one of its pages
    fn pass_focus(&self, window: Window) {
        let Some(focus) = self.connection.get_input_focus().ok().and_then(|cookie| cookie.reply().ok()).map(|reply| reply.focus) else {
            return;
        };
        let inside = ancestors(self, focus);
        if !inside.contains(&window) {
            return;
        }
        let Some((pages, page)) = with_frame(window, |frame| (frame.pages.clone(), frame.page)) else {
            return;
        };
        if let Some(clicked) = pages.iter().find(|page| inside.contains(page)) {
            // In a page already, like the other half of a split: that one
            // has it from now on
            let clicked = *clicked;
            with_frame(window, |frame| frame.page = Some(clicked));
            return;
        }
        if let Some(page) = page {
            let _ = self.connection.set_input_focus(xproto::InputFocus::PARENT, page, x11rb::CURRENT_TIME);
            let _ = self.connection.flush();
        }
    }

    /// The app window one of Ligma's input windows is in, and which: an
    /// edge's direction, or None for a title bar
    fn input_owner(&self, input: Window) -> Option<(Window, Option<u32>)> {
        let frames = FRAMES.lock().unwrap();
        for (window, frame) in frames.as_ref()? {
            if let Some(edge) = frame.edges.iter().position(|edge| *edge == input) {
                return Some((*window, Some(EDGES[edge].0)));
            }
            if frame.title_bars.values().flatten().any(|bar| *bar == input) {
                return Some((*window, None));
            }
        }
        None
    }

    fn run(&self) {
        while let Ok(event) = self.connection.wait_for_event() {
            match event {
                Event::ButtonPress(press) if press.detail == 1 => {
                    let Some((window, edge)) = self.input_owner(press.event) else {
                        continue;
                    };
                    match edge {
                        Some(direction) => {
                            if with_frame(window, |frame| frame.resizable) == Some(true) {
                                self.move_resize(window, press.root_x, press.root_y, direction, press.time);
                            }
                        }
                        None => {
                            let double = LAST_PRESS
                                .lock()
                                .unwrap()
                                .replace((window, press.time))
                                .is_some_and(|(last, time)| last == window && press.time.wrapping_sub(time) < DOUBLE_CLICK);
                            if double && with_frame(window, |frame| frame.resizable) == Some(true) {
                                let _ = self.connection.ungrab_pointer(press.time);
                                LAST_PRESS.lock().unwrap().take();
                                self.toggle_maximized(window);
                            } else {
                                *PRESSED.lock().unwrap() = Some((window, press.root_x, press.root_y));
                            }
                        }
                    }
                }
                Event::MotionNotify(motion) => {
                    let mut pressed = PRESSED.lock().unwrap();
                    let Some((window, x, y)) = *pressed else {
                        continue;
                    };
                    let moved = (motion.root_x as i32 - x as i32).abs().max((motion.root_y as i32 - y as i32).abs());
                    if moved >= DRAG {
                        pressed.take();
                        drop(pressed);
                        self.move_resize(window, x, y, MOVE, motion.time);
                    }
                }
                Event::ButtonRelease(release) if release.detail == 1 => {
                    PRESSED.lock().unwrap().take();
                }
                Event::FocusIn(focus) => {
                    if let Some(window) = frame_of(self, focus.event) {
                        self.pass_focus(window);
                    }
                }
                Event::ConfigureNotify(configure) => {
                    if with_frame(configure.window, |_| ()).is_some() {
                        self.layout(configure.window);
                    }
                }
                Event::PropertyNotify(property) if property.atom == self.wm_state => self.layout(property.window),
                // New windows in one of Ligma's: CEF's pages, as tabs open,
                // which go under Ligma's input windows
                Event::CreateNotify(created) => {
                    if !ours(created.window) && with_frame(created.parent, |_| ()).is_some() {
                        let _ = self.connection.change_window_attributes(
                            created.window,
                            &xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::FOCUS_CHANGE),
                        );
                    }
                }
                Event::MapNotify(mapped) => {
                    if with_frame(mapped.event, |_| ()).is_some() {
                        self.raise(mapped.event);
                    }
                }
                Event::DestroyNotify(destroyed) => {
                    if destroyed.window == destroyed.event {
                        detach(destroyed.window);
                    }
                }
                _ => {}
            }
            let _ = self.connection.flush();
        }
    }
}
