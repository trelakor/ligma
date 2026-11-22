// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

mod event_loop;
mod monitor;
mod taskbar;
mod utils;
pub(crate) mod view;
mod webview;
mod window;

pub(crate) use window::CefHost;

/// The display server GTK will open, which Chromium is told to use too: GTK picks Wayland
/// when there is one, unless `GDK_BACKEND` asks for another
pub(crate) fn display_server() -> &'static str {
  let requested = std::env::var("GDK_BACKEND").unwrap_or_default();
  for backend in requested.split(',').map(str::trim) {
    match backend {
      "wayland" if std::env::var_os("WAYLAND_DISPLAY").is_some() => return "wayland",
      "x11" if std::env::var_os("DISPLAY").is_some() => return "x11",
      "*" | "" => break,
      _ => {}
    }
  }
  if std::env::var_os("WAYLAND_DISPLAY").is_some() {
    "wayland"
  } else {
    "x11"
  }
}
