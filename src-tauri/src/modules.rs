//! Patching Figma's modules as they load, for features that change how a
//! part of Figma behaves (layer previews, the classic home page, copy as
//! code)
//!
//! Figma's modules export through getters that can't be redefined once
//! loaded, so `PAGE_JS` wraps a module's factory when its chunk arrives,
//! found by what its source contains. That means reading every module's
//! source as it loads (about 60 ms over a file's load), so features only
//! ask for it in pages loaded with them on

/// Runs in Figma tabs, before the features' own scripts. Sets
/// `window.__ligmaModules`:
///
/// - `patch(patches)` wraps, from now on, the first module whose source
///   `patch.match(source)` accepts, for each patch. `patch.getter(value,
///   React)` replaces each of its exports, read as the module's getters
///   are; `patch.loaded(exports, React)` sees them once it has run. `React`
///   is what the module imports, or null. `patch.source(source)` instead
///   rewrites the module's code before it runs, for what isn't exported;
///   if it throws or the code doesn't parse, the module runs as it was.
///   Patches that take the same module all apply, rewrites first. One
///   with `many` takes every module it matches, not only the first
/// - `arrived(match)` says whether a module `match` accepts has already
///   loaded, so it's too late to patch it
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
pub const PAGE_JS: &str = r##"(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window || window.__ligmaModules) return;
  const GLOBAL = "rspackChunk_figma_web_bundler";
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

  const wrapFactory = (factory, patch, source) =>
    function (module, exports, require) {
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

  // A factory's source is `id(module, exports, require) {…}` or
  // `function (…) {…}`, either of which reads as a method in an object
  const rewrite = (factory, patch, source) => {
    try {
      const next = patch.source(source);
      if (typeof next !== "string" || next === source) return factory;
      const made = Object.values((0, eval)(`({${next}})`))[0];
      return typeof made === "function" ? made : factory;
    } catch {
      return factory;
    }
  };

  const patchChunk = (chunk) => {
    const modules = Array.isArray(chunk) ? chunk[1] : null;
    if (!modules || typeof modules !== "object" || !patches.some((patch) => !patch.done)) return;
    for (const id of Object.keys(modules)) {
      const factory = modules[id];
      if (typeof factory !== "function") continue;
      const source = Function.prototype.toString.call(factory);
      const matched = patches.filter((patch) => !patch.done && patch.match(source));
      if (!matched.length) continue;
      // Rewrites first, as they need the factory's own source
      matched.sort((a, b) => !!b.source - !!a.source);
      let next = factory;
      let nextSource = source;
      for (const patch of matched) {
        patch.done = !patch.many;
        if (patch.source) {
          next = rewrite(next, patch, nextSource);
          nextSource = Function.prototype.toString.call(next);
        } else next = wrapFactory(next, patch, nextSource);
      }
      modules[id] = next;
      if (!patches.some((patch) => !patch.done)) return;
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
        again = visit(Function.prototype.toString.call(loaded.m[id]), id, loaded) === false;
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
    if (!hooked) hook();
  };
  const taken = new Map();

  window.__ligmaModules = {
    look,
    slices,
    patch,
    taken,
    take: (markers) => patch(markers.map((marker) => ({ match: (source) => source.includes(marker), loaded: (exports) => taken.set(marker, exports) }))),
    arrived: (match) =>
      (window[GLOBAL] ?? []).some((chunk) => {
        const modules = Array.isArray(chunk) ? chunk[1] : null;
        return Object.values((modules && typeof modules === "object" && modules) || {}).some(
          (factory) => typeof factory === "function" && match(Function.prototype.toString.call(factory)),
        );
      }),
  };
})()"##;
