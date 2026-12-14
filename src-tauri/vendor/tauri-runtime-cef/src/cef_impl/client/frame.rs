// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::sync::Arc;

use cef::*;

use crate::{FrameEventHandler, FrameEventKind, frame::emit_frame_event};

wrap_frame_handler! {
  pub struct TauriCefFrameHandler {
    handler: Option<Arc<FrameEventHandler>>,
  }

  impl FrameHandler {
    fn on_frame_created(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>) {
      emit_frame_event(&self.handler, browser, frame, FrameEventKind::Created);
    }

    fn on_frame_attached(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, _reattached: ::std::os::raw::c_int) {
      emit_frame_event(&self.handler, browser, frame, FrameEventKind::Attached);
    }

    fn on_frame_detached(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>) {
      emit_frame_event(&self.handler, browser, frame, FrameEventKind::Detached);
    }

    fn on_frame_destroyed(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>) {
      emit_frame_event(&self.handler, browser, frame, FrameEventKind::Destroyed);
    }

    fn on_main_frame_changed(&self, browser: Option<&mut Browser>, old_frame: Option<&mut Frame>, new_frame: Option<&mut Frame>) {
      // Chromium carries focus over to a new page's widget only when the old one says it has
      // it, which windowless views never do
      #[cfg(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
      ))]
      if let (Some(browser), Some(_), Some(_)) = (browser.as_deref(), old_frame.as_deref(), new_frame.as_deref())
        && let Some(view) = crate::platform::linux::view::find(browser.identifier())
      {
        view.update_focus();
      }
      #[cfg(not(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
      )))]
      let _ = old_frame;
      emit_frame_event(&self.handler, browser, new_frame, FrameEventKind::MainFrameChanged);
    }
  }
}
