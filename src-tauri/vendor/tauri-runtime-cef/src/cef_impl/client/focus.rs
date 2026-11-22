// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use cef::*;

wrap_focus_handler! {
  pub struct TauriCefFocusHandler;

  impl FocusHandler {
    /// On Linux the keyboard follows the browser that took focus, through
    /// `set_focus` or a click, into its X11 window (see
    /// `platform::linux::frame`). Elsewhere the browser's window takes it
    fn on_got_focus(&self, browser: Option<&mut Browser>) {
      #[cfg(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
      ))]
      if let Some(host) = browser.and_then(|browser| browser.host()) {
        let browser = host.window_handle() as crate::platform::linux::frame::Window;
        if browser != 0 {
          crate::platform::linux::frame::set_focused_browser(browser);
        }
      }
      #[cfg(not(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
      )))]
      let _ = browser;
    }
  }
}
