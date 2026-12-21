//! Keeps a Figma file from sitting on its loading screen for good when one
//! of its downloads fails
//!
//! Figma starts its editor from `compiled_wasm.js` (static.figma.com),
//! added by a `<script>` whose `onload` is all the load waits for: if that
//! download fails, from a dropped connection or WebView2 changing how it
//! verifies certificates as it starts, nothing notices, and the progress
//! bar, an animation on a timer, runs to its end and stays there. The
//! bundler's scripts in the page's HTML fail the same way: the failed tag
//! stays, and the bundler, finding it, waits two minutes on it
//!
//! `PAGE_JS` downloads again, in a new tag, a figma.com script or
//! stylesheet that failed without a handler of its own (the bundler's
//! have one, and Figma tries those again), then fires `load` on the failed
//! tag, which is what its waiter listens for. If that keeps failing, or a
//! loading screen sits on screen with Figma idle, the tab reloads, at most
//! twice in 10 minutes

/// Runs in Figma tabs
pub const PAGE_JS: &str = r##"(() => {
  if (!/(^|\.)figma\.com$/.test(location.hostname) || window.top !== window) return;
  const FIGMA = /^https:\/\/(www|static)\.figma\.com\//;
  const RETRY_AFTER = [1000, 3000, 8000];
  const LOADING = '[data-testid="file-load-logo"], [data-testid="file-progress-bar"]';
  const RELOADS = "ligmaLoadReloads";
  const MAX_RELOADS = 2;
  const RELOADS_WITHIN = 10 * 60 * 1000;
  // A loading screen on screen this long, without a long task for the last
  // IDLE of it, is stuck. A file loads in under 30 seconds, and a large one
  // keeps the main thread busy as it does
  const STALL_AFTER = 3 * 60 * 1000;
  const IDLE = 60 * 1000;

  const loading = () => !!document.querySelector(LOADING);

  // Waiting to come back online, for one reload rather than one per wait
  let offline = false;
  const reload = () => {
    if (!loading()) return;
    let times = [];
    try {
      times = JSON.parse(sessionStorage.getItem(RELOADS)) ?? [];
    } catch {}
    const now = Date.now();
    times = times.filter((time) => now - time < RELOADS_WITHIN);
    if (times.length >= MAX_RELOADS) return;
    if (!navigator.onLine) {
      if (!offline) addEventListener("online", () => ((offline = false), reload()), { once: true });
      offline = true;
      return;
    }
    // Figma would ask first, so leave it to the user
    if (window.__ligmaCanRest?.() === false) return;
    try {
      sessionStorage.setItem(RELOADS, JSON.stringify([...times, now]));
    } catch {
      return;
    }
    location.reload();
  };

  const COPIED = ["type", "crossorigin", "integrity", "referrerpolicy", "media", "nomodule"];
  // `place` is the failed stylesheet tag the next one takes the place of
  const retry = (failed, script, url, attempt, place = failed) => {
    if (attempt >= RETRY_AFTER.length) {
      if (place !== failed) place.remove();
      return reload();
    }
    setTimeout(() => {
      const again = document.createElement(script ? "script" : "link");
      for (const name of COPIED) {
        const value = failed.getAttribute(name);
        if (value != null) again.setAttribute(name, value);
      }
      again.nonce = failed.nonce;
      if (script) again.src = url;
      else {
        again.rel = "stylesheet";
        again.href = url;
      }
      // Listeners rather than `onload`/`onerror`, which the bundler sets on
      // a tag it finds for its chunk, and which would end the retries
      handled.add(again);
      again.addEventListener("load", () => failed.dispatchEvent(new Event("load")), { once: true });
      again.addEventListener(
        "error",
        () => {
          if (script) again.remove();
          retry(failed, script, url, attempt + 1, again);
        },
        { once: true },
      );
      // A stylesheet keeps its place among the others, which decides which
      // of their rules win
      if (!script && place.isConnected) {
        place.before(again);
        place.remove();
      } else document.head.append(again);
    }, RETRY_AFTER[attempt]);
  };

  const handled = new WeakSet();
  addEventListener(
    "error",
    (event) => {
      const element = event.target;
      const script = element instanceof HTMLScriptElement;
      if (!script && !(element instanceof HTMLLinkElement && element.relList.contains("stylesheet"))) return;
      const url = script ? element.src : element.href;
      if (!FIGMA.test(url) || element.onerror || handled.has(element)) return;
      handled.add(element);
      // So the bundler, looking for the chunk's tag, loads it anew rather
      // than wait on this one
      if (script) element.remove();
      retry(element, script, url, 0);
    },
    true,
  );

  let busy = performance.now();
  try {
    new PerformanceObserver(() => (busy = performance.now())).observe({ type: "longtask" });
  } catch {}
  // Time on screen only: a hidden tab's page runs slowly, and a tab
  // loading behind others has all the time it needs
  let since = null;
  // Hidden and shown again between checks counts from the showing
  document.addEventListener("visibilitychange", () => (since = null));
  setInterval(() => {
    if (document.visibilityState !== "visible" || !loading()) {
      since = null;
      return;
    }
    const now = performance.now();
    since ??= now;
    if (now - since >= STALL_AFTER && now - busy >= IDLE) reload();
  }, 5000);
})()"##;
