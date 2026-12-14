// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::{
  path::PathBuf,
  sync::{Arc, Mutex},
};

use cef::*;
use tauri_runtime::{
  UserEvent,
  dpi::PhysicalPosition,
  webview::InitializationScript,
  window::{DragDropEvent, WindowId},
};
use url::Url;

use crate::{
  macros::wrap_with_args,
  runtime::{Message, RuntimeContext},
};

const DRAG_DROP_BRIDGE_PATH: &str = "/__tauri_cef_drag_drop__";

const DRAG_DROP_INIT_SCRIPT: &str = r#"
(() => {
  if (window.__TAURI_CEF_DRAG_DROP__) {
    return;
  }

  Object.defineProperty(window, "__TAURI_CEF_DRAG_DROP__", {
    value: true,
    configurable: false,
  });

  const PATH = "/__tauri_cef_drag_drop__";
  let entered = false;

  const position = (event) => ({
    x: event.clientX * window.devicePixelRatio,
    y: event.clientY * window.devicePixelRatio,
  });

  const send = (type, event) => {
    const pos = position(event);
    const url = new URL(PATH, window.location.href);
    url.searchParams.set("payload", JSON.stringify({ type, x: pos.x, y: pos.y }));
    fetch(url.href, {
      method: "GET",
      cache: "no-store",
      credentials: "omit",
    }).catch(() => {});
  };

  const listen = (eventName, handler) => {
    window.addEventListener(eventName, handler, { capture: true });
  };

  listen("dragenter", (event) => {
    if (!entered) {
      entered = true;
      send("enter", event);
    }
  });

  listen("dragover", (event) => {
    if (!entered) {
      entered = true;
      send("enter", event);
    }
    send("over", event);
  });

  listen("drop", (event) => {
    if (!entered) {
      send("enter", event);
    }
    entered = false;
    send("drop", event);
  });

  listen("dragleave", (event) => {
    const x = event.clientX;
    const y = event.clientY;
    if (entered && (x <= 0 || y <= 0 || x >= window.innerWidth || y >= window.innerHeight)) {
      entered = false;
      send("leave", event);
    }
  });
})();
"#;

/// Tauri's drag regions as Chromium's own, for `on_draggable_regions_changed`
/// on Linux: `data-tauri-drag-region` as `app-region`, with the meaning
/// Tauri's `drag.js` gives its values. A bare or `"true"` region drags by
/// itself, not by what's in it, but for what clicks pass through
/// (`pointer-events: none`, with all between it and the region too), as a
/// click there is the region's; `"deep"` drags by everything in it but
/// clickable elements; `"false"` doesn't drag
#[cfg(any(
  target_os = "linux",
  target_os = "dragonfly",
  target_os = "freebsd",
  target_os = "netbsd",
  target_os = "openbsd"
))]
const DRAG_REGION_INIT_SCRIPT: &str = r#"
(function () {
  if (window.__TAURI_CEF_DRAG_REGIONS__) {
    return;
  }
  window.__TAURI_CEF_DRAG_REGIONS__ = true;
  const clickable = 'a, button, input, select, textarea, label, summary, [contenteditable]:not([contenteditable="false"]), [tabindex]:not([tabindex="-1"]), [role="button"], [role="link"], [role="menuitem"], [role="tab"], [role="checkbox"], [role="radio"], [role="switch"], [role="option"]';
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(`
    [data-tauri-drag-region] * { app-region: no-drag; }
    [data-tauri-drag-region="deep"] * { app-region: drag; }
    [data-tauri-drag-region="deep"] :where(${clickable}) { app-region: no-drag; }
    [data-tauri-drag-region="false"], [data-tauri-drag-region="false"] * { app-region: no-drag; }
    [data-tauri-drag-region] [data-tauri-drag-through] { app-region: drag; }
    [data-tauri-drag-region]:not([data-tauri-drag-region="false"]) { app-region: drag; }
  `);
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  // What clicks pass through, which computed styles alone tell
  const through = (element) => getComputedStyle(element).pointerEvents === "none";
  const mark = () => {
    for (const element of document.querySelectorAll("[data-tauri-drag-region] *")) {
      let all = through(element);
      for (let parent = element.parentElement; all && !parent.hasAttribute("data-tauri-drag-region"); parent = parent.parentElement) {
        all = through(parent);
      }
      if (all !== element.hasAttribute("data-tauri-drag-through")) {
        element.toggleAttribute("data-tauri-drag-through", all);
      }
    }
  };
  let queued = false;
  const queue = () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      mark();
    });
  };
  addEventListener("DOMContentLoaded", () => {
    mark();
    new MutationObserver(queue).observe(document.documentElement, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ["class", "style", "data-tauri-drag-region"],
    });
  });
})();
"#;

#[cfg(any(
  target_os = "linux",
  target_os = "dragonfly",
  target_os = "freebsd",
  target_os = "netbsd",
  target_os = "openbsd"
))]
pub(crate) fn drag_region_initialization_script() -> InitializationScript {
  InitializationScript {
    script: DRAG_REGION_INIT_SCRIPT.to_string(),
    for_main_frame_only: true,
  }
}

pub(crate) fn drag_drop_initialization_script() -> InitializationScript {
  InitializationScript {
    script: DRAG_DROP_INIT_SCRIPT.to_string(),
    for_main_frame_only: false,
  }
}

#[derive(Default)]
pub(crate) struct DragDropState {
  pub(crate) paths: Option<Vec<PathBuf>>,
  pub(crate) native_entered: bool,
  pub(crate) entered: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DragDropEventTarget {
  Window,
  Webview,
}

#[derive(Clone, serde::Deserialize)]
pub(crate) struct DragDropScriptEvent {
  #[serde(rename = "type")]
  pub(crate) kind: String,
  pub(crate) x: f64,
  pub(crate) y: f64,
}

fn collect_drag_data_paths(drag_data: &mut DragData) -> Vec<PathBuf> {
  let mut paths = CefStringList::new();
  if drag_data.file_paths(Some(&mut paths)) != 0 {
    let paths = paths
      .into_iter()
      .filter(|path| !path.is_empty())
      .map(PathBuf::from)
      .collect::<Vec<_>>();

    if !paths.is_empty() {
      return paths;
    }
  }

  let file_name = CefStringUtf16::from(&drag_data.file_name()).to_string();
  if file_name.is_empty() {
    Vec::new()
  } else {
    vec![PathBuf::from(file_name)]
  }
}

wrap_drag_handler! {
  pub struct TauriCefDragHandler {
    drag_drop_state: Arc<Mutex<DragDropState>>,
    drag_drop_enabled: bool,
  }

  impl DragHandler {
    fn on_drag_enter(
      &self,
      _browser: Option<&mut Browser>,
      drag_data: Option<&mut DragData>,
      _mask: DragOperationsMask,
    ) -> ::std::os::raw::c_int {
      if !self.drag_drop_enabled {
        return 0;
      }
      let mut state = self.drag_drop_state.lock().unwrap();
      state.entered = false;
      state.paths = drag_data
        .map(collect_drag_data_paths)
        .filter(|paths| !paths.is_empty());
      state.native_entered = state.paths.is_some();

      // Let Chromium continue with the drag operation so the injected script can
      // report over/drop/leave with accurate viewport positions.
      0
    }

    /// The page's `app-region: drag` areas, which move the window on Linux,
    /// where the browser is an X11 child GTK sees no events of (see
    /// `platform::linux::frame`). Elsewhere the browser handles them itself
    fn on_draggable_regions_changed(
      &self,
      browser: Option<&mut Browser>,
      _frame: Option<&mut Frame>,
      regions: Option<&[DraggableRegion]>,
    ) {
      #[cfg(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
      ))]
      {
        let Some(host) = browser.and_then(|browser| browser.host()) else {
          return;
        };
        let browser = host.window_handle() as crate::platform::linux::frame::Window;
        if browser == 0 {
          return;
        }
        // Regions are in DIPs; X11 has one device scale factor for every display
        let scale = cef::display_get_primary()
          .map(|display| display.device_scale_factor() as f64)
          .filter(|scale| *scale > 0.0)
          .unwrap_or(1.0);
        let mut found = crate::platform::linux::frame::Regions::default();
        for region in regions.unwrap_or_default() {
          let bounds = &region.bounds;
          let rect = [bounds.x, bounds.y, bounds.width, bounds.height]
            .map(|value| (value as f64 * scale).round() as i32);
          if region.draggable != 0 {
            found.drag.push(rect);
          } else {
            found.no_drag.push(rect);
          }
        }
        crate::platform::linux::frame::set_draggable_regions(browser, found);
      }
      #[cfg(not(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
      )))]
      let _ = (browser, regions);
    }
  }
}

pub(crate) fn event_from_script_event(
  drag_drop_state: &Arc<Mutex<DragDropState>>,
  script_event: DragDropScriptEvent,
) -> Option<DragDropEvent> {
  let position = PhysicalPosition::new(script_event.x, script_event.y);
  let mut state = drag_drop_state.lock().unwrap();
  if !state.native_entered {
    return None;
  }

  match script_event.kind.as_str() {
    "enter" => {
      if state.entered {
        return None;
      }

      let paths = state.paths.clone()?;
      state.entered = true;
      Some(DragDropEvent::Enter { paths, position })
    }
    "over" => state.entered.then_some(DragDropEvent::Over { position }),
    "drop" => {
      let paths = state.entered.then(|| state.paths.take()).flatten();
      state.entered = false;
      state.native_entered = false;
      paths.map(|paths| DragDropEvent::Drop { paths, position })
    }
    "leave" => {
      state.native_entered = false;
      state.paths = None;

      if state.entered {
        state.entered = false;
        Some(DragDropEvent::Leave)
      } else {
        None
      }
    }
    _ => None,
  }
}

wrap_with_args! {
  wrap_resource_request_handler => WebDragDropResourceRequestHandlerArgs;

  pub(crate) struct WebDragDropResourceRequestHandler<T: UserEvent> {
    context: RuntimeContext<T>,
    window_id: WindowId,
    webview_id: u32,
    drag_drop_event_target: DragDropEventTarget,
    drag_drop_handler_enabled: bool,
    drag_drop_state: Arc<Mutex<DragDropState>>,
  }

  impl ResourceRequestHandler {
    fn on_before_resource_load(
      &self,
      _browser: Option<&mut Browser>,
      _frame: Option<&mut Frame>,
      request: Option<&mut Request>,
      _callback: Option<&mut Callback>,
    ) -> ReturnValue {
      if self.drag_drop_handler_enabled
        && let Some(request) = request
      {
        let url = CefString::from(&request.url()).to_string();
        if let Ok(url) = Url::parse(&url)
          && url.path() == DRAG_DROP_BRIDGE_PATH
        {
          if let Some(payload) = url
            .query_pairs()
            .find_map(|(key, value)| (key == "payload").then(|| value.into_owned()))
            && let Ok(event) = serde_json::from_str::<DragDropScriptEvent>(&payload)
          {
            let _ = self.context.send_message(Message::DragDropScriptEvent {
              window_id: self.window_id,
              webview_id: self.webview_id,
              target: self.drag_drop_event_target,
              drag_drop_state: self.drag_drop_state.clone(),
              event,
            });
          }

          return sys::cef_return_value_t::RV_CANCEL.into();
        }
      }

      sys::cef_return_value_t::RV_CONTINUE.into()
    }
  }
}
