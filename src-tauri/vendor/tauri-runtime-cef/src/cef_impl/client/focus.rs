// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use cef::*;

wrap_focus_handler! {
  pub struct TauriCefFocusHandler;

  impl FocusHandler {
    /// On Linux the keyboard goes to the view of the browser that took focus, through
    /// `set_focus` or the page. Elsewhere the browser's window takes it
    fn on_got_focus(&self, browser: Option<&mut Browser>) {
      #[cfg(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
      ))]
      if let Some(view) = browser.and_then(|browser| crate::platform::linux::view::find(browser.identifier())) {
        use gtk::prelude::WidgetExt;
        if !view.has_focus() {
          view.grab_focus();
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
