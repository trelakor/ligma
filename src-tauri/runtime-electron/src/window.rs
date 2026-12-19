//! Windows: Electron `BaseWindow`s, with their state kept here as Electron reports it, so the
//! getters answer at once

use std::fmt;

use serde::Serialize;
use serde_json::{Value, json};
use tauri_runtime::{
  Error, Icon, ProgressBarState, ResizeDirection, Result, UserAttentionType, UserEvent, WindowDispatch,
  dpi::{PhysicalPosition, PhysicalSize, PixelUnit, Position, Size},
  monitor::Monitor,
  webview::{DetachedWebview, PendingWebview},
  window::{
    CursorIcon, DetachedWindow, DetachedWindowWebview, PendingWindow, RawWindow, WindowBuilder, WindowBuilderBase, WindowId,
    WindowSizeConstraints,
  },
};
use tauri_utils::{
  Theme,
  config::{Color, WindowConfig},
};

use crate::{Context, ElectronRuntime, WindowRecord, WindowState};

/// What Electron builds a window with, in DIPs
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Options {
  width: f64,
  height: f64,
  x: Option<f64>,
  y: Option<f64>,
  center: bool,
  min_width: Option<f64>,
  min_height: Option<f64>,
  max_width: Option<f64>,
  max_height: Option<f64>,
  resizable: bool,
  maximizable: bool,
  minimizable: bool,
  closable: bool,
  focusable: bool,
  focus: bool,
  title: String,
  decorations: bool,
  transparent: bool,
  shadow: bool,
  always_on_top: bool,
  skip_taskbar: bool,
  visible: bool,
  maximized: bool,
  fullscreen: bool,
  background_color: Option<[u8; 4]>,
  icon_width: u32,
  icon_height: u32,
}

impl Default for Options {
  fn default() -> Self {
    Self {
      width: 800.0,
      height: 600.0,
      x: None,
      y: None,
      center: false,
      min_width: None,
      min_height: None,
      max_width: None,
      max_height: None,
      resizable: true,
      maximizable: true,
      minimizable: true,
      closable: true,
      focusable: true,
      focus: true,
      title: String::new(),
      decorations: true,
      transparent: false,
      shadow: true,
      always_on_top: false,
      skip_taskbar: false,
      visible: true,
      maximized: false,
      fullscreen: false,
      background_color: None,
      icon_width: 0,
      icon_height: 0,
    }
  }
}

/// The window builder
#[derive(Debug, Clone, Default)]
pub struct ElectronWindowBuilder {
  options: Options,
  constraints: WindowSizeConstraints,
  icon: Option<Vec<u8>>,
  theme: Option<Theme>,
}

impl WindowBuilderBase for ElectronWindowBuilder {}

/// Electron's raw bitmaps are BGRA
pub(crate) fn icon_bitmap(icon: &Icon<'_>) -> Vec<u8> {
  let mut bitmap = icon.rgba.to_vec();
  for pixel in bitmap.chunks_exact_mut(4) {
    pixel.swap(0, 2);
  }
  bitmap
}

pub(crate) fn color(color: Color) -> [u8; 4] {
  [color.0, color.1, color.2, color.3]
}

impl WindowBuilder for ElectronWindowBuilder {
  fn new() -> Self {
    Self::default()
  }

  fn with_config(config: &WindowConfig) -> Self {
    let mut builder = Self::new()
      .title(config.title.to_string())
      .inner_size(config.width, config.height)
      .resizable(config.resizable)
      .fullscreen(config.fullscreen)
      .focused(config.focus)
      .focusable(config.focusable)
      .visible(config.visible)
      .decorations(config.decorations)
      .maximized(config.maximized)
      .closable(config.closable)
      .maximizable(config.maximizable)
      .minimizable(config.minimizable)
      .skip_taskbar(config.skip_taskbar)
      .shadow(config.shadow)
      .always_on_top(config.always_on_top)
      .transparent(config.transparent)
      .theme(config.theme);
    builder.options.min_width = config.min_width;
    builder.options.min_height = config.min_height;
    builder.options.max_width = config.max_width;
    builder.options.max_height = config.max_height;
    if let Some(color) = config.background_color {
      builder = builder.background_color(color);
    }
    if let (Some(x), Some(y)) = (config.x, config.y) {
      builder = builder.position(x, y);
    }
    if config.center {
      builder = builder.center();
    }
    builder
  }

  fn center(mut self) -> Self {
    self.options.center = true;
    self
  }

  fn position(mut self, x: f64, y: f64) -> Self {
    self.options.x = Some(x);
    self.options.y = Some(y);
    self
  }

  fn inner_size(mut self, width: f64, height: f64) -> Self {
    self.options.width = width;
    self.options.height = height;
    self
  }

  fn min_inner_size(mut self, min_width: f64, min_height: f64) -> Self {
    self.options.min_width = Some(min_width);
    self.options.min_height = Some(min_height);
    self
  }

  fn max_inner_size(mut self, max_width: f64, max_height: f64) -> Self {
    self.options.max_width = Some(max_width);
    self.options.max_height = Some(max_height);
    self
  }

  fn inner_size_constraints(mut self, constraints: WindowSizeConstraints) -> Self {
    self.constraints = constraints;
    self
  }

  fn prevent_overflow(self) -> Self {
    self
  }

  fn prevent_overflow_with_margin(self, _margin: Size) -> Self {
    self
  }

  fn resizable(mut self, resizable: bool) -> Self {
    self.options.resizable = resizable;
    self
  }

  fn maximizable(mut self, maximizable: bool) -> Self {
    self.options.maximizable = maximizable;
    self
  }

  fn minimizable(mut self, minimizable: bool) -> Self {
    self.options.minimizable = minimizable;
    self
  }

  fn closable(mut self, closable: bool) -> Self {
    self.options.closable = closable;
    self
  }

  fn title<S: Into<String>>(mut self, title: S) -> Self {
    self.options.title = title.into();
    self
  }

  fn fullscreen(mut self, fullscreen: bool) -> Self {
    self.options.fullscreen = fullscreen;
    self
  }

  fn focused(mut self, focused: bool) -> Self {
    self.options.focus = focused;
    self
  }

  fn focusable(mut self, focusable: bool) -> Self {
    self.options.focusable = focusable;
    self
  }

  fn maximized(mut self, maximized: bool) -> Self {
    self.options.maximized = maximized;
    self
  }

  fn visible(mut self, visible: bool) -> Self {
    self.options.visible = visible;
    self
  }

  fn transparent(mut self, transparent: bool) -> Self {
    self.options.transparent = transparent;
    self
  }

  fn decorations(mut self, decorations: bool) -> Self {
    self.options.decorations = decorations;
    self
  }

  fn always_on_bottom(self, _always_on_bottom: bool) -> Self {
    self
  }

  fn always_on_top(mut self, always_on_top: bool) -> Self {
    self.options.always_on_top = always_on_top;
    self
  }

  fn visible_on_all_workspaces(self, _visible_on_all_workspaces: bool) -> Self {
    self
  }

  fn content_protected(self, _protected: bool) -> Self {
    self
  }

  fn icon(mut self, icon: Icon) -> Result<Self> {
    self.options.icon_width = icon.width;
    self.options.icon_height = icon.height;
    self.icon = Some(icon_bitmap(&icon));
    Ok(self)
  }

  fn skip_taskbar(mut self, skip: bool) -> Self {
    self.options.skip_taskbar = skip;
    self
  }

  fn background_color(mut self, color: Color) -> Self {
    self.options.background_color = Some(self::color(color));
    self
  }

  fn shadow(mut self, enable: bool) -> Self {
    self.options.shadow = enable;
    self
  }

  fn transient_for(self, _parent: *mut std::ffi::c_void) -> Self {
    self
  }

  fn no_redirection_bitmap(self, _enable: bool) -> Self {
    self
  }

  fn theme(mut self, theme: Option<Theme>) -> Self {
    self.theme = theme;
    self
  }

  fn has_icon(&self) -> bool {
    self.icon.is_some()
  }

  fn get_theme(&self) -> Option<Theme> {
    self.theme
  }

  fn window_classname<S: Into<String>>(self, _window_classname: S) -> Self {
    self
  }
}

pub(crate) fn parse_state(value: &Value) -> WindowState {
  let rect = |key: &str| -> [f64; 4] {
    let mut rect = [0.0; 4];
    if let Some(values) = value[key].as_array() {
      for (slot, value) in rect.iter_mut().zip(values) {
        *slot = value.as_f64().unwrap_or_default();
      }
    }
    rect
  };
  WindowState {
    content: rect("content"),
    outer: rect("outer"),
    scale: value["scale"].as_f64().unwrap_or(1.0),
    maximized: value["maximized"].as_bool().unwrap_or(false),
    minimized: value["minimized"].as_bool().unwrap_or(false),
    fullscreen: value["fullscreen"].as_bool().unwrap_or(false),
    focused: value["focused"].as_bool().unwrap_or(false),
    visible: value["visible"].as_bool().unwrap_or(false),
    title: value["title"].as_str().unwrap_or_default().to_owned(),
  }
}

fn logical_unit(unit: Option<PixelUnit>, scale: f64) -> Option<f64> {
  unit.map(|unit| unit.to_logical::<f64>(scale).0)
}

pub(crate) fn create_window<T: UserEvent>(
  context: &Context<T>,
  pending: PendingWindow<T, ElectronRuntime<T>>,
) -> Result<DetachedWindow<T, ElectronRuntime<T>>> {
  let id = context.next_id();
  let builder = pending.window_builder;
  let mut options = builder.options;
  let scale = context.primary_scale();
  let constraints = builder.constraints;
  options.min_width = logical_unit(constraints.min_width, scale).or(options.min_width);
  options.min_height = logical_unit(constraints.min_height, scale).or(options.min_height);
  options.max_width = logical_unit(constraints.max_width, scale).or(options.max_width);
  options.max_height = logical_unit(constraints.max_height, scale).or(options.max_height);
  let state = WindowState {
    content: [options.x.unwrap_or_default(), options.y.unwrap_or_default(), options.width, options.height],
    outer: [options.x.unwrap_or_default(), options.y.unwrap_or_default(), options.width, options.height],
    scale,
    visible: options.visible,
    title: options.title.clone(),
    ..Default::default()
  };
  context.windows.lock().unwrap().insert(
    id,
    WindowRecord {
      label: pending.label.clone(),
      state,
      decorated: options.decorations,
      resizable: options.resizable,
      maximizable: options.maximizable,
      minimizable: options.minimizable,
      closable: options.closable,
      always_on_top: options.always_on_top,
      enabled: true,
      theme: builder.theme,
    },
  );
  context.window_ids.lock().unwrap().insert(WindowId::from(id), id);
  context.host.send(&json!({ "op": "window-create", "id": id, "options": options }), builder.icon.as_deref().unwrap_or_default());
  let dispatcher = ElectronWindowDispatcher { context: context.clone(), id };
  let webview = match pending.webview {
    Some(webview) => {
      let use_https_scheme = webview.webview_attributes.use_https_scheme;
      let devtools = webview.webview_attributes.devtools;
      let webview = crate::webview::create_webview(context, WindowId::from(id), webview)?;
      Some(DetachedWindowWebview { webview, use_https_scheme, devtools })
    }
    None => None,
  };
  Ok(DetachedWindow { id: WindowId::from(id), label: pending.label, dispatcher, webview })
}

/// Sends a window its commands
pub struct ElectronWindowDispatcher<T: UserEvent> {
  pub(crate) context: Context<T>,
  pub(crate) id: u32,
}

impl<T: UserEvent> Clone for ElectronWindowDispatcher<T> {
  fn clone(&self) -> Self {
    Self { context: self.context.clone(), id: self.id }
  }
}

impl<T: UserEvent> fmt::Debug for ElectronWindowDispatcher<T> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("ElectronWindowDispatcher").field("id", &self.id).finish()
  }
}

impl<T: UserEvent> ElectronWindowDispatcher<T> {
  fn call(&self, method: &str, args: Value) -> Result<()> {
    self.context.send(json!({ "op": "window", "id": self.id, "method": method, "args": args }));
    Ok(())
  }

  fn record<R>(&self, f: impl FnOnce(&WindowRecord) -> R) -> Result<R> {
    self.context.windows.lock().unwrap().get(&self.id).map(f).ok_or(Error::WindowNotFound)
  }

  fn update(&self, f: impl FnOnce(&mut WindowRecord)) {
    if let Some(record) = self.context.windows.lock().unwrap().get_mut(&self.id) {
      f(record);
    }
  }

  fn scale(&self) -> f64 {
    self.context.window_scale(self.id)
  }

  fn current_display(&self) -> Option<Monitor> {
    let state = self.record(|record| record.state.clone()).ok()?;
    let (x, y) = (state.outer[0] + state.outer[2] / 2.0, state.outer[1] + state.outer[3] / 2.0);
    let displays = self.context.displays.lock().unwrap();
    displays.iter().find(|display| display.contains(x, y)).or(displays.iter().find(|display| display.primary)).map(|display| display.monitor())
  }
}

impl<T: UserEvent> WindowDispatch<T> for ElectronWindowDispatcher<T> {
  type Runtime = ElectronRuntime<T>;
  type WindowBuilder = ElectronWindowBuilder;

  fn run_on_main_thread<F: FnOnce() + Send + 'static>(&self, f: F) -> Result<()> {
    self.context.run_on_main_thread(f)
  }

  fn scale_factor(&self) -> Result<f64> {
    Ok(self.scale())
  }

  fn inner_position(&self) -> Result<PhysicalPosition<i32>> {
    self.record(|record| record.state.inner_position())
  }

  fn outer_position(&self) -> Result<PhysicalPosition<i32>> {
    self.record(|record| record.state.outer_position())
  }

  fn inner_size(&self) -> Result<PhysicalSize<u32>> {
    self.record(|record| record.state.inner_size())
  }

  fn outer_size(&self) -> Result<PhysicalSize<u32>> {
    self.record(|record| record.state.outer_size())
  }

  fn is_fullscreen(&self) -> Result<bool> {
    self.record(|record| record.state.fullscreen)
  }

  fn is_minimized(&self) -> Result<bool> {
    self.record(|record| record.state.minimized)
  }

  fn is_maximized(&self) -> Result<bool> {
    self.record(|record| record.state.maximized)
  }

  fn is_focused(&self) -> Result<bool> {
    self.record(|record| record.state.focused)
  }

  fn is_decorated(&self) -> Result<bool> {
    self.record(|record| record.decorated)
  }

  fn is_resizable(&self) -> Result<bool> {
    self.record(|record| record.resizable)
  }

  fn is_maximizable(&self) -> Result<bool> {
    self.record(|record| record.maximizable)
  }

  fn is_minimizable(&self) -> Result<bool> {
    self.record(|record| record.minimizable)
  }

  fn is_closable(&self) -> Result<bool> {
    self.record(|record| record.closable)
  }

  fn is_visible(&self) -> Result<bool> {
    self.record(|record| record.state.visible)
  }

  fn is_enabled(&self) -> Result<bool> {
    self.record(|record| record.enabled)
  }

  fn is_always_on_top(&self) -> Result<bool> {
    self.record(|record| record.always_on_top)
  }

  fn title(&self) -> Result<String> {
    self.record(|record| record.state.title.clone())
  }

  fn current_monitor(&self) -> Result<Option<Monitor>> {
    Ok(self.current_display())
  }

  fn primary_monitor(&self) -> Result<Option<Monitor>> {
    Ok(self.context.primary_monitor())
  }

  fn monitor_from_point(&self, x: f64, y: f64) -> Result<Option<Monitor>> {
    Ok(self.context.monitor_from_point(x, y))
  }

  fn available_monitors(&self) -> Result<Vec<Monitor>> {
    Ok(self.context.available_monitors())
  }

  fn gtk_window(&self) -> Result<*mut std::ffi::c_void> {
    Err(Error::RuntimeTypeMismatch("Electron windows aren't GTK windows".into()))
  }

  fn default_vbox(&self) -> Result<*mut std::ffi::c_void> {
    Err(Error::RuntimeTypeMismatch("Electron windows aren't GTK windows".into()))
  }

  fn window_handle(&self) -> std::result::Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
    Err(raw_window_handle::HandleError::NotSupported)
  }

  fn theme(&self) -> Result<Theme> {
    // Pages follow Chromium's one theme, so a window without a theme of its own has that
    Ok(self.record(|record| record.theme)?.unwrap_or_else(|| self.context.theme()))
  }

  fn center(&self) -> Result<()> {
    self.call("center", json!([]))
  }

  fn request_user_attention(&self, request_type: Option<UserAttentionType>) -> Result<()> {
    self.call("flashFrame", json!([request_type.is_some()]))
  }

  fn create_window<F: Fn(RawWindow) + Send + 'static>(
    &mut self,
    pending: PendingWindow<T, ElectronRuntime<T>>,
    _after_window_creation: Option<F>,
  ) -> Result<DetachedWindow<T, ElectronRuntime<T>>> {
    create_window(&self.context, pending)
  }

  fn create_webview(&mut self, pending: PendingWebview<T, ElectronRuntime<T>>) -> Result<DetachedWebview<T, ElectronRuntime<T>>> {
    crate::webview::create_webview(&self.context, WindowId::from(self.id), pending)
  }

  fn set_resizable(&self, resizable: bool) -> Result<()> {
    self.update(|record| record.resizable = resizable);
    self.call("setResizable", json!([resizable]))
  }

  fn set_enabled(&self, enabled: bool) -> Result<()> {
    self.update(|record| record.enabled = enabled);
    self.call("setEnabled", json!([enabled]))
  }

  fn set_maximizable(&self, maximizable: bool) -> Result<()> {
    self.update(|record| record.maximizable = maximizable);
    self.call("setMaximizable", json!([maximizable]))
  }

  fn set_minimizable(&self, minimizable: bool) -> Result<()> {
    self.update(|record| record.minimizable = minimizable);
    self.call("setMinimizable", json!([minimizable]))
  }

  fn set_closable(&self, closable: bool) -> Result<()> {
    self.update(|record| record.closable = closable);
    self.call("setClosable", json!([closable]))
  }

  fn set_title<S: Into<String>>(&self, title: S) -> Result<()> {
    let title = title.into();
    self.update(|record| record.state.title = title.clone());
    self.call("setTitle", json!([title]))
  }

  fn maximize(&self) -> Result<()> {
    self.call("maximize", json!([]))
  }

  fn unmaximize(&self) -> Result<()> {
    self.call("unmaximize", json!([]))
  }

  fn minimize(&self) -> Result<()> {
    self.call("minimize", json!([]))
  }

  fn unminimize(&self) -> Result<()> {
    self.call("restore", json!([]))
  }

  fn show(&self) -> Result<()> {
    self.update(|record| record.state.visible = true);
    self.call("show", json!([]))
  }

  fn hide(&self) -> Result<()> {
    self.update(|record| record.state.visible = false);
    self.call("hide", json!([]))
  }

  fn close(&self) -> Result<()> {
    self.call("close", json!([]))
  }

  fn destroy(&self) -> Result<()> {
    self.context.send(json!({ "op": "window-destroy", "id": self.id }));
    Ok(())
  }

  fn set_decorations(&self, decorations: bool) -> Result<()> {
    // Electron builds a window with or without its frame, for good
    if self.record(|record| record.decorated)? != decorations {
      log::warn!("tauri-runtime-electron: a window's decorations can't change after it's built");
    }
    Ok(())
  }

  fn set_shadow(&self, enable: bool) -> Result<()> {
    self.call("setHasShadow", json!([enable]))
  }

  fn set_always_on_bottom(&self, _always_on_bottom: bool) -> Result<()> {
    Ok(())
  }

  fn set_always_on_top(&self, always_on_top: bool) -> Result<()> {
    self.update(|record| record.always_on_top = always_on_top);
    self.call("setAlwaysOnTop", json!([always_on_top]))
  }

  fn set_visible_on_all_workspaces(&self, visible_on_all_workspaces: bool) -> Result<()> {
    self.call("setVisibleOnAllWorkspaces", json!([visible_on_all_workspaces]))
  }

  fn set_background_color(&self, color: Option<Color>) -> Result<()> {
    self.call("setBackgroundColor", json!([color.map(self::color)]))
  }

  fn set_content_protected(&self, protected: bool) -> Result<()> {
    self.call("setContentProtection", json!([protected]))
  }

  fn set_size(&self, size: Size) -> Result<()> {
    let size = size.to_logical::<f64>(self.scale());
    self.call("setContentSize", json!([size.width, size.height]))
  }

  fn set_min_size(&self, size: Option<Size>) -> Result<()> {
    let size = size.map(|size| size.to_logical::<f64>(self.scale()));
    self.call("setMinimumSize", json!([size.map_or(0.0, |size| size.width), size.map_or(0.0, |size| size.height)]))
  }

  fn set_max_size(&self, size: Option<Size>) -> Result<()> {
    let size = size.map(|size| size.to_logical::<f64>(self.scale()));
    self.call("setMaximumSize", json!([size.map_or(0.0, |size| size.width), size.map_or(0.0, |size| size.height)]))
  }

  fn set_size_constraints(&self, constraints: WindowSizeConstraints) -> Result<()> {
    let scale = self.scale();
    let unit = |unit: Option<PixelUnit>| logical_unit(unit, scale).unwrap_or(0.0);
    self.call("setMinimumSize", json!([unit(constraints.min_width), unit(constraints.min_height)]))?;
    self.call("setMaximumSize", json!([unit(constraints.max_width), unit(constraints.max_height)]))
  }

  fn set_position(&self, position: Position) -> Result<()> {
    let position = position.to_logical::<f64>(self.scale());
    self.call("setPosition", json!([position.x, position.y]))
  }

  fn set_fullscreen(&self, fullscreen: bool) -> Result<()> {
    self.call("setFullScreen", json!([fullscreen]))
  }

  fn set_fullscreen_on_monitor(&self, _position: PhysicalPosition<f64>) -> Result<()> {
    self.call("setFullScreen", json!([true]))
  }

  fn set_focus(&self) -> Result<()> {
    self.call("focus", json!([]))
  }

  fn set_focusable(&self, focusable: bool) -> Result<()> {
    self.call("setFocusable", json!([focusable]))
  }

  fn set_icon(&self, icon: Icon) -> Result<()> {
    let bitmap = icon_bitmap(&icon);
    self.context.host.send(&json!({ "op": "window", "id": self.id, "method": "setIcon", "args": [icon.width, icon.height] }), &bitmap);
    Ok(())
  }

  fn set_skip_taskbar(&self, skip: bool) -> Result<()> {
    self.call("setSkipTaskbar", json!([skip]))
  }

  fn set_cursor_grab(&self, _grab: bool) -> Result<()> {
    Ok(())
  }

  fn set_cursor_visible(&self, _visible: bool) -> Result<()> {
    Ok(())
  }

  fn set_cursor_icon(&self, _icon: CursorIcon) -> Result<()> {
    Ok(())
  }

  fn set_cursor_position<Pos: Into<Position>>(&self, _position: Pos) -> Result<()> {
    Ok(())
  }

  fn set_ignore_cursor_events(&self, ignore: bool) -> Result<()> {
    self.call("setIgnoreMouseEvents", json!([ignore]))
  }

  // Pages move and resize frameless windows through `app-region: drag`, as only Chromium's
  // own hit test can ask the compositor for it on Wayland
  fn start_dragging(&self) -> Result<()> {
    Ok(())
  }

  fn start_resize_dragging(&self, _direction: ResizeDirection) -> Result<()> {
    Ok(())
  }

  fn set_badge_count(&self, _count: Option<i64>, _desktop_filename: Option<String>) -> Result<()> {
    Ok(())
  }

  fn set_badge_label(&self, _label: Option<String>) -> Result<()> {
    Ok(())
  }

  fn set_overlay_icon(&self, _icon: Option<Icon>) -> Result<()> {
    Ok(())
  }

  fn set_progress_bar(&self, _progress_state: ProgressBarState) -> Result<()> {
    Ok(())
  }

  fn set_title_bar_style(&self, _style: tauri_utils::TitleBarStyle) -> Result<()> {
    Ok(())
  }

  fn set_traffic_light_position(&self, _position: Position) -> Result<()> {
    Ok(())
  }

  fn set_theme(&self, theme: Option<Theme>) -> Result<()> {
    self.update(|record| record.theme = theme);
    self.context.set_theme(theme);
    Ok(())
  }
}
