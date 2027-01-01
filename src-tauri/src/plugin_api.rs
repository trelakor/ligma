//! Figma's plugin API (`window.figma`) for Ligma's own scripts, which goes on
//! working though a plugin runs
//!
//! Figma has one API at a time. As a plugin runs, from the rail or Figma's
//! menu, it closes the one there is and makes another, once the plugin's
//! code has come. Everything of a closed one throws from then on, a layer's
//! name and `removed` as much as any change to it, and what's been asked of
//! it is never answered. A script that holds a layer meanwhile would be left
//! with an effect it can't finish, its original hidden

/// Runs in Figma tabs, before the features' own scripts, which use
/// `window.__ligmaFigma()` in place of `window.figma`. It has all that has,
/// or is null where there's none. Its layers are always those of the API
/// there is, looked up again by ID after a plugin's run, and the same layer
/// is the same object throughout. What's waited on is asked again of the new
/// one, so it's only for what may be asked twice, as reading or loading is.
/// It fails once it's gone `LIMIT` ms unanswered with the tab shown, as Figma
/// draws nothing in a hidden one
///
/// It costs about a microsecond for each layer it gives and value read of it,
/// and memory for the first. `__ligmaFigma.of(layer)` is Figma's own, for going
/// over all of what's in a layer or page at once, as what `findAll` calls gets
/// too. Those aren't kept
///
/// `__ligmaFigma.design()` is the API in a Figma Design file, or null in
/// others
///
/// `__ligmaFigma.away()` says whether there's no API only for now, as a
/// plugin starts, when nothing can be made or put back. What's open waits
/// then, rather than close, and `__ligmaFigma.back()` is for when it's over
pub const PAGE_JS: &str = r#"(() => {
  if (!/(^|\.)figma\.com$/.test(location.hostname) || window.top !== window || window.__ligmaFigma) return;
  const LIMIT = 60000;
  const LOOK = 250;
  const AWAY = 20000;
  // Where they're from, for each stand-in
  const states = new WeakMap();
  // The stand-in for each layer of Figma's, and by ID, for the next API's
  const standins = new WeakMap();
  const byId = new Map();
  const unheld = new FinalizationRegistry((id) => {
    if (byId.get(id) && !byId.get(id).deref()) byId.delete(id);
  });

  // The layer `id` of `api`. A plugin from Figma's menu may have only the
  // async lookup, and then it's looked for on the page, along with all others
  // held
  let looked = null;
  const find = (api, id) => {
    try {
      return api.getNodeById(id);
    } catch (error) {
      if (looked?.api !== api || !looked.ids.has(id)) {
        const ids = new Set([...byId.keys(), id]);
        const found = new Map([[api.currentPage.id, api.currentPage], ...api.root.children.map((page) => [page.id, page])]);
        api.currentPage.findAll((node) => (ids.has(node.id) && found.set(node.id, node), false));
        looked = { api, ids, found };
      }
      // It may be on another page, so it isn't taken as gone
      if (!looked.found.has(id)) throw error;
      return looked.found.get(id);
    }
  };
  const gone = (id) => new Error(`The node with id "${id}" does not exist`);
  // What a stand-in is of now
  const now = (state) => {
    const api = window.figma;
    if (api && (state.api !== api || !state.raw)) {
      state.raw = state.find(api);
      state.api = api;
    }
    return state.raw;
  };

  const waiting = new Set();
  let timer = null;
  const look = () => {
    for (const one of [...waiting]) {
      if (window.figma && window.figma !== one.api) one.ask();
      else if (!document.hidden && (one.waited += LOOK) > LIMIT && !(one.long && window.figma)) one.settle(one.reject, new Error("Figma never answered"));
    }
  };
  // What `ask` promises, asked again if there's another API than `api`, which
  // promised `first`, before it's answered
  const answer = (ask, api, first, long) =>
    new Promise((resolve, reject) => {
      const one = { api, waited: 0, long, reject };
      one.settle = (how, value) => {
        if (!waiting.delete(one)) return;
        if (!waiting.size) timer = clearInterval(timer) ?? null;
        how(value);
      };
      const wait = (promise) => {
        const { api: asked } = one;
        const settle = (how) => (value) => one.api === asked && one.settle(how, value);
        promise.then((value) => settle(resolve)(wrap(value)), settle(reject));
      };
      one.ask = () => {
        one.api = window.figma;
        try {
          wait(ask());
        } catch (error) {
          one.settle(reject, error);
        }
      };
      waiting.add(one);
      timer ??= setInterval(look, LOOK);
      if (first) wait(first);
    });

  const unwrap = (value) => {
    if (Array.isArray(value)) return states.has(value[0]) ? value.map(unwrap) : value;
    const state = states.get(value);
    if (!state) return value;
    const raw = now(state);
    if (!raw) throw gone(state.id);
    return raw;
  };
  // An image's bytes may take long to come, which isn't Figma never answering
  const call = (state, key, args) => {
    const ask = () => {
      const raw = now(state);
      if (!raw) throw gone(state.id);
      return raw[key](...args.map(unwrap));
    };
    const long = key === "getBytesAsync";
    const api = window.figma;
    if (!api && key === "notify") return { cancel() {} };
    if (!api && /Async$/.test(key)) return answer(ask, api, null, long);
    const value = ask();
    return value instanceof Promise ? answer(ask, api, value, long) : wrap(value);
  };
  const handler = {
    get(target, key) {
      const state = states.get(target);
      const raw = now(state);
      if (!raw) {
        if (key === "id") return state.id;
        if (key === "removed") return true;
        if (typeof key === "symbol") return undefined;
        throw gone(state.id);
      }
      const value = raw[key];
      return typeof value === "function" ? (...args) => call(state, key, args) : wrap(value, raw === window.figma && key);
    },
    set(target, key, value) {
      const state = states.get(target);
      const raw = now(state);
      if (!raw) throw gone(state.id);
      raw[key] = unwrap(value);
      return true;
    },
    has(target, key) {
      const raw = now(states.get(target));
      return !!raw && key in raw;
    },
  };
  const standin = (state) => {
    // Its traps are given the target
    const target = {};
    const proxy = new Proxy(target, handler);
    states.set(target, state);
    states.set(proxy, state);
    return proxy;
  };

  const PARTS = new Set(["viewport", "variables", "ui", "clientStorage", "util"]);
  const parts = new Map();
  // What Figma's API gave, or the stand-in for it if it's of that API: a
  // layer, an image or a part of the API itself. Other values are plain ones
  // Figma made to give, which last
  const wrap = (value, key) => {
    if (typeof value !== "object" || value === null || states.has(value)) return value;
    if (Array.isArray(value)) return typeof value[0] === "object" && value[0] && "removed" in value[0] ? value.map((each) => wrap(each)) : value;
    const known = standins.get(value);
    if (known) return known;
    let made;
    if ("removed" in value) {
      const { id } = value;
      made = byId.get(id)?.deref();
      if (made) Object.assign(states.get(made), { api: window.figma, raw: value });
      else {
        made = standin({ id, api: window.figma, raw: value, find: (api) => find(api, id) });
        byId.set(id, new WeakRef(made));
        unheld.register(made, id);
      }
    } else if ("getBytesAsync" in value) {
      const { hash } = value;
      made = standin({ id: hash, api: window.figma, raw: value, find: (api) => api.getImageByHash(hash) });
    } else if (PARTS.has(key)) {
      made = parts.get(key) ?? standin({ id: key, api: null, raw: null, find: (api) => api[key] });
      parts.set(key, made);
      return made;
    } else return value;
    standins.set(value, made);
    return made;
  };
  const figma = standin({ id: "figma", api: null, raw: null, find: (api) => api });

  // A plugin's API is only let go of once it's closed if nothing here is of
  // it: what's of the API itself is found again in the next, as it comes
  let latest = window.figma;
  const moveOn = () => {
    latest = window.figma;
    looked = null;
    for (const part of [figma, ...parts.values()]) {
      try {
        now(states.get(part));
      } catch {}
    }
  };
  let last = -Infinity;
  let where = "";
  const file = () => location.pathname.split("/", 3).join("/");
  const there = () => {
    if (!window.figma) return null;
    if (window.figma !== latest) moveOn();
    last = performance.now();
    where = file();
    return figma;
  };
  there.design = () => {
    try {
      const api = there();
      return api?.currentPage && api.editorType === "figma" ? api : null;
    } catch {
      return null;
    }
  };
  there.of = unwrap;
  there.away = () => !window.figma && where === file() && performance.now() - last < AWAY;
  there.back = async () => {
    while (there.away()) await new Promise((done) => setTimeout(done, 50));
  };
  Object.defineProperty(window, "__ligmaFigma", { value: there });
  // Ligma's own buttons are pressed once it's back, and its keys not at all
  const UI = ["effects-ui", "effects-section", "recolor", "objects", "heal", "upscale", "3d"].map((name) => `[data-ligma-${name}]`).join();
  const hold = (event) => {
    if (!there.away()) return;
    const within = event.target.closest?.(UI);
    if (!within && !(/^(Escape|Enter)$/.test(event.key) && document.querySelector(UI))) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    if (event.type === "click") there.back().then(() => event.target.isConnected && event.target.dispatchEvent(new MouseEvent("click", event)));
  };
  for (const type of ["pointerdown", "click", "keydown"]) addEventListener(type, hold, true);
})();"#;
