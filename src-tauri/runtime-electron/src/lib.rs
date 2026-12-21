//! A Tauri runtime whose windows and webviews are Electron's, in an Electron process the app
//! starts and drives (see host.rs and host/main.js). Electron runs natively on Wayland, with
//! frameless windows the compositor doesn't decorate

use std::{
  collections::HashMap,
  fmt,
  path::PathBuf,
  sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, Ordering},
    mpsc::{self, Receiver, Sender},
  },
  thread::ThreadId,
};

use serde_json::{Value, json};
use tauri_runtime::{
  DeviceEventFilter, Error, EventLoopProxy, ExitRequestedEventAction, Result, RunEvent, Runtime,
  RuntimeHandle, RuntimeInitArgs, UserEvent,
  dpi::{PhysicalPosition, PhysicalRect, PhysicalSize},
  monitor::Monitor,
  webview::{DetachedWebview, PendingWebview},
  window::{DetachedWindow, PendingWindow, RawWindow, WindowEvent, WindowId},
};
use tauri_utils::Theme;

mod host;
mod webview;
mod window;

pub use webview::{
  AsElectronWebviewAttributes, AsElectronWebviewDispatcher, DragDropEvent, ElectronWebviewAttributes, ElectronWebviewDispatcher, KeyEvent, KeyEventKind, Region,
  Webview,
};
pub use window::{ElectronWindowBuilder, ElectronWindowDispatcher};

use host::Host;

pub use tauri_runtime;

/// Where the pointer is and which of its buttons are down
///
/// On Wayland, where no app may know where the pointer is on screen, this is where it last was
/// over one of the app's pages, and `buttons` what was down then
#[derive(Debug, Clone, Copy)]
pub struct Pointer {
  pub position: PhysicalPosition<f64>,
  /// As DOM's `MouseEvent.buttons`: 1 the primary button, 2 the secondary, 4 the middle
  pub buttons: u32,
}

/// Selects this runtime, see `tauri::Builder::runtime`
#[derive(Debug, Default, Clone)]
pub struct Electron {
  executable: Option<PathBuf>,
  args: Vec<String>,
  name: Option<String>,
  desktop_name: Option<String>,
  data_directory: Option<PathBuf>,
  webgl_fallback: bool,
}

/// The switch that lets Chromium fall back to WebGL on the CPU, through SwiftShader
const SWIFTSHADER: &str = "--enable-unsafe-swiftshader";

impl Electron {
  /// The Electron executable. Defaults to `TAURI_ELECTRON_PATH`, then `electron/electron` next
  /// to the app's executable
  pub fn executable(mut self, path: impl Into<PathBuf>) -> Self {
    self.executable = Some(path.into());
    self
  }

  /// A Chromium command line switch, such as `--remote-debugging-port=9222`
  pub fn arg(mut self, arg: impl Into<String>) -> Self {
    self.args.push(arg.into());
    self
  }

  /// The application name Electron reports, which also names its Wayland app ID
  pub fn name(mut self, name: impl Into<String>) -> Self {
    self.name = Some(name.into());
    self
  }

  /// The desktop entry the windows belong to, such as `ligma.desktop`, which names their Wayland
  /// app ID and X11 class (`ligma`)
  pub fn desktop_name(mut self, name: impl Into<String>) -> Self {
    self.desktop_name = Some(name.into());
    self
  }

  /// Where Chromium keeps the profile: cookies, storage and caches. Defaults to `electron` in
  /// the app's local data directory
  pub fn data_directory(mut self, path: impl Into<PathBuf>) -> Self {
    self.data_directory = Some(path.into());
    self
  }

  /// WebGL on the CPU, through SwiftShader, where the GPU can't run it: in VMs, without a GPU or
  /// with a broken driver. Chromium no longer falls back to it unless started with
  /// `--enable-unsafe-swiftshader`, as a page that crashes the GPU process would then have it too,
  /// and SwiftShader runs pages' shaders as code on the CPU. So Electron starts without it, says
  /// whether pages have WebGL, and starts again with it only if not, before any window
  pub fn webgl_fallback(mut self) -> Self {
    self.webgl_fallback = true;
    self
  }

  /// The executable set here, else `TAURI_ELECTRON_PATH`, else `electron/electron` among the
  /// app's resources: next to its executable in development, in `lib/<product>` in packages
  /// and in AppImages
  fn resolve_executable(&self, product: Option<&str>) -> PathBuf {
    if let Some(path) = &self.executable {
      return path.clone();
    }
    if let Some(path) = std::env::var_os("TAURI_ELECTRON_PATH") {
      return path.into();
    }
    let relative = std::path::Path::new("electron").join("electron");
    let mut candidates = Vec::new();
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from)) {
      candidates.push(dir.join(&relative));
      if let Some(product) = product {
        candidates.push(dir.join("..").join("lib").join(product).join(&relative));
      }
    }
    if let (Some(appdir), Some(product)) = (std::env::var_os("APPDIR"), product) {
      candidates.push(PathBuf::from(appdir).join("usr").join("lib").join(product).join(&relative));
    }
    candidates.iter().find(|path| path.is_file()).cloned().unwrap_or_else(|| PathBuf::from("electron"))
  }
}

impl<T: UserEvent> tauri_runtime::RuntimeInitAttrs<T> for Electron {
  type Runtime = ElectronRuntime<T>;
}

impl<T: UserEvent> From<Electron> for tauri_runtime::dynamic::DynRuntimeInitAttrs<T> {
  fn from(attrs: Electron) -> Self {
    Self::new(attrs)
  }
}

pub(crate) enum Message<T: UserEvent> {
  Task(Box<dyn FnOnce() + Send>),
  User(T),
  Host(Value, Vec<u8>),
  RequestExit(i32),
  HostGone,
}

/// A window's state as Electron last reported it, in DIPs
#[derive(Debug, Clone, Default)]
pub(crate) struct WindowState {
  pub content: [f64; 4],
  pub outer: [f64; 4],
  pub scale: f64,
  pub maximized: bool,
  pub minimized: bool,
  pub fullscreen: bool,
  pub focused: bool,
  pub visible: bool,
  pub title: String,
}

impl WindowState {
  pub fn inner_size(&self) -> PhysicalSize<u32> {
    PhysicalSize::new((self.content[2] * self.scale).round() as u32, (self.content[3] * self.scale).round() as u32)
  }
  pub fn inner_position(&self) -> PhysicalPosition<i32> {
    PhysicalPosition::new((self.content[0] * self.scale).round() as i32, (self.content[1] * self.scale).round() as i32)
  }
  pub fn outer_size(&self) -> PhysicalSize<u32> {
    PhysicalSize::new((self.outer[2] * self.scale).round() as u32, (self.outer[3] * self.scale).round() as u32)
  }
  pub fn outer_position(&self) -> PhysicalPosition<i32> {
    PhysicalPosition::new((self.outer[0] * self.scale).round() as i32, (self.outer[1] * self.scale).round() as i32)
  }
}

#[derive(Debug, Clone)]
pub(crate) struct WindowRecord {
  pub label: String,
  pub state: WindowState,
  pub decorated: bool,
  pub resizable: bool,
  pub maximizable: bool,
  pub minimizable: bool,
  pub closable: bool,
  pub always_on_top: bool,
  pub enabled: bool,
  pub theme: Option<Theme>,
}

pub(crate) struct WebviewRecord<T: UserEvent> {
  pub label: String,
  pub window: u32,
  pub url: String,
  /// Bounds in the window, in DIPs. None while it fills the window
  pub bounds: Option<[f64; 4]>,
  pub handlers: Arc<webview::Handlers<T>>,
}

#[derive(Debug, Clone)]
pub(crate) struct Display {
  pub name: Option<String>,
  pub primary: bool,
  pub bounds: [f64; 4],
  pub work: [f64; 4],
  pub scale: f64,
}

impl Display {
  fn from_json(value: &Value) -> Option<Self> {
    let rect = |key: &str| -> Option<[f64; 4]> {
      let values = value[key].as_array()?;
      Some([values.first()?.as_f64()?, values.get(1)?.as_f64()?, values.get(2)?.as_f64()?, values.get(3)?.as_f64()?])
    };
    Some(Self {
      name: value["name"].as_str().map(str::to_owned),
      primary: value["primary"].as_bool().unwrap_or(false),
      bounds: rect("bounds")?,
      work: rect("work")?,
      scale: value["scale"].as_f64().unwrap_or(1.0),
    })
  }

  pub fn monitor(&self) -> Monitor {
    let scale = self.scale;
    let physical = |value: f64| (value * scale).round();
    Monitor {
      name: self.name.clone(),
      size: PhysicalSize::new(physical(self.bounds[2]) as u32, physical(self.bounds[3]) as u32),
      position: PhysicalPosition::new(physical(self.bounds[0]) as i32, physical(self.bounds[1]) as i32),
      work_area: PhysicalRect {
        position: PhysicalPosition::new(physical(self.work[0]) as i32, physical(self.work[1]) as i32),
        size: PhysicalSize::new(physical(self.work[2]) as u32, physical(self.work[3]) as u32),
      },
      scale_factor: scale,
    }
  }

  /// Whether the DIP point (`x`, `y`) is on this display
  pub fn contains(&self, x: f64, y: f64) -> bool {
    x >= self.bounds[0] && y >= self.bounds[1] && x < self.bounds[0] + self.bounds[2] && y < self.bounds[1] + self.bounds[3]
  }
}

pub(crate) struct Shared<T: UserEvent> {
  pub host: Arc<Host>,
  pub sender: Sender<Message<T>>,
  pub main_thread: ThreadId,
  pub next_id: AtomicU32,
  pub windows: Mutex<HashMap<u32, WindowRecord>>,
  /// Tauri's window IDs, which don't give their number back, to Electron's
  pub window_ids: Mutex<HashMap<WindowId, u32>>,
  pub webviews: Mutex<HashMap<u32, WebviewRecord<T>>>,
  pub displays: Mutex<Vec<Display>>,
  /// The pointer's buttons down, as Electron tells as they change
  pub buttons: AtomicU32,
  /// Whether pages are dark, as Electron tells as it changes: the app's theme, or the desktop's
  /// when the app follows it
  pub dark: AtomicBool,
  pub version: String,
}

/// The runtime's state, shared by its handles and dispatchers
pub(crate) struct Context<T: UserEvent>(pub Arc<Shared<T>>);

impl<T: UserEvent> Clone for Context<T> {
  fn clone(&self) -> Self {
    Self(self.0.clone())
  }
}

impl<T: UserEvent> fmt::Debug for Context<T> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("Context").finish_non_exhaustive()
  }
}

impl<T: UserEvent> std::ops::Deref for Context<T> {
  type Target = Shared<T>;
  fn deref(&self) -> &Shared<T> {
    &self.0
  }
}

impl<T: UserEvent> Context<T> {
  pub fn next_id(&self) -> u32 {
    self.next_id.fetch_add(1, Ordering::Relaxed)
  }

  pub fn send(&self, message: Value) {
    self.host.send(&message, &[]);
  }

  pub fn run_on_main_thread<F: FnOnce() + Send + 'static>(&self, f: F) -> Result<()> {
    if std::thread::current().id() == self.main_thread {
      f();
      Ok(())
    } else {
      self.sender.send(Message::Task(Box::new(f))).map_err(|_| Error::FailedToSendMessage)
    }
  }

  pub fn window_scale(&self, window: u32) -> f64 {
    let scale = self.windows.lock().unwrap().get(&window).map(|record| record.state.scale).unwrap_or(0.0);
    if scale > 0.0 { scale } else { self.primary_scale() }
  }

  pub fn primary_scale(&self) -> f64 {
    let displays = self.displays.lock().unwrap();
    displays.iter().find(|display| display.primary).or(displays.first()).map(|display| display.scale).unwrap_or(1.0)
  }

  pub fn primary_monitor(&self) -> Option<Monitor> {
    let displays = self.displays.lock().unwrap();
    displays.iter().find(|display| display.primary).or(displays.first()).map(Display::monitor)
  }

  pub fn available_monitors(&self) -> Vec<Monitor> {
    self.displays.lock().unwrap().iter().map(Display::monitor).collect()
  }

  /// The monitor with the physical point (`x`, `y`)
  pub fn monitor_from_point(&self, x: f64, y: f64) -> Option<Monitor> {
    let displays = self.displays.lock().unwrap();
    displays.iter().find(|display| display.contains(x / display.scale, y / display.scale)).map(Display::monitor)
  }

  /// The theme pages have, the app's or, when it follows the desktop, the desktop's
  pub fn theme(&self) -> Theme {
    if self.dark.load(Ordering::Relaxed) { Theme::Dark } else { Theme::Light }
  }

  /// Chromium has one theme for all pages, which `prefers-color-scheme` follows
  pub fn set_theme(&self, theme: Option<Theme>) {
    let theme = match theme {
      Some(Theme::Dark) => "dark",
      Some(Theme::Light) => "light",
      _ => "system",
    };
    self.send(json!({ "op": "theme", "theme": theme }));
  }

  pub fn pointer(&self) -> Result<Pointer> {
    let (point, _) = self.host.request("cursor", json!({})).map_err(|_| Error::FailedToGetCursorPosition)?;
    let (x, y) = (point["x"].as_f64().unwrap_or(0.0), point["y"].as_f64().unwrap_or(0.0));
    let scale = {
      let displays = self.displays.lock().unwrap();
      displays.iter().find(|display| display.contains(x, y)).map(|display| display.scale)
    }
    .unwrap_or_else(|| self.primary_scale());
    Ok(Pointer {
      position: PhysicalPosition::new(x * scale, y * scale),
      buttons: point["buttons"].as_u64().unwrap_or(0) as u32,
    })
  }

  /// Which of the pointer's buttons are down, as a bit mask like `Pointer::buttons`, without
  /// waiting for Electron
  pub fn buttons(&self) -> u32 {
    self.buttons.load(Ordering::Relaxed)
  }

  pub fn cursor_position(&self) -> Result<PhysicalPosition<f64>> {
    self.pointer().map(|pointer| pointer.position)
  }

  fn set_displays(&self, value: &Value) {
    if let Some(list) = value.as_array() {
      *self.displays.lock().unwrap() = list.iter().filter_map(Display::from_json).collect();
    }
  }
}

/// Whether Chromium can sandbox its processes: through user namespaces, or else its setuid
/// `chrome-sandbox` helper, owned by root, next to Electron. Without either Chromium won't start.
/// An AppImage has the helper but mounts it without setuid, and Ubuntu 23.10 and later keep user
/// namespaces from apps AppArmor has no profile for
fn sandbox_available(executable: &std::path::Path) -> bool {
  use std::os::unix::fs::{MetadataExt, PermissionsExt};
  let read = |path: &str| std::fs::read_to_string(path).ok().map(|value| value.trim().to_owned());
  let namespaces = read("/proc/sys/kernel/apparmor_restrict_unprivileged_userns").as_deref() != Some("1")
    && read("/proc/sys/kernel/unprivileged_userns_clone").as_deref() != Some("0")
    && read("/proc/sys/user/max_user_namespaces").as_deref() != Some("0");
  if namespaces {
    return true;
  }
  let helper = executable.with_file_name("chrome-sandbox");
  std::env::var_os("APPIMAGE").is_none()
    && std::fs::metadata(&helper).is_ok_and(|metadata| {
      metadata.uid() == 0 && metadata.permissions().mode() & 0o4000 != 0 && metadata.permissions().mode() & 0o001 != 0
    })
}

fn local_data_dir() -> Option<PathBuf> {
  std::env::var_os("XDG_DATA_HOME")
    .map(PathBuf::from)
    .filter(|dir| dir.is_absolute())
    .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share")))
}

/// Sends user events to the event loop
pub struct EventProxy<T: UserEvent> {
  sender: Sender<Message<T>>,
}

impl<T: UserEvent> Clone for EventProxy<T> {
  fn clone(&self) -> Self {
    Self { sender: self.sender.clone() }
  }
}

impl<T: UserEvent> fmt::Debug for EventProxy<T> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("EventProxy").finish_non_exhaustive()
  }
}

impl<T: UserEvent> EventLoopProxy<T> for EventProxy<T> {
  fn send_event(&self, event: T) -> Result<()> {
    self.sender.send(Message::User(event)).map_err(|_| Error::FailedToSendMessage)
  }
}

/// The webview that asked for a new window
#[derive(Debug)]
pub struct NewWindowOpener {
  pub webview: u32,
}

/// A handle to the runtime, usable from any thread
pub struct ElectronRuntimeHandle<T: UserEvent> {
  pub(crate) context: Context<T>,
}

impl<T: UserEvent> Clone for ElectronRuntimeHandle<T> {
  fn clone(&self) -> Self {
    Self { context: self.context.clone() }
  }
}

impl<T: UserEvent> fmt::Debug for ElectronRuntimeHandle<T> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("ElectronRuntimeHandle").finish_non_exhaustive()
  }
}

impl<T: UserEvent> RuntimeHandle<T> for ElectronRuntimeHandle<T> {
  type Runtime = ElectronRuntime<T>;

  fn create_proxy(&self) -> EventProxy<T> {
    EventProxy { sender: self.context.sender.clone() }
  }

  fn request_exit(&self, code: i32) -> Result<()> {
    self.context.sender.send(Message::RequestExit(code)).map_err(|_| Error::FailedToSendMessage)
  }

  fn create_window<F: Fn(RawWindow) + Send + 'static>(
    &self,
    pending: PendingWindow<T, ElectronRuntime<T>>,
    _after_window_creation: Option<F>,
  ) -> Result<DetachedWindow<T, ElectronRuntime<T>>> {
    window::create_window(&self.context, pending)
  }

  fn create_webview(
    &self,
    window_id: WindowId,
    pending: PendingWebview<T, ElectronRuntime<T>>,
  ) -> Result<DetachedWebview<T, ElectronRuntime<T>>> {
    webview::create_webview(&self.context, window_id, pending)
  }

  fn run_on_main_thread<F: FnOnce() + Send + 'static>(&self, f: F) -> Result<()> {
    self.context.run_on_main_thread(f)
  }

  fn display_handle(&self) -> std::result::Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
    Err(raw_window_handle::HandleError::NotSupported)
  }

  fn primary_monitor(&self) -> Result<Option<Monitor>> {
    Ok(self.context.primary_monitor())
  }

  fn monitor_from_point(&self, x: f64, y: f64) -> Result<Option<Monitor>> {
    Ok(self.context.monitor_from_point(x, y))
  }

  fn available_monitors(&self) -> Result<Vec<Monitor>> {
    Ok(self.context.available_monitors())
  }

  fn cursor_position(&self) -> Result<PhysicalPosition<f64>> {
    self.context.cursor_position()
  }

  fn set_theme(&self, theme: Option<Theme>) {
    self.context.set_theme(theme);
  }

  fn set_device_event_filter(&self, _filter: DeviceEventFilter) {}

  fn custom_scheme_url(&self, scheme: &str, _https: bool) -> String {
    format!("{scheme}://localhost")
  }

  fn webview_version(&self) -> Result<String> {
    Ok(self.context.version.clone())
  }
}

/// The runtime
pub struct ElectronRuntime<T: UserEvent> {
  context: Context<T>,
  receiver: Receiver<Message<T>>,
  messages: Option<std::os::unix::net::UnixStream>,
  questions: Option<std::os::unix::net::UnixStream>,
}

impl<T: UserEvent> fmt::Debug for ElectronRuntime<T> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("ElectronRuntime").finish_non_exhaustive()
  }
}

impl<T: UserEvent> ElectronRuntime<T> {
  fn init(args: RuntimeInitArgs<Electron>) -> Result<Self> {
    let attrs = args.runtime_init_attrs;
    let name = attrs.name.clone().or(args.app_id.clone());
    let data_directory = attrs.data_directory.clone().or_else(|| local_data_dir().map(|dir| dir.join(&args.identifier).join("electron")));
    let executable = attrs.resolve_executable(name.as_deref());
    let mut electron_args = attrs.args.clone();
    // Logged once the loop runs, as the app's logger comes after its runtime
    let mut warnings = Vec::new();
    if !sandbox_available(&executable) {
      warnings.push("Chromium's sandbox can't run here, without user namespaces or its setuid helper, so pages run without it");
      electron_args.push("--no-sandbox".to_owned());
    }
    // The XDG activation token the desktop started the app with, as a switch, which Electron's
    // single instance lock sends on to a running Electron (see host/main.js). Electron takes the
    // environment's for its own first window only
    if let Ok(token) = std::env::var("XDG_ACTIVATION_TOKEN")
      && !token.is_empty()
    {
      electron_args.push(format!("--xdg-activation-token={token}"));
    }
    let webgl_fallback = attrs.webgl_fallback && !electron_args.iter().any(|arg| arg == SWIFTSHADER);
    let start = |ask_webgl: bool, switches: &[String]| -> Result<(host::Started, Value)> {
      let config = json!({
        "schemes": args.custom_schemes,
        "name": name,
        "desktopName": attrs.desktop_name,
        "userData": data_directory,
        "switches": [],
        "webglFallback": ask_webgl,
      });
      let mut started = Host::start(&executable, config, switches)
        .map_err(|error| Error::CreateWindow(format!("failed to start Electron at {}: {error}", executable.display()).into()))?;
      // Electron says it's ready with the displays, which the app may ask for before any window
      let (ready, _) = host::read_message(&mut started.messages)
        .map_err(|error| Error::CreateWindow(format!("Electron didn't start: {error}").into()))?;
      if ready["op"] != "ready" {
        return Err(Error::CreateWindow(format!("Electron sent {ready} before it was ready").into()));
      }
      Ok((started, ready))
    };
    let (mut started, mut ready) = start(webgl_fallback, &electron_args)?;
    if webgl_fallback && ready["webgl"] == false {
      warnings.push("the GPU can't run WebGL here, so pages have it on the CPU, slower, through SwiftShader");
      started.host.quit(0);
      electron_args.push(SWIFTSHADER.to_owned());
      (started, ready) = start(false, &electron_args)?;
    }
    let messages = started.messages;
    let (sender, receiver) = mpsc::channel();
    for warning in warnings {
      let _ = sender.send(Message::Task(Box::new(move || log::warn!("tauri-runtime-electron: {warning}"))));
    }
    let context = Context(Arc::new(Shared {
      host: started.host,
      sender,
      main_thread: std::thread::current().id(),
      next_id: AtomicU32::new(1),
      windows: Mutex::new(HashMap::new()),
      window_ids: Mutex::new(HashMap::new()),
      webviews: Mutex::new(HashMap::new()),
      displays: Mutex::new(Vec::new()),
      buttons: AtomicU32::new(0),
      dark: AtomicBool::new(ready["dark"].as_bool().unwrap_or(false)),
      version: ready["version"].as_str().unwrap_or_default().to_owned(),
    }));
    context.set_displays(&ready["displays"]);
    let mut runtime = Self { context, receiver, messages: Some(messages), questions: Some(started.questions) };
    runtime.start_readers();
    Ok(runtime)
  }

  fn start_readers(&mut self) {
    if let Some(mut messages) = self.messages.take() {
      let context = self.context.clone();
      std::thread::Builder::new()
        .name("electron-messages".into())
        .spawn(move || {
          while let Ok((message, body)) = host::read_message(&mut messages) {
            match message["op"].as_str() {
              Some("reply") => context.host.reply(&message, body),
              _ => {
                if context.sender.send(Message::Host(message, body)).is_err() {
                  break;
                }
              }
            }
          }
          let _ = context.sender.send(Message::HostGone);
        })
        .expect("failed to start the Electron message thread");
    }
    if let Some(mut questions) = self.questions.take() {
      let context = self.context.clone();
      std::thread::Builder::new()
        .name("electron-questions".into())
        .spawn(move || {
          while let Ok(question) = host::read_question(&mut questions) {
            let answer = webview::answer_question(&context, &question);
            if host::answer(&mut questions, &answer).is_err() {
              break;
            }
          }
        })
        .expect("failed to start the Electron question thread");
    }
  }

  /// Handles a message from Electron, on the main thread. Returns false once the loop should stop
  fn on_host_message<F: FnMut(RunEvent<T>)>(&self, message: Value, body: Vec<u8>, callback: &mut F) -> bool {
    let context = &self.context;
    match message["op"].as_str().unwrap_or_default() {
      "window-state" => {
        let id = message["id"].as_u64().unwrap_or_default() as u32;
        let state = window::parse_state(&message["state"]);
        let (label, before) = {
          let mut windows = context.windows.lock().unwrap();
          let Some(record) = windows.get_mut(&id) else { return true };
          let before = std::mem::replace(&mut record.state, state.clone());
          (record.label.clone(), before)
        };
        if before.scale > 0.0 && (before.scale - state.scale).abs() > f64::EPSILON {
          callback(RunEvent::WindowEvent {
            label: label.clone(),
            event: WindowEvent::ScaleFactorChanged { scale_factor: state.scale, new_inner_size: state.inner_size() },
          });
        }
        if before.inner_size() != state.inner_size() {
          callback(RunEvent::WindowEvent { label: label.clone(), event: WindowEvent::Resized(state.inner_size()) });
        }
        if before.outer_position() != state.outer_position() {
          callback(RunEvent::WindowEvent { label, event: WindowEvent::Moved(state.outer_position()) });
        }
      }
      "window-event" => {
        let id = message["id"].as_u64().unwrap_or_default() as u32;
        let Some(label) = context.windows.lock().unwrap().get(&id).map(|record| record.label.clone()) else { return true };
        match message["event"].as_str().unwrap_or_default() {
          "focused" => {
            let focused = message["value"].as_bool().unwrap_or(false);
            callback(RunEvent::WindowEvent { label, event: WindowEvent::Focused(focused) });
          }
          "close-requested" => {
            let (signal_tx, signal_rx) = mpsc::channel();
            callback(RunEvent::WindowEvent { label, event: WindowEvent::CloseRequested { signal_tx } });
            if !signal_rx.try_iter().any(|prevent| prevent) {
              context.send(json!({ "op": "window-destroy", "id": id }));
            }
          }
          "destroyed" => {
            context.windows.lock().unwrap().remove(&id);
            context.window_ids.lock().unwrap().retain(|_, window| *window != id);
            context.webviews.lock().unwrap().retain(|_, webview| webview.window != id);
            callback(RunEvent::WindowEvent { label, event: WindowEvent::Destroyed });
            if context.windows.lock().unwrap().is_empty() {
              return !self.exit_requested(None, callback);
            }
          }
          _ => {}
        }
      }
      "displays" => context.set_displays(&message["displays"]),
      "buttons" => context.buttons.store(message["buttons"].as_u64().unwrap_or(0) as u32, Ordering::Relaxed),
      "dark" => {
        let dark = message["dark"].as_bool().unwrap_or(false);
        if context.dark.swap(dark, Ordering::Relaxed) != dark {
          let theme = context.theme();
          let labels: Vec<String> = context.windows.lock().unwrap().values().map(|record| record.label.clone()).collect();
          for label in labels {
            callback(RunEvent::WindowEvent { label, event: WindowEvent::ThemeChanged(theme) });
          }
        }
      }
      _ => webview::on_host_message(context, &message, body),
    }
    true
  }

  /// Asks the app whether it may exit. Returns whether it does
  fn exit_requested<F: FnMut(RunEvent<T>)>(&self, code: Option<i32>, callback: &mut F) -> bool {
    let (tx, rx) = mpsc::channel();
    callback(RunEvent::ExitRequested { code, tx });
    if rx.try_iter().any(|action| matches!(action, ExitRequestedEventAction::Prevent)) {
      return false;
    }
    callback(RunEvent::Exit);
    self.context.host.quit(code.unwrap_or(0));
    true
  }

  fn run_loop<F: FnMut(RunEvent<T>) + 'static>(self, mut callback: F) -> i32 {
    callback(RunEvent::Ready);
    callback(RunEvent::Resumed);
    let mut code = 0;
    while let Ok(message) = self.receiver.recv() {
      match message {
        Message::Task(task) => task(),
        Message::User(event) => callback(RunEvent::UserEvent(event)),
        Message::Host(message, body) => {
          if !self.on_host_message(message, body, &mut callback) {
            break;
          }
        }
        Message::RequestExit(exit_code) => {
          if self.exit_requested(Some(exit_code), &mut callback) {
            code = exit_code;
            break;
          }
        }
        Message::HostGone => {
          callback(RunEvent::Exit);
          break;
        }
      }
      callback(RunEvent::MainEventsCleared);
    }
    code
  }
}

impl<T: UserEvent> Runtime<T> for ElectronRuntime<T> {
  type WindowDispatcher = ElectronWindowDispatcher<T>;
  type WebviewDispatcher = ElectronWebviewDispatcher<T>;
  type Handle = ElectronRuntimeHandle<T>;
  type EventLoopProxy = EventProxy<T>;
  type RuntimeWebviewAttributes = ElectronWebviewAttributes;
  type Webview = Webview;
  type RuntimeInitAttrs = Electron;
  type WindowOpener = NewWindowOpener;

  fn new(args: RuntimeInitArgs<Electron>) -> Result<Self> {
    Self::init(args)
  }

  fn new_any_thread(args: RuntimeInitArgs<Electron>) -> Result<Self> {
    Self::init(args)
  }

  fn create_proxy(&self) -> EventProxy<T> {
    EventProxy { sender: self.context.sender.clone() }
  }

  fn handle(&self) -> ElectronRuntimeHandle<T> {
    ElectronRuntimeHandle { context: self.context.clone() }
  }

  fn create_window<F: Fn(RawWindow) + Send + 'static>(
    &self,
    pending: PendingWindow<T, Self>,
    _after_window_creation: Option<F>,
  ) -> Result<DetachedWindow<T, Self>> {
    window::create_window(&self.context, pending)
  }

  fn create_webview(&self, window_id: WindowId, pending: PendingWebview<T, Self>) -> Result<DetachedWebview<T, Self>> {
    webview::create_webview(&self.context, window_id, pending)
  }

  fn primary_monitor(&self) -> Option<Monitor> {
    self.context.primary_monitor()
  }

  fn monitor_from_point(&self, x: f64, y: f64) -> Option<Monitor> {
    self.context.monitor_from_point(x, y)
  }

  fn available_monitors(&self) -> Vec<Monitor> {
    self.context.available_monitors()
  }

  fn cursor_position(&self) -> Result<PhysicalPosition<f64>> {
    self.context.cursor_position()
  }

  fn set_theme(&self, theme: Option<Theme>) {
    self.context.set_theme(theme);
  }

  fn set_device_event_filter(&mut self, _filter: DeviceEventFilter) {}

  fn run_iteration<F: FnMut(RunEvent<T>) + 'static>(&mut self, mut callback: F) {
    while let Ok(message) = self.receiver.try_recv() {
      match message {
        Message::Task(task) => task(),
        Message::User(event) => callback(RunEvent::UserEvent(event)),
        Message::Host(message, body) => {
          self.on_host_message(message, body, &mut callback);
        }
        Message::RequestExit(code) => {
          self.exit_requested(Some(code), &mut callback);
        }
        Message::HostGone => callback(RunEvent::Exit),
      }
    }
    callback(RunEvent::MainEventsCleared);
  }

  fn run_return<F: FnMut(RunEvent<T>) + 'static>(self, callback: F) -> i32 {
    self.run_loop(callback)
  }

  fn run<F: FnMut(RunEvent<T>) + 'static>(self, callback: F) {
    let code = self.run_loop(callback);
    std::process::exit(code);
  }
}
