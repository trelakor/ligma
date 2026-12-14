// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! A webview on Linux: a GTK widget showing what CEF renders off screen, sending it the
//! input GTK gets. So webviews are part of GTK's window like any of its widgets, on Wayland
//! as on X11, rather than windows of their own Chromium draws into

use std::{
  cell::{Cell, RefCell},
  collections::HashMap,
  sync::{
    Arc,
    atomic::{AtomicU32, AtomicU64, Ordering},
  },
};

use cef::sys::{cef_event_flags_t, cef_key_event_type_t};
use cef::{ImplBrowser, ImplBrowserHost};
use gtk::{gdk, glib, glib::translate::IntoGlib, graphene, gsk, prelude::*, subclass::prelude::*};

use super::{drag, ime};

/// Parts of a page that move the window, from CSS `app-region` (Tauri's drag regions), in
/// DIPs. A point in a `no_drag` rectangle is not part of the region, as in Chromium
#[derive(Default, Clone)]
pub(crate) struct Regions {
  pub drag: Vec<[i32; 4]>,
  pub no_drag: Vec<[i32; 4]>,
}

impl Regions {
  fn contains(&self, x: f64, y: f64) -> bool {
    let inside = |rect: &[i32; 4]| {
      x >= rect[0] as f64
        && y >= rect[1] as f64
        && x < (rect[0] + rect[2]) as f64
        && y < (rect[1] + rect[3]) as f64
    };
    self.drag.iter().any(inside) && !self.no_drag.iter().any(inside)
  }
}

/// A shape of a clip as GSK's
fn rounded(shape: &crate::ClipShape) -> gsk::RoundedRect {
  let radius = shape.radius.clamp(0.0, shape.width.min(shape.height).max(0.0) / 2.0);
  gsk::RoundedRect::from_rect(
    graphene::Rect::new(
      shape.x as f32,
      shape.y as f32,
      shape.width as f32,
      shape.height as f32,
    ),
    radius as f32,
  )
}

/// The union of `shapes`
fn path(shapes: &[crate::ClipShape]) -> gsk::Path {
  let builder = gsk::PathBuilder::new();
  for shape in shapes {
    builder.add_rounded_rect(&rounded(shape));
  }
  builder.to_path()
}

/// A press in a drag region, which moves the window once the pointer moves far enough
struct PendingMove {
  device: gdk::Device,
  button: u32,
  x: f64,
  y: f64,
  surface_x: f64,
  surface_y: f64,
  time: u32,
}

/// What the last press was, to count clicks the way GTK does
#[derive(Clone, Copy)]
struct LastPress {
  button: u32,
  time: u32,
  x: f64,
  y: f64,
  count: i32,
}

mod imp {
  use super::*;

  #[derive(Default)]
  pub(crate) struct CefView {
    pub(super) host: RefCell<Option<cef::BrowserHost>>,
    pub(super) browser_id: Cell<i32>,
    /// The webview's label, for what's told of drags over it
    pub(super) label: RefCell<String>,
    /// Logical size the webview was given
    pub(super) size: Cell<(i32, i32)>,
    /// The last frame, and the scale it was painted at
    pub(super) frame: RefCell<Option<(gdk::Texture, f64)>>,
    pub(super) popup: RefCell<Option<(gdk::Texture, f64)>>,
    /// Where the page shows a popup, like a `<select>`'s, in DIPs
    pub(super) popup_rect: Cell<Option<[i32; 4]>>,
    pub(super) regions: RefCell<Regions>,
    /// What of the view shows and takes input, in its coordinates. All of it with none
    pub(super) clip: RefCell<Option<crate::ViewClip>>,
    pub(super) pending_move: RefCell<Option<PendingMove>>,
    pub(super) last_press: Cell<Option<LastPress>>,
    pub(super) pressed: Cell<u32>,
    pub(super) pinch_scale: Cell<f64>,
    /// Whether the keyboard focus is in the view, as its focus controller last said. GTK
    /// only marks the widget itself focused once it has told the controller
    pub(super) focus_within: Cell<bool>,
    /// When the keyboard focus last came to the view, among all the views (`FOCUSES`)
    pub(super) focused_at: Cell<u64>,
    /// The surface the view is on, and its handlers, while realized
    pub(super) surface: RefCell<Option<(gdk::Surface, Vec<glib::SignalHandlerId>)>>,
    pub(super) dnd: drag::Dnd,
    pub(super) ime: ime::Ime,
  }

  #[glib::object_subclass]
  impl ObjectSubclass for CefView {
    const NAME: &'static str = "TauriCefView";
    type Type = super::CefView;
    type ParentType = gtk::Widget;
  }

  impl ObjectImpl for CefView {
    fn dispose(&self) {
      ime::detach(&self.obj());
      REGISTRY.with(|registry| {
        registry.borrow_mut().remove(&self.browser_id.get());
      });
    }
  }

  impl WidgetImpl for CefView {
    fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
      let (width, height) = self.size.get();
      let size = match orientation {
        gtk::Orientation::Horizontal => width,
        _ => height,
      }
      .max(0);
      (size, size, -1, -1)
    }

    fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
      self.parent_size_allocate(width, height, baseline);
      // A popover on the view, as its context menu, is sized and placed when the view
      // presents it, which a widget with no layout manager has to do itself
      let mut child = self.obj().first_child();
      while let Some(widget) = child {
        child = widget.next_sibling();
        if let Some(popover) = widget.downcast_ref::<gtk::Popover>() {
          popover.present();
        }
      }
    }

    fn contains(&self, x: f64, y: f64) -> bool {
      if !self.parent_contains(x, y) {
        return false;
      }
      let Some(clip) = &*self.clip.borrow() else {
        return true;
      };
      let point = graphene::Point::new(x as f32, y as f32);
      let inside = |shape: &crate::ClipShape| rounded(shape).contains_point(point);
      clip.add.iter().any(inside) && !clip.cut.iter().any(inside)
    }

    fn snapshot(&self, snapshot: &gtk::Snapshot) {
      let Some(clip) = &*self.clip.borrow() else {
        self.draw(snapshot);
        return;
      };
      snapshot.push_fill(&path(&clip.add), gsk::FillRule::Winding);
      if clip.cut.is_empty() {
        self.draw(snapshot);
      } else {
        // The mask, then what it masks
        snapshot.push_mask(gsk::MaskMode::InvertedAlpha);
        snapshot.append_fill(&path(&clip.cut), gsk::FillRule::Winding, &gdk::RGBA::BLACK);
        snapshot.pop();
        self.draw(snapshot);
        snapshot.pop();
      }
      snapshot.pop();
    }
  }

  impl CefView {
    fn draw(&self, snapshot: &gtk::Snapshot) {
      // Drawn at the size it was painted at, not stretched to a size it is being resized to
      if let Some((texture, scale)) = &*self.frame.borrow() {
        let width = texture.width() as f64 / scale;
        let height = texture.height() as f64 / scale;
        snapshot.append_texture(
          texture,
          &graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
        );
      }
      if let (Some((texture, scale)), Some([x, y, _, _])) =
        (&*self.popup.borrow(), self.popup_rect.get())
      {
        snapshot.append_texture(
          texture,
          &graphene::Rect::new(
            x as f32,
            y as f32,
            (texture.width() as f64 / scale) as f32,
            (texture.height() as f64 / scale) as f32,
          ),
        );
      }
    }
  }
}

glib::wrapper! {
  pub(crate) struct CefView(ObjectSubclass<imp::CefView>)
    @extends gtk::Widget,
    @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// The mouse buttons held in any view, by bit `1 << button`
static PRESSED: AtomicU32 = AtomicU32::new(0);

/// Whether mouse button `button`, 1 the main one, is held down in one of the app's
/// webviews, from any thread
pub fn mouse_button_held(button: u32) -> bool {
  PRESSED.load(Ordering::Relaxed) & (1 << button) != 0
}

/// Counts the times the keyboard focus came to a view
static FOCUSES: AtomicU64 = AtomicU64::new(0);

thread_local! {
  /// Views by the browser they show, for CEF's handlers that only know the browser
  static REGISTRY: RefCell<HashMap<i32, glib::WeakRef<CefView>>> = RefCell::new(HashMap::new());
}

/// Gives the keyboard back from child window `popup`, which is hiding, to the view of its
/// parent's GTK window that last had it, unless it has gone to one already. GTK would give
/// it to the first widget that takes it
pub(crate) fn return_keyboard(popup: &gtk::Popover) {
  let Some(root) = popup.root() else {
    return;
  };
  let elsewhere = |focus: &gtk::Widget| focus.is_mapped() && !focus.is_ancestor(popup);
  if root.focus().is_some_and(|focus| elsewhere(&focus)) {
    return;
  }
  let views: Vec<CefView> =
    REGISTRY.with(|registry| registry.borrow().values().filter_map(|view| view.upgrade()).collect());
  let last = views
    .into_iter()
    .filter(|view| view.root().as_ref() == Some(&root) && view.is_focusable() && elsewhere(view.upcast_ref()))
    .filter(|view| view.ancestor(gtk::Popover::static_type()).is_none())
    .max_by_key(|view| view.imp().focused_at.get());
  if let Some(view) = last {
    view.grab_focus();
  }
}

/// Lets every page go of the buttons held in it, and of the pointer, which a child window
/// has from here: it takes the pointer with the keyboard, as menus do
pub(crate) fn release_pointer() {
  let views: Vec<CefView> =
    REGISTRY.with(|registry| registry.borrow().values().filter_map(|view| view.upgrade()).collect());
  for view in views.iter().filter(|view| view.imp().pressed.get() != 0) {
    view.release_buttons();
    view.pointer_left();
  }
}

/// The view showing the browser with this id
pub(crate) fn find(browser_id: i32) -> Option<CefView> {
  REGISTRY.with(|registry| registry.borrow().get(&browser_id).and_then(|view| view.upgrade()))
}

/// A view reachable from CEF's handlers, which must be `Send`, on the thread GTK runs on,
/// which is the one CEF calls them on
#[derive(Clone)]
struct ViewRef(Arc<glib::thread_guard::ThreadGuard<glib::WeakRef<CefView>>>);

impl ViewRef {
  fn get(&self) -> Option<CefView> {
    if !self.0.is_owner() {
      return None;
    }
    self.0.get_ref().upgrade()
  }
}

impl Default for CefView {
  fn default() -> Self {
    Self::new()
  }
}

impl CefView {
  pub(crate) fn new() -> Self {
    let view: Self = glib::Object::new();
    view.set_focusable(true);
    view.set_focus_on_click(true);
    view.set_overflow(gtk::Overflow::Hidden);
    view.imp().pinch_scale.set(1.0);

    let input = gtk::EventControllerLegacy::new();
    let weak = view.downgrade();
    input.connect_event(move |_, event| {
      let Some(view) = weak.upgrade() else {
        return glib::Propagation::Proceed;
      };
      view.handle_event(event)
    });
    view.add_controller(input);
    drag::attach(&view);
    ime::attach(&view);

    // The pointer leaving the view for another widget of its window: GTK's `LeaveNotify`
    // events are for when it leaves the window's surface
    let motion = gtk::EventControllerMotion::new();
    let weak = view.downgrade();
    motion.connect_leave(move |_| {
      if let Some(view) = weak.upgrade() {
        view.pointer_left();
      }
    });
    view.add_controller(motion);

    let focus = gtk::EventControllerFocus::new();
    let weak = view.downgrade();
    focus.connect_enter(move |_| {
      if let Some(view) = weak.upgrade() {
        view.imp().focus_within.set(true);
        view.imp().focused_at.set(FOCUSES.fetch_add(1, Ordering::Relaxed) + 1);
        view.update_focus();
      }
    });
    let weak = view.downgrade();
    focus.connect_leave(move |_| {
      if let Some(view) = weak.upgrade() {
        view.imp().focus_within.set(false);
        view.update_focus();
      }
    });
    view.add_controller(focus);

    // A window that isn't active has no focused element, as Chromium expects
    let weak = view.downgrade();
    view.connect_root_notify(move |_| {
      let Some(view) = weak.upgrade() else {
        return;
      };
      if let Some(window) = view.root().and_downcast::<gtk::Window>() {
        let weak = view.downgrade();
        window.connect_is_active_notify(move |_| {
          if let Some(view) = weak.upgrade() {
            view.update_focus();
          }
        });
      }
    });

    view.connect_realize(|view| view.watch_surface());
    view.connect_unrealize(|view| {
      if let Some((surface, handlers)) = view.imp().surface.take() {
        for handler in handlers {
          surface.disconnect(handler);
        }
      }
    });

    view
  }

  /// Follows the surface the view is on: CEF is told when its scale changes, and paints as
  /// often as the monitor it's on refreshes
  fn watch_surface(&self) {
    let Some(surface) = self.native().and_then(|native| native.surface()) else {
      return;
    };
    let weak = self.downgrade();
    let scale = surface.connect_scale_notify(move |_| {
      if let Some(host) = weak.upgrade().and_then(|view| view.host()) {
        host.notify_screen_info_changed();
        host.was_resized();
      }
    });
    let weak = self.downgrade();
    let monitor = surface.connect_enter_monitor(move |_, monitor| {
      if let Some(view) = weak.upgrade() {
        view.set_frame_rate(Some(monitor));
      }
    });
    self.imp().surface.replace(Some((surface, vec![scale, monitor])));
    self.set_frame_rate(None);
    if let Some(host) = self.host() {
      host.notify_screen_info_changed();
    }
  }

  /// Paints at the refresh rate of `monitor`, or of the one the view is on
  fn set_frame_rate(&self, monitor: Option<&gdk::Monitor>) {
    let Some(host) = self.host() else {
      return;
    };
    let monitor = monitor.cloned().or_else(|| {
      let surface = self.native()?.surface()?;
      self.display().monitor_at_surface(&surface)
    });
    // In millihertz, 0 when the display server doesn't say
    let refresh = monitor.map_or(0, |monitor| monitor.refresh_rate());
    let rate = if refresh > 0 { (refresh as f64 / 1000.0).round() as i32 } else { 60 };
    host.set_windowless_frame_rate(rate.max(1));
  }

  pub(crate) fn set_host(&self, host: cef::BrowserHost, browser_id: i32, label: &str) {
    let imp = self.imp();
    imp.browser_id.set(browser_id);
    imp.label.replace(label.to_owned());
    imp.host.replace(Some(host));
    REGISTRY.with(|registry| {
      registry.borrow_mut().insert(browser_id, self.downgrade());
    });
    self.update_focus();
    if self.is_realized() {
      self.set_frame_rate(None);
    }
  }

  pub(super) fn host(&self) -> Option<cef::BrowserHost> {
    self.imp().host.borrow().clone()
  }

  /// The buttons held in the view, by bit `1 << button`, as in all views together
  fn set_pressed(&self, pressed: u32) {
    let before = self.imp().pressed.replace(pressed);
    PRESSED.fetch_and(!before, Ordering::Relaxed);
    PRESSED.fetch_or(pressed, Ordering::Relaxed);
  }

  pub(super) fn label(&self) -> String {
    self.imp().label.borrow().clone()
  }

  pub(super) fn dnd(&self) -> &drag::Dnd {
    &self.imp().dnd
  }

  pub(super) fn ime(&self) -> &ime::Ime {
    &self.imp().ime
  }

  /// Sets the webview's logical size, the size CEF lays the page out at
  pub(crate) fn set_size(&self, width: i32, height: i32) {
    if self.imp().size.replace((width, height)) != (width, height) {
      self.queue_resize();
    }
  }

  pub(crate) fn size(&self) -> (i32, i32) {
    self.imp().size.get()
  }

  pub(crate) fn set_regions(&self, regions: Regions) {
    self.imp().regions.replace(regions);
  }

  pub(super) fn scale(&self) -> f64 {
    self
      .native()
      .and_then(|native| native.surface())
      .map(|surface| surface.scale())
      .filter(|scale| *scale > 0.0)
      .unwrap_or_else(|| self.scale_factor().max(1) as f64)
  }

  pub(crate) fn update_focus(&self) {
    let Some(host) = self.host() else {
      return;
    };
    let active = self
      .root()
      .and_downcast::<gtk::Window>()
      .is_some_and(|window| window.is_active());
    // The page keeps focus while its context menu has the keyboard, which the window doesn't
    // then, as in Chromium. Losing it would take the menu down
    let menu_open = std::iter::successors(self.first_child(), |child| child.next_sibling())
      .any(|child| child.is::<gtk::Popover>() && child.is_visible());
    let focused = self.imp().focus_within.get() && active || menu_open;
    ime::set_focus(self, focused);
    host.set_focus(focused as i32);
  }

  /// Takes the keyboard for the view, whose browser was given the focus or took it. Not from
  /// a popup that has it, a child window or a menu: GTK grabs the keyboard for one while
  /// it's shown, and the browser may only say it got the focus once one is
  pub(crate) fn take_keyboard(&self) {
    if self.is_focus() {
      return;
    }
    let popup = self
      .root()
      .and_then(|root| root.focus())
      // Shown: a child window asked to hide has its views hidden before it is
      .filter(|focus| focus.is_mapped())
      .and_then(|focus| focus.ancestor(gtk::Popover::static_type()))
      .and_downcast::<gtk::Popover>()
      .filter(|popup| popup.is_autohide());
    if popup.is_none_or(|popup| self.is_ancestor(&popup)) {
      self.grab_focus();
    }
  }

  /// Tells the page the pointer is off it, unless a button pressed in it is still held,
  /// when the page keeps getting the pointer until the button goes up
  fn pointer_left(&self) {
    if self.imp().pressed.get() == 0
      && let Some(host) = self.host()
    {
      host.send_mouse_move_event(Some(&mouse_event(-1.0, -1.0, 0)), 1);
    }
  }

  /// Where a point of the event's surface is in this view
  fn to_view(&self, x: f64, y: f64) -> (f64, f64) {
    let Some(native) = self.native() else {
      return (x, y);
    };
    let (offset_x, offset_y) = native.surface_transform();
    let origin = self
      .compute_point(&native, &graphene::Point::new(0.0, 0.0))
      .unwrap_or_else(|| graphene::Point::new(0.0, 0.0));
    (
      x - offset_x - origin.x() as f64,
      y - offset_y - origin.y() as f64,
    )
  }

  fn handle_event(&self, event: &gdk::Event) -> glib::Propagation {
    let Some(host) = self.host() else {
      return glib::Propagation::Proceed;
    };
    let modifiers = modifiers(event.modifier_state());
    let position = event.position().map(|(x, y)| self.to_view(x, y));

    match event.event_type() {
      gdk::EventType::MotionNotify => {
        let (x, y) = position.unwrap_or_default();
        if self.move_window(x, y) {
          return glib::Propagation::Stop;
        }
        host.send_mouse_move_event(Some(&mouse_event(x, y, modifiers)), 0);
      }
      gdk::EventType::EnterNotify => {
        let (x, y) = position.unwrap_or_default();
        host.send_mouse_move_event(Some(&mouse_event(x, y, modifiers)), 0);
      }
      gdk::EventType::LeaveNotify => {
        // Still pressed: the page keeps getting the pointer until the button goes up
        if self.imp().pressed.get() == 0 {
          let (x, y) = position.unwrap_or_default();
          host.send_mouse_move_event(Some(&mouse_event(x, y, modifiers)), 1);
        }
      }
      gdk::EventType::ButtonPress => {
        let Some(event) = event.downcast_ref::<gdk::ButtonEvent>() else {
          return glib::Propagation::Proceed;
        };
        let (x, y) = position.unwrap_or_default();
        let button = event.button();
        if !self.has_focus() {
          self.grab_focus();
        }
        ime::reset(self);
        self.dnd().pressed_by(event.device());
        let count = self.click_count(button, event.time(), x, y);
        if button == 1 || button == 3 {
          if self.press_in_drag_region(event, x, y, count) {
            return glib::Propagation::Stop;
          }
        }
        match button {
          // Back and forward buttons go through history, as in browsers
          8 => {
            if let Some(browser) = host.browser() {
              browser.go_back();
            }
          }
          9 => {
            if let Some(browser) = host.browser() {
              browser.go_forward();
            }
          }
          _ => {
            if let Some(kind) = button_type(button) {
              self.set_pressed(self.imp().pressed.get() | (1 << button));
              host.send_mouse_click_event(Some(&mouse_event(x, y, modifiers)), kind, 0, count);
            }
          }
        }
      }
      gdk::EventType::ButtonRelease => {
        let Some(event) = event.downcast_ref::<gdk::ButtonEvent>() else {
          return glib::Propagation::Proceed;
        };
        let button = event.button();
        if self.imp().pending_move.take().is_some() {
          return glib::Propagation::Stop;
        }
        let imp = self.imp();
        if imp.pressed.get() & (1 << button) == 0 {
          return glib::Propagation::Stop;
        }
        self.set_pressed(imp.pressed.get() & !(1 << button));
        let (x, y) = position.unwrap_or_default();
        let count = imp.last_press.get().map_or(1, |press| press.count);
        if let Some(kind) = button_type(button) {
          host.send_mouse_click_event(Some(&mouse_event(x, y, modifiers)), kind, 1, count);
        }
      }
      gdk::EventType::Scroll => {
        let Some(event) = event.downcast_ref::<gdk::ScrollEvent>() else {
          return glib::Propagation::Proceed;
        };
        let (x, y) = position.unwrap_or_default();
        let (dx, dy) = match event.direction() {
          gdk::ScrollDirection::Up => (0.0, -1.0),
          gdk::ScrollDirection::Down => (0.0, 1.0),
          gdk::ScrollDirection::Left => (-1.0, 0.0),
          gdk::ScrollDirection::Right => (1.0, 0.0),
          _ => event.deltas(),
        };
        // A wheel's notch scrolls as far as it does in Chrome on Linux; a touchpad's deltas
        // are already in pixels
        let pixels = if event.unit() == gdk::ScrollUnit::Surface {
          1.0
        } else {
          WHEEL_PIXELS
        };
        if dx != 0.0 || dy != 0.0 {
          host.send_mouse_wheel_event(
            Some(&mouse_event(x, y, modifiers)),
            (-dx * pixels).round() as i32,
            (-dy * pixels).round() as i32,
          );
        }
      }
      gdk::EventType::TouchpadPinch => {
        let Some(event) = event.downcast_ref::<gdk::TouchpadEvent>() else {
          return glib::Propagation::Proceed;
        };
        let (x, y) = position.unwrap_or_default();
        let imp = self.imp();
        match event.gesture_phase() {
          gdk::TouchpadGesturePhase::Begin => imp.pinch_scale.set(1.0),
          gdk::TouchpadGesturePhase::Update => {
            // Pinching zooms as Ctrl and the wheel do, which is how Chrome hands pages it
            let scale = event.pinch_scale();
            let previous = imp.pinch_scale.replace(scale);
            if scale > 0.0 && previous > 0.0 {
              let delta = (scale / previous).ln() * 100.0;
              let modifiers = modifiers | cef_event_flags_t::EVENTFLAG_CONTROL_DOWN.0;
              host.send_mouse_wheel_event(Some(&mouse_event(x, y, modifiers)), 0, delta.round() as i32);
            }
          }
          _ => imp.pinch_scale.set(1.0),
        }
      }
      gdk::EventType::KeyPress | gdk::EventType::KeyRelease => {
        let Some(event) = event.downcast_ref::<gdk::KeyEvent>() else {
          return glib::Propagation::Proceed;
        };
        ime::key(self, &host, event);
      }
      _ => return glib::Propagation::Proceed,
    }
    glib::Propagation::Stop
  }

  /// Counts clicks within GTK's double-click time and distance of the last
  fn click_count(&self, button: u32, time: u32, x: f64, y: f64) -> i32 {
    let settings = gtk::Settings::default();
    let interval = settings.as_ref().map_or(400, |settings| settings.gtk_double_click_time()) as u32;
    let distance = settings.as_ref().map_or(5, |settings| settings.gtk_double_click_distance()) as f64;
    let imp = self.imp();
    let count = match imp.last_press.get() {
      Some(last)
        if last.button == button
          && time.wrapping_sub(last.time) <= interval
          && (x - last.x).abs() <= distance
          && (y - last.y).abs() <= distance =>
      {
        last.count + 1
      }
      _ => 1,
    };
    imp.last_press.set(Some(LastPress { button, time, x, y, count }));
    count
  }

  /// A press in a drag region moves the window once the pointer moves, maximizes it on a
  /// double-click and shows the window menu on a right-click, as a title bar does
  fn press_in_drag_region(&self, event: &gdk::ButtonEvent, x: f64, y: f64, count: i32) -> bool {
    let imp = self.imp();
    if !imp.regions.borrow().contains(x, y) {
      return false;
    }
    let Some(window) = self.root().and_downcast::<gtk::Window>() else {
      return false;
    };
    let button = event.button();
    if button == 3 {
      if let Some(toplevel) = window.surface().and_downcast::<gdk::Toplevel>() {
        toplevel.show_window_menu(event.clone());
      }
      return true;
    }
    if count == 2 {
      imp.pending_move.take();
      if window.is_resizable() {
        window.set_maximized(!window.is_maximized());
      }
      return true;
    }
    let (Some(device), Some((surface_x, surface_y))) = (event.device(), event.position()) else {
      return false;
    };
    imp.pending_move.replace(Some(PendingMove {
      device,
      button,
      x,
      y,
      surface_x,
      surface_y,
      time: event.time(),
    }));
    true
  }

  fn move_window(&self, x: f64, y: f64) -> bool {
    let imp = self.imp();
    let Some((start_x, start_y)) = imp.pending_move.borrow().as_ref().map(|pending| (pending.x, pending.y)) else {
      return false;
    };
    let threshold = gtk::Settings::default().map_or(8, |settings| settings.gtk_dnd_drag_threshold()) as f64;
    if (x - start_x).abs() < threshold && (y - start_y).abs() < threshold {
      return true;
    }
    let Some(pending) = imp.pending_move.take() else {
      return false;
    };
    if let Some(toplevel) = self
      .root()
      .and_downcast::<gtk::Window>()
      .and_then(|window| window.surface())
      .and_downcast::<gdk::Toplevel>()
    {
      toplevel.begin_move(
        &pending.device,
        pending.button as i32,
        pending.surface_x,
        pending.surface_y,
        pending.time,
      );
    }
    true
  }

  /// Sends the page a key, with the text the input method says it types
  pub(super) fn send_key(&self, host: &cef::BrowserHost, event: &gdk::KeyEvent, text: ime::Text) {
    let keyval = event.keyval();
    let keycode = event.keycode();
    let state = event.modifier_state();
    let mut flags = modifiers(state);
    // Keys are named by where they are on a US keyboard when the layout's own doesn't say,
    // so shortcuts work in any layout, as in Chrome
    let base = self
      .display()
      .translate_key(keycode, gdk::ModifierType::empty(), event.layout() as i32)
      .map(|(key, ..)| key.into_glib())
      .unwrap_or(0);
    let windows_key_code = windows_key_code(base)
      .or_else(|| windows_key_code(keyval.into_glib()))
      .or_else(|| windows_key_code_from_evdev(keycode.saturating_sub(8)))
      .unwrap_or(0);
    let released = event.event_type() == gdk::EventType::KeyRelease;
    let windows_key_code = if released { windows_key_code } else { text.windows_key_code(windows_key_code) };
    if (0xffb0..=0xffb9).contains(&keyval.into_glib()) || (0xff80..=0xffbd).contains(&keyval.into_glib()) {
      flags |= cef_event_flags_t::EVENTFLAG_IS_KEY_PAD.0;
    }
    let character = if windows_key_code == 0x0D {
      '\r' as u32
    } else {
      keyval.to_unicode().map_or(0, |c| c as u32)
    };
    let character = text.character(u16::try_from(character).unwrap_or(0));
    let mut key = cef::KeyEvent {
      size: std::mem::size_of::<cef::sys::cef_key_event_t>(),
      type_: cef_key_event_type_t::KEYEVENT_RAWKEYDOWN.into(),
      modifiers: flags,
      windows_key_code,
      native_key_code: keycode as i32,
      is_system_key: (flags & cef_event_flags_t::EVENTFLAG_ALT_DOWN.0 != 0) as i32,
      character,
      unmodified_character: character,
      focus_on_editable_field: 0,
    };
    if released {
      key.type_ = cef_key_event_type_t::KEYEVENT_KEYUP.into();
      host.send_key_event(Some(&key));
      return;
    }
    host.send_key_event(Some(&key));
    // Typed text, unless the key is a shortcut
    let shortcut = state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SUPER_MASK)
      && !state.contains(gdk::ModifierType::ALT_MASK);
    if character != 0 && !shortcut && !(character < 0x20 && character != 0x0D && character != 0x09 && character != 0x08) {
      key.type_ = cef_key_event_type_t::KEYEVENT_CHAR.into();
      host.send_key_event(Some(&key));
    }
  }

  /// Starts the drag the page began. The button that began it is let go of somewhere GTK
  /// doesn't say, and the page hears of the drag's end instead
  fn start_drag(&self, data: &cef::DragData, allowed: cef::DragOperationsMask) -> bool {
    if !drag::start(self, data, allowed) {
      return false;
    }
    self.set_pressed(0);
    true
  }

  /// Starts a drag of the app's own (see `Webview::start_app_drag`). The page is let go of
  /// at once, away from all it shows, as the drag has the pointer from here
  pub(crate) fn start_app_drag(
    &self,
    icon: Option<crate::ClipShape>,
    hotspot: (f64, f64),
    on_event: Box<dyn Fn(crate::AppDragEvent)>,
  ) -> bool {
    let icon = icon.and_then(|icon| self.part(&icon));
    if !drag::start_app(self, icon, hotspot, on_event) {
      return false;
    }
    self.release_buttons();
    true
  }

  /// Lets the page go of the buttons held in it, away from all it shows, when something
  /// else has the pointer from here and they're let go of where GTK doesn't say
  fn release_buttons(&self) {
    let pressed = self.imp().pressed.get();
    self.set_pressed(0);
    if let Some(host) = self.host() {
      for button in [1, 2, 3].into_iter().filter(|button| pressed & (1 << button) != 0) {
        if let Some(kind) = button_type(button) {
          host.send_mouse_click_event(Some(&mouse_event(-1.0, -1.0, 0)), kind, 1, 1);
        }
      }
    }
  }

  /// What the view shows of `rect`, in logical pixels, as it last painted it
  fn part(&self, rect: &crate::ClipShape) -> Option<gdk::Paintable> {
    let (texture, scale) = self.imp().frame.borrow().clone()?;
    let snapshot = gtk::Snapshot::new();
    let bounds = graphene::Rect::new(0.0, 0.0, rect.width as f32, rect.height as f32);
    snapshot.push_clip(&bounds);
    snapshot.translate(&graphene::Point::new(-rect.x as f32, -rect.y as f32));
    snapshot.append_texture(
      &texture,
      &graphene::Rect::new(
        0.0,
        0.0,
        (texture.width() as f64 / scale) as f32,
        (texture.height() as f64 / scale) as f32,
      ),
    );
    snapshot.pop();
    snapshot.to_paintable(Some(&graphene::Size::new(rect.width as f32, rect.height as f32)))
  }

  fn paint(&self, popup: bool, texture: gdk::Texture, scale: f64) {
    let imp = self.imp();
    if popup {
      imp.popup.replace(Some((texture, scale)));
    } else {
      imp.frame.replace(Some((texture, scale)));
    }
    self.queue_draw();
  }

  fn show_popup(&self, show: bool) {
    let imp = self.imp();
    if !show {
      imp.popup_rect.set(None);
      imp.popup.replace(None);
      self.queue_draw();
    }
  }

  pub(crate) fn set_clip(&self, clip: Option<crate::ViewClip>) {
    self.imp().clip.replace(clip);
    self.queue_draw();
  }

  fn set_popup_rect(&self, rect: [i32; 4]) {
    self.imp().popup_rect.set(Some(rect));
    self.queue_draw();
  }

  pub(crate) fn set_cursor_type(&self, kind: cef::CursorType, info: Option<&cef::CursorInfo>) {
    use cef::sys::cef_cursor_type_t as C;
    let kind: C = kind.into();
    if kind == C::CT_CUSTOM
      && let Some(info) = info
      && !info.buffer.is_null()
      && info.size.width > 0
      && info.size.height > 0
    {
      let (width, height) = (info.size.width, info.size.height);
      // SAFETY: CEF documents the buffer as width * height BGRA pixels
      let pixels = unsafe {
        std::slice::from_raw_parts(info.buffer as *const u8, (width * height * 4) as usize)
      };
      let texture = gdk::MemoryTexture::new(
        width,
        height,
        gdk::MemoryFormat::B8g8r8a8Premultiplied,
        &glib::Bytes::from(pixels),
        (width * 4) as usize,
      );
      let scale = (info.image_scale_factor as f64).max(1.0);
      let cursor = gdk::Cursor::from_texture(
        &texture,
        (info.hotspot.x as f64 / scale) as i32,
        (info.hotspot.y as f64 / scale) as i32,
        None,
      );
      self.set_cursor(Some(&cursor));
      return;
    }
    self.set_cursor_from_name(Some(cursor_name(kind)));
  }

  /// CEF's handler drawing into and asking about this view
  pub(crate) fn render_handler(&self) -> cef::RenderHandler {
    render::ViewRenderHandler::new(ViewRef(Arc::new(glib::thread_guard::ThreadGuard::new(
      self.downgrade(),
    ))))
  }

  /// Shows CEF's cursors for the page over this view
  pub(crate) fn cursor_handler(&self) -> Arc<crate::CursorHandler> {
    let view = ViewRef(Arc::new(glib::thread_guard::ThreadGuard::new(self.downgrade())));
    Arc::new(move |kind, info| {
      if let Some(view) = view.get() {
        view.set_cursor_type(kind, info);
      }
    })
  }
}

/// How far a wheel's notch scrolls, in pixels, in Chrome on Linux
const WHEEL_PIXELS: f64 = 53.0;

pub(super) fn mouse_event(x: f64, y: f64, modifiers: u32) -> cef::MouseEvent {
  cef::MouseEvent {
    x: x.floor() as i32,
    y: y.floor() as i32,
    modifiers,
  }
}

fn button_type(button: u32) -> Option<cef::MouseButtonType> {
  match button {
    1 => Some(cef::MouseButtonType::LEFT),
    2 => Some(cef::MouseButtonType::MIDDLE),
    3 => Some(cef::MouseButtonType::RIGHT),
    _ => None,
  }
}

fn modifiers(state: gdk::ModifierType) -> u32 {
  use gdk::ModifierType as M;
  let flags = [
    (M::SHIFT_MASK, cef_event_flags_t::EVENTFLAG_SHIFT_DOWN),
    (M::LOCK_MASK, cef_event_flags_t::EVENTFLAG_CAPS_LOCK_ON),
    (M::CONTROL_MASK, cef_event_flags_t::EVENTFLAG_CONTROL_DOWN),
    (M::ALT_MASK, cef_event_flags_t::EVENTFLAG_ALT_DOWN),
    (M::SUPER_MASK, cef_event_flags_t::EVENTFLAG_COMMAND_DOWN),
    (M::BUTTON1_MASK, cef_event_flags_t::EVENTFLAG_LEFT_MOUSE_BUTTON),
    (M::BUTTON2_MASK, cef_event_flags_t::EVENTFLAG_MIDDLE_MOUSE_BUTTON),
    (M::BUTTON3_MASK, cef_event_flags_t::EVENTFLAG_RIGHT_MOUSE_BUTTON),
  ];
  flags
    .iter()
    .filter(|(mask, _)| state.contains(*mask))
    .fold(0, |all, (_, flag)| all | flag.0)
}

fn cursor_name(kind: cef::sys::cef_cursor_type_t) -> &'static str {
  use cef::sys::cef_cursor_type_t as C;
  match kind {
    C::CT_CROSS => "crosshair",
    C::CT_HAND => "pointer",
    C::CT_IBEAM => "text",
    C::CT_WAIT => "wait",
    C::CT_HELP => "help",
    C::CT_EASTRESIZE => "e-resize",
    C::CT_NORTHRESIZE => "n-resize",
    C::CT_NORTHEASTRESIZE => "ne-resize",
    C::CT_NORTHWESTRESIZE => "nw-resize",
    C::CT_SOUTHRESIZE => "s-resize",
    C::CT_SOUTHEASTRESIZE => "se-resize",
    C::CT_SOUTHWESTRESIZE => "sw-resize",
    C::CT_WESTRESIZE => "w-resize",
    C::CT_NORTHSOUTHRESIZE => "ns-resize",
    C::CT_EASTWESTRESIZE => "ew-resize",
    C::CT_NORTHEASTSOUTHWESTRESIZE => "nesw-resize",
    C::CT_NORTHWESTSOUTHEASTRESIZE => "nwse-resize",
    C::CT_COLUMNRESIZE => "col-resize",
    C::CT_ROWRESIZE => "row-resize",
    C::CT_MIDDLEPANNING
    | C::CT_EASTPANNING
    | C::CT_NORTHPANNING
    | C::CT_NORTHEASTPANNING
    | C::CT_NORTHWESTPANNING
    | C::CT_SOUTHPANNING
    | C::CT_SOUTHEASTPANNING
    | C::CT_SOUTHWESTPANNING
    | C::CT_WESTPANNING
    | C::CT_MIDDLE_PANNING_VERTICAL
    | C::CT_MIDDLE_PANNING_HORIZONTAL => "all-scroll",
    C::CT_MOVE => "move",
    C::CT_VERTICALTEXT => "vertical-text",
    C::CT_CELL => "cell",
    C::CT_CONTEXTMENU => "context-menu",
    C::CT_ALIAS | C::CT_DND_LINK => "alias",
    C::CT_PROGRESS => "progress",
    C::CT_NODROP | C::CT_DND_NONE => "no-drop",
    C::CT_COPY | C::CT_DND_COPY => "copy",
    C::CT_NONE => "none",
    C::CT_NOTALLOWED => "not-allowed",
    C::CT_ZOOMIN => "zoom-in",
    C::CT_ZOOMOUT => "zoom-out",
    C::CT_GRAB | C::CT_DND_MOVE => "grab",
    C::CT_GRABBING => "grabbing",
    _ => "default",
  }
}

/// The Windows virtual key code Chromium names a key by, from an X keysym
fn windows_key_code(keysym: u32) -> Option<i32> {
  let code = match keysym {
    0x61..=0x7a => keysym - 0x20,
    0x41..=0x5a | 0x30..=0x39 => keysym,
    0x20 => 0x20,
    0x27 => 0xDE,
    0x2c => 0xBC,
    0x2d => 0xBD,
    0x2e => 0xBE,
    0x2f => 0xBF,
    0x3b => 0xBA,
    0x3d => 0xBB,
    0x5b => 0xDB,
    0x5c => 0xDC,
    0x5d => 0xDD,
    0x60 => 0xC0,
    0xff08 => 0x08,
    0xff09 | 0xfe20 => 0x09,
    0xff0d | 0xff8d => 0x0D,
    0xff13 => 0x13,
    0xff14 => 0x91,
    0xff1b => 0x1B,
    0xffff | 0xff9f => 0x2E,
    0xff50 | 0xff95 => 0x24,
    0xff51 | 0xff96 => 0x25,
    0xff52 | 0xff97 => 0x26,
    0xff53 | 0xff98 => 0x27,
    0xff54 | 0xff99 => 0x28,
    0xff55 | 0xff9a => 0x21,
    0xff56 | 0xff9b => 0x22,
    0xff57 | 0xff9c => 0x23,
    0xff9d => 0x0C,
    0xff63 | 0xff9e => 0x2D,
    0xff67 => 0x5D,
    0xff61 => 0x2C,
    0xff7f => 0x90,
    0xffb0..=0xffb9 => keysym - 0xffb0 + 0x60,
    0xffaa => 0x6A,
    0xffab => 0x6B,
    0xffac => 0x6C,
    0xffad => 0x6D,
    0xffae => 0x6E,
    0xffaf => 0x6F,
    0xffbe..=0xffd5 => keysym - 0xffbe + 0x70,
    0xffe1 | 0xffe2 => 0x10,
    0xffe3 | 0xffe4 => 0x11,
    0xffe5 => 0x14,
    0xffe9 | 0xffea => 0x12,
    0xffe7 | 0xffeb => 0x5B,
    0xffe8 | 0xffec => 0x5C,
    0xfe03 => 0xE1,
    _ => return None,
  };
  Some(code as i32)
}

/// The Windows virtual key code of the key at this place on a US keyboard
fn windows_key_code_from_evdev(code: u32) -> Option<i32> {
  const ROW: &[(u32, &[u8])] = &[
    (2, b"1234567890"),
    (16, b"QWERTYUIOP"),
    (30, b"ASDFGHJKL"),
    (44, b"ZXCVBNM"),
  ];
  for (start, keys) in ROW {
    if let Some(key) = code.checked_sub(*start).and_then(|index| keys.get(index as usize)) {
      return Some(*key as i32);
    }
  }
  let code = match code {
    12 => 0xBD,
    13 => 0xBB,
    26 => 0xDB,
    27 => 0xDD,
    39 => 0xBA,
    40 => 0xDE,
    41 => 0xC0,
    43 => 0xDC,
    51 => 0xBC,
    52 => 0xBE,
    53 => 0xBF,
    _ => return None,
  };
  Some(code)
}

mod render {
  use super::*;
  use cef::sys::cef_paint_element_type_t;
  use cef::*;

  wrap_render_handler! {
    pub(super) struct ViewRenderHandler {
      view: ViewRef,
    }

    impl RenderHandler {
      fn view_rect(&self, _browser: Option<&mut cef::Browser>, rect: Option<&mut cef::Rect>) {
        let Some(rect) = rect else {
          return;
        };
        let (width, height) = self.view.get().map_or((1, 1), |view| view.size());
        *rect = cef::Rect {
          x: 0,
          y: 0,
          width: width.max(1),
          height: height.max(1),
        };
      }

      fn screen_info(
        &self,
        _browser: Option<&mut cef::Browser>,
        screen_info: Option<&mut cef::ScreenInfo>,
      ) -> std::os::raw::c_int {
        let (Some(view), Some(info)) = (self.view.get(), screen_info) else {
          return 0;
        };
        info.device_scale_factor = view.scale() as f32;
        info.depth = 24;
        info.depth_per_component = 8;
        // The window's monitor, or the first one before the window is on one
        let display = view.display();
        let monitor = view
          .native()
          .and_then(|native| native.surface())
          .and_then(|surface| display.monitor_at_surface(&surface))
          .or_else(|| display.monitors().item(0).and_downcast::<gdk::Monitor>());
        let rect = monitor.map_or_else(
          || {
            let (width, height) = view.size();
            cef::Rect { x: 0, y: 0, width: width.max(1), height: height.max(1) }
          },
          |monitor| {
            let geometry = monitor.geometry();
            cef::Rect {
              x: geometry.x(),
              y: geometry.y(),
              width: geometry.width(),
              height: geometry.height(),
            }
          },
        );
        info.rect = rect.clone();
        info.available_rect = rect;
        1
      }

      fn screen_point(
        &self,
        _browser: Option<&mut cef::Browser>,
        view_x: std::os::raw::c_int,
        view_y: std::os::raw::c_int,
        screen_x: Option<&mut std::os::raw::c_int>,
        screen_y: Option<&mut std::os::raw::c_int>,
      ) -> std::os::raw::c_int {
        // Wayland doesn't say where windows are, so points are placed as if the window were at
        // the top left of its screen; popups are placed relative to the view anyway
        let (Some(screen_x), Some(screen_y)) = (screen_x, screen_y) else {
          return 0;
        };
        *screen_x = view_x;
        *screen_y = view_y;
        1
      }

      fn on_popup_show(&self, _browser: Option<&mut cef::Browser>, show: std::os::raw::c_int) {
        if let Some(view) = self.view.get() {
          view.show_popup(show != 0);
        }
      }

      fn on_popup_size(&self, _browser: Option<&mut cef::Browser>, rect: Option<&cef::Rect>) {
        if let (Some(view), Some(rect)) = (self.view.get(), rect) {
          view.set_popup_rect([rect.x, rect.y, rect.width, rect.height]);
        }
      }

      fn on_paint(
        &self,
        _browser: Option<&mut cef::Browser>,
        type_: cef::PaintElementType,
        _dirty_rects: Option<&[cef::Rect]>,
        buffer: *const u8,
        width: std::os::raw::c_int,
        height: std::os::raw::c_int,
      ) {
        let Some(view) = self.view.get() else {
          return;
        };
        if buffer.is_null() || width <= 0 || height <= 0 {
          return;
        }
        // SAFETY: CEF documents the buffer as width * height BGRA pixels, valid during the call
        let pixels = unsafe { std::slice::from_raw_parts(buffer, (width * height * 4) as usize) };
        let texture = gdk::MemoryTexture::new(
          width,
          height,
          gdk::MemoryFormat::B8g8r8a8Premultiplied,
          &glib::Bytes::from(pixels),
          (width * 4) as usize,
        );
        let popup = cef_paint_element_type_t::from(type_) == cef_paint_element_type_t::PET_POPUP;
        view.paint(popup, texture.upcast(), view.scale());
      }

      fn start_dragging(
        &self,
        _browser: Option<&mut cef::Browser>,
        drag_data: Option<&mut cef::DragData>,
        allowed_ops: cef::DragOperationsMask,
        _x: std::os::raw::c_int,
        _y: std::os::raw::c_int,
      ) -> std::os::raw::c_int {
        // A drag that didn't start is one CEF ends itself
        let (Some(view), Some(data)) = (self.view.get(), drag_data) else {
          return 0;
        };
        view.start_drag(data, allowed_ops) as std::os::raw::c_int
      }

      fn update_drag_cursor(&self, _browser: Option<&mut cef::Browser>, operation: cef::DragOperationsMask) {
        if let Some(view) = self.view.get() {
          drag::update_operation(&view, operation);
        }
      }

      fn on_ime_composition_range_changed(
        &self,
        _browser: Option<&mut cef::Browser>,
        _selected_range: Option<&cef::Range>,
        character_bounds: Option<&[cef::Rect]>,
      ) {
        if let (Some(view), Some(bounds)) = (self.view.get(), character_bounds) {
          ime::set_cursor(&view, bounds);
        }
      }
    }
  }
}
