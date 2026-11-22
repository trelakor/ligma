// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use cef::ImplBrowserHost;
use gtk::prelude::*;
use tauri_runtime::dpi::{LogicalPosition, LogicalSize, Rect};
use tauri_utils::config::Color;

use crate::{webview::AppWebview, window::AppWindow};

impl AppWebview {
  pub(crate) fn native_parent_matches(&self, parent: &AppWindow) -> Option<bool> {
    Some(
      self
        .view
        .parent()
        .is_some_and(|area| &area == parent.cef_host.area().upcast_ref::<gtk::Widget>()),
    )
  }

  pub(crate) fn native_visible(&self) -> Option<bool> {
    Some(self.view.is_visible() && self.view.is_mapped())
  }

  pub(crate) fn set_background_color(&self, color: Option<Color>) {
    let _ = (self, color);
    // The page draws its own background; creation applies BrowserSettings
  }

  pub(crate) fn bounds(&self) -> Option<Rect> {
    if let Some(view) = &self.offscreen {
      return Some(view.bounds());
    }
    let area = self.view.parent()?.downcast::<gtk::Fixed>().ok()?;
    let (x, y) = area.child_position(&self.view);
    let (width, height) = self.view.size();
    let scale = self.scale();
    Some(Rect {
      position: LogicalPosition::new(x, y).to_physical::<i32>(scale).into(),
      size: LogicalSize::new(width as f64, height as f64)
        .to_physical::<u32>(scale)
        .into(),
    })
  }

  fn scale(&self) -> f64 {
    self
      .view
      .native()
      .and_then(|native| native.surface())
      .map(|surface| surface.scale())
      .filter(|scale| *scale > 0.0)
      .unwrap_or(1.0)
  }

  pub(crate) fn reparent(&self, parent: &AppWindow) {
    let (x, y) = self
      .view
      .parent()
      .and_then(|area| area.downcast::<gtk::Fixed>().ok())
      .map(|area| {
        let position = area.child_position(&self.view);
        area.remove(&self.view);
        position
      })
      .unwrap_or_default();
    parent.cef_host.area().put(&self.view, x, y);
    self.host.notify_screen_info_changed();
  }

  pub(crate) fn apply_visible(&self, visible: bool) {
    self.view.set_visible(visible);
  }

  pub(crate) fn apply_physical_bounds(&self, scale: f64, x: i32, y: i32, width: i32, height: i32) {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let (x, y) = (x as f64 / scale, y as f64 / scale);
    let (width, height) = (
      (width.max(1) as f64 / scale).round() as i32,
      (height.max(1) as f64 / scale).round() as i32,
    );
    if let Some(area) = self
      .view
      .parent()
      .and_then(|area| area.downcast::<gtk::Fixed>().ok())
    {
      area.move_(&self.view, x, y);
    }
    self.view.set_size(width, height);
  }
}
