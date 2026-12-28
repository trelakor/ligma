//! Patching Figma's modules as they load, for features that change how a
//! part of Figma behaves (layer previews, the classic home page, copy as
//! code)
//!
//! Figma's modules export through getters that can't be redefined once
//! loaded, so `PAGE_JS` wraps a module's factory before it runs, found by
//! what its source contains. Each is looked at as Figma first asks for it.
//! All those of a chunk at once, as it arrived, held the page up for 150 ms
//! for the biggest, most of it for modules that weren't about to run. It's
//! still some microseconds for each, so features only ask for it in pages
//! loaded with them on

/// Runs in Figma tabs, before the features' own scripts. Sets
/// `window.__ligmaModules`:
///
/// - `patch(patches)` wraps, for each patch, the first module to run from
///   now on whose source has all of `patch.match` in it, a list of texts
///   and expressions. At least one is a text, as those of all patches are
///   looked for in one go, before anything else. `patch.getter(value,
///   React)` replaces each of its exports, read as the module's getters
///   are; `patch.loaded(exports, React)` sees them once it has run. `React`
///   is what the module imports, or null. `patch.source(source)` instead
///   rewrites the module's code before it runs, for what isn't exported;
///   if it throws or the code doesn't parse, the module runs as it was.
///   Patches that take the same module all apply, rewrites first. One
///   with `many` takes every module it matches, not only the first
/// - `landed()` says of each patch, by its first text, how many modules
///   matched it and which it `took`, to see one that's never landed or, with
///   `matched` but none taken, that left its module as it was. One that's
///   done isn't looked for again, which takes 0.2 s of a load, but in dev
///   (`LIGMA_NATIVE_DEV`), to see one that matches twice
/// - `arrived(match)` says whether a module with all of `match` in it has
///   already run without a patch, so it's too late for one
/// - `sourceOf(factory)` is a module's source, by what's in `require.m`,
///   which may be Ligma's own function around it
/// - `take(markers)` keeps, in the map `taken`, the exports of the first
///   module with each of these texts in it, as Figma runs it. For what's
///   only read of modules Figma runs as it starts, where `look` came to
///   them seconds later, or not for as long as the page was busy
/// - `look(visit)` is for what's only read, found in the modules loaded so
///   far: `visit(source, id, require)` has each once, or again if it gives
///   `false`. `soon()` goes through those not visited yet a few
///   milliseconds at a time while the page is idle, as going through all of
///   them at once, 52 MB of source, froze it for 10 ms a text looked for,
///   just as a file opened. `now()` does go through them at once, for what
///   can't wait, as a click
/// `__LIGMA_COUNT_ALL__` is whether it's in dev
const PAGE_JS: &str = r##"(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window || window.__ligmaModules) return;
  const GLOBAL = "rspackChunk_figma_web_bundler";
  const COUNT_ALL = __LIGMA_COUNT_ALL__;
  const patches = [];
  let hooked = false;
  let React = null;

  // React, from what a module imports: the module `x` whose `x.useState`
  // and the like it calls
  const findReact = (source, require) => {
    for (const [, name, id] of source.matchAll(/([\w$]+)=[\w$]+\((\d+)\)/g)) {
      const escaped = name.replace(/\$/g, "\\$");
      if (!new RegExp(`[^\\w$]${escaped}\\.use(State|Effect|Context|Memo|Callback|Ref)\\b`).test(source)) continue;
      try {
        const exports = require(id);
        if (exports?.useSyncExternalStore && exports.forwardRef && exports.createElement) return exports;
      } catch {}
    }
    return null;
  };

  // An export getter that hands out `wrap(value)` instead, made when the
  // value is first read: modules may export a `let` declared after the
  // getters
  const wrapGetter = (get, wrap) => {
    let from;
    let to;
    return () => {
      const value = get();
      if (value !== from) {
        from = value;
        to = wrap(value, React);
      }
      return to;
    };
  };

  const wrapFactory = (factory, patch, source) => {
    const run = function (module, exports, require) {
      React ??= findReact(source, require);
      const proxied = patch.getter
        ? new Proxy(require, {
            get: (target, key) =>
              key === "d"
                ? (exports, getters, values) => {
                    const wrapped = {};
                    for (const name of Object.keys(getters ?? {})) wrapped[name] = wrapGetter(getters[name], patch.getter);
                    return target.d(exports, wrapped, values);
                  }
                : target[key],
          })
        : require;
      const result = factory.call(this, module, exports, proxied);
      try {
        patch.loaded?.(module.exports, React);
      } catch {}
      return result;
    };
    // For `sourceOf`, the one inside where several patches took it
    run.__ligmaFactory = factory.__ligmaFactory ?? factory;
    return run;
  };

  // A factory's source is `id(module, exports, require) {…}` or
  // `function (…) {…}`. Read as a function in brackets it's compiled there
  // and then, not gone through first and compiled as it's run right after
  const rewrite = (factory, patch, source) => {
    try {
      const next = patch.source(source);
      if (typeof next !== "string" || next === source) return factory;
      const made = (0, eval)(`(function${next.slice(next.indexOf("("))})`);
      return typeof made === "function" ? made : factory;
    } catch {
      return factory;
    }
  };

  const sourceOf = (factory) => Function.prototype.toString.call(factory.__ligmaFactory ?? factory);
  const has = (source, match) => match.every((part) => (typeof part === "string" ? source.includes(part) : part.test(source)));

  const due = (patch) => COUNT_ALL || !patch.done;

  // Whether a source has a text of any patch still to come: one look at a
  // module instead of one for each patch, as most are for none. Eight
  // characters of each are looked for, from an upper-case letter on, as few
  // of a source's are, and the rest is read only where they're found. In
  // Figma's 50 MB that takes two thirds of the time the whole texts do
  const PART = 8;
  let any = null;
  const anyOf = () => {
    const looks = patches
      .filter(due)
      .map(({ match }) => {
        const texts = match.filter((part) => typeof part === "string").sort((a, b) => b.length - a.length);
        const starts = texts.map((text) => [text, text.search(/[A-Z][^]{7}/)]).filter(([, at]) => at >= 0);
        return starts.reduce((a, b) => (b[0].length - b[1] > a[0].length - a[1] ? b : a), starts[0] ?? [texts[0] ?? "", 0]);
      });
    const parts = new RegExp(looks.map(([text, at]) => text.slice(at, at + PART).replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|"), "g");
    return (source) => {
      parts.lastIndex = 0;
      for (let found; (found = parts.exec(source)); parts.lastIndex = found.index + 1) {
        if (looks.some(([text, at]) => source.startsWith(text, found.index - at))) return true;
      }
      return false;
    };
  };

  const patched = (factory, id) => {
    if (!patches.some(due)) return factory;
    const source = Function.prototype.toString.call(factory);
    if (!(any ??= anyOf())(source)) return factory;
    // Rewrites first, as they need the factory's own source
    const matched = patches.filter((patch) => due(patch) && has(source, patch.match)).sort((a, b) => !!b.source - !!a.source);
    let next = factory;
    let nextSource = source;
    for (const patch of matched) {
      patch.matched = (patch.matched ?? 0) + 1;
      if (patch.done) continue;
      const before = next;
      patch.done = !patch.many;
      if (patch.done) any = null;
      if (patch.source) {
        next = rewrite(next, patch, nextSource);
        nextSource = Function.prototype.toString.call(next);
      } else next = wrapFactory(next, patch, nextSource);
      if (next !== before) (patch.took ??= []).push(id);
    }
    return next;
  };

  // `factory`, but looked at as it's first run. What it's run as takes its
  // place then, in the bundler's modules and its chunk's, as nearly all of
  // Figma's 14,800 run and each of these would be kept as long as the page
  const lazily = (factory, id, modules) => {
    const run = function (module, exports, require) {
      if (!run.__ligmaRan) {
        run.__ligmaRan = true;
        run.__ligmaFactory = patched(factory, id);
        for (const kept of [require?.m, modules]) if (kept?.[id] === run) kept[id] = run.__ligmaFactory;
      }
      return run.__ligmaFactory.call(this, module, exports, require);
    };
    run.__ligmaFactory = factory;
    return run;
  };

  // The bundler passes each chunk on to the push there was before its own,
  // Ligma's as well, once it's run what's to run with it: by then what ran
  // has nothing around it, and isn't to be waited for again
  const patchedChunks = new WeakSet();
  const patchChunk = (chunk) => {
    const modules = Array.isArray(chunk) ? chunk[1] : null;
    if (!modules || typeof modules !== "object" || patchedChunks.has(modules)) return;
    patchedChunks.add(modules);
    for (const id of Object.keys(modules)) {
      const factory = modules[id];
      if (typeof factory === "function" && !factory.__ligmaFactory) modules[id] = lazily(factory, id, modules);
    }
  };

  // Figma's chunks arrive through `push` on this array: Array's own until
  // the bundler's runtime loads and sets its own (if it hasn't already).
  // Each push goes through `patchChunk` first
  const hook = () => {
    hooked = true;
    const chunks = (window[GLOBAL] ??= []);
    let push = chunks.push;
    Object.defineProperty(chunks, "push", {
      configurable: true,
      get: () => {
        const target = push;
        return function (...items) {
          for (const item of items) patchChunk(item);
          return target.apply(this, items);
        };
      },
      set: (value) => {
        push = value;
      },
    });
  };

  // As WebView2 starts, its network service changes how it verifies
  // certificates, failing the requests then in flight. Figma's scripts and
  // styles failed so stay on the page, and the bundler, finding one there,
  // waits on it, two minutes, its loading screen up and unstyled all that
  // while. One failing as the page starts loads the page again, once
  // Only in WebView2, and only for those the page waits on, not those it
  // fetches ahead
  const RELOADED = "ligmaReloadedForFailedLoad";
  let reloaded = true;
  try {
    reloaded = !window.chrome?.webview || sessionStorage.getItem(RELOADED);
    if (reloaded) setTimeout(() => sessionStorage.removeItem(RELOADED), 60000);
  } catch {}
  document.addEventListener(
    "error",
    (event) => {
      const element = event.target;
      const url = element?.tagName === "SCRIPT" ? element.src : element?.tagName === "LINK" && element.rel === "stylesheet" ? element.href : "";
      if (reloaded || performance.now() > 20000 || !/^https:\/\/(www|static)\.figma\.com\//.test(url ?? "")) return;
      try {
        sessionStorage.setItem(RELOADED, "1");
      } catch {
        return;
      }
      location.reload();
    },
    true,
  );

  let loaded = null;
  const require = () => {
    if (!loaded) {
      try {
        window[GLOBAL]?.push([[Symbol("ligma")], {}, (given) => (loaded = given)]);
      } catch {}
    }
    return loaded?.m ? loaded : null;
  };
  // How long a look goes on for at a time, whether the page is idle or has
  // been busy for `LOOK_WAIT`, and how often it looks for modules come since
  const LOOK_FOR = 4;
  const LOOK_BUSY = 2;
  const LOOK_WAIT = 200;
  const LOOK_AGAIN = 2000;
  const SLICE = 3;
  const look = (visit) => {
    const seen = new Set();
    let ids = [];
    let at = 0;
    let going = false;
    let listed = -Infinity;
    const list = () => {
      listed = performance.now();
      ids = Object.keys(require()?.m ?? {}).filter((id) => !seen.has(id));
      at = 0;
    };
    const next = () => {
      const id = ids[at++];
      if (seen.has(id)) return;
      seen.add(id);
      let again = false;
      try {
        again = visit(sourceOf(loaded.m[id]), id, loaded) === false;
      } catch {}
      if (again) seen.delete(id);
    };
    const later = () => (window.requestIdleCallback ? requestIdleCallback(slice, { timeout: LOOK_WAIT }) : setTimeout(slice, 30));
    const slice = (deadline) => {
      const till = performance.now() + (deadline && !deadline.didTimeout ? Math.min(LOOK_FOR, deadline.timeRemaining()) : LOOK_BUSY);
      while (at < ids.length && performance.now() < till) next();
      going = at < ids.length;
      if (going) later();
    };
    return {
      soon: () => {
        if (going || performance.now() - listed < LOOK_AGAIN) return;
        list();
        going = ids.length > 0;
        if (going) later();
      },
      now: () => {
        list();
        while (at < ids.length) next();
      },
    };
  };

  // For work that can wait and takes long, as going over a file's layers
  // does: `room` says whether there's time for more now, and `next` waits for
  // there to be. A slice is no longer than a frame of a fast screen can
  // spare even where the page is idle for far longer, as a pan that starts
  // meanwhile would wait for it
  const slices = () => {
    let deadline = null;
    let began = 0;
    const left = () => (deadline?.didTimeout === false ? deadline.timeRemaining() : 0);
    const idle = () => new Promise((resolve) => (window.requestIdleCallback ? requestIdleCallback(resolve, { timeout: 1000 }) : setTimeout(resolve, 50)));
    // What's come meanwhile goes first
    const turn = () => new Promise((resolve) => (window.scheduler?.postTask ? scheduler.postTask(resolve, { priority: "background" }) : setTimeout(resolve)));
    return {
      room: () => {
        const took = performance.now() - began;
        return deadline?.didTimeout === false ? took < SLICE && deadline.timeRemaining() > 1 : took < LOOK_BUSY;
      },
      next: async () => {
        if (left() > 2 * SLICE) await turn();
        else deadline = await idle();
        began = performance.now();
      },
      took: () => performance.now() - began,
    };
  };

  const patch = (more) => {
    patches.push(...more);
    any = null;
    if (!hooked) hook();
  };
  const taken = new Map();

  window.__ligmaModules = {
    look,
    slices,
    patch,
    sourceOf,
    taken,
    landed: () => patches.map(({ match, matched = 0, took = [] }) => ({ patch: match.find((part) => typeof part === "string"), matched, took: [...took] })),
    take: (markers) => patch(markers.map((marker) => ({ match: [marker], loaded: (exports) => taken.set(marker, exports) }))),
    arrived: (match) =>
      (window[GLOBAL] ?? []).some((chunk) => {
        const modules = Array.isArray(chunk) ? chunk[1] : null;
        return Object.values((modules && typeof modules === "object" && modules) || {}).some(
          (factory) => typeof factory === "function" && (factory.__ligmaRan || !factory.__ligmaFactory) && has(sourceOf(factory), match),
        );
      }),
  };
})()"##;

pub fn page_js() -> String {
    PAGE_JS.replace("__LIGMA_COUNT_ALL__", if crate::native_renderer::dev() { "true" } else { "false" })
}
