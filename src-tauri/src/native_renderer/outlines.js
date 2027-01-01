// Outline mode without Figma making its outlines again each frame
//
// Figma's overlay has the outline of every layer in view, made anew each
// frame: 0.3 s of the page's time for one of 34,000 layers. So once that
// takes long, they're all had from Figma in a frame of the whole page, which
// Ligma keeps and doesn't show (see outlines.rs), and Figma draws the frames
// after with its own outline mode off. While nothing's touched the page is
// gone over again in cells, a few hundredths of a second each, for the
// outlines of strokes, which Figma only draws from 4 pixels wide, and for
// what's changed out of view
//
// Figma takes what's under the pointer by its outline in outline mode, in the
// frame after the pointer moves. So that has it on, in a window of a few
// pixels at the pointer's view, where it makes next to none. And once layers
// change, a frame has Figma's own, which take the place of those kept
//
// Goes after page_hook.js, which has each frame of Figma's go through `frame`
// here, and what it sends through `header` and `sent`
(() => {
  const hook = window.__ligmaHook;
  if (!hook) return;

  // Bytes of a frame's outlines that take Figma around 5 ms
  const LIGHT = 300000;
  // How long nothing's moved, and nothing been touched, before the page is
  // gone over, how long after a change that's done again out of view and in
  // view, and how long between two cells, in ms
  const STILL = 200;
  const QUIET = 500;
  const CHANGED = 4000;
  const SETTLED = 1500;
  const APART = 50;
  // The bytes a cell's outlines are about, and the most of one that isn't
  // parted, each tens of ms of Figma's time
  const CELL = 500000;
  const BIG = 1000000;
  const MOST_CELLS = 400;
  const LEAST_SIDE = 200;
  // The zoom all but strokes' outlines are had at, those of strokes, and
  // those of strokes where the view's zoomed in past that. Zoomed in further
  // yet, each frame has Figma's own
  const FAR = 1 / 32;
  const NEAR = 1;
  const CLOSE = 4;
  // And between, for from which zoom each is there
  const BETWEEN = { [NEAR]: [1 / 4, 1 / 2], [CLOSE]: [1, 2] };
  // The most pixels across Figma's window can have
  const WIDEST = 8000;
  // How long what Figma draws over the canvas waits at most while cells are
  // gone over, or for what's under the pointer, in ms
  const SAME = 100;

  const ACTION = "toggle-outlines";
  let looking = null;
  // Figma's canvas view state, what runs an action of its menus, and what
  // runs something without the message that a setting's changed
  let state = null;
  let act = null;
  let quiet = null;
  // Figma's window, as its engine has it
  let win = null;
  let broken = false;
  const sourceOf = (value) => (typeof value === "function" ? Function.prototype.toString.call(value) : "");
  function find() {
    if (state && act && quiet && win) return true;
    state ??= Object.values(window.__ligmaModules?.taken.get("get shouldStayZoomedToFit(){") ?? {}).find((value) => typeof value?.canvasViewState === "function") ?? null;
    looking ??= window.__ligmaModules?.look((source, id, require) => {
      if (!act && source.includes('source:"cpp"') && source.includes(".reportUnregisteredTrigger(") && source.includes("triggerAction(")) act = Object.values(require(id)).find((value) => sourceOf(value).includes("reportUnregisteredTrigger")) ?? null;
      if (!quiet && source.includes('type:"settings_changed"') && source.includes("fileLoadTime")) quiet = Object.values(require(id)).find((value) => /^function [\w$]*\(([\w$]+)\)\{[\w$]+=!0;try\{\1\(\)\}finally\{/.test(sourceOf(value))) ?? null;
      if (!win && source.includes(".HTMLWindow}")) win = Object.values(require(id)).find((value) => typeof value?.updateSize === "function" && typeof value.updateDevicePixelRatio === "function") ?? null;
      if (!state && source.includes("get shouldStayZoomedToFit(){")) state = Object.values(require(id)).find((value) => typeof value?.canvasViewState === "function") ?? null;
    });
    looking?.soon();
    return !!(state && act && quiet && win);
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
    own.subscribeFromJs(() => {
      // Switched by the user while Figma has it off, so to on
      if (!flipping && hidden && raw.call(state.canvasViewState().showOutlines)) setTimeout(flip);
    });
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

  // Figma takes its plugin API off the page as a plugin starts, and at times
  // for good. Without it the view can't be told, so Figma's own outlines are
  // drawn till it's back
  const api = () => {
    try {
      return !!(window.figma?.currentPage && window.figma.viewport);
    } catch {
      return false;
    }
  };
  const seen = () => {
    const { zoom, center } = figma.viewport;
    return `${zoom},${center.x},${center.y}`;
  };

  // What Ligma has of `page`, whose scene is at `root`: its cells, each a box of it, the
  // zoom strokes' outlines were had at, 0 if they weren't, the bytes of the
  // others, and whether it's as it was before a change. Null if nothing
  let page = null;
  let root = null;
  let cells = null;
  // Changed since the last frame with Figma's own
  let dirty = false;
  // The last frame that had more than `LIGHT` of its own: how many bytes, and
  // the view
  let own = null;
  // What's being drawn for no one to see: what it's had for, or nothing
  let unseen = null;
  // Cells are being gone over, and a frame's left out meanwhile
  let going = false;
  let owed = false;
  // When that one's to come
  let due = 0;
  // The cell that's being gone over, and the frames of it that are left
  let left = null;
  // When what's under the pointer was last found in a frame of its own, and
  // how long that took
  let picked = -Infinity;
  let picking = 0;
  // More's had of what's in view than's shown
  let fresher = false;
  let edited = -Infinity;
  let moved = -Infinity;
  let touched = -Infinity;
  let pointed = false;
  // What's under the pointer was found in outline mode for the last frame
  let found = true;
  let pressed = false;
  let at = "";
  let shownAt = "";
  let timer = 0;
  let ends = 0;
  // The page that couldn't be gone over
  let cant = null;

  // Figma draws only for no one to see during `draw`, and nothing else hears
  // of the view meanwhile. It's told its panels' part of the window
  function unheard(draw) {
    const app = window._fullscreen_;
    const { width, height } = app.getViewportInfo();
    const tell = Object.getOwnPropertyDescriptor(app, "updateViewportInfo");
    unseen = {};
    try {
      app.updateViewportInfo = () => {};
      draw(innerWidth - width, innerHeight - height);
    } finally {
      unseen = null;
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

  // Has Figma draw frames no one sees, `run`, each of a `box` of the page at
  // a `zoom` as its window were that big, and puts all back before anything
  // else has seen it
  function aside(frames, run) {
    unheard((beside, below) => drawAside(frames, run, beside, below));
  }
  function drawAside(frames, run, beside, below) {
    const viewport = figma.viewport;
    const { zoom, center } = viewport;
    // Changing its size draws a frame, of nothing this far off
    const away = { x: 1e7, y: 1e7 };
    let scaled = false;
    try {
      for (const { box, zoom: to, what } of frames) {
        const [across, down] = [(box[2] - box[0]) * to, (box[3] - box[1]) * to];
        viewport.center = away;
        scaled = true;
        win.updateDevicePixelRatio(Math.min(1, WIDEST / Math.max(across, down)));
        win.updateSize(beside + across, below + down);
        viewport.zoom = to;
        viewport.center = { x: (box[0] + box[2]) / 2, y: (box[1] + box[3]) / 2 };
        unseen = { what, bytes: 0 };
        fixed(run);
        const { bytes } = unseen;
        unseen = {};
        what.had(bytes);
      }
      viewport.center = away;
      if (scaled) win.updateDevicePixelRatio(devicePixelRatio);
      win.updateSize(innerWidth, innerHeight);
    } finally {
      unseen = {};
      viewport.zoom = zoom;
      viewport.center = center;
      // Which at times puts it a pixel off
      for (let tries = 0; tries < 3; tries++) {
        const [x, y] = [center.x - viewport.center.x, center.y - viewport.center.y];
        if (Math.hypot(x, y) * zoom < 0.1) break;
        viewport.center = { x: center.x + x * tries, y: center.y + y * tries };
      }
    }
  }

  // Where the page's layers are, or null if it has none
  function bounds() {
    let [left, top, right, bottom] = [Infinity, Infinity, -Infinity, -Infinity];
    for (const node of figma.currentPage.children) {
      for (const box of [node.absoluteBoundingBox, node.absoluteRenderBounds]) {
        if (!box) continue;
        left = Math.min(left, box.x);
        top = Math.min(top, box.y);
        right = Math.max(right, box.x + box.width);
        bottom = Math.max(bottom, box.y + box.height);
      }
    }
    return right > left || bottom > top ? [left, top, right, bottom] : null;
  }
  // `box` in about `count` cells, its own sides at a fraction few layers have
  function parted([left, top, right, bottom], count, like) {
    const side = Math.max(Math.sqrt(((right - left) * (bottom - top)) / count), LEAST_SIDE);
    const [columns, rows] = [right - left, bottom - top].map((length) => Math.max(1, Math.round(length / side)));
    const line = (from, to, nth, of) => (nth === 0 ? from : nth === of ? to : Math.floor(from + ((to - from) * nth) / of) + 0.37);
    const all = [];
    for (let row = 0; row < rows; row++)
      for (let column = 0; column < columns; column++) all.push({ ...like, box: [line(left, right, column, columns), line(top, bottom, row, rows), line(left, right, column + 1, columns), line(top, bottom, row + 1, rows)] });
    for (const cell of all) cell.bytes = like.bytes / all.length;
    return all;
  }
  // All of the page's but strokes', in a frame
  function whole(run) {
    const all = bounds();
    if (!all) return false;
    const box = all.map((side, i) => (i < 2 ? Math.floor(side) - 64 : Math.ceil(side) + 64) + 0.37);
    let had = 0;
    reveal();
    aside([{ box, zoom: FAR, what: { step: 0, box, had: (bytes) => void (had = bytes) } }], run);
    if (!had) return false;
    cells = parted(box, Math.min(MOST_CELLS, Math.ceil(had / CELL)), { near: 0, stale: false, bytes: had });
    dirty = false;
    learn();
    return true;
  }

  const wanted = () => !cells && own && page !== cant && !pressed;
  const drawFrame = () => window._fullscreen_.onFrame();

  const inView = () => {
    const { x, y, width, height } = figma.viewport.bounds;
    return [x, y, x + width, y + height];
  };
  const common = (a, b) => Math.max(0, Math.min(a[2], b[2]) - Math.max(a[0], b[0])) * Math.max(0, Math.min(a[3], b[3]) - Math.max(a[1], b[1]));
  const area = ([left, top, right, bottom]) => (right - left) * (bottom - top);
  const nearFor = () => (figma.viewport.zoom > NEAR ? CLOSE : NEAR);
  // How many bytes the outlines in a view are, about
  function bytesIn(view) {
    let bytes = 0;
    for (const cell of cells) {
      const part = common(cell.box, view) / area(cell.box);
      if (part) bytes += part * cell.bytes;
    }
    return bytes;
  }
  // Cells start with as many each as another, which a frame's own correct
  function learn() {
    const off = own.bytes / bytesIn(own.view);
    if (off > 1 && off < Infinity) for (const cell of cells) if (common(cell.box, own.view) > 0) cell.bytes *= off;
  }
  // Whether a frame's to have Figma's own outlines, with few of them in view
  const few = () => figma.viewport.zoom > CLOSE || bytesIn(inView()) < (hidden ? LIGHT / 2 : LIGHT);
  // The cell to be gone over next: one in view before those around it, and
  // those a change may have been in only once it's been a while
  function next(now) {
    const view = inView();
    const [x, y] = [(view[0] + view[2]) / 2, (view[1] + view[3]) / 2];
    const near = figma.viewport.zoom <= CLOSE ? nearFor() : 0;
    let best = null;
    let least = Infinity;
    for (const cell of cells) {
      const { box } = cell;
      const visible = common(box, view) > 0;
      // Images that come in are changes too, one after another, and a frame
      // has had what's changed in view
      if (cell.near >= (visible ? near : NEAR) && !(cell.stale && now - edited > (visible ? SETTLED : CHANGED))) continue;
      const away = (visible ? 0 : 1e9) + Math.hypot(Math.max(box[0] - x, x - box[2], 0), Math.max(box[1] - y, y - box[3], 0));
      if (away < least) [best, least] = [cell, away];
    }
    return best;
  }
  // The frames that go over the cells from `cell` on, as many as fit in the
  // time of one that's big, each being tens of ms of Figma's. The rest of a
  // cell's come the next time
  function* frames(cell, start) {
    while (cell && performance.now() - start < 12) {
      if (left?.cell !== cell) {
        const all = framesOf(cell);
        if (all) left = { cell, frames: all };
      }
      if (left) {
        yield left.frames.shift();
        if (left && !left.frames.length) left = null;
      }
      cell = dirty || fresher ? null : (left?.cell ?? next(start));
    }
  }
  // Each closer up, as an outline that only comes zoomed in is of a stroke, and
  // how far tells how wide that is
  function framesOf(cell) {
    const near = Math.max(common(cell.box, inView()) > 0 ? nearFor() : NEAR, NEAR);
    const { box, stale } = cell;
    const split = (count) => cells.splice(cells.indexOf(cell), 1, ...parted(box, count, cell));
    const room = Math.max(box[2] - box[0], box[3] - box[1]) > LEAST_SIDE * 2;
    if (near === CLOSE && room && area(box) > area(inView()) * 2) return void split(4);
    const over = () => void (left = null);
    const first = { step: 1, box, had: (bytes) => void (bytes > BIG && room && (split(Math.ceil(bytes / CELL) + 1), over())) };
    const last = {
      step: 3,
      box,
      keep: !stale,
      had() {
        cell.near = near;
        cell.stale = false;
        if (common(box, inView()) > 0 && !few()) fresher = true;
      },
    };
    const had = first.had;
    first.had = (bytes) => {
      cell.bytes = bytes;
      had(bytes);
    };
    const between = BETWEEN[near].map((zoom) => ({ box, zoom, what: { step: 2, box, had() {} } }));
    return [{ box, zoom: FAR, what: first }, ...between, { box, zoom: near, what: last }];
  }
  function rest(wait = STILL) {
    const at = performance.now() + wait;
    if (timer && ends <= at) return;
    clearTimeout(timer);
    ends = at;
    timer = setTimeout(rested, wait);
  }
  function rested() {
    timer = 0;
    if (broken || hook.toWorker || !raw || !on()) return;
    try {
      if (!api()) {
        if (hidden || going || owed) show();
        return;
      }
      const now = performance.now();
      const still = Math.max(moved + STILL, pressed ? now + STILL : 0) - now;
      if (still > 0) return rest(still + 5);
      if (dirty) {
        // Figma draws one again as it's switched. Where it has nothing new to
        // draw, what's changed comes with the cells, as they're stale
        hide();
        reveal();
        drawFrame();
        dirty = false;
        return rest();
      }
      const wait = (owed && !going ? due : touched + (found ? QUIET : SAME)) - now;
      if (wait > 0) return rest(wait + 5);
      if (wanted()) {
        if (!whole(drawFrame)) cant = page;
        show();
        return rest();
      }
      if ((owed || !found) && !going) {
        show();
        return rest();
      }
      const cell = cells && (left?.cell ?? next(now));
      // What's come of the view is shown before more is had around it
      if (cell && !(fresher && !(common(cell.box, inView()) > 0))) {
        reveal();
        going = true;
        aside(frames(cell, now), drawFrame);
        return rest(APART);
      }
      if (going || owed || fresher) show();
      if (cell) return rest(APART);
      if (cells?.some((cell) => cell.stale)) rest(SETTLED);
    } catch (error) {
      hook.outlines.error = String(error?.stack ?? error);
      broken = true;
      going = false;
      reveal();
    }
  }
  // Has Figma draw a frame to be seen, and find what's under the pointer for
  // it, which one of a cell or without its outline mode may have lost. It
  // doesn't ask for one again once it has, which one that was left out took
  function show() {
    going = false;
    pointed = true;
    reveal();
    drawFrame();
  }

  const on = () => !!(raw && raw.call(state.canvasViewState().showOutlines)) !== hidden;
  function forget() {
    cells = own = left = null;
    dirty = going = owed = fresher = false;
    found = true;
  }
  function frame(run) {
    if (broken || unseen) return run();
    try {
      if (hook.toWorker || !hook.pushTo || !find()) {
        if (hidden) reveal();
        return run();
      }
      follow();
      if (!on()) {
        if (hidden) reveal();
        forget();
        return run();
      }
      if (!api()) {
        reveal();
        going = owed = fresher = false;
        shownAt = "";
        return run();
      }
      const now = performance.now();
      const view = seen();
      const same = view === shownAt;
      const quick = pointed;
      pointed = false;
      if (!same) going = false;
      if (going) {
        owed = true;
        due = now + SAME;
        return;
      }
      if (wanted() && !whole(run)) cant = page;
      // While the view moves, what's changed meanwhile by others waits
      const had = found;
      found = true;
      if (!cells || (dirty && (same || pressed)) || few()) reveal();
      else if (hidden || !quick || !same) {
        hide();
        found = had && same && !quick;
      } else {
        // No more than half of the time goes to that
        if (!pressed && now - picked < picking) {
          owed = true;
          due = picked + picking;
          rest(picking);
          return;
        }
        pick(run);
        picked = performance.now();
        picking = Math.min(picked - now, SAME / 2);
      }
    } catch (error) {
      hook.outlines.error = String(error?.stack ?? error);
      broken = true;
      try {
        reveal();
      } catch {}
      return run();
    }
    owed = fresher = false;
    shownAt = seen();
    const result = run();
    // Changed in this frame, so it's drawn again with its own
    if (hidden && dirty && performance.now() - moved > STILL) reveal();
    rest();
    return result;
  }

  // What a frame is sent with. One that isn't shown has the view of the one
  // before, and what Figma drew it at
  let last = null;
  function header(view, changed) {
    if (unseen && last) {
      const { step, box, keep } = unseen.what ?? { step: 4, box: [0, 0, 0, 0] };
      return { ...last, whole: { ...view, step, box, keep: !!keep } };
    }
    last = view;
    let outlines = 0;
    try {
      outlines = broken || !raw || !on() ? 0 : hidden ? 2 : 1;
    } catch {}
    return { ...view, outlines, patch: outlines === 1 && (dirty || changed) && !!cells };
  }
  // Nothing that goes wrong here is to have Ligma let go of the tab
  function sent(f, changed, bytes) {
    try {
      took(f, changed, bytes);
    } catch (error) {
      hook.outlines.error = String(error?.stack ?? error);
      off();
    }
  }
  function took(f, changed, bytes) {
    const now = performance.now();
    if (changed) {
      dirty = true;
      edited = now;
      cells?.forEach((cell) => (cell.stale = true));
      left = null;
    }
    if (unseen) {
      unseen.bytes = bytes;
      return;
    }
    const there = api();
    if (there && f.canvasRootNodeId !== root) {
      root = f.canvasRootNodeId;
      // Another for a page that's changed, too
      const now = figma.currentPage.id;
      if (now !== page) forget();
      page = now;
    }
    const { scale, offset } = f.canvasToPixels ?? {};
    const to = `${scale},${offset?.x},${offset?.y}`;
    if (to !== at) {
      at = to;
      moved = now;
    }
    if (hidden || !raw) return;
    dirty = false;
    if (bytes <= LIGHT || !there) return;
    own = { bytes, view: inView() };
    if (cells) learn();
  }

  // Before Figma hears of it, as these are first at the window
  for (const type of ["pointerdown", "pointermove", "pointerup", "mousedown", "dblclick", "contextmenu", "keydown", "wheel", "dragover", "drop"]) {
    window.addEventListener(
      type,
      (event) => {
        touched = performance.now();
        if (type === "pointermove") pointed = true;
        if (going) {
          going = false;
          if (owed) requestAnimationFrame(() => owed && drawFrame());
        }
        if (type === "pointerdown") pressed = true;
        else if (type === "pointerup") pressed = false;
        else if (type === "pointermove") pressed = event.buttons !== 0;
        if (!hidden || type === "wheel" || (type === "pointermove" && hook.moving?.())) return;
        try {
          reveal();
        } catch {
          broken = true;
        }
      },
      { capture: true, passive: true },
    );
  }

  function off() {
    broken = true;
    try {
      reveal();
    } catch {}
  }
  hook.outlines = {
    gathering: () => !!unseen,
    frame,
    header,
    sent,
    // Ligma can't draw them, so Figma's are drawn as they come
    off,
  };
})();
