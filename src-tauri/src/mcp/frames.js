// Runs in Figma tabs before Figma's own code. Figma draws a screenshot in
// its next animation frame, and a hidden page gets none, so
// `window.__ligmaFrames(work)` runs the frames the page waits for until the
// promise `work` settles.
//
// A hidden page's timers run once a second too, however short, and Figma
// waits for one each time it loads a font, say. `window.__ligmaOnTime(work)`
// runs short ones set while the function `work` is at it when they're due
(() => {
  if (window.top !== window || window.__ligmaFrames) return;
  const request = window.requestAnimationFrame.bind(window);
  const cancel = window.cancelAnimationFrame.bind(window);
  const waiting = new Map();
  window.requestAnimationFrame = (callback) => {
    const id = request((time) => {
      waiting.delete(id);
      callback(time);
    });
    waiting.set(id, callback);
    return id;
  };
  window.cancelAnimationFrame = (id) => {
    waiting.delete(id);
    cancel(id);
  };
  window.__ligmaFrames = async (work) => {
    let done = false;
    const settled = work.finally(() => (done = true));
    // Its error goes to who awaits it below
    settled.catch(() => {});
    // A hidden tab holds back timers, but not messages
    const turns = new MessageChannel();
    let next;
    turns.port1.onmessage = () => next();
    while (!done) {
      if (document.hidden) {
        for (const [id, callback] of [...waiting]) {
          // One before it may have cancelled it
          if (!waiting.delete(id)) continue;
          cancel(id);
          try {
            callback(performance.now());
          } catch (error) {
            console.error(error);
          }
        }
      }
      await new Promise((resolve) => {
        next = resolve;
        // Shown again, the page has frames of its own
        if (document.hidden) turns.port2.postMessage(0);
        else setTimeout(resolve, 50);
      });
    }
    turns.port1.close();
    return settled;
  };

  const SHORT = 50;
  const later = window.setTimeout.bind(window);
  const forget = window.clearTimeout.bind(window);
  const timers = new Map();
  const ticks = new MessageChannel();
  let working = 0;
  let ticking = false;
  const tick = () => {
    if (ticking || !timers.size) return;
    ticking = true;
    ticks.port2.postMessage(0);
  };
  ticks.port1.onmessage = () => {
    ticking = false;
    const now = performance.now();
    for (const [id, { due, run }] of [...timers]) {
      // One before it may have cleared it
      if (due > now || !timers.delete(id)) continue;
      forget(id);
      try {
        run();
      } catch (error) {
        console.error(error);
      }
    }
    tick();
  };
  window.setTimeout = (callback, delay, ...args) => {
    const wait = Math.max(0, Number(delay) || 0);
    if (!working || !document.hidden || wait > SHORT || typeof callback !== "function") return later(callback, delay, ...args);
    const run = () => callback.apply(window, args);
    const id = later(() => {
      timers.delete(id);
      run();
    }, wait);
    timers.set(id, { due: performance.now() + wait, run });
    tick();
    return id;
  };
  window.clearTimeout = (id) => {
    timers.delete(id);
    forget(id);
  };
  window.__ligmaOnTime = async (work) => {
    working++;
    try {
      return await work();
    } finally {
      working--;
    }
  };
})();
