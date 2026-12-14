// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use cef::*;
use tauri_runtime::{UserEvent, webview::DetachedWebview};

use crate::{
  cef_impl::client::TauriCefBrowserClient, runtime::CefRuntime, webview::CefWebviewDispatcher,
};

const IPC_MESSAGE_NAME: &str = "tauri:ipc";
const IPC_POST_MESSAGE_FUNCTION: &str = "postMessage";

pub(crate) type IpcHandler<T> =
  dyn Fn(DetachedWebview<T, CefRuntime<T>>, http::Request<String>) + Send;

wrap_v8_handler! {
  struct IpcPostMessageV8Handler;

  impl V8Handler {
    fn execute(
      &self,
      name: Option<&CefString>,
      _object: Option<&mut V8Value>,
      arguments: Option<&[Option<V8Value>]>,
      retval: Option<&mut Option<V8Value>>,
      exception: Option<&mut CefString>,
    ) -> std::os::raw::c_int {
      let Some(name) = name else {
        return 0;
      };
      if name.to_string() != IPC_POST_MESSAGE_FUNCTION {
        return 0;
      }

      let Some(message) = arguments
        .filter(|arguments| arguments.len() == 1)
        .and_then(|arguments| arguments[0].as_ref())
        .filter(|argument| argument.is_string() != 0)
      else {
        if let Some(exception) = exception {
          *exception = CefString::from("window.ipc.postMessage expects a string argument");
        }
        return 1;
      };

      let Some(context) = v8_context_get_current_context() else {
        return 1;
      };
      let Some(frame) = context.frame() else {
        return 1;
      };

      let body = CefString::from(&message.string_value()).to_string();
      let url = CefString::from(&frame.url()).to_string();
      let mut process_message = process_message_create(Some(&CefString::from(IPC_MESSAGE_NAME)));
      if let Some(args) = process_message
        .as_ref()
        .and_then(ProcessMessage::argument_list)
      {
        args.set_string(0, Some(&CefString::from(url.as_str())));
        args.set_string(1, Some(&CefString::from(body.as_str())));
        frame.send_process_message(ProcessId::BROWSER, process_message.as_mut());
      }

      if let Some(retval) = retval {
        *retval = v8_value_create_undefined();
      }
      1
    }
  }
}

fn install_ipc_post_message(context: Option<&mut V8Context>) {
  let Some(window) = context.and_then(|context| context.global()) else {
    return;
  };
  let attributes = sys::cef_v8_propertyattribute_t(
    [
      sys::cef_v8_propertyattribute_t::V8_PROPERTY_ATTRIBUTE_READONLY,
      sys::cef_v8_propertyattribute_t::V8_PROPERTY_ATTRIBUTE_DONTENUM,
      sys::cef_v8_propertyattribute_t::V8_PROPERTY_ATTRIBUTE_DONTDELETE,
    ]
    .into_iter()
    .fold(0, |acc, attr| acc | attr.0),
  )
  .into();
  let Some(mut ipc) = v8_value_create_object(None, None) else {
    return;
  };
  let mut handler = IpcPostMessageV8Handler::new();
  let post_message_name = CefString::from(IPC_POST_MESSAGE_FUNCTION);
  let Some(mut post_message) =
    v8_value_create_function(Some(&post_message_name), Some(&mut handler))
  else {
    return;
  };
  ipc.set_value_bykey(
    Some(&post_message_name),
    Some(&mut post_message),
    attributes,
  );
  window.set_value_bykey(Some(&CefString::from("ipc")), Some(&mut ipc), attributes);
}

wrap_render_process_handler! {
  pub struct TauriRenderProcessHandler;

  impl RenderProcessHandler {
    fn on_context_created(
      &self,
      _browser: Option<&mut Browser>,
      _frame: Option<&mut Frame>,
      context: Option<&mut V8Context>,
    ) {
      #[cfg(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
      ))]
      clipboard::install(_frame.as_deref(), context.as_deref());
      install_ipc_post_message(context);
    }
  }
}

/// The renderer's side of the clipboard on Linux (see `platform::linux::clipboard`): pages
/// say when they copy, and the clipboard page sends back what it did
#[cfg(any(
  target_os = "linux",
  target_os = "dragonfly",
  target_os = "freebsd",
  target_os = "netbsd",
  target_os = "openbsd"
))]
mod clipboard {
  use cef::*;

  use crate::platform::linux::clipboard::{COPIED_MESSAGE, PAGE_URL, REPLY_MESSAGE};

  const COPIED_FUNCTION: &str = "__tauriClipboardCopied";
  const REPLY_FUNCTION: &str = "tauriClipboardReply";

  // Copies through the keyboard, menus and `execCommand` fire `copy` or `cut` and write the
  // clipboard once the event is done; the Clipboard API writes when its promise settles
  const HOOK: &str = r#"(() => {
  const copied = globalThis.__tauriClipboardCopied;
  delete globalThis.__tauriClipboardCopied;
  if (typeof copied !== "function") return;
  const later = () => setTimeout(copied, 0);
  addEventListener("copy", later, true);
  addEventListener("cut", later, true);
  // The Clipboard API is only there for secure pages, once Blink set the page up, after this
  let wrapped = false;
  const wrap = () => {
    const prototype = globalThis.Clipboard?.prototype;
    if (wrapped || !prototype) return;
    wrapped = true;
    for (const name of ["write", "writeText"]) {
      const original = prototype?.[name];
      if (typeof original !== "function") continue;
      Object.defineProperty(prototype, name, {
        configurable: true,
        writable: true,
        value: { [name](...args) {
          const result = Reflect.apply(original, this, args);
          result.then(copied, () => {});
          return result;
        } }[name],
      });
    }
  };
  queueMicrotask(wrap);
  setTimeout(wrap, 0);
})();"#;

  wrap_v8_handler! {
    struct ClipboardV8Handler;

    impl V8Handler {
      fn execute(
        &self,
        name: Option<&CefString>,
        _object: Option<&mut V8Value>,
        arguments: Option<&[Option<V8Value>]>,
        retval: Option<&mut Option<V8Value>>,
        _exception: Option<&mut CefString>,
      ) -> std::os::raw::c_int {
        let name = name.map(ToString::to_string).unwrap_or_default();
        let (message_name, argument) = match name.as_str() {
          COPIED_FUNCTION => (COPIED_MESSAGE, None),
          REPLY_FUNCTION => {
            let argument = arguments
              .and_then(|arguments| arguments.first())
              .and_then(Option::as_ref)
              .filter(|argument| argument.is_string() != 0)
              .map(|argument| CefString::from(&argument.string_value()).to_string());
            (REPLY_MESSAGE, Some(argument.unwrap_or_default()))
          }
          _ => return 0,
        };
        if let Some(frame) = v8_context_get_current_context().and_then(|context| context.frame()) {
          let mut message = process_message_create(Some(&CefString::from(message_name)));
          if let (Some(argument), Some(args)) =
            (&argument, message.as_ref().and_then(ProcessMessage::argument_list))
          {
            args.set_string(0, Some(&CefString::from(argument.as_str())));
          }
          frame.send_process_message(ProcessId::BROWSER, message.as_mut());
        }
        if let Some(retval) = retval {
          *retval = v8_value_create_undefined();
        }
        1
      }
    }
  }

  pub(super) fn install(frame: Option<&Frame>, context: Option<&V8Context>) {
    let (Some(frame), Some(context)) = (frame, context) else {
      return;
    };
    let Some(window) = context.global() else {
      return;
    };
    let url = CefString::from(&frame.url()).to_string();
    let is_clipboard_page = url == PAGE_URL;
    let name = if is_clipboard_page { REPLY_FUNCTION } else { COPIED_FUNCTION };
    let mut handler = ClipboardV8Handler::new();
    let name = CefString::from(name);
    let Some(mut function) = v8_value_create_function(Some(&name), Some(&mut handler)) else {
      return;
    };
    window.set_value_bykey(
      Some(&name),
      Some(&mut function),
      sys::cef_v8_propertyattribute_t::V8_PROPERTY_ATTRIBUTE_DONTENUM.into(),
    );
    if !is_clipboard_page {
      let mut retval = None;
      let mut exception = None;
      context.eval(Some(&CefString::from(HOOK)), None, 0, Some(&mut retval), Some(&mut exception));
    }
  }
}

pub(crate) fn on_process_message_received<T: UserEvent>(
  client: &TauriCefBrowserClient<T>,
  frame: Option<&mut Frame>,
  source_process: ProcessId,
  message: Option<&mut ProcessMessage>,
) -> std::os::raw::c_int {
  if source_process != ProcessId::RENDERER {
    return 0;
  }
  let Some(message) = message else {
    return 0;
  };
  let name = CefString::from(&message.name()).to_string();
  #[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
  ))]
  if name == crate::platform::linux::clipboard::COPIED_MESSAGE {
    crate::platform::linux::clipboard::page_copied();
    return 1;
  }
  if name != IPC_MESSAGE_NAME {
    return 0;
  }
  let Some(handler) = client.handlers.ipc_handler.as_ref() else {
    return 1;
  };
  let Some(args) = message.argument_list() else {
    return 1;
  };

  let mut url = CefString::from(&args.string(0)).to_string();
  if url.is_empty()
    && let Some(frame) = frame
  {
    url = CefString::from(&frame.url()).to_string();
  }
  let body = CefString::from(&args.string(1)).to_string();

  if let Ok(request) = http::Request::builder().uri(url).body(body) {
    handler(
      DetachedWebview {
        label: client.label.clone(),
        dispatcher: CefWebviewDispatcher {
          window_id: Arc::new(Mutex::new(client.window_id)),
          webview_id: client.webview_id,
          context: client.context.clone(),
        },
      },
      request,
    );
  }
  1
}
