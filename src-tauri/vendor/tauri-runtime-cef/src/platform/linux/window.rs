// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
  cell::{Cell, RefCell},
  os::raw::c_ulong,
  rc::Rc,
};
use tauri_runtime::ProgressBarState;
use tauri_runtime::dpi::PhysicalSize;
use tauri_utils::config::Color;
use winit::platform::gtk4::WindowExtGtk4;

use crate::window::AppWindow;

use super::{taskbar, utils::set_wm_state};

/// 24-bit X11 parent for CEF browser children.
///
/// GTK owns the toplevel layout and menu widgets, while CEF creates native X11
/// child windows. This host is kept sized to GTK's content box so CEF renders
/// below GTK UI instead of covering it. The host uses a 24-bit TrueColor visual
/// because CEF does not render correctly with the inherited GTK window visual on
/// all X11 setups.
///
/// Hierarchy:
/// - GtkApplicationWindow
///   - GtkBox
///     - menu
///     - content GtkBox
///   - CefX11Host, positioned over the content GtkBox
///     - CEF webview
///     - CEF webview
///     - CEF webview
pub(crate) struct CefX11Host {
  default_vbox: gtk::Box,
  xid: c_ulong,
  colormap: c_ulong,
  geometry: Rc<HostGeometry>,
  /// CSS provider currently backing this window's background color, kept so it can be removed
  /// from the display instead of accumulating one provider per `set_background_color` call.
  background_color_provider: RefCell<Option<gtk::CssProvider>>,
  /// Whether the host is mapped; created mapped, unmapped while it only hosts offscreen webviews.
  mapped: Cell<bool>,
}

/// Geometry of the X11 host, shared with the GTK `layout` handler that keeps it up to date.
#[derive(Default)]
struct HostGeometry {
  size: Cell<PhysicalSize<u32>>,
  /// Set when [`Self::size`] changed and the CEF children have not been laid out against it yet.
  needs_relayout: Cell<bool>,
}

impl CefX11Host {
  pub(crate) fn new(window: &dyn winit::window::Window) -> Option<Self> {
    use gtk::prelude::*;

    let gtk_window = window.gtk_window()?;
    let default_vbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
    default_vbox.set_hexpand(true);
    default_vbox.set_vexpand(true);

    let webview_area = gtk::Box::new(gtk::Orientation::Vertical, 0);
    webview_area.set_hexpand(true);
    webview_area.set_vexpand(true);

    default_vbox.append(&webview_area);
    gtk_window.set_child(Some(&default_vbox));

    let parent_xid = window_xid(window);
    let initial_size = window.surface_size();
    let (xid, colormap) = create_cef_container(parent_xid, initial_size)?;

    let geometry = Rc::new(HostGeometry {
      size: Cell::new(initial_size),
      needs_relayout: Cell::new(false),
    });

    if let Some(surface) = gtk_window.surface() {
      // The host's corners are rounded as GTK draws the window's, so once it has drawn them
      let corners_changed = Rc::new(Cell::new(true));
      {
        let gtk_window = gtk_window.clone();
        let geometry = geometry.clone();
        let corners_changed = corners_changed.clone();
        surface.frame_clock().connect_after_paint(move |_| {
          if corners_changed.replace(false) {
            round_corners(xid, &gtk_window, geometry.size.get());
          }
        });
      }
      // GTK drops the frame's shadow and rounded corners when the window is maximized or
      // tiled, which it can tell after the size
      if let Ok(toplevel) = surface.clone().downcast::<gtk::gdk::Toplevel>() {
        let gtk_window = gtk_window.clone();
        let webview_area = webview_area.clone();
        let corners_changed = corners_changed.clone();
        toplevel.connect_state_notify(move |surface| {
          let gtk_window = gtk_window.clone();
          let webview_area = webview_area.clone();
          let corners_changed = corners_changed.clone();
          let scale = surface.scale_factor().max(1) as f64;
          gtk::glib::idle_add_local_once(move || {
            set_cef_container_bounds(xid, &gtk_window, &webview_area, scale);
            corners_changed.set(true);
            gtk_window.queue_draw();
          });
        });
      }
      let gtk_window = gtk_window.clone();
      let layout_webview_area = webview_area.clone();
      let layout_geometry = geometry.clone();
      surface.connect_layout(move |surface, _, _| {
        let size = set_cef_container_bounds(
          xid,
          &gtk_window,
          &layout_webview_area,
          surface.scale_factor().max(1) as f64,
        );
        corners_changed.set(true);
        if layout_geometry.size.replace(size) != size {
          // The content area changed without the toplevel being resized - a menu bar was
          // attached, hidden or shown - so winit emits no `SurfaceResized` and the CEF children
          // would keep the bounds computed against the previous host size.
          layout_geometry.needs_relayout.set(true);
        }
      });
    }

    Some(Self {
      default_vbox,
      xid,
      colormap,
      geometry,
      background_color_provider: RefCell::new(None),
      mapped: Cell::new(true),
    })
  }

  pub(crate) fn default_vbox(&self) -> gtk::Box {
    self.default_vbox.clone()
  }

  /// CSS class carrying this window's background color. The X11 host id makes it unique per
  /// window, since the providers below are registered display-wide.
  fn background_color_class(&self) -> String {
    format!("tauri-cef-window-background-{}", self.xid)
  }

  pub(crate) fn set_visible(&self, visible: bool) {
    if self.mapped.replace(visible) == visible {
      return;
    }
    super::utils::with_cef_display((), |xlib, display| unsafe {
      if visible {
        (xlib.XMapWindow)(display, self.xid);
      } else {
        (xlib.XUnmapWindow)(display, self.xid);
      }
    });
  }

  pub(crate) fn size(&self) -> PhysicalSize<u32> {
    self.geometry.size.get()
  }

  /// Whether the host was resized by GTK since the last time the CEF children were laid out.
  pub(crate) fn take_needs_relayout(&self) -> bool {
    self.geometry.needs_relayout.replace(false)
  }

  fn take_background_color_provider(&self) -> Option<gtk::CssProvider> {
    self.background_color_provider.borrow_mut().take()
  }

  fn set_background_color_provider(&self, provider: gtk::CssProvider) {
    self.background_color_provider.replace(Some(provider));
  }
}

impl Drop for CefX11Host {
  fn drop(&mut self) {
    if let Some(provider) = self.background_color_provider.borrow_mut().take() {
      gtk::style_context_remove_provider_for_display(
        &gtk::prelude::WidgetExt::display(&self.default_vbox),
        &provider,
      );
    }

    super::utils::with_x11((), |xlib, display| unsafe {
      (xlib.XDestroyWindow)(display, self.xid);
      (xlib.XFreeColormap)(display, self.colormap);
    });
  }
}

impl AppWindow {
  pub(crate) fn cef_host_handle(&self) -> cef::sys::cef_window_handle_t {
    self.cef_host.xid as cef::sys::cef_window_handle_t
  }

  pub(crate) fn xid(&self) -> c_ulong {
    window_xid(self.window.as_ref())
  }

  /// Whether the window manager or GTK draws the window's frame, with its resize edges
  pub(crate) fn has_frame(&self) -> bool {
    self.window.is_decorated() || self.window.has_client_side_frame()
  }

  /// The cursors GTK shows on a window's edges, as X11 cursors for the frame's
  /// (see `frame::EDGES`). GTK loads them from the cursor theme and size the
  /// desktop set for it. GDK frees an X11 cursor with its `GdkCursor`, so these
  /// are kept for as long as the app runs
  pub(crate) fn resize_cursors(&self) -> [u32; 8] {
    use gtk::prelude::*;
    thread_local! {
      static CURSORS: std::cell::OnceCell<(Vec<gtk::gdk::Cursor>, [u32; 8])> = const { std::cell::OnceCell::new() };
    }
    let Some(display) = self
      .window
      .gtk_window()
      .map(|window| WidgetExt::display(&window))
      .and_then(|display| display.downcast::<gdk4_x11::X11Display>().ok())
    else {
      return [0; 8];
    };
    CURSORS.with(|cursors| {
      cursors
        .get_or_init(|| {
          let kept: Vec<gtk::gdk::Cursor> = super::frame::EDGES
            .iter()
            .filter_map(|(_, name)| gtk::gdk::Cursor::from_name(name, None))
            .collect();
          let mut ids = [0; 8];
          if kept.len() == ids.len() {
            for (id, cursor) in ids.iter_mut().zip(&kept) {
              *id = display.xcursor(cursor) as u32;
            }
          }
          // Made on GDK's own connection: they exist before the frame's uses them
          display.sync();
          (kept, ids)
        })
        .1
    })
  }

  pub(crate) fn raise_native(&self) {
    super::utils::activate_window(self.xid());
  }

  /// Applies the transient parent recorded by the window builder, if any.
  pub(crate) fn apply_transient_for(&self) {
    use gtk::prelude::GtkWindowExt;

    let Some(parent) = &self.attrs.transient_for else {
      return;
    };
    if let Some(window) = self.window.gtk_window() {
      window.set_transient_for(Some(parent));
    }
  }

  /// Note that this only covers the GTK widget tree: the CEF browsers are foreign X11 children
  /// that GTK does not dispatch events for, so the web contents stay interactive.
  pub(crate) fn set_enabled(&self, enabled: bool) {
    use gtk::prelude::*;

    if let Some(window) = self.window.gtk_window() {
      window.set_sensitive(enabled);
    }
  }

  pub(crate) fn is_enabled(&self) -> bool {
    use gtk::prelude::*;

    self
      .window
      .gtk_window()
      .map(|window| window.is_sensitive())
      .unwrap_or(true)
  }

  pub(crate) fn set_background_color(&self, color: Option<Color>) {
    use gtk::prelude::*;

    let Some(window) = self.window.gtk_window() else {
      return;
    };

    let display = gtk::prelude::WidgetExt::display(&window);
    let class = self.cef_host.background_color_class();

    // GTK has no way to replace a provider, so drop the one installed by the previous call -
    // otherwise every call leaves another provider registered on the display for good.
    if let Some(previous) = self.cef_host.take_background_color_provider() {
      gtk::style_context_remove_provider_for_display(&display, &previous);
    }

    let Some(color) = color else {
      window.remove_css_class(&class);
      return;
    };

    let provider = gtk::CssProvider::new();
    let css = format!(
      ".{class} {{ background-color: rgba({}, {}, {}, {:.3}); }}",
      color.0,
      color.1,
      color.2,
      f64::from(color.3) / 255.
    );
    provider.load_from_bytes(&gtk::glib::Bytes::from_owned(css));
    gtk::style_context_add_provider_for_display(
      &display,
      &provider,
      gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    window.add_css_class(&class);
    self.cef_host.set_background_color_provider(provider);
  }

  pub(crate) fn set_skip_taskbar(&self, skip: bool) {
    set_wm_state(self.xid(), skip, "_NET_WM_STATE_SKIP_TASKBAR", None);
  }

  pub(crate) fn set_visible_on_all_workspaces(&self, visible: bool) {
    set_wm_state(self.xid(), visible, "_NET_WM_STATE_STICKY", None);
  }

  pub(crate) fn set_progress_bar(&self, state: ProgressBarState) {
    taskbar::set_progress_bar(state);
  }
}

fn window_xid(window: &dyn winit::window::Window) -> c_ulong {
  let handle = window.window_handle().expect("failed to get window handle");
  match handle.as_raw() {
    RawWindowHandle::Xlib(handle) => handle.window as c_ulong,
    RawWindowHandle::Xcb(handle) => handle.window.get() as c_ulong,
    other => panic!("expected X11 window handle, got {other:?}"),
  }
}

fn create_cef_container(
  parent_xid: c_ulong,
  initial_size: PhysicalSize<u32>,
) -> Option<(c_ulong, c_ulong)> {
  use x11_dl::xlib::*;

  super::utils::with_x11(None, |xlib, display| unsafe {
    let screen = (xlib.XDefaultScreen)(display);
    let root = (xlib.XRootWindow)(display, screen);
    let mut visual_info: x11_dl::xlib::XVisualInfo = std::mem::zeroed();

    if (xlib.XMatchVisualInfo)(
      display,
      screen,
      24,
      x11_dl::xlib::TrueColor,
      &mut visual_info,
    ) == 0
    {
      return None;
    }

    let colormap = (xlib.XCreateColormap)(display, root, visual_info.visual, AllocNone);
    if colormap == 0 {
      return None;
    }

    let mut attrs: XSetWindowAttributes = std::mem::zeroed();
    attrs.event_mask = ExposureMask | StructureNotifyMask;
    attrs.colormap = colormap;
    attrs.border_pixel = 0;

    let xid = (xlib.XCreateWindow)(
      display,
      parent_xid as Window,
      0,
      0,
      initial_size.width,
      initial_size.height,
      0,
      visual_info.depth,
      InputOutput as _,
      visual_info.visual,
      CWEventMask | CWColormap | CWBorderPixel,
      &mut attrs,
    );
    if xid == 0 {
      (xlib.XFreeColormap)(display, colormap);
      return None;
    }

    (xlib.XMapWindow)(display, xid);
    Some((xid, colormap))
  })
}

/// Moves and resizes the X11 host over the GTK content area, returning its new size.
///
/// GTK4 widget geometry is in logical units while the X11 toplevel GDK creates is sized in device
/// pixels (logical * scale), so every value handed to `XMoveResizeWindow` must be scaled - without
/// it the host covers only 1/scale of the window on HiDPI screens.
fn set_cef_container_bounds(
  xid: c_ulong,
  gtk_window: &gtk::ApplicationWindow,
  webview_area: &gtk::Box,
  scale_factor: f64,
) -> PhysicalSize<u32> {
  use gtk::prelude::*;

  let width = (webview_area.width() as f64 * scale_factor).round() as u32;
  let height = (webview_area.height() as f64 * scale_factor).round() as u32;
  let point = gtk::graphene::Point::new(0.0, 0.0);
  let point = webview_area
    .compute_point(gtk_window, &point)
    .unwrap_or_else(|| gtk::graphene::Point::new(0.0, 0.0));
  // Inside the shadow GTK draws around the window when it draws its frame
  let (shadow_x, shadow_y) = gtk_window.surface_transform();
  let x = ((point.x() as f64 + shadow_x) * scale_factor).round() as i32;
  let y = ((point.y() as f64 + shadow_y) * scale_factor).round() as i32;

  super::utils::with_x11((), |xlib, display| unsafe {
    (xlib.XMoveResizeWindow)(display, xid as _, x, y, width, height);
  });

  PhysicalSize::new(width, height)
}

/// Rounds the host's corners as GTK rounds the window's when it draws its frame. The host
/// covers only what GTK draws fully opaque, so the window's own antialiased edge shows around
/// it, in the window's background color
fn round_corners(xid: c_ulong, gtk_window: &gtk::ApplicationWindow, size: PhysicalSize<u32>) {
  use gtk::prelude::*;
  use x11_dl::xlib::XRectangle;

  thread_local! {
    static XFIXES: Option<x11_dl::xfixes::Xlib> = x11_dl::xfixes::Xlib::open().ok();
  }
  let [top_left, top_right, bottom_left, bottom_right] =
    if gtk_window.is_decorated() && gtk_window.titlebar().is_some() {
      corner_insets(gtk_window)
    } else {
      Default::default()
    };
  let (width, height) = (size.width.min(i16::MAX as u32), size.height.min(i16::MAX as u32));
  let top = top_left.len().max(top_right.len()) as u32;
  let bottom = bottom_left.len().max(bottom_right.len()) as u32;
  let mut rects: Vec<XRectangle> = Vec::new();
  if top + bottom > 0 && top + bottom < height {
    let row = |y: u32, left: &[u32], right: &[u32], index: usize| {
      let left = left.get(index).copied().unwrap_or(0);
      let right = right.get(index).copied().unwrap_or(0);
      XRectangle {
        x: left as i16,
        y: y as i16,
        width: width.saturating_sub(left + right) as u16,
        height: 1,
      }
    };
    for index in 0..top {
      rects.push(row(index, &top_left, &top_right, index as usize));
    }
    rects.push(XRectangle { x: 0, y: top as i16, width: width as u16, height: (height - top - bottom) as u16 });
    for index in 0..bottom {
      rects.push(row(height - 1 - index, &bottom_left, &bottom_right, index as usize));
    }
  }
  XFIXES.with(|xfixes| {
    let Some(xfixes) = xfixes else {
      return;
    };
    super::utils::with_x11((), |_, display| unsafe {
      const SHAPE_BOUNDING: i32 = 0;
      if rects.is_empty() {
        (xfixes.XFixesSetWindowShapeRegion)(display, xid, SHAPE_BOUNDING, 0, 0, 0);
        return;
      }
      let region = (xfixes.XFixesCreateRegion)(display, rects.as_mut_ptr(), rects.len() as i32);
      (xfixes.XFixesSetWindowShapeRegion)(display, xid, SHAPE_BOUNDING, 0, 0, region);
      (xfixes.XFixesDestroyRegion)(display, region);
    });
  });
}

/// How far in from the side GTK draws each corner's rows fully opaque, in device pixels, from
/// the window's edge inwards, for the top left, top right, bottom left and bottom right corners.
/// Measured from the window GTK draws, as GTK has no way to ask for its radius, as Chromium
/// measures GTK's frame
fn corner_insets(gtk_window: &gtk::ApplicationWindow) -> [Vec<u32>; 4] {
  use gtk::prelude::*;

  // Wider than any theme rounds a window's corners
  const PATCH: f32 = 48.0;
  let Some(renderer) = gtk_window.native().and_then(|native| native.renderer()) else {
    return Default::default();
  };
  let (width, height) = (gtk_window.width() as f32, gtk_window.height() as f32);
  // The window as GTK draws it, without the shadow around it
  let paintable = gtk::WidgetPaintable::new(Some(gtk_window));
  let snapshot = gtk::Snapshot::new();
  paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
  let Some(node) = snapshot.to_node() else {
    return Default::default();
  };
  let scale = f64::from(gtk_window.scale_factor().max(1));
  let corner = |left: bool, upper: bool| {
    let x = if left { 0.0 } else { (width - PATCH).max(0.0) };
    let y = if upper { 0.0 } else { (height - PATCH).max(0.0) };
    let texture = renderer.render_texture(&node, Some(&gtk::graphene::Rect::new(x, y, PATCH, PATCH)));
    let (columns, rows) = (texture.width() as usize, texture.height() as usize);
    if columns == 0 || rows == 0 {
      return Vec::new();
    }
    let mut pixels = vec![0u8; columns * rows * 4];
    texture.download(&mut pixels, columns * 4);
    let opaque = |column: usize, row: usize| pixels[(row * columns + column) * 4 + 3] == 255;
    // The texture's pixels per device pixel
    let ratio = columns as f64 / (f64::from(PATCH) * scale);
    let mut insets = Vec::new();
    for device_row in 0..(f64::from(PATCH) * scale) as usize {
      let row = ((device_row as f64 * ratio) as usize).min(rows - 1);
      let row = if upper { row } else { rows - 1 - row };
      let clear = (0..columns)
        .map(|index| if left { index } else { columns - 1 - index })
        .take_while(|&column| !opaque(column, row))
        .count();
      if clear == 0 || clear == columns {
        break;
      }
      insets.push((clear as f64 / ratio).ceil() as u32);
    }
    insets
  };
  [corner(true, true), corner(false, true), corner(true, false), corner(false, false)]
}
