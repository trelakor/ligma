// Experimental native renderer, the page side (see native_renderer.rs). Sets
// up `window.__ligmaNative` in a Figma file tab, which tells Ligma where the
// view is, and reads images, custom effects' code and exports for it
//
// `eval` can't wait for a promise or carry much at once, so bulk results
// (image bytes, exports) are kept here under a key, and handed to Ligma as
// each is done through an address on this site that Ligma answers itself
// (see `pushTo`). Where that can't be, Ligma asks for their `status`, reads
// them in `slice`s and `drop`s them
(() => {
  if (window.__ligmaNative) return "ready";
  if (location.hostname !== "www.figma.com" || window.top !== window) return "unavailable";

  // Figma's modules by what their source has. page_hook.js takes them as
  // Figma runs them, where it was there to
  const PACKAGER = "_tryS3ArtifactFallback";
  const STATUSES = "knownCodeComponentIds(){";
  const PREFERENCES = "get activeCanvasPixelPreview(){";
  const CANVAS_VIEW = "get shouldStayZoomedToFit(){";
  const marked = new Map([PACKAGER, STATUSES, PREFERENCES, CANVAS_VIEW].map((marker) => [marker, []]));
  let figmaRequire;
  let looking = null;
  // Else found in the page's idle time (see `look` in modules.rs), from this
  // long after the page began, in ms
  const LOOKED_FOR = 15000;
  const modulesWith = (marker) => {
    if (performance.now() < LOOKED_FOR) return [];
    looking ??= window.__ligmaModules?.look((source, id, require) => {
      figmaRequire = require;
      for (const [marker, ids] of marked) if (source.includes(marker)) ids.push(id);
    });
    looking?.soon();
    return marked.get(marker);
  };
  // Only modules Figma has loaded already are asked for
  const exportsWith = function* (marker) {
    const taken = window.__ligmaModules?.taken.get(marker);
    if (taken) yield taken;
    for (const id of modulesWith(marker)) yield figmaRequire(id);
  };
  // The first of the exports of modules with `marker` that has a function
  // `name`
  const exportWith = (marker, name) => {
    for (const exports of exportsWith(marker)) {
      for (const key of Object.keys(exports ?? {})) {
        try {
          if (typeof exports[key]?.[name] === "function") return exports[key];
        } catch {}
      }
    }
    return null;
  };

  // Figma's packager of custom effects' code, found among its modules by
  // what it does
  let packager = null;
  // The export of a module with `marker` that's a class with method `name`
  const classWith = (marker, name) => {
    for (const exports of exportsWith(marker)) {
      for (const key of Object.keys(exports ?? {})) {
        try {
          if (typeof exports[key]?.prototype?.[name] === "function") return exports[key];
        } catch {}
      }
    }
    return null;
  };
  // Figma exports the packager's class and makes the one it uses when it
  // first needs it, with a store for each effect's status, as made here
  const madePackager = () => {
    const Packager = classWith(PACKAGER, "ensurePackaged");
    const Store = Packager && classWith(STATUSES, "setStatus");
    try {
      return Store ? new Packager(new Store()) : null;
    } catch {
      return null;
    }
  };
  // Waited for, as Ligma, told it isn't there, only asks for an effect again
  // seconds later, and draws nothing of it till then. Not again where it
  // hasn't come by `PACKAGER_COMES` after it was first asked for
  const PACKAGER_COMES = 30000;
  let packagerDue = null;
  const effectPackager = async () => {
    packagerDue ??= performance.now() + PACKAGER_COMES;
    while (!(packager ??= exportWith(PACKAGER, "ensurePackaged") ?? madePackager()) && performance.now() < packagerDue) await new Promise((resolve) => setTimeout(resolve, 100));
    return packager;
  };

  // Figma's pixel preview, as pixels a unit it previews at: 1, 2 for its 2x,
  // or 0 when it's off. Read from Figma's own state, its editor preferences
  // and canvas view, found among its modules by the getters they define
  const SOUGHT_AGAIN = 500;
  let previewState = null;
  let previewSought = -Infinity;
  const figmaState = () => {
    if (!previewState?.view && performance.now() - previewSought > SOUGHT_AGAIN) {
      previewSought = performance.now();
      const prefs = previewState?.prefs ?? exportWith(PREFERENCES, "editorPreferences");
      if (prefs) previewState = { prefs, view: exportWith(CANVAS_VIEW, "canvasViewState") };
    }
    return previewState;
  };
  const pixelPreview = () => {
    figmaState();
    try {
      if (previewState) {
        if (!previewState.prefs.editorPreferences().activeCanvasPixelPreview.getCopy()) return 0;
        return previewState.view?.canvasViewState().activeCanvasRetinaMode.getCopy() ? 2 : 1;
      }
      return localStorage.getItem("active-canvas-pixel-preview") === "1" ? 1 : 0;
    } catch {
      return 0;
    }
  };

  // The rest of what Figma's renderer is told each frame that's Figma's to
  // set: the pixel grid, and outline mode, where Figma's overlay draws the
  // outlines and the renderer only the editor's background, given as
  // 0xRRGGBB, or -1 when it's off
  let outlineColor = { at: -Infinity, value: 0 };
  const themeBackground = () => {
    if (performance.now() - outlineColor.at > 1000) {
      const context = document.createElement("canvas").getContext("2d");
      context.fillStyle = getComputedStyle(document.body).getPropertyValue("--color-bg").trim() || "#2c2c2c";
      const hex = /^#[0-9a-f]{6}$/i.test(context.fillStyle) ? context.fillStyle : "#2c2c2c";
      outlineColor = { at: performance.now(), value: parseInt(hex.slice(1), 16) };
    }
    return outlineColor.value;
  };
  const display = () => {
    const state = figmaState();
    let grid = true;
    let outlines = false;
    try {
      if (state) {
        grid = !!state.prefs.editorPreferences().renderGrid.getCopy();
        outlines = !!state.view?.canvasViewState().showOutlines.getCopy();
      }
    } catch {}
    return { grid, outline: outlines ? themeBackground() : -1 };
  };

  const api = () => {
    try {
      const figma = window.figma;
      return figma?.currentPage && figma.viewport ? figma : null;
    } catch {
      return null;
    }
  };

  // Layout guides. Figma's renderer gets them only as triangles in its main
  // thread's memory, out of reach, so Ligma's given the frames in view that
  // have them, and where, to draw them itself. Those frames are found by
  // walking the page while the browser's idle, the outermost first, and
  // again a while after an edit, as nothing says what it added. Where each
  // is and its guides are read as a frame that changes the scene goes, which
  // takes some 20 us each, so they keep up with what's dragged
  const guides = {
    page: null,
    // By id, each a node and how it was when last read
    frames: new Map(),
    walk: 0,
    walking: false,
    nextWalk: 0,
    edited: false,
    // What was last handed over, as JSON, the part of the canvas it's for,
    // and what's to be next when it's been read between frames
    sent: "",
    area: null,
    ready: null,
    timer: 0,
    // When Figma was last asked which page is shown
    asked: 0,
    // What's selected, the first `CHOSEN` of it, on which page and since when
    chosen: null,
    // Whether more's to be read once what's being read is, and between frames
    // how long at a time
    again: false,
  };
  const CHOSEN = 16;
  const CHOSEN_FOR = 100;
  const READ_FOR = 2;
  // Figma makes a layer of each one selected to say what is, 500 each frame of
  // a drag of as many. Of a lot, that's asked again once a button or key's gone
  // down or up, as only those change it, and else a few times a second
  for (const type of ["pointerdown", "pointerup", "keydown", "keyup"]) addEventListener(type, () => (guides.chosen = null), { capture: true, passive: true });
  const chosenOn = (page) => {
    const { chosen } = guides;
    if (chosen?.page === page.id && performance.now() - chosen.at < CHOSEN_FOR) return chosen.nodes;
    const all = page.selection;
    const nodes = all.slice(0, CHOSEN);
    guides.chosen = all.length > CHOSEN ? { page: page.id, nodes, at: performance.now() } : null;
    return nodes;
  };
  const ASKED_AGAIN = 1000;
  const guidesShown = () => {
    const state = figmaState();
    try {
      return !!(state?.prefs.editorPreferences().showFrameGrids.getCopy() || state?.view?.canvasViewState().showFrameGridsViewOnly?.getCopy());
    } catch {
      return false;
    }
  };
  const gridsOf = (node) => ("layoutGrids" in node ? node.layoutGrids.filter((grid) => grid.visible !== false) : []);
  const crosses = ([x, y, width, height], [left, top, w, h]) => x < left + w && x + width > left && y < top + h && y + height > top;
  const meet = ([x, y, width, height], [left, top, w, h]) => {
    const [l, t] = [Math.max(x, left), Math.max(y, top)];
    return [l, t, Math.max(0, Math.min(x + width, left + w) - l), Math.max(0, Math.min(y + height, top + h) - t)];
  };
  // Where `node` is, whether it's turned or hidden, and the part of the
  // canvas the frames it's in clip it to. `places` has those read already
  const placeOf = (node, places) => {
    let place = places.get(node.id);
    if (!place) {
      const [[a, b, x], [, d, y]] = node.absoluteTransform;
      const parent = node.parent;
      const outer = parent && "absoluteTransform" in parent ? placeOf(parent, places) : null;
      place = { box: [x, y, node.width, node.height], turned: Math.abs(b) > 1e-4 || a < 0 || d < 0, hidden: !node.visible || !!outer?.hidden, clip: outer?.clip ?? null };
      if (parent?.clipsContent && outer && !outer.turned) place.clip = place.clip ? meet(outer.box, place.clip) : outer.box;
      places.set(node.id, place);
    }
    return place;
  };
  // `node` and its layout guides, as tree.rs takes them (`Guides`)
  const guidesOf = (node, places) => {
    const { box, turned, hidden, clip } = placeOf(node, places);
    // Figma shows none on a turned frame
    const grids = turned || hidden ? [] : gridsOf(node);
    return {
      frame: box,
      clip: clip ?? box,
      grids: grids.map(({ pattern, alignment, count, gutterSize, offset, sectionSize, color: { r, g, b, a } }) => ({
        kind: pattern,
        align: alignment ?? "MIN",
        // All that fit, which JSON has no number for
        count: Number.isFinite(count) ? count : null,
        gutter: gutterSize ?? 0,
        offset: offset ?? 0,
        size: sectionSize ?? 0,
        color: [r, g, b, a],
      })),
    };
  };
  // What has neither layout guides nor layers under it, as Figma's scene
  // names it
  const LEAVES = new Set(["TEXT", "VECTOR", "STAR", "LINE", "ELLIPSE", "RECTANGLE", "ROUNDED_RECTANGLE", "REGULAR_POLYGON", "SLICE"]);
  // What's in `node`, as ids where Figma's scene has them (see `sceneGraph`
  // in page_hook.js): `children` makes a node of every one of them at once,
  // which froze the page 260 ms for 1,137
  const childrenOf = (figma, node) => {
    try {
      const ids = window.__ligmaHook?.sceneGraph?.()?.().get(node.id)?.reversedChildrenGuids;
      if (Array.isArray(ids) && (!ids.length || ids.slice(0, 8).some((id) => figma.getNodeById(id)))) return [...ids].reverse();
    } catch {}
    return node.children;
  };
  const isLeaf = (id) => {
    try {
      return LEAVES.has(window.__ligmaHook.sceneGraph()().get(id).type);
    } catch {
      return false;
    }
  };
  async function findGuides(page) {
    const mine = ++guides.walk;
    const found = new Set();
    const queue = [page];
    const slices = window.__ligmaModules.slices();
    guides.walking = true;
    guides.edited = false;
    let busy = 0;
    await slices.next();
    for (let at = 0; at < queue.length; at++) {
      if (!slices.room()) {
        busy += slices.took();
        await slices.next();
      }
      if (mine !== guides.walk) return;
      const from = queue[at];
      queue[at] = null;
      try {
        if (typeof from === "string" && isLeaf(from)) continue;
        const node = typeof from === "string" ? window.figma.getNodeById(from) : from;
        if (!node || (node !== page && !node.visible)) continue;
        if (gridsOf(node).length) {
          found.add(node.id);
          if (!guides.frames.has(node.id)) readLater();
          guides.frames.set(node.id, { node, as: guidesOf(node, new Map()) });
        }
        if ("children" in node) for (const child of childrenOf(window.figma, node)) queue.push(child);
      } catch {}
    }
    for (const id of guides.frames.keys()) if (!found.has(id)) guides.frames.delete(id);
    guides.walking = false;
    guides.nextWalk = performance.now() + Math.max(5000, 20 * (busy + slices.took()));
    readLater();
  }
  // Those in `area` of the canvas, read for no longer than `limit` ms: past
  // it they're as they last were, and `late`. So are those in `read`, which
  // has what's read added
  function readGuides(page, area, limit, read = null) {
    const began = performance.now();
    const places = new Map();
    // What's selected first, as it's what's dragged
    const order = new Map();
    for (const node of chosenOn(page)) {
      try {
        if (!guides.frames.has(node.id) && gridsOf(node).length) guides.frames.set(node.id, { node, as: null });
        if (guides.frames.has(node.id)) order.set(node.id, guides.frames.get(node.id));
      } catch {
        // Gone
      }
    }
    for (const [id, frame] of guides.frames) order.set(id, frame);
    const shown = [];
    let late = false;
    for (const [id, frame] of order) {
      if (frame.as && !crosses(frame.as.frame, area)) continue;
      if (frame.as && read?.has(id)) {
        // As it was read
      } else if (frame.as && performance.now() - began > limit) {
        late = true;
      } else {
        try {
          frame.as = guidesOf(frame.node, places);
          read?.add(id);
        } catch {
          // Gone
          guides.frames.delete(id);
          continue;
        }
      }
      if (frame.as.grids.length && crosses(frame.as.frame, area)) shown.push([id, frame.as]);
    }
    shown.sort(([a], [b]) => (a < b ? -1 : 1));
    return { shown: shown.map(([, as]) => as), late };
  }

  // Lets Figma draw and take input in between. A timer would wait at least
  // 4ms each time
  const channel = new MessageChannel();
  const waiting = [];
  channel.port1.onmessage = () => waiting.shift()?.();
  const yieldNow = () =>
    new Promise((resolve) => {
      waiting.push(resolve);
      channel.port2.postMessage(0);
    });

  // Reads them all between frames, a little at a time, and has Figma draw one
  // to take them, as it draws none while nothing changes
  function readLater() {
    guides.again = true;
    guides.timer ||= setTimeout(async () => {
      try {
        guides.again = false;
        const read = new Set();
        for (;;) {
          const page = guides.area && api()?.currentPage;
          if (!page || page.id !== guides.page) return;
          const { shown, late } = readGuides(page, guides.area, READ_FOR, read);
          if (!late) {
            if (JSON.stringify(shown) === guides.sent) return;
            guides.ready = shown;
            dispatchEvent(new Event("resize"));
            return;
          }
          await yieldNow();
        }
      } catch {
        // Figma's page is as it was, and they're read again with the next edit
      } finally {
        guides.timer = 0;
        if (guides.again) readLater();
      }
    }, 100);
  }
  // The layout guides of a frame of Figma's that shows `view` of the canvas,
  // whether it `edits` the scene or is of the `whole` of it, or undefined
  // when they're as they were in the one before
  function guidesIn(view, edits, whole) {
    const [x, y, width, height] = view;
    const within = ({ area }) => area && x >= area[0] && y >= area[1] && x + width <= area[0] + area[2] && y + height <= area[1] + area[3];
    const on = guidesShown();
    const now = performance.now();
    // Nothing to ask of the plugin API, which is slow, as only the view moves:
    // another page comes with an edit, and is looked for now and then as well
    if (on && !edits && !whole && !guides.ready && within(guides) && now - guides.asked < ASKED_AGAIN && !(guides.edited && !guides.walking && now > guides.nextWalk)) return undefined;
    guides.asked = now;
    const page = on ? api()?.currentPage : null;
    if (!page) {
      if (!guides.page) return undefined;
      guides.walk++;
      Object.assign(guides, { page: null, walking: false, area: null, ready: null, sent: "" });
      guides.frames.clear();
      return [];
    }
    if (page.id !== guides.page) {
      Object.assign(guides, { page: page.id, area: null, ready: null });
      guides.frames.clear();
      findGuides(page);
    } else {
      guides.edited ||= edits;
      if (guides.edited && !guides.walking && performance.now() > guides.nextWalk) findGuides(page);
    }
    const inside = within(guides);
    let shown = edits ? null : guides.ready;
    guides.ready = null;
    if (!shown) {
      if (inside && !edits && !whole) return undefined;
      // Some way around it too, so as not to be read again as it's panned
      if (!inside) guides.area = [x - width, y - height, 3 * width, 3 * height];
      const read = readGuides(page, guides.area, 1);
      if (read.late) readLater();
      shown = read.shown;
    }
    const json = JSON.stringify(shown);
    if (json === guides.sent && !whole) return undefined;
    guides.sent = json;
    return shown;
  }

  const store = new Map();
  let next = 0;
  // Keys differ from the last time the page loaded, as Ligma may still
  // hold what was handed over then
  const session = Math.random().toString(36).slice(2, 8);
  // Where to hand Ligma each result as it's done, an address on this site
  // that Ligma answers itself (see `Pushed` in run.rs), set once it does
  let pushTo = null;
  const push = (key, entry) => {
    if (!pushTo) return;
    entry.pushing = true;
    fetch(location.origin + pushTo + key, { method: "POST", body: entry.bytes ?? entry.data, cache: "no-store", credentials: "omit" })
      .then((response) => {
        if (response.status !== 204) throw new Error(`${response.status}`);
        entry.pushed = true;
        entry.data = "";
        entry.bytes = null;
      })
      .catch(() => (entry.failed = true))
      .finally(() => (entry.pushing = false));
  };
  // Runs `job` and keeps its result under the returned key: a string, or
  // bytes, sent as base64 when they can't be handed over
  const run = (job) => {
    const key = `k${session}-${++next}`;
    const entry = { state: "pending", data: "", bytes: null, error: null, at: performance.now() };
    store.set(key, entry);
    Promise.resolve()
      .then(() => job(key))
      .then((data) => {
        if (data === PUSHED) {
          entry.ms = performance.now() - entry.at;
          entry.pushed = true;
          entry.state = "done";
          return;
        }
        if (data instanceof Uint8Array) entry.bytes = data;
        else entry.data = typeof data === "string" ? data : JSON.stringify(data);
        entry.ms = performance.now() - entry.at;
        entry.state = "done";
        push(key, entry);
      })
      .catch((error) => {
        entry.ms = performance.now() - entry.at;
        entry.error = String(error?.message ?? error);
        entry.state = "error";
      });
    return key;
  };

  const base64 = (bytes) => {
    if (bytes.toBase64) return bytes.toBase64();
    let text = "";
    for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
    return btoa(text);
  };

  // Figma downloads image fills from signed addresses that end in the
  // image's hash, which is the SHA-1 of its bytes. While a file opens,
  // getBytesAsync() answers seconds after the download is done, so images
  // are read again from the browser's cache as soon as Figma has them
  const imageUrls = new Map();
  const urlWaiters = new Map();
  const IMAGE_URL = /\/img\/([0-9a-f]{4})\/([0-9a-f]{4})\/([0-9a-f]{32})(?:[?#]|$)/;
  // Emoji's pictures come from an address made of the set they're of, their
  // size and their code points, which Ligma's keys for them have but for the
  // size. The last Figma asked for tells its version and size of them
  const EMOJI_URL = /^(https:\/\/[^/?#]+\/emoji\/\d+\/)(?:apple|noto)(\/\w+\/)[0-9a-f-]+\.png(?:[?#]|$)/;
  const EMOJI_KEY = /^(apple|noto)-([0-9a-f]+(?:-[0-9a-f]+)*)$/;
  let emojiFrom = ["https://static.figma.com/emoji/5/", "/medium/"];
  // Those there's no picture of, which Ligma asks for again every so often
  const noEmoji = new Set();
  const seen = (url) => {
    const emoji = EMOJI_URL.exec(url);
    if (emoji) emojiFrom = emoji.slice(1);
    const match = IMAGE_URL.exec(url);
    if (!match) return;
    const hash = match[1] + match[2] + match[3];
    if (imageUrls.has(hash)) return;
    imageUrls.set(hash, url);
    for (const resolve of urlWaiters.get(hash) ?? []) resolve(url);
    urlWaiters.delete(hash);
  };
  // Those downloaded before this ran, from the page's timeline, which
  // tells of each only once it's done, and late while the page is busy
  try {
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) seen(entry.name);
    }).observe({ type: "resource", buffered: true });
  } catch {}
  // Figma asks for the addresses of a hundred images at a time and downloads
  // them a few at a time. Known from here on, Ligma needn't wait for its turn
  const listed = function () {
    try {
      const answer = typeof this.response === "string" ? JSON.parse(this.response) : this.response;
      for (const url of Object.values(answer?.meta?.s3_urls ?? {})) if (typeof url === "string") seen(url);
    } catch {}
  };
  // Figma's told an image has come once the view's still (see `still` in
  // page_hook.js). Ahead of Figma's own listeners, as it adds them once it's
  // opened the request
  const holdBack = (request) => {
    const held = [];
    const hold = (event) => {
      if (request.readyState !== 4 || !request.status || !window.__ligmaHook?.still || window.__ligmaHook.toWorker) return;
      event.stopImmediatePropagation();
      held.push(event);
      if (held.length > 1) return;
      window.__ligmaHook.still().then(() => {
        for (const type of ["readystatechange", "load", "loadend"]) request.removeEventListener(type, hold);
        // Not one given up on meanwhile
        if (request.readyState !== 4) return;
        for (const { constructor, type, lengthComputable, loaded, total } of held) request.dispatchEvent(new constructor(type, { lengthComputable, loaded, total }));
      });
    };
    for (const type of ["readystatechange", "load", "loadend"]) request.addEventListener(type, hold);
  };
  // The rest as Figma starts each download, so the cache is read the moment
  // it has the image
  try {
    const open = XMLHttpRequest.prototype.open;
    XMLHttpRequest.prototype.open = function (method, url, ...rest) {
      try {
        seen(String(url));
        if (IMAGE_URL.test(String(url))) holdBack(this);
        if (/\/image\/batch(?:[?#]|$)/.test(String(url))) this.addEventListener("load", listed, { once: true });
      } catch {}
      return open.call(this, method, url, ...rest);
    };
  } catch {}
  // Figma looks the addresses up a hundred at a time, one lookup after
  // another, and only of images whose turn it is. Of thousands of small ones
  // each waited a second for its address and a fraction of that for its
  // bytes, so with many to come Ligma has theirs looked up ahead, a few
  // lookups at once. By hash, those being looked up
  const LOOKUP = 100;
  const LOOKUPS = 4;
  const lookingUp = new Map();
  const toLookUp = [];
  let lookups = 0;
  const lookUp = () => {
    const manager = window.__ligmaHook?.imageManager;
    while (lookups < LOOKUPS && toLookUp.length) {
      const some = toLookUp.splice(0, LOOKUP);
      lookups++;
      (async () => manager.resolveImageUrls(some.map(({ hash }) => hash), { retryCount: 1 }))()
        .then((answer) => {
          for (const url of Object.values(answer?.s3_urls ?? {})) if (typeof url === "string") seen(url);
        })
        // They're asked of Figma as they were without
        .catch(() => {})
        .finally(() => {
          lookups--;
          for (const { hash, done } of some) {
            lookingUp.delete(hash);
            done();
          }
          lookUp();
        });
    }
  };
  const hex = (buffer) => Array.from(new Uint8Array(buffer), (b) => b.toString(16).padStart(2, "0")).join("");
  // Of the memory shared with Ligma, how much each part of an image has, as
  // `SLOT_BYTES` in run.rs
  const SLOT_BYTES = 512 * 1024;
  // How long Ligma has to answer a part, before the image is handed over as
  // a request's body
  const ANSWERED_IN_MS = 5000;
  // Images are read from the cache off the page's main thread, which Figma
  // keeps busy while a file opens: fetched, checked and, given where,
  // handed to Ligma from there, in memory shared with it where there is any.
  // A request's body goes through the browser and Ligma's main thread at
  // 50 MB a second, 40ms of processor time each, slower than images download
  const WORKER = `
    const hex = ${hex.toString()};
    // The shared memory, the number Ligma gave it, which of its slots
    // nothing's in and what waits for one
    let memory = null;
    // A slot of \`from\`, or null where there's none to be had: Ligma's
    // answered none of what's in them for a while, or has shared other memory
    const slot = (from) =>
      from.free.pop() ??
      new Promise((resolve) => {
        const waits = (index) => (clearTimeout(timer), resolve(index));
        const timer = setTimeout(() => {
          from.stuck = true;
          from.waiting.splice(from.waiting.indexOf(waits), 1);
          resolve(null);
        }, from.stuck ? 0 : ${ANSWERED_IN_MS});
        from.waiting.push(waits);
      });
    // Only once it's answered, however late, as Ligma may read it till then
    const freed = (from, index) => {
      from.stuck = false;
      if (from.waiting.length) from.waiting.shift()(index);
      else from.free.push(index);
    };
    // Told of each part once it's in its slot, Ligma answers once it's
    // copied it out. Whether it has all of them
    const share = async (to, bytes) => {
      const from = memory;
      const at = to.lastIndexOf("/") + 1;
      const parts = [];
      let refused = false;
      for (let start = 0; start < bytes.length; start += ${SLOT_BYTES}) {
        const index = refused ? null : await slot(from);
        // Shared again meanwhile, another image's part may be in it
        if (index === null || from !== memory) return false;
        const part = bytes.subarray(start, start + ${SLOT_BYTES});
        from.bytes.set(part, index * ${SLOT_BYTES});
        const told = to.slice(0, at) + ["part", from.number, index, start, part.length, bytes.length, to.slice(at)].join("-");
        parts.push(
          fetch(told, { method: "POST", cache: "no-store", credentials: "omit" })
            .then(({ status }) => (refused ||= status !== 204), () => (refused = true))
            .finally(() => freed(from, index)),
        );
      }
      const late = new Promise((resolve) => setTimeout(resolve, ${ANSWERED_IN_MS}, false));
      return (await Promise.race([Promise.all(parts), late])) && !refused;
    };
    onmessage = async ({ data: { id, url, hash, kept, to, shared, number } }) => {
      if (shared) {
        const waiting = memory?.waiting.splice(0) ?? [];
        const bytes = new Uint8Array(shared);
        memory = { number, bytes, free: Array.from({ length: bytes.length / ${SLOT_BYTES} }, (_, index) => index), waiting: [], stuck: false };
        for (const waits of waiting) waits(null);
        return;
      }
      try {
        const downloaded = async () => {
          const response = await fetch(url, { cache: "force-cache" });
          if (!response.ok) throw new Error(String(response.status));
          return response.arrayBuffer();
        };
        const buffer = kept ? await kept.arrayBuffer().catch(downloaded) : await downloaded();
        if (hash && hex(await crypto.subtle.digest("SHA-1", buffer)) !== hash) throw new Error("not the image");
        if (to && memory && buffer.byteLength && (await share(to, new Uint8Array(buffer)))) {
          // Let go of now, not whenever the worker next collects garbage,
          // hundreds of MB of images later
          buffer.transfer?.(0);
          return postMessage({ id, pushed: true });
        }
        if (to) {
          const sent = await fetch(to, { method: "POST", body: buffer, cache: "no-store", credentials: "omit" });
          if (sent.status === 204) return postMessage({ id, pushed: true });
        }
        postMessage({ id, buffer }, [buffer]);
      } catch (error) {
        postMessage({ id, error: String(error?.message ?? error) });
      }
    };`;
  // What a job gives when it's handed its result to Ligma itself
  const PUSHED = Symbol("pushed");
  let worker;
  // Till there's a worker to have it
  let workerShared = null;
  const workerJobs = new Map();
  let workerNext = 0;
  const shareWithWorker = () => {
    if (!worker || !workerShared) return;
    const { shared, number } = workerShared;
    workerShared = null;
    worker.postMessage({ shared, number }, [shared]);
  };
  // Each time the tab's drawn again, the same memory or other, which Ligma
  // reads only what's written to since from, by its number
  window.chrome?.webview?.addEventListener("sharedbufferreceived", (event) => {
    if (!event.additionalData?.ligmaImages) return;
    workerShared = { shared: event.getBuffer(), number: event.additionalData.ligmaImages };
    shareWithWorker();
  });
  const inWorker = (message) => {
    if (worker === undefined) {
      try {
        worker = new Worker(URL.createObjectURL(new Blob([WORKER], { type: "text/javascript" })));
        worker.onmessage = ({ data }) => {
          const job = workerJobs.get(data.id);
          workerJobs.delete(data.id);
          if (!job) return;
          if (data.error) job.reject(new Error(data.error));
          else job.resolve(data.pushed ? PUSHED : new Uint8Array(data.buffer));
        };
        shareWithWorker();
      } catch {
        worker = null;
      }
    }
    if (!worker) return null;
    return new Promise((resolve, reject) => {
      const id = ++workerNext;
      workerJobs.set(id, { resolve, reject });
      worker.postMessage({ ...message, id });
    });
  };
  // Handed to Ligma under `key` when there's one and Ligma takes them, once
  // they're known to be the image `hash` is of, if it is of one
  const read = async (url, hash, key) => {
    // Not downloaded where it's kept on the disk (see image_cache.js), as
    // Figma's own download of it isn't one either, for the browser to have
    const kept = hash && (await window.__ligmaImageCache?.find(hash));
    const viaWorker = inWorker({ url, hash, kept, to: key && pushTo ? location.origin + pushTo + key : null });
    if (viaWorker) return viaWorker;
    const response = kept || (await fetch(url, { cache: "force-cache" }));
    if (!kept && !response.ok) throw new Error(`${response.status}`);
    const buffer = await response.arrayBuffer();
    if (hash && hex(await crypto.subtle.digest("SHA-1", buffer)) !== hash) throw new Error("not the image");
    return new Uint8Array(buffer);
  };
  const fromCache = async (hash, gaveUp, key) => {
    const url =
      imageUrls.get(hash) ??
      (await new Promise((resolve, reject) => {
        const waiters = urlWaiters.get(hash) ?? [];
        waiters.push(resolve);
        urlWaiters.set(hash, waiters);
        gaveUp.then(() => {
          const left = (urlWaiters.get(hash) ?? []).filter((waiter) => waiter !== resolve);
          if (left.length) urlWaiters.set(hash, left);
          else urlWaiters.delete(hash);
          reject(new Error("no address"));
        });
      }));
    return read(url, hash, key);
  };
  // How long an image is waited on from the cache before Figma's asked too
  const CACHE_FIRST_MS = 250;
  const DOWNLOAD_MS = 20000;
  // How long its address being looked up ahead is waited on
  const LOOKUP_MS = 5000;
  // Of images waited on through the plugin API at once, as each holds up
  // Figma's main thread
  const FROM_FIGMA = 24;
  let fromFigmaNow = 0;
  const fromFigmaNext = [];
  // An image fill's original bytes, from whichever comes first, or PUSHED
  const imageBytes = async (figma, hash, key) => {
    // Figma downloads images a few at a time, those its render worker asks
    // for first. With Ligma drawing, its worker asks for none, so as a file
    // opened the images in view came after hundreds elsewhere, and Figma's
    // loading screen stayed up for minutes waiting on them. Ligma asks for
    // those it draws, nearest the view first, the way the worker would
    try {
      window.__ligmaHook?.canvasWorker?._imageDownloadPriorityHandler?.(hash);
    } catch {}
    let stop;
    const gaveUp = new Promise((resolve) => (stop = resolve));
    // The plugin API comes a while after a file opens, and never in files
    // that can only be viewed, where only the cache has images, and only
    // those Figma has drawn. Either is waited on only a little, as Ligma
    // asks again, so those that can be had aren't held up behind them
    const fromFigma = async () => {
      for (let waited = 0; !figma; waited += 100) {
        if (waited >= 2000) throw new Error("no plugin API yet");
        await new Promise((resolve) => setTimeout(resolve, 100));
        figma = api();
      }
      const image = figma.getImageByHash(hash);
      if (!image) throw new Error("no image");
      if (fromFigmaNow >= FROM_FIGMA) await new Promise((resolve) => fromFigmaNext.push(resolve));
      else fromFigmaNow++;
      try {
        return await image.getBytesAsync();
      } finally {
        if (fromFigmaNext.length) fromFigmaNext.shift()();
        else fromFigmaNow--;
      }
    };
    // The cache first, a moment: reading through the plugin API holds up
    // Figma's main thread, and its frames, a few hundred ms an image
    const cached = fromCache(hash, gaveUp, key);
    cached.catch(() => {});
    // Not one just brought in, which has no address till Figma's uploaded
    // it, as a photo past 4096 pixels that Figma's made smaller, under a
    // hash of its own, came the 250 ms later. With an address it's on its
    // way, which asking Figma wouldn't hurry
    if (lookingUp.has(hash)) await Promise.race([lookingUp.get(hash), new Promise((resolve) => setTimeout(resolve, LOOKUP_MS))]);
    const fresh = !imageUrls.has(hash) && window.__ligmaHook?.imported?.size > 0;
    const wait = imageUrls.has(hash) ? DOWNLOAD_MS : CACHE_FIRST_MS;
    const soon = fresh ? null : await Promise.race([cached.then((bytes) => ({ bytes }), () => null), new Promise((resolve) => setTimeout(resolve, wait, null))]);
    if (soon) {
      stop();
      return soon.bytes;
    }
    const figmaFirst = fromFigma().catch((error) => {
      setTimeout(stop, 2000);
      throw error;
    });
    try {
      return await Promise.any([cached, figmaFirst]);
    } catch (error) {
      throw error.errors?.[1] ?? error;
    } finally {
      stop();
    }
  };

  const findNode = (figma, id) => {
    try {
      return figma.getNodeById(id);
    } catch {
      return null;
    }
  };

  window.__ligmaNative = {
    version: 1,

    // The viewport and canvas, polled for every frame drawn: world bounds,
    // zoom, the canvas's CSS size and place in the page, device pixels per
    // CSS pixel, the page, and the pixel preview
    view() {
      const figma = api();
      if (!figma) return null;
      let { x, y, width, height } = figma.viewport.bounds;
      const zoom = figma.viewport.zoom;
      const canvas = document.querySelector(".gpu-view-content canvas") ?? document.querySelector("canvas");
      // A canvas Figma's made again is 300 by 150 till it sizes it, where
      // what holds it is already the size it'll be
      const own = canvas?.getBoundingClientRect();
      const box = canvas?.parentElement?.getBoundingClientRect();
      let rect = own && box && (Math.abs(own.width - box.width) > 2 || Math.abs(own.height - box.height) > 2) ? box : own;
      // Only its part in the window, as in page_hook.js
      if (rect && (rect.left < 0 || rect.top < 0 || rect.right > innerWidth || rect.bottom > innerHeight)) {
        const left = Math.max(rect.left, 0);
        const top = Math.max(rect.top, 0);
        const right = Math.max(left, Math.min(rect.right, innerWidth));
        const bottom = Math.max(top, Math.min(rect.bottom, innerHeight));
        x += (left - rect.left) / zoom;
        y += (top - rect.top) / zoom;
        width = (right - left) / zoom;
        height = (bottom - top) / zoom;
        rect = { left, top, width: right - left, height: bottom - top };
      }
      return {
        x,
        y,
        w: width,
        h: height,
        zoom,
        cx: rect?.left ?? 0,
        cy: rect?.top ?? 0,
        cw: rect?.width ?? width * figma.viewport.zoom,
        ch: rect?.height ?? height * figma.viewport.zoom,
        dpr: devicePixelRatio,
        page: figma.currentPage.id,
        visible: document.visibilityState === "visible",
        preview: pixelPreview(),
        ...display(),
      };
    },

    // Has the addresses of images `hashes`, which are asked for soon, looked
    // up ahead
    addresses(hashes) {
      if (!window.__ligmaHook?.imageManager?.resolveImageUrls) return;
      for (const hash of hashes) {
        if (imageUrls.has(hash) || lookingUp.has(hash)) continue;
        lookingUp.set(hash, new Promise((done) => toLookUp.push({ hash, done })));
      }
      lookUp();
    },

    // An image fill's original bytes, or an emoji's picture
    image(hash) {
      return run(async (key) => {
        const [, set, name] = EMOJI_KEY.exec(hash) ?? [];
        if (set) {
          const url = emojiFrom.join(set) + name + ".png";
          if (noEmoji.has(url)) throw new Error("no such emoji");
          return await read(url, null, key).catch((error) => {
            if (/^40[34]$/.test(error.message)) noEmoji.add(url);
            throw error;
          });
        }
        const imported = window.__ligmaHook?.imported?.get(hash);
        if (imported) return imported;
        return await imageBytes(api(), hash, key);
      });
    },

    // The code of custom effect `id` (as the plugin API names it), bundled
    // as Figma bundles it to run it: `{ code, features }`
    effectCode(id) {
      return run(async () => {
        const packager = await effectPackager();
        if (!packager) throw new Error("no effect packager");
        const component = `CodeComponentId:${id}`;
        // Its files may still be downloading, so it's asked for a few times
        for (let attempt = 0; attempt < 40; attempt++) {
          try {
            packager.prioritize?.(component);
          } catch {}
          const packaged = await packager.ensurePackaged(component);
          if (packaged?.code) return { code: packaged.code, features: packaged.features ?? null };
          packager.invalidate?.(component);
          await new Promise((resolve) => setTimeout(resolve, 250));
        }
        throw new Error("effect code didn't come");
      });
    },

    // Figma's own render of node `id` as a PNG at `scale`, base64, with the
    // bounds it covers: `{ png, rb }`
    exportNode(id, scale) {
      return run(async () => {
        const figma = api();
        const n = figma && findNode(figma, id);
        if (!n) throw new Error("no node");
        const bytes = await n.exportAsync({ format: "PNG", constraint: { type: "SCALE", value: scale } });
        const b = n.absoluteRenderBounds;
        return { png: base64(bytes), rb: b && [b.x, b.y, b.width, b.height] };
      });
    },

    // What Figma's renderer is told that's Figma's to set, for page_hook.js
    // to send with each frame: the pixel preview's pixels a unit, the pixel
    // grid, and outline mode's background
    settings() {
      return { preview: pixelPreview(), ...display() };
    },
    guides: guidesIn,

    // Hands Ligma results at `path` on this site from now on
    pushTo(path) {
      pushTo = path;
      for (const [key, entry] of store) if (entry.state === "done" && !entry.pushing && !entry.pushed) push(key, entry);
      return true;
    },
    status(key) {
      const entry = store.get(key);
      if (!entry) return { state: "missing" };
      const waiting = entry.pushing || entry.pushed;
      // Bytes not handed over are read as base64
      if (entry.state === "done" && entry.bytes && !waiting && !entry.data) entry.data = base64(entry.bytes);
      return {
        state: entry.state,
        len: entry.data.length,
        binary: !!entry.bytes,
        push: !!pushTo,
        pushing: !!entry.pushing,
        pushed: !!entry.pushed,
        error: entry.error,
        ms: entry.ms,
        age: performance.now() - entry.at,
      };
    },
    slice(key, start, end) {
      return store.get(key)?.data.slice(start, end) ?? null;
    },
    drop(key) {
      store.delete(key);
    },
  };
  // The view, written to memory Ligma shares with the page (see
  // `webview2::share`) after every frame Figma draws, so Ligma follows it
  // the moment it moves without asking. Slot 0 counts writes, odd while one
  // is under way, then x, y, w, h, zoom, cx, cy, cw, ch, dpr, visible, the
  // page id's two numbers, when it was written, and the pixel preview
  let shared = null;
  let written = [];
  // Now on the system's clock, as in page_hook.js
  let drift = null;
  const systemNow = () => {
    const precise = performance.timeOrigin + performance.now();
    const ahead = Date.now() - precise;
    if (drift == null || ahead > drift || ahead < drift - 1) drift = ahead;
    return precise + drift;
  };
  const writeView = () => {
    let v = null;
    try {
      v = shared && window.__ligmaNative.view();
    } catch {}
    if (!v) return;
    const [a, b] = v.page.split(":").map(Number);
    const values = [v.x, v.y, v.w, v.h, v.zoom, v.cx, v.cy, v.cw, v.ch, v.dpr, v.visible ? 1 : 0, a, b, v.preview, v.grid ? 1 : 0, v.outline];
    if (values.every((value, i) => value === written[i])) return;
    written = values;
    shared[0] += 1;
    for (let i = 0; i < 13; i++) shared[i + 1] = values[i];
    shared[14] = systemNow();
    shared[15] = v.preview;
    shared[16] = v.grid ? 1 : 0;
    shared[17] = v.outline;
    shared[0] += 1;
  };
  // Read once Figma has drawn the frame, as it moves the view before. Not
  // once Figma's frames have gone to Ligma, as they carry the view, nor once
  // they can't, as Ligma leaves the tab to Figma's renderer then, so the page
  // isn't woken every frame for nothing, for as long as the tab's shown
  const afterFrame = new MessageChannel();
  let following = false;
  afterFrame.port1.onmessage = () => {
    writeView();
    following = !window.__ligmaHook?.pushTo && !window.__ligmaHook?.error;
    if (following) requestAnimationFrame(nextFrame);
  };
  const nextFrame = () => afterFrame.port2.postMessage(0);
  window.__ligmaNative.follow = () => {
    if (!following && shared) {
      following = true;
      requestAnimationFrame(nextFrame);
    }
  };
  document.addEventListener("visibilitychange", writeView);
  window.chrome?.webview?.addEventListener("sharedbufferreceived", (event) => {
    if (!event.additionalData?.ligmaNative) return;
    const first = !shared;
    shared = new Float64Array(event.getBuffer());
    if (shared[0] % 2) shared[0] += 1;
    if (window.__ligmaHook) window.__ligmaHook.shared = shared;
    written = [];
    if (first) window.__ligmaNative.follow();
  });
  // New to this page, so anything read from an earlier one is out of date
  return "installed";
})()
