// Tauri's drag regions as Chromium's own: `data-tauri-drag-region` as
// `app-region`, with the meaning Tauri's `drag.js` gives its values. A bare
// or `"true"` region drags by itself, not by what's in it, but for what
// clicks pass through (`pointer-events: none`, with all between it and the
// region too), as a click there is the region's; `"deep"` drags by
// everything in it but clickable elements and what's in them; `"false"`
// doesn't drag. A clickable element with the attribute is a region itself
//
// Chromium takes the mouse in an `app-region: drag` area for the window, so
// the page, and Tauri's `drag.js` with it, sees no events there
(function () {
  if (window.__TAURI_ELECTRON_DRAG_REGIONS__) {
    return;
  }
  window.__TAURI_ELECTRON_DRAG_REGIONS__ = true;
  // Tauri's `isClickableElement`
  const clickable = 'a, button, input, select, textarea, label, summary, [contenteditable]:not([contenteditable="false"]), [tabindex]:not([tabindex="-1"]), [role="button"], [role="link"], [role="menuitem"], [role="tab"], [role="checkbox"], [role="radio"], [role="switch"], [role="option"]';
  const sheet = new CSSStyleSheet();
  // `app-region` isn't inherited, and an element without one drags with
  // the region under it, so everything in a region is given its own. The
  // last rule outweighs the rest, for regions inside regions
  sheet.replaceSync(`
    [data-tauri-drag-region] * { app-region: no-drag; }
    [data-tauri-drag-region="deep"] * { app-region: drag; }
    [data-tauri-drag-region="deep"] :where(${clickable}),
    [data-tauri-drag-region="deep"] :where(${clickable}) * { app-region: no-drag; }
    [data-tauri-drag-region="deep"] :where([data-tauri-drag-region=""], [data-tauri-drag-region="true"]) * { app-region: no-drag; }
    [data-tauri-drag-region="false"], [data-tauri-drag-region="false"] * { app-region: no-drag; }
    [data-tauri-drag-region] [data-tauri-drag-through] { app-region: drag; }
    [data-tauri-drag-region]:not([data-tauri-drag-region="false"]) { app-region: drag; }
  `);
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  // What clicks pass through, which computed styles alone tell
  const through = (element) => getComputedStyle(element).pointerEvents === "none";
  const self = (element) => {
    const value = element.getAttribute("data-tauri-drag-region");
    return value === "" || value === "true";
  };
  const mark = () => {
    for (const element of document.querySelectorAll("[data-tauri-drag-region] *")) {
      let all = through(element);
      let parent = element.parentElement;
      for (; all && parent && !parent.hasAttribute("data-tauri-drag-region"); parent = parent.parentElement) {
        all = through(parent);
      }
      // Only a region that drags by itself gets the click
      all = all && !!parent && self(parent);
      if (all !== element.hasAttribute("data-tauri-drag-through")) {
        element.toggleAttribute("data-tauri-drag-through", all);
      }
    }
  };
  let queued = false;
  const run = () => {
    if (!queued) return;
    queued = false;
    mark();
  };
  // A window not yet shown draws no frames, so a timer runs it there
  const queue = () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(run);
    setTimeout(run, 100);
  };
  // The document has no root element yet this early, so it's watched itself
  new MutationObserver(queue).observe(document, {
    subtree: true,
    childList: true,
    attributes: true,
    attributeFilter: ["class", "style", "hidden", "data-tauri-drag-region"],
  });
  addEventListener("DOMContentLoaded", queue);
  addEventListener("load", queue);
  document.addEventListener("visibilitychange", queue);
})();
