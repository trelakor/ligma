// The scripts Ligma adds to Figma's page, against a stand-in for the page in a
// hidden browser of the computer's that reaches no network. What the
// renderer's do is checked by test-page.mjs, here only what they cost:
//
//   npm run test:scripts
//
// Counts what each does while the page is edited, left alone, panned and
// hidden, and checks that what they put in the page still comes and goes with
// Figma's own. Takes a git ref to run its scripts instead, to compare with,
// most of whose checks fail if it's from before them. `BROWSER` picks the
// browser, and `ALL=1` turns on the settings that are off at first too
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync, spawn } from "node:child_process";
import { changed, lean } from "./lean.mjs";

const root = path.join(import.meta.dirname, "..");
const ref = process.argv[2];
const read = (file) => {
  const text = ref
    ? execFileSync("git", ["show", `${ref}:${file}`], { cwd: root, encoding: "utf8", maxBuffer: 1 << 26 })
    : fs.readFileSync(path.join(root, file), "utf8");
  return text.replace(/\r\n/g, "\n");
};
const constant = (module, name = "PAGE_JS") => {
  const found = read(`src-tauri/src/${module}.rs`).match(new RegExp(`const ${name}: &str =\\s*(?:r(#+)"([\\s\\S]*?)"\\1;|include_str!\\("([^"]+)"\\);)`));
  if (!found) throw new Error(`${name} isn't where it was in ${module}.rs`);
  return found[2] ?? read(path.posix.join("src-tauri/src", found[3]));
};

const toggled = (on = true) => ({ on, rev: 1 });
const statesOf = (all) => ({
  adjustments: { ...toggled(), bar: true },
  ai_actions: { ...toggled(), local: true, vectorize: true, objects: true, heal: true, upscale: true, icons: all },
  appearance: { rev: 1 },
  color_adjustments: toggled(),
  copy_code: toggled(),
  effects: toggled(),
  figma_flags: { flags: {}, rev: 1 },
  frame_colors: { ...toggled(all), tint: all, palette: "rainbow" },
  home: toggled(false),
  keyboard: { figma: {}, ligma: {}, boot: 1, rev: 1 },
  lasso: toggled(),
  layers: toggled(all),
  modules: false,
  plugins: "token",
  three_d: { ...toggled(), session: 1 },
  toolbar: { hidden: [], rev: 1 },
});
// Where `tabs.rs` adds one, as which of them sees a press first is by that
const placeOf = ([module, name = "(?:page_js|PAGE_JS)"]) => {
  const at = read("src-tauri/src/tabs.rs").search(new RegExp(`page_script\\((?:crate::${module}::)?${name}\\b`));
  if (at < 0 && !ref) throw new Error(`${name} of ${module}.rs isn't added in tabs.rs`);
  return at;
};
// As `tabs.rs` adds them
const scriptsOf = (all, states = statesOf(all)) => [
  ["tabs", "BEFOREUNLOAD_JS"],
  ...["dom", "plugin_api", "unfinished"].filter((module) => !ref || read("src-tauri/src/main.rs").includes(`mod ${module};`)).map((module) => [module]),
  ["file_load"],
  ["figma_flags"],
  ["tabs", "NEW_WINDOW_JS"],
  ["tabs", "MAIN_MENU_JS"],
  ["tabs", "DESKTOP_APP_JS"],
  ["plugins"],
  ["appearance"],
  ["loading_logo"],
  ["modules"],
  ["layers"],
  ["frame_colors"],
  ["home"],
  ["toolbar"],
  ["keyboard"],
  ["adjustments"],
  ["color_adjustments"],
  ["ai_actions"],
  ["three_d"],
  ["copy_code"],
  ["lasso"],
  ...(all ? [["effects"]] : []),
  ["page_avatars"],
  ["mcp_bridge", "PANEL_JS"],
  ["split"],
  ["split", "CARRY_JS"],
  ["view_state"],
].sort((a, b) => placeOf(a) - placeOf(b)).map(([module, name]) => {
  let source = constant(module, name).replace("__LIGMA_THEMES__", () => read("dist/themes.js")).replace("__LIGMA_LUTS__", "[]");
  if (module in states && (!name || name === "PAGE_JS")) source = source.replace(/__LIGMA_(?!THEMES|LUTS)[A-Z0-9_]+__/, () => (module === "plugins" ? states[module] : JSON.stringify(states[module])));
  if (module === "three_d") {
    // Without the wait before a layer's looked at again
    const hasty = source.replace("const LOOK_AGAIN = 4000;", "const LOOK_AGAIN = 1500;");
    if (hasty === source && !ref) throw new Error("LOOK_AGAIN isn't where it was in three_d.js");
    // An image can be given in place of the one it draws, as a browser without
    // a GPU has none
    source = hasty.replace("const scenes = new Map();", "const scenes = (window.__scenes = new Map());").replace("const LET_GO = 60000;", "const LET_GO = 1500;").replace("await renderer.png(scene, settings, ...imageSize(width", "window.__modelImage ?? $&")
      .replace("renderer.draw(current.scene, current.settings, width, height, 1, { quick: moving })", "window.__modelImage ? new ImageData(width, height) : $&");
  }
  if (module === "effects") source = source.replace("const LOOK_AT_ALL = 4000;", "const LOOK_AT_ALL = 1000;");
  // As `lean` in tabs.rs leaves them
  if (read("src-tauri/src/tabs.rs").includes("fn lean(")) source = lean(source);
  return `${source};\n//# sourceURL=ligma/${name && name !== "PANEL_JS" && name !== "PAGE_JS" ? `${module}.${name}` : module}.js`;
}).concat(
  ref && execFileSync("git", ["ls-tree", ref, "src-tauri/src/native_renderer/rows.js"], { cwd: root, encoding: "utf8" })
    ? `${read("src-tauri/src/native_renderer/rows.js")};\n//# sourceURL=ligma/rows.js`
    : [],
);
// The renderer's: what runs as the page starts, and what Ligma has it run later
const rendererOf = () => {
  const [schema, hook, page] = ["rt_schema", "page_hook", "page"].map((file) => read(`src-tauri/src/native_renderer/${file}.js`));
  return [`(() => {\nconst findSchema = ${lean(schema)};\n${lean(hook)}\n})();\n//# sourceURL=ligma/page_hook.js`, `${lean(page)}\n//# sourceURL=ligma/page.js`];
};

const browser = [
  process.env.BROWSER,
  "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
].find((file) => file && fs.existsSync(file));
if (!browser) throw new Error("no Chromium browser found, set BROWSER to one");

// Before any of Ligma's: counts what they ask of the page, by script, and
// stands in for Figma's plugin API
const BEFORE = () => {
  const counts = (window.__counts = { on: false, by: {} });
  // The last of Ligma's to be called, by the name each is given below
  const caller = () => [...new Error().stack.matchAll(/ligma\/([\w.]+)\.js/g)].map(([, script]) => script).filter((script) => script !== "plugin_api").find((script, i, all) => script !== "tabs.BEFOREUNLOAD_JS" || i === all.length - 1);
  const add = (what, script) => {
    if (!counts.on || !script) return;
    const by = (counts.by[what] ??= {});
    by[script] = (by[script] ?? 0) + 1;
  };
  const count = (what) => counts.on && add(what, caller());
  // What each of Ligma's listeners and observers is run for, and the longest
  // any of its runs took
  const runs = (what, script, run) =>
    function (...args) {
      if (!counts.on) return run.apply(this, args);
      add(what, script);
      const start = performance.now();
      try {
        return run.apply(this, args);
      } finally {
        const most = (counts.by.longest ??= {});
        most[script] = Math.max(most[script] ?? 0, performance.now() - start);
      }
    };
  const listeners = new WeakMap();
  const { addEventListener, removeEventListener } = EventTarget.prototype;
  EventTarget.prototype.addEventListener = function (type, run, options) {
    const script = typeof run === "function" && caller();
    if (script && !listeners.has(run)) listeners.set(run, runs("events", script, run));
    return addEventListener.call(this ?? window, type, listeners.get(run) ?? run, options);
  };
  EventTarget.prototype.removeEventListener = function (type, run, options) {
    return removeEventListener.call(this ?? window, type, listeners.get(run) ?? run, options);
  };
  for (const name of ["MutationObserver", "ResizeObserver"]) {
    const Observer = window[name];
    window[name] = class extends Observer {
      constructor(run) {
        const script = caller();
        super(script ? runs("observers", script, run) : run);
      }
    };
  }
  const { requestAnimationFrame } = window;
  window.requestAnimationFrame = (run) => {
    const script = counts.on && caller();
    return requestAnimationFrame.call(window, script ? runs("frames", script, run) : run);
  };
  for (const name of ["setTimeout", "setInterval"]) {
    const set = window[name];
    window[name] = (run, ...rest) => {
      const script = typeof run === "function" && caller();
      return set.call(window, script ? (...args) => (add("timers", script), run(...args)) : run, ...rest);
    };
  }
  const wrap = (proto, name, what) => {
    const { value } = Object.getOwnPropertyDescriptor(proto, name);
    proto[name] = function (...args) {
      count(what);
      return value.apply(this, args);
    };
  };
  for (const name of ["querySelector", "querySelectorAll"]) wrap(Document.prototype, name, "searches"), wrap(Element.prototype, name, "smaller");
  wrap(Element.prototype, "getBoundingClientRect", "layouts");
  for (const [proto, names] of [[HTMLElement.prototype, ["offsetWidth", "offsetHeight", "offsetTop", "offsetLeft"]], [Element.prototype, ["clientWidth", "clientHeight", "scrollHeight"]]]) {
    for (const name of names) {
      const { get } = Object.getOwnPropertyDescriptor(proto, name);
      Object.defineProperty(proto, name, { configurable: true, get() { return count("layouts"), get.call(this); } });
    }
  }
  wrap(Storage.prototype, "setItem", "writes");
  wrap(History.prototype, "replaceState", "writes");
  // Told whether it's hidden by the test
  let hidden = false;
  Object.defineProperty(document, "hidden", { get: () => hidden });
  Object.defineProperty(document, "visibilityState", { get: () => (hidden ? "hidden" : "visible") });
  window.__hide = (now) => {
    hidden = now;
    document.dispatchEvent(new Event("visibilitychange"));
  };

  const nodes = (window.__nodes = new Map());
  const looks = (window.__looks = new Map());
  const layer = (id, model) => ({ id, type: "RECTANGLE", removed: false, name: id, fills: [], getSharedPluginData: () => (model ? "{}" : ""), getPluginData: () => "", parent: null });
  for (let i = 0; i < 400; i++) nodes.set(`1:${i}`, layer(`1:${i}`, i % 10 === 3));
  const page = { id: "0:1", type: "PAGE", removed: false, selection: [], findAllWithCriteria: () => [], children: [] };
  window.__view = { x: 0, y: 0, zoom: 1 };
  window.figma = {
    editorType: "figma",
    currentPage: page,
    root: { children: [page] },
    viewport: {
      get bounds() { return { x: window.__view.x, y: window.__view.y, width: 1000, height: 800 }; },
      get zoom() { return window.__view.zoom; },
    },
    getNodeByIdAsync: async (id) => {
      count("lookups");
      // Frame colors looks them up too, for its own part
      if (caller() === "three_d") looks.set(id, (looks.get(id) ?? 0) + 1);
      return nodes.get(id) ?? null;
    },
    getNodeById: (id) => (count("lookups"), nodes.get(id) ?? null),
    on() {},
    off() {},
  };
};

// A file to edit, in place of the stand-in `BEFORE` has, for what's done to
// the layers in it: as Figma's plugin API has them, a group goes once it's
// empty, a removed layer can't be used, and only a page's own can be its
// selection. `window.__file` makes layers as the user or someone else does
const FILE = () => {
  const times = ([[a, c, e], [b, d, f]], [[g, i, k], [h, j, l]]) => [[a * g + c * h, a * i + c * j, a * k + c * l + e], [b * g + d * h, b * i + d * j, b * k + d * l + f]];
  const nodes = new Map();
  const steps = [];
  let made = 0;
  const { figma } = window;
  const inInstance = (node) => !!node && (node.type === "INSTANCE" || inInstance(node.parent));
  class Layer {
    constructor(type, more) {
      Object.assign(this, { id: `7:${made++}`, type, name: type, removed: false, parent: null, visible: true, opacity: 1, width: 40, height: 30, relativeTransform: [[1, 0, 0], [0, 1, 0]], data: {} }, more);
      nodes.set(this.id, this);
    }
    get x() { return this.relativeTransform[0][2]; }
    get y() { return this.relativeTransform[1][2]; }
    get absoluteTransform() {
      let holder = this.parent;
      while (holder?.type === "GROUP") holder = holder.parent;
      return holder && holder.type !== "PAGE" ? times(holder.absoluteTransform, this.relativeTransform) : this.relativeTransform;
    }
    get absoluteBoundingBox() { const [[, , x], [, , y]] = this.absoluteTransform; return { x, y, width: this.width, height: this.height }; }
    get absoluteRenderBounds() { return this.absoluteBoundingBox; }
    use() { if (this.removed) throw new Error(`The node with id "${this.id}" does not exist`); }
    take() {
      const { parent } = this;
      if (!parent) return;
      parent.children = parent.children.filter((each) => each !== this);
      this.parent = null;
      if (parent.type === "GROUP" && !parent.children.length) parent.remove();
    }
    remove() {
      this.use();
      if (inInstance(this.parent)) throw new Error("Removing this node is not allowed");
      const within = new Set([this, ...this.findAll(() => true)]);
      for (const page of pages) page.deselect(within);
      this.take();
      this.gone();
    }
    gone() { this.removed = true; for (const child of this.children ?? []) child.gone(); }
    insertChild(at, child) {
      this.use();
      child.use();
      if (inInstance(this) || inInstance(child.parent)) throw new Error("Cannot move node. New parent is an instance or is inside of an instance");
      if (this.type === "COMPONENT_SET" && child.type !== "COMPONENT") throw new Error("A component set can only hold components");
      if (child.parent === this && this.children.indexOf(child) < at) at--;
      if (child.parent !== this) child.take();
      else this.children = this.children.filter((each) => each !== child);
      this.children = [...this.children.slice(0, at), child, ...this.children.slice(at)];
      child.parent = this;
    }
    appendChild(child) { this.insertChild(this.children.length, child); }
    clone() {
      this.use();
      const { id, parent, children, data, ...rest } = this;
      const copy = new Layer(this.type, { ...rest, data: { ...data }, ...(children && { children: [] }) });
      for (const child of children ?? []) copy.appendChild(child.clone());
      figma.currentPage.appendChild(copy);
      return copy;
    }
    resizeWithoutConstraints(width, height) { this.use(); Object.assign(this, { width, height }); }
    resize(width, height) { this.resizeWithoutConstraints(width, height); }
    rescale(by) { this.resize(this.width * by, this.height * by); }
    findAll(test) { return (this.children ?? []).flatMap((child) => [...(test(child) ? [child] : []), ...child.findAll(test)]); }
    findAllWithCriteria({ sharedPluginData: { keys } = {} }) { return this.findAll((each) => !keys || keys.some((key) => each.data[key])); }
    getSharedPluginData(_, key) { return this.data[key] ?? ""; }
    getPluginData() { return ""; }
    getSharedPluginDataKeys() { return Object.keys(this.data); }
    setSharedPluginData(_, key, value) { this.use(); if (value) this.data[key] = value; else delete this.data[key]; }
    async exportAsync() {
      const canvas = Object.assign(document.createElement("canvas"), { width: Math.ceil(this.width), height: Math.ceil(this.height) });
      const context = canvas.getContext("2d");
      // Empty where it's hidden, or in something hidden
      const shown = (node) => !node || (node.visible && shown(node.parent));
      if (shown(this)) context.fillRect(0, 0, canvas.width, canvas.height);
      return new Uint8Array(await (await new Promise((done) => canvas.toBlob(done))).arrayBuffer());
    }
  }
  const solid = [{ type: "SOLID", color: { r: 1, g: 0, b: 0 }, opacity: 1, visible: true }];
  // Its outline as it is now
  const shape = (type, more) => Object.defineProperties(new Layer(type, { fills: solid, strokes: [], strokeGeometry: [], effects: [], vectorPaths: [], ...more }), {
    fillGeometry: { get() { return this.type === "VECTOR" ? this.vectorPaths : [{ windingRule: "NONZERO", data: `M 0 0 L ${this.width} 0 L ${this.width} ${this.height} L 0 ${this.height} Z` }]; } },
  });
  const { clone } = Layer.prototype;
  Layer.prototype.clone = function () {
    const copy = clone.call(this);
    if (!this.children) Object.defineProperty(copy, "fillGeometry", Object.getOwnPropertyDescriptor(this, "fillGeometry"));
    return copy;
  };
  // An instance with what's in it, which can't be moved or taken out
  Layer.prototype.createInstance = function () {
    const instance = new Layer("INSTANCE", { name: this.name, width: this.width, height: this.height, relativeTransform: this.relativeTransform, mainComponent: this, children: [] });
    const fill = (from, to) => {
      for (const child of from.children ?? []) {
        const { id, parent, children, data, ...rest } = child;
        const own = shape(child.type, { ...rest, id: `I${instance.id};${id}`, data: { ...data }, parent: to, ...(children && { children: [] }) });
        to.children.push(own);
        fill(child, own);
      }
    };
    fill(this, instance);
    figma.currentPage.appendChild(instance);
    return instance;
  };
  const pageOf = (id) => {
    let selection = [];
    const page = new Layer("PAGE", { id, children: [] });
    nodes.set(id, page);
    page.deselect = (gone) => (selection = selection.filter((each) => !gone.has(each)));
    return Object.defineProperty(page, "selection", {
      get: () => selection,
      set: (now) => {
        for (const node of now) {
          let at = node;
          while (at.parent) at = at.parent;
          if (at !== page) throw new Error("The selection of a page can only include nodes in that page");
        }
        selection = now;
      },
    });
  };
  const pages = [pageOf("0:1"), pageOf("0:2")];
  let page = pages[0];
  const add = (node, parent = page) => (parent.appendChild(node), node);
  Object.assign(figma, {
    mixed: Symbol("mixed"),
    root: { children: pages },
    notify() {},
    commitUndo() {},
    // Takes back the user's own last step, whatever it was
    triggerUndo: () => steps.pop()?.(),
    getNodeById: (id) => (nodes.get(id)?.removed === false ? nodes.get(id) : null),
    getNodeByIdAsync: async (id) => figma.getNodeById(id),
    createRectangle: () => add(shape("RECTANGLE")),
    createNodeFromSvg() {
      const frame = add(new Layer("FRAME", { children: [] }));
      add(shape("VECTOR"), frame);
      return frame;
    },
    createVector: () => add(shape("VECTOR")),
    createImage: () => ({ hash: `image ${made++}` }),
    getImageByHash: () => ({ getSizeAsync: async () => ({ width: 40, height: 30 }), getBytesAsync: async () => file.layer("image").exportAsync() }),
    group(each, parent, at = parent.children.length) {
      const group = new Layer("GROUP", { children: [] });
      parent.insertChild(at, group);
      for (const node of each) group.appendChild(node);
      return group;
    },
    ungroup(group) {
      const { parent, children } = group;
      const at = parent.children.indexOf(group);
      children.forEach((child, i) => parent.insertChild(at + i, child));
      return children;
    },
  });
  Object.defineProperty(figma, "activeUsers", { get() { if (!file.users) throw new Error("Not available"); return file.users.map((sessionId) => ({ sessionId })); } });
  Object.defineProperty(figma, "currentPage", { get: () => page, set: (now) => (page = now) });
  Object.defineProperty(figma.viewport, "center", { value: { x: 0, y: 0 } });
  // Figma's store, among its modules, with who's in the file once that's said
  const store = { getState: () => ({ multiplayer: { sessionID: 7, allUsers: file.people?.map((sessionID) => ({ sessionID, name: "Someone", currentPageId: "0:1" })) } }), subscribe() {} };
  // And who's told of what's undone and done again, however it's asked for
  const stepped = new Set();
  const told = { E5: (each) => (stepped.add(each), () => { stepped.delete(each); }), EA: () => stepped.clear() };
  const load = Object.assign((id) => (id == 1 ? { store } : told), { m: { 1: () => "This API is intended only for debugging", 2: () => "undoRedoListener threw" } });
  window.rspackChunk_figma_web_bundler = Object.assign([], { push: ([, , run]) => run?.(load) });
  // Runs `run` with a plugin run as the `at`th thing asked of the plugin
  // API is on its way: the API's closed, so everything of it and its layers
  // throws from then on and nothing asked of it is answered, and there's
  // another, with layers of its own, after `away` ms with none. As one from
  // Figma's `menu` runs, that has no `getNodeById`. Gives how many things
  // were asked
  const across = async (at, run, { away = 0, menu = false } = {}) => {
    let now = 0;
    let asked = 0;
    const raws = new WeakMap();
    const raw = (value) => (Array.isArray(value) ? value.map(raw) : raws.get(value) ?? value);
    const api = () => {
      const born = ++now;
      const made = new Map();
      const open = () => {
        if (now !== born) throw new Error("Attempted access to object created in plugin, but the plugin has already been closed");
      };
      const of = (value) => {
        if (Array.isArray(value)) return value.some((each) => each instanceof Layer) ? value.map(of) : value;
        if (value instanceof Promise) {
          // Not by what looks at the layers all the time
          if (!/ligma\/(frame_colors|three_d)\.js/.test(new Error().stack) && ++asked === at) {
            // Between tasks, as it's always run
            setTimeout(plugin);
            return new Promise(() => {});
          }
          return new Promise((resolve, reject) => value.then((it) => now === born && resolve(of(it)), (error) => now === born && reject(error)));
        }
        if (!(value instanceof Layer || value === figma || (value?.getBytesAsync && !raws.has(value)))) return value;
        if (!made.has(value)) {
          const proxy = new Proxy(value, {
            get: (target, key) => {
              open();
              if (menu && born > 1 && key === "getNodeById") throw new Error("Cannot call with documentAccess: dynamic-page. Use figma.getNodeByIdAsync instead");
              const it = Reflect.get(target, key, target);
              return typeof it === "function" && key !== "constructor" ? (...args) => (open(), of(it.apply(target, args.map((arg) => (typeof arg === "function" ? (...given) => arg(...given.map(of)) : raw(arg)))))) : of(it);
            },
            set: (target, key, to) => (open(), Reflect.set(target, key, raw(to), target)),
          });
          raws.set(proxy, value);
          made.set(value, proxy);
        }
        return made.get(value);
      };
      return of(figma);
    };
    const plugin = () => {
      now++;
      window.figma = away ? undefined : api();
      if (away) setTimeout(() => (window.figma = api()), away);
    };
    window.figma = api();
    try {
      await run(plugin);
    } finally {
      window.figma = figma;
    }
    return asked;
  };
  const file = (window.__file = {
    across,
    people: null,
    users: null,
    stepped,
    nodes,
    pages,
    steps,
    layer: (name, parent, more) => add(shape("RECTANGLE", { name, ...more }), parent),
    holder: (type, name, parent, data = {}) => add(new Layer(type, { name, data, children: [] }), parent),
  });
};

// A page about as large as Figma's with a big file open
const row = (i) =>
  `<div data-testid="layer-row"><div data-testid="1:${i}-layers-panel-row"><span role="img" aria-label="Image" data-tooltip="Image"></span><span data-testid="tree-grid-row-content"><span>Layer ${i}</span></span></div></div>`;
const filler = Array.from({ length: 60 }, () => `<section>${Array.from({ length: 50 }, (_, i) => `<div class="a b${i}"><span data-testid="x${i}"><i></i></span></div>`).join("")}</section>`).join("");
const PAGE = `<!doctype html><title>Scripts</title><body><div id="react-page">
<div data-testid="navigation-bar"><div data-testid="navigation-bar-top-section"><button><span>File</span></button></div></div>
<div class="gpu-view-content"><canvas width="1000" height="600"></canvas></div>
<div data-testid="objects-panel">${Array.from({ length: 80 }, (_, i) => row(i)).join("")}</div>
<div class="properties_panel--propertiesPanel--a"><div role="tablist"><div role="tab" aria-selected="true">Design</div></div><p id="value">0</p></div>
<div id="spot"></div>${filler}</div>`;

// What runs in the page, each check by name
const CHECKS = async () => {
  const checks = [];
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const frame = () => new Promise(requestAnimationFrame);
  const is = (value, expected, what) => {
    if (JSON.stringify(value) !== JSON.stringify(expected)) throw new Error(`${what}: ${JSON.stringify(value)}, not ${JSON.stringify(expected)}`);
  };
  const ok = (value, what) => { if (!value) throw new Error(what); };
  const until = async (test, what, ms = 2500) => {
    for (const start = performance.now(); performance.now() - start < ms; await wait(20)) if (test()) return;
    throw new Error(what);
  };
  const check = async (name, run) => {
    try {
      checks.push([name, null, (await run()) ?? ""]);
    } catch (error) {
      checks.push([name, String(error?.message ?? error), ""]);
      // The rest would all fail in a tab one left hidden
      if (document.hidden) window.__hide(false);
    }
  };
  const counted = async (run) => {
    const counts = window.__counts;
    counts.by = {};
    counts.on = true;
    await run();
    counts.on = false;
    return Object.fromEntries(["searches", "smaller", "layouts", "lookups", "writes", "timers"].map((what) => [what, Object.values(counts.by[what] ?? {}).reduce((sum, n) => sum + n, 0)]));
  };
  const panel = document.querySelector('[data-testid="objects-panel"]');
  const spot = document.getElementById("spot");
  const canvas = document.querySelector("canvas");
  const marked = () => [...panel.children].filter((row) => row.querySelector("[data-ligma-3d-layer] [data-ligma-3d]")).map((row) => row.querySelector("[data-testid$=-layers-panel-row]").dataset.testid.split("-")[0]);
  const models = () => [...panel.children].map((row) => row.querySelector("[data-testid$=-layers-panel-row]").dataset.testid.split("-")[0]).filter((id) => window.__nodes.get(id).getSharedPluginData());
  const drawn = (i) => {
    const holder = document.createElement("div");
    holder.innerHTML = window.__row.replaceAll("1:0", `1:${i}`).replace("Layer 0", `Layer ${i}`);
    return holder.firstElementChild;
  };

  await check("`find` always finds what the page has first", async () => {
    const { find } = window.__ligmaDom;
    // As the scripts look for them: by attribute, class, tag, parent and list
    const selectors = ["[data-t1]", '[data-t1="b"]', '[data-t1="a"] > [data-t2]', "[data-t2]:not([data-t3])", '[class*="t-x"]', 'nav > [data-t1="a"], [data-t3]', '[data-t2="b"] > div > [data-t1]', "nav"];
    let seed = 7;
    const random = (n) => (seed = (seed * 48271) % 2147483647) % n;
    const make = () => {
      const node = document.createElement(random(5) ? "div" : "nav");
      for (const name of ["data-t1", "data-t2", "data-t3"]) if (!random(4)) node.setAttribute(name, "ab"[random(2)]);
      if (!random(5)) node.className = random(2) ? "t-x1" : "other";
      if (!random(2)) node.append(make());
      return node;
    };
    let found = 0;
    for (let round = 0; round < 4000; round++) {
      const inside = [spot, ...spot.querySelectorAll("*")];
      const node = inside[random(inside.length)];
      for (let i = random(3); i >= 0; i--) {
        const kind = inside.length > 60 ? 1 : random(6);
        if (kind === 0 || kind === 5) node.append(make());
        else if (kind === 1) (node === spot ? spot.lastElementChild : node)?.remove();
        else if (kind === 2) node.prepend(make());
        else if (node !== spot && kind === 3) node.setAttribute(["data-t1", "data-t2", "data-t3"][random(3)], "ab"[random(2)]);
        else if (node !== spot) random(2) ? node.removeAttribute(["data-t1", "data-t2", "data-t3"][random(3)]) : (node.className = random(2) ? "t-x2" : "");
      }
      // Now and then after the page has been seen to change, too
      if (!random(8)) await null;
      if (!random(400)) await frame();
      for (const selector of selectors) {
        if (random(3)) continue;
        const [ours, real] = [find(selector), document.querySelector(selector)];
        if (ours) found++;
        if (ours !== real) throw new Error(`round ${round}: ${selector} found ${ours?.outerHTML.slice(0, 80)}, not ${real?.outerHTML.slice(0, 80)}`);
      }
    }
    spot.replaceChildren();
    is(selectors.map(find).filter((node) => node && !node.isConnected).length, 0, "gone ones still found");
    return `${found} found`;
  });

  await check("3D layers are marked in the layers panel, and only those", async () => {
    await until(() => marked().length, "none is marked", 5000);
    is(marked(), models(), "marked");
  });
  await check("so are ones that are scrolled to, drawn again or shown in a row that was another's", async () => {
    panel.append(...[80, 81, 82, 83, 84].map(drawn));
    await until(() => marked().includes("1:83"), "one that's scrolled to isn't marked");
    const again = [...panel.children].find((row) => row.innerHTML.includes('"1:3-'));
    const icon = document.createElement("span");
    icon.setAttribute("role", "img");
    icon.setAttribute("aria-label", "Image");
    again.querySelector('[role="img"]').replaceWith(icon);
    await until(() => marked().includes("1:3"), "one drawn again isn't marked");
    is(icon.getAttribute("aria-label"), "3D model", "its icon's name");
    again.querySelector("[data-testid$=-layers-panel-row]").dataset.testid = "1:5-layers-panel-row";
    await until(() => !icon.hasAttribute("data-ligma-3d-layer"), "a row for another layer now is still marked");
    is([icon.getAttribute("aria-label"), icon.childElementCount], ["Image", 0], "its icon's name, and what's in it");
    is(marked(), models(), "marked");
  });
  await check("and when they turn up with the tab hidden, once it's shown", async () => {
    window.__hide(true);
    panel.append(drawn(93));
    await wait(1200);
    const hidden = marked().includes("1:93");
    window.__hide(false);
    await until(() => marked().includes("1:93"), "it isn't marked");
    ok(!hidden, "it was marked while hidden");
  });
  // As when someone else placed it
  const becomes = (i) => (window.__nodes.get(`1:${i}`).getSharedPluginData = () => "{}");
  await check("one that's only told to be 3D 1 s after its row is marked too, with each looked up twice at most", async () => {
    const ids = [200, 201, 202, 203, 204, 205];
    panel.append(...ids.map(drawn));
    await wait(1000);
    is(marked().includes("1:201"), false, "marked before");
    becomes(201);
    // The rows go on changing, as when layers are moved
    for (const start = performance.now(); performance.now() - start < 5000; await wait(100)) panel.append(panel.lastElementChild);
    is(marked(), models(), "marked");
    is(ids.map((i) => window.__looks.get(`1:${i}`)), [2, 2, 2, 1, 2, 2], "times each was looked up");
  });
  await check("so is one told while the tab was hidden, or just after it's shown", async () => {
    panel.append(drawn(210));
    await until(() => window.__looks.get("1:210"), "it isn't looked up");
    window.__hide(true);
    await wait(2500);
    is(window.__looks.get("1:210"), 1, "times looked up while hidden");
    window.__hide(false);
    await wait(700);
    becomes(210);
    await until(() => marked().includes("1:210"), "it isn't marked", 4000);
  });
  await check("a new layers panel, and turning 3D off and on, too", async () => {
    window.__ligma3d.set({ on: false, rev: 2, session: 1 });
    await until(() => !document.querySelector("[data-ligma-3d-layer]"), "some are still marked");
    window.__ligma3d.set({ on: true, rev: 3, session: 1 });
    await until(() => marked().length === models().length, "not all are marked again");
    const parent = panel.parentElement;
    const next = panel.nextSibling;
    panel.remove();
    await wait(100);
    parent.insertBefore(panel, next);
    panel.append(drawn(103));
    await until(() => marked().includes("1:103"), "one in the new panel isn't marked");
  });

  await check("buttons come with Figma's bar for an image and its picker, and go with them", async () => {
    window.figma.currentPage.selection = [{ ...window.__nodes.get("1:3"), fills: [{ type: "IMAGE", imageHash: "a", filters: {} }], width: 10, height: 10 }];
    const bar = '<div data-secondary-toolbelt="true"><div><button class="c"><svg><path d="M9 6.5.5V15h6V9"/></svg><span>Crop</span></button></div></div>';
    spot.innerHTML = bar;
    await until(() => spot.querySelector("[data-ligma-3d-bar]"), "no Edit 3D");
    // The bar may be drawn again, and in another place
    spot.innerHTML = `<div>${bar}</div>`;
    await until(() => spot.querySelector("[data-ligma-3d-bar]"), "no Edit 3D in one drawn again");
    const { length } = document.querySelectorAll("[data-ligma-3d-bar]");
    is(length, 1, "buttons");
    const buttons =
      '<div class="image_settings_modal--modalNoPadding"><div><div><span><button>Fill</button></span></div><div><span><button aria-label="Rotate" data-tooltip="Rotate"><span></span></button></span></div></div><div class="image_settings_modal--imageContainer--a"><div><button data-tooltip="Upload">Upload</button></div></div></div>';
    spot.innerHTML = `<div data-testid="paint-picker-v2-modal"><fieldset value="IMAGE"></fieldset>${buttons}</div>`;
    await until(() => spot.querySelector("[data-ligma-adjustments]"), "no Adjustments");
    is(spot.querySelector("[data-ligma-adjustments]").parentElement.nextElementSibling?.firstElementChild.getAttribute("aria-label"), "Rotate", "what's right of it");
    spot.append(document.createElement("i"));
    await wait(50);
    is(spot.querySelectorAll("[data-ligma-adjustments]").length, 1, "how many");
    spot.querySelector("fieldset").setAttribute("value", "SOLID");
    spot.append(document.createElement("i"));
    await until(() => !spot.querySelector("[data-ligma-adjustments]"), "it's still there for a color");
    spot.replaceChildren();
    window.figma.currentPage.selection = [];
    await wait(50);
  });

  await check("Ligma's part of the image picker lines up with Figma's sliders, or sits as they do today", async () => {
    window.figma.currentPage.selection = [{ ...window.__nodes.get("1:3"), fills: [{ type: "IMAGE", imageHash: "a", filters: {} }], width: 10, height: 10 }];
    const names = ["Exposure", "Contrast", "Saturation", "Temperature", "Tint", "Highlights", "Shadows"];
    // As Figma's are: a label, and beside it a slider that names it
    const sliders = (left, column, right, named = true) =>
      names.map((name, i) => `<div style="display:grid;grid-template-columns:${column}px 1fr;padding:0 ${right}px 0 ${left}px;height:32px"><div id="label-${i}">${name}</div><div style="display:flex"><div style="position:relative;flex:1;margin:0 8px"><div role="slider" ${named ? `aria-labelledby="label-${i}"` : ""} style="position:absolute;inset:0"></div></div></div></div>`).join("");
    const found = async (...sizes) => {
      spot.innerHTML = `<div data-testid="paint-panel-color-value-container" class="paintPanelValueSelected--a" data-onboarding-key="paint-1-0"></div>
        <div data-testid="paint-picker-v2-modal" style="position:fixed;left:40px;top:0;width:240px"><fieldset value="IMAGE"></fieldset><div>${sliders(...sizes)}</div></div>`;
      await until(() => spot.querySelector('[data-ligma-color="section"]'), "no section");
      const section = spot.querySelector('[data-ligma-color="section"]');
      const style = getComputedStyle(section);
      const drawn = getComputedStyle(section.querySelector(".head")).paddingLeft;
      return [...["left", "column", "right"].map((name) => parseFloat(style.getPropertyValue(`--${name}`))), parseFloat(drawn)];
    };
    is(await found(16, 88, 16), [16, 88, 16, 16], "with today's sizes");
    is(await found(12, 96, 20), [12, 96, 20, 12], "with others");
    is(await found(12, 96, 20, false), [16, 88, 16, 16], "with sliders that don't name their labels");
    is(await found(60, 96, 20), [16, 88, 16, 16], "with sizes that can't be the sliders'");
    window.figma.currentPage.selection = [];
    spot.replaceChildren();
    await wait(50);
  });

  await check("a double click on a 3D layer is kept from Figma, and nothing after it", async () => {
    const canvas = document.querySelector("canvas");
    const box = canvas.getBoundingClientRect();
    window.figma.currentPage.selection = [{ ...window.__nodes.get("1:3"), absoluteBoundingBox: { x: 0, y: 0, width: 400, height: 400 } }];
    const seen = [];
    const heard = ({ type }) => seen.push(type);
    const types = ["pointerdown", "pointerup", "click", "dblclick"];
    for (const type of types) canvas.addEventListener(type, heard);
    const send = (type, x, detail = 0) => canvas.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: box.left + x, clientY: box.top + 20, detail }));
    // Further apart than the system has it for a double click, so none's told
    for (const x of [20, 25]) for (const type of ["pointerdown", "pointerup", "click"]) send(type, x, type === "click" ? 1 : 0);
    is(seen.splice(0), ["pointerdown", "pointerup", "click"], "seen of two presses");
    spot.innerHTML = "<button></button>";
    let clicked = 0;
    spot.firstChild.addEventListener("click", () => clicked++);
    // As Enter or a script does
    spot.firstChild.click();
    is(clicked, 1, "a button pressed from the keyboard after");
    for (const type of types) canvas.removeEventListener(type, heard);
    window.figma.currentPage.selection = [];
    spot.replaceChildren();
  });
  await check("a 3D model's numbers follow the arrow keys, from what's typed", async () => {
    const file = new TextEncoder().encode("v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n");
    const header = new TextEncoder().encode(JSON.stringify({ main: "a.obj", files: [["a.obj", file.length]] }));
    const size = new Uint8Array(4);
    new DataView(size.buffer).setUint32(0, header.length, true);
    const packed = new Uint8Array(await new Response(new Blob([size, header, file]).stream().pipeThrough(new CompressionStream("gzip"))).arrayBuffer());
    const data = { "3d": JSON.stringify({ model: "m", file: "a.obj", rx: 12, hash: "a", size: [100, 100] }), "3d-model": "1", "3d-model-0": btoa(String.fromCharCode(...packed)) };
    const node = {
      ...window.__nodes.get("1:3"), id: "9:9", width: 100, height: 100, removed: false, fills: [{ type: "IMAGE", imageHash: "a" }],
      absoluteTransform: [[1, 0, 0], [0, 1, 0]], absoluteBoundingBox: { x: 0, y: 0, width: 100, height: 100 },
      getSharedPluginData: (_, key) => data[key] ?? "", setSharedPluginData: (_, key, value) => (data[key] = value),
    };
    // Its shaders hold a browser without a GPU up for many seconds. Not for
    // the rest of the page's life, as an image is still made once it's closed
    for (const { prototype } of [HTMLCanvasElement, OffscreenCanvas]) {
      const { getContext } = prototype;
      prototype.getContext = function (kind, ...rest) { return kind === "webgl2" ? null : getContext.call(this, kind, ...rest); };
    }
    window.figma.currentPage.selection = [node];
    spot.innerHTML = '<div data-secondary-toolbelt="true"><div><button class="c"><svg><path d="M9 6.5.5V15h6V9"/></svg><span>Crop</span></button></div></div>';
    await until(() => spot.querySelector("[data-ligma-3d-bar]"), "no Edit 3D");
    spot.querySelector("[data-ligma-3d-bar]").click();
    await until(() => document.querySelector('[data-ligma-3d="panel"]'), "its editor isn't open");
    const field = document.querySelector('[data-ligma-3d="panel"] [aria-label="X Rotation (°)"]');
    const key = (name, more) => field.dispatchEvent(new KeyboardEvent("keydown", { key: name, bubbles: true, cancelable: true, ...more }));
    field.focus();
    const values = [field.value];
    key("ArrowUp");
    values.push(field.value);
    key("ArrowDown", { shiftKey: true });
    values.push(field.value);
    field.value = "40";
    key("ArrowUp");
    values.push(field.value, field.parentElement.querySelector("[type=range]").value);
    is(values, ["12°", "13°", "3°", "41°", "41"], "in the field, and what the slider's at");
    window.figma.currentPage.selection = [];
    spot.replaceChildren();
    await until(() => !document.querySelector('[data-ligma-3d="panel"]'), "its editor's still open");
  });
  await check("what's carried across a split is only what was pasted, whoever else adds to the page or shows another", async () => {
    const { currentPage: had, viewport } = window.figma;
    const { now } = performance;
    let later = 0;
    performance.now = () => now.call(performance) + later;
    viewport.center = { x: 0, y: 0 };
    let made = 0;
    const layer = (at, more) => {
      const node = {
        id: `5:${made++}`, type: "RECTANGLE", x: at, y: at, width: 10, height: 10, removed: false, parent: null,
        get absoluteBoundingBox() { return { x: this.x + (this.parent?.x ?? 0), y: this.y + (this.parent?.y ?? 0), width: this.width, height: this.height }; },
        remove() { this.removed = true; this.parent.children = this.parent.children.filter((each) => each !== this); },
        appendChild(child) { if (child.parent) child.parent.children = child.parent.children.filter((each) => each !== child); child.parent = this; this.children = [...this.children, child]; },
        ...more,
      };
      return node;
    };
    // As it lands: not under the pointer yet
    const add = (to, node) => (to.appendChild(node), node);
    const pageOf = (id) => layer(undefined, { id, type: "PAGE", selection: [], children: [], absoluteBoundingBox: undefined });
    const start = (count = 1, more = {}) => {
      const page = (window.figma.currentPage = pageOf("0:7"));
      const theirs = [add(page, layer(3))];
      const frame = add(page, layer(-200, { type: "FRAME", width: 400, height: 400, children: [] }));
      theirs.push(frame, add(frame, layer(4)));
      window.__ligmaCarryIn({ html: "<p>", offset: { x: 0, y: 0 }, count, at: [500, 300], ...more });
      const was = () => theirs.map(({ id, x, y, removed, parent }) => [id, x, y, removed, parent.id].join());
      return { page, frame, theirs, was };
    };
    const move = () => window.__ligmaCarryMove(700, 400);
    // How it ends, asked till it's told as Ligma does
    const ending = (keep) => {
      for (let i = 0; i < 200; i++) {
        const answer = window.__ligmaCarryEnd(keep);
        if (answer !== null) return answer;
        later += 50;
      }
      return "never";
    };
    try {
      for (const keep of [true, false]) {
        const ends = [keep, !keep];
        const how = keep ? "dropped there" : "dropped back";
        // Someone else's layer before ours, with it and after it
        {
          const { page, theirs, was } = start();
          theirs.push(add(page, layer(5)));
          const before = was();
          move();
          is([window.__ligmaCarryEnd(keep), was()], [null, before], `${how}, theirs first`);
          theirs.push(add(page, layer(6)));
          const ours = add(page, layer(7));
          // Selected a moment after it's there
          before.push(...was().slice(-1));
          move();
          is([was(), ours.x], [before, 7], `${how}, before ours is selected`);
          page.selection = [ours];
          move();
          theirs.push(add(page, layer(8)));
          before.push(...was().slice(-1));
          is([ending(keep), ours.removed, ours.x !== 7, was()], [...ends, true, before], `${how}, theirs around ours`);
        }
        // Never selected, so not known to be ours
        {
          const { page, theirs, was } = start();
          theirs.push(add(page, layer(5)));
          const before = was();
          move();
          is([ending(keep), was(), page.selection.length], [false, before, 0], `${how}, none selected`);
        }
        // Fewer than were carried, or one there before that's been clicked
        {
          const { page, theirs, was } = start(2);
          const ours = add(page, layer(7));
          theirs.push(ours);
          page.selection = [ours];
          const before = was();
          move();
          is([ending(keep), was()], [false, before], `${how}, one of two`);
          const other = start();
          other.page.selection = [other.theirs[2]];
          const there = other.was();
          move();
          is([ending(keep), other.was()], [false, there], `${how}, one that was there selected`);
        }
        // Pasted into the frame under the pointer: brought out of it
        {
          const { page, frame, theirs, was } = start();
          theirs.push(add(frame, layer(5)));
          const before = was();
          const ours = add(frame, layer(7));
          page.selection = [ours];
          move();
          is([ending(keep), ours.removed, ours.parent === page, was()], [...ends, true, before], `${how}, into a frame`);
        }
        // Another page shown before it's landed
        {
          const { page, was } = start();
          const before = was();
          const other = (window.figma.currentPage = pageOf("0:8"));
          const [one, two] = [add(other, layer(5)), add(other, layer(50))];
          other.selection = [two];
          move();
          is([window.__ligmaCarryEnd(keep), one.x, two.x, one.removed, two.removed], [null, 5, 50, false, false], `${how}, with another page shown`);
          const ours = add(page, layer(7));
          page.selection = [ours];
          is([ending(keep), ours.removed, ours.x !== 7, was(), other.selection.length], [...ends, true, before, 1], `${how}, once it's landed there`);
        }
        // Figma pastes into the page shown, so there if it's shown by then
        {
          const { page, was } = start();
          const before = was();
          const other = (window.figma.currentPage = pageOf("0:8"));
          const theirs = add(other, layer(50));
          other.selection = [theirs];
          // Seen by itself, with the pointer still
          await frame();
          await frame();
          const ours = add(other, layer(7));
          other.selection = [ours];
          move();
          is([ending(keep), ours.removed, ours.x !== 7, theirs.x, theirs.removed, was(), page.selection.length], [...ends, true, 50, false, before, 0], `${how}, landed on the page shown`);
        }
        // Figma pastes a main component as an instance of it, and a set in
        // its own file as another set
        for (const [what, type, mains, file, told] of [
          ["a main component", "INSTANCE", 1, "/design/other/x", "copied"],
          ["a set", "COMPONENT_SET", 1, "/design/other/x", true],
          ["a set in its own file", "COMPONENT_SET", 1, location.pathname, "copied"],
          ["a frame in its own file", "FRAME", 0, location.pathname, true],
        ]) {
          const { page } = start(1, { mains, file });
          const variant = { id: "5:99", type: "COMPONENT" };
          const ours = add(page, layer(7, { type, findAll: (is) => (type === "COMPONENT_SET" ? [variant] : []).filter(is) }));
          page.selection = [ours];
          move();
          is([ending(keep), ours.removed], [keep && told, !keep], `${how}, ${what}`);
        }
        // One Figma won't have moved, as a connector attached to others may
        // be, leaves the rest where they belong, however far they're taken
        for (const [what, told] of [["refusing", "copied"], ["staying", "copied"], ["following by itself", true]]) {
          const { page } = start(3);
          const [first, last] = [layer(100), layer(130)];
          const stuck = layer(0);
          let to = 0;
          for (const key of ["x", "y"])
            Object.defineProperty(stuck, key, {
              get: () => (what === "following by itself" ? first[key] - 100 : 0),
              set: () => { to++; if (what !== "staying") throw new Error("Cannot move"); },
            });
          const ours = [first, stuck, last].map((each) => add(page, each));
          page.selection = ours;
          for (const x of [500, 900, 700]) window.__ligmaCarryMove(x, 400);
          const box = canvas.getBoundingClientRect();
          const at = [700 - box.left - box.width / 2 + 100, 700 - box.left - box.width / 2 + 130];
          is([first.x, last.x].map(Math.round), at.map(Math.round), `${how}, with one ${what}: the others`);
          is([ending(keep), ours.map(({ removed }) => removed)], [keep && told, ours.map(() => !keep)], `${how}, with one ${what}`);
        }
      }
    } finally {
      delete performance.now;
      delete viewport.center;
      window.figma.currentPage = had;
    }
  });
  await check("what's carried out of a split is taken away only as it was carried", async () => {
    const { currentPage: had, viewport } = window.figma;
    viewport.center = { x: 0, y: 0 };
    const target = document.body.appendChild(Object.assign(document.createElement("input"), { className: "focus-target" }));
    target.addEventListener("copy", (event) => (event.preventDefault(), event.clipboardData.setData("text/html", "<p>")));
    window.__ligmaSplit(false, { mine: [0, 0, 600, 900], theirs: [600, 0, 1200, 900] });
    const press = (type, x, buttons) => canvas.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: 300, buttons }));
    try {
      for (const [what, meanwhile, left] of [
        ["as it was", () => {}, 0],
        ["moved, as the drag does", (frame) => (frame.x += 50), 0],
        ["with a layer someone's put in it", (frame) => frame.children.push({ id: "6:3", type: "RECTANGLE", width: 1, height: 1 }), 1],
        ["with its text changed", (frame) => (frame.children[0].characters = "new"), 1],
        ["with its text colored", (frame) => (frame.children[0].fills = [{ type: "SOLID", color: { r: 1, g: 0, b: 0 } }]), 1],
        ["renamed", (frame) => (frame.name = "new"), 1],
        ["with a variable's color another where it's dragged", (frame) => (frame.children[0].strokes = [{ type: "SOLID", color: { r: 1, g: 0, b: 0 }, boundVariables: { color: { type: "VARIABLE_ALIAS", id: "v" } } }]), 0],
      ]) {
        const box = canvas.getBoundingClientRect();
        const text = { id: "6:2", type: "TEXT", characters: "old", width: 5, height: 5, fills: [], strokes: [{ type: "SOLID", color: { r: 0, g: 0, b: 0 }, boundVariables: { color: { type: "VARIABLE_ALIAS", id: "v" } } }] };
        const frame = {
          id: "6:1", type: "FRAME", x: -1e5, y: -1e5, width: 2e5, height: 2e5, removed: false, children: [text],
          get absoluteBoundingBox() { return { x: this.x, y: this.y, width: this.width, height: this.height }; },
          findAll() { return this.children; }, remove() { this.removed = true; },
        };
        window.figma.currentPage = { id: "0:9", type: "PAGE", selection: [frame], children: [frame] };
        press("pointerdown", box.left + 50, 1);
        press("pointermove", box.left + 60, 1);
        press("pointermove", 700, 1);
        press("pointerup", 700, 0);
        is([window.__ligmaCarryOut()?.html, window.__ligmaCarryOut()?.count], ["<p>", 1], `${what}: carried`);
        meanwhile(frame);
        window.__ligmaCarryDone(true);
        await wait(120);
        is(frame.removed, !left, `${what}: taken away`);
      }
      // What only a copy landed of stays, back where it was
      {
        const box = canvas.getBoundingClientRect();
        const make = (id, type, more) => ({
          id, type, width: 2e5, height: 2e5, removed: false, relativeTransform: [[1, 0, -1e5], [0, 1, -1e5]],
          get x() { return this.relativeTransform[0][2]; }, set x(x) { this.relativeTransform = [[1, 0, x], [0, 1, this.y]]; },
          get y() { return this.relativeTransform[1][2]; }, set y(y) { this.relativeTransform = [[1, 0, this.x], [0, 1, y]]; },
          get absoluteBoundingBox() { return { x: this.x, y: this.y, width: this.width, height: this.height }; },
          findAll: (is) => [].filter(is), remove() { this.removed = true; }, ...more,
        });
        const holder = (id, type) => ({
          id, type, children: [],
          insertChild(at, node) {
            const from = node.parent.children;
            from.splice(from.indexOf(node), 1);
            this.children.splice(at, 0, node);
            node.parent = this;
          },
        });
        const page = Object.assign(holder("0:9", "PAGE"), { selection: [] });
        const frame = holder("6:1", "FRAME");
        const nodes = ["6:2", "6:3", "6:4"].map((id) => make(id, id === "6:3" ? "RECTANGLE" : "COMPONENT", { parent: frame }));
        frame.children.push(...nodes);
        frame.parent = page;
        page.children.push(frame);
        page.selection = [nodes[2], nodes[0]];
        window.figma.currentPage = page;
        press("pointerdown", box.left + 50, 1);
        press("pointermove", box.left + 60, 1);
        press("pointermove", 700, 1);
        press("pointerup", 700, 0);
        is([window.__ligmaCarryOut()?.mains, window.__ligmaCarryOut()?.file], [2, location.pathname], "a main component: carried");
        // As the drag out of its frame does
        for (const node of [nodes[0], nodes[2]]) page.insertChild(0, node);
        window.__ligmaCarryFollow(900, 500);
        window.__ligmaCarryDone("copied");
        await wait(120);
        is([frame.children.map((n) => n.id), nodes.map((n) => [n.removed, n.x, n.y])], [["6:2", "6:3", "6:4"], nodes.map(() => [false, -1e5, -1e5])], "a main component: back where it was");
      }
    } finally {
      window.__ligmaSplit(false);
      window.__ligmaSplitTake();
      target.remove();
      delete viewport.center;
      window.figma.currentPage = had;
    }
  });
  await check("the canvas takes each of two themes picked shortly after each other", async () => {
    const { body } = document;
    const had = ["data-preferred-theme", "data-enhanced-contrast"].map((name) => [name, body.getAttribute(name)]);
    body.setAttribute("data-preferred-theme", "dark");
    // As Figma's canvas does
    let colors = 0;
    const watch = new MutationObserver(function updateColorsInFullscreen() {
      getComputedStyle(body);
      colors++;
    });
    watch.observe(body, { attributes: true, attributeFilter: ["data-preferred-theme", "data-enhanced-contrast"] });
    // A hidden tab's timers wait
    const { setTimeout: real } = window;
    const waiting = [];
    window.setTimeout = (run, ...more) => (waiting.push(run), 0);
    try {
      for (const [rev, dark] of [[2, "a"], [3, "b"]]) {
        colors = 0;
        window.__ligmaAppearance({ rev, scheme: "system", light: "", dark, font: null });
        await new Promise((done) => {
          const { port1, port2 } = new MessageChannel();
          port1.onmessage = done;
          port2.postMessage(null);
        });
        is(colors > 0, true, `theme ${dark}`);
      }
    } finally {
      window.setTimeout = real;
      waiting.forEach((run) => run());
      watch.disconnect();
      for (const [name, value] of had) value === null ? body.removeAttribute(name) : body.setAttribute(name, value);
      localStorage.removeItem("ligma-appearance");
    }
  });
  await check("Pencil's panel has the lasso's looks while that's picked, and no longer", async () => {
    const item = (name) => `<div role="menuitemradio" tabindex="0"><span><svg data-fpl-icon-size="24"></svg></span><div>${name}</div></div>`;
    spot.innerHTML = `<div><div role="group"><button data-testid="Pencil-tool" aria-pressed="false"><svg></svg></button><button data-testid="PenTools-chevron" id="creation"></button></div></div>
      <div role="menu" aria-labelledby="creation">${item("Pen")}${item("Pencil")}</div>
      <div data-testid="non-consumed-style-panel"><div><h2>Stroke</h2><button data-testid="pencilToolPanel.addButton"></button></div><div role="grid"></div></div>`;
    const chevron = document.getElementById("creation");
    const pencil = spot.querySelector('[data-testid="Pencil-tool"]');
    const looks = () => [document.documentElement.getAttribute("data-ligma-lasso"), getComputedStyle(spot.querySelector("h2")).visibility, getComputedStyle(spot.querySelector("h2"), "::after").content];
    chevron.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    await until(() => spot.querySelector("[role=menu] [data-ligma-lasso]"), "it isn't in the menu");
    [...spot.querySelectorAll("[role=menuitemradio]")].find((item) => item.textContent === "Pencil").addEventListener("click", () => pencil.setAttribute("aria-pressed", "true"));
    is(looks(), [null, "visible", "none"], "before");
    spot.querySelector("[role=menu] [data-ligma-lasso]").click();
    await until(() => document.documentElement.getAttribute("data-ligma-lasso") === "active", "it isn't on");
    is(looks(), ["active", "hidden", '"Fill"'], "with the lasso");
    pencil.setAttribute("aria-pressed", "false");
    await null;
    is(looks(), ["picked", "visible", "none"], "with another tool");
    pencil.setAttribute("aria-pressed", "true");
    await null;
    is(looks(), ["active", "hidden", '"Fill"'], "with the lasso again");
    // In the half of a split that isn't focused, a press starts the lasso
    // and focuses it
    const press = (type, more) => document.querySelector("canvas").dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: 500, clientY: 300, ...more }));
    window.__ligmaSplit(true);
    is([press("pointerdown"), window.__ligmaSplitTake()], [false, "focus"], "a press in the other half of a split");
    press("pointercancel");
    window.__ligmaSplit(false);
    [...spot.querySelectorAll("[role=menuitemradio]")].find((item) => item.textContent === "Pen").click();
    is(looks(), [null, "visible", "none"], "with Pen picked");
    spot.replaceChildren();
  });
  await check("the page has the panels' color behind it as soon as there's a canvas, till it's gone", async () => {
    const view = document.querySelector(".gpu-view-content");
    const place = view.nextSibling;
    const editor = () => document.body.hasAttribute("data-ligma-editor");
    is(editor(), true, "with one");
    view.remove();
    await null;
    is(editor(), false, "without");
    const holder = document.createElement("div");
    holder.append(view);
    place.before(holder);
    await null;
    is(editor(), true, "with one put in inside another");
    holder.replaceWith(view);
    await null;
    is(editor(), true, "with it moved");
    view.className = "";
    await null;
    is(editor(), false, "with what held it there, but for something else");
    view.className = "gpu-view-content";
    await null;
    is(editor(), true, "with what's there made to hold one");
  });

  await check("the rail shows a plugin, and is put back as Figma draws its own again", async () => {
    const top = () => document.querySelector('[data-testid="navigation-bar-top-section"]');
    const shown = () => [...(document.getElementById("ligma-rail")?.querySelectorAll("button") ?? [])].map((button) => button.getAttribute("aria-label"));
    const plugin = (name) => ({ name, manifest: `C:/${name}/manifest.json`, editorTypes: ["figma"], commands: [], icon: null });
    const all = { plugins: true, widgets: true };
    window.__ligmaDevPlugins.set([plugin("One")], all, false);
    await until(() => shown().length === 1 && top().nextElementSibling?.id === "ligma-rail", "it isn't there");
    window.__ligmaDevPlugins.set([plugin("One"), plugin("Two")], all, false);
    await until(() => shown().length === 2, "a second one isn't there");
    document.getElementById("ligma-rail").remove();
    await until(() => shown().length === 2, "it isn't put back");
    document.querySelector("#ligma-rail button").remove();
    top().append(document.createElement("i"));
    await until(() => shown().length === 2, "a button that's gone isn't put back");
    top().replaceWith(top().cloneNode(true));
    await until(() => shown().length === 2 && top().nextElementSibling?.id === "ligma-rail", "it isn't by the new one");
    window.__ligmaDevPlugins.set([plugin("One")], { ...all, plugins: false }, false);
    await until(() => !document.getElementById("ligma-rail"), "it's still there once turned off");
    window.__ligmaDevPlugins.set([plugin("One")], all, false);
    await until(() => shown().length === 1, "it isn't back");
  });
  await check("the MCP section comes and goes with Figma's", async () => {
    window.__ligmaMcpLog.status({ on: true, connected: true, version: "1" });
    const panel = document.querySelector('[class*="properties_panel--propertiesPanel--"]');
    const ours = () => document.querySelector("[data-ligma-mcp]");
    const figmas = (inside) => {
      panel.querySelector("[data-onboarding-key]")?.remove();
      panel.insertAdjacentHTML("beforeend", `<div data-onboarding-key="design-mode-mcp-agents-panel-callout-target"><div>${inside}</div></div>`);
    };
    // One that turns for good would have the page drawn again all the while
    const turning = () => ours().getAnimations({ subtree: true }).length;
    document.head.insertAdjacentHTML("beforeend", "<style>@keyframes turn { to { transform: rotate(1turn) } } .turns { animation: turn 1s linear infinite }</style>");
    figmas('<span>MCP</span><div role="status" class="turns">Loading</div>');
    await until(ours, "it isn't there while Figma's is loading");
    is(turning(), 0, "it says it's loading for good");
    figmas("<span>Set up agents</span><button></button>");
    await until(() => ours()?.querySelector("button"), "it isn't there while Figma shows a card about agents");
    is(ours().textContent.includes("Set up agents"), false, "made after the card");
    is(!!ours().querySelector('[role="button"]') && ours().textContent.includes("Ligma MCP"), true, "it has a heading of its own");
    figmas("<span>MCP</span><button></button>");
    await until(() => !ours()?.querySelector(".ligma-mcp-own-row"), "it isn't made after Figma's once that's there");
    await until(() => ours()?.querySelector("button"), "it has no button once Figma's has loaded");
    is(ours().textContent.includes("Ligma MCP"), true, "it's named");
    is(document.querySelectorAll("[data-ligma-mcp]").length, 1, "how many there are");
    await until(() => ours()?.previousElementSibling === panel.lastElementChild.previousElementSibling && ours(), "it isn't after Figma's");
    panel.querySelector("[data-onboarding-key]").remove();
    await until(() => ours()?.previousElementSibling === panel.firstElementChild, "it isn't under the heading");
    panel.querySelector('[role="tab"]').setAttribute("aria-selected", "false");
    spot.append(document.createElement("i"));
    await until(() => !ours(), "it's there with another tab picked");
    panel.querySelector('[role="tab"]').setAttribute("aria-selected", "true");
    spot.replaceChildren();
    await until(ours, "it isn't back");
    window.__ligmaMcpLog.status({ on: false });
    is(!!ours(), false, "there once it's off");
    window.__ligmaMcpLog.status({ on: true, connected: true, version: "1" });
    spot.replaceChildren(document.createElement("i"));
    await until(ours, "it isn't back once it's on");
  });
  await check("what Figma has taken out of the page is let go of", async () => {
    const gone = {};
    const put = async (name, html, inside = spot, there = () => true) => {
      const holder = document.createElement("div");
      holder.innerHTML = html;
      inside.append(holder);
      gone[name] = new WeakRef(holder);
      await until(there, `${name} wasn't seen to`);
      holder.remove();
    };
    await put("the loading logo", '<svg class="progress_bar--strokedLogo--a"></svg>', spot, () => spot.querySelector("[data-ligma-logo]"));
    await put("a layer's row", window.__row.replaceAll("1:0", "1:113"), panel, () => marked().includes("1:113"));
    await put("the picker", '<div data-testid="paint-picker-v2-modal"><fieldset value="IMAGE"></fieldset></div>');
    await put("the pages list", '<div role="grid"><div data-page-row-id="0:1"></div></div>');
    spot.replaceChildren(document.createElement("i"));
    // The logo's own wait is 3 s
    for (let i = 0; i < 12 && Object.values(gone).some((ref) => ref.deref()); i++) {
      await wait(500);
      spot.replaceChildren(document.createElement("i"));
      gc();
    }
    is(Object.keys(gone).filter((name) => gone[name].deref()), [], "still held");
  });

  const value = document.getElementById("value");
  const edit = async (frames) => {
    for (let i = 0; i < frames; i++) {
      value.replaceChildren(String(i), document.createElement("b"));
      if (i % 10 === 0) spot.replaceChildren(document.createElement("div"));
      await frame();
    }
    spot.replaceChildren();
  };
  const pan = async (ms) => {
    for (const start = performance.now(); performance.now() - start < ms; ) {
      window.__view = { ...window.__view, x: window.__view.x + 3 };
      canvas.dispatchEvent(new WheelEvent("wheel", { bubbles: true, deltaX: 3 }));
      value.replaceChildren(String(window.__view.x));
      await frame();
    }
  };
  // What's still to come of the above
  await wait(2500);
  const did = {};
  await check("an edit that adds to the page doesn't have all of it searched", async () => {
    did.editing = await counted(() => edit(240));
    const each = did.editing.searches / 240;
    ok(each <= 0.5, `${each.toFixed(1)} searches a frame`);
    is(did.editing.lookups, 0, "layers looked up");
    return `${each.toFixed(2)} searches a frame`;
  });
  await wait(2500);
  await check("a page nobody touches is all but left alone", async () => {
    did.still = await counted(() => wait(4000));
    is([did.still.lookups, did.still.layouts, did.still.writes], [0, 0, 0], "layers looked up, layouts and writes");
    ok(did.still.searches <= 4, `${did.still.searches / 4} searches a second`);
    return `${did.still.searches / 4} searches a second`;
  });
  await check("nothing's written, looked up or measured while the view moves, and the address follows after", async () => {
    did.panning = await counted(() => pan(4000));
    is([did.panning.lookups, did.panning.writes, did.panning.layouts], [0, 0, 0], "layers looked up, writes and layouts");
    ok(did.panning.searches <= 4, `${did.panning.searches / 4} searches a second`);
    await until(() => new URLSearchParams(location.search).get("viewport")?.startsWith(`${-window.__view.x},`), "the address didn't follow");
    ok(Object.values({ ...localStorage, ...sessionStorage }).some((text) => text.includes(`${-window.__view.x},`)), "it isn't kept for a reload");
    return `${did.panning.searches / 4} searches a second`;
  });
  await check("one with a hidden tab does nothing", async () => {
    window.__hide(true);
    await wait(500);
    did.hidden = await counted(() => wait(2000));
    window.__hide(false);
    const { timers, ...rest } = did.hidden;
    is(rest, { searches: 0, smaller: 0, layouts: 0, lookups: 0, writes: 0 }, "it did");
  });
  window.__edit = edit;
  window.__pan = pan;
  return { checks, did };
};

// What ordinary edits do to the page, stood in for in a big file made up here:
// 6 pages of 40 boards, each of 5 frames of 20 layers, and 1,500 loose layers.
// Only the rows in view are in the layers panel, as in Figma's. Read of its
// layers, each `parent` counts one and `children` as many as it has, as each
// is made for whoever asks
const ACTIONS = () => {
  const counts = window.__counts;
  const read = (n) => counts.on && ((counts.by.reads ??= {}).all = (counts.by.reads.all ?? 0) + n);
  class Layer {
    #parent; #children;
    constructor(id, type, parent) {
      Object.assign(this, { id, type, name: `${type} ${id}`, fills: [], expanded: true, visible: true, layoutMode: "NONE", width: 100, height: 100 });
      this.#parent = parent;
      this.#children = [];
      parent?.add(this);
      window.__nodes.set(id, this);
    }
    add(child) { this.#children.push(child); }
    get parent() { return read(1), this.#parent; }
    get children() { return read(this.#children.length), [...this.#children]; }
    getSharedPluginData() { return ""; }
    getPluginData() { return ""; }
    findAllWithCriteria() { return []; }
  }
  const root = { type: "DOCUMENT", children: [], add(page) { this.children.push(page); } };
  const lists = [];
  for (let p = 0; p < 6; p++) {
    const page = Object.assign(new Layer(`0:${p + 1}`, "PAGE", root), { selection: [] });
    const list = [];
    let n = 0;
    const layer = (type, parent, depth) => (list.push([`${p + 2}:${n}`, depth]), new Layer(`${p + 2}:${n++}`, type, parent));
    for (let b = 0; b < 40; b++) {
      const board = layer("FRAME", page, 0);
      for (let f = 0; f < 5; f++) {
        const frame = layer("FRAME", board, 1);
        for (let i = 0; i < 20; i++) layer(["TEXT", "RECTANGLE", "VECTOR"][i % 3], frame, 2);
      }
    }
    for (let i = 0; i < 1500; i++) layer("RECTANGLE", page, 0);
    lists.push(list);
  }
  const { figma } = window;
  Object.assign(figma, { root, currentPage: root.children[0] });

  const frame = async () => {
    await new Promise(requestAnimationFrame);
    window.__canvas?.();
  };
  const panel = document.querySelector('[data-testid="objects-panel"]');
  const properties = document.querySelector('[class*="properties_panel--propertiesPanel--"]');
  const spot = document.getElementById("spot");
  const canvas = document.querySelector("canvas");
  document.head.insertAdjacentHTML("beforeend", "<style>.layer_row--row--a { position: relative; height: 32px; display: flex } .layer_row--box--a { position: absolute; inset: 0 } .layer_row--hovered--a { background: #eee } .layer_row--content--a { position: relative; display: flex; flex: 1 } [data-testid=objects-panel] { width: 240px; height: 1280px; overflow: hidden }</style>");
  const SHOWN = 40;
  let page = 0;
  let top = 0;
  const holder = document.createElement("template");
  const rowOf = ([id, depth]) => {
    holder.innerHTML = `<div data-testid="layer-row${depth < 2 ? "-with-children" : ""}" class="layer_row--row--a" aria-level="${depth + 1}"><div class="layer_row--box--a"></div><div class="layer_row--content--a" data-testid="${id}-layers-panel-row"><span style="width:${depth * 24}px"></span>${depth < 2 ? '<button data-testid="layers-panel-expand-caret"><svg width="8" height="8"></svg></button>' : ""}<span role="img" aria-label="Frame" data-tooltip="Frame"><svg width="16" height="16"><path d="M0 0h9"/></svg></span><span data-testid="tree-grid-row-content"><span>Layer ${id}</span></span></div></div>`;
    return holder.content.firstElementChild;
  };
  const fill = () => {
    top = 0;
    panel.replaceChildren(...lists[page].slice(0, SHOWN).map(rowOf));
  };
  const field = (i) => `<div class="field"><label>F${i}</label><input value="${i}" aria-label="Field ${i}"><button aria-label="More ${i}"><svg width="8" height="8"></svg></button></div>`;
  const select = (n) => {
    properties.querySelector("#fields")?.remove();
    properties.insertAdjacentHTML("beforeend", `<div id="fields">${Array.from({ length: n }, (_, i) => field(i)).join("")}</div>`);
    figma.currentPage.selection = [window.__nodes.get(lists[page][top + 3][0])];
  };
  const tell = (target, type, more = {}) => target.dispatchEvent(new (type.startsWith("key") ? KeyboardEvent : type.startsWith("pointer") ? PointerEvent : type.startsWith("mouse") ? MouseEvent : Event)(type, { bubbles: true, cancelable: true, composed: true, ...more }));
  const each = async (times, step) => {
    for (let i = 0; i < times; i++) {
      step(i);
      await frame();
    }
  };
  fill();
  select(40);
  window.__actions = {
    // The text's row takes its words for its name, and its size shows
    "typing 60 letters": () => each(60, (i) => {
      tell(document.body, "keydown", { key: "a", code: "KeyA" });
      tell(document.body, "input");
      panel.children[3].querySelector("[data-testid=tree-grid-row-content] > span").textContent = "a".repeat(i);
      properties.querySelector("input").setAttribute("value", i);
      tell(document.body, "keyup", { key: "a", code: "KeyA" });
    }),
    "dragging in a color picker": async () => {
      spot.innerHTML = `<div data-testid="paint-picker-v2-modal"><fieldset value="SOLID"></fieldset><div class="area" style="width:200px;height:200px"><i class="thumb"></i></div>${Array.from({ length: 6 }, (_, i) => field(i)).join("")}</div>`;
      const thumb = spot.querySelector(".thumb");
      await each(120, (i) => {
        tell(thumb, "pointermove", { buttons: 1, clientX: i, clientY: i });
        thumb.style.transform = `translate(${i}px, ${i}px)`;
        for (const input of spot.querySelectorAll("input")) input.setAttribute("value", i), (input.value = i);
        properties.querySelector("button").style.backgroundColor = `rgb(${i}, 0, 0)`;
      });
      spot.replaceChildren();
      await frame();
    },
    "dragging a number's label": () => each(120, (i) => {
      const input = properties.querySelectorAll("input")[2];
      tell(input, "pointermove", { buttons: 1, clientX: i });
      input.value = i;
      input.setAttribute("value", i);
    }),
    "scrolling the layers panel": () => each(120, () => {
      for (let i = 0; i < 2; i++) panel.firstElementChild.remove();
      panel.append(...lists[page].slice(top + SHOWN, top + SHOWN + 2).map(rowOf));
      top += 2;
      tell(panel, "wheel");
      tell(panel, "scroll");
    }),
    "pointing at layers": () => each(120, (i) => {
      const [from, to] = [panel.children[(i + 39) % 40], panel.children[i % 40]];
      tell(from, "pointerout"), tell(from, "mouseout");
      from.firstElementChild.className = "layer_row--box--a";
      tell(to, "pointerover"), tell(to, "mouseover"), tell(to, "pointermove"), tell(to, "mousemove");
      to.firstElementChild.className = "layer_row--box--a layer_row--hovered--a";
    }),
    "opening 15 menus": async () => {
      for (let i = 0; i < 15; i++) {
        tell(canvas, "pointerdown"), tell(canvas, "contextmenu");
        spot.innerHTML = `<div role="menu"><ul>${Array.from({ length: 30 }, (_, i) => `<li role="menuitem" data-testid="menu-item-${i}"><span>Item ${i}</span><kbd>⌘${i}</kbd></li>`).join("")}</ul></div>`;
        await frame();
        await frame();
        await frame();
        spot.replaceChildren();
        await frame();
      }
    },
    "undoing 40 times": () => each(40, (i) => {
      tell(document.body, "keydown", { key: "z", code: "KeyZ", ctrlKey: true });
      select(30 + (i % 2) * 10);
      panel.children[5].replaceWith(rowOf(lists[page][top + 5]));
    }),
    "switching page 20 times": async () => {
      for (let i = 0; i < 20; i++) {
        page = (page + 1) % 6;
        figma.currentPage = root.children[page];
        window.__canvas?.(page + 1);
        history.pushState(null, "", `/design/test?node-id=0-${page + 1}`);
        panel.replaceChildren();
        await frame();
        fill();
        select(10);
        for (let j = 0; j < 12; j++) await frame();
      }
    },
    // Two a frame
    "editing 200 layers": () => each(100, (i) => {
      const input = properties.querySelectorAll("input")[1];
      input.value = i;
      input.setAttribute("value", i);
      for (const [id] of lists[page].slice(i * 2, i * 2 + 2)) window.__nodes.get(id).width = i;
    }),
  };
  // Runs one, with what's asked for by it counted or not, as counting takes
  // longer than most of it
  window.__act = async (name, counted) => {
    counts.by = {};
    counts.on = counted;
    await window.__actions[name]();
    // What's put off till after
    await new Promise((resolve) => setTimeout(resolve, 300));
    counts.on = false;
    return counts.by;
  };
  // How frame colors have the rows look, and how they do once every row's
  // been done over, after the panel's changed as it does for each of these
  window.__colors = async () => {
    const looks = () => [...panel.querySelectorAll("[style], [data-ligma-frame-color]")].map((node) => `${node.className} ${node.getAttribute("style")} ${node.hasAttribute("data-ligma-frame-color")}`).join("\n");
    const settle = async () => { for (let i = 0; i < 3; i++) await frame(); };
    const icons = (row) => row.querySelector('[role="img"]');
    const changes = {
      "a layer's pointed at": () => (panel.children[2].firstElementChild.className = "layer_row--box--a layer_row--hovered--a"),
      "an icon's drawn again": () => icons(panel.children[4]).replaceWith(rowOf(lists[page][top + 4]).querySelector('[role="img"]')),
      "a row's another layer's": () => (panel.children[6].querySelector("[data-testid$=-layers-panel-row]").dataset.testid = `${lists[page][0][0]}-layers-panel-row`),
      "it's scrolled": () => (panel.firstElementChild.remove(), panel.append(rowOf(lists[page][top + SHOWN]))),
      "a frame's closed": () => {
        const row = panel.querySelector('[data-testid="layer-row-with-children"]');
        window.__nodes.get(row.querySelector("[data-testid$=-layers-panel-row]").dataset.testid.replace("-layers-panel-row", "")).expanded = false;
        row.querySelector("button").className = "closed";
      },
      "a layer's gone, and its row not yet": () => {
        const row = panel.children[8];
        window.__nodes.delete(row.querySelector("[data-testid$=-layers-panel-row]").dataset.testid.replace("-layers-panel-row", ""));
        row.querySelector("[data-testid$=-layers-panel-row]").className += " going";
      },
      "the plugin API's gone a while": async () => {
        const { figma } = window;
        window.figma = undefined;
        icons(panel.children[4]).className = "gone";
        await new Promise((resolve) => setTimeout(resolve, 1500));
        window.figma = figma;
        icons(panel.children[4]).className = "back";
      },
      "it changes while it's hidden": async () => {
        // One in a frame, so with a guide
        const row = [...panel.children].find((row) => row.querySelector("[data-testid$=-layers-panel-row][data-ligma-frame-color]"));
        panel.style.display = "none";
        icons(row).replaceWith(icons(row).cloneNode(true));
        await settle();
        panel.style.display = "";
        panel.children[2].firstElementChild.className = "layer_row--box--a";
      },
      // Returns whether the row's still colored
      "whether a frame's open can't be read": () => {
        const row = panel.querySelector('[data-testid="layer-row-with-children"]');
        const id = row.querySelector("[data-testid$=-layers-panel-row]").dataset.testid.replace("-layers-panel-row", "");
        Object.defineProperty(window.__nodes.get(id), "expanded", { get() { throw new Error("not now"); } });
        row.querySelector("button").className = "again";
        return () => row.hasAttribute("data-ligma-frame-color");
      },
      "a frame's added": () => {
        const [id, depth] = ["99:1", 0];
        new Layer(id, "FRAME", figma.currentPage);
        panel.prepend(rowOf([id, depth]));
      },
    };
    const wrong = [];
    for (const [name, change] of Object.entries(changes)) {
      // Past the second for which how many frames there are is kept
      await new Promise((resolve) => setTimeout(resolve, 1300));
      const colored = await change();
      await settle();
      const now = looks();
      window.__ligmaFrameColors(JSON.parse(localStorage.getItem("ligma-frame-colors")) ?? { on: true, tint: true, palette: "rainbow", rev: 2 });
      await settle();
      if (now !== looks() || !now.includes("oklch") || (typeof colored === "function" && !colored())) wrong.push(name);
    }
    return wrong;
  };
  return Object.keys(window.__actions);
};

// Figma's canvas, which sends its render worker a frame each time, all of the
// page's scene as another's shown, and downloads the page's images. And
// Ligma, which takes them and asks for those images
const CANVAS = async (page) => {
  const { port1, port2 } = new MessageChannel();
  const to = "/__ligma_native/secret/";
  let passed = 0;
  port2.onmessage = () => passed++;
  let answered = 0;
  port1.addEventListener("message", ({ data }) => (answered += data.result.frameApplied));
  let info = { x: 0, y: 0, width: 1000, height: 600, offsetX: 0, offsetY: 0, zoomScale: 0.5, isZooming: false, isPanning: false };
  document.querySelector("canvas").parentElement.style.cssText = "width: 1000px; height: 600px";
  window._fullscreen_ = {
    getViewportInfo: () => info,
    updateViewportInfo(x, y, width, height, offsetX, offsetY, zoomScale, isZooming, isPanning) {
      info = { x, y, width, height, offsetX, offsetY, zoomScale, isZooming, isPanning };
    },
    onFrame() {},
  };
  const ring = new ArrayBuffer((8 << 20) + 64);
  const positions = new Float64Array(ring, 0, 4);
  const IMAGES = 4;
  const images = await Promise.all(
    Array.from({ length: 6 * IMAGES }, async (_, n) => {
      const text = new TextEncoder().encode(`image ${n} `);
      const bytes = Uint8Array.from({ length: 100_000 }, (_, i) => text[i % text.length]);
      const hash = [...new Uint8Array(await crypto.subtle.digest("SHA-1", bytes))].map((b) => b.toString(16).padStart(2, "0")).join("");
      return { hash, url: `${location.origin}/figma-alpha/img/${hash.slice(0, 4)}/${hash.slice(4, 8)}/${hash.slice(8)}?n=${n}` };
    }),
  );
  let [sent, read, root, wrong] = [0, 0, 1, 0];
  const asked = [];
  const ask = async ({ hash, url }) => {
    const request = new XMLHttpRequest();
    request.open("GET", url);
    request.responseType = "arraybuffer";
    request.send();
    const key = window.__ligmaNative.image(hash);
    for (const until = performance.now() + 60_000; performance.now() < until && window.__ligmaNative.status(key).state === "pending"; ) await new Promise((resolve) => setTimeout(resolve, 20));
    if (window.__ligmaNative.status(key).state === "done") read++;
    window.__ligmaNative.drop(key);
  };
  window.__canvas = (shown) => {
    root = shown ?? root;
    const n = ++sent;
    const frame = {
      renderTreeForest: [new Uint8Array(shown ? 300_000 : 600).fill(n)],
      renderLayers: { staticLayer: { treeRootId: 1 }, dynamicLayers: [] },
      updateMode: shown ? 0 : 1,
      canvasRootNodeId: root,
      releasedNodeIds: [n],
      canvasToPixels: { scale: 0.5, offset: { x: -n, y: 64.5 } },
      devicePixelRatio: 1,
      backgroundColor: { red: 0.25, green: 0.5, blue: 0.75, alpha: 1 },
      checkerboardStyle: 2,
      pixelGrid: true,
      uiCommands: new Uint8Array(1800).fill(3),
      transportRevision: BigInt(n),
      sceneGeneration: BigInt(n),
    };
    port1.postMessage({ jsonrpc: "2.0", id: n, method: "sendCanvasFrameToRenderWorker", params: { frame } });
    // Ligma's taken it
    if (positions[1] === positions[0]) wrong++;
    positions[1] = positions[0];
    if (shown && window.__ligmaNative) for (const image of images.slice((shown - 1) * IMAGES, shown * IMAGES)) asked.push(ask(image));
  };
  // Once those asked for have been read, however long that takes
  window.__read = () => Promise.all(asked.splice(0)).then(() => {});
  const share = (what, buffer) => window.chrome.webview.dispatchEvent(Object.assign(new Event("sharedbufferreceived"), { additionalData: { [what]: true }, getBuffer: () => buffer }));
  const hook = window.__ligmaHook;
  window.__canvas(1);
  (0, eval)(page);
  share("ligmaFrames", ring);
  share("ligmaNative", new ArrayBuffer(19 * 8));
  window.__ligmaNative.pushTo(to);
  hook.push(to);
  wrong = 0;
  window.__canvas(1);
  if (!hook.replace(true)) throw new Error("Ligma can't draw");
  // What isn't as it should be with all that came
  window.__drawn = () => [
    ...(hook.error || hook.toWorker || !hook.replacing ? [`Ligma doesn't draw: ${hook.error}`] : []),
    ...(passed ? [`${passed} frames given to Figma's worker`] : []),
    ...(wrong ? [`${wrong} of ${sent} frames not in the memory Ligma reads`] : []),
    ...(answered < sent - 1 ? [`${answered} of ${sent} frames answered as taken`] : []),
    ...(read < IMAGES * 40 ? [`${read} images read`] : []),
  ];
};

const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const launched = [];
// A browser of its own with a page of `html`, `sources` run in it before it
const launch = async (html, sources) => {
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), "ligma-scripts-"));
  const running = spawn(
    browser,
    [
      "--headless=new",
      `--user-data-dir=${profile}`,
      "--remote-debugging-port=0",
      "--no-first-run",
      "--disable-extensions",
      "--disable-background-networking",
      "--disable-component-update",
      "--host-resolver-rules=MAP * ~NOTFOUND",
      "--disable-gpu",
      "--js-flags=--expose-gc",
      "about:blank",
    ],
    { stdio: "ignore" },
  );
  launched.push({ profile, running });
  const portFile = path.join(profile, "DevToolsActivePort");
  for (let i = 0; i < 600 && running.exitCode === null && !fs.existsSync(portFile); i++) await wait(100);
  const port = fs.readFileSync(portFile, "utf8").split("\n")[0];
  const { webSocketDebuggerUrl } = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: "PUT" })).json();
  const socket = new WebSocket(webSocketDebuggerUrl);
  await new Promise((resolve, reject) => ((socket.onopen = resolve), (socket.onerror = reject)));
  let ids = 0;
  const waiting = new Map();
  const send = (method, params = {}) =>
    new Promise((resolve, reject) => {
      waiting.set(++ids, { resolve, reject });
      socket.send(JSON.stringify({ id: ids, method, params }));
    });
  let loaded;
  const load = new Promise((resolve) => (loaded = resolve));
  const errors = new Set();
  let events = [];
  let traceEnded;
  socket.onmessage = ({ data }) => {
    const { id, method, params, result, error } = JSON.parse(data);
    if (id) {
      const { resolve, reject } = waiting.get(id);
      waiting.delete(id);
      return error ? reject(new Error(error.message)) : resolve(result);
    }
    if (method === "Page.loadEventFired") loaded();
    if (method === "Tracing.dataCollected") events.push(...params.value);
    if (method === "Tracing.tracingComplete") traceEnded();
    if (method === "Runtime.exceptionThrown") errors.add((params.exceptionDetails.exception?.description ?? params.exceptionDetails.text).split("\n").slice(0, 2).join(" "));
    if (method !== "Fetch.requestPaused") return;
    const { requestId, request } = params;
    const { pathname, searchParams } = new URL(request.url);
    if (pathname.startsWith("/__ligma_native/")) return send("Fetch.fulfillRequest", { requestId, responseCode: 204 });
    if (pathname.startsWith("/figma-alpha/img/")) return send("Fetch.fulfillRequest", { requestId, responseCode: 200, body: Buffer.alloc(100_000, `image ${searchParams.get("n")} `).toString("base64") });
    if (pathname !== "/design/test") return send("Fetch.failRequest", { requestId, errorReason: "Aborted" });
    send("Fetch.fulfillRequest", { requestId, responseCode: 200, responseHeaders: [{ name: "content-type", value: "text/html" }], body: Buffer.from(html).toString("base64") });
  };
  const evaluate = async (expression) => {
    const { result, exceptionDetails } = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  };
  await send("Page.enable");
  await send("Runtime.enable");
  await send("Fetch.enable", { patterns: [{ urlPattern: "*" }] });
  for (const source of sources) await send("Page.addScriptToEvaluateOnNewDocument", { source });
  await send("Page.navigate", { url: "https://www.figma.com/design/test" });
  await load;
  // The time each script takes while `run` does, the browser's own work for
  // it with it
  const timed = async (run) => {
    await send("Profiler.enable");
    await send("Profiler.setSamplingInterval", { interval: 200 });
    await send("Profiler.start");
    await run();
    const { profile } = await send("Profiler.stop");
    const nodes = new Map(profile.nodes.map((node) => [node.id, node]));
    for (const node of profile.nodes) for (const child of node.children ?? []) nodes.get(child).parent = node;
    const spent = {};
    profile.samples.forEach((id, i) => {
      let node = nodes.get(id);
      while (node && !node.callFrame.url.startsWith("ligma/")) node = node.parent;
      if (!node) return;
      const script = node.callFrame.url.slice(6, -3);
      spent[script] = (spent[script] ?? 0) + profile.timeDeltas[i] / 1000;
    });
    return spent;
  };
  const traced = async (run) => {
    events = [];
    const ended = new Promise((resolve) => (traceEnded = resolve));
    await send("Tracing.start", { transferMode: "ReportEvents", traceConfig: { includedCategories: ["blink", "devtools.timeline"] } });
    await run();
    await send("Tracing.end");
    await ended;
    return events;
  };
  return { send, evaluate, errors, timed, traced };
};

// What's written to the file while others edit it too, each check by name
// `half` is which of every two checks to do, as they're done in two pages
const FILE_CHECKS = async (part, parts) => {
  const checks = [];
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const is = (value, expected, what) => {
    if (JSON.stringify(value) !== JSON.stringify(expected)) throw new Error(`${what}: ${JSON.stringify(value)}, not ${JSON.stringify(expected)}`);
  };
  const until = async (test, what, ms = 5000) => {
    for (const start = performance.now(); performance.now() - start < ms; await wait(20)) if (test()) return;
    throw new Error(what);
  };
  const { figma, __file: file } = window;
  let count = 0;
  const check = async (name, run) => {
    if (count++ % parts !== part) return;
    try {
      await run();
      checks.push([name, null]);
    } catch (error) {
      checks.push([name, String(error?.message ?? error)]);
    }
    for (const cancel of document.querySelectorAll("[data-ligma-effects-ui] button")) if (cancel.textContent === "Cancel") cancel.click();
    for (const page of file.pages) {
      page.selection = [];
      for (const node of [...page.children]) if (!node.removed) node.remove();
    }
    figma.currentPage = file.pages[0];
    file.steps.length = 0;
    file.people = file.users = null;
  };
  document.getElementById("spot").innerHTML = '<div class="cachedSubtree"><div id="effects-panel"></div></div>';
  const button = async (test, what) => {
    let found;
    await until(() => (found = [...document.querySelectorAll("[data-ligma-effects-section] button, [data-ligma-effects-ui] button")].find(test)), `no ${what}`);
    return found;
  };
  // In the section, once it's of what's selected now
  const press = async (label) => {
    document.querySelector("[data-ligma-effects-section]")?.remove();
    (await button((each) => each.getAttribute("aria-label") === label, label)).click();
  };
  const say = async (text) => (await button((each) => each.textContent.startsWith(text), text)).click();
  const apply = async () => (await button((each) => each.matches(".button.primary") && !each.disabled, "way to apply it")).click();
  // An effect's group as Ligma leaves it, `made` in it by role
  const effect = (id, name, settings, roles, parent, type = "GROUP") => {
    const group = file.holder(type, name, parent, { [id]: JSON.stringify(settings) });
    const layers = roles.map((role, i) => file.layer(`${role} ${i}`, group, { data: { "repeater-role": role } }));
    return { group, layers, source: layers.find((each) => each.data["repeater-role"] === "source") };
  };
  const names = (group) => group.children.map((each) => each.name.split(" ")[0]).join(" ");
  const settled = async () => {
    for (const type of ["pointerdown", "pointerup"]) dispatchEvent(new PointerEvent(type));
    await wait(1500);
  };

  await check("a layer held is the same one though a plugin runs, and says when it's gone", async () => {
    const [page, other] = file.pages;
    const [node, gone, far] = [file.layer("held", page), file.layer("gone", page), file.layer("far", other)];
    for (const menu of [false, true])
      await file.across(-1, async (plugin) => {
        const api = window.__ligmaFigma();
        const held = [node, gone, far].map(({ id }) => window.figma.getNodeById && api.getNodeById(id));
        const { children } = api.currentPage;
        plugin();
        is([held[0].name, held[0].removed, api.currentPage.children[0] === held[0], children[0] === held[0]], ["held", false, true, true], "what's held");
        held[0].name = "named";
        is([node.name, (await api.getNodeByIdAsync(node.id)) === held[0]], ["named", true], "what's changed");
        node.name = "held";
        // Nothing's taken as gone where that can't be told
        let told;
        try {
          told = held[2].removed;
        } catch {
          told = "can't be told";
        }
        is(told, menu ? "can't be told" : false, "one on another page");
        if (menu) return;
        gone.remove();
        plugin();
        is([held[1].removed, held[1].id], [true, gone.id], "one that's gone");
      }, { menu });
  });
  await check("of two development plugins started as a saved one closes, only the last runs", async () => {
    const { figma: was, __ligmaPluginHost: host } = window;
    const { warn } = console;
    let made = 0;
    const api = (saved) => ({ made: made++, editorType: "figma", currentPage: {}, notify() {}, off() {}, ui: { close() {}, get onmessage() { if (saved) throw new Error('Cannot use "onmessage" from the developer tools console'); } } });
    let closing = false;
    const begun = [];
    try {
      console.warn = () => {};
      window.figma = api(true);
      window.__ligmaPluginHost = {
        isConsole: () => false,
        // Its own API is there till it's closed, and it's only closed once
        close: async () => {
          if (closing) return;
          closing = true;
          await wait(100);
          window.figma = undefined;
        },
        reset: () => (window.figma = api()),
      };
      for (const name of ["first", "last"]) {
        const says = (0, eval)(window.__runner)({ name, storage: name, editorTypes: ["figma"] }, (figma) => begun.push([name, figma.made]));
        is(says, "ok", `what ${name} says`);
        await wait(20);
      }
      await wait(200);
      is([begun, made], [[["last", 1]], 2], "what ran, on which API, and how many there were");
      window.__ligmaClosePlugin();
    } finally {
      console.warn = warn;
      Object.assign(window, { figma: was, __ligmaPluginHost: host });
    }
  });
  await check("Figma's API of a plugin that's closed isn't held on to", async () => {
    for (const menu of [false, true]) {
      const node = file.layer("held");
      const closed = [];
      let held;
      await file.across(0, async (plugin) => {
        for (let i = 0; i < 3; i++) {
          const there = window.__ligmaFigma();
          if (i < 2) {
            there.viewport.zoom;
            (held ??= there.getNodeById(node.id)).name;
          }
          closed.push(new WeakRef(window.figma));
          plugin();
        }
        held = null;
        window.__ligmaFigma();
        for (let i = 0; i < 20 && closed.some((ref) => ref.deref()); i++) await wait(50), gc();
        is(closed.map((ref) => !!ref.deref()), [false, false, false], menu ? "held, one from Figma's menu" : "held");
      }, { menu });
    }
  });
  await check("an answer for an AI tool that Ligma's given up on is let go of", async () => {
    const { setTimeout } = window;
    const later = [];
    let ask;
    window.__asked = (message) => (ask = message);
    document.body.append(document.createElement("canvas"));
    try {
      (0, eval)(window.__mcpRunner);
      const mcp = window.__ligmaMcp;
      is([mcp.start({ id: "a", method: "read" }), mcp.start({ id: "b", method: "read" })], ["ok", "ok"], "started");
      is(ask?.id, "b", "asked");
      window.setTimeout = (run, ms) => (ms >= 10000 ? later.push(run) : setTimeout(run, ms));
      window.__answer("a", { big: 1 });
      window.__answer("b", { big: 2 });
      window.setTimeout = setTimeout;
      is(JSON.parse(mcp.take("a")).result, { big: 1 }, "taken in time");
      for (const run of later) run();
      is(mcp.take("b"), null, "after a while");
    } finally {
      Object.assign(window, { setTimeout });
      document.body.lastElementChild.remove();
      for (const name of ["__asked", "__answer", "__ligmaMcp"]) delete window[name];
    }
  });
  await check("what Figma never answers fails", async () => {
    const node = file.layer("held");
    node.exportAsync = () => new Promise(() => {});
    const { setInterval } = window;
    window.setInterval = (run) => setInterval(run, 1);
    try {
      const said = window.__ligmaFigma().getNodeById(node.id).exportAsync().catch(({ message }) => message);
      is(await Promise.race([said, wait(4000)]), "Figma never answered", "what it says");
    } finally {
      window.setInterval = setInterval;
    }
  });
  await check("an effect goes on though a plugin runs, and leaves no original hidden", async () => {
    const page = figma.currentPage;
    const tree = (node) => `${node.name.split(" ")[0]}${node.visible ? "" : " hidden"}${node.children ? `(${node.children.map(tree).join(", ")})` : ""}`;
    const started = async (name, at, run, more) => {
      const source = file.layer("source", page, { width: 60 });
      page.selection = [source];
      const asked = await file.across(at, async (plugin) => {
        await press("Add a Ligma effect");
        await say(name);
        await button((each) => each.textContent === "Cancel", `${name}, a plugin run at ${at}`);
        await run(plugin);
      }, more);
      const left = tree(page);
      page.selection = [];
      for (const each of [...page.children]) each.remove();
      return [asked, left];
    };
    const closed = () => until(() => !document.querySelector("[data-ligma-effects-ui]"), "it's still open");
    for (let at = 1, asked = at; asked >= at; at++) {
      let left;
      [asked, left] = await started("Bitcrush", at, async () => {
        await wait(400);
        await apply();
        await closed();
      }, { away: at % 2 && 100 });
      is(left, "PAGE(Bitcrush(source hidden, source))", `applied, a plugin run at ${at}`);
    }
    for (const name of ["Repeater", "Bitcrush", "Long Shadow"])
      for (const away of [0, 200]) {
        const [, left] = await started(name, -1, async (plugin) => {
          await wait(200);
          plugin();
          (await button((each) => each.textContent === "Cancel", "Cancel")).click();
          await closed();
        }, { away });
        is(left, "PAGE(source)", `${name} cancelled as one starts`);
      }
  });
  await check("a shadow following its original leaves what's put beside it, and only takes back what it made", async () => {
    const { group, source, layers } = effect("longShadow", "Shadow", { length: 40 }, ["made", "source"]);
    const other = file.layer("theirs", group);
    figma.currentPage.selection = [source];
    await settled();
    let undone = 0;
    const widen = (width) => {
      const before = source.width;
      source.width = width;
      file.steps.push(() => (undone++, (source.width = before)));
    };
    for (let i = 0; i < 9; i++) file.steps.push(() => undone++);
    widen(90);
    dispatchEvent(new Event("pointerdown"));
    await until(() => layers[0].removed, "it's not made again");
    is([other.removed, other.visible, group.children.length, undone], [false, true, 3, 0], "once it's made again");
    const [made] = group.children;
    // Another's layer beside it, the shadow taken out, then another's shadow
    // in its place, as their own Ligma follows it too
    file.layer("theirs", group);
    await settled();
    is(undone, 0, "steps undone for a layer put beside it");
    made.remove();
    await settled();
    is(undone, 0, "steps undone for the shadow taken out");
    file.layer("made", group, { data: { "repeater-role": "made" } });
    await settled();
    is(undone, 0, "steps undone for one another's made");
    // Undoing what's made takes back what it was made for too
    for (const each of group.children.filter((each) => each.data["repeater-role"] === "made")) each.remove();
    layers[0].removed = false;
    group.insertChild(0, layers[0]);
    await settled();
    is([undone, source.width], [1, 40], "steps undone once what's made is undone");
  });
  // Undo and redo as Figma's: each commit a step, with what's not committed
  // yet part of the next one
  const history = () => {
    const shot = () => new Map([...file.nodes.values()].map((node) => [node, { ...node, data: { ...node.data } }]));
    const look = (now) => JSON.stringify([...now].filter(([{ type }, was]) => type !== "PAGE" && !was.removed).map(([, was]) => [was.id, was.width, was.relativeTransform, was.parent?.id, was.children?.map(({ id }) => id)]));
    const put = (was) => {
      for (const node of file.nodes.values()) Object.assign(node, was.get(node) ?? { removed: true, parent: null });
      for (const page of file.pages) page.deselect(new Set(page.selection.filter((each) => each.removed)));
    };
    const all = [shot()];
    let at = 0;
    const commit = () => {
      const now = shot();
      if (look(now) === look(all[at])) return;
      all.length = ++at;
      all.push(now);
    };
    const go = (by) => {
      if (by < 0) commit();
      if (!all[at + by]) return;
      put(all[(at += by)]);
      for (const each of file.stepped) each(by < 0 ? "undo" : "redo");
    };
    figma.commitUndo = commit;
    figma.triggerUndo = () => go(-1);
    const key = (shiftKey) => dispatchEvent(new KeyboardEvent("keydown", { key: shiftKey ? "Z" : "z", code: "KeyZ", ctrlKey: true, shiftKey }));
    // From Figma's menu, a click, or by a shortcut of the user's own
    const menu = () => ["pointerdown", "pointerup"].forEach((type) => dispatchEvent(new PointerEvent(type)));
    return { commit, undo: () => (key(false), go(-1)), redo: () => (key(true), go(1)), menuUndo: () => (menu(), go(-1)), menuRedo: () => (menu(), go(1)) };
  };
  for (const how of ["undone", "done again"])
    await check(`what's done after a shadow's followed is ${how} by itself, and the rest stays to be`, async () => {
      const [page] = file.pages;
      const { commitUndo, triggerUndo } = figma;
      try {
        const { group, source, layers } = effect("longShadow", "Shadow", { length: 40 }, ["made", "source"]);
        const other = file.layer("other", page);
        const now = () => [source.width, group.children[0].id, other.x];
        const steps = history();
        page.selection = [source];
        await settled();
        const seen = [now()];
        for (const width of [90, 60]) {
          source.width = width;
          steps.commit();
          await settled();
          seen.push(now());
        }
        is(new Set(seen.map(([, made]) => made)).size, 3, "times it's made");
        other.relativeTransform = [[1, 0, 500], [0, 1, 0]];
        steps.commit();
        await settled();
        seen.push(now());
        for (const was of [...seen].reverse().slice(1)) {
          steps.undo();
          await settled();
          is(now(), was, "undone once more");
        }
        is(layers[0].removed, false, "the first shadow's gone");
        if (how === "undone") return;
        // A step for the change, and one for what was made for it
        for (let i = 0; i < 5; i++) {
          steps.redo();
          await wait(900);
        }
        is(now(), seen.at(-1), "all done again");
        // Undone and done again just once, it's made once something else is done
        for (let i = 0; i < 3; i++) (steps.undo(), await settled());
        steps.redo();
        await wait(900);
        is(now().slice(0, 2), [90, layers[0].id], "done again once");
        await settled();
        is([source.width, layers[0].removed], [90, true], "with something else done after");
      } finally {
        Object.assign(figma, { commitUndo, triggerUndo });
      }
    });
  for (const from of ["by keys", "from the menu"])
    await check(`what's undone ${from}, a step of several changes at a time, can all be done again`, async () => {
      const [page] = file.pages;
      const { commitUndo, triggerUndo } = figma;
      try {
        const { group, source, layers } = effect("longShadow", "Shadow", { length: 40 }, ["made", "source"]);
        const now = () => [source.width, group.children[0].id];
        const steps = history();
        const [undo, redo] = from === "by keys" ? [steps.undo, steps.redo] : [steps.menuUndo, steps.menuRedo];
        page.selection = [source];
        await settled();
        // Too soon after one another for the shadow to be made for each
        for (const width of [70, 80, 90]) {
          source.width = width;
          steps.commit();
          await wait(50);
        }
        await settled();
        const [, made] = now();
        is(made === layers[0].id, false, "the first shadow's still there");
        for (const width of [80, 70, 40]) {
          undo();
          await wait(1500);
          is(now(), [width, layers[0].id], "undone");
        }
        for (const width of [70, 80, 90]) {
          redo();
          await wait(1500);
          is(now(), [width, layers[0].id], "done again");
        }
        redo();
        await wait(1500);
        is(now(), [90, made], "all done again");
        // Left in between, it's made once something else is done
        undo();
        await wait(1500);
        await settled();
        is([source.width, now()[1] === layers[0].id, now()[1] === made], [80, false, false], "with something else done after");
        // Or once it's changed long after, with nothing done in the page
        steps.undo();
        await wait(5500);
        const [, last] = now();
        source.width = 75;
        await wait(5500);
        is(now()[1] === last, false, "with something else changing it, it's not made");
      } finally {
        Object.assign(figma, { commitUndo, triggerUndo });
      }
    });
  await check("a change under a shadow, undone, brings back the shadow that was there", async () => {
    const [page] = file.pages;
    const { commitUndo, triggerUndo } = figma;
    try {
      const { group, source, layers } = effect("longShadow", "Long Shadow", { length: 40 }, ["made", "source"], page, "FRAME");
      source.remove();
      const under = effect("repeater", "Repeater", { copies: 1 }, ["copy", "source"], group);
      under.group.data["repeater-role"] = "source";
      const steps = history();
      page.selection = [group];
      await settled();
      await press("Edit Repeater");
      await until(() => under.group.children.length > 2, "no preview");
      await apply();
      await until(() => layers[0].removed, "not made again");
      page.selection = [group];
      await settled();
      const now = () => group.children.map(({ id }) => id);
      const after = now();
      steps.undo();
      await settled();
      is(now(), [layers[0].id, under.group.id], "undone");
      steps.redo();
      await settled();
      is(now(), after, "done again");
    } finally {
      Object.assign(figma, { commitUndo, triggerUndo });
    }
  });
  await check("an effect undone while it's open is made all the same once it's applied", async () => {
    const [page] = file.pages;
    const { commitUndo, triggerUndo } = figma;
    try {
      for (const name of ["Repeater", "Long Shadow", "Scatter Brush", "Bitcrush", "Dither", "Disintegrate"]) {
        const source = file.layer("source", page, { width: 60 });
        const seed = file.layer("seed", page, { width: 4, height: 4 });
        const steps = history();
        page.selection = name === "Scatter Brush" ? [source, seed] : [source];
        await press("Add a Ligma effect");
        await say(name);
        await until(() => source.parent !== page && source.parent.children.length > 1, `${name}: no preview`);
        const made = source.parent.children.length;
        await wait(100);
        steps.undo();
        is(names(page), "source seed", `${name}, undone`);
        await apply();
        await until(() => !document.querySelector("[data-ligma-effects-ui]"), `${name}: still open`);
        is([source.parent.type, source.parent.children?.length], ["GROUP", made], name);
        is(Object.keys(localStorage).filter((key) => key.startsWith("ligma-unfinished:")), [], `${name}: kept to put back`);
        for (const node of [...page.children]) node.remove();
      }
    } finally {
      Object.assign(figma, { commitUndo, triggerUndo });
    }
  });
  await check("an effect's row and the section's +, clicked just as another page's shown, open what they can", async () => {
    const [page, other] = file.pages;
    const wrong = [];
    const hear = (event) => wrong.push(String(event.reason ?? event.message));
    for (const type of ["error", "unhandledrejection"]) addEventListener(type, hear);
    try {
      const { group } = effect("repeater", "Repeater", { copies: 1 }, ["copy", "source"]);
      for (const label of ["Edit Repeater", "Add a Ligma effect"]) {
        figma.currentPage = page;
        page.selection = [group];
        document.querySelector("[data-ligma-effects-section]")?.remove();
        const it = await button((each) => each.closest("[data-ligma-effects-section]") && each.getAttribute("aria-label") === label, label);
        figma.currentPage = other;
        it.click();
        await wait(100);
        is([label, wrong, !!document.querySelector('[data-ligma-effects-ui="menu"]'), other.selection.length], [label, [], label !== "Edit Repeater", 0], "once clicked");
      }
    } finally {
      for (const type of ["error", "unhandledrejection"]) removeEventListener(type, hear);
      document.body.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
      figma.currentPage = page;
    }
  });
  await check("undoing a shadow made for another's change leaves your own steps", async () => {
    const { random } = Math;
    Math.random = () => 0;
    try {
      const page = (figma.currentPage = file.pages[1]);
      const { group, source, layers } = effect("longShadow", "Shadow", { length: 40 }, ["made", "source"]);
      file.users = [7, 9];
      page.selection = [source];
      await settled();
      page.selection = [];
      await wait(2100);
      let undone = 0;
      for (let i = 0; i < 9; i++) file.steps.push(() => undone++);
      source.width = 90;
      await until(() => layers[0].removed, "it's not made again", 8000);
      group.children[0].remove();
      layers[0].removed = false;
      group.insertChild(0, layers[0]);
      page.selection = [source];
      await settled();
      await settled();
      is(undone, 0, "your steps undone");
    } finally {
      Math.random = random;
    }
  });
  await check("a shadow changed by a plugin waits for another's Ligma only with someone else there", async () => {
    const { random } = Math;
    Math.random = () => 0.99;
    try {
      const page = (figma.currentPage = file.pages[1]);
      const { group, source } = effect("longShadow", "Shadow", { length: 40 }, ["made", "source"]);
      const made = () => group.children[0].id;
      page.selection = [source];
      await settled();
      page.selection = [];
      await wait(2100);
      // As Figma's plugin API says, or its store, which has your own other tabs
      for (const [what, users, people, soon] of [["someone else", [7, 9], null, false], ["nobody else", [7], null, true], ["another tab", [7], [7, 8], false], ["nobody else, by the store alone,", null, [7], true], ["who knows", null, null, false]]) {
        Object.assign(file, { users, people });
        const was = made();
        source.width += 20;
        for (const end = performance.now() + 3500; performance.now() < end && made() === was; ) await wait(50);
        is(made() !== was, soon, `made again in 3 s with ${what} there`);
      }
    } finally {
      Math.random = random;
    }
  });
  await check("a shadow two people's Ligma follow is made again by one of them", async () => {
    const { random } = Math;
    Math.random = () => 0;
    try {
      const page = (figma.currentPage = file.pages[1]);
      const { group, source, layers } = effect("longShadow", "Shadow", { length: 40 }, ["made", "source"]);
      const made = () => group.children.filter((each) => each.data["repeater-role"] === "made");
      const theirs = (id) => file.layer("theirs", group, { id, data: { "repeater-role": "made" } });
      page.selection = [source];
      await settled();
      // Changed by someone whose Ligma makes it again, with this one's
      // selection elsewhere
      page.selection = [];
      await wait(2100);
      source.width = 90;
      layers[0].remove();
      const first = theirs("9:1");
      await wait(6000);
      is(made().map(({ id }) => id), [first.id], "what's made once they've made it again");
      // By someone without it
      source.width = 60;
      await until(() => first.removed, "it's not made again for someone without Ligma", 10000);
      // Both at once, each with it selected
      page.selection = [source];
      for (const [width, id, left] of [[70, "9:2", 2], [80, "3:1", 1]]) {
        const before = made();
        source.width = width;
        dispatchEvent(new Event("pointerdown"));
        await until(() => before.every((each) => each.removed), "it's not made again");
        const other = theirs(id);
        await settled();
        is([made().length, other.removed], [left, false], `made by both, theirs ${left === 2 ? "later" : "first"}`);
      }
    } finally {
      Math.random = random;
    }
  });
  for (const [id, name, settings, role] of [["repeater", "Repeater", { copies: 2 }, "copy"], ["longShadow", "Long Shadow", { length: 40 }, "made"]]) {
    await check(`changing ${name} leaves what's been put in its group`, async () => {
      for (const how of ["Update", "Cancel"]) {
        const { group, layers } = effect(id, name, settings, [role, "source"]);
        const theirs = [file.layer("theirs", group), file.layer("hidden", group, { visible: false })];
        figma.currentPage.selection = [group];
        await press(`Edit ${name}`);
        await until(() => group.children.length > 4, "no preview");
        is(theirs.map((each) => each.visible), [true, false], "shown while it's open");
        await (how === "Cancel" ? say(how) : apply());
        is([layers[0].removed, theirs.map((each) => [each.removed, each.parent === group, each.visible])], [how === "Update", [[false, true, true], [false, true, false]]], how);
      }
    });
  }
  await check("a layer put in a copy an effect made isn't gone with it", async () => {
    const [page] = file.pages;
    const card = () => {
      const card = file.holder("FRAME", "card");
      Object.assign(card, { width: 4, height: 4 });
      const inside = file.layer("in", file.holder("FRAME", "row", card), { width: 4, height: 4 });
      card.exportAsync = () => inside.exportAsync();
      return card;
    };
    const copiesIn = (group) => group.children.filter((each) => each.visible && ["copy", "fill-copy", "made"].includes(each.data["repeater-role"]));
    // Put in a frame in a copy, 3 right and 2 down of it
    const put = (copy) => file.layer("theirs", copy.children[0], { data: { "repeater-role": "copy" }, relativeTransform: [[1, 0, 3], [0, 1, 2]] });
    for (const name of ["Repeater", "Shape Fill", "Scatter Brush"])
      for (const how of ["changed", "cancelled", "taken out"]) {
        const source = name === "Repeater" ? card() : file.layer("source", page, { width: 60 });
        page.selection = name === "Repeater" ? [source] : [source, card()];
        await press("Add a Ligma effect");
        await say(name);
        await until(() => source.parent !== page, `${name}: no group`);
        await wait(300);
        let theirs, was;
        const putIn = (group) => {
          theirs = put(copiesIn(group).at(-1));
          was = theirs.absoluteTransform;
        };
        if (how === "cancelled") {
          if (name === "Shape Fill") await say("Cancel");
          else {
            putIn(source.parent);
            await say("Cancel");
          }
        } else {
          await apply();
          await until(() => !document.querySelector("[data-ligma-effects-ui]"), `${name}: not applied`);
          const group = source.parent;
          putIn(group);
          page.selection = [group];
          if (how === "taken out") await press(`Remove ${name}`);
          else {
            await press(`Edit ${name}`);
            await button((each) => each.textContent === "Cancel", "Cancel");
            await wait(300);
            await apply();
          }
          await until(() => !document.querySelector("[data-ligma-effects-ui]") && !theirs.parent?.parent?.data["repeater-role"], `${name} ${how}: it's still in the copy`);
          await wait(100);
        }
        if (theirs) is([theirs.removed, page.findAll(() => true).includes(theirs), theirs.absoluteTransform, theirs.data["repeater-role"]], [false, true, was, undefined], `${name} ${how}`);
        is(page.findAll((each) => each.name === "theirs").length, theirs ? 1 : 0, `${name} ${how}: how many`);
        for (const each of [...page.children]) if (!each.removed) each.remove();
      }
  });
  await check("cancelling an effect leaves what's been put in its group meanwhile", async () => {
    for (const name of ["Repeater", "Long Shadow", "Shape Fill", "Bitcrush", "Disintegrate", "Dither"]) {
      const page = figma.currentPage;
      const source = file.layer("source", page);
      const seed = name === "Shape Fill" && file.layer("seed", page, { width: 4, height: 4 });
      page.selection = seed ? [source, seed] : [source];
      await press("Add a Ligma effect");
      await say(name);
      await until(() => source.parent !== page, `${name}: no group`);
      const theirs = file.layer("theirs", source.parent);
      await say("Cancel");
      is([source, theirs].map((each) => [each.name, each.removed, each.visible, page.findAll(() => true).includes(each)]), [["source", false, true, true], ["theirs", false, true, true]], name);
      is(names(page).includes("source"), true, `${name}: back on the page`);
      for (const node of [...page.children]) if (!node.removed) node.remove();
    }
  });
  await check("hiding an effect leaves what's been put in its group", async () => {
    const { group, layers } = effect("longShadow", "Long Shadow", { length: 40 }, ["made", "source"]);
    const theirs = [file.layer("theirs", group), file.layer("hidden", group, { visible: false })];
    figma.currentPage.selection = [group];
    for (const on of [false, true]) {
      await press("Toggle visibility");
      is([layers[0].visible, theirs.map((each) => each.visible)], [on, [true, false]], on ? "shown again" : "hidden");
    }
  });
  await check("taking an effect out of others leaves what's been put in their groups", async () => {
    for (const type of ["GROUP", "FRAME"]) {
      const { group, layers, source } = effect("longShadow", "Long Shadow", { length: 40 }, ["made", "source"], undefined, type);
      source.remove();
      const under = effect("repeater", "Repeater", { copies: 1 }, ["copy", "source"], group);
      under.group.data["repeater-role"] = "source";
      const theirs = [file.layer("above", group), file.layer("under", under.group)];
      figma.currentPage.selection = [group];
      await press("Remove Repeater");
      await until(() => layers[0].removed, `${type}: not made again`);
      await wait(100);
      is(theirs.map((each) => [each.name, each.removed, figma.currentPage.findAll(() => true).includes(each)]), [["above", false, true], ["under", false, true]], type);
      for (const node of [...figma.currentPage.children]) if (!node.removed) node.remove();
    }
  });
  await check("effects made again keep what's been set on their groups", async () => {
    const top = effect("longShadow", "Long Shadow · source", { length: 40 }, ["made", "source"]);
    top.source.remove();
    const under = effect("longShadow", "Long Shadow · source", { length: 20 }, ["made", "source"], top.group);
    under.group.data["repeater-role"] = "source";
    Object.assign(top.group, { name: "Logo", opacity: 0.5, locked: true, blendMode: "MULTIPLY", effects: [{ type: "LAYER_BLUR", radius: 2 }] });
    const next = effect("repeater", "Repeater", { copies: 1 }, ["copy", "source"], under.group);
    next.group.data["repeater-role"] = "source";
    under.source.remove();
    figma.currentPage.selection = [top.group];
    await press("Remove Repeater");
    await until(() => top.group.removed, "not made again");
    await wait(100);
    const [now] = figma.currentPage.children;
    const inner = now.children.find((each) => each.data["repeater-role"] === "source");
    is([now, inner].map(({ name, opacity, locked, blendMode, effects }) => [name, opacity, !!locked, blendMode, effects?.length]), [["Logo", 0.5, true, "MULTIPLY", 1], ["Long Shadow · source 1", 1, false, undefined, undefined]], "their groups");
  });
  await check("an effect applied with another page shown still lands", async () => {
    for (const [id, name, settings, role] of [["repeater", "Repeater", { copies: 2 }, "copy"], ["longShadow", "Long Shadow", { length: 40 }, "made"]]) {
      const [page, other] = file.pages;
      const { group } = effect(id, name, settings, [role, "source"]);
      page.selection = [group];
      await press(`Edit ${name}`);
      await until(() => group.children.length > 2, "no preview");
      figma.currentPage = other;
      await apply();
      is([group.removed, group.children.filter((each) => each.visible && each.data["repeater-role"] === role).length > 0, other.selection.length], [false, true, 0], name);
      figma.currentPage = page;
      group.remove();
    }
  });
  await check("a layer replaced by its effect is never gone with nothing in its place", async () => {
    const [page, other] = file.pages;
    const own = async (text) => (await button((each) => each.textContent === "Cancel", text)).closest("[data-ligma-effects-ui]").querySelectorAll("label");
    const plain = async () => [...(await own("panel"))].find((each) => each.textContent.startsWith("Keep editable")).querySelector("input").click();
    // Another page shown while the picture's made
    for (const name of ["Bitcrush", "Disintegrate", "Dither"]) {
      figma.currentPage = page;
      const source = file.layer("source");
      page.selection = [source];
      await press("Add a Ligma effect");
      await say(name);
      await until(() => source.parent !== page && !source.visible, `${name}: no group`);
      await plain();
      await apply();
      figma.currentPage = other;
      await until(() => !document.querySelector("[data-ligma-effects-ui]"), `${name}: still open`);
      is([page.children.length, page.children[0]?.visible, source.removed], [1, true, true], name);
      page.children[0].remove();
    }
    figma.currentPage = page;
    // A path with nothing to follow
    const path = file.holder("GROUP", "source");
    file.layer("empty", path, { fills: [] });
    page.selection = [path, file.layer("seed", page, { width: 4, height: 4 })];
    await press("Add a Ligma effect");
    await say("Scatter Brush");
    await until(() => path.parent !== page, "Scatter Brush: no group");
    await plain();
    await apply();
    is([path.removed, path.visible, path.parent === page], [false, true, true], "Scatter Brush");
  });
  await check("Enter doesn't update an effect Update can't, as with the layers it's made of gone", async () => {
    for (const [id, name, role] of [["scatterBrush", "Scatter Brush", "made"], ["shapeFill", "Shape Fill", "fill-copy"]]) {
      const { group, layers } = effect(id, name, { seeds: id === "shapeFill" ? [{ id: "9:9", weight: 1 }] : ["9:9"] }, [role, "source"]);
      figma.currentPage.selection = [group];
      await press(`Edit ${name}`);
      const cancel = await button((each) => each.textContent === "Cancel", "Cancel");
      cancel.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
      await wait(100);
      is(layers[0].removed, false, name);
      cancel.click();
      is([layers[0].visible, group.children.length], [true, 2], `${name} cancelled`);
    }
  });
  await check("an effect copied to another file isn't made of what has its layers' IDs there", async () => {
    const page = figma.currentPage;
    const { href } = location;
    try {
      for (const [name, id, copies] of [["Shape Fill", "shapeFill", "fill-copy"], ["Scatter Brush", "scatterBrush", "made"]])
        for (const [where, there, changed] of [["its file", "test", "renamed"], ["a duplicate of it", "other", "seed"], ["another", "other", "someone else's"]]) {
          window.history.replaceState(null, "", "/design/test/x");
          const [source, seed] = [file.layer("source", page, { width: 60 }), file.layer("seed", page, { width: 4, height: 4 })];
          page.selection = [source, seed];
          await press("Add a Ligma effect");
          await say(name);
          await button((each) => each.textContent === "Cancel", "Cancel");
          await wait(300);
          await apply();
          await until(() => !document.querySelector("[data-ligma-effects-ui]"), "it's not applied");
          const group = page.children.find((each) => each.data[id]);
          window.history.replaceState(null, "", `/design/${there}/x`);
          seed.name = changed;
          page.selection = [group];
          await press(`Edit ${name}`);
          await button((each) => each.textContent === "Cancel", "Cancel");
          await wait(300);
          is(!!document.querySelector("[data-ligma-effects-ui] .button.primary:not(:disabled)"), changed !== "someone else's", `${name} in ${where}, whether it can be updated`);
          await say("Cancel");
          is(group.children.some((each) => each.visible && each.data["repeater-role"] === copies), true, `${name} in ${where}, cancelled`);
          for (const each of [...page.children]) each.remove();
        }
    } finally {
      window.history.replaceState(null, "", href);
    }
  });
  // The tab closed as the file is now, and the file opened again: what's
  // open is cancelled, or ended with `end`, and the file put back as it was
  // before that, with what Ligma kept as another page's that's gone. `since`
  // is what someone else does before it is
  const reopened = async (end = () => say("Cancel"), since = () => {}) => {
    const PREFIX = "ligma-unfinished:";
    const ours = () => Object.keys(localStorage).filter((key) => key.startsWith(PREFIX));
    const stored = ours().map((key) => localStorage.getItem(key));
    const nodes = [...file.nodes.values()].map((node) => [node, { ...node, data: { ...node.data } }]);
    await end();
    is(ours(), [], "kept once it's cancelled");
    for (const page of file.pages) page.selection = [];
    for (const [node, was] of nodes) Object.assign(node, was);
    since();
    stored.forEach((what, i) => localStorage.setItem(`${PREFIX}test:gone:${i}`, what));
    document.dispatchEvent(new Event("visibilitychange"));
    await until(() => !ours().length, "it's never put back");
    await wait(50);
  };
  const tree = (node) => `${node.name}${node.visible ? "" : " hidden"}${node.children ? `(${node.children.map(tree).join(", ")})` : ""}`;
  await check("a tab closed with an effect open has the file as it was once it's opened again", async () => {
    const [page] = file.pages;
    for (const name of ["Repeater", "Long Shadow", "Extrude", "Bitcrush", "Shape Fill"]) {
      for (const flow of [false, true]) {
        const parent = flow ? file.holder("FRAME", "frame") : page;
        if (flow) parent.layoutMode = "VERTICAL";
        const source = file.layer("source", parent, { width: 60 });
        const seed = file.layer("seed", parent, { width: 4, height: 4 });
        page.selection = name === "Shape Fill" ? [source, seed] : [source];
        await press("Add a Ligma effect");
        await say(name);
        await until(() => parent.findAll(() => true).length > 2 + !flow, `${name}: no preview`);
        if (name === "Bitcrush") await until(() => !source.visible, "Bitcrush: no picture");
        // Someone's put in the group meanwhile
        if (!flow) file.layer("theirs", source.parent);
        await reopened();
        is(tree(parent), flow ? "frame(source, seed)" : "0:1(source, theirs, seed)".replace("0:1", page.name), `${name}${flow ? " in auto layout" : ""}`);
        for (const node of [...page.children]) node.remove();
      }
    }
    // One changed, with what it had made
    for (const [id, name, settings, role] of [["repeater", "Repeater", { copies: 2 }, "copy"], ["longShadow", "Long Shadow", { length: 40 }, "made"]]) {
      const { group } = effect(id, name, settings, [role, "source"]);
      page.selection = [group];
      await press(`Edit ${name}`);
      await until(() => group.children.length > 2, "no preview");
      await reopened();
      is(tree(group), `${name}(${role} 0, source 1)`, `${name} changed`);
      group.remove();
    }
  });
  await check("a tab closed with an effect open takes back nothing someone's applied since", async () => {
    const [page] = file.pages;
    for (const [id, name, settings, role] of [["repeater", "Repeater", { copies: 2 }, "copy"], ["longShadow", "Long Shadow", { length: 40 }, "made"], ["bitcrush", "Bitcrush", {}, "result"]])
      for (const again of ["with other settings", "as it was"]) {
        // The picture's the same layer, so only what's saved tells
        if (id === "bitcrush" && again === "as it was") continue;
        const { group, source, layers } = effect(id, name, settings, [role, "source"]);
        page.selection = [group];
        await press(`Edit ${name}`);
        await button((each) => each.textContent === "Cancel", "Cancel");
        await wait(500);
        await reopened(undefined, () => {
          if (again !== "as it was") group.data[id] = JSON.stringify({ ...settings, changed: 1 });
          if (id === "bitcrush") layers[0].fills = [{ type: "IMAGE", imageHash: "new", visible: true }];
          else {
            for (const each of [...group.children]) if (each !== source) each.remove();
            for (const each of ["new", "newer"]) file.layer(each, group, { data: { "repeater-role": role } });
          }
          Object.assign(source, { visible: false });
        });
        is([tree(group), layers[0].fills[0].imageHash], id === "bitcrush" ? [`Bitcrush(result 0, source 1 hidden)`, "new"] : [`${name}(source 1 hidden, new, newer)`, undefined], `${name} ${again}`);
        group.remove();
      }
  });
  await check("a tab closed once an effect's been given another shape or path has both back where they were", async () => {
    const [page] = file.pages;
    for (const [id, name, role] of [["scatterBrush", "Scatter Brush", "made"], ["shapeFill", "Shape Fill", "fill-copy"]]) {
      for (const [edit, again] of [[true, false], [false, false], [true, true]]) {
        const seed = file.layer("seed", page, { width: 4, height: 4 });
        const source = edit ? effect(id, name, { seeds: id === "shapeFill" ? [{ id: seed.id, weight: 1 }] : [seed.id] }, [role, "source"]).source : file.layer("source", page, { width: 60 });
        if (edit) source.parent.name = `${name} · source 1`;
        const frame = file.holder("FRAME", "frame");
        frame.relativeTransform = [[1, 0, 300], [0, 1, 0]];
        const next = file.layer("next", frame, { width: 80, relativeTransform: [[1, 0, 20], [0, 1, 5]] });
        file.layer("last", frame);
        const before = tree(page);
        page.selection = edit ? [source.parent] : [source, seed];
        await press(edit ? `Edit ${name}` : "Add a Ligma effect");
        if (!edit) await say(name);
        await until(() => source.parent !== page && document.querySelector("[data-ligma-effects-ui]"), `${name}: not open`);
        const there = source.parent;
        page.selection = [next];
        await say("Use selected");
        await until(() => next.parent === there, `${name}: not used`);
        await wait(300);
        if (again) {
          page.selection = [source];
          await say("Use selected");
          await until(() => source.parent === there, `${name}: not used again`);
          await wait(300);
        }
        await reopened();
        is([tree(page), next.x, next.data["repeater-role"], source.data["repeater-role"]], [before, 20, undefined, edit ? "source" : undefined], `${name}${edit ? " changed" : ""}`);
        for (const node of [...page.children]) node.remove();
      }
    }
  });
  await check("a tab closed while effects are made again leaves them as they were, with nothing beside them", async () => {
    const [page] = file.pages;
    for (const type of ["GROUP", "FRAME"]) {
      const { group, source } = effect("bitcrush", "Bitcrush", {}, ["result", "source"], undefined, type);
      source.remove();
      const under = effect("repeater", "Repeater", { copies: 1 }, ["copy", "source"], group);
      under.group.data["repeater-role"] = "source";
      // What's made again waits for its original to be read
      const { exportAsync } = under.source;
      let read;
      const held = new Promise((resolve) => (read = resolve));
      under.source.exportAsync = async function (...args) { await held; return exportAsync.apply(this, args); };
      page.selection = [group];
      const before = tree(page);
      await press("Remove Repeater");
      await until(() => page.children.length > 1, `${type}: not made again`);
      await wait(100);
      const [said, { notify }] = [[], figma];
      figma.notify = (text) => said.push(text);
      await reopened(async () => {
        read();
        await until(() => under.group.removed, `${type}: never made again`);
        await wait(300);
      });
      figma.notify = notify;
      is([tree(page), said.length], [before, 1], type);
      for (const node of [...page.children]) node.remove();
    }
  });
  await check("effects made again with another page shown meanwhile are all made", async () => {
    const [page, other] = file.pages;
    const top = effect("disintegrate", "Disintegrate", {}, ["result", "source"]);
    top.source.remove();
    const mid = effect("bitcrush", "Bitcrush", {}, ["result", "source"], top.group);
    mid.source.remove();
    const under = effect("repeater", "Repeater", { copies: 1 }, ["copy", "source"], mid.group);
    for (const { group } of [mid, under]) group.data["repeater-role"] = "source";
    const { exportAsync } = under.source;
    under.source.exportAsync = async function (...args) { figma.currentPage = other; return exportAsync.apply(this, args); };
    page.selection = [top.group];
    const [said, { notify }] = [[], figma];
    figma.notify = (text) => said.push(text);
    await press("Remove Repeater");
    await until(() => under.group.removed || said.length, "never made again");
    await wait(300);
    figma.notify = notify;
    is([said, page.children.length, page.findAll(() => true).length, under.source.removed, other.children.length], [[], 1, 5, false, 0], "what's made");
  });
  await check("a picture effect opened with another page shown meanwhile stays open", async () => {
    const [page, other] = file.pages;
    for (const name of ["Bitcrush", "Disintegrate", "Dither"]) {
      figma.currentPage = page;
      const source = file.layer("source", page, { width: 60 });
      const { exportAsync } = source;
      source.exportAsync = async function (...args) { figma.currentPage = other; return exportAsync.apply(this, args); };
      page.selection = [source];
      await press("Add a Ligma effect");
      await say(name);
      await until(() => source.parent !== page && !source.visible, `${name}: not open`);
      await apply();
      await until(() => !document.querySelector("[data-ligma-effects-ui]"), `${name}: still open`);
      is([page.children.length, source.parent.data["repeater-role"], source.data["repeater-role"], other.children.length], [1, undefined, "source", 0], name);
      page.children[0].remove();
    }
  });
  for (const [what, told] of [["a layer in an instance", "Layers inside an instance can't take effects, select the instance itself"], ["a variant", "Variants can't take effects, select what's in one"]])
  await check(`${what} takes no effect, and nothing's left on the page`, async () => {
    const [page] = file.pages;
    const component = file.holder("COMPONENT", "component", what === "a variant" ? file.holder("COMPONENT_SET", "set") : page);
    const inside = file.layer("source", component, { width: 60 });
    component.exportAsync = () => inside.exportAsync();
    const picked = what === "a variant" ? component : component.createInstance().children[0];
    const seed = file.layer("seed", page, { width: 4, height: 4 });
    const before = tree(page);
    const [said, { notify }] = [[], figma];
    figma.notify = (text) => said.push(text);
    try {
      for (const name of ["Repeater", "Long Shadow", "Extrude", "Outline Stack", "Bitcrush", "Disintegrate", "Dither", "Shape Fill", "Scatter Brush"]) {
        page.selection = ["Shape Fill", "Scatter Brush"].includes(name) ? [picked, seed] : [picked];
        await press("Add a Ligma effect");
        await say(name);
        await until(() => said.length, `${name}: nothing said`);
        await wait(50);
        is([said.splice(0), !!document.querySelector("[data-ligma-effects-ui]"), tree(page)], [[told], false, before], name);
      }
      // Nor as the path of a brush, or the shape that's filled
      for (const name of ["Shape Fill", "Scatter Brush"]) {
        const source = file.layer("source", page, { width: 60 });
        page.selection = [source, seed];
        await press("Add a Ligma effect");
        await say(name);
        await until(() => source.parent !== page && document.querySelector("[data-ligma-effects-ui]"), `${name}: not open`);
        await wait(300);
        const open = tree(source.parent);
        page.selection = [picked];
        await say("Use selected");
        await wait(100);
        is([said.splice(0).length, tree(source.parent)], [1, open], `${name}, with one used`);
        await say("Cancel");
        source.remove();
        is(tree(page), before, `${name}, cancelled`);
      }
    } finally {
      figma.notify = notify;
    }
  });
  await check("a shape filled with a variant holds instances of it, not more components", async () => {
    const [page] = file.pages;
    const set = file.holder("COMPONENT_SET", "set");
    const seed = file.holder("COMPONENT", "seed", set);
    Object.assign(seed, { width: 4, height: 4 });
    const inside = file.layer("in", seed, { width: 4, height: 4 });
    seed.exportAsync = () => inside.exportAsync();
    for (const name of ["Shape Fill", "Scatter Brush"]) {
      const source = file.layer("source", page, { width: 60 });
      page.selection = [source, seed];
      await press("Add a Ligma effect");
      await say(name);
      await until(() => source.parent !== page && document.querySelector("[data-ligma-effects-ui]"), `${name}: not open`);
      await wait(300);
      await apply();
      await until(() => !document.querySelector("[data-ligma-effects-ui]"), `${name}: still open`);
      const { parent } = source;
      is([[...new Set(parent.children.filter((each) => each !== source).map((each) => `${each.type} of ${each.mainComponent?.name}`))], set.children.length], [["INSTANCE of seed"], 1], name);
      parent.remove();
    }
  });
  await check("an effect in a stack that's a variant is removed, and the variant stays in its set", async () => {
    const [page] = file.pages;
    const set = file.holder("COMPONENT_SET", "set");
    set.relativeTransform = [[1, 0, 500], [0, 1, 0]];
    file.holder("COMPONENT", "other", set);
    const over = effect("longShadow", "Long Shadow", { length: 40 }, ["made", "source"], set, "COMPONENT");
    over.source.remove();
    const under = effect("repeater", "Repeater", { copies: 1 }, ["copy", "source"], over.group);
    under.group.data["repeater-role"] = "source";
    const { source } = under;
    const [, , place] = source.absoluteTransform[0];
    page.selection = [over.group];
    await press("Remove Repeater");
    await until(() => under.group.removed, "it's still there");
    await wait(200);
    is([over.group.parent === set, set.children.length, source.parent === over.group, source.absoluteTransform[0][2], page.children.length], [true, 2, true, place, 1], "once it's removed");
  });
  await check("an effect whose layers are gone keeps its copies as one under it is taken out", async () => {
    const [page] = file.pages;
    const [said, { notify }] = [[], figma];
    figma.notify = (text) => said.push(text);
    try {
      for (const [id, name, role] of [["scatterBrush", "Scatter Brush", "made"], ["shapeFill", "Shape Fill", "fill-copy"]])
        for (const gone of ["all", "one", "none"]) {
          const seed = file.layer("seed", page, { width: 4, height: 4 });
          const ids = gone === "all" ? ["9:9"] : gone === "one" ? [seed.id, "9:9"] : [seed.id];
          const { group, layers, source } = effect(id, name, { seeds: id === "shapeFill" ? ids.map((id) => ({ id, weight: 1 })) : ids }, [role, "source"]);
          source.remove();
          const under = effect("repeater", "Repeater", { copies: 1 }, ["copy", "source"], group);
          under.group.data["repeater-role"] = "source";
          under.source.width = 60;
          page.selection = [group];
          await press("Remove Repeater");
          await until(() => said.length || group.removed, `${name}: nothing's done`);
          await wait(100);
          is([layers[0].removed, said.splice(0)], gone === "none" ? [true, []] : [false, [`Couldn't change the effects, layers ${name} is made of are gone`]], `${name}, ${gone} gone`);
          for (const each of [...page.children]) each.remove();
        }
    } finally {
      figma.notify = notify;
    }
  });
  await check("a shape in something hidden, as under another effect, is still filled", async () => {
    const [page] = file.pages;
    const copies = (group) => group.children.filter((each) => each.data["repeater-role"] === "fill-copy" && each.visible).length;
    for (const what of ["under another", "in a hidden frame"]) {
      const seed = file.layer("seed", page, { width: 4, height: 4 });
      const over = what === "under another" ? effect("bitcrush", "Bitcrush", {}, ["result", "source"]) : { group: file.holder("FRAME", "frame") };
      over.source?.remove();
      const { group, layers } = effect("shapeFill", "Shape Fill", { seeds: [{ id: seed.id, weight: 1 }] }, ["fill-copy", "source"], over.group);
      group.visible = layers[1].visible = false;
      if (over.source) group.data["repeater-role"] = "source";
      else Object.assign(group, { visible: true }), (over.group.visible = false);
      page.selection = [over.source ? over.group : group];
      await press("Edit Shape Fill");
      await until(() => document.querySelector("[data-ligma-effects-ui]"), `${what}: not open`);
      await wait(200);
      await apply();
      await until(() => layers[0].removed, `${what}: not filled`);
      await wait(500);
      const now = page.findAll((each) => each.data.shapeFill)[0];
      is([copies(now) > 0, page.children.filter((each) => each !== seed).length], [true, 1], what);
      for (const node of [...page.children]) node.remove();
    }
  });
  await check("a ring Figma can't cut leaves none of its parts", async () => {
    const [page] = file.pages;
    const source = file.layer("source", page, { width: 60 });
    const before = tree(page);
    page.selection = [source];
    await press("Add a Ligma effect");
    await say("Outline Stack");
    await until(() => source.parent !== page && document.querySelector("[data-ligma-effects-ui]"), "not open");
    await wait(200);
    await say("Cancel");
    is(tree(page), before, "cancelled");
  });
  await check("what another tab has open is left alone, and what one that's gone read from is taken out", async () => {
    const [page] = file.pages;
    const source = file.layer("source");
    page.selection = [source];
    await press("Add a Ligma effect");
    await say("Repeater");
    await until(() => source.parent !== page, "no group");
    const open = tree(page);
    // As a tab that's there has its own
    navigator.locks.request("ligma-unfinished:there", () => new Promise(() => {}));
    const [there, gone] = [file.layer("copy"), file.layer("copy")];
    localStorage.setItem("ligma-unfinished:test:there:0", JSON.stringify({ temp: [there.id] }));
    localStorage.setItem("ligma-unfinished:test:gone:0", JSON.stringify({ temp: [gone.id] }));
    localStorage.setItem("ligma-unfinished:other:gone:0", JSON.stringify({ temp: [there.id] }));
    document.dispatchEvent(new Event("visibilitychange"));
    await until(() => gone.removed, "it's not taken out");
    await wait(50);
    is([there.removed, tree(page)], [false, open.replace(/\)$/, ", copy)")], "the rest");
    for (const key of ["test:there", "other:gone"]) localStorage.removeItem(`ligma-unfinished:${key}:0`);
  });
  await check("a layer carried over a split and back is selected on its own page, with another shown", async () => {
    const [page, other] = file.pages;
    const node = file.layer("carried", page, { width: 400, height: 400, relativeTransform: [[1, 0, -200], [0, 1, -200]] });
    page.selection = [node];
    const field = document.body.appendChild(Object.assign(document.createElement("input"), { className: "focus-target" }));
    field.addEventListener("copy", (event) => (event.preventDefault(), event.clipboardData.setData("text/html", "<p>")));
    const box = [...document.querySelectorAll("canvas")].map((each) => each.getBoundingClientRect()).sort((a, b) => b.width * b.height - a.width * a.height)[0];
    const [x, y] = [box.left + box.width / 2, box.top + box.height / 2];
    window.__ligmaSplit(false, { mine: [0, -9999, x + 50, 9999], theirs: [x + 50, -9999, 9999, 9999] });
    try {
      for (const [type, to] of [["pointerdown", x], ["pointermove", x + 10], ["pointermove", x + 90]]) document.body.dispatchEvent(new PointerEvent(type, { bubbles: true, button: 0, buttons: 1, clientX: to, clientY: y }));
      is(window.__ligmaCarryOut()?.count, 1, "carried");
      page.selection = [];
      figma.currentPage = other;
      window.__ligmaCarryDone(false);
      is([page.selection.length, other.selection.length], [1, 0], "selected");
    } finally {
      window.__ligmaSplit(false);
      dispatchEvent(new PointerEvent("pointerup"));
      field.remove();
    }
  });
  // Figma's bar for an image, for Ligma's tools in it, and what Ligma sends
  // back for each image handed to it
  document.getElementById("spot").insertAdjacentHTML("beforeend", '<div data-secondary-toolbelt="true"><div><button><svg><path d="M0 0.5.5V15h6V9"/></svg><span>Crop</span></button></div></div>');
  window.INITIAL_OPTIONS = { editing_file: { key: "test" }, plan_tier: "starter" };
  let answer = () => {};
  addEventListener("click", (event) => {
    const [, kind, job] = /^ligma-(\w+)-(\d+)/.exec(event.target.download ?? "") ?? [];
    if (!kind) return;
    event.preventDefault();
    setTimeout(() => answer(kind, Number(job)));
  }, true);
  const tool = async (attribute) => {
    let found;
    await until(() => (found = document.querySelector(`[${attribute}]:not([disabled])`)), `no ${attribute}`);
    found.click();
  };
  const barButton = async (test, what) => {
    let found;
    await until(() => (found = [...document.querySelectorAll("[data-ligma-upscale] button, [data-ligma-recolor] button, [data-ligma-objects] button")].find((each) => !each.hidden && !each.disabled && test(each))), `no ${what}`);
    return found;
  };
  const own = (hash, more) => ({ type: "IMAGE", imageHash: hash, scaleMode: "FILL", ...more });
  const theirs = { type: "SOLID", color: { r: 0, g: 1, b: 0 }, opacity: 1 };
  await check("Ligma's tools finish though a plugin runs as they wait for anything of Figma's", async () => {
    const page = figma.currentPage;
    answer = (kind, job) => window.__ligmaJob.done(job, kind === "vectorize" ? JSON.stringify({ svg: '<svg width="1" height="1"></svg>', areas: {} }) : JSON.stringify({ png: btoa("png"), width: 80, height: 60 }));
    for (const upscales of [false, true]) {
      for (let at = 1, asked = at; asked >= at; at++) {
        const node = file.layer("photo", page, { fills: [own("before")] });
        page.selection = [node];
        asked = await file.across(at, async () => {
          await tool(upscales ? "data-ligma-upscale-image" : "data-ligma-vectorize");
          if (upscales) for (const text of ["Upscale", "Apply"]) (await barButton((each) => each.textContent === text, `${text}, a plugin run at ${at}`)).click();
          else await until(() => !node.visible, `it's not vectorized, a plugin run at ${at}`);
          await wait(100);
        }, { away: at % 2 && 100 });
        is([node.fills.length, page.children.filter(({ name }) => name.startsWith("photo")).length], upscales ? [2, 1] : [1, 2], `its fills and layers, a plugin run at ${at}`);
        page.selection = [];
        for (const each of [...page.children]) each.remove();
        await wait(100);
      }
    }
  });
  await check("an upscale not kept, or closed on, leaves what someone's done to the layer's fills meanwhile", async () => {
    const node = file.layer("photo", undefined, { fills: [own("before")] });
    figma.currentPage.selection = [node];
    answer = (kind, job) => window.__ligmaJob.done(job, JSON.stringify({ png: btoa("png"), width: 80, height: 60 }));
    await tool("data-ligma-upscale-image");
    const go = async (text) => {
      let found;
      await until(() => (found = [...document.querySelectorAll('[data-ligma-upscale=""] button')].find((each) => !each.hidden && !each.disabled && each.textContent === text)), `no ${text}`);
      found.click();
    };
    // Changed as the layer's read to compare with, and while it's compared
    const { exportAsync } = node;
    node.exportAsync = async () => (await wait(400), (node.fills = [...node.fills, theirs]), exportAsync.call(node));
    await go("Upscale");
    await until(() => document.querySelector('[data-ligma-upscale="compare"]'), "it's not upscaled");
    is(node.fills.map(({ type }) => type), ["IMAGE", "IMAGE", "SOLID"], "its fills while compared");
    node.fills = [...node.fills, theirs];
    // The tab closed on it leaves them as Cancel does
    await reopened(async () => {
      await go("Cancel");
      is(node.fills, [own("before", { visible: true }), theirs, theirs], "its fills");
    });
    is(node.fills, [own("before", { visible: true }), theirs, theirs], "its fills, closed on the comparison");
  });
  await check("an upscale undone while it's compared is there all the same once it's applied", async () => {
    const node = file.layer("photo", undefined, { fills: [own("before")] });
    figma.currentPage.selection = [node];
    answer = (kind, job) => window.__ligmaJob.done(job, JSON.stringify({ png: btoa("png"), width: 80, height: 60 }));
    const go = async (text) => (await barButton((each) => each.textContent === text, text)).click();
    for (const more of [[], [theirs]]) {
      await tool("data-ligma-upscale-image");
      await go("Upscale");
      await until(() => document.querySelector('[data-ligma-upscale="compare"]'), "it's not upscaled");
      const larger = node.fills.at(-1);
      node.fills = [own("before"), ...more];
      await go("Apply");
      is(node.fills, [own("before", { visible: false }), larger, ...more], "its fills");
      node.fills = [own("before")];
    }
  });
  await check("the effects aren't looked after with the tab hidden or the setting off, and are again after", async () => {
    const counts = window.__counts;
    // Beside the timer that has the button and section follow the panel
    const looks = async () => {
      await wait(500);
      Object.assign(counts, { on: true, by: {} });
      await wait(2000);
      counts.on = false;
      return counts.by.timers?.effects ?? 0;
    };
    const { on, rev } = JSON.parse(localStorage.getItem("ligma-effects")) ?? { on: true, rev: 1 };
    window.__hide(true);
    const hidden = await looks();
    window.__hide(false);
    const shown = await looks();
    window.__ligmaEffects({ on: false, rev: rev + 1 });
    const off = await looks();
    window.__ligmaEffects({ on, rev: rev + 2 });
    const again = await looks();
    is([hidden <= 5, off, ...[shown, again].map((timers) => timers > 6 && timers < 14)], [true, 0, true, true], `timers hidden, off, shown and on again: ${[hidden, off, shown, again]}`);
  });

  await check("what's been changed by hand on what an effect made is said before, or as, it's made again", async () => {
    const [page] = file.pages;
    const { notify } = figma;
    const said = [];
    const heard = () => said.splice(0).filter((text) => /by hand/.test(text));
    const before = "Updating makes this again, without what's been changed on it by hand";
    const after = (name) => `${name} was made again without what had been changed on it by hand, undo to get that back`;
    figma.notify = (text) => (said.push(text), { cancel() {} });
    const closed = () => until(() => !document.querySelector("[data-ligma-effects-ui]"), "it's still open");
    try {
      for (const [id, name] of [["repeater", "Repeater"], ["longShadow", "Long Shadow"], ["bitcrush", "Bitcrush"]]) {
        const source = file.layer("source", page, { width: 60 });
        page.selection = [source];
        await press("Add a Ligma effect");
        await say(name);
        await until(() => source.parent !== page, `${name}: not open`);
        await wait(300);
        await apply();
        await closed();
        const [group] = page.children;
        const open = async () => {
          page.selection = [group];
          await press(`Edit ${name}`);
          await button((each) => each.textContent === "Cancel", "Cancel");
          await wait(100);
          return heard();
        };
        // Moved, resized and hidden with the group is no change
        for (const each of group.children) Object.assign(each, { width: each.width * 2, relativeTransform: [[1, 0, 9], [0, 1, 9]] });
        const theirs = file.layer("theirs", group);
        is(await open(), [], `${name}, as it was`);
        await say("Cancel");
        const made = group.children.find((each) => each !== source && each !== theirs);
        const picture = id === "bitcrush";
        made.fills = picture ? [...made.fills, { type: "SOLID", color: { r: 0, g: 1, b: 0 } }] : [{ type: "SOLID", color: { r: 0, g: 1, b: 0 } }];
        // What's been done to a picture is kept as it's updated
        is(await open(), picture ? [] : [before], `${name}, colored`);
        await say("Cancel");
        is(await open(), [], `${name}, once told`);
        await apply();
        await closed();
        is(picture ? made.fills.length : made.removed, picture ? 2 : true, `${name}, updated`);
        is(await open(), [], `${name}, once updated`);
        await say("Cancel");
        // Under another that's taken out
        const again = group.children.find((each) => each !== source && each !== theirs);
        again.opacity = 0.2;
        source.remove();
        const [below, belowName] = id === "repeater" ? ["longShadow", "Long Shadow"] : ["repeater", "Repeater"];
        const under = effect(below, belowName, below === "repeater" ? { copies: 1 } : { length: 20 }, [below === "repeater" ? "copy" : "made", "source"], group);
        under.group.data["repeater-role"] = "source";
        page.selection = [group];
        await press(`Remove ${belowName}`);
        await until(() => group.removed, `${name}: not made again`);
        await wait(100);
        is(heard(), [after(name)], `${name}, made again`);
        if (id === "longShadow") {
          // By itself, as its original changes
          for (const [changed, told] of [[false, []], [true, [after(name)]], [false, []]]) {
            const [followed] = page.children;
            const original = followed.children.find((each) => each.data["repeater-role"] === "source");
            const shadow = followed.children.find((each) => each !== original && each.data["repeater-role"]);
            if (changed) shadow.fills = [{ type: "SOLID", color: { r: 0, g: 1, b: 0 } }];
            page.selection = [original];
            await settled();
            original.width += 20;
            dispatchEvent(new PointerEvent("pointerdown"));
            dispatchEvent(new PointerEvent("pointerup"));
            await until(() => shadow.removed, "it's not followed");
            await wait(50);
            is(heard(), told, `${name}, following, ${changed ? "changed" : "as it was"}`);
          }
        }
        for (const each of [...page.children]) each.remove();
      }
    } finally {
      figma.notify = notify;
    }
  });
  await check("cancelling an effect made as a picture leaves what someone's done to it meanwhile", async () => {
    const [page] = file.pages;
    const { createImage } = figma;
    try {
      let made = 0;
      figma.createImage = () => ({ hash: `ours ${made++}` });
      for (const [what, meanwhile, expected] of [
        ["as it was", () => {}, [own("before")]],
        ["with a fill on it", (node) => (node.fills = [...node.fills, theirs]), [own("before"), theirs]],
        ["with its image adjusted", (node) => (node.fills = [{ ...node.fills[0], filters: { contrast: 1 } }]), [own("before", { filters: { contrast: 1 } })]],
        ["with another's picture in it", (node) => (node.fills = [own("another's")]), [own("another's")]],
      ])
        for (const [id, name] of [["bitcrush", "Bitcrush"], ["disintegrate", "Disintegrate"], ["dither", "Dither"]])
          for (const again of [false, true]) {
            const { group, layers: [result] } = effect(id, name, {}, ["result", "source"]);
            Object.assign(result, { fills: [own("before")], width: 41 });
            page.selection = [group];
            await press(`Edit ${name}`);
            const change = async () => {
              const was = made;
              const [slider] = [...document.querySelectorAll('[data-ligma-effects-ui] input[type="range"]')];
              slider.value = slider.value === slider.max ? slider.min : slider.max;
              slider.dispatchEvent(new Event("input", { bubbles: true }));
              await until(() => made > was && result.fills.some(({ imageHash }) => imageHash === `ours ${made - 1}`), `${name} ${what}: no picture`);
              await wait(50);
            };
            await button((each) => each.textContent === "Cancel", "Cancel");
            await change();
            meanwhile(result);
            // Drawn again over what they did
            if (again) await change();
            await say("Cancel");
            is([result.fills, result.visible], [expected, true], `${name} ${what}${again ? ", drawn again" : ""}`);
            if (expected[0].imageHash === "before") is(result.width, 41, `${name} ${what}, its size`);
            group.remove();
          }
    } finally {
      figma.createImage = createImage;
    }
  });
  await check("cancelling Vectorize keeps what someone's changed of what it had made", async () => {
    const page = figma.currentPage;
    const { notify } = figma;
    for (const [what, meanwhile, stays] of [
      ["as it was", () => {}, false],
      ["colored", (frame) => (frame.children[0].fills = [theirs]), true],
      ["with a layer put in it", (frame) => file.layer("theirs", frame), true],
      ["moved", (frame) => (frame.relativeTransform = [[1, 0, 9], [0, 1, 9]]), true],
      ["renamed", (frame) => (frame.name = "new"), true],
    ]) {
      const both = ["one", "two"].map((name) => file.layer(name, page, { fills: [own(name)] }));
      page.selection = both;
      let dismiss;
      try {
        figma.notify = (text, { onDequeue } = {}) => (onDequeue && (dismiss = () => onDequeue("dismiss")), { cancel() {} });
        let asked = 0;
        answer = (kind, job) => asked++ || window.__ligmaJob.done(job, JSON.stringify({ svg: '<svg width="1" height="1"></svg>', areas: {} }));
        await tool("data-ligma-vectorize");
        await until(() => asked === 2, "the next isn't traced");
        const [frame] = page.children.filter((each) => each.name.startsWith("one") && each !== both[0]);
        meanwhile(frame);
        dismiss();
        await wait(50);
        is([frame.removed, both.map(({ visible }) => visible)], [!stays, [!stays, true]], what);
        if (stays) is([!!document.querySelector("[data-ligma-recolor]"), page.selection[0] === frame], [false, true], `${what}: no bar, and what's selected`);
      } finally {
        figma.notify = notify;
      }
      page.selection = [];
      for (const each of [...page.children]) each.remove();
    }
  });
  await check("a layer vectorized and undone while the next is, leaves the bar for the rest", async () => {
    const page = figma.currentPage;
    const both = ["one", "two"].map((name) => file.layer(name, page, { fills: [own(name)] }));
    page.selection = both;
    let count = 0;
    answer = (kind, job) => {
      if (count++) [page.children.find(({ name }) => name.startsWith("one [")).remove(), (both[0].visible = true)];
      window.__ligmaJob.done(job, JSON.stringify({ svg: '<svg width="1" height="1"></svg>', areas: {} }));
    };
    await tool("data-ligma-vectorize");
    await until(() => !both[1].visible, "it's not vectorized");
    await wait(100);
    is([page.selection.map(({ name }) => name), !!document.querySelector("[data-ligma-recolor]")], [["two [Vectorized]"], true], "what's selected, and its bar");
  });
  await check("Vectorize's colors, undone, can be picked again", async () => {
    const node = file.layer("photo", undefined, { fills: [own("photo")] });
    figma.currentPage.selection = [node];
    answer = (kind, job) => window.__ligmaJob.done(job, JSON.stringify({ svg: '<svg width="1" height="1"></svg>', areas: {} }));
    await tool("data-ligma-vectorize");
    const gray = await barButton((each) => each.dataset.mode === "GRAYSCALE", "grays");
    const vector = figma.currentPage.children.find((each) => each !== node).findAll((each) => each.type === "VECTOR")[0];
    const was = vector.fills;
    gray.click();
    const now = vector.fills[0].color;
    vector.fills = was;
    gray.click();
    is(vector.fills[0].color, now, "in grays again");
  });
  await check("an object erased leaves a layer whose fills change meanwhile as it is", async () => {
    const node = file.layer("photo", undefined, { fills: [own("photo")] });
    figma.currentPage.selection = [node];
    const { notify } = figma;
    const said = [];
    figma.notify = (text) => said.push(text);
    try {
      answer = (kind, job) => window.__ligmaJob.done(job, JSON.stringify({ session: 1, width: 40, height: 30, d: "M0 0L9 9" }));
      await tool("data-ligma-select-object");
      await until(() => document.querySelector('[data-ligma-objects="overlay"] svg[viewBox]'), "it's not read");
      const canvas = document.querySelector("canvas");
      const box = canvas.getBoundingClientRect();
      for (const type of ["pointerdown", "pointerup"]) canvas.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerId: 1, clientX: box.left + 20, clientY: box.top + 15 }));
      const erase = await barButton((each) => each.textContent === "Erase", "Erase");
      // Once what's picked is outlined
      await wait(100);
      answer = (kind, job) => {
        answer = () => {};
        node.fills = [own("photo"), theirs];
        window.__ligmaJob.done(job, JSON.stringify({ png: btoa("png") }));
      };
      erase.click();
      await until(() => node.fills.length > 1, "it's not erased");
      await wait(200);
      is([node.fills, said.filter((text) => /eras/.test(text))], [[own("photo"), theirs], ["The image changed while erasing, erase it again"]], "its fills, and what's said");
    } finally {
      figma.notify = notify;
      figma.currentPage.selection = [];
    }
  });
  await check("vectorizing with another page shown leaves Ligma's tools working", async () => {
    const [page, other] = file.pages;
    const node = file.layer("photo", page, { fills: [own("photo")] });
    page.selection = [node];
    answer = (kind, job) => {
      figma.currentPage = other;
      window.__ligmaJob.done(job, JSON.stringify({ svg: '<svg width="1" height="1"></svg>', areas: {} }));
    };
    await tool("data-ligma-vectorize");
    await until(() => !node.visible, "it's not vectorized");
    is(page.children.length, 2, "its layers");
    await until(() => document.querySelector("[data-ligma-vectorize]:not([disabled])"), "Vectorize stays off");
  });
  await check("the lasso fills on the page it was drawn on", async () => {
    const [page, other] = file.pages;
    const spot = document.getElementById("spot").appendChild(document.createElement("div"));
    const item = (name) => `<div role="menuitemradio" tabindex="0"><span><svg data-fpl-icon-size="24"></svg></span><div>${name}</div></div>`;
    spot.innerHTML = `<div role="group"><button data-testid="Pencil-tool" aria-pressed="true"><svg></svg></button><button data-testid="PenTools-chevron" id="creation"></button></div><div role="menu" aria-labelledby="creation">${item("Pen")}${item("Pencil")}</div>`;
    document.getElementById("creation").dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    await until(() => spot.querySelector("[role=menu] [data-ligma-lasso]"), "it isn't in the menu");
    spot.querySelector("[role=menu] [data-ligma-lasso]").click();
    await until(() => document.documentElement.getAttribute("data-ligma-lasso") === "active", "it isn't on");
    const canvas = document.querySelector("canvas");
    const send = (type, clientX, clientY) => canvas.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerId: 1, clientX, clientY }));
    localStorage.setItem("ligma-lasso-last", JSON.stringify({ fills: [{ color: { r: 0, g: 0, b: 0 }, opacity: 1, style: "Ink" }], strokes: [], weight: 1 }));
    // Another page shown while it's drawn, or as its style's looked up
    for (const during of [true, false]) {
      figma.currentPage = page;
      figma.getLocalPaintStylesAsync = async () => ((figma.currentPage = other), []);
      send("pointerdown", 400, 200);
      for (const [x, y] of [[500, 200], [500, 300], [400, 300]]) send("pointermove", x, y);
      if (during) figma.currentPage = other;
      send("pointerup", 400, 210);
      await until(() => page.children.length + other.children.length === (during ? 1 : 2), "nothing's filled");
    }
    localStorage.removeItem("ligma-lasso-last");
    [...spot.querySelectorAll("[role=menuitemradio]")].find((each) => each.textContent === "Pen").click();
    spot.remove();
    is([page.children.length, other.children.length], [2, 0], "fills on its page, and the other");
  });
  await check("Vectorize's colors leave a layer colored by hand since as it is", async () => {
    const node = file.layer("photo", undefined, { fills: [own("photo")] });
    figma.currentPage.selection = [node];
    answer = (kind, job) => window.__ligmaJob.done(job, JSON.stringify({ svg: '<svg width="1" height="1"></svg>', areas: {} }));
    await tool("data-ligma-vectorize");
    await until(() => document.querySelector("[data-ligma-recolor] [data-mode]"), "no colors to pick from");
    const vector = figma.currentPage.children.find((each) => each !== node).findAll((each) => each.type === "VECTOR")[0];
    const mode = (name) => document.querySelector(`[data-ligma-recolor] [data-mode="${name}"]`).click();
    const [red] = vector.fills;
    mode("GRAYSCALE");
    is(vector.fills[0].color, { r: 0.299, g: 0.299, b: 0.299 }, "in grays");
    vector.fills = [theirs];
    mode("BLACK_AND_WHITE");
    mode("COLOR");
    is(vector.fills, [theirs], "colored by hand");
    // As undoing it leaves it, with an opacity of its own
    vector.fills = [{ ...red, opacity: 0.5 }];
    mode("BLACK_AND_WHITE");
    is(vector.fills, [{ ...red, opacity: 0.5, color: { r: 0, g: 0, b: 0 } }], "in black and white once that's undone");
  });
  await check("a 3D layer's image leaves one put there by hand alone, and is never left hidden", async () => {
    const bytes = new TextEncoder().encode("v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n");
    const header = new TextEncoder().encode(JSON.stringify({ main: "a.obj", files: [["a.obj", bytes.length]] }));
    const size = new Uint8Array(4);
    new DataView(size.buffer).setUint32(0, header.length, true);
    const packed = new Uint8Array(await new Response(new Blob([size, header, bytes]).stream().pipeThrough(new CompressionStream("gzip"))).arrayBuffer());
    window.__modelImage = new Uint8Array(4);
    // Its shaders hold a browser without a GPU up for many seconds
    for (const { prototype } of [HTMLCanvasElement, OffscreenCanvas]) {
      const { getContext } = prototype;
      prototype.getContext = function (kind, ...rest) { return kind === "webgl2" ? null : getContext.call(this, kind, ...rest); };
    }
    const model = (fills, more) => {
      const node = file.layer("model", undefined, { fills, width: 100, height: 100, data: { "3d": JSON.stringify({ model: "m", file: "a.obj", rx: 12, hash: "a", size: [100, 100] }), "3d-model": "1", "3d-model-0": btoa(String.fromCharCode(...packed)), ...more } });
      figma.currentPage.selection = [node];
      // The bar drawn for it
      document.getElementById("spot").append(document.querySelector("[data-secondary-toolbelt]"));
      return node;
    };
    const hashes = (node) => node.fills.map(({ imageHash, visible = true }) => [imageHash.split(" ")[0], visible]);
    const turn = async (node) => {
      await until(() => document.querySelector("[data-ligma-3d-bar]"), "no Edit 3D");
      document.querySelector("[data-ligma-3d-bar]").click();
      await until(() => document.querySelector('[data-ligma-3d="panel"]'), "its editor isn't open");
      const was = node.data["3d"];
      document.querySelector('[data-ligma-3d="panel"] [aria-label="X Rotation (°)"]').dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true, cancelable: true }));
      await until(() => node.data["3d"] !== was, "its image isn't made again");
      figma.currentPage.selection = [];
      await until(() => !document.querySelector('[data-ligma-3d="panel"]'), "its editor's still open");
      await wait(100);
    };
    for (const [what, fills, more, expected] of [
      ["with its own", [own("a"), own("photo")], {}, [["image", true], ["photo", true]]],
      ["with its own taken out for a photo", [own("photo")], {}, [["photo", true], ["image", true]]],
      ["with one its editor left hidden", [own("photo"), own("older", { visible: false })], { "3d-hidden": "older" }, [["photo", true], ["image", true]]],
    ]) {
      const node = model(fills, more);
      await turn(node);
      is(hashes(node), expected, what);
    }
    // Resized without its editor open
    for (const [what, fills, expected] of [["resized", [own("a")], "image"], ["resized with a photo in its place", [own("photo")], "photo"]]) {
      const node = model(fills);
      node.resize(120, 90);
      dispatchEvent(new PointerEvent("pointerup"));
      if (expected === "image") await until(() => node.fills[0].imageHash !== "a", "its image isn't made again");
      else await wait(1500);
      is(hashes(node), [[expected, true]], what);
    }
    // Hidden while the model's drawn over it, as it's turned, and shown again
    // if the tab's closed then
    const kept = () => Object.keys(localStorage).filter((key) => key.startsWith("ligma-unfinished:"));
    const node = model([own("a")]);
    const turned = turn(node);
    await until(() => node.fills[0].visible === false, "its image shows through");
    const [during, was] = [kept().map((key) => localStorage.getItem(key)), node.fills];
    await turned;
    is([during, kept(), hashes(node)], [[JSON.stringify({ model: node.id })], [], [["image", true]]], "kept while it's hidden, and after");
    Object.assign(node, { fills: was, data: { ...node.data, "3d-hidden": "a" } });
    localStorage.setItem("ligma-unfinished:test:gone:0", during[0]);
    document.dispatchEvent(new Event("visibilitychange"));
    await until(() => !kept().length, "it's never put back");
    is([hashes(node), node.data["3d-hidden"]], [[["a", true]], undefined], "once the file's opened again");
    // As a copy pasted while its original's was, in another file or half
    const copy = model([own("a", { visible: false })], { "3d-hidden": "a" });
    dispatchEvent(new PointerEvent("pointerup"));
    await until(() => copy.fills[0].visible, "a copy's image stays hidden");
    is(copy.data["3d-hidden"], undefined, "a copy's mark");
    // Opened again once what was read is let go of
    await turn(model([own("a")]));
    if (!window.__scenes.size) throw new Error("no model's kept for the next time");
    const read = [...window.__scenes.values()].map((scene) => new WeakRef(scene));
    await until(() => !window.__scenes.size, "models are kept with nothing open");
    for (let i = 0; i < 20 && read.some((ref) => ref.deref()); i++) await wait(50), gc();
    is(read.filter((ref) => ref.deref()).length, 0, "models something else holds");
    const again = model([own("a")]);
    await turn(again);
    is(hashes(again), [["image", true]], "turned after");
    delete window.__modelImage;
  });
  await check("a copy a turned layer's read from is taken out if the tab's closed meanwhile", async () => {
    const [page] = file.pages;
    const node = file.layer("photo", page, { fills: [own("photo")], relativeTransform: [[0, -1, 0], [1, 0, 0]] });
    let stop;
    node.exportAsync = () => new Promise((_, reject) => (stop = reject));
    page.selection = [node];
    await tool("data-ligma-vectorize");
    await until(() => stop, "it's not read");
    const kept = () => Object.entries(localStorage).filter(([key]) => key.startsWith("ligma-unfinished:")).map(([, what]) => JSON.parse(what));
    const during = kept();
    const [copy] = page.children.filter((each) => each !== node);
    stop("failed");
    await until(() => copy.removed, "it's still there");
    await wait(50);
    is([during, kept()], [[{ temp: [copy.id] }], []], "kept to take out while it's read, and after");
  });
  return checks;
};
const FILE_PAGES = 4;
// What runs a development plugin
const MCP_RUNNER = read("src-tauri/src/mcp_bridge.rs").replace(/\r\n/g, "\n").match(/const RUNNER_JS: &str = r#"([^]*?)"#;/)[1].replace("__FIND_HOST__", "() => null").replace("__PLUGIN_JS__", "figma.ui.onmessage = window.__asked; window.__answer = (id, result) => figma.ui.postMessage({ tag: \"@figwright/bridge\", id, result });");
const RUNNER = read("src-tauri/src/plugins.rs").replace(/\r\n/g, "\n").match(/const RUNNER_JS: &str = r#"([^]*?)"#;/)[1].replace("__FIND_HOST__", "() => null");
const fileChecks = async (part) => {
  const { evaluate, errors } = await launch(PAGE, [`(${BEFORE})()`, `(${FILE})()`, `Object.assign(window, { __runner: ${JSON.stringify(RUNNER)}, __mcpRunner: ${JSON.stringify(MCP_RUNNER)} })`, ...scriptsOf(true)]);
  const checks = await evaluate(`(${FILE_CHECKS})(${part}, ${FILE_PAGES})`);
  return [...checks, ["no script failed while the file's edited", errors.size ? [...errors].join("\n        ") : null]];
};

// What each action costs the page with `sources` in it: what's counted by
// script, how many elements are styled again, and the time the page's main
// thread is busy, by script too. And its memory, once opened, after switching
// page and after them all. `[hook, page]` are the renderer's, if it's on
const acted = async (sources, [hook, page] = []) => {
  const { send, evaluate, timed, traced, errors } = await launch(PAGE, [`(${BEFORE})()`, ...sources, ...(hook ? ["(window.chrome ??= {}).webview = new EventTarget()", hook] : [])]);
  const metrics = async () => Object.fromEntries((await send("Performance.getMetrics")).metrics.map(({ name, value }) => [name, value]));
  const held = async () => {
    for (let i = 0; i < 3; i++) await send("HeapProfiler.collectGarbage");
    const { JSHeapUsedSize, Nodes, JSEventListeners } = await metrics();
    const { backingStorageSize = 0 } = await send("Runtime.getHeapUsage");
    return { kb: JSHeapUsedSize / 1024, buffers: backingStorageSize / 1024, nodes: Nodes, listeners: JSEventListeners };
  };
  await send("Performance.enable");
  const names = await evaluate(`(${ACTIONS})()`);
  if (hook) await evaluate(`(${CANVAS})(${JSON.stringify(page)})`);
  await wait(3500);
  const memory = [await held()];
  const actions = {};
  for (const name of names) {
    const act = (counted) => evaluate(`window.__act(${JSON.stringify(name)}, ${counted})`);
    let by;
    const events = await traced(async () => (by = await act(true)));
    const styled = events.filter((event) => event.name === "UpdateLayoutTree").reduce((sum, { args }) => sum + (args.elementCount ?? 0), 0);
    const before = await metrics();
    const ms = await timed(() => act(false));
    actions[name] = { by, styled, ms, busy: ((await metrics()).TaskDuration - before.TaskDuration) * 1000 };
    if (!/switching|editing/.test(name)) continue;
    if (hook) await evaluate("window.__read()");
    await wait(1500);
    memory.push(await held());
  }
  const colors = sources.length ? await evaluate("window.__colors()") : [];
  const drawn = hook ? await evaluate("window.__drawn()") : [];
  return { actions, memory, errors, colors, drawn };
};

let failed = 0;
try {
  const costs = Promise.all([acted([]), acted(scriptsOf(true)), acted(scriptsOf(true), rendererOf())]);
  const written = Promise.all(Array.from({ length: FILE_PAGES }, (_, part) => fileChecks(part)));
  costs.catch(() => {});
  written.catch(() => {});
  const { send, evaluate, errors, timed } = await launch(PAGE, [`(${BEFORE})()`, `window.__row = ${JSON.stringify(row(0))}`, ...scriptsOf(!!process.env.ALL)]);
  const { checks, did } = await evaluate(`(${CHECKS})()`);
  checks.push(...(await written).flat());
  checks.push(["no script failed", errors.size ? [...errors].join("\n        ") : null]);

  const times = {};
  for (const [name, run] of [["editing", "window.__edit(240)"], ["still", "new Promise((r) => setTimeout(r, 4000))"], ["panning", "window.__pan(4000)"]]) {
    await wait(name === "still" ? 2500 : 0);
    times[name] = await timed(() => evaluate(run));
  }

  const [alone, ours, drawing] = await costs;
  const total = (counts = {}) => Object.values(counts).reduce((sum, n) => sum + n, 0);
  const rows = Object.entries(ours.actions).map(([name, { by, styled, ms, busy }]) => {
    const page = alone.actions[name];
    const longest = Object.entries(by.longest ?? {}).sort((a, b) => b[1] - a[1])[0] ?? ["", 0];
    return { name, by, ms, styled, more: styled - page.styled, counts: ["events", "observers", "layouts", "lookups", "reads"].map((what) => total(by[what])), busy: [page.busy, busy], longest };
  });

  const check = (name, wrong) => checks.push([name, wrong.length ? wrong.join("\n        ") : null]);
  // Frame colors style the rows that come into view, the rest nothing
  const few = rows.filter(({ name }) => !/scrolling|undoing|switching/.test(name));
  check("typing, dragging, pointing at layers and menus have no more of the page styled again than without Ligma", few.filter(({ more }) => more > 10).map(({ name, more }) => `${name}: ${more} more elements`));
  check("only layers whose rows change are measured and looked up", rows.filter(({ name, counts: [, , layouts, lookups] }) => /typing|pointing|scrolling|undoing/.test(name) && (layouts > 1000 || lookups > 1000)).map(({ name, counts }) => `${name}: ${counts[2]} measured, ${counts[3]} looked up`));
  check("frame colors look as they would with every row done over", ours.colors);
  // Over a page with less of Ligma's in it, once opened, after switching page
  // and after editing
  const heldOver = (more, less) => more.memory.map((memory, i) => Object.fromEntries(Object.entries(memory).map(([what, held]) => [what, held - less.memory[i][what]])));
  const grown = ([opened, switched, edited], most, more) => [
    ...(opened.kb > most ? [`${opened.kb.toFixed(0)} KB once opened`] : []),
    ...(switched.kb > opened.kb + more ? [`${(switched.kb - opened.kb).toFixed(0)} KB more after switching page`] : []),
    ...(edited.kb > switched.kb + 100 ? [`${(edited.kb - switched.kb).toFixed(0)} KB more after editing`] : []),
    ...[switched, edited].filter(({ nodes, listeners, buffers }) => nodes > opened.nodes + 5 || listeners > opened.listeners || buffers > opened.buffers + 100).map((held) => `then ${JSON.stringify(held)} after ${JSON.stringify(opened)}`),
  ];
  const held = { "Ligma's scripts": heldOver(ours, alone), "Its renderer's": heldOver(drawing, ours) };
  check("Ligma's scripts hold little in a big file, and no more after 20 page switches and 200 edits", grown(held["Ligma's scripts"], 3200, 800));
  // The memory frames are shared through is 8 MB of it
  check("nor do its renderer's, with a frame for each and images read", [...grown(held["Its renderer's"], 1000, 500), ...(held["Its renderer's"][0].buffers > 8.5 * 1024 ? [`${held["Its renderer's"][0].buffers.toFixed(0)} KB of buffers`] : [])]);
  check("each frame reaches Ligma, none Figma's worker, and the images asked for are read", drawing.drawn);
  check("Ligma drawing the canvas has no more of the page styled again", few.filter(({ name, styled }) => drawing.actions[name].styled > styled + 10).map(({ name, styled }) => `${name}: ${drawing.actions[name].styled - styled} more elements`));
  check("no script failed there either", [...ours.errors, ...drawing.errors]);
  if (!ref) {
    const { wrong, count } = changed(root, read);
    check(`each of the ${count} scripts means the same without its comments and in ASCII`, wrong);
  }

  for (const [name, error, said] of checks) {
    if (error) failed++;
    console.log(`${error ? "FAILED" : "passed"}  ${name}${error ? `\n        ${error}` : said ? ` (${said})` : ""}`);
  }
  const wide = (value, width = 10) => String(value).padStart(width);
  console.log(`\n${"".padEnd(28)}${["searches", "smaller", "layouts", "lookups", "writes", "timers", "ms"].map((name) => wide(name)).join("")}`);
  for (const [name, title] of [["editing", "240 frames of an edit"], ["still", "4 s left alone"], ["panning", "4 s of panning"]]) {
    const counts = did[name] ?? {};
    const ms = Object.values(times[name]).reduce((sum, value) => sum + value, 0);
    console.log(title.padEnd(28) + ["searches", "smaller", "layouts", "lookups", "writes", "timers"].map((what) => wide(counts[what] ?? "-")).join("") + wide(ms.toFixed(1)));
    const most = Object.entries(times[name]).sort((a, b) => b[1] - a[1]).slice(0, 6);
    console.log(`  ${most.map(([script, value]) => `${script} ${value.toFixed(1)}`).join(", ")}`);
  }
  console.log(`\nWith all settings on, over a page without Ligma\n${"".padEnd(28)}${["events", "observers", "layouts", "lookups", "reads", "restyled", "alone", "page ms", "alone", "longest", "drawing"].map((name) => wide(name)).join("")}`);
  for (const { name, ms, styled, more, counts, busy, longest } of rows) {
    console.log(name.padEnd(28) + [...counts, styled, styled - more, ...[busy[1], busy[0], longest[1], ["page_hook", "page"].reduce((sum, script) => sum + (drawing.actions[name].ms[script] ?? 0), 0)].map((value) => value.toFixed(1))].map((value) => wide(value)).join(""));
    const most = Object.entries(ms).sort((a, b) => b[1] - a[1]).slice(0, 6);
    console.log(`  ${most.map(([script, value]) => `${script} ${value.toFixed(1)}`).join(", ")}`);
  }
  console.log(`\n${"Held, KB".padEnd(28)}${["opened", "switched", "edited", "buffers", "nodes", "listeners"].map((name) => wide(name)).join("")}`);
  for (const [name, all] of Object.entries(held)) console.log(name.padEnd(28) + [...all.map(({ kb }) => kb.toFixed(0)), all[2].buffers.toFixed(0), all[2].nodes, all[2].listeners].map((value) => wide(value)).join(""));
  console.log(`\n${failed ? `${failed} of ${checks.length} failed` : `all ${checks.length} passed`}`);
  await send("Browser.close").catch(() => {});
} finally {
  for (const { running } of launched) running.kill();
  await wait(300);
  for (const { profile } of launched) {
    try {
      fs.rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
    } catch {}
  }
}
process.exit(failed ? 1 : 0);
