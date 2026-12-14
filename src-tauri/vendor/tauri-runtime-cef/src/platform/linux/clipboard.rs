// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! The system clipboard on Linux. Chromium runs headless there, so its clipboard is one of
//! its own, in memory; GTK owns the system's. A hidden page that may read and write
//! Chromium's clipboard carries what's on it between the two: what a page copies is put on
//! GTK's clipboard, and what another app copies is put on Chromium's before a page can paste
//! it. Pages tell the runtime when they copy (see `cef_impl::ipc`), as Chromium says nothing

use std::{
  cell::{Cell, RefCell},
  collections::VecDeque,
  sync::{
    Arc, Mutex,
    atomic::{AtomicI32, Ordering},
  },
};

use base64::Engine as _;
use cef::*;
use gtk::{gdk, gio, glib, prelude::*};
use serde_json::{Value, json};

/// The message a page sends when it copied something
pub(crate) const COPIED_MESSAGE: &str = "tauri:clipboard-copied";
/// The message the clipboard page sends back once it did what it was asked
pub(crate) const REPLY_MESSAGE: &str = "tauri:clipboard-reply";
/// Where the clipboard page is, served to it alone
pub(crate) const PAGE_URL: &str = "http://clipboard.localhost/";
const PAGE_HOST: &str = "clipboard.localhost";

const BASE64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

// Reads with a paste event and writes with a copy event, whose data is what's on Chromium's
// clipboard, unsanitized and with every type a page set. Images can only be written through
// `navigator.clipboard`, which needs a secure context, as `localhost` is
const PAGE: &str = r#"<!doctype html>
<meta charset="utf-8">
<textarea id="target"></textarea>
<script>
const target = document.getElementById("target");
const reply = (value) => tauriClipboardReply(JSON.stringify(value));
const base64 = (buffer) => {
  const bytes = new Uint8Array(buffer);
  let text = "";
  for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(text);
};
const bytes = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
const withEvent = (type, handle) => {
  let handled = false;
  const listener = (event) => {
    event.preventDefault();
    event.stopImmediatePropagation();
    handled = true;
    handle(event.clipboardData);
  };
  document.addEventListener(type, listener, true);
  target.focus();
  document.execCommand(type);
  document.removeEventListener(type, listener, true);
  return handled;
};
window.tauriRead = () => {
  let strings = {};
  let files = [];
  if (!withEvent("paste", (data) => {
    for (const type of data.types) if (type !== "Files") strings[type] = data.getData(type);
    files = [...data.files].filter((file) => file.type.startsWith("image/"));
  })) return reply({ ok: false });
  Promise.all(files.map(async (file) => ({ type: file.type, data: base64(await file.arrayBuffer()) })))
    .then((images) => reply({ ok: true, strings, images }), () => reply({ ok: true, strings, images: [] }));
};
window.tauriWrite = async ({ strings, image }) => {
  if (image) {
    const items = { "image/png": new Blob([bytes(image)], { type: "image/png" }) };
    for (const type of ["text/plain", "text/html"]) if (type in strings) items[type] = new Blob([strings[type]], { type });
    try {
      await navigator.clipboard.write([new ClipboardItem(items)]);
      return reply({ ok: true });
    } catch {}
  }
  reply({ ok: withEvent("copy", (data) => {
    for (const [type, value] of Object.entries(strings)) data.setData(type, value);
  }) });
};
reply({ ready: true });
</script>
"#;

/// What to do with the clipboard, one at a time
enum Task {
  /// Put what's on Chromium's clipboard on GTK's
  Export,
  /// Put this, from GTK's clipboard, on Chromium's
  Import(Value),
}

#[derive(Default)]
struct Bridge {
  browser: Option<Browser>,
  ready: bool,
  /// A task the page is doing
  busy: bool,
  queue: VecDeque<Task>,
  closing: bool,
  /// What the clipboard last took from another app, so an unchanged one isn't taken again
  imported: u64,
  closed: Option<Box<dyn Fn()>>,
}

thread_local! {
  static STATE: RefCell<Bridge> = RefCell::new(Bridge::default());
  static WATCHING: Cell<bool> = const { Cell::new(false) };
}

/// The clipboard page's browser, for the requests only it may make, on CEF's IO thread
static BROWSER_ID: AtomicI32 = AtomicI32::new(0);

/// Starts carrying the clipboard, once the first page is made. `closed` is called once the
/// clipboard page closed, after [`close`]
pub(crate) fn start(closed: Box<dyn Fn()>) -> bool {
  if STATE.with(|state| state.borrow().browser.is_some() || state.borrow().closing) {
    return false;
  }
  let Some(context) = request_context_get_global_context() else {
    return false;
  };
  context.register_scheme_handler_factory(
    Some(&CefString::from("http")),
    Some(&CefString::from(PAGE_HOST)),
    Some(&mut PageSchemeHandlerFactory::new()),
  );
  let url = CefString::from(PAGE_URL);

  let mut settings = BrowserSettings {
    javascript_access_clipboard: State::ENABLED.into(),
    javascript_dom_paste: State::ENABLED.into(),
    windowless_frame_rate: 1,
    ..Default::default()
  };
  settings.background_color = 0;
  // Chromium lets a page read the clipboard only with the user's say: a click or key press
  // just before, or the clipboard permission, which only this page is given
  context.set_content_setting(
    Some(&url),
    Some(&url),
    sys::cef_content_setting_types_t::CEF_CONTENT_SETTING_TYPE_CLIPBOARD_READ_WRITE.into(),
    sys::cef_content_setting_values_t::CEF_CONTENT_SETTING_VALUE_ALLOW.into(),
  );
  let window_info = WindowInfo::default().set_as_windowless(0);
  let mut client = ClipboardClient::new();
  let Some(browser) = browser_host_create_browser_sync(
    Some(&window_info),
    Some(&mut client),
    None,
    Some(&settings),
    None,
    None,
  ) else {
    log::warn!("couldn't make the clipboard page");
    return false;
  };
  if let Some(host) = browser.host() {
    host.was_hidden(1);
  }
  // Loaded once it's known, so its requests can be told from other pages'
  BROWSER_ID.store(browser.identifier(), Ordering::Relaxed);
  if let Some(frame) = browser.main_frame() {
    frame.load_url(Some(&url));
  }
  STATE.with(|state| {
    let mut state = state.borrow_mut();
    state.browser = Some(browser);
    state.closed = Some(closed);
  });
  watch_system_clipboard();
  true
}

/// Whether the clipboard page is open, or closing
pub(crate) fn is_open() -> bool {
  STATE.with(|state| state.borrow().browser.is_some())
}

/// Closes the clipboard page, before CEF shuts down
pub(crate) fn close() {
  let host = STATE.with(|state| {
    let mut state = state.borrow_mut();
    if state.closing {
      return None;
    }
    state.closing = true;
    state.queue.clear();
    state.browser.as_ref().and_then(|browser| browser.host())
  });
  // It may close right away, before this returns
  if let Some(host) = host {
    host.close_browser(1);
  }
}

/// A page copied something: once it's on Chromium's clipboard, it goes on GTK's
pub(crate) fn page_copied() {
  push(Task::Export);
}

fn push(task: Task) {
  STATE.with(|state| {
    let mut state = state.borrow_mut();
    if state.closing || state.browser.is_none() {
      return;
    }
    // A later export reads what an earlier one would have, and a later import replaces an
    // earlier one
    let same = |queued: &Task| matches!((queued, &task), (Task::Export, Task::Export) | (Task::Import(_), Task::Import(_)));
    state.queue.retain(|queued| !same(queued));
    state.queue.push_back(task);
  });
  run_next();
}

fn run_next() {
  let script = STATE.with(|state| {
    let mut state = state.borrow_mut();
    if !state.ready || state.busy {
      return None;
    }
    let task = state.queue.pop_front()?;
    state.busy = true;
    let script = match task {
      Task::Export => "tauriRead()".to_string(),
      Task::Import(data) => format!("tauriWrite({data})"),
    };
    let frame = state.browser.as_ref()?.main_frame()?;
    Some((frame, script))
  });
  if let Some((frame, script)) = script {
    frame.execute_java_script(Some(&CefString::from(script.as_str())), None, 0);
  }
}

/// What the clipboard page sent back
fn on_reply(reply: &str) {
  let Ok(reply) = serde_json::from_str::<Value>(reply) else {
    return;
  };
  if reply.get("ready").is_some() {
    let host = STATE.with(|state| {
      let mut state = state.borrow_mut();
      state.ready = true;
      state.browser.as_ref().and_then(|browser| browser.host())
    });
    // Images are written through `navigator.clipboard`, which only a focused page may use.
    // Windowless browsers are focused each on their own, so this takes focus from no page.
    // It's given to the page loaded, as a new page's widget doesn't keep it
    if let Some(host) = host {
      host.set_focus(1);
    }
  } else {
    STATE.with(|state| state.borrow_mut().busy = false);
    if reply.get("strings").is_some() {
      export(&reply);
    }
  }
  run_next();
}

/// Puts what the clipboard page read from Chromium's clipboard on GTK's
fn export(reply: &Value) {
  let Some(display) = gdk::Display::default() else {
    return;
  };
  let mut providers = Vec::new();
  if let Some(strings) = reply["strings"].as_object() {
    for (mime, value) in strings {
      let Some(value) = value.as_str() else {
        continue;
      };
      if mime == "text/plain" {
        providers.push(gdk::ContentProvider::for_value(&value.to_value()));
      } else if is_mime_type(mime) {
        providers.push(gdk::ContentProvider::for_bytes(mime, &glib::Bytes::from(value.as_bytes())));
      }
    }
  }
  for image in reply["images"].as_array().into_iter().flatten() {
    let Some(data) = image["data"].as_str().and_then(|data| BASE64.decode(data).ok()) else {
      continue;
    };
    match gdk::Texture::from_bytes(&glib::Bytes::from_owned(data)) {
      // GTK offers it in every format it can write, as other apps expect
      Ok(texture) => providers.push(gdk::ContentProvider::for_value(&texture.to_value())),
      Err(error) => log::warn!("couldn't read a copied image: {error}"),
    }
  }
  let clipboard = display.clipboard();
  if providers.is_empty() {
    // The page copied nothing, as copying an empty selection does
    let _ = clipboard.set_content(None::<&gdk::ContentProvider>);
  } else if let Err(error) = clipboard.set_content(Some(&gdk::ContentProvider::new_union(&providers))) {
    log::warn!("couldn't put what was copied on the clipboard: {error}");
  }
}

fn is_mime_type(mime: &str) -> bool {
  let mut parts = mime.splitn(2, '/');
  let valid = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.;=_ ".contains(&b));
  matches!((parts.next(), parts.next()), (Some(kind), Some(subtype)) if valid(kind) && valid(subtype))
}

/// Takes what other apps copy, as GTK learns of it: on Wayland when Ligma's window has the
/// keyboard, so before a page could paste it
fn watch_system_clipboard() {
  if WATCHING.with(|watching| watching.replace(true)) {
    return;
  }
  let Some(display) = gdk::Display::default() else {
    return;
  };
  let clipboard = display.clipboard();
  clipboard.connect_changed(|clipboard| import(clipboard));
  import(&clipboard);
}

fn import(clipboard: &gdk::Clipboard) {
  if clipboard.is_local() {
    return;
  }
  let clipboard = clipboard.clone();
  glib::spawn_future_local(async move {
    let formats = clipboard.formats();
    let mut strings = serde_json::Map::new();
    // Other apps' formats are MIME types only
    let mime_types = formats.mime_types();
    let offers = |prefix: &str| mime_types.iter().any(|mime| mime.starts_with(prefix));
    if formats.contains_type(glib::GString::static_type()) || offers("text/plain") || offers("UTF8_STRING") || offers("STRING") || offers("TEXT") {
      if let Ok(Some(text)) = clipboard.read_text_future().await {
        strings.insert("text/plain".into(), Value::String(text.into()));
      }
    }
    if formats.contain_mime_type("text/html") {
      if let Some(html) = read_bytes(&clipboard, "text/html").await {
        strings.insert("text/html".into(), Value::String(decode_html(&html)));
      }
    }
    let mut image = None;
    if formats.contains_type(gdk::Texture::static_type()) || offers("image/") {
      if let Ok(Some(texture)) = clipboard.read_texture_future().await {
        image = Some(BASE64.encode(texture.save_to_png_bytes()));
      }
    }
    let data = json!({ "strings": strings, "image": image });
    // Wayland repeats the selection each time the window gets the keyboard back
    let hash = {
      use std::hash::{Hash, Hasher};
      let mut hasher = std::collections::hash_map::DefaultHasher::new();
      data.to_string().hash(&mut hasher);
      hasher.finish()
    };
    if clipboard.is_local() || STATE.with(|state| state.borrow().imported) == hash {
      return;
    }
    STATE.with(|state| state.borrow_mut().imported = hash);
    push(Task::Import(data));
  });
}

async fn read_bytes(clipboard: &gdk::Clipboard, mime: &str) -> Option<Vec<u8>> {
  let (stream, _) = clipboard.read_future(&[mime], glib::Priority::DEFAULT).await.ok()?;
  let output = gio::MemoryOutputStream::new_resizable();
  output
    .splice_future(
      &stream,
      gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gio::OutputStreamSpliceFlags::CLOSE_TARGET,
      glib::Priority::DEFAULT,
    )
    .await
    .ok()?;
  Some(output.steal_as_bytes().to_vec())
}

/// HTML as text: UTF-8, or UTF-16 as some apps still write it, with a byte order mark
fn decode_html(bytes: &[u8]) -> String {
  let utf16 = |bytes: &[u8], le: bool| {
    let units: Vec<u16> = bytes
      .chunks_exact(2)
      .map(|pair| if le { u16::from_le_bytes([pair[0], pair[1]]) } else { u16::from_be_bytes([pair[0], pair[1]]) })
      .collect();
    String::from_utf16_lossy(&units)
  };
  match bytes {
    [0xff, 0xfe, rest @ ..] => utf16(rest, true),
    [0xfe, 0xff, rest @ ..] => utf16(rest, false),
    [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
    _ => String::from_utf8_lossy(bytes).into_owned(),
  }
  .trim_end_matches('\0')
  .to_string()
}

fn on_closed() {
  let closed = STATE.with(|state| {
    let mut state = state.borrow_mut();
    state.browser = None;
    state.ready = false;
    state.busy = false;
    state.closed.take()
  });
  if let Some(closed) = closed {
    closed();
  }
}

wrap_render_handler! {
  struct ClipboardRenderHandler;

  impl RenderHandler {
    fn view_rect(&self, _browser: Option<&mut Browser>, rect: Option<&mut Rect>) {
      if let Some(rect) = rect {
        *rect = Rect { x: 0, y: 0, width: 1, height: 1 };
      }
    }

    fn on_paint(
      &self,
      _browser: Option<&mut Browser>,
      _type_: PaintElementType,
      _dirty_rects: Option<&[Rect]>,
      _buffer: *const u8,
      _width: std::os::raw::c_int,
      _height: std::os::raw::c_int,
    ) {
    }
  }
}

wrap_life_span_handler! {
  struct ClipboardLifeSpanHandler;

  impl LifeSpanHandler {
    fn on_before_close(&self, _browser: Option<&mut Browser>) {
      on_closed();
    }
  }
}

wrap_client! {
  struct ClipboardClient;

  impl Client {
    fn render_handler(&self) -> Option<RenderHandler> {
      Some(ClipboardRenderHandler::new())
    }

    fn life_span_handler(&self) -> Option<LifeSpanHandler> {
      Some(ClipboardLifeSpanHandler::new())
    }

    fn on_process_message_received(
      &self,
      _browser: Option<&mut Browser>,
      _frame: Option<&mut Frame>,
      source_process: ProcessId,
      message: Option<&mut ProcessMessage>,
    ) -> std::os::raw::c_int {
      let Some(message) = message.filter(|_| source_process == ProcessId::RENDERER) else {
        return 0;
      };
      if CefString::from(&message.name()).to_string() != REPLY_MESSAGE {
        return 0;
      }
      if let Some(args) = message.argument_list() {
        on_reply(&CefString::from(&args.string(0)).to_string());
      }
      1
    }
  }
}

wrap_scheme_handler_factory! {
  struct PageSchemeHandlerFactory;

  impl SchemeHandlerFactory {
    fn create(
      &self,
      browser: Option<&mut Browser>,
      _frame: Option<&mut Frame>,
      _scheme_name: Option<&CefString>,
      _request: Option<&mut Request>,
    ) -> Option<ResourceHandler> {
      // It can read the clipboard, so no other page may load it
      let id = browser.map(|browser| browser.identifier())?;
      (id == BROWSER_ID.load(Ordering::Relaxed)).then(|| PageResourceHandler::new(Arc::new(Mutex::new(0))))
    }
  }
}

wrap_resource_handler! {
  struct PageResourceHandler {
    offset: Arc<Mutex<usize>>,
  }

  impl ResourceHandler {
    fn process_request(
      &self,
      _request: Option<&mut Request>,
      callback: Option<&mut Callback>,
    ) -> std::os::raw::c_int {
      if let Some(callback) = callback {
        callback.cont();
      }
      1
    }

    fn response_headers(
      &self,
      response: Option<&mut Response>,
      response_length: Option<&mut i64>,
      _redirect_url: Option<&mut CefString>,
    ) {
      if let Some(response) = response {
        response.set_status(200);
        response.set_mime_type(Some(&CefString::from("text/html")));
        response.set_charset(Some(&CefString::from("utf-8")));
      }
      if let Some(length) = response_length {
        *length = PAGE.len() as i64;
      }
    }

    fn read(
      &self,
      data_out: *mut u8,
      bytes_to_read: std::os::raw::c_int,
      bytes_read: Option<&mut std::os::raw::c_int>,
      _callback: Option<&mut ResourceReadCallback>,
    ) -> std::os::raw::c_int {
      let mut offset = self.offset.lock().unwrap();
      let rest = &PAGE.as_bytes()[*offset..];
      let count = rest.len().min(bytes_to_read.max(0) as usize);
      if count == 0 || data_out.is_null() {
        return 0;
      }
      // SAFETY: CEF hands a buffer of `bytes_to_read` bytes
      unsafe { std::ptr::copy_nonoverlapping(rest.as_ptr(), data_out, count) };
      *offset += count;
      if let Some(bytes_read) = bytes_read {
        *bytes_read = count as i32;
      }
      1
    }
  }
}
