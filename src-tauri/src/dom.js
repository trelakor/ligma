(() => {
  if (!/(^|\.)figma\.com$/.test(location.hostname) || window.top !== window || window.__ligmaDom) return;
  // Changes at once past which everything's looked for again, rather than
  // each change looked through, as while a file loads
  const MANY = 200;
  const EDITOR = "data-ligma-editor";

  // By selector: `{ selector, found, stale }`, `stale` once what's found
  // may no longer be the first there is
  const kept = new Map();
  // The attributes the selectors go by, each with the parts of selectors
  // that name it: `[{ entry, part }]`
  const byName = new Map();
  // All the selectors that aren't stale as one, to look through what's added
  // once, and the parts by attribute
  let any = null;
  const anyPart = new Map();
  const spoil = (entry) => {
    entry.stale = true;
    entry.found = null;
    any = null;
  };

  const added = (node) => {
    any ??= [...kept.values()].filter((entry) => !entry.stale).map((entry) => entry.selector).join(", ");
    if (!any || !(node.matches(any) || (node.firstElementChild && node.querySelector(any)))) return;
    for (const entry of kept.values()) if (!entry.stale && (node.matches(entry.selector) || node.querySelector(entry.selector))) spoil(entry);
  };
  const altered = (node, name) => {
    if (!node.matches(anyPart.get(name))) return;
    for (const { entry, part } of byName.get(name)) if (!entry.stale && entry.found !== node && node.matches(part)) spoil(entry);
  };
  const read = (records) => {
    if (!records.length) return;
    const many = records.length > MANY;
    let elements = false;
    for (const record of records) {
      if (record.type === "attributes") {
        if (!many) altered(record.target, record.attributeName);
        continue;
      }
      elements = true;
      if (many) break;
      for (const node of record.addedNodes) if (node.nodeType === Node.ELEMENT_NODE) added(node);
    }
    // What's gone from the page isn't kept from being let go of
    for (const entry of kept.values()) if (many || (entry.found && !entry.found.isConnected)) spoil(entry);
    mark();
    if (elements) tell();
  };

  // Whether there's a canvas to edit on, said on <body> before the page is
  // next drawn, for styles to go by. `body:has(.gpu-view-content)` had the
  // browser style all of the page again each time anything was added to it
  const mark = () => {
    const { body } = document;
    const editor = !!find('[class~="gpu-view-content"]');
    if (body && body.hasAttribute(EDITOR) !== editor) body.toggleAttribute(EDITOR, editor);
  };

  // `document`, not its <html>: WebView2 runs this before there is one
  const observer = new MutationObserver(read);
  const observe = () => {
    const names = [...byName.keys()];
    observer.observe(document, { childList: true, subtree: true, ...(names.length ? { attributes: true, attributeFilter: names } : {}) });
  };
  observe();

  const keep = (selector) => {
    const entry = { selector, found: null, stale: true };
    kept.set(selector, entry);
    const known = byName.size;
    for (const part of selector.split(/\s*[>,]\s*/)) {
      for (const [, name] of part.matchAll(/\[([\w-]+)/g)) {
        if (!byName.has(name)) byName.set(name, []);
        byName.get(name).push({ entry, part });
        anyPart.set(name, byName.get(name).map(({ part }) => part).join(", "));
      }
    }
    if (byName.size !== known) observe();
    return entry;
  };
  const find = (selector) => {
    // What's changed since the observer last ran counts too
    read(observer.takeRecords());
    const entry = kept.get(selector) ?? keep(selector);
    if (entry.stale || (entry.found && !entry.found.matches(selector))) {
      entry.found = document.querySelector(selector);
      entry.stale = false;
      any = null;
    }
    return entry.found;
  };

  const runs = new Set();
  let queued = false;
  const tell = () => {
    if (queued || !runs.size) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      for (const run of runs) {
        try {
          run();
        } catch (error) {
          console.error("Ligma:", error);
        }
      }
    });
  };
  const changed = (run) => {
    runs.add(run);
    return () => runs.delete(run);
  };

  // Ligma's renderer knows when the view moves. Without it, the wheel over
  // the canvas and dragging on it say so, near enough
  const STILL = 150;
  let moved = -Infinity;
  const onCanvas = (event) => {
    if (event.target?.tagName === "CANVAS" && (event.type !== "pointermove" || event.buttons)) moved = performance.now();
  };
  for (const type of ["wheel", "pointermove", "gesturechange"]) addEventListener(type, onCanvas, { capture: true, passive: true });
  const moving = () => !!window.__ligmaHook?.moving?.() || performance.now() - moved < STILL;

  // Figma's canvas, the largest
  const canvas = () =>
    [...document.querySelectorAll("canvas")].reduce(
      (best, canvas) => (canvas.offsetWidth * canvas.offsetHeight > (best ? best.offsetWidth * best.offsetHeight : 0) ? canvas : best),
      null,
    );

  // Changed in another tab, or while this one was frozen and missed it
  const follow = (key, run) => {
    const sync = () => {
      try {
        const stored = JSON.parse(localStorage.getItem(key));
        if (stored) run(stored);
      } catch {}
    };
    addEventListener("storage", (event) => event.key === key && sync());
    document.addEventListener("visibilitychange", () => document.visibilityState === "visible" && sync());
  };

  Object.defineProperty(window, "__ligmaDom", { value: { find, changed, moving, canvas, follow } });
})();
