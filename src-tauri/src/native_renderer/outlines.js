// Outline mode without Figma making its outlines
//
// Figma's overlay has the outline of every layer in view, made anew each
// frame: 0.3 s of the page's time for one of 34,000 layers. So its own outline
// mode is off as it draws, and Ligma makes them of the page's layers (see
// outline_layers.rs). Those are read here, off Figma's own list of them, a few
// milliseconds at a time, and once they've all been only those its engine says
// have changed. Where outline mode's been used before that's done ahead, once
// a file's open and nothing's going on, for it to be there at once
//
// Figma takes what's under the pointer by its outline in outline mode, in the
// frame after the pointer moves. So that has it on, in a window of a few
// pixels at the pointer's view, where it makes next to none
//
// Goes after page_hook.js, which has each frame of Figma's go through `frame`
// here, and what it sends through `header`
(() => {
  const hook = window.__ligmaHook;
  if (!hook) return;

  // How long is read for at once while outline mode's on, and for a frame's
  // own changes, in ms, and how long after a file's opened it's read ahead
  const READ = 10;
  const IN_FRAME = 8;
  const AHEAD = 1000;
  // How often they're sorted again at most as the view moves, in ms
  const SORTS = 200;
  // As many bytes as go along with a frame, and as are sent at once
  const WITH_FRAME = 1 << 16;
  const SENT = 1 << 18;
  // How long nothing's moved for what's under the pointer to be looked for,
  // and how long that waits at most, in ms
  const STILL = 200;
  const SAME = 100;
  const USED = "ligma-outline-mode";

  const ACTION = "toggle-outlines";
  let looking = null;
  let looked = -Infinity;
  // Figma's canvas view state, what runs an action of its menus, and what
  // runs something without the message that a setting's changed
  let state = null;
  let act = null;
  let quiet = null;
  // Figma's window, as its engine has it
  let win = null;
  // What Figma's engine says of layers, see `follows`
  let changes = null;
  let broken = false;
  const sourceOf = (value) => (typeof value === "function" ? Function.prototype.toString.call(value) : "");
  const HELPERS = ".AccessibilityHelpers,";
  const helpers = (exports) => Object.values(exports ?? {}).find((value) => typeof value?.flushChangedNodes === "function" && typeof value.setMapping === "function") ?? null;
  window.__ligmaModules?.take([HELPERS]);
  function find() {
    if (state && act && quiet && win && changes) return true;
    state ??= Object.values(window.__ligmaModules?.taken.get("get shouldStayZoomedToFit(){") ?? {}).find((value) => typeof value?.canvasViewState === "function") ?? null;
    changes ??= helpers(window.__ligmaModules?.taken.get(HELPERS));
    looking ??= window.__ligmaModules?.look((source, id, require) => {
      if (!act && source.includes('source:"cpp"') && source.includes(".reportUnregisteredTrigger(") && source.includes("triggerAction(")) act = Object.values(require(id)).find((value) => sourceOf(value).includes("reportUnregisteredTrigger")) ?? null;
      if (!quiet && source.includes('type:"settings_changed"') && source.includes("fileLoadTime")) quiet = Object.values(require(id)).find((value) => /^function [\w$]*\(([\w$]+)\)\{[\w$]+=!0;try\{\1\(\)\}finally\{/.test(sourceOf(value))) ?? null;
      if (!win && source.includes(".HTMLWindow}")) win = Object.values(require(id)).find((value) => typeof value?.updateSize === "function" && typeof value.updateDevicePixelRatio === "function") ?? null;
      if (!changes && source.includes(HELPERS)) changes = helpers(require(id));
      if (!state && source.includes("get shouldStayZoomedToFit(){")) state = Object.values(require(id)).find((value) => typeof value?.canvasViewState === "function") ?? null;
    });
    // That's done as nothing's going on, which as a file opens is long after
    // the user may have switched it on
    if (state?.canvasViewState().showOutlines.getCopy() && performance.now() - looked > 1000) {
      looking?.now();
      looked = performance.now();
    } else looking?.soon();
    return !!(state && act && quiet && win && changes);
  }

  // Figma's setting is off while the user has it on. Its interface goes on
  // reading it as the user has it
  let hidden = false;
  let flipping = false;
  let handle = null;
  let raw = null;
  function follow() {
    const own = state.canvasViewState().showOutlines;
    if (raw && own.handle === handle) return;
    handle = own.handle;
    const kind = Object.getPrototypeOf(own);
    if (!raw) {
      raw = kind.getCopy;
      kind.getCopy = function () {
        const value = raw.call(this);
        return hidden && this.handle === handle ? !value : value;
      };
    }
    // Switched by the user while Figma has it off, so to on
    const switched = () => !flipping && hidden && raw.call(state.canvasViewState().showOutlines);
    // A frame may have come first
    own.subscribeFromJs(() => void (switched() && setTimeout(() => switched() && flip())));
  }
  function flip() {
    // Figma counts each action its menus run, which this isn't
    const app = window._fullscreen_;
    const counts = "logFullscreenActionToDatadogRum";
    const counted = Object.getOwnPropertyDescriptor(app, counts);
    flipping = true;
    hidden = !hidden;
    try {
      app[counts] = () => {};
      quiet(() => act(ACTION, { source: "menu" }));
    } finally {
      flipping = false;
      if (counted) Object.defineProperty(app, counts, counted);
      else delete app[counts];
    }
  }
  const hide = () => void (hidden || flip());
  const reveal = () => void (hidden && flip());

  // The page's layers, as outline_layers.rs takes them: numbers of 4 bytes, by
  // what it has the bits of a layer's row as
  const BOX = 1;
  const NETWORK = 2;
  const PATH = 3;
  const HIDDEN = 1 << 4;
  const COMPONENT = 1 << 5;
  const MASK = 1 << 6;
  const BOOLEAN = 1 << 7;
  const GROUP = 1 << 8;
  const STROKE = 1 << 9;
  const LIKE = 1 << 10;
  const GONE = 1 << 11;
  // How a stroke goes: outside the layer or inside, its ends and corners, whether it's
  // as Figma has it, for what Ligma doesn't make itself, and whether what a
  // vector fills comes with it and it's around that
  const OUTSIDE = 1;
  const INSIDE = 1 << 8;
  const CAPS = { NONE: 0, ROUND: 1 << 1, SQUARE: 2 << 1 };
  const JOINS = { MITER: 0, ROUND: 1 << 3, BEVEL: 2 << 3 };
  const FIGMAS = 1 << 5;
  const FILL = 1 << 6;
  const ROUNDED = 1 << 7;
  const rows = (() => {
    let bytes = new Uint8Array(1 << 16);
    let whole = new Uint32Array(bytes.buffer);
    let parts = new Float32Array(bytes.buffer);
    let length = 0;
    const text = new TextEncoder();
    const room = (more) => {
      if (length + more <= bytes.length) return;
      const bigger = new Uint8Array(Math.max(bytes.length * 2, (length + more + 7) & ~7));
      bigger.set(bytes.subarray(0, length));
      bytes = bigger;
      whole = new Uint32Array(bytes.buffer);
      parts = new Float32Array(bytes.buffer);
    };
    // So many bytes before their own, and up to three after them
    const sized = (at, size) => {
      whole[at >> 2] = size;
      length = at + 4 + size;
      while (length & 3) bytes[length++] = 0;
    };
    return {
      int(n) {
        room(4);
        whole[length >> 2] = n;
        length += 4;
      },
      float(n) {
        room(4);
        parts[length >> 2] = n;
        length += 4;
      },
      bytes(from) {
        room(from.length + 8);
        bytes.set(from, length + 4);
        sized(length, from.length);
      },
      texts(all) {
        const at = length;
        let size = 0;
        for (const one of all) {
          room(4 + size + one.length * 3 + 8);
          size += text.encodeInto(one, bytes.subarray(at + 4 + size)).written;
          bytes[at + 4 + size++] = 32;
        }
        room(8);
        sized(at, size);
      },
      length: () => length,
      cut: (to) => void (length = to),
      put: (at, n) => void (whole[at >> 2] = n),
      take() {
        const taken = bytes.slice(0, length);
        length = 0;
        return taken;
      },
    };
  })();

  // Which page's read and by what, the numbers its layers have for Ligma, by
  // their ids, those to read still, the next last, when it was begun, as a
  // number that goes up, and how many bodies were sent since
  let graph = null;
  let page = null;
  let numbers = new Map();
  let ids = [];
  let waiting = [];
  // Those out of the view, which are read after the rest with what's in them
  let rest = [];
  let sorted = null;
  // The view they were last sorted for, and when
  let sortedFor = null;
  let sortedAt = 0;
  // Texts, whose outlines take most of the time, left for after the rest, those
  // that have been read since, and the layers whose strokes' outlines Ligma's asked for, as those take many
  // times as long again and only show zoomed in
  let texts = [];
  let complete = new Set();
  let stroked = new Set();
  let begun = 0;
  let sent = 0;
  let reading = 0;
  // It's read only as nothing's going on
  let idly = false;
  let used = false;
  try {
    used = localStorage.getItem(USED) === "1";
  } catch {}

  // Has Figma's engine keep which layers change, as it does for what reads the
  // page out loud, and gives both of them all of those
  let doc = null;
  let took = null;
  const changed = new Set();
  function follows() {
    if (took) return;
    const { flushChangedNodes, setMapping } = changes;
    // As it has a design file's. 0 is none
    const DESIGN = 3;
    const theirs = new Set();
    let mapped = 0;
    took = () => {
      for (const id of flushChangedNodes.call(changes, doc)) {
        changed.add(id);
        if (mapped) theirs.add(id);
      }
    };
    changes.flushChangedNodes = function (of) {
      if (of !== doc) return flushChangedNodes.apply(this, arguments);
      took();
      const all = [...theirs];
      theirs.clear();
      return all;
    };
    changes.setMapping = function (of, mapping) {
      if (of !== doc) return setMapping.apply(this, arguments);
      mapped = mapping;
      return setMapping.call(this, of, mapping || DESIGN);
    };
    setMapping.call(changes, doc, DESIGN);
  }

  const number = (id) => {
    let n = numbers.get(id);
    if (n === undefined) {
      numbers.set(id, (n = numbers.size));
      ids.push(id);
      waiting.push(id);
    }
    return n;
  };
  const none = { m00: 1, m01: 0, m02: 0, m10: 0, m11: 1, m12: 0 };
  // Adds a layer's row, and what's in it that hasn't been read to those to be
  function row(id, all) {
    const n = numbers.get(id);
    const node = graph.get(id);
    const from = rows.length();
    rows.int(n);
    if (!node) {
      rows.int(GONE);
      return;
    }
    rows.int(0);
    const { type } = node;
    const isPage = id === page;
    let bits = 0;
    const { m00, m01, m02, m10, m11, m12 } = (!isPage && (node.privateRelativeTransform ?? node.relativeTransform)) || none;
    for (const part of [m00, m01, m02, m10, m11, m12]) rows.float(part);
    const [width, height] = isPage ? [0, 0] : [node.derivedWidth ?? 0, node.derivedHeight ?? 0];
    rows.float(width);
    rows.float(height);
    const shape = SHAPES.has(type);
    const inside = (!shape && node.childrenGuids) || [];
    if (!isPage) {
      if (!node.visible) bits |= HIDDEN;
      if (!shape && (node.isInstance || node.isComponentish || node.isStateGroup)) bits |= COMPONENT;
      if (node.mask) bits |= MASK;
      if (type === "BOOLEAN_OPERATION") bits |= BOOLEAN;
      const paints = node.strokePaints;
      const stroke = !!(paints?.data ?? paints)?.some?.(({ visible, opacity }) => visible !== false && opacity !== 0);
      if (!shape && type !== "BOOLEAN_OPERATION" && (node.resizeToFit || node.isGroup)) bits |= GROUP;
      // Figma outlines no shape that nothing's painted of
      else if (stroke || HOLDS.has(type) || node.hasPaintedFill) {
        if (type === "TEXT" && !all && !complete.has(id)) texts.push(id);
        else {
          if (type === "TEXT") complete.add(id);
          bits |= outline(node, type, width, height);
        }
      }
      // As far as it goes from the layer's outline
      const reach = stroke ? { OUTSIDE: 1, INSIDE: 1, CENTER: 0.5 }[node.strokeAlign] * node.strokeWeight : 0;
      if (reach > 0) {
        bits |= STROKE;
        rows.float(reach);
        const how = pen(node, type);
        rows.int(how);
        if (how & FIGMAS) {
          const paths = (of) => (stroked.has(id) ? (of || []).map(({ data }) => data) : []);
          rows.texts(paths(node.strokeGeometry));
          // One on one side has none of the other
          rows.texts(paths(how & (OUTSIDE | INSIDE) && node.fillGeometry));
        } else {
          rows.float(node.strokeMiterLimit ?? 4);
          if (how & FILL) rows.texts((node.fillGeometry || []).map(({ data }) => data));
        }
      }
      // Figma hasn't made what's in a hidden instance, which is as in its
      // component
      if (!inside.length && node.isInstance && node.symbolId) {
        bits |= LIKE;
        rows.int(number(node.symbolId));
      }
    }
    rows.int(inside.length);
    // The first is read next
    const before = waiting.length;
    for (const id of inside) rows.int(number(id));
    if (waiting.length > before) {
      const more = waiting.splice(before).reverse();
      // All there is in one that's all in view is too, near enough
      if (sorted && (isPage || !seen(id, true))) for (const id of more) (seen(id) ? waiting : rest).push(id);
      else for (const id of more) waiting.push(id);
    }
    rows.put(from + 4, bits);
  }
  const HOLDS = new Set(["FRAME", "INSTANCE", "SYMBOL", "SECTION"]);
  // Which have nothing in them
  const SHAPES = new Set(["VECTOR", "LINE", "TEXT", "RECTANGLE", "ROUNDED_RECTANGLE", "ELLIPSE", "STAR", "REGULAR_POLYGON"]);
  // How Ligma makes the outline of a layer's stroke. Figma's own are longer
  // than all else there is of a page
  function pen(node, type) {
    const side = { OUTSIDE, INSIDE }[node.strokeAlign] ?? 0;
    const cap = CAPS[node.strokeCapOrMixed ?? "NONE"];
    const join = JOINS[node.strokeJoinOrMixed ?? "MITER"];
    const uneven = stroked.has(node.guid) || cap === undefined || join === undefined || node.dashPattern?.length || node.borderStrokeWeightsIndependent || node.dynamicStrokeSettings?.wiggle || (node.strokeBrushGuid ?? NO_BRUSH) !== NO_BRUSH;
    const vector = type === "VECTOR" || type === "LINE";
    if (uneven || (vector && node.variableWidthPoints?.length)) return side | FIGMAS;
    const rounded = vector && (node.cornerRadiusOrMixed ?? node.cornerRadius) ? ROUNDED : 0;
    return side | cap | join | rounded | (vector && (side || rounded) ? FILL : 0);
  }
  const NO_BRUSH = "-1:-1";
  // Adds how a layer's outline goes, and gives which kind it is
  function outline(node, type, width, height) {
    if (type === "VECTOR" || type === "LINE") {
      const info = node.vectorDataInfo;
      const bytes = info?.blobs?.[info.data?.vectorNetworkBlob]?.bytes;
      if (!bytes?.length) return 0;
      const { x, y } = info.data.normalizedSize ?? {};
      rows.float(x ? width / x : 1);
      rows.float(y ? height / y : 1);
      rows.bytes(bytes);
      return NETWORK;
    }
    if (type === "FRAME" || type === "INSTANCE" || type === "SYMBOL" || type === "RECTANGLE" || type === "ROUNDED_RECTANGLE") {
      const { topLeft, topRight, bottomLeft, bottomRight } = node.cornerRadiusValues ?? {};
      if (!topLeft && !topRight && !bottomLeft && !bottomRight) return BOX;
    }
    const paths = node.fillGeometry;
    if (!paths?.length) return BOX;
    rows.texts(paths.map(({ data }) => data));
    return PATH;
  }

  // Whether there's anything left to read
  const left = () => waiting.length || texts.length || rest.length;
  // Reads for so long, or till there's as much as goes in one body. `all` has
  // texts' outlines read with them
  function read(until, most, all) {
    const start = rows.length();
    while (left() && performance.now() < until && rows.length() - start < most) {
      const from = rows.length();
      try {
        if (waiting.length) row(waiting.pop(), all);
        else if (texts.length) row(texts.pop(), true);
        else {
          waiting = rest;
          rest = [];
          sorted = null;
        }
      } catch (error) {
        // One layer that can't be read is only left out
        rows.cut(from);
        hook.outlines.error ??= String(error?.stack ?? error);
      }
    }
  }
  // Starts what's sent next, with which it is
  function begin() {
    if (rows.length()) return;
    rows.int(begun);
    rows.int(sent);
  }
  const some = () => rows.length() > 8;
  function post() {
    if (!some()) return;
    const body = rows.take();
    sent++;
    const send = (tries) =>
      fetch(location.origin + hook.pushTo + "layers", { method: "POST", body, cache: "no-store", credentials: "omit" })
        .then((response) => {
          if (!response.ok) throw new Error(`${response.status}`);
        })
        .catch((error) => {
          if (tries) setTimeout(send, 200, tries - 1);
          else off(error);
        });
    send(3);
  }

  // Starts over for a page that wasn't the one before
  function onPage() {
    graph = hook.sceneGraph()?.() ?? null;
    const now = graph?.getCurrentPage?.()?.guid;
    if (!now || now === page) return !!now;
    doc = graph.scene;
    follows();
    took();
    changed.clear();
    page = now;
    numbers = new Map();
    ids = [];
    waiting = [];
    rest = [];
    sorted = sortedFor = null;
    sortedAt = 0;
    texts = [];
    complete = new Set();
    stroked = new Set();
    begun = Math.max(begun + 1, Math.floor(Date.now() / 100) % 2 ** 32);
    sent = 0;
    rows.cut(0);
    number(page);
    return true;
  }
  // Whether any of a layer's in view, or `all` of it
  function seen(id, all) {
    try {
      const { x, y, width, height } = sorted;
      const box = graph.get(id).absoluteBoundingBox;
      if (all) return box.x >= x && box.y >= y && box.x + (box.w ?? box.width) <= x + width && box.y + (box.h ?? box.height) <= y + height;
      return box.x <= x + width && box.x + (box.w ?? box.width) >= x && box.y <= y + height && box.y + (box.h ?? box.height) >= y;
    } catch {
      return !all;
    }
  }
  // What's in view is read before the rest, where that is by now
  function inViewFirst() {
    if (!view?.width || sortedFor === at || performance.now() - sortedAt < SORTS || !left()) return;
    sorted = view;
    sortedFor = at;
    sortedAt = performance.now();
    const [all, of] = [rest.concat(waiting), texts];
    [rest, waiting, texts] = [[], [], []];
    for (const id of all) (seen(id) ? waiting : rest).push(id);
    for (const id of of) (seen(id) ? texts : rest).push(id);
  }
  // Takes which layers have changed since it was last asked
  function news() {
    took();
    for (const id of changed) if (numbers.has(id)) waiting.push(id);
    changed.clear();
  }
  // Reads on, a bit at a time, till there's no more: between frames where
  // outline mode's on, or else as nothing's going on
  async function gather() {
    const mine = ++reading;
    const slices = window.__ligmaModules.slices();
    while (mine === reading && !broken && !hook.toWorker && hook.pushTo) {
      const shows = on();
      if (!shows && !used) break;
      idly = !shows;
      if (shows) await new Promise((done) => (window.scheduler?.postTask ? scheduler.postTask(done, { priority: "user-visible" }) : setTimeout(done)));
      else await slices.next();
      if (mine !== reading || broken) return;
      try {
        if (!onPage()) break;
        begin();
        if (shows) inViewFirst();
        read(performance.now() + (shows ? READ : 3), SENT, false);
        if (rows.length() > SENT / 4 || !left() || shows) post();
      } catch (error) {
        return off(error);
      }
      if (left()) continue;
      // What's changed meanwhile, in frames that left it out
      if (shows) news();
      if (!left()) break;
    }
    if (mine === reading) reading = 0;
  }
  // The changes of the frame that's being sent, to go along with it, in
  // base64, or nothing where there are none or too many
  function layered() {
    if (!onPage()) return;
    if (sent && !left()) {
      news();
      if (left()) {
        begin();
        read(performance.now() + IN_FRAME, WITH_FRAME, true);
        if (!left() && rows.length() <= WITH_FRAME) {
          sent++;
          return base64(rows.take());
        }
        post();
      }
    }
    if ((left() || !sent) && (!reading || idly)) gather();
  }
  // Ligma shows where these strokes would be, by their layers' numbers, and
  // doesn't have them
  function strokes(wanted) {
    if (broken || !page) return;
    for (const id of wanted.map((n) => ids[n])) {
      if (!id || stroked.has(id)) continue;
      stroked.add(id);
      texts.push(id);
    }
    if (left() && (!reading || idly)) gather();
  }
  const base64 = (bytes) => {
    if (bytes.toBase64) return bytes.toBase64();
    let text = "";
    for (let i = 0; i < bytes.length; i += 8192) text += String.fromCharCode(...bytes.subarray(i, i + 8192));
    return btoa(text);
  };

  // What's being drawn isn't for anyone to see
  let unseen = false;
  // The view of the last frame, as it's sent and on the canvas, and when it
  // last moved
  let at = "";
  let view = null;
  let moved = -Infinity;
  // The pointer's moved since the last frame, and whether what's under it was
  // found in outline mode
  let pointed = false;
  let found = true;
  let pressed = false;
  // When that was last found, and how long it took
  let picked = -Infinity;
  let picking = 0;
  let timer = 0;

  // Figma draws only for no one to see during `draw`, and nothing else hears
  // of the view meanwhile. It's told its panels' part of the window
  function unheard(draw) {
    const app = window._fullscreen_;
    const { width, height } = app.getViewportInfo();
    const tell = Object.getOwnPropertyDescriptor(app, "updateViewportInfo");
    unseen = true;
    try {
      app.updateViewportInfo = () => {};
      draw(innerWidth - width, innerHeight - height);
    } finally {
      unseen = false;
      if (tell) Object.defineProperty(app, "updateViewportInfo", tell);
      else delete app.updateViewportInfo;
    }
  }

  // Has Figma find what's under the pointer among outlines without making all
  // of the view's: in the few pixels at its corner, which stays where it is as
  // the window's size changes. It'd be found again with the setting off if it
  // weren't in a frame of its own, or the view had moved for it, which takes
  // longer too. The frame drawn as the window's as it was is to be seen
  function pick(run) {
    try {
      unheard((beside, below) => {
        win.updateSize(beside + 8, below + 8);
        fixed(run);
        hide();
      });
    } finally {
      win.updateSize(innerWidth, innerHeight);
    }
  }

  // `run`, whose frame otherwise first has the window as big as it is
  function fixed(run) {
    const size = Object.getOwnPropertyDescriptor(win, "updateSize");
    const ratio = Object.getOwnPropertyDescriptor(win, "updateDevicePixelRatio");
    win.updateSize = win.updateDevicePixelRatio = () => {};
    try {
      run();
    } finally {
      if (size) Object.defineProperty(win, "updateSize", size);
      else delete win.updateSize;
      if (ratio) Object.defineProperty(win, "updateDevicePixelRatio", ratio);
      else delete win.updateDevicePixelRatio;
    }
  }

  const on = () => !!(raw && raw.call(state.canvasViewState().showOutlines)) !== hidden;
  // Has what's under the pointer found later, where a frame left it
  function later(wait) {
    clearTimeout(timer);
    timer = setTimeout(() => {
      try {
        if (broken || found || pressed || hook.toWorker || !raw || !on()) return;
        const left = Math.max(moved + STILL, picked + picking) - performance.now();
        if (left > 0) return later(left + 5);
        pointed = true;
        window._fullscreen_.onFrame();
      } catch (error) {
        off(error);
      }
    }, wait);
  }
  function frame(run) {
    if (broken || unseen) return run();
    let now = 0;
    let looks = false;
    try {
      if (hook.toWorker || !hook.pushTo || !find()) {
        if (hidden) reveal();
        return run();
      }
      follow();
      if (!on()) {
        if (hidden) reveal();
        found = true;
        return run();
      }
      if (!used) {
        used = true;
        try {
          localStorage.setItem(USED, "1");
        } catch {}
      }
      now = performance.now();
      // Nothing's looked for while the view moves or something's dragged
      looks = pointed && !pressed && now - moved > STILL && now - picked >= picking;
      if (pointed) found = looks;
      pointed = false;
      if (looks) {
        reveal();
        pick(run);
      } else hide();
    } catch (error) {
      off(error);
      return run();
    }
    if (looks) {
      picked = performance.now();
      picking = Math.min(picked - now, SAME / 2);
    } else if (!found) later(Math.max(STILL / 4, picking));
    return run();
  }
  // Reads the page ahead once it's been open a while, where outline mode's
  // been used before
  let root = null;
  let soon = 0;
  function ahead() {
    if (!used || soon) return;
    soon = setTimeout(() => {
      soon = 0;
      try {
        if (broken || reading || hook.toWorker || !hook.pushTo) return;
        if (find() && onPage()) gather();
        else ahead();
      } catch (error) {
        off(error);
      }
    }, AHEAD);
  }

  // What a frame is sent with. One that isn't to be seen has the view of the
  // one before
  let last = null;
  function header(sentAs, { x, y, width, height }, drawn) {
    if (unseen && last) return { ...last, unseen: true };
    last = sentAs;
    if (drawn !== root) {
      root = drawn;
      ahead();
    }
    const to = `${sentAs.scale},${sentAs.ox},${sentAs.oy}`;
    if (to !== at) {
      at = to;
      moved = performance.now();
    }
    view = { x, y, width, height };
    try {
      if (broken || !hidden || !on()) return sentAs;
      last = { ...sentAs, outlines: true };
      return { ...last, layered: layered() };
    } catch (error) {
      off(error);
      return sentAs;
    }
  }

  // Before Figma hears of it, as these are first at the window
  for (const type of ["pointerdown", "pointermove", "pointerup", "mousedown", "dblclick", "contextmenu", "keydown", "wheel", "dragover", "drop"]) {
    window.addEventListener(
      type,
      (event) => {
        if (type === "pointermove") pointed = true;
        if (type === "pointerdown") pressed = true;
        else if (type === "pointerup") pressed = false;
        else if (type === "pointermove") pressed = event.buttons !== 0;
        // The view's about to move
        if (type === "wheel") moved = performance.now();
        if (!hidden || type === "pointermove" || type === "wheel") return;
        try {
          reveal();
        } catch (error) {
          off(error);
        }
      },
      { capture: true, passive: true },
    );
  }

  // Nothing that goes wrong here is to have Ligma let go of the tab: Figma's
  // own outlines are drawn from then on
  function off(error) {
    if (error) hook.outlines.error = String(error?.stack ?? error);
    broken = true;
    try {
      reveal();
    } catch {}
  }
  hook.outlines = {
    unseen: () => unseen,
    frame,
    header,
    strokes,
    // Ligma can't draw them, so Figma's are drawn as they come
    off,
  };
})();
