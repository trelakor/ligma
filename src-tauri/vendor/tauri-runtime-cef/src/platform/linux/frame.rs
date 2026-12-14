// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! What a window frame does, for windows whose web contents are CEF browsers
//! embedded as X11 children.
//!
//! GTK never sees the pointer or keyboard events of those children, so the
//! window manager integration GTK gives its own widgets has to be provided
//! at the X11 level, as `tauri-runtime-wry`'s undecorated resizing does with
//! child windows on Windows:
//!
//! - Draggable regions (the CSS `app-region: drag` areas CEF reports through
//!   `CefDragHandler::OnDraggableRegionsChanged`) and, for undecorated
//!   resizable windows, the window's edges are covered by input-only windows
//!   of this connection. A press there is handed to the window manager with
//!   `_NET_WM_MOVERESIZE`, the way GTK and Chromium start a move or resize,
//!   so the window manager moves and resizes the window, snapping and tiling
//!   it as any other. A press that moves starts a move, a double-click
//!   toggles maximization. The edges have the resize cursors GTK has for its
//!   own window edges, from the cursor theme the desktop set for GTK.
//! - Keyboard focus: X gives the focus to the toplevel (or the GTK focus
//!   window inside it) when the window is activated or clicked, never to the
//!   browser child, which then never sees a key. Whenever the focus lands in
//!   the window outside its browsers, it goes to the browser that was last
//!   focused (`set_focused_browser`), or clicked into.
//!
//! The connection is separate from CEF's and GTK's, with a thread waiting on
//! its events, so none of this runs on, or waits for, the UI thread.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use x11rb::connection::Connection as _;
use x11rb::protocol::shape::SK;
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::{self, ConnectionExt as _, EventMask};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

pub(crate) type Window = u32;

/// How far in from the window's edges a press resizes it, in pixels
const EDGE: i32 = 5;

/// `_NET_WM_MOVERESIZE` direction for a move
const MOVE: u32 = 8;

/// The edges, clockwise from the top left corner: their
/// `_NET_WM_MOVERESIZE` direction and the cursor GTK shows there
pub(crate) const EDGES: [(u32, &str); 8] = [
  (0, "nw-resize"),
  (1, "n-resize"),
  (2, "ne-resize"),
  (3, "e-resize"),
  (4, "se-resize"),
  (5, "s-resize"),
  (6, "sw-resize"),
  (7, "w-resize"),
];

/// The longest gap between the presses of a double-click, in milliseconds
const DOUBLE_CLICK: u32 = 400;

/// How far a press on a draggable region moves before it moves the window,
/// in pixels, as GTK's default drag threshold
const DRAG_THRESHOLD: i32 = 8;

/// Draggable regions of a browser, in pixels from its top left: the
/// rectangles that drag less the ones that don't
#[derive(Default, Clone)]
pub(crate) struct Regions {
  pub(crate) drag: Vec<[i32; 4]>,
  pub(crate) no_drag: Vec<[i32; 4]>,
}

struct Connection {
  connection: RustConnection,
  root: Window,
  move_resize: u32,
  wm_state: u32,
  maximized: [u32; 2],
}

#[derive(Default)]
struct Browser {
  regions: Regions,
  /// Takes the presses on `regions`, over the browser
  input: Option<Window>,
}

struct Frame {
  /// The X11 host the browsers are children of
  host: Window,
  /// Resizable: double-clicking a draggable region maximizes it
  resizable: bool,
  /// Undecorated and resizable: the edges resize it
  resizable_edges: bool,
  /// Cursors for `EDGES`, from GTK, so from the desktop's cursor theme
  cursors: [u32; 8],
  edges: Vec<Window>,
  browsers: HashMap<Window, Browser>,
  /// The browser that has the keyboard, or gets it next
  focused: Option<Window>,
  /// `focused` was chosen (`set_focused_browser`) and the keyboard isn't
  /// there yet, as the browser may not be shown yet: until it is, the
  /// keyboard being in another browser doesn't make that one focused
  pending: bool,
}

#[derive(Default)]
struct State {
  frames: HashMap<Window, Frame>,
  /// The last press on a draggable region, for double-clicks
  last_press: Option<(Window, u32)>,
  /// A press on a draggable region that moves the window once it moves:
  /// the toplevel and where
  pressed: Option<(Window, i16, i16)>,
  /// The input windows of this connection, recorded before they're created
  /// so their creation isn't taken for a window to watch
  inputs: std::collections::HashSet<Window>,
}

static CONNECTION: OnceLock<Option<Arc<Connection>>> = OnceLock::new();
static STATE: Mutex<Option<State>> = Mutex::new(None);

fn connection() -> Option<Arc<Connection>> {
  CONNECTION
    .get_or_init(|| {
      let (connection, screen) = x11rb::connect(None).ok()?;
      let root = connection.setup().roots.get(screen)?.root;
      connection.xfixes_query_version(5, 0).ok()?.reply().ok()?;
      let atom = |name: &str| {
        Some(
          connection
            .intern_atom(false, name.as_bytes())
            .ok()?
            .reply()
            .ok()?
            .atom,
        )
      };
      let (move_resize, wm_state) = (atom("_NET_WM_MOVERESIZE")?, atom("_NET_WM_STATE")?);
      let maximized = [
        atom("_NET_WM_STATE_MAXIMIZED_VERT")?,
        atom("_NET_WM_STATE_MAXIMIZED_HORZ")?,
      ];
      let connection = Arc::new(Connection {
        connection,
        root,
        move_resize,
        wm_state,
        maximized,
      });
      let events = connection.clone();
      std::thread::Builder::new()
        .name("tauri-cef-x11-frame".into())
        .spawn(move || events.run())
        .ok()?;
      Some(connection)
    })
    .clone()
}

fn with_state<T>(f: impl FnOnce(&mut State) -> T) -> T {
  let mut state = STATE.lock().unwrap();
  f(state.get_or_insert_with(State::default))
}

/// Gives toplevel `window`, whose browsers are children of `host`, a frame's
/// moving, resizing and keyboard handling
pub(crate) fn attach(
  window: Window,
  host: Window,
  decorated: bool,
  resizable: bool,
  cursors: [u32; 8],
) {
  let Some(x) = connection() else {
    return;
  };
  let added = with_state(|state| {
    if state.frames.contains_key(&window) {
      return false;
    }
    state.frames.insert(
      window,
      Frame {
        host,
        resizable,
        resizable_edges: false,
        cursors,
        edges: Vec::new(),
        browsers: HashMap::new(),
        focused: None,
        pending: false,
      },
    );
    true
  });
  if !added {
    return;
  }
  let toplevel = EventMask::FOCUS_CHANGE
    | EventMask::STRUCTURE_NOTIFY
    | EventMask::SUBSTRUCTURE_NOTIFY
    | EventMask::PROPERTY_CHANGE;
  x.select(window, toplevel);
  x.select(host, EventMask::FOCUS_CHANGE | EventMask::SUBSTRUCTURE_NOTIFY);
  // GTK's focus window, which a click gives the keyboard to
  if let Some(tree) = x.connection.query_tree(window).ok().and_then(|c| c.reply().ok()) {
    for child in tree.children.into_iter().filter(|child| *child != host) {
      x.select(child, EventMask::FOCUS_CHANGE);
    }
  }
  set_frame(window, decorated, resizable);
  // It may have the keyboard already
  x.pass_focus(window);
  let _ = x.connection.flush();
}

/// Whether `window` has a frame of its own and can be resized: without a
/// frame, its edges resize it
pub(crate) fn set_frame(window: Window, decorated: bool, resizable: bool) {
  let Some(x) = connection() else {
    return;
  };
  let resizable_edges = !decorated && resizable;
  let had_edges = with_state(|state| {
    let frame = state.frames.get_mut(&window)?;
    frame.resizable = resizable;
    frame.resizable_edges = resizable_edges;
    Some((!frame.edges.is_empty(), frame.cursors))
  });
  match (resizable_edges, had_edges) {
    (true, Some((false, cursors))) => {
      let edges: Vec<Window> = cursors
        .into_iter()
        .filter_map(|cursor| x.input_window(window, cursor))
        .collect();
      with_state(|state| {
        if let Some(frame) = state.frames.get_mut(&window) {
          frame.edges = edges;
        }
      });
    }
    (false, Some((true, _))) => {
      let edges = with_state(|state| {
        let frame = state.frames.get_mut(&window)?;
        Some(std::mem::take(&mut frame.edges))
      });
      for edge in edges.into_iter().flatten() {
        let _ = x.connection.destroy_window(edge);
      }
    }
    _ => {}
  }
  x.layout(window);
  let _ = x.connection.flush();
}

/// Whether toplevel `window` may take the keyboard, from when it's next
/// shown. GTK 4 has no toplevel that declines it on X11 (its `WM_HINTS`
/// always accept input); the surfaces it keeps the keyboard from, popovers,
/// menus and tooltips, are override-redirect windows the window manager
/// leaves alone, shown exactly where they're placed, and so is a window
/// that isn't focusable
pub(crate) fn set_focusable(window: Window, focusable: bool) {
  let Some(x) = connection() else {
    return;
  };
  let attributes = xproto::ChangeWindowAttributesAux::new().override_redirect(u32::from(!focusable));
  let _ = x.connection.change_window_attributes(window, &attributes);
  let _ = x.connection.flush();
}

/// The draggable regions of `browser`, a browser window in one of the
/// attached toplevels
pub(crate) fn set_draggable_regions(browser: Window, regions: Regions) {
  let Some(x) = connection() else {
    return;
  };
  let Some(window) = x.frame_of(browser) else {
    return;
  };
  let watch = with_state(|state| {
    let frame = state.frames.get_mut(&window)?;
    let new = !frame.browsers.contains_key(&browser);
    frame.browsers.entry(browser).or_default().regions = regions;
    Some(new)
  });
  if watch == Some(true) {
    x.watch_browser(browser);
  }
  x.place_regions(window, browser);
  x.raise(window);
  let _ = x.connection.flush();
}

/// `browser` gets the keyboard, now if its window has it, and from now on
/// when its window gets it
pub(crate) fn set_focused_browser(browser: Window) {
  let Some(x) = connection() else {
    return;
  };
  let Some(window) = x.frame_of(browser) else {
    return;
  };
  let watch = with_state(|state| {
    let frame = state.frames.get_mut(&window)?;
    frame.focused = Some(browser);
    frame.pending = true;
    let new = !frame.browsers.contains_key(&browser);
    frame.browsers.entry(browser).or_default();
    Some(new)
  });
  if watch == Some(true) {
    x.watch_browser(browser);
  }
  x.pass_focus(window);
}

impl Connection {
  fn select(&self, window: Window, events: EventMask) {
    let attributes = xproto::ChangeWindowAttributesAux::new().event_mask(events);
    let _ = self.connection.change_window_attributes(window, &attributes);
  }

  fn watch_browser(&self, browser: Window) {
    self.select(browser, EventMask::FOCUS_CHANGE | EventMask::STRUCTURE_NOTIFY);
  }

  /// The windows from `window` up to the root, innermost first
  fn ancestors(&self, window: Window) -> Vec<Window> {
    let mut chain = vec![window];
    let mut current = window;
    while let Some(tree) = self
      .connection
      .query_tree(current)
      .ok()
      .and_then(|cookie| cookie.reply().ok())
    {
      if tree.parent == self.root || tree.parent == x11rb::NONE {
        break;
      }
      chain.push(tree.parent);
      current = tree.parent;
    }
    chain
  }

  /// The attached toplevel `window` is in
  fn frame_of(&self, window: Window) -> Option<Window> {
    let ancestors = self.ancestors(window);
    with_state(|state| {
      ancestors
        .into_iter()
        .find(|window| state.frames.contains_key(window))
    })
  }

  /// An input-only window in `parent`, taking presses, with `cursor`
  fn input_window(&self, parent: Window, cursor: u32) -> Option<Window> {
    let window = self.connection.generate_id().ok()?;
    with_state(|state| state.inputs.insert(window));
    let events = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::BUTTON1_MOTION;
    let attributes = xproto::CreateWindowAux::new()
      .event_mask(events)
      .cursor(cursor);
    self
      .connection
      .create_window(
        0,
        window,
        parent,
        0,
        0,
        1,
        1,
        0,
        xproto::WindowClass::INPUT_ONLY,
        0,
        &attributes,
      )
      .ok()?;
    Some(window)
  }

  /// Covers the draggable regions of `browser` with an input window, where
  /// the browser is in toplevel `window`, while the browser is shown
  fn place_regions(&self, window: Window, browser: Window) {
    let Some((regions, input)) = with_state(|state| {
      let browser = state.frames.get(&window)?.browsers.get(&browser)?;
      Some((browser.regions.clone(), browser.input))
    }) else {
      return;
    };
    let geometry = self
      .connection
      .get_geometry(browser)
      .ok()
      .and_then(|cookie| cookie.reply().ok());
    let offset = self
      .connection
      .translate_coordinates(browser, window, 0, 0)
      .ok()
      .and_then(|cookie| cookie.reply().ok());
    // Mapped, if not yet viewable in a window that isn't shown yet: the input
    // window, in the same window, is shown with it
    let mapped = self
      .connection
      .get_window_attributes(browser)
      .ok()
      .and_then(|cookie| cookie.reply().ok())
      .is_some_and(|attributes| attributes.map_state != xproto::MapState::UNMAPPED);
    let (Some(geometry), Some(offset)) = (geometry, offset) else {
      return;
    };
    if regions.drag.is_empty() || !mapped {
      if let Some(input) = input {
        let _ = self.connection.unmap_window(input);
      }
      return;
    }
    let input = match input {
      Some(input) => input,
      None => {
        let Some(input) = self.input_window(window, x11rb::NONE) else {
          return;
        };
        with_state(|state| {
          if let Some(entry) = state
            .frames
            .get_mut(&window)
            .and_then(|frame| frame.browsers.get_mut(&browser))
          {
            entry.input = Some(input);
          }
        });
        input
      }
    };
    let aux = xproto::ConfigureWindowAux::new()
      .x(offset.dst_x as i32)
      .y(offset.dst_y as i32)
      .width(geometry.width.max(1) as u32)
      .height(geometry.height.max(1) as u32)
      .stack_mode(xproto::StackMode::ABOVE);
    let _ = self.connection.configure_window(input, &aux);
    self.set_input_shape(input, &regions);
    let _ = self.connection.map_window(input);
  }

  /// Has `input` take presses only on the draggable parts of `regions`
  fn set_input_shape(&self, input: Window, regions: &Regions) {
    let rectangles = |rects: &[[i32; 4]]| -> Vec<xproto::Rectangle> {
      rects
        .iter()
        .filter(|rect| rect[2] > 0 && rect[3] > 0)
        .map(|&[x, y, width, height]| xproto::Rectangle {
          x: x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
          y: y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
          width: width.min(u16::MAX as i32) as u16,
          height: height.min(u16::MAX as i32) as u16,
        })
        .collect()
    };
    let (Ok(drag), Ok(no_drag)) = (
      self.connection.generate_id(),
      self.connection.generate_id(),
    ) else {
      return;
    };
    let _ = self
      .connection
      .xfixes_create_region(drag, &rectangles(&regions.drag));
    let _ = self
      .connection
      .xfixes_create_region(no_drag, &rectangles(&regions.no_drag));
    let _ = self.connection.xfixes_subtract_region(drag, no_drag, drag);
    let _ = self
      .connection
      .xfixes_set_window_shape_region(input, SK::INPUT, 0, 0, drag);
    let _ = self.connection.xfixes_destroy_region(drag);
    let _ = self.connection.xfixes_destroy_region(no_drag);
  }

  /// Keeps the input windows of `window` above its browsers, which CEF
  /// adds as webviews are created
  fn raise(&self, window: Window) {
    let inputs: Vec<Window> = with_state(|state| {
      state
        .frames
        .get(&window)
        .map(|frame| {
          frame
            .browsers
            .values()
            .filter_map(|browser| browser.input)
            .chain(frame.edges.iter().copied())
            .collect()
        })
        .unwrap_or_default()
    });
    let above = xproto::ConfigureWindowAux::new().stack_mode(xproto::StackMode::ABOVE);
    for input in inputs {
      let _ = self.connection.configure_window(input, &above);
    }
  }

  /// Lays the edges along `window`, or takes them off while it's maximized
  fn layout(&self, window: Window) {
    let Some(geometry) = self
      .connection
      .get_geometry(window)
      .ok()
      .and_then(|cookie| cookie.reply().ok())
    else {
      return;
    };
    let maximized = self.is_maximized(window);
    let edges = with_state(|state| {
      state
        .frames
        .get(&window)
        .map(|frame| frame.edges.clone())
        .unwrap_or_default()
    });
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
      let aux = xproto::ConfigureWindowAux::new()
        .x(x)
        .y(y)
        .width(w.max(1) as u32)
        .height(h.max(1) as u32)
        .stack_mode(xproto::StackMode::ABOVE);
      let _ = self.connection.configure_window(edge, &aux);
      let _ = self.connection.map_window(edge);
    }
  }

  fn is_maximized(&self, window: Window) -> bool {
    self
      .connection
      .get_property(false, window, self.wm_state, xproto::AtomEnum::ATOM, 0, 32)
      .ok()
      .and_then(|cookie| cookie.reply().ok())
      .is_some_and(|state| {
        state
          .value32()
          .is_some_and(|mut atoms| atoms.any(|atom| self.maximized.contains(&atom)))
      })
  }

  /// Asks the window manager to move or resize `window` from where the
  /// pointer was pressed, as a frame does
  fn move_resize(&self, window: Window, root_x: i16, root_y: i16, direction: u32, time: u32) {
    // The press was this connection's; the window manager takes the pointer
    let _ = self.connection.ungrab_pointer(time);
    let message = xproto::ClientMessageEvent::new(
      32,
      window,
      self.move_resize,
      [root_x as i32 as u32, root_y as i32 as u32, direction, 1, 1],
    );
    let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
    let _ = self.connection.send_event(false, self.root, mask, message);
  }

  /// Maximizes `window`, or restores it, through the window manager
  fn toggle_maximized(&self, window: Window, time: u32) {
    let _ = self.connection.ungrab_pointer(time);
    // 2: toggle, 1: from an application
    let message = xproto::ClientMessageEvent::new(
      32,
      window,
      self.wm_state,
      [2, self.maximized[0], self.maximized[1], 1, 0],
    );
    let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
    let _ = self.connection.send_event(false, self.root, mask, message);
  }

  fn is_viewable(&self, window: Window) -> bool {
    self
      .connection
      .get_window_attributes(window)
      .ok()
      .and_then(|cookie| cookie.reply().ok())
      .is_some_and(|attributes| attributes.map_state == xproto::MapState::VIEWABLE)
  }

  /// Gives the keyboard to the focused browser of `window`, if the keyboard
  /// is in `window` but not there. A browser the keyboard is in otherwise,
  /// like the other half of a split view clicked into, is focused from now
  /// on, unless another was just chosen
  fn pass_focus(&self, window: Window) {
    let Some(focus) = self
      .connection
      .get_input_focus()
      .ok()
      .and_then(|cookie| cookie.reply().ok())
      .map(|reply| reply.focus)
    else {
      return;
    };
    let inside = self.ancestors(focus);
    if !inside.contains(&window) {
      return;
    }
    let Some((host, in_browser, focused, pending)) = with_state(|state| {
      let frame = state.frames.get_mut(&window)?;
      let in_browser = frame
        .browsers
        .keys()
        .find(|browser| inside.contains(browser))
        .copied();
      if in_browser.is_some() && (!frame.pending || in_browser == frame.focused) {
        frame.focused = in_browser;
        frame.pending = false;
      }
      Some((frame.host, in_browser, frame.focused, frame.pending))
    }) else {
      return;
    };
    if in_browser.is_some() && !pending {
      return;
    }
    // None chosen yet, as in a window with one webview: the topmost shown
    // browser, the one in front
    let target = focused.or_else(|| {
      let tree = self.connection.query_tree(host).ok()?.reply().ok()?;
      tree
        .children
        .into_iter()
        .rev()
        .find(|child| self.is_viewable(*child))
    });
    // Already there, or not shown yet: it gets the keyboard once it's shown
    if let Some(browser) = target.filter(|browser| !inside.contains(browser) && self.is_viewable(*browser)) {
      let _ = self
        .connection
        .set_input_focus(xproto::InputFocus::PARENT, browser, x11rb::CURRENT_TIME);
    }
  }

  /// The toplevel one of the input windows is in, and which: an edge's
  /// direction, or None for draggable regions
  fn input_owner(&self, input: Window) -> Option<(Window, Option<u32>, bool)> {
    with_state(|state| {
      state.frames.iter().find_map(|(window, frame)| {
        if let Some(edge) = frame.edges.iter().position(|edge| *edge == input) {
          return Some((*window, Some(EDGES[edge].0), frame.resizable));
        }
        frame
          .browsers
          .values()
          .any(|browser| browser.input == Some(input))
          .then_some((*window, None, frame.resizable))
      })
    })
  }

  /// The toplevel and browser windows of `browser`, if it's one
  /// The window `host` is the host of, and its browsers
  fn host_browsers(&self, host: Window) -> Option<(Window, Vec<Window>)> {
    with_state(|state| {
      state
        .frames
        .iter()
        .find(|(_, frame)| frame.host == host)
        .map(|(window, frame)| (*window, frame.browsers.keys().copied().collect()))
    })
  }

  fn browser_frame(&self, browser: Window) -> Option<Window> {
    with_state(|state| {
      state
        .frames
        .iter()
        .find(|(_, frame)| frame.browsers.contains_key(&browser))
        .map(|(window, _)| *window)
    })
  }

  fn on_press(&self, press: &xproto::ButtonPressEvent) {
    let Some((window, edge, resizable)) = self.input_owner(press.event) else {
      return;
    };
    match edge {
      Some(direction) => {
        if resizable {
          self.move_resize(window, press.root_x, press.root_y, direction, press.time);
        }
      }
      None => {
        let double = with_state(|state| {
          let double = state
            .last_press
            .replace((window, press.time))
            .is_some_and(|(last, time)| {
              last == window && press.time.wrapping_sub(time) < DOUBLE_CLICK
            });
          if double {
            state.last_press = None;
            state.pressed = None;
          } else {
            state.pressed = Some((window, press.root_x, press.root_y));
          }
          double
        });
        if double && resizable {
          self.toggle_maximized(window, press.time);
        }
      }
    }
  }

  fn on_motion(&self, motion: &xproto::MotionNotifyEvent) {
    let pressed = with_state(|state| {
      let (window, x, y) = state.pressed?;
      let moved = (motion.root_x as i32 - x as i32)
        .abs()
        .max((motion.root_y as i32 - y as i32).abs());
      (moved >= DRAG_THRESHOLD).then(|| {
        state.pressed = None;
        (window, x, y)
      })
    });
    if let Some((window, x, y)) = pressed {
      self.move_resize(window, x, y, MOVE, motion.time);
    }
  }

  fn run(&self) {
    while let Ok(event) = self.connection.wait_for_event() {
      match event {
        Event::ButtonPress(press) if press.detail == 1 => self.on_press(&press),
        Event::MotionNotify(motion) => self.on_motion(&motion),
        Event::ButtonRelease(release) if release.detail == 1 => {
          with_state(|state| state.pressed = None);
        }
        Event::FocusIn(focus) => {
          if let Some(window) = self.frame_of(focus.event) {
            self.pass_focus(window);
          }
        }
        Event::ConfigureNotify(configure) => {
          if with_state(|state| state.frames.contains_key(&configure.window)) {
            self.layout(configure.window);
          } else if let Some(window) = self.browser_frame(configure.window) {
            self.place_regions(window, configure.window);
          } else if let Some((window, browsers)) = self.host_browsers(configure.window) {
            // The host moved in its window, as it does inside the shadow of a frame GTK
            // draws, and its browsers with it
            for browser in browsers {
              self.place_regions(window, browser);
            }
          }
        }
        Event::PropertyNotify(property) if property.atom == self.wm_state => {
          self.layout(property.window);
        }
        Event::MapNotify(mapped) => {
          if let Some(window) = self.browser_frame(mapped.window) {
            self.place_regions(window, mapped.window);
            // The browser chosen for the keyboard may be shown only now
            self.pass_focus(window);
          }
          if let Some(window) = self.frame_of(mapped.window) {
            self.raise(window);
          }
        }
        Event::UnmapNotify(unmapped) => {
          if let Some(window) = self.browser_frame(unmapped.window) {
            self.place_regions(window, unmapped.window);
          }
        }
        // New windows in a toplevel, like GTK's focus window, or browsers in
        // its host, which may get the keyboard
        Event::CreateNotify(created) => {
          let host = with_state(|state| {
            state
              .frames
              .iter()
              .find(|(window, frame)| **window == created.parent || frame.host == created.parent)
              .map(|(_, frame)| frame.host)
          });
          match host {
            Some(host) if host == created.parent => {
              with_state(|state| {
                if let Some(frame) = state.frames.values_mut().find(|frame| frame.host == host) {
                  frame.browsers.entry(created.window).or_default();
                }
              });
              self.watch_browser(created.window);
            }
            Some(_) if !with_state(|state| state.inputs.contains(&created.window)) => {
              self.select(created.window, EventMask::FOCUS_CHANGE);
            }
            _ => {}
          }
        }
        Event::DestroyNotify(destroyed) => {
          // A toplevel takes its input windows with it; a browser leaves
          // the input window over it in the toplevel
          let inputs = with_state(|state| {
            state.inputs.remove(&destroyed.window);
            if let Some(frame) = state.frames.remove(&destroyed.window) {
              for input in frame.edges.iter().chain(frame.browsers.values().filter_map(|b| b.input.as_ref())) {
                state.inputs.remove(input);
              }
              return Vec::new();
            }
            let mut inputs = Vec::new();
            for frame in state.frames.values_mut() {
              if let Some(browser) = frame.browsers.remove(&destroyed.window) {
                inputs.extend(browser.input);
              }
              if frame.focused == Some(destroyed.window) {
                frame.focused = None;
              }
            }
            inputs
          });
          for input in inputs {
            let _ = self.connection.destroy_window(input);
          }
        }
        _ => {}
      }
      let _ = self.connection.flush();
    }
  }
}
