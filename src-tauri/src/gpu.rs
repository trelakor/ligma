//! Recovery when Figma's canvas loses the GPU. If the WebGL context (or
//! WebGPU device) Figma draws with is lost, or a new one can't be made,
//! Figma keeps running but draws none of the file's content again. The
//! system webview can also give up on the GPU for the whole app after it
//! fails, so every tab stays blank until Ligma quits.
//!
//! `PAGE_JS` watches for that and reports it through `SIGNAL_HOST`. The
//! first time in a while, `on_signal` reloads the tab, which makes a fresh
//! context. If the tab fails again soon after, Ligma restarts, reopening
//! its tabs. A failure right after such a restart only says what's wrong,
//! so a broken graphics driver can't keep restarting Ligma

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Manager, Url};

/// Origin of the links `PAGE_JS` opens to report a lost or failed GPU
pub const SIGNAL_HOST: &str = "gpu.ligma.invalid";

/// A tab that fails again this soon after being reloaded for it restarts
/// Ligma
const RELOAD_WINDOW: Duration = Duration::from_secs(2 * 60);

/// Within this long of restarting for the GPU, Ligma doesn't restart for it
/// again
const RESTART_WINDOW: Duration = Duration::from_secs(5 * 60);

/// When Ligma last restarted for the GPU, in seconds since the epoch, kept
/// in the config folder for the next launch
const RESTART_FILE: &str = "gpu-restart.txt";

/// When each tab was last reloaded for the GPU
static RELOADED: Mutex<Option<HashMap<u32, Instant>>> = Mutex::new(None);

/// Restarting, or said it can't, so later reports are ignored
static GAVE_UP: AtomicBool = AtomicBool::new(false);

/// Watches the contexts Figma draws with. A WebGL context lost and not
/// restored within a few seconds, a WebGPU device lost and not replaced,
/// or a WebGL context that can't be made at all is reported once per page.
/// Contexts Figma loses on purpose, or on canvases no longer in the page,
/// don't count
pub const PAGE_JS: &str = r#"(() => {
  if (window.top !== window) return;
  const GRACE = 3000;
  let reported = false;
  const report = (what) => {
    if (reported) return;
    reported = true;
    const url = "https://gpu.ligma.invalid/" + what;
    if (navigator.userAgent.includes("Mac")) {
      const frame = document.createElement("iframe");
      frame.style.display = "none";
      frame.src = url;
      document.documentElement.appendChild(frame);
      setTimeout(() => frame.remove(), 1000);
    } else {
      window.open(url, "_blank");
    }
  };

  const WEBGL = ["webgl", "webgl2", "experimental-webgl"];
  const watched = new WeakSet();
  const withContext = new WeakSet();
  const onPurpose = new WeakSet();
  const watch = (canvas) => {
    if (watched.has(canvas)) return;
    watched.add(canvas);
    let timer = 0;
    canvas.addEventListener("webglcontextlost", () => {
      if (onPurpose.has(canvas)) return;
      clearTimeout(timer);
      timer = setTimeout(() => {
        if (canvas.isConnected && !onPurpose.has(canvas)) report("lost");
      }, GRACE);
    });
    canvas.addEventListener("webglcontextrestored", () => clearTimeout(timer));
  };

  // A WebGL context that can't be made counts only if no other is made
  // soon after, as Figma may fall back from webgl2 to webgl. Probes that
  // turn down software rendering don't count either
  let lastWebgl = 0;
  for (const Canvas of [window.HTMLCanvasElement, window.OffscreenCanvas]) {
    const getContext = Canvas?.prototype.getContext;
    if (!getContext) continue;
    Canvas.prototype.getContext = function (type, ...rest) {
      const had = withContext.has(this);
      const context = getContext.call(this, type, ...rest);
      if (context) withContext.add(this);
      if (WEBGL.includes(type)) {
        if (context) {
          lastWebgl = performance.now();
          if (this instanceof HTMLCanvasElement) watch(this);
        } else if (!had && !rest[0]?.failIfMajorPerformanceCaveat) {
          const failedAt = performance.now();
          setTimeout(() => {
            if (lastWebgl < failedAt) report("failed");
          }, GRACE);
        }
      }
      return context;
    };
  }

  for (const Context of [window.WebGLRenderingContext, window.WebGL2RenderingContext]) {
    const getExtension = Context?.prototype.getExtension;
    if (!getExtension) continue;
    Context.prototype.getExtension = function (name) {
      const extension = getExtension.call(this, name);
      if (extension && String(name).toLowerCase().includes("lose_context") && !extension.__ligmaWatched) {
        const canvas = this.canvas;
        const loseContext = extension.loseContext;
        extension.loseContext = function () {
          onPurpose.add(canvas);
          return loseContext.call(this);
        };
        const restoreContext = extension.restoreContext;
        extension.restoreContext = function () {
          onPurpose.delete(canvas);
          return restoreContext.call(this);
        };
        Object.defineProperty(extension, "__ligmaWatched", { value: true });
      }
      return extension;
    };
  }

  const requestDevice = window.GPUAdapter?.prototype.requestDevice;
  if (requestDevice) {
    let lastDevice = 0;
    window.GPUAdapter.prototype.requestDevice = async function (...args) {
      const device = await requestDevice.apply(this, args);
      lastDevice = performance.now();
      device.lost.then((info) => {
        if (info?.reason === "destroyed") return;
        const lostAt = performance.now();
        setTimeout(() => {
          if (lastDevice < lostAt) report("lost");
        }, GRACE);
      });
      return device;
    };
  }
})()"#;

/// Tab `id` lost the GPU (`/lost`) or couldn't get it (`/failed`). Off the
/// main thread, as the webview's own callback is still deciding on the page
pub fn on_signal(app: &AppHandle, id: u32, url: &Url) {
    let what = url.path().trim_start_matches('/').to_owned();
    if !matches!(what.as_str(), "lost" | "failed") || GAVE_UP.load(Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || recover(&app, id, &what));
}

fn recover(app: &AppHandle, id: u32, what: &str) {
    let now = Instant::now();
    let again = {
        let mut reloaded = RELOADED.lock().unwrap();
        let reloaded = reloaded.get_or_insert_with(HashMap::new);
        reloaded.retain(|_, at| now.duration_since(*at) < RELOAD_WINDOW);
        let again = reloaded.contains_key(&id);
        if !again {
            reloaded.insert(id, now);
        }
        again
    };
    if !again {
        log::warn!("Tab {id}'s GPU context {what}, reloading it");
        crate::tabs::reload(app, id);
        return;
    }
    if GAVE_UP.swap(true, Ordering::SeqCst) {
        return;
    }
    if restarted_within(app, RESTART_WINDOW) {
        log::error!("Tab {id}'s GPU context {what} again after restarting for it");
        crate::prompt::show(
            app,
            "Figma Can't Use the Graphics Card",
            "Figma stopped drawing because the graphics card stopped responding, and restarting Ligma didn't fix it. Restarting your computer or updating its graphics driver may help",
            &["OK"],
            |_| {},
        );
        return;
    }
    log::error!("Tab {id}'s GPU context {what} again after reloading, restarting Ligma");
    remember_restart(app);
    crate::tabs::save_session_for_restart(app);
    crate::updater::relaunch(app);
}

fn seconds_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

fn remember_restart(app: &AppHandle) {
    if let Ok(dir) = app.path().app_config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(RESTART_FILE), seconds_now().to_string());
    }
}

/// Whether Ligma restarted for the GPU less than `within` ago
pub fn restarted_within(app: &AppHandle, within: Duration) -> bool {
    app.path()
        .app_config_dir()
        .ok()
        .and_then(|dir| std::fs::read_to_string(dir.join(RESTART_FILE)).ok())
        .and_then(|text| text.trim().parse::<u64>().ok())
        .is_some_and(|at| seconds_now().saturating_sub(at) < within.as_secs())
}
