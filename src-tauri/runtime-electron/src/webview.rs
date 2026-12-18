//! Webviews: Electron `WebContentsView`s in their window, and their pages' requests, IPC,
//! navigations and downloads, answered by the handlers Tauri gave them

use std::{borrow::Cow, collections::HashMap, fmt, path::PathBuf, sync::{Arc, Mutex}};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri_runtime::{
  Cookie, Error, Result, UserEvent, WebviewDispatch,
  dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize, Position, Rect, Size},
  webview::{
    DetachedWebview, DocumentTitleChangedHandler, DownloadEvent, DownloadHandler, NavigationHandler, NewWindowFeatures,
    NewWindowHandler, NewWindowResponse, OnPageLoadHandler, OnWebContentProcessTerminateHandler, PageLoadEvent, PendingWebview,
    UriSchemeProtocolHandler, WebContentProcessTermination, WebContentProcessTerminationReason, WebviewIpcHandler,
  },
  window::WindowId,
};
use tauri_utils::config::BackgroundThrottlingPolicy;
use url::Url;

use crate::{Context, ElectronRuntime, NewWindowOpener, WebviewRecord, host::Host};

const DRAG_JS: &str = include_str!("../host/drag.js");

/// A key event before the page gets it, see [`ElectronWebviewAttributes::on_pre_key_event`]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyEvent {
  pub kind: KeyEventKind,
  /// The Windows virtual-key code, as CEF gives on every platform
  pub key_code: i32,
  pub ctrl: bool,
  pub shift: bool,
  pub alt: bool,
  pub meta: bool,
  pub repeat: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyEventKind {
  KeyDown,
  KeyUp,
  Char,
}

type KeyHandler = dyn Fn(KeyEvent) -> bool + Send + Sync;

/// A drag of data the webview takes from its page, see
/// [`ElectronWebviewAttributes::on_drag_drop`]. Positions are in logical pixels from the top
/// left of the webview's window
#[derive(Debug, Clone)]
pub enum DragDropEvent {
  /// Over the page, now at `position`
  Over { position: LogicalPosition<f64> },
  /// Off the page, or the drag stopped
  Leave,
  /// Dropped at `position`, with the data of each of the types the webview takes
  Drop { position: LogicalPosition<f64>, data: HashMap<String, String> },
}

/// What of a page shows (`ElectronWebviewDispatcher::clip`): the union of `add` less `cut`, each
/// `[left, top, right, bottom, corner radius]` in logical pixels from the page's top left
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Region {
  pub add: Vec<[f64; 5]>,
  pub cut: Vec<[f64; 5]>,
}

type DragDropHandler = dyn Fn(DragDropEvent) + Send + Sync;

/// This runtime's own webview attributes
#[derive(Default, Clone)]
pub struct ElectronWebviewAttributes {
  key_handler: Option<Arc<KeyHandler>>,
  drag_drop: Option<(Vec<String>, Arc<DragDropHandler>)>,
}

impl ElectronWebviewAttributes {
  /// Sees the page's key events before it does. Returning true takes the event from the page.
  /// Runs while Electron waits for it, so it must return at once
  pub fn on_pre_key_event<F: Fn(KeyEvent) -> bool + Send + Sync + 'static>(&mut self, handler: F) {
    self.key_handler = Some(Arc::new(handler));
  }

  /// Takes drags of data of any of `types` (MIME types, as in `DataTransfer`) from the page:
  /// the page never sees them, and `handler` hears where they go and gets their data if they're
  /// dropped. For the app's own drags, as between its windows
  pub fn on_drag_drop<F: Fn(DragDropEvent) + Send + Sync + 'static>(&mut self, types: Vec<String>, handler: F) {
    self.drag_drop = Some((types, Arc::new(handler)));
  }
}

pub(crate) struct Handlers<T: UserEvent> {
  pub protocols: HashMap<String, Arc<Box<UriSchemeProtocolHandler>>>,
  pub ipc: Mutex<Option<WebviewIpcHandler<T, ElectronRuntime<T>>>>,
  pub navigation: Mutex<Option<Box<NavigationHandler>>>,
  pub new_window: Option<Box<NewWindowHandler<T, ElectronRuntime<T>>>>,
  pub title: Mutex<Option<Box<DocumentTitleChangedHandler>>>,
  pub page_load: Mutex<Option<Box<OnPageLoadHandler>>>,
  pub download: Option<Arc<DownloadHandler>>,
  pub terminate: Mutex<Option<Box<OnWebContentProcessTerminateHandler>>>,
  pub key: Option<Arc<KeyHandler>>,
  pub drag_drop: Option<Arc<DragDropHandler>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Script<'a> {
  script: &'a str,
  main_frame_only: bool,
}

fn webview_url(pending_url: &str) -> String {
  pending_url.to_owned()
}

pub(crate) fn create_webview<T: UserEvent>(
  context: &Context<T>,
  window_id: WindowId,
  pending: PendingWebview<T, ElectronRuntime<T>>,
) -> Result<DetachedWebview<T, ElectronRuntime<T>>> {
  let window = *context.window_ids.lock().unwrap().get(&window_id).ok_or(Error::WindowNotFound)?;
  let id = context.next_id();
  let attributes = &pending.webview_attributes;
  let scale = context.window_scale(window);
  let bounds = attributes.bounds.map(|bounds| {
    let position = bounds.position.to_logical::<f64>(scale);
    let size = bounds.size.to_logical::<f64>(scale);
    [position.x, position.y, size.width, size.height]
  });
  let mut scripts = vec![Script { script: DRAG_JS, main_frame_only: true }];
  scripts.extend(
    attributes
      .initialization_scripts
      .iter()
      .map(|script| Script { script: &script.script, main_frame_only: script.for_main_frame_only }),
  );
  let url = webview_url(&pending.url);
  let options = json!({
    "url": url,
    "bounds": bounds,
    "scripts": scripts,
    "userAgent": attributes.user_agent,
    "transparent": attributes.transparent,
    "backgroundColor": attributes.background_color.map(crate::window::color),
    "focus": attributes.focus,
    "devtools": attributes.devtools.unwrap_or(cfg!(debug_assertions)),
    "zoomHotkeys": attributes.zoom_hotkeys_enabled,
    "javascript": !attributes.javascript_disabled,
    "incognito": attributes.incognito,
    "dataDirectory": attributes.data_directory,
    "backgroundThrottling": !matches!(attributes.background_throttling, Some(BackgroundThrottlingPolicy::Disabled)),
    "dragTypes": pending.runtime_specific_attributes.drag_drop.as_ref().map(|(types, _)| types.clone()).unwrap_or_default(),
    "id": id,
  });
  let handlers = Arc::new(Handlers {
    protocols: pending.uri_scheme_protocols.into_iter().map(|(scheme, handler)| (scheme, Arc::new(handler))).collect(),
    ipc: Mutex::new(pending.ipc_handler),
    navigation: Mutex::new(pending.navigation_handler),
    new_window: pending.new_window_handler,
    title: Mutex::new(pending.document_title_changed_handler),
    page_load: Mutex::new(pending.on_page_load_handler),
    download: pending.download_handler,
    terminate: Mutex::new(pending.on_web_content_process_terminate_handler),
    key: pending.runtime_specific_attributes.key_handler.clone(),
    drag_drop: pending.runtime_specific_attributes.drag_drop.as_ref().map(|(_, handler)| handler.clone()),
  });
  let has_keys = handlers.key.is_some();
  context.webviews.lock().unwrap().insert(id, WebviewRecord { label: pending.label.clone(), window, url: url.clone(), bounds, handlers });
  context.send(json!({ "op": "view-create", "id": id, "window": window, "options": options }));
  if has_keys {
    context.send(json!({ "op": "view", "id": id, "method": "setKeyEvents", "args": [true] }));
  }
  Ok(DetachedWebview { label: pending.label, dispatcher: ElectronWebviewDispatcher { context: context.clone(), id } })
}

fn handlers<T: UserEvent>(context: &Context<T>, id: u32) -> Option<(String, Arc<Handlers<T>>)> {
  context.webviews.lock().unwrap().get(&id).map(|record| (record.label.clone(), record.handlers.clone()))
}

fn detached<T: UserEvent>(context: &Context<T>, id: u32, label: String) -> DetachedWebview<T, ElectronRuntime<T>> {
  DetachedWebview { label, dispatcher: ElectronWebviewDispatcher { context: context.clone(), id } }
}

/// Handles a webview's message from Electron, on the main thread
pub(crate) fn on_host_message<T: UserEvent>(context: &Context<T>, message: &Value, body: Vec<u8>) {
  let id = message["id"].as_u64().unwrap_or_default() as u32;
  match message["op"].as_str().unwrap_or_default() {
    "protocol" => answer_protocol(context, message, body),
    "ipc" => {
      let Some((label, handlers)) = handlers(context, id) else { return };
      let Ok(request) = http::Request::builder()
        .uri(message["url"].as_str().unwrap_or_default())
        .body(String::from_utf8_lossy(&body).into_owned())
      else {
        return;
      };
      if let Some(handler) = handlers.ipc.lock().unwrap().as_ref() {
        handler(detached(context, id, label), request);
      }
    }
    "title" => {
      let Some((_, handlers)) = handlers(context, id) else { return };
      if let Some(handler) = handlers.title.lock().unwrap().as_ref() {
        handler(message["title"].as_str().unwrap_or_default().to_owned());
      }
    }
    "url" => {
      if let Some(record) = context.webviews.lock().unwrap().get_mut(&id) {
        record.url = message["url"].as_str().unwrap_or_default().to_owned();
      }
    }
    "page-load" => {
      let Ok(url) = Url::parse(message["url"].as_str().unwrap_or_default()) else { return };
      let Some((_, handlers)) = handlers(context, id) else { return };
      let event = if message["event"] == "started" { PageLoadEvent::Started } else { PageLoadEvent::Finished };
      if event == PageLoadEvent::Started
        && let Some(record) = context.webviews.lock().unwrap().get_mut(&id)
      {
        record.url = url.to_string();
      }
      if let Some(handler) = handlers.page_load.lock().unwrap().as_ref() {
        handler(url, event);
      }
    }
    // On a thread of its own, as the handler may ask the user where to save it
    "download" => {
      let rid = message["rid"].clone();
      let mut path = PathBuf::from(message["path"].as_str().unwrap_or_default());
      let handler = handlers(context, id).and_then(|(_, handlers)| handlers.download.clone());
      let url = Url::parse(message["url"].as_str().unwrap_or_default());
      let context = context.clone();
      std::thread::spawn(move || {
        let allow = match (handler, url) {
          (Some(handler), Ok(url)) => handler(DownloadEvent::Requested { url, destination: &mut path }),
          _ => true,
        };
        context.send(json!({ "op": "download-answer", "rid": rid, "allow": allow, "path": path }));
      });
    }
    "drag" => {
      let Some((_, handlers)) = handlers(context, id) else { return };
      let Some(handler) = handlers.drag_drop.clone() else { return };
      let position = LogicalPosition::new(message["x"].as_f64().unwrap_or(0.0), message["y"].as_f64().unwrap_or(0.0));
      let event = match message["kind"].as_str().unwrap_or_default() {
        "over" => DragDropEvent::Over { position },
        "drop" => DragDropEvent::Drop {
          position,
          data: serde_json::from_value(message["data"].clone()).unwrap_or_default(),
        },
        _ => DragDropEvent::Leave,
      };
      handler(event);
    }
    // On a thread of its own too, as the handler may ask where to save what it fetched
    "download-done" => {
      let Ok(url) = Url::parse(message["url"].as_str().unwrap_or_default()) else { return };
      let Some((_, handlers)) = handlers(context, id) else { return };
      let Some(handler) = handlers.download.clone() else { return };
      let path = message["path"].as_str().map(PathBuf::from);
      let success = message["success"].as_bool().unwrap_or(false);
      std::thread::spawn(move || {
        handler(DownloadEvent::Finished { url, path, success });
      });
    }
    "gone" => {
      let Some((_, handlers)) = handlers(context, id) else { return };
      let reason = match message["reason"].as_str().unwrap_or_default() {
        "clean-exit" => WebContentProcessTerminationReason::Normal,
        "abnormal-exit" => WebContentProcessTerminationReason::Abnormal,
        "killed" => WebContentProcessTerminationReason::Killed,
        "crashed" => WebContentProcessTerminationReason::Crashed,
        "oom" => WebContentProcessTerminationReason::OutOfMemory,
        "launch-failed" => WebContentProcessTerminationReason::LaunchFailed,
        "integrity-failure" => WebContentProcessTerminationReason::IntegrityFailure,
        _ => WebContentProcessTerminationReason::Unknown,
      };
      if let Some(handler) = handlers.terminate.lock().unwrap().as_ref() {
        handler(WebContentProcessTermination { reason, error_code: None, error_string: Some(message["reason"].to_string()) });
      }
    }
    _ => {}
  }
}

/// Answers a page's request for one of the app's schemes with the handler Tauri gave its webview
fn answer_protocol<T: UserEvent>(context: &Context<T>, message: &Value, body: Vec<u8>) {
  let rid = message["rid"].clone();
  let scheme = message["scheme"].as_str().unwrap_or_default();
  let view = message["view"].as_u64().map(|view| view as u32);
  // Requests no view makes, a service worker's, go to any webview with the scheme
  let found = {
    let webviews = context.webviews.lock().unwrap();
    view
      .and_then(|view| webviews.get(&view))
      .filter(|record| record.handlers.protocols.contains_key(scheme))
      .or_else(|| webviews.values().find(|record| record.handlers.protocols.contains_key(scheme)))
      .map(|record| (record.label.clone(), record.handlers.protocols[scheme].clone()))
  };
  let host = context.host.clone();
  let respond = move |status: u16, headers: Vec<(String, String)>, body: &[u8]| {
    host.send(&json!({ "op": "protocol-response", "rid": rid, "status": status, "headers": headers }), body);
  };
  let Some((label, handler)) = found else {
    respond(404, Vec::new(), b"");
    return;
  };
  let mut request = http::Request::builder()
    .method(message["method"].as_str().unwrap_or("GET"))
    .uri(message["url"].as_str().unwrap_or_default());
  if let Some(headers) = message["headers"].as_array() {
    for header in headers {
      if let (Some(name), Some(value)) = (header[0].as_str(), header[1].as_str()) {
        request = request.header(name, value);
      }
    }
  }
  let Ok(request) = request.body(body) else {
    respond(400, Vec::new(), b"");
    return;
  };
  handler(
    &label,
    request,
    Box::new(move |response: http::Response<Cow<'static, [u8]>>| {
      let headers = response
        .headers()
        .iter()
        .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_owned())))
        .collect();
      respond(response.status().as_u16(), headers, response.body());
    }),
  );
}

fn features_size(features: &str) -> (Option<LogicalSize<f64>>, Option<LogicalPosition<f64>>) {
  let mut values = HashMap::new();
  for pair in features.split(',') {
    if let Some((name, value)) = pair.split_once('=')
      && let Ok(value) = value.trim().parse::<f64>()
    {
      values.insert(name.trim().to_ascii_lowercase(), value);
    }
  }
  let size = values.get("width").zip(values.get("height")).map(|(width, height)| LogicalSize::new(*width, *height));
  let position = values.get("left").zip(values.get("top")).map(|(x, y)| LogicalPosition::new(*x, *y));
  (size, position)
}

/// Answers Electron's question while it waits, on the question thread
pub(crate) fn answer_question<T: UserEvent>(context: &Context<T>, question: &Value) -> Value {
  let id = question["id"].as_u64().unwrap_or_default() as u32;
  let handlers = handlers(context, id).map(|(_, handlers)| handlers);
  match question["op"].as_str().unwrap_or_default() {
    "navigation" => {
      let allow = match (handlers, Url::parse(question["url"].as_str().unwrap_or_default())) {
        (Some(handlers), Ok(url)) => handlers.navigation.lock().unwrap().as_ref().is_none_or(|handler| handler(&url)),
        _ => true,
      };
      json!({ "allow": allow })
    }
    "new-window" => {
      let Some(handler) = handlers.as_ref().and_then(|handlers| handlers.new_window.as_ref()) else {
        return json!({ "action": "allow" });
      };
      let Ok(url) = Url::parse(question["url"].as_str().unwrap_or_default()) else {
        return json!({ "action": "deny" });
      };
      let (size, position) = features_size(question["features"].as_str().unwrap_or_default());
      match handler(url, NewWindowFeatures::new(size, position, NewWindowOpener { webview: id })) {
        NewWindowResponse::Allow => json!({ "action": "allow" }),
        NewWindowResponse::Deny => json!({ "action": "deny" }),
        NewWindowResponse::Create { .. } => {
          log::warn!("tauri-runtime-electron: new windows the app creates for a page aren't supported yet");
          json!({ "action": "deny" })
        }
      }
    }
    "key" => {
      let handled = match (handlers.as_ref().and_then(|handlers| handlers.key.clone()), serde_json::from_value::<KeyEvent>(question["event"].clone())) {
        (Some(handler), Ok(event)) => handler(event),
        _ => false,
      };
      json!({ "handled": handled })
    }
    _ => json!({}),
  }
}

/// Webview dispatchers that may be this runtime's, such as the type-erased one of
/// `tauri::DynRuntime`
pub trait AsElectronWebviewDispatcher<T: UserEvent> {
  /// This runtime's dispatcher, `None` when the webview is another runtime's
  fn as_electron(&self) -> Option<&ElectronWebviewDispatcher<T>>;
}

impl<T: UserEvent> AsElectronWebviewDispatcher<T> for ElectronWebviewDispatcher<T> {
  fn as_electron(&self) -> Option<&ElectronWebviewDispatcher<T>> {
    Some(self)
  }
}

impl<T: UserEvent> AsElectronWebviewDispatcher<T> for tauri_runtime::dynamic::DynWebviewDispatcher<T> {
  fn as_electron(&self) -> Option<&ElectronWebviewDispatcher<T>> {
    self.downcast_ref()
  }
}

/// Runtime webview attributes that may be this runtime's
pub trait AsElectronWebviewAttributes {
  /// This runtime's attributes, `None` when another runtime's were set
  fn as_electron_mut(&mut self) -> Option<&mut ElectronWebviewAttributes>;
}

impl AsElectronWebviewAttributes for ElectronWebviewAttributes {
  fn as_electron_mut(&mut self) -> Option<&mut ElectronWebviewAttributes> {
    Some(self)
  }
}

impl AsElectronWebviewAttributes for tauri_runtime::dynamic::DynWebviewAttributes {
  fn as_electron_mut(&mut self) -> Option<&mut ElectronWebviewAttributes> {
    self.get_or_default()
  }
}

/// The page of a webview, through [`WebviewDispatch::with_webview`]
#[derive(Clone)]
pub struct Webview {
  host: Arc<Host>,
  id: u32,
}

impl Webview {
  /// Sends DevTools protocol command `method` to the page and waits for its result
  pub fn devtools(&self, method: &str, params: Value) -> Result<Value> {
    self.host.request("devtools", json!({ "id": self.id, "command": method, "params": params })).map(|(value, _)| value)
  }

  /// A PNG of the page, or of `rect` of it in DIPs
  pub fn capture(&self, rect: Option<[f64; 4]>) -> Result<Vec<u8>> {
    let rect = rect.map(|[x, y, width, height]| json!({ "x": x, "y": y, "width": width, "height": height }));
    self.host.request("capture", json!({ "id": self.id, "rect": rect })).map(|(_, body)| body)
  }
}

/// Sends a webview its commands
pub struct ElectronWebviewDispatcher<T: UserEvent> {
  pub(crate) context: Context<T>,
  pub(crate) id: u32,
}

impl<T: UserEvent> Clone for ElectronWebviewDispatcher<T> {
  fn clone(&self) -> Self {
    Self { context: self.context.clone(), id: self.id }
  }
}

impl<T: UserEvent> fmt::Debug for ElectronWebviewDispatcher<T> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("ElectronWebviewDispatcher").field("id", &self.id).finish()
  }
}

impl<T: UserEvent> ElectronWebviewDispatcher<T> {
  /// Draws this webview's window inside `owner`'s window, above its webviews, instead of as a
  /// window of its own, for popups that must show where the app places them, which Wayland
  /// lets only the compositor do. Its position stays in screen coordinates, kept inside the
  /// owner. Calling it again with another owner moves it there
  pub fn overlay_in(&self, owner: &Self) -> Result<()> {
    let (window, owner) = (self.window()?, owner.window()?);
    self.context.send(json!({ "op": "window-overlay", "id": window, "owner": owner }));
    Ok(())
  }

  /// Where the pointer is and which of its buttons are down
  pub fn pointer(&self) -> Result<crate::Pointer> {
    self.context.pointer()
  }

  /// Which of the pointer's buttons are down, as `pointer` has them, without waiting for
  /// Electron, for checking often
  pub fn buttons(&self) -> u32 {
    self.context.buttons()
  }

  /// Puts `text` on the clipboard, through Electron's
  pub fn write_clipboard(&self, text: &str) {
    self.context.send(json!({ "op": "clipboard", "text": text }));
  }

  /// Sends DevTools protocol command `method` to the page and waits for its result. Waits
  /// for Electron, so better made off the main thread
  pub fn devtools(&self, method: &str, params: Value) -> Result<Value> {
    self.request("devtools", json!({ "command": method, "params": params })).map(|(value, _)| value)
  }

  /// A PNG of what the page shows, or of `rect` of it in logical pixels. Waits for Electron,
  /// so better made off the main thread
  pub fn capture(&self, rect: Option<[f64; 4]>) -> Result<Vec<u8>> {
    let rect = rect.map(|[x, y, width, height]| json!({ "x": x, "y": y, "width": width, "height": height }));
    self.request("capture", json!({ "rect": rect })).map(|(_, body)| body)
  }

  /// Shows only `region` of the page, or all of it with None. Electron gives views no shape, so
  /// the page draws the rest transparent, and the pointer there goes on to the view beneath
  /// whose page is there, as with a shaped window
  pub fn clip(&self, region: Option<&Region>) -> Result<()> {
    self.call("clip", json!([region]))
  }

  fn call(&self, method: &str, args: Value) -> Result<()> {
    self.context.send(json!({ "op": "view", "id": self.id, "method": method, "args": args }));
    Ok(())
  }

  fn request(&self, method: &str, mut message: Value) -> Result<(Value, Vec<u8>)> {
    message["id"] = json!(self.id);
    self.context.host.request(method, message)
  }

  fn window(&self) -> Result<u32> {
    self.context.webviews.lock().unwrap().get(&self.id).map(|record| record.window).ok_or(Error::WindowNotFound)
  }

  /// Bounds in DIPs, the window's content when it fills it
  fn dip_bounds(&self) -> Result<[f64; 4]> {
    let (window, bounds) = {
      let webviews = self.context.webviews.lock().unwrap();
      let record = webviews.get(&self.id).ok_or(Error::WindowNotFound)?;
      (record.window, record.bounds)
    };
    Ok(bounds.unwrap_or_else(|| {
      let windows = self.context.windows.lock().unwrap();
      let content = windows.get(&window).map(|record| record.state.content).unwrap_or_default();
      [0.0, 0.0, content[2], content[3]]
    }))
  }

  fn set_dip_bounds(&self, bounds: [f64; 4]) -> Result<()> {
    if let Some(record) = self.context.webviews.lock().unwrap().get_mut(&self.id) {
      record.bounds = Some(bounds);
    }
    self.call("setBounds", json!([bounds]))
  }

  fn scale(&self) -> f64 {
    self.window().map(|window| self.context.window_scale(window)).unwrap_or_else(|_| self.context.primary_scale())
  }
}

fn cookie_from_json(value: &Value) -> Option<Cookie<'static>> {
  let mut cookie = Cookie::new(value["name"].as_str()?.to_owned(), value["value"].as_str()?.to_owned());
  if let Some(domain) = value["domain"].as_str() {
    cookie.set_domain(domain.to_owned());
  }
  if let Some(path) = value["path"].as_str() {
    cookie.set_path(path.to_owned());
  }
  cookie.set_secure(value["secure"].as_bool());
  cookie.set_http_only(value["httpOnly"].as_bool());
  if let Some(expires) = value["expirationDate"].as_f64()
    && let Ok(expires) = cookie::time::OffsetDateTime::from_unix_timestamp(expires as i64)
  {
    cookie.set_expires(expires);
  }
  Some(cookie)
}

impl<T: UserEvent> WebviewDispatch<T> for ElectronWebviewDispatcher<T> {
  type Runtime = ElectronRuntime<T>;

  fn run_on_main_thread<F: FnOnce() + Send + 'static>(&self, f: F) -> Result<()> {
    self.context.run_on_main_thread(f)
  }

  fn with_webview<F: FnOnce(Webview) + Send + 'static>(&self, f: F) -> Result<()> {
    let webview = Webview { host: self.context.host.clone(), id: self.id };
    self.context.run_on_main_thread(move || f(webview))
  }

  fn open_devtools(&self) {
    let _ = self.call("openDevTools", json!([]));
  }

  fn close_devtools(&self) {
    let _ = self.call("closeDevTools", json!([]));
  }

  fn is_devtools_open(&self) -> Result<bool> {
    Ok(self.request("isDevToolsOpened", json!({}))?.0.as_bool().unwrap_or(false))
  }

  fn url(&self) -> Result<String> {
    self.context.webviews.lock().unwrap().get(&self.id).map(|record| record.url.clone()).ok_or(Error::WindowNotFound)
  }

  fn bounds(&self) -> Result<Rect> {
    let [x, y, width, height] = self.dip_bounds()?;
    Ok(Rect { position: LogicalPosition::new(x, y).into(), size: LogicalSize::new(width, height).into() })
  }

  fn position(&self) -> Result<PhysicalPosition<i32>> {
    let [x, y, _, _] = self.dip_bounds()?;
    Ok(LogicalPosition::new(x, y).to_physical(self.scale()))
  }

  fn size(&self) -> Result<PhysicalSize<u32>> {
    let [_, _, width, height] = self.dip_bounds()?;
    Ok(LogicalSize::new(width, height).to_physical(self.scale()))
  }

  fn navigate(&self, url: Url) -> Result<()> {
    if let Some(record) = self.context.webviews.lock().unwrap().get_mut(&self.id) {
      record.url = url.to_string();
    }
    self.call("loadURL", json!([url.as_str()]))
  }

  fn reload(&self) -> Result<()> {
    self.call("reload", json!([]))
  }

  fn go_back(&self) -> Result<()> {
    self.call("goBack", json!([]))
  }

  fn can_go_back(&self) -> Result<bool> {
    Ok(self.request("canGoBack", json!({}))?.0.as_bool().unwrap_or(false))
  }

  fn go_forward(&self) -> Result<()> {
    self.call("goForward", json!([]))
  }

  fn can_go_forward(&self) -> Result<bool> {
    Ok(self.request("canGoForward", json!({}))?.0.as_bool().unwrap_or(false))
  }

  fn print(&self) -> Result<()> {
    self.call("print", json!([]))
  }

  fn close(&self) -> Result<()> {
    self.context.webviews.lock().unwrap().remove(&self.id);
    self.context.send(json!({ "op": "view-destroy", "id": self.id }));
    Ok(())
  }

  fn set_bounds(&self, bounds: Rect) -> Result<()> {
    let scale = self.scale();
    let position = bounds.position.to_logical::<f64>(scale);
    let size = bounds.size.to_logical::<f64>(scale);
    self.set_dip_bounds([position.x, position.y, size.width, size.height])
  }

  fn set_size(&self, size: Size) -> Result<()> {
    let [x, y, _, _] = self.dip_bounds()?;
    let size = size.to_logical::<f64>(self.scale());
    self.set_dip_bounds([x, y, size.width, size.height])
  }

  fn set_position(&self, position: Position) -> Result<()> {
    let [_, _, width, height] = self.dip_bounds()?;
    let position = position.to_logical::<f64>(self.scale());
    self.set_dip_bounds([position.x, position.y, width, height])
  }

  fn set_focus(&self) -> Result<()> {
    self.call("focus", json!([]))
  }

  fn hide(&self) -> Result<()> {
    self.call("setVisible", json!([false]))
  }

  fn show(&self) -> Result<()> {
    self.call("setVisible", json!([true]))
  }

  fn eval_script<S: Into<String>>(&self, script: S) -> Result<()> {
    self.call("executeJavaScript", json!([script.into()]))
  }

  fn eval_script_with_callback<S: Into<String>>(&self, script: S, callback: impl Fn(String) + Send + 'static) -> Result<()> {
    let host = self.context.host.clone();
    let message = json!({ "id": self.id, "script": script.into() });
    // Off the caller's thread, which may be the one the answer comes back through
    std::thread::spawn(move || {
      if let Ok((value, _)) = host.request("evaluate", message) {
        callback(value.as_str().unwrap_or("null").to_owned());
      }
    });
    Ok(())
  }

  fn reparent(&self, window_id: WindowId) -> Result<()> {
    let window = *self.context.window_ids.lock().unwrap().get(&window_id).ok_or(Error::WindowNotFound)?;
    if let Some(record) = self.context.webviews.lock().unwrap().get_mut(&self.id) {
      record.window = window;
    }
    self.context.send(json!({ "op": "view-reparent", "id": self.id, "window": window }));
    Ok(())
  }

  fn cookies_for_url(&self, url: Url) -> Result<Vec<Cookie<'static>>> {
    let (value, _) = self.request("cookies", json!({ "url": url.as_str() }))?;
    Ok(value.as_array().map(|cookies| cookies.iter().filter_map(cookie_from_json).collect()).unwrap_or_default())
  }

  fn cookies(&self) -> Result<Vec<Cookie<'static>>> {
    let (value, _) = self.request("cookies", json!({}))?;
    Ok(value.as_array().map(|cookies| cookies.iter().filter_map(cookie_from_json).collect()).unwrap_or_default())
  }

  fn set_cookie(&self, cookie: cookie::Cookie<'_>) -> Result<()> {
    let domain = cookie.domain().unwrap_or("localhost").trim_start_matches('.');
    let url = format!("{}://{domain}{}", if cookie.secure().unwrap_or(false) { "https" } else { "http" }, cookie.path().unwrap_or("/"));
    let details = json!({
      "url": url,
      "name": cookie.name(),
      "value": cookie.value(),
      "domain": cookie.domain(),
      "path": cookie.path(),
      "secure": cookie.secure(),
      "httpOnly": cookie.http_only(),
      "expirationDate": cookie.expires_datetime().map(|time| time.unix_timestamp()),
    });
    self.request("setCookie", json!({ "cookie": details })).map(|_| ())
  }

  fn delete_cookie(&self, cookie: cookie::Cookie<'_>) -> Result<()> {
    let domain = cookie.domain().unwrap_or("localhost").trim_start_matches('.');
    let url = format!("https://{domain}{}", cookie.path().unwrap_or("/"));
    self.request("removeCookie", json!({ "url": url, "name": cookie.name() })).map(|_| ())
  }

  fn set_auto_resize(&self, auto_resize: bool) -> Result<()> {
    self.call("setAutoResize", json!([auto_resize]))
  }

  fn set_zoom(&self, scale_factor: f64) -> Result<()> {
    self.call("setZoom", json!([scale_factor]))
  }

  fn set_background_color(&self, color: Option<tauri_utils::config::Color>) -> Result<()> {
    self.call("setBackgroundColor", json!([color.map(crate::window::color)]))
  }

  fn clear_all_browsing_data(&self) -> Result<()> {
    self.request("clearData", json!({})).map(|_| ())
  }
}
