// Runs in Figma tabs before Figma's own code. Figma draws a screenshot in
// its next animation frame, and a hidden page gets none, so
// `window.__ligmaFrames(work)` runs the frames the page waits for until the
// promise `work` settles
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
})();
