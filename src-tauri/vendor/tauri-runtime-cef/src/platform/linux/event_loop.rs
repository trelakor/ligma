// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use gtk::prelude::*;
use tauri_runtime::{Error, Result, dpi::PhysicalPosition};
use winit::event_loop::ActiveEventLoop;

use crate::platform::EventLoopExt;

use super::taskbar;

impl EventLoopExt for dyn ActiveEventLoop + '_ {
  fn set_badge_count(&self, count: Option<i64>, desktop_filename: Option<String>) {
    taskbar::set_badge_count(count, desktop_filename);
  }

  fn set_badge_label(&self, _label: Option<String>) {
    // Unsupported on Linux/BSD
  }

  /// Where the pointer is in the window it's over, as Wayland has no place on screen to
  /// give: from the top left of the window's content, in physical pixels
  fn cursor_position(&self) -> Result<PhysicalPosition<f64>> {
    let pointer = gtk::gdk::Display::default()
      .and_then(|display| display.default_seat())
      .and_then(|seat| seat.pointer())
      .ok_or(Error::FailedToGetCursorPosition)?;
    let (surface, x, y) = pointer.surface_at_position();
    let surface = surface.ok_or(Error::FailedToGetCursorPosition)?;
    let native = gtk::Native::for_surface(&surface).ok_or(Error::FailedToGetCursorPosition)?;
    // The surface takes in the frame's shadow too
    let (left, top) = native.surface_transform();
    let scale = surface.scale();
    Ok(PhysicalPosition::new((x - left) * scale, (y - top) * scale))
  }
}
