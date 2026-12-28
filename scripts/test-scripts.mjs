// The scripts Ligma adds to Figma's page, but for most of the renderer's, against a
// stand-in for the page in a hidden browser of the computer's that reaches no
// network:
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

const all = !!process.env.ALL;
const toggled = (on = true) => ({ on, rev: 1 });
const states = {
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
  plugins: "token",
  three_d: { ...toggled(), session: 1 },
  toolbar: { hidden: [], rev: 1 },
};
// As `tabs.rs` adds them
const scripts = [
  ["tabs", "BEFOREUNLOAD_JS"],
  ...(ref && !read("src-tauri/src/main.rs").includes("mod dom;") ? [] : [["dom"]]),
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
].map(([module, name]) => {
  let source = constant(module, name).replace("__LIGMA_THEMES__", () => read("dist/themes.js")).replace("__LIGMA_LUTS__", "[]");
  if (states[module] && (!name || name === "PAGE_JS")) source = source.replace(/__LIGMA_(?!THEMES|LUTS)[A-Z0-9_]+__/, () => (module === "plugins" ? states[module] : JSON.stringify(states[module])));
  if (module === "three_d") {
    // Without the wait before a layer's looked at again
    const hasty = source.replace("const LOOK_AGAIN = 4000;", "const LOOK_AGAIN = 1500;");
    if (hasty === source && !ref) throw new Error("LOOK_AGAIN isn't where it was in three_d.js");
    source = hasty;
  }
  return `${source};\n//# sourceURL=ligma/${name && name !== "PANEL_JS" && name !== "PAGE_JS" ? `${module}.${name}` : module}.js`;
});
if (!ref || execFileSync("git", ["ls-tree", ref, "src-tauri/src/native_renderer/rows.js"], { cwd: root, encoding: "utf8" })) {
  scripts.push(`${read("src-tauri/src/native_renderer/rows.js")};\n//# sourceURL=ligma/rows.js`);
}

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
  const caller = () => /ligma\/([\w.]+)\.js/.exec(new Error().stack)?.[1];
  const add = (what, script) => {
    if (!counts.on || !script) return;
    const by = (counts.by[what] ??= {});
    by[script] = (by[script] ?? 0) + 1;
  };
  const count = (what) => counts.on && add(what, caller());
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
  const layer = (id, model) => ({ id, type: "RECTANGLE", name: id, fills: [], getSharedPluginData: () => (model ? "{}" : ""), getPluginData: () => "", parent: null });
  for (let i = 0; i < 400; i++) nodes.set(`1:${i}`, layer(`1:${i}`, i % 10 === 3));
  const page = { id: "0:1", type: "PAGE", selection: [], findAllWithCriteria: () => [], children: [] };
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

// A page about as large as Figma's with a big file open
const row = (i) =>
  `<div data-testid="layer-row" class="object_row--row--a"><div data-testid="1:${i}-layers-panel-row"><span role="img" aria-label="Image" data-tooltip="Image"></span><span data-testid="tree-grid-row-content"><span>Layer ${i}</span></span></div></div>`;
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
    // As Figma named the buttons before, and as it doesn't now
    const pickers = {
      older: '<div class="image_settings_modal--settingsButtons--a"><span><button aria-label="Rotate"><svg></svg></button></span></div>',
      newer:
        '<div class="image_settings_modal--modalNoPadding"><div><div><span><button>Fill</button></span></div><div><span><button aria-label="Rotate" data-tooltip="Rotate"><span></span></button></span></div></div><div class="image_settings_modal--imageContainer--a"><div><button data-tooltip="Upload">Upload</button></div></div></div>',
    };
    for (const [name, buttons] of Object.entries(pickers)) {
      spot.innerHTML = `<div data-testid="paint-picker-v2-modal"><fieldset value="IMAGE"></fieldset>${buttons}</div>`;
      await until(() => spot.querySelector("[data-ligma-adjustments]"), `no Adjustments in the ${name} picker`);
      is(spot.querySelector("[data-ligma-adjustments]").parentElement.nextElementSibling?.firstElementChild.getAttribute("aria-label"), "Rotate", `what's right of it in the ${name} picker`);
      spot.append(document.createElement("i"));
      await wait(50);
      is(spot.querySelectorAll("[data-ligma-adjustments]").length, 1, `how many in the ${name} picker`);
      spot.querySelector("fieldset").setAttribute("value", "SOLID");
      spot.append(document.createElement("i"));
      await until(() => !spot.querySelector("[data-ligma-adjustments]"), `it's still there for a color in the ${name} picker`);
    }
    spot.replaceChildren();
    window.figma.currentPage.selection = [];
    await wait(50);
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
  await check("the layers panel's rows are where Figma sticks them, but don't stick", async () => {
    // Figma's older layers panel, rows nested deeper and deeper, 200 wide,
    // wider with the deepest. Each row's icon and actions stick to its right
    // edge
    const stick = (right, width) => `position:sticky;right:${right}px;flex:none;width:${width}px;height:20px`;
    const nested = (depth) => `<div class="object_row--row--a" style="position:relative;height:20px;display:flex"><span style="flex:none;width:${depth * 12}px"></span>
      <span class="object_row--layerIcon--a" style="${stick(16, 16)}"></span><span style="flex:1"></span><div class="object_row--rowActionsSticky--a" style="${stick(0, 0)}"><i style="position:absolute;right:0">x</i></div></div>`;
    const put = (depths, width) => {
      spot.innerHTML = `<div style="position:fixed;left:0;top:0;width:200px;height:100px;overflow:scroll;scrollbar-width:none"><div class="objects_panel--rowContainer--a" style="width:${width}px">${depths.map(nested).join("")}</div></div>`;
      return spot.firstChild;
    };
    try {
      const parts = (scroller) => [...scroller.querySelectorAll('[class*="layerIcon"], i')];
      const at = (scroller) => parts(scroller).map((part) => Math.round(part.getBoundingClientRect().x));
      const sticky = (scroller) => [...scroller.querySelectorAll("*")].filter((part) => getComputedStyle(part).position === "sticky").length;
      const both = async (depths, width, left, most, what) => {
        const scroller = put(depths, width);
        scroller.scrollLeft = left;
        const { ligmaRows } = scroller.dataset;
        const expected = at(scroller);
        is([ligmaRows, sticky(scroller)], [undefined, depths.length * 2], `${what}, at first`);
        await until(() => scroller.dataset.ligmaRows, `${what}: not found`);
        await frame();
        is(at(scroller), expected, `where they are, ${what}`);
        is(sticky(scroller), most, `how many stick, ${what}`);
        return scroller;
      };
      await both([1, 2, 3], 200, 0, 0, "none past the edge");
      const scroller = await both([1, 2, 20], 300, 0, 3, "one past the edge");
      scroller.scrollLeft = 100;
      await frame();
      await frame();
      const ours = at(scroller);
      delete scroller.dataset.ligmaRows;
      is(ours, at(scroller), "where they are once it's scrolled aside");
    } finally {
      spot.replaceChildren();
    }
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
    is(window.__counts.by.timers?.rows, undefined, "timers of rows.js");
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
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
let failed = 0;
try {
  const portFile = path.join(profile, "DevToolsActivePort");
  for (let i = 0; i < 150 && !fs.existsSync(portFile); i++) await wait(100);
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
  socket.onmessage = ({ data }) => {
    const { id, method, params, result, error } = JSON.parse(data);
    if (id) {
      const { resolve, reject } = waiting.get(id);
      waiting.delete(id);
      return error ? reject(new Error(error.message)) : resolve(result);
    }
    if (method === "Page.loadEventFired") loaded();
    if (method === "Runtime.exceptionThrown") errors.add((params.exceptionDetails.exception?.description ?? params.exceptionDetails.text).split("\n").slice(0, 2).join(" "));
    if (method !== "Fetch.requestPaused") return;
    const { requestId, request } = params;
    if (new URL(request.url).pathname !== "/design/test") return send("Fetch.failRequest", { requestId, errorReason: "Aborted" });
    send("Fetch.fulfillRequest", { requestId, responseCode: 200, responseHeaders: [{ name: "content-type", value: "text/html" }], body: Buffer.from(PAGE).toString("base64") });
  };
  const evaluate = async (expression) => {
    const { result, exceptionDetails } = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  };
  await send("Page.enable");
  await send("Runtime.enable");
  await send("Fetch.enable", { patterns: [{ urlPattern: "*" }] });
  for (const source of [`(${BEFORE})()`, `window.__row = ${JSON.stringify(row(0))}`, ...scripts]) await send("Page.addScriptToEvaluateOnNewDocument", { source });
  await send("Page.navigate", { url: "https://www.figma.com/design/test" });
  await load;
  const { checks, did } = await evaluate(`(${CHECKS})()`);
  checks.push(["no script failed", errors.size ? [...errors].join("\n        ") : null]);

  // The time each script takes, the browser's own work for it with it
  await send("Profiler.enable");
  await send("Profiler.setSamplingInterval", { interval: 200 });
  const times = {};
  for (const [name, run] of [["editing", "window.__edit(240)"], ["still", "new Promise((r) => setTimeout(r, 4000))"], ["panning", "window.__pan(4000)"]]) {
    await wait(name === "still" ? 2500 : 0);
    await send("Profiler.start");
    await evaluate(run);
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
    times[name] = spent;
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
  console.log(`\n${failed ? `${failed} of ${checks.length} failed` : `all ${checks.length} passed`}`);
  await send("Browser.close").catch(() => {});
} finally {
  running.kill();
  await wait(300);
  try {
    fs.rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  } catch {}
}
process.exit(failed ? 1 : 0);
