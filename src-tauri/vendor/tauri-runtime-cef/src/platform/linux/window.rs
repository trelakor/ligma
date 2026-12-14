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
///     - GtkOverlay, the content area
///       - content GtkBox
///       - the window controls, at each end of the title bar, if shown
///   - CefX11Host, positioned over the content GtkBox, with the window controls cut out
///     - CEF webview
///     - CEF webview
///     - CEF webview
pub(crate) struct CefX11Host {
  default_vbox: gtk::Box,
  content: gtk::Overlay,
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
  /// The window controls' room at the left and right end of the title bar, and its height, in
  /// logical pixels: GTK draws them there, so the host leaves those corners out
  controls: Cell<(f64, f64, f64)>,
  scale: Cell<f64>,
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

    let content = gtk::Overlay::new();
    content.set_child(Some(&webview_area));
    default_vbox.append(&content);
    gtk_window.set_child(Some(&default_vbox));

    let parent_xid = window_xid(window);
    let initial_size = window.surface_size();
    let (xid, colormap) = create_cef_container(parent_xid, initial_size)?;

    let geometry = Rc::new(HostGeometry {
      size: Cell::new(initial_size),
      needs_relayout: Cell::new(false),
      controls: Cell::new((0.0, 0.0, 0.0)),
      scale: Cell::new(1.0),
    });

    if let Some(surface) = gtk_window.surface() {
      let gtk_window = gtk_window.clone();
      let layout_webview_area = webview_area.clone();
      let layout_geometry = geometry.clone();
      surface.connect_layout(move |surface, _, _| {
        let scale = surface.scale_factor().max(1) as f64;
        let size = set_cef_container_bounds(xid, &gtk_window, &layout_webview_area, scale);
        layout_geometry.scale.set(scale);
        cut_out_controls(xid, size, &layout_geometry);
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
      content,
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

  /// Shows the desktop's window controls at the ends of the title bar, the top of the content
  /// area. Only the buttons are shown, not the icon or menu the desktop may also put there.
  /// GTK draws them, so the host leaves their corners out, where the window's background shows
  pub(crate) fn show_window_controls(&self, overlay: crate::WindowControlsOverlay) {
    use gtk::prelude::*;

    let insets = Rc::new(Cell::new(crate::WindowControlsInsets::default()));
    let mut ends = Vec::new();
    for (side, halign) in [
      (gtk::PackType::Start, gtk::Align::Start),
      (gtk::PackType::End, gtk::Align::End),
    ] {
      let controls = gtk::WindowControls::new(side);
      controls.set_valign(gtk::Align::Center);
      // Desktops style the buttons of title bars, which this is
      let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
      bar.add_css_class("titlebar");
      bar.add_css_class("tauri-window-controls");
      bar.set_height_request(overlay.height.round() as i32);
      bar.append(&controls);
      // Sized as the controls are, so its size is theirs
      let measure = gtk::Overlay::new();
      measure.set_child(Some(&bar));
      let size = gtk::DrawingArea::new();
      size.set_can_target(false);
      measure.add_overlay(&size);
      measure.set_halign(halign);
      measure.set_valign(gtk::Align::Start);
      let report = {
        let insets = insets.clone();
        let on_insets = overlay.on_insets.clone();
        let geometry = self.geometry.clone();
        let xid = self.xid;
        let height = overlay.height;
        let start = side == gtk::PackType::Start;
        move |width: f64| {
          let mut changed = insets.get();
          if start {
            changed.left = width;
          } else {
            changed.right = width;
          }
          if insets.replace(changed) != changed {
            geometry.controls.set((changed.left, changed.right, height));
            cut_out_controls(xid, geometry.size.get(), &geometry);
            // Told after the layout, which the app may be waiting on
            let on_insets = on_insets.clone();
            gtk::glib::idle_add_local_once(move || on_insets(changed));
          }
        }
      };
      let resized = report.clone();
      size.connect_resize(move |_, width, _| resized(f64::from(width)));
      // An end with no buttons takes no room
      controls
        .bind_property("empty", &measure, "visible")
        .invert_boolean()
        .sync_create()
        .build();
      controls.connect_empty_notify(move |controls| {
        if controls.is_empty() {
          report(0.0);
        }
      });
      self.content.add_overlay(&measure);
      ends.push(controls);
    }

    let desktop_buttons = WINDOW_CONTROLS_STYLE.with(|style| {
      let (_, desktop) = style.get_or_init(|| {
        let display = self.content.display();
        let style = gtk::CssProvider::new();
        style.load_from_string(
          ".tauri-window-controls { background: none; box-shadow: none; border: none; min-height: 0; padding: 0 6px; }",
        );
        gtk::style_context_add_provider_for_display(&display, &style, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        // KDE draws its window decoration's buttons for GTK apps, as styles for buttons with GTK
        // 3's `titlebutton` class, which only a GTK 3 module of its loads
        let path = gtk::glib::user_config_dir().join("gtk-3.0/window_decorations.css");
        let desktop = path.is_file().then(|| {
          let desktop = gtk::CssProvider::new();
          desktop.load_from_path(&path);
          gtk::style_context_add_provider_for_display(&display, &desktop, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
          desktop
        });
        (style, desktop)
      });
      desktop.is_some()
    });
    if desktop_buttons {
      for controls in &ends {
        // GTK makes the buttons again when the layout or the window changes
        let buttons = controls.observe_children();
        let tag = |buttons: &gtk::gio::ListModel| {
          for button in buttons.iter::<gtk::glib::Object>().flatten() {
            if let Ok(button) = button.downcast::<gtk::Widget>() {
              button.add_css_class("titlebutton");
            }
          }
        };
        tag(&buttons);
        buttons.connect_items_changed(move |buttons, _, _, _| tag(buttons));
        // The model stops reporting once dropped
        controls.connect_destroy(move |_| {
          let _ = &buttons;
        });
      }
    }

    let Some(settings) = gtk::Settings::default() else {
      return;
    };
    let apply_layout = move |settings: &gtk::Settings| {
      let layout = buttons_only(&settings.gtk_decoration_layout().unwrap_or_default());
      for controls in &ends {
        controls.set_decoration_layout(Some(&layout));
      }
    };
    apply_layout(&settings);
    settings.connect_gtk_decoration_layout_notify(apply_layout);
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

thread_local! {
  /// Clears the title bar's look off the window controls' ends, so the window's background, the
  /// color the app gives its title bar, shows behind them, and KDE's buttons, if it drew them
  static WINDOW_CONTROLS_STYLE: std::cell::OnceCell<(gtk::CssProvider, Option<gtk::CssProvider>)> = const { std::cell::OnceCell::new() };
  static XFIXES: Option<x11_dl::xfixes::Xlib> = x11_dl::xfixes::Xlib::open().ok();
}

/// The window controls' buttons from a GTK decoration layout, such as `icon:minimize,close`
fn buttons_only(layout: &str) -> String {
  layout
    .split(':')
    .map(|side| {
      side
        .split(',')
        .filter(|button| matches!(*button, "minimize" | "maximize" | "close"))
        .collect::<Vec<_>>()
        .join(",")
    })
    .collect::<Vec<_>>()
    .join(":")
}

/// Shapes the host around the window controls' corners of the title bar, so GTK's controls
/// under it show and take the pointer there
fn cut_out_controls(xid: c_ulong, size: PhysicalSize<u32>, geometry: &HostGeometry) {
  use x11_dl::xlib::XRectangle;

  // ShapeBounding, from X11/extensions/shape.h
  const SHAPE_BOUNDING: i32 = 0;
  let (left, right, height) = geometry.controls.get();
  let scale = geometry.scale.get();
  let (left, right, height) = (
    (left * scale).round() as i32,
    (right * scale).round() as i32,
    (height * scale).round() as i32,
  );
  let (width, full) = (size.width as i32, size.height as i32);
  XFIXES.with(|xfixes| {
    let Some(xfixes) = xfixes else {
      return;
    };
    super::utils::with_x11((), |_, display| unsafe {
      if left == 0 && right == 0 {
        // Unshaped: all of it
        (xfixes.XFixesSetWindowShapeRegion)(display, xid, SHAPE_BOUNDING, 0, 0, 0);
        return;
      }
      let rect = |x: i32, y: i32, w: i32, h: i32| XRectangle {
        x: x as i16,
        y: y as i16,
        width: w.max(0) as u16,
        height: h.max(0) as u16,
      };
      let mut rects = [
        rect(left, 0, width - left - right, height),
        rect(0, height, width, full - height),
      ];
      let region = (xfixes.XFixesCreateRegion)(display, rects.as_mut_ptr(), rects.len() as i32);
      (xfixes.XFixesSetWindowShapeRegion)(display, xid, SHAPE_BOUNDING, 0, 0, region);
      (xfixes.XFixesDestroyRegion)(display, region);
    });
  });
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
  let x = (point.x() as f64 * scale_factor).round() as i32;
  let y = (point.y() as f64 * scale_factor).round() as i32;

  super::utils::with_x11((), |xlib, display| unsafe {
    (xlib.XMoveResizeWindow)(display, xid as _, x, y, width, height);
  });

  PhysicalSize::new(width, height)
}
