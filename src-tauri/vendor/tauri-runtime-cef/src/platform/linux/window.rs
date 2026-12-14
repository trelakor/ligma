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

/// Where a window's webviews are: GTK widgets showing what CEF renders off screen, each at
/// its bounds, over the window's content area.
///
/// Hierarchy:
/// - GtkApplicationWindow, or the GtkPopover of a child window
///   - GtkBox
///     - menu
///     - GtkOverlay, the content area
///       - GtkDrawingArea, reporting the content area's size
///       - GtkFixed
///         - webview
///         - webview
///       - the window controls, at each end of the title bar, if shown
pub(crate) struct CefHost {
  default_vbox: gtk::Box,
  content: gtk::Overlay,
  area: gtk::Fixed,
  geometry: Rc<HostGeometry>,
  /// CSS provider currently backing this window's background color, kept so it can be removed
  /// from the display instead of accumulating one provider per `set_background_color` call.
  background_color_provider: RefCell<Option<gtk::CssProvider>>,
  id: usize,
}

/// Size of the content area, kept up to date as GTK lays the window out
#[derive(Default)]
struct HostGeometry {
  size: Cell<PhysicalSize<u32>>,
  /// Set when [`Self::size`] changed and the webviews have not been laid out against it yet.
  needs_relayout: Cell<bool>,
}

impl CefHost {
  pub(crate) fn new(window: &dyn winit::window::Window) -> Option<Self> {
    use gtk::prelude::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static IDS: AtomicUsize = AtomicUsize::new(0);

    // Not GTK's
    if window.gtk_window().is_none() && window.gtk_popover().is_none() {
      return None;
    }
    let default_vbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
    default_vbox.set_hexpand(true);
    default_vbox.set_vexpand(true);

    let content = gtk::Overlay::new();
    content.set_hexpand(true);
    content.set_vexpand(true);
    let sizer = gtk::DrawingArea::new();
    sizer.set_hexpand(true);
    sizer.set_vexpand(true);
    sizer.set_can_target(false);
    content.set_child(Some(&sizer));
    let area = gtk::Fixed::new();
    area.set_overflow(gtk::Overflow::Hidden);
    content.add_overlay(&area);

    default_vbox.append(&content);
    window.set_child(default_vbox.upcast_ref());

    let geometry = Rc::new(HostGeometry {
      size: Cell::new(window.surface_size()),
      needs_relayout: Cell::new(false),
    });
    let resize_geometry = geometry.clone();
    sizer.connect_resize(move |sizer, width, height| {
      let scale = sizer
        .native()
        .and_then(|native| native.surface())
        .map(|surface| surface.scale())
        .filter(|scale| *scale > 0.0)
        .unwrap_or(1.0);
      let size = PhysicalSize::new(
        (width as f64 * scale).round() as u32,
        (height as f64 * scale).round() as u32,
      );
      if resize_geometry.size.replace(size) != size {
        // The content area can change without the window being resized - a menu bar was
        // attached, hidden or shown - in which case winit emits no `SurfaceResized`
        resize_geometry.needs_relayout.set(true);
      }
    });

    Some(Self {
      default_vbox,
      content,
      area,
      geometry,
      background_color_provider: RefCell::new(None),
      id: IDS.fetch_add(1, Ordering::Relaxed),
    })
  }

  /// Shows the desktop's window controls at the ends of the title bar, the top of the content
  /// area. Only the buttons are shown, not the icon or menu the desktop may also put there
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
        let start = side == gtk::PackType::Start;
        move |width: f64| {
          let mut changed = insets.get();
          if start {
            changed.left = width;
          } else {
            changed.right = width;
          }
          // Told after the layout, which the app may be waiting on
          if insets.replace(changed) != changed {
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

    WINDOW_CONTROLS_STYLE.with(|style| {
      style.get_or_init(|| {
        let style = gtk::CssProvider::new();
        style.load_from_string(
          ".tauri-window-controls { background: none; box-shadow: none; border: none; min-height: 0; padding: 0 6px; }",
        );
        gtk::style_context_add_provider_for_display(
          &self.content.display(),
          &style,
          gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        style
      });
    });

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

  pub(crate) fn default_vbox(&self) -> gtk::Box {
    self.default_vbox.clone()
  }

  /// The container webviews are placed in, in logical pixels
  pub(crate) fn area(&self) -> &gtk::Fixed {
    &self.area
  }

  /// CSS class carrying this window's background color, unique per window, since the
  /// providers below are registered display-wide.
  fn background_color_class(&self) -> String {
    format!("tauri-cef-window-background-{}", self.id)
  }

  pub(crate) fn size(&self) -> PhysicalSize<u32> {
    self.geometry.size.get()
  }

  /// Whether the content area was resized by GTK since the webviews were last laid out.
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

impl Drop for CefHost {
  fn drop(&mut self) {
    if let Some(provider) = self.background_color_provider.borrow_mut().take() {
      gtk::style_context_remove_provider_for_display(
        &gtk::prelude::WidgetExt::display(&self.default_vbox),
        &provider,
      );
    }
  }
}

impl AppWindow {
  /// Webviews on Linux are drawn by GTK, so CEF has no native parent for them
  pub(crate) fn cef_host_handle(&self) -> cef::sys::cef_window_handle_t {
    0 as cef::sys::cef_window_handle_t
  }

  /// The window's X11 id, 0 when GTK isn't on X11, or for a child window, whose X11 window
  /// GDK places and stacks itself, unknown to the window manager
  pub(crate) fn xid(&self) -> c_ulong {
    if self.window.gtk_popover().is_some() {
      return 0;
    }
    window_xid(self.window.as_ref())
  }

  /// The widget the window is: its GTK window, or a child window's popover
  fn root(&self) -> Option<gtk::Widget> {
    use gtk::prelude::*;
    match self.window.gtk_window() {
      Some(window) => Some(window.upcast()),
      None => self.window.gtk_popover().map(|popover| popover.upcast()),
    }
  }

  /// Gives the keyboard a child window has while it's shown to its webview, and takes the
  /// pointer from the others, as menus do. GTK gives a popover's content the focus as it
  /// shows it, when the views are still hidden, as they are until their window is seen
  pub(crate) fn focus_child_window(&self) {
    use gtk::prelude::*;
    if self.window.gtk_popover().is_none() || !self.window.has_focus() || self.occluded {
      return;
    }
    if let Some(view) = self.children.first().map(|child| &child.view) {
      if !view.is_focus() {
        view.grab_focus();
      }
      super::view::release_pointer();
    }
  }

  /// Gives the keyboard back from a child window that's hiding or hidden: it's in its
  /// parent's GTK window, which has one focus for them both
  pub(crate) fn unfocus_child_window(&self) {
    if let Some(popover) = self.window.gtk_popover() {
      super::view::return_keyboard(&popover);
    }
  }

  pub(crate) fn raise_native(&self) {
    use gtk::prelude::*;
    let xid = self.xid();
    if xid != 0 {
      super::utils::activate_window(xid);
    } else if let Some(window) = self.window.gtk_window() {
      window.present();
    }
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

  pub(crate) fn set_enabled(&self, enabled: bool) {
    use gtk::prelude::*;

    if let Some(window) = self.root() {
      window.set_sensitive(enabled);
    }
  }

  pub(crate) fn is_enabled(&self) -> bool {
    use gtk::prelude::*;

    self
      .root()
      .map(|window| window.is_sensitive())
      .unwrap_or(true)
  }

  pub(crate) fn set_background_color(&self, color: Option<Color>) {
    use gtk::prelude::*;

    let Some(window) = self.root() else {
      return;
    };

    let display = gtk::prelude::WidgetExt::display(&window);
    let class = self.cef_host.background_color_class();
    // GTK draws a popover's background on its `contents` node, inside its frame
    let node = if window.is::<gtk::Popover>() { " > contents" } else { "" };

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
      ".{class}{node} {{ background-color: rgba({}, {}, {}, {:.3}); }}",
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

  /// X11 only: Wayland leaves taskbars to the compositor
  pub(crate) fn set_skip_taskbar(&self, skip: bool) {
    let xid = self.xid();
    if xid != 0 {
      set_wm_state(xid, skip, "_NET_WM_STATE_SKIP_TASKBAR", None);
    }
  }

  /// X11 only: Wayland leaves workspaces to the compositor
  pub(crate) fn set_visible_on_all_workspaces(&self, visible: bool) {
    let xid = self.xid();
    if xid != 0 {
      set_wm_state(xid, visible, "_NET_WM_STATE_STICKY", None);
    }
  }

  pub(crate) fn set_progress_bar(&self, state: ProgressBarState) {
    taskbar::set_progress_bar(state);
  }
}

thread_local! {
  /// Clears the title bar's look off the window controls' ends, which are over the page's
  static WINDOW_CONTROLS_STYLE: std::cell::OnceCell<gtk::CssProvider> = const { std::cell::OnceCell::new() };
}

/// A GTK decoration layout, `icon:minimize,maximize,close`, with only its buttons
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

fn window_xid(window: &dyn winit::window::Window) -> c_ulong {
  match window.window_handle().map(|handle| handle.as_raw()) {
    Ok(RawWindowHandle::Xlib(handle)) => handle.window as c_ulong,
    Ok(RawWindowHandle::Xcb(handle)) => handle.window.get() as c_ulong,
    _ => 0,
  }
}
