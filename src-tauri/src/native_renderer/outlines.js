// Outline mode without Figma making its outlines again each frame
//
// Figma's overlay has the outline of every layer in view, made anew each
// frame: 0.3 s of the page's time for one of 34,000 layers. So once that
// takes long, they're all had from Figma in a frame of the whole page, which
// Ligma keeps and doesn't show (see outlines.rs), and Figma draws the frames
// after with its own outline mode off. It's on again before anything's
// clicked or pointed at, as in it Figma takes what's under the pointer by its
// outline, and while layers change or few of them are in view, when Figma
// sends the outlines with each frame as before
//
// Goes after page_hook.js, which has each frame of Figma's go through `frame`
// here, and what it sends through `header` and `sent`
(() => {
  const hook = window.__ligmaHook;
  if (!hook) return;

  // Bytes of a frame's outlines that take Figma around 5 ms, and 25 ms
  const LIGHT = 300000;
  const HEAVY = 1500000;
  // Zoomed in further than this, those of the whole page run out of digits
  const KEPT_TO = 8;
  // How long nothing's moved, changed or been touched before the page's gone
  // over, in ms, which holds it up for as long as such a frame
  const STILL = 200;
  const DONE = 1000;
  // And only changed, as the view moves on from what's had of it
  const DONE_MOVING = 250;
  // The most views it's gone over in
  const VIEWS = 9;

  const ACTION = "toggle-outlines";
  let looking = null;
  // Figma's canvas view state, what runs an action of its menus, and what
  // runs something without the message that a setting's changed
  let state = null;
  let act = null;
  let quiet = null;
  let broken = false;
  const sourceOf = (value) => (typeof value === "function" ? Function.prototype.toString.call(value) : "");
  function find() {
    if (state && act && quiet) return true;
    state ??= Object.values(window.__ligmaModules?.taken.get("get shouldStayZoomedToFit(){") ?? {}).find((value) => typeof value?.canvasViewState === "function") ?? null;
    looking ??= window.__ligmaModules?.look((source, id, require) => {
      if (!act && source.includes('source:"cpp"') && source.includes(".reportUnregisteredTrigger(") && source.includes("triggerAction(")) act = Object.values(require(id)).find((value) => sourceOf(value).includes("reportUnregisteredTrigger")) ?? null;
      if (!quiet && source.includes('type:"settings_changed"') && source.includes("fileLoadTime")) quiet = Object.values(require(id)).find((value) => /^function [\w$]*\(([\w$]+)\)\{[\w$]+=!0;try\{\1\(\)\}finally\{/.test(sourceOf(value))) ?? null;
      if (!state && source.includes("get shouldStayZoomedToFit(){")) state = Object.values(require(id)).find((value) => typeof value?.canvasViewState === "function") ?? null;
    });
    looking?.soon();
    return !!(state && act && quiet);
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

  // The whole page's, as Ligma has them: of which page, and the zoom they
  // were had at. Null once anything's changed
  let whole = null;
  let gathering = null;
  // The most zoomed in a frame's own were more than `LIGHT`
  let heavyAt = 0;
  let own = 0;
  // The view of the last frame with its own, which any after it at the same
  // view shows too, till something's changed
  let ownAt = null;
  let root = null;
  let edited = -Infinity;
  let moved = -Infinity;
  let at = "";
  let pressed = false;
  let timer = 0;
  // A frame's to be drawn with its own once the view's at rest, as Figma
  // draws some strokes more simply the further it's zoomed out
  let finer = false;
  let finest = "";
  const seen = () => {
    const { zoom, center } = figma.viewport;
    return `${zoom},${center.x},${center.y}`;
  };
  let touched = -Infinity;
  const zoomOf = () => window._fullscreen_?.getViewportInfo?.()?.zoomScale ?? 1;

  // Where the whole page is seen from, in as few views as it takes
  function views() {
    const viewport = figma.viewport;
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
    if (!(right > left || bottom > top)) return null;
    const { width, height } = viewport.bounds;
    const now = viewport.zoom;
    // With room for the lines at its edges
    viewport.zoom = Math.min(1, (0.95 * width * now) / Math.max(right - left, 1), (0.95 * height * now) / Math.max(bottom - top, 1));
    const zoom = viewport.zoom;
    const { width: across, height: down } = viewport.bounds;
    const [columns, rows] = [(right - left) / across, (bottom - top) / down].map((views) => Math.max(1, Math.ceil(views / 0.98)));
    if (columns * rows > VIEWS) return null;
    const all = [];
    for (let row = 0; row < rows; row++)
      for (let column = 0; column < columns; column++) all.push({ zoom, center: { x: (left + right) / 2 + (column - (columns - 1) / 2) * across, y: (top + bottom) / 2 + (row - (rows - 1) / 2) * down } });
    return all;
  }
  // Has Figma draw its frame of the whole page, `run`, and puts the view back
  // before anything else has seen it
  function gather(run) {
    const viewport = figma.viewport;
    const { zoom, center } = viewport;
    const app = window._fullscreen_;
    const tell = Object.getOwnPropertyDescriptor(app, "updateViewportInfo");
    try {
      const all = views();
      if (!all) return false;
      reveal();
      app.updateViewportInfo = () => {};
      for (let i = 0; i < all.length; i++) {
        viewport.zoom = all[i].zoom;
        viewport.center = all[i].center;
        gathering = { nth: i, of: all.length, sent: false };
        run();
        if (!gathering.sent) return false;
      }
      whole = { root, zoom: all[0].zoom };
      return true;
    } finally {
      gathering = null;
      if (tell) Object.defineProperty(app, "updateViewportInfo", tell);
      else delete app.updateViewportInfo;
      viewport.zoom = zoom;
      viewport.center = center;
    }
  }

  const fresh = () => whole?.root === root;
  let tried = -Infinity;
  // The page that couldn't be gone over, as one too big for `VIEWS`
  let cant = null;
  function due(now) {
    if (root === cant || pressed || own <= LIGHT || now - tried < DONE) return false;
    if (now - moved > STILL) return now - Math.max(edited, touched) > DONE;
    return now - edited > DONE_MOVING && own > HEAVY;
  }
  function rested() {
    timer = 0;
    const now = performance.now();
    if (!on()) return;
    const wait = Math.max(moved + STILL, fresh() ? 0 : Math.max(edited, touched) + DONE, pressed ? now + STILL : 0) - now;
    if (wait > 0) return void (timer = setTimeout(rested, wait + 10));
    if (!fresh()) return again();
    if (!hidden) return;
    finer = finest !== at && zoomOf() > whole.zoom * 1.5;
    finest = at;
    if (finer) reveal();
  }
  // Has Figma draw a frame, as it does only once something's changed
  function again() {
    if (!due(performance.now())) return;
    if (hidden) reveal();
    else hide();
  }

  const on = () => !!(raw && raw.call(state.canvasViewState().showOutlines)) !== hidden;
  function frame(run) {
    if (broken || gathering) return run();
    try {
      if (hook.toWorker || !hook.pushTo || !find()) {
        if (hidden) reveal();
        return run();
      }
      follow();
      if (!on()) {
        if (hidden) reveal();
        whole = ownAt = null;
        own = heavyAt = 0;
        return run();
      }
    } catch {
      broken = true;
      return run();
    }
    const now = performance.now();
    if (!fresh() && due(now)) {
      tried = now;
      let had = false;
      try {
        had = gather(run);
      } catch {}
      if (!had) cant = root;
    }
    const zoom = zoomOf();
    const same = own > LIGHT && ownAt === seen();
    if (!finer && (same || (fresh() && zoom <= KEPT_TO && zoom <= heavyAt * 2))) hide();
    else reveal();
    const result = run();
    // Changed or moved in this frame, so it's drawn again with its own
    if (hidden && !fresh() && ownAt !== seen()) reveal();
    if (!timer && (finer || own > LIGHT || hidden)) timer = setTimeout(rested, STILL);
    return result;
  }

  // What a frame is sent with. One of the page's gone over has the view of
  // the one before, as it isn't shown
  let last = null;
  function header(view) {
    if (gathering && last) {
      gathering.sent = true;
      const { ox, oy, scale } = view;
      return { ...last, whole: { ox, oy, scale, nth: gathering.nth, of: gathering.of } };
    }
    last = view;
    let outlines = 0;
    try {
      outlines = broken || !raw || !on() ? 0 : !hidden ? 1 : fresh() ? 2 : 3;
    } catch {}
    return { ...view, outlines };
  }
  function sent(f, changed, bytes) {
    if (gathering) return;
    const now = performance.now();
    if (f.canvasRootNodeId !== root) {
      root = f.canvasRootNodeId;
      heavyAt = 0;
    }
    if (changed) {
      whole = null;
      ownAt = null;
      edited = now;
    }
    const { scale, offset } = f.canvasToPixels ?? {};
    const to = `${scale},${offset?.x},${offset?.y}`;
    if (to !== at) {
      at = to;
      moved = now;
      finer = false;
    }
    if (hidden || !raw) return;
    own = bytes;
    ownAt = seen();
    if (bytes > LIGHT) heavyAt = Math.max(heavyAt, zoomOf());
    finer = false;
  }

  // Before Figma hears of it, as these are first at the window
  for (const type of ["pointerdown", "pointermove", "pointerup", "mousedown", "dblclick", "contextmenu", "keydown", "wheel", "dragover", "drop"]) {
    window.addEventListener(
      type,
      (event) => {
        touched = performance.now();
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

  hook.outlines = {
    gathering: () => !!gathering,
    frame,
    header,
    sent,
    // Ligma can't draw them, so Figma's are drawn as they come
    off() {
      broken = true;
      try {
        reveal();
      } catch {}
    },
  };
})();
