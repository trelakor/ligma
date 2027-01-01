// What Ligma's canvas renderer runs in Figma's page, page_hook.js, page.js,
// stats_panel.js, image_files.js, idle_worker.js and outlines.js, against stand-ins for the
// page, in node alone:
//
//   npm run test:page
//
// Frames have to reach Ligma as Figma made them, and nothing may hold the page
// up or memory for longer than it's needed: files of images already decoded,
// all of a wide frame's layers at once, or work while nothing's traced or the
// tab's hidden. Then what each frame Figma sends costs its page, by what's
// going on, is counted. Takes another page_hook.js, page.js,
// stats_panel.js, modules.rs, image_files.js, idle_worker.js and outlines.js to run
// instead, to compare with
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import vm from "node:vm";

if (!globalThis.gc) {
  const { status } = spawnSync(process.execPath, ["--expose-gc", "--max-semi-space-size=256", ...process.argv.slice(1)], { stdio: "inherit" });
  process.exit(status ?? 1);
}

const from = path.join(import.meta.dirname, "../src-tauri/src/native_renderer");
const read = (file) => fs.readFileSync(file, "utf8").replace(/\r\n/g, "\n");
const hookCode = read(process.argv[2] ?? path.join(from, "page_hook.js"));
// Part of page_hook.js before
const pageCode = read(process.argv[3] ?? path.join(from, "page.js"));
const statsCode = read(process.argv[4] ?? path.join(from, "stats_panel.js"));
const modulesCode = read(process.argv[5] ?? path.join(from, "../modules.rs")).match(/const PAGE_JS: &str = r##"([\s\S]*?)"##;/)[1];
const filesCode = read(process.argv[6] ?? path.join(from, "image_files.js"));
const idleCode = read(process.argv[7] ?? path.join(from, "idle_worker.js"));
const outlinesCode = read(process.argv[8] ?? path.join(from, "outlines.js"));

const page = globalThis;
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const counts = {};
const count = (what) => (counts[what] = (counts[what] ?? 0) + 1);
const listeners = {};
const listen = (type, run) => (listeners[type] ??= []).push(run);
const tell = (type, event = {}) => {
  for (const run of listeners[type] ?? []) run({ type, ...event });
};
const timers = [];
const patches = [];

const byId = new Map();
// Whether the page is to be styled and laid out again, and how often that was
// for where something is, in the middle of a script
let unstyled = false;
class Element {
  style = { setProperty() {} };
  dataset = {};
  append(element) {
    if (element.id) byId.set(element.id, element);
    unstyled = true;
  }
  remove() {
    byId.delete(this.id);
    unstyled = true;
  }
  querySelector() {
    return null;
  }
  closest() {
    return null;
  }
  getBoundingClientRect() {
    count("layouts");
    if (unstyled) count("forced layouts");
    unstyled = false;
    return { left: 40, top: 40, width: 1600, height: 1000, right: 1640, bottom: 1040 };
  }
}
const canvas = Object.assign(new Element(), { parentElement: new Element() });
const observed = [];
const preference = (value) => ({ getCopy: () => value });
const shown = { guides: false };
const modules = {
  1: { prefs: { editorPreferences: () => ({ activeCanvasPixelPreview: preference(false), renderGrid: preference(true), showFrameGrids: preference(shown.guides) }) } },
  2: { view: { canvasViewState: () => ({ activeCanvasRetinaMode: preference(false), showOutlines: preference(false), showFrameGridsViewOnly: preference(false) }) } },
  3: { getActiveTSSceneGraph: () => ({ get: (id) => scene.get(id) }) },
};
const sources = { 1: "get activeCanvasPixelPreview(){", 2: "get shouldStayZoomedToFit(){", 3: "getActiveTSSceneGraph:()=>l" };
const scene = new Map();
// Layers made for the plugin API in one go, without a breath for the page
let made = 0;
let mostMade = 0;
const breathe = async () => {
  mostMade = Math.max(mostMade, made);
  made = 0;
  await null;
};
let info = { x: 40, y: 40, width: 1600, height: 1000, offsetX: 0, offsetY: 0, zoomScale: 1, isZooming: false, isPanning: false };
const calls = (names) => {
  const made = class {};
  for (const name of names) made.prototype[name] = () => ({});
  return made;
};

Object.assign(page, {
  window: page,
  top: page,
  location: { hostname: "www.figma.com", origin: "https://www.figma.com", pathname: "/design/test" },
  innerWidth: 1920,
  innerHeight: 1080,
  devicePixelRatio: 1,
  Element,
  HTMLInputElement: class extends Element {},
  addEventListener: listen,
  removeEventListener() {},
  dispatchEvent: () => true,
  setInterval: (run) => timers.push(run),
  document: {
    hidden: false,
    visibilityState: "visible",
    head: new Element(),
    documentElement: new Element(),
    body: new Element(),
    timeline: { currentTime: 0 },
    addEventListener: listen,
    createElement: () => new Element(),
    getElementById: (id) => byId.get(id) ?? null,
    querySelector: (selector) => (count("queries"), selector.includes("canvas") ? canvas : null),
    getElementsByTagName: () => (count("element counts"), { length: 12000 }),
  },
  ResizeObserver: class {
    observe() {}
    disconnect() {}
  },
  PerformanceObserver: class {
    observe({ type }) {
      observed.push(type);
    }
  },
  MessagePort: class {
    postMessage() {
      count("passed on");
    }
    dispatchEvent(event) {
      this.answers = [...(this.answers ?? []), event.data];
      for (const run of [...(this.listening ?? [])]) run(event);
    }
    addEventListener(type, run) {
      (this.listening ??= new Set()).add(run);
    }
    removeEventListener(type, run) {
      this.listening?.delete(run);
    }
  },
  // A task for each message, where node goes through all there are in one
  MessageChannel: class {
    port1 = {};
    port2 = { postMessage: (data) => setImmediate(() => this.port1.onmessage?.({ data })) };
  },
  MessageEvent: class {
    constructor(type, { data }) {
      Object.assign(this, { type, data });
    }
  },
  Worker: class {
    postMessage() {}
    addEventListener() {}
  },
  ImageBitmap: class {
    get width() {
      return 9;
    }
    get height() {
      return 9;
    }
    close() {}
  },
  GPUDevice: calls(["createTexture", "createBindGroup", "createCommandEncoder"]),
  GPUTexture: calls(["createView", "destroy"]),
  GPUQueue: calls(["writeTexture", "copyExternalImageToTexture", "submit"]),
  GPUCommandEncoder: calls(["beginRenderPass", "beginComputePass", "finish", "copyTextureToBuffer", "copyTextureToTexture", "copyBufferToTexture"]),
  GPURenderPassEncoder: calls(["setBindGroup"]),
  GPUComputePassEncoder: calls(["setBindGroup"]),
  GPURenderBundleEncoder: calls(["setBindGroup"]),
  frames: [],
  requestAnimationFrame: (run) => page.frames.push(run),
  scheduler: { postTask: (run) => Promise.resolve().then(run) },
  chrome: { webview: { addEventListener: listen } },
  fetch: async (url) => (count(String(url).endsWith("/wake") ? "wakes" : "requests"), { ok: true, status: 204 }),
  _fullscreen_: {
    getViewportInfo: () => info,
    updateViewportInfo(x, y, width, height, offsetX, offsetY, zoomScale, isZooming, isPanning) {
      info = { x, y, width, height, offsetX, offsetY, zoomScale, isZooming, isPanning };
    },
    onFrame() {},
  },
  figma: { currentPage: { id: "0:1", selection: [] }, viewport: { zoom: 1, bounds: { x: 0, y: 0, width: 100, height: 100 } } },
  __ligmaModules: {
    patch: (more) => patches.push(...more),
    // Figma's run all of them already
    taken: new Map(),
    take(markers) {
      for (const marker of markers) for (const id in sources) if (sources[id].includes(marker)) this.taken.set(marker, modules[id]);
    },
    look: (visit) => ({
      soon() {
        count("looks");
        for (const id in sources) visit(sources[id], id, (id) => modules[id]);
      },
    }),
    // A slice of three layers at a time
    slices: () => {
      let left = 0;
      return { room: () => left-- > 0, next: async () => ((left = 3), breathe()), took: () => 1 };
    },
  },
});
Object.defineProperty(page, "sessionStorage", { value: { getItem: () => null } });
Object.defineProperty(page, "navigator", { value: {} });

(0, eval)(`(() => {\nconst findSchema = null;\n${hookCode}\n})();`);
(0, eval)(pageCode);
const hook = page.__ligmaHook;

const checks = [];
// What Figma's page would have logged as errors
const uncaught = [];
for (const type of ["uncaughtException", "unhandledRejection"]) process.on(type, (error) => uncaught.push(String(error?.stack ?? error).split("\n").slice(0, 2).join(" ")));
const check = async (name, run) => {
  try {
    checks.push([name, null, (await run()) ?? ""]);
  } catch (error) {
    checks.push([name, String(error?.message ?? error), ""]);
  }
};
const is = (value, expected, what) => {
  if (JSON.stringify(value) !== JSON.stringify(expected)) throw new Error(`${what}: ${JSON.stringify(value)}, not ${JSON.stringify(expected)}`);
};
const ok = (value, what) => {
  if (!value) throw new Error(what);
};

// The ring, read as `take_parts` in run.rs does, with each part's flags
const CAPACITY = 1 << 20;
const memory = new ArrayBuffer(CAPACITY + 64);
tell("sharedbufferreceived", { additionalData: { ligmaFrames: true }, getBuffer: () => memory });
const positions = new Float64Array(memory, 0, 4);
const [, , , unready] = positions;
const bytes = new Uint8Array(memory, 64);
const view = new DataView(memory, 64);
let parts = [];
const take = () => {
  while (positions[1] < positions[0]) {
    const at = positions[1] % CAPACITY;
    const length = CAPACITY - at >= 8 ? view.getUint32(at, true) : 0xffffffff;
    if (length === 0xffffffff) {
      positions[1] += CAPACITY - at;
      continue;
    }
    parts.push({ flags: view.getUint32(at + 4, true), bytes: bytes.slice(at + 8, at + 8 + length) });
    positions[1] += 8 + Math.ceil(length / 8) * 8;
  }
};
const taken = () => {
  take();
  const came = parts;
  parts = [];
  const frames = came.filter(({ flags }) => !(flags & 4));
  const body = Buffer.concat(frames.map(({ bytes }) => bytes));
  const length = body.length && body.readUInt32LE(0);
  return { frames, header: body.length ? JSON.parse(body.subarray(4, 4 + length)) : null, rest: body.subarray(4 + length) };
};
let revision = 0;
const port = new MessagePort();
const frame = (more = {}) => ({
  renderTreeForest: [new Uint8Array(13)],
  renderLayers: { staticLayer: { treeRootId: 1 }, dynamicLayers: [] },
  updateMode: 1,
  canvasRootNodeId: 7,
  releasedNodeIds: [],
  canvasToPixels: { scale: 0.5, offset: { x: -120.25 - revision, y: 64.5 } },
  devicePixelRatio: 1,
  backgroundColor: { red: 0.25, green: 0.5, blue: 0.75, alpha: 1 },
  checkerboardStyle: 2,
  pixelGrid: true,
  uiCommands: new Uint8Array(1800).fill(3),
  transportRevision: BigInt(++revision),
  sceneGeneration: BigInt(revision),
  ...more,
});
const send = (frame) => port.postMessage({ jsonrpc: "2.0", id: revision, method: "sendCanvasFrameToRenderWorker", params: { frame } });

tell("sharedbufferreceived", { additionalData: { ligmaNative: true }, getBuffer: () => new ArrayBuffer(19 * 8) });
hook.push("/secret/");
hook.replacing = true;
await check("a frame reaches Ligma as Figma made it, and is answered as taken", async () => {
  send(frame({ updateMode: 0 }));
  taken();
  tell("pointermove", { timeStamp: performance.now() - 2, target: page.document.body });
  send(frame({ renderTreeForest: [new Uint8Array(40).fill(1), new Uint8Array(9).fill(2)] }));
  const { frames, header, rest } = taken();
  const { session, at, page: log, ...told } = header;
  is(told, { seq: 2, mode: 1, root: 7, released: [], ox: -121.25, oy: 64.5, scale: 0.5, dpr: 1, bg: [0.25, 0.5, 0.75, 1], checker: 2, grid: true, preview: 0, outline: -1, cx: 40, cy: 40, cw: 1600, ch: 1000, visible: true, ui: 1800 }, "what it says");
  ok(Math.abs(at - Date.now()) < 20, `sent ${at - Date.now()} ms from now`);
  is([log.moves, log.last >= 2 && log.last < 50], [1, true], "the pointer's moves, and how long ago");
  is([...rest.subarray(0, 49)], [...Array(40).fill(1), ...Array(9).fill(2)], "its forest");
  is([rest.length, rest.at(-1), frames.length], [49 + 1800, 3, 1], "its overlay, and parts");
  await wait(5);
  const { id, result } = port.answers.at(-1);
  is([id, result.frameApplied, result.lastPresentedSceneGeneration, counts["passed on"]], [2, true, "2", undefined], "the answer");
});
await check("Ligma's told where it reads frames once there are some, and again as it shares other memory", async () => {
  const ready = positions[3];
  ok(unready === 0 && ready > 0, `${unready} before, ${ready} after`);
  send(frame());
  taken();
  is(positions[3], ready, "with the next frame");
  tell("sharedbufferreceived", { additionalData: { ligmaFrames: true }, getBuffer: () => memory });
  ok(positions[3] > ready, "not told again");
});
await check("one with a longer header than any before is whole, and so is the next", async () => {
  const released = Array.from({ length: 5000 }, (_, i) => i);
  send(frame({ releasedNodeIds: released }));
  is(taken().header.released, released, "nodes released");
  send(frame());
  const { header, rest } = taken();
  is([header.released, rest.length], [[], 13 + 1800], "the next one's");
});
await check("a scene in parts says how long it is with the first, for room to be made once", async () => {
  // Read as the page waits for room
  const { now } = performance;
  Object.defineProperty(performance, "now", { configurable: true, value: () => (take(), now.call(performance)) });
  const forest = [1, 2, 3].map((n) => new Uint8Array(900_000).fill(n));
  send(frame({ updateMode: 0, renderTreeForest: forest }));
  delete performance.now;
  const { frames, header, rest } = taken();
  ok(frames.length > 2, `${frames.length} parts`);
  is([header.mode, Buffer.compare(rest.subarray(0, 2_700_000), Buffer.concat(forest))], [0, 0], "the scene");
  const whole = frames.reduce((sum, { bytes }) => sum + bytes.length, 0);
  is(frames[0].flags >>> 8, Math.ceil(whole / 1024), "KB, with the first part");
  is(frames.slice(1).every(({ flags }) => flags >>> 8 === 0), true, "none with the rest");
});
await check("nothing's worked out for a trace unless Ligma traces", async () => {
  const before = counts["element counts"] ?? 0;
  const { now } = performance;
  for (let i = 0; i < 3; i++) {
    Object.defineProperty(performance, "now", { configurable: true, value: () => now.call(performance) + i * 2000 });
    send(frame());
    is(taken().header.page.memory, undefined, "its memory");
  }
  delete performance.now;
  is([(counts["element counts"] ?? 0) - before, observed.includes("long-animation-frame")], [0, false], "the page's elements counted, and long frames watched");
  hook.push("/secret/", true);
  hook.push("/secret/", true);
  send(frame());
  const { memory, long, first, ran } = taken().header.page;
  is([memory.dom, long, typeof first, typeof ran], [12000, [], "number", "number"], "what a trace gets");
  is(observed.filter((type) => type === "long-animation-frame").length, 1, "long frames watched while it traces");
});
await check("the page is styled again only as the canvas moves, not each time the window's said to change size", async () => {
  hook.replace(false);
  unstyled = false;
  const forced = counts["forced layouts"] ?? 0;
  // Figma's worker swapped for a fresh one as Ligma draws, and its canvas
  hook.workerScene = true;
  hook.canvasWorker = { _canvasRecoveryRestarts: 0, _canvasRecoveryTimer: null, _canvasRecoveryExhausted: false, _currentState: "started", restartWorker: () => count("workers") };
  const { now } = performance;
  performance.now = () => now.call(performance) + 2000;
  hook.replace(true);
  delete performance.now;
  is([counts.workers, (counts["forced layouts"] ?? 0) - forced], [1, 0], "laid out again as Ligma takes over");
  const style = byId.get("ligma-native-under");
  let [css, sets] = [style.textContent, 0];
  Object.defineProperty(style, "textContent", { get: () => css, set: (value) => (sets++, (css = value)) });
  for (let i = 0; i < 3; i++) tell("resize");
  is(sets, 0, "times set as it was");
  page.innerWidth += 100;
  tell("resize");
  page.innerWidth -= 100;
  ok(sets === 1 && css.includes("width: 2020px"), "not as the window's changed size");
  tell("resize");
  send(frame({ updateMode: 0 }));
  taken();
});
await check("an image's file isn't kept while Figma waits to be told it's come", async () => {
  // The view on the move
  let moving = true;
  const pan = (async () => {
    for (; moving; await wait(20)) send(frame()), taken();
  })();
  const worker = new Worker();
  let id = 0;
  const io = hook.imageIo({
    decodeImage: (array, type) => {
      worker.postMessage({ array, type, id: id++ });
      return wait(5).then(() => ({ bitmap: new ImageBitmap(), width: 9, height: 9 }));
    },
  });
  let told = 0;
  const files = Array.from({ length: 20 }, () => {
    const file = new Uint8Array(100_000);
    io.decodeImage(file, "image/png", 0, 0, true, false).then(({ width }) => (told += width));
    return new WeakRef(file);
  });
  for (let i = 0; i < 3; i++) await wait(60), gc();
  const held = files.filter((file) => file.deref()).length;
  const early = told;
  moving = false;
  await pan;
  await wait(400);
  is([early, held], [0, 0], "told as the view moved, and files held");
  is(told, 20 * 9, "told once it's still");
});
await check("nor is Figma told between the frames of a move that each hold the page up", async () => {
  const io = hook.imageIo({ decodeImage: () => wait(5).then(() => ({ bitmap: new ImageBitmap(), width: 9, height: 9 })) });
  let told = 0;
  for (let i = 0; i < 5; i++) {
    send(frame());
    taken();
    io.decodeImage(new Uint8Array(9), "image/png", 0, 0, true, false).then(() => told++);
    await wait(20);
    for (const until = performance.now() + 250; performance.now() < until; );
    // What's due by now goes before the next frame
    await wait(10);
  }
  is(told, 0, "told as the view moved");
  await wait(400);
  is(told, 5, "told once it's still");
});
await check("layout guides are found without making all of a wide frame's layers at once", async () => {
  const layer = (id, type, children = [], more = {}) => {
    scene.set(id, { type, reversedChildrenGuids: children.toReversed() });
    const node = { id, type, visible: true, width: 100, height: 100, absoluteTransform: [[1, 0, 0], [0, 1, 0]], parent: null, ...(type === "TEXT" ? {} : { layoutGrids: [] }), ...more };
    if (type !== "TEXT") Object.defineProperty(node, "children", { enumerable: true, get: () => ((made += children.length), children.map((id) => nodes.get(id))) });
    nodes.set(id, node);
    return id;
  };
  const nodes = new Map();
  const grid = { pattern: "GRID", visible: true, sectionSize: 10, color: { r: 1, g: 0, b: 0, a: 0.1 } };
  const texts = Array.from({ length: 600 }, (_, i) => layer(`2:${i}`, "TEXT"));
  const frames = Array.from({ length: 500 }, (_, i) => layer(`3:${i}`, "FRAME", [], { layoutGrids: i % 100 === 0 ? [{ ...grid, sectionSize: 10 + i }] : [] }));
  const hidden = layer("4:1", "FRAME", [layer("4:2", "FRAME", [], { layoutGrids: [grid] })], { visible: false });
  layer("0:1", "PAGE", [layer("1:1", "FRAME", [...texts, ...frames]), hidden], { selection: [] });
  let asked = 0;
  Object.assign(page.figma, { currentPage: nodes.get("0:1"), getNodeById: (id) => (asked++, made++, nodes.get(id) ?? null) });
  shown.guides = true;
  mostMade = 0;
  page.__ligmaNative.guides([0, 0, 10, 10], false, false);
  await wait(200);
  await breathe();
  const found = page.__ligmaNative.guides([0, 0, 10, 10], false, true);
  shown.guides = false;
  is(found.map(({ grids }) => grids[0].size).sort((a, b) => a - b), [10, 110, 210, 310, 410], "sizes of those found");
  ok(mostMade <= 12, `${mostMade} layers made at once`);
  ok(asked < 600, `${asked} layers made, texts among them, which have none`);
  return `${mostMade} at once, ${asked} in all of 1,103`;
});
await check("Ligma's told of a frame, and of input before it, only while it rests", async () => {
  const rests = new Float64Array(memory, 16, 1);
  const wakes = (run) => {
    const before = counts.wakes ?? 0;
    run();
    return (counts.wakes ?? 0) - before;
  };
  const moved = () => tell("pointermove", { timeStamp: performance.now(), target: page.document.body });
  is(wakes(() => send(frame({ updateMode: 0 }))), 0, "told of a frame while it looks");
  is(wakes(moved), 0, "told of input while it looks");
  rests[0] = 1;
  is(wakes(() => (moved(), moved(), send(frame()))), 1, "told of input and a frame");
  is(rests[0], 0, "whether it's still to be told");
  rests[0] = 1;
  is(wakes(() => send(frame())), 1, "told of a frame");
  is(taken().frames.length, 3, "frames");
});
await check("a shader's code asked for before Figma can make it comes as soon as it can", async () => {
  const key = page.__ligmaNative.effectCode("5:1");
  await wait(250);
  is(page.__ligmaNative.status(key).state, "pending", "while Figma can't");
  page.__ligmaModules.taken.set("_tryS3ArtifactFallback", { packager: { ensurePackaged: async (id) => ({ code: `code of ${id}` }) } });
  const since = performance.now();
  while (page.__ligmaNative.status(key).state === "pending" && performance.now() - since < 2000) await wait(5);
  const took = Math.round(performance.now() - since);
  is(page.__ligmaNative.status(key).state, "done", "once it can");
  ok(took < 400, `${took} ms`);
  return `${took} ms after`;
});
await check("Figma's modules are looked through only where it ran them before Ligma was there", async () => {
  const [native, now] = [page.__ligmaNative, performance.now];
  page.__ligmaModules.taken.clear();
  sources[4] = "_tryS3ArtifactFallback";
  modules[4] = { packager: { ensurePackaged: async () => ({ code: "found" }) } };
  delete page.__ligmaNative;
  try {
    (0, eval)(pageCode);
    const key = page.__ligmaNative.effectCode("5:1");
    await wait(250);
    is([page.__ligmaNative.status(key).state, counts.looks ?? 0], ["pending", 0], "as the page starts");
    performance.now = () => now.call(performance) + 15000;
    await wait(150);
    is(page.__ligmaNative.status(key).state, "done", "later");
    ok(counts.looks > 0, "not looked through");
  } finally {
    delete performance.now;
    page.__ligmaNative = native;
  }
});
// The worker page.js reads images in, run here, `answer` standing in for
// fetch both there and in the page
const withWorker = async (answer, run, code = pageCode) => {
  const had = { native: page.__ligmaNative, Worker: page.Worker, fetch: page.fetch, XMLHttpRequest: page.XMLHttpRequest, made: URL.createObjectURL };
  let source;
  URL.createObjectURL = (blob) => ((source = blob.text()), "blob:worker");
  page.fetch = answer;
  page.XMLHttpRequest = class {
    open() {}
    addEventListener() {}
  };
  page.Worker = class {
    started = source.then((code) => new Function("postMessage", "fetch", `let onmessage; ${code}; return (event) => onmessage(event)`)((data) => this.onmessage({ data }), answer));
    postMessage(data) {
      this.started.then((take) => take({ data }));
    }
  };
  delete page.__ligmaNative;
  try {
    (0, eval)(code);
    await run(page.__ligmaNative);
  } finally {
    URL.createObjectURL = had.made;
    Object.assign(page, { Worker: had.Worker, fetch: had.fetch, XMLHttpRequest: had.XMLHttpRequest, __ligmaNative: had.native });
  }
};
// What the worker says of a part of an image, by where it's told of it
const part = (key) => {
  const [number, slot, start, length, total] = key.split("-").slice(1, 6).map(Number);
  return { number, slot, start, length, total, whose: key.split("-").slice(6).join("-") };
};
// `count` images of `size` bytes by their hashes, and one asked for as Ligma does
const madeUp = (count, size) => {
  const images = new Map();
  for (let nth = 0; nth < count; nth++) {
    const bytes = new Uint8Array(size).map((_, i) => (i * 31 + (i >> 8) + size + nth * 7) % 256);
    images.set(createHash("sha1").update(bytes).digest("hex"), bytes);
  }
  return images;
};
const askFor = (native, hash) => {
  new XMLHttpRequest().open("GET", `https://files.test/img/${hash.slice(0, 4)}/${hash.slice(4, 8)}/${hash.slice(8)}`);
  return native.image(hash);
};
await check("images are handed over whole in memory shared with Ligma, or as requests' bodies without it", async () => {
  const images = new Map();
  for (const size of [1, 70_000, 524_288, 524_289, 3_000_000, 1_400_000, 900_000, 2_097_152]) {
    const bytes = new Uint8Array(size).map((_, i) => (i * 31 + (i >> 8) + size) % 256);
    images.set(createHash("sha1").update(bytes).digest("hex"), bytes);
  }
  const memory = new ArrayBuffer(4 * 512 * 1024);
  for (const how of ["shared", "shared, and not there to Ligma", "not shared"]) {
    const came = new Map();
    let bodies = 0;
    const read = [];
    const answer = async (url, { body } = {}) => {
      const hash = /\/img\/(.*)$/.exec(url)?.[1].replaceAll("/", "");
      if (hash) return { ok: true, arrayBuffer: async () => read[read.push(images.get(hash).slice().buffer) - 1] };
      const key = url.split("/").pop();
      if (!key.startsWith("part-")) {
        bodies++;
        came.set(key, new Uint8Array(body));
        return { status: 204 };
      }
      if (how !== "shared") return { status: 409 };
      const { slot, start, length, total, whose } = part(key);
      // Read a while after, in any order
      await wait(Math.random() * 15);
      if (!came.has(whose)) came.set(whose, new Uint8Array(+total));
      came.get(whose).set(new Uint8Array(memory, slot * 512 * 1024, +length), +start);
      return { status: 204 };
    };
    await withWorker(answer, async (native) => {
      native.pushTo("/secret/");
      if (how !== "not shared") tell("sharedbufferreceived", { additionalData: { ligmaImages: 1 }, getBuffer: () => memory });
      const keys = [...images.keys()].map((hash) => {
        return [askFor(native, hash), hash];
      });
      const since = performance.now();
      while (keys.some(([key]) => native.status(key).state === "pending") && performance.now() - since < 3000) await wait(5);
      for (const [key, hash] of keys) {
        is(native.status(key).state, "done", `${how}: ${images.get(hash).length} bytes`);
        ok(came.has(key) && Buffer.compare(Buffer.from(came.get(key)), Buffer.from(images.get(hash))) === 0, `${how}: ${images.get(hash).length} bytes came changed`);
      }
      is(bodies, how === "shared" ? 0 : images.size, `${how}: sent as bodies`);
      if (how === "shared") is(read.reduce((held, { byteLength }) => held + byteLength, 0), 0, "bytes left to the garbage collector");
    });
  }
});
await check("the addresses of many images are looked up ahead, a few lookups at once and each once", async () => {
  const images = new Map(Array.from({ length: 950 }, (_, nth) => new Uint8Array(new Uint32Array([nth, 1, 2]).buffer)).map((bytes) => [createHash("sha1").update(bytes).digest("hex"), bytes]));
  const hashes = [...images.keys()];
  const lookups = [];
  let now = 0;
  let most = 0;
  let fails = false;
  const had = page.__ligmaHook;
  page.__ligmaHook = {
    ...had,
    imageManager: {
      resolveImageUrls: async (some) => {
        lookups.push(some);
        most = Math.max(most, ++now);
        await wait(20);
        now--;
        if (fails) throw new Error("offline");
        return { s3_urls: Object.fromEntries(some.map((hash) => [hash, `https://files.test/img/${hash.slice(0, 4)}/${hash.slice(4, 8)}/${hash.slice(8)}`])) };
      },
    },
  };
  const answer = async (url) => ({ ok: true, arrayBuffer: async () => images.get(/\/img\/(.*)$/.exec(url)[1].replaceAll("/", "")).slice().buffer });
  const come = async (native, key) => {
    const since = performance.now();
    while (native.status(key).state === "pending" && performance.now() - since < 3000) await wait(5);
    return native.status(key).state;
  };
  try {
    await withWorker(answer, async (native) => {
      native.addresses(hashes.slice(0, 600));
      native.addresses(hashes.slice(500, 900));
      is(await come(native, native.image(hashes[899])), "done", "one asked for before its address came");
      is(await come(native, native.image(hashes[0])), "done", "one asked for after");
      is(lookups.length, 9, "lookups");
      is(new Set(lookups.flat()).size, lookups.flat().length, "looked up once each");
      is(most, 4, "lookups at once");
      fails = true;
      native.addresses(hashes.slice(900));
      await wait(40);
      fails = false;
      native.addresses(hashes.slice(900));
      is(await come(native, native.image(hashes[949])), "done", "one whose lookup failed before");
    });
  } finally {
    page.__ligmaHook = had;
  }
});
await check("images kept on the disk aren't downloaded, unless they can't be read", async () => {
  const images = madeUp(3, 70_000);
  const [kept, gone, missing] = images.keys();
  const downloaded = [];
  const answer = async (url) => {
    const hash = /\/img\/(.*)$/.exec(url)[1].replaceAll("/", "");
    downloaded.push(hash);
    return { ok: true, arrayBuffer: async () => images.get(hash).slice().buffer };
  };
  page.__ligmaImageCache = {
    find: async (hash) => {
      if (hash === missing) return null;
      return { arrayBuffer: async () => (hash === gone ? Promise.reject(new Error("gone")) : images.get(hash).slice().buffer) };
    },
  };
  try {
    await withWorker(answer, async (native) => {
      const states = [];
      for (const hash of [kept, gone, missing]) {
        const key = askFor(native, hash);
        const since = performance.now();
        while (native.status(key).state === "pending" && performance.now() - since < 3000) await wait(5);
        states.push(native.status(key).state);
      }
      is(states.join(" "), "done done done", "how they came");
      is(downloaded.join(" "), [gone, missing].join(" "), "downloaded");
    });
  } finally {
    delete page.__ligmaImageCache;
  }
});
await check("emoji's pictures come from where Figma has them, of the version and size it last asked for", async () => {
  const asked = [];
  let offline = false;
  const answer = async (url) => {
    asked.push(url);
    if (offline) throw new TypeError("Failed to fetch");
    return url.includes("1f9ff") ? { ok: false, status: 404 } : { ok: true, arrayBuffer: async () => new Uint8Array([1, 2, 3]).buffer };
  };
  await withWorker(answer, async (native) => {
    const come = async (name) => {
      const key = native.image(name);
      const since = performance.now();
      while (native.status(key).state === "pending" && performance.now() - since < 3000) await wait(5);
      return native.status(key).state;
    };
    is(await come("apple-1f3f3-fe0f-200d-1f308"), "done", "one of several code points");
    is(await come("noto-1f680"), "done", "one of the other set");
    is(await come("apple-1f9ff"), "error", "one there's none of");
    is(await come("apple-1f9ff"), "error", "that one again");
    offline = true;
    is(await come("apple-1f600"), "error", "one while offline");
    offline = false;
    is(await come("apple-1f600"), "done", "that one once it's back");
    new XMLHttpRequest().open("GET", "https://files.test/emoji/6/apple/small/1f600.png");
    is(await come("apple-1f680"), "done", "one of the next version");
  });
  is(
    asked.join(" "),
    [
      "https://static.figma.com/emoji/5/apple/medium/1f3f3-fe0f-200d-1f308.png",
      "https://static.figma.com/emoji/5/noto/medium/1f680.png",
      "https://static.figma.com/emoji/5/apple/medium/1f9ff.png",
      "https://static.figma.com/emoji/5/apple/medium/1f600.png",
      "https://static.figma.com/emoji/5/apple/medium/1f600.png",
      "https://files.test/emoji/6/apple/small/1f680.png",
    ].join(" "),
    "where they were asked for",
  );
});
await check("images still come whole where Ligma answers parts late, never, or shares memory again", async () => {
  const images = madeUp(12, 700_000);
  const SLOT = 512 * 1024;
  for (const how of ["one never answered", "none ever answered", "all answered late", "the same memory shared again", "other memory shared"]) {
    const memories = [new ArrayBuffer(4 * SLOT), new ArrayBuffer(4 * SLOT)];
    // As Ligma: only what's told of with the number last given is taken
    let now = { number: 1, memory: memories[0] };
    const parts = new Map();
    const came = new Map();
    let told = 0;
    const answer = async (url, { body } = {}) => {
      const hash = /\/img\/(.*)$/.exec(url)?.[1].replaceAll("/", "");
      if (hash) return { ok: true, arrayBuffer: async () => images.get(hash).slice().buffer };
      const key = url.split("/").pop();
      if (!key.startsWith("part-")) {
        came.set(key, new Uint8Array(body).slice());
        return { status: 204 };
      }
      told++;
      if (how === "none ever answered" || (how === "one never answered" && told === 3)) await new Promise(() => {});
      await wait(how === "all answered late" ? 350 : 5 + Math.random() * 10);
      const { number, slot, start, length, total, whose } = part(key);
      if (number !== now.number) return { status: 409 };
      const whole = parts.get(whose) ?? { bytes: new Uint8Array(total), left: Math.ceil(total / SLOT) };
      parts.set(whose, whole);
      whole.bytes.set(new Uint8Array(now.memory, slot * SLOT, length), start);
      if (!--whole.left && !came.has(whose)) came.set(whose, whole.bytes);
      return { status: 204 };
    };
    const share = () => tell("sharedbufferreceived", { additionalData: { ligmaImages: now.number }, getBuffer: () => now.memory });
    const since = performance.now();
    await withWorker(
      answer,
      async (native) => {
        native.pushTo("/secret/");
        share();
        const keys = [...images.keys()].map((hash) => [askFor(native, hash), hash]);
        if (how.endsWith("shared again") || how.startsWith("other")) {
          while (told < 6) await wait(1);
          now = { number: 2, memory: how.startsWith("other") ? memories[1] : now.memory };
          share();
        }
        while (keys.some(([key]) => native.status(key).state === "pending") && performance.now() - since < 3000) await wait(5);
        for (const [key, hash] of keys) {
          is(native.status(key).state, "done", how);
          ok(came.has(key) && Buffer.compare(Buffer.from(came.get(key)), Buffer.from(images.get(hash))) === 0, `${how}: changed on its way`);
        }
      },
      pageCode.replace("ANSWERED_IN_MS = 5000", "ANSWERED_IN_MS = 200"),
    );
  }
});
await check("Show stats times what Figma's renderer draws, and doesn't wake the page while it draws nothing", async () => {
  const shown = async (count) => {
    let woken = 0;
    for (let i = 0; i < count; i++) {
      const due = page.frames.splice(0);
      woken += due.length;
      page.document.timeline.currentTime += 8;
      for (const callback of due) callback(page.document.timeline.currentTime);
      await wait(4);
    }
    return woken;
  };
  const stats = (0, eval)(statsCode);
  try {
    stats.tick({ active: "figma" });
    await shown(20);
    is(await shown(20), 0, "woken with nothing drawn");
    for (let i = 0; i < 5; i++) {
      new GPUQueue().submit([]);
      await shown(1);
    }
    await shown(3);
    is([stats.tick({ active: "figma" }).length, stats.tick({ active: "figma" }).length], [5, 0], "frames timed, and again");
  } finally {
    stats.remove();
  }
  new GPUQueue().submit([]);
  await shown(20);
  is(await shown(5), 0, "woken once it's gone");
});
// A page of Figma's with modules.rs's script and a bundler as Figma's, which
// has each module run as it's first asked for. `chunk` has made-up modules
// come, `looked` is how many times any's source has been read. `all` counts
// what each patch matches after it's done too, as in dev
const bundled = ({ all = false } = {}) => {
  const page = vm.createContext({ location: { hostname: "www.figma.com" }, document: { addEventListener() {} }, sessionStorage: { getItem: () => "1", removeItem() {} }, performance, setTimeout: () => 0 });
  vm.runInContext("window = top = this", page);
  vm.runInContext(modulesCode.replace("__LIGMA_COUNT_ALL__", all), page);
  return vm.runInContext(`(() => {
    const { toString } = Function.prototype;
    let looked = 0;
    Function.prototype.toString = function () { looked++; return toString.call(this); };
    const cache = {};
    const require = (id) => {
      if (cache[id]) return cache[id].exports;
      const module = (cache[id] = { exports: {} });
      require.m[id].call(module.exports, module, module.exports, require);
      return module.exports;
    };
    require.m = {};
    require.d = (exports, getters) => { for (const key in getters) Object.defineProperty(exports, key, { enumerable: true, get: getters[key] }); };
    return {
      modules: window.__ligmaModules,
      require,
      looked: () => looked,
      // The bundler's own push, once a first chunk has come: it takes the
      // chunk's modules, runs what's to run with it and only then passes it
      // on to the push there was before
      start: () => {
        const before = rspackChunk_figma_web_bundler.push.bind(rspackChunk_figma_web_bundler);
        rspackChunk_figma_web_bundler.push = (chunk) => {
          const [, modules, then] = chunk;
          Object.assign(require.m, modules);
          then?.(require);
          before(chunk);
        };
      },
      chunk: (code, then) => { const chunk = [["a chunk"], eval("(" + code + ")"), then]; rspackChunk_figma_web_bundler.push(chunk); return chunk[1]; },
    };
  })()`, page);
};
await check("each of Figma's modules is looked at as it's first run, and none that isn't", () => {
  const { modules, require, looked, start, chunk } = bundled();
  const loaded = [];
  modules.patch([
    { match: ["a needle", /needle \d/], source: (source) => source.replace("needle 1", "pin 1") },
    { match: ["a needle"], many: true, loaded: (exports) => loaded.push(exports.name) },
    { match: ["value of"], getter: (value) => `Ligma's ${value}` },
    { match: ["(a) [b]{c}$"], loaded: () => loaded.push("symbols") },
  ]);
  modules.take(["is taken"]);
  start();
  const others = Array.from({ length: 1000 }, (_, i) => `${i + 100}(e,t,n){t.id=${i + 100}}`).join();
  chunk(`{${others},
    1(e,t,n){t.name="a needle",t.others=[n(2).name,n(100).id]},
    2(e,t,n){t.name="a needle 1"},
    3(e,t,n){let a="value of Figma's";n.d(t,{it:()=>a})},
    4(e,t,n){e.exports={these:this===t,given:arguments.length,text:"is taken"}},
    5(e,t,n){throw new Error("Figma's own")},
    6(e,t,n){t.text="(a) [b]{c}$"},
    7(e,t,n){t.text="comes later"},
    8(e,t,n){t.text="never run, a needle 1"}}`);
  is(looked(), 0, "looked at as they came");
  is([require(1).name, [...require(1).others]], ["a needle", ["a pin 1", 100]], "run");
  is([loaded.splice(0), looked() <= 6], [["a pin 1", "a needle"], true], `patched, ${looked()} looks`);
  is([require(3).it, { ...require(4) }, modules.taken.get("is taken") === require(4)], ["Ligma's value of Figma's", { these: true, given: 3, text: "is taken" }, true], "an export and one taken");
  let error;
  try { require(5); } catch (thrown) { error = thrown.message; }
  require(6);
  is([error, loaded.splice(0)], ["Figma's own", ["symbols"]], "one that throws, and a text of symbols");
  // Run already and as it was, not run yet, and patched
  is([["t.id=100"], ["t.id=500"], ["value of"]].map((match) => modules.arrived(match)), [true, false, false], "too late for a patch");
  // One asked for once its module's there, though not run
  modules.patch([{ match: ["comes later"], source: (source) => source.replace("later", "in time") }]);
  is(require(7).text, "comes in time", "patched late");
  // Read as they'll run, not as what waits to look at them
  const seen = {};
  modules.look((source, id) => { seen[id] = source; }).now();
  is([seen[500], seen[8], seen[7].includes("in time")], ["500(e,t,n){t.id=500}", '8(e,t,n){t.text="never run, a needle 1"}', true], "read");
  is(modules.sourceOf(require.m[100]), "100(e,t,n){t.id=100}", "one's source");
});
await check("nothing of Ligma's is kept around a module that's run, however it came or went", () => {
  const { modules, require, start, chunk } = bundled();
  modules.patch([
    { match: ["a needle"], source: (source) => source.replace("a needle", "a pin") },
    { match: ["thrown once"], source: (source) => source.replace("thrown once", "thrown and patched once") },
    // Found by its last characters, which another before it has as well
    { match: ["sharedWithOthers("], source: (source) => source.replace("sharedWithOthers(", "itsOwn(") },
  ]);
  start();
  const first = chunk(`{1(e,t,n){t.text="a needle"},2(e,t,n){t.text="plain"},4(e,t,n){t.text="never run"},"named":(e,t,n)=>{t.text="by name"},
    3(e,t,n){if(!n.again)throw new Error("thrown once");t.text="run again"},
    5(e,t,n){t.text="notWithOthers(sharedWithOthers("}}`);
  const wrapped = (id, from = require.m) => "__ligmaFactory" in from[id];
  is([1, 2, 3, 4, 5, "named"].map((id) => wrapped(id)), Array(6).fill(true), "before");
  // With some of the same modules
  const second = chunk(`{1(e,t,n){t.text="a needle"},6(e,t,n){t.text="another"}}`);
  is([1, 2, 5, 6, "named"].map((id) => require(id).text), ["a pin", "plain", "notWithOthers(itsOwn(", "another", "by name"], "run");
  const errors = [];
  for (const again of [false, true]) {
    require.again = again;
    const module = { exports: {} };
    try { require.m[3](module, module.exports, require); } catch ({ message }) { errors.push(message); }
    errors.push(wrapped(3), module.exports.text ?? null);
  }
  is(errors, ["thrown and patched once", false, null, false, "run again"], "one that throws, and is run again");
  is([1, 2, 3, 5, 6, "named"].filter((id) => wrapped(id)), [], "still wrapped");
  is([wrapped(2, first), wrapped("named", first), wrapped(1, second), wrapped(6, second), wrapped(4), wrapped(4, first)], [false, false, false, false, true, true], "in their chunks, and one not run");
  is([modules.arrived(['"plain"']), modules.arrived(["never run"]), modules.arrived(["a pin"])], [true, false, true], "too late for a patch");
  is([modules.sourceOf(require.m[2]), modules.sourceOf(require.m[4])], ['2(e,t,n){t.text="plain"}', '4(e,t,n){t.text="never run"}'], "sources");
  modules.patch([{ match: ["never run"], source: (source) => source.replace("never", "now") }]);
  is(require(4).text, "now run", "patched as another was asked for after the rest were done");
});
await check("a module that's run as its chunk comes is known to have, and nothing's put around it again", () => {
  const { modules, require, start, chunk } = bundled();
  modules.patch([{ match: ["a needle"], source: (source) => source.replace("a needle", "a pin") }]);
  start();
  const own = chunk(`{1(e,t,n){t.text="the page's own"},2(e,t,n){t.text="a needle"},3(e,t,n){t.text="never run"}}`, (require) => [require(1), require(2)]);
  is([require(1).text, require(2).text], ["the page's own", "a pin"], "run");
  is([1, 2, 3].map((id) => modules.arrived([["the page's own"], ["a pin"], ["never run"]][id - 1])), [true, true, false], "too late for a patch");
  is([1, 2, 3].map((id) => "__ligmaFactory" in own[id]), [false, false, true], "still wrapped in their chunk");
});
await check("a module that a patch wrapped is still found by its source once it's run", () => {
  const { modules, require, start, chunk } = bundled();
  modules.patch([
    { match: ["value of"], getter: (value) => `Ligma's ${value}` },
    { match: ["rewritten"], source: (source) => source.replace("rewritten", "changed") },
    { match: ["rewritten"], loaded() {} },
    { match: ["rewritten"], loaded() {} },
  ]);
  modules.take(["is taken"]);
  start();
  const code = {
    1: `1(e,t,n){let a="value of Figma's";n.d(t,{it:()=>a})}`,
    2: '2(e,t,n){t.text="is taken"}',
    3: '3(e,t,n){t.text="rewritten"}',
    4: '4(e,t,n){t.text="plain"}',
  };
  chunk(`{${Object.values(code).join()}}`);
  const seen = () => {
    const found = {};
    modules.look((source, id) => { found[id] = source; }).now();
    return found;
  };
  is(seen(), code, "before they've run");
  is([1, 2, 3, 4].map((id) => require(id).it ?? require(id).text), ["Ligma's value of Figma's", "is taken", "changed", "plain"], "run");
  const found = seen();
  is([found[1], found[2], found[4]], [code[1], code[2], code[4]], "once they have");
  is(found[3].includes('t.text="changed"'), true, "one rewritten too, as it runs");
  is([["value of"], ["is taken"], ["plain"]].map((match) => modules.arrived(match)), [false, false, true], "too late for a patch");
});
await check("which module each patch took is known, and in dev whether another would have been", () => {
  for (const all of [false, true]) {
    const { modules, require, looked, start, chunk } = bundled({ all });
    modules.patch([
      { match: [/needle \d/, "a needle"], source: (source) => source.replace("a needle", "a pin") },
      { match: ["a thimble"], many: true, loaded() {} },
      { match: ["a button"], source: (source) => source.replace("changed since", "") },
      { match: ["never comes"], loaded() {} },
    ]);
    modules.take(["a needle"]);
    start();
    chunk(`{1(e,t,n){t.text="a needle 1"},2(e,t,n){t.text="a needle 2, a thimble"},3(e,t,n){t.text="a thimble"},4(e,t,n){t.text="a button"},5(e,t,n){t.text="a needle 5"}}`);
    is(modules.landed().map(({ matched }) => matched), [0, 0, 0, 0, 0], "before any's run");
    const texts = [1, 2, 3, 4].map((id) => require(id).text);
    is(texts, ["a pin 1", "a needle 2, a thimble", "a thimble", "a button"], "patched once");
    is(looked() <= 6, true, `${looked()} looks`);
    const twice = all ? 2 : 1;
    is(
      modules.landed(),
      [
        { patch: "a needle", matched: twice, took: ["1"] },
        { patch: "a thimble", matched: 2, took: ["2", "3"] },
        // Matched, but its code left as it was
        { patch: "a button", matched: 1, took: [] },
        { patch: "never comes", matched: 0, took: [] },
        { patch: "a needle", matched: twice, took: ["1"] },
      ],
      `landed, ${all ? "all" : "what's taken"} counted`,
    );
  }
});
await check("each of page_hook.js's patches has a text to look for its module by", () => {
  const without = patches.filter(({ match }) => !match.some((part) => typeof part === "string" && part.length > 5));
  is([without.length, patches.length > 15], [0, true], "without");
});
// Another tab's page with its own page_hook.js, `at` the start of it changed
// to stand for another version of Figma. What Ligma's sent, and what Figma's
// worker is
const anotherTab = async (run, { start = () => {}, ask = true, answer = 204 } = {}) => {
  const protos = [MessagePort, Worker, ImageBitmap, GPUDevice, GPUTexture, GPUQueue, GPUCommandEncoder, GPURenderPassEncoder, GPUComputePassEncoder, GPURenderBundleEncoder].map(({ prototype }) => [prototype, Object.getOwnPropertyDescriptors(prototype)]);
  const had = { fetch: page.fetch, requestAnimationFrame: page.requestAnimationFrame, _fullscreen_: page._fullscreen_, __ligmaNative: page.__ligmaNative, listeners: { ...listeners } };
  const { warn } = console;
  const tab = { posts: [], toWorker: [], asked: 0, warned: 0, answer };
  const run1 = (times = 1) => {
    for (let i = 0; i < times; i++) for (const callback of page.frames.splice(0)) callback((page.document.timeline.currentTime += 8));
  };
  tab.rendered = run1;
  for (const type in listeners) listeners[type] = [];
  delete page.__ligmaHook;
  delete page.INITIAL_OPTIONS;
  delete page.RenderWorkerCanvasCppBindings;
  MessagePort.prototype.postMessage = (message) => tab.toWorker.push(message);
  console.warn = () => tab.warned++;
  page._fullscreen_ = { getViewportInfo: () => info, updateViewportInfo(x, y, w, h, ox, oy, zoom, isZooming, isPanning) {}, onFrame() {} };
  page.fetch = async (url, { body } = {}) => {
    const key = String(url).split("/").pop();
    if (/^f\w+-\d+$/.test(key)) body = new Uint8Array(await body.arrayBuffer());
    tab.posts.push([key, body]);
    return { ok: true, status: tab.answer };
  };
  try {
    start(tab);
    (0, eval)(`(() => {\nconst findSchema = null;\n${hookCode}\n})();`);
    tab.hook = page.__ligmaHook;
    tab.port = new MessagePort();
    let id = 0;
    tab.post = async (method, params) => {
      tab.port.postMessage({ jsonrpc: "2.0", id: ++id, method, params });
      await wait(1);
      return tab.port.answers?.find((answer) => answer.id === id)?.result;
    };
    tab.send = (frame, method = "sendCanvasFrameToRenderWorker") => tab.post(method, { frame });
    tab.frames = () => tab.posts.filter(([key]) => /^f\w+-\d+$/.test(key)).map(([, body]) => JSON.parse(Buffer.from(body.subarray(4, 4 + new DataView(body.buffer).getUint32(0, true)))));
    // As Ligma does: asks for frames once there's one, and draws them
    if (ask) {
      await tab.send(frame({ updateMode: 0 }));
      tab.hook.push("/other/");
      is(tab.hook.replace(true), true, "drawn by Ligma");
      await tab.send(frame({ updateMode: 0 }));
      is(tab.frames().length, 1, "frames Ligma got");
    }
    return await run(tab);
  } finally {
    byId.delete("ligma-native-under");
    console.warn = warn;
    for (const [prototype, properties] of protos) Object.defineProperties(prototype, properties);
    delete page.INITIAL_OPTIONS;
    delete page.RenderWorkerCanvasCppBindings;
    for (const type in listeners) delete listeners[type];
    Object.assign(listeners, had.listeners);
    delete had.listeners;
    Object.assign(page, had, { __ligmaHook: hook });
  }
};
// Figma's renderer draws the tab, all of it asked for, and Ligma's told once
const handedBack = async ({ hook, posts, toWorker, warned, send }, what) => {
  is([typeof hook.error, hook.replacing, hook.toWorker, hook.pushTo, hook.ready()], ["string", false, true, null, false], `${what}: how it's left`);
  is([byId.has("ligma-native-under"), posts.filter(([key]) => key === "failed").length, warned], [false, 1, 1], `${what}: canvas left hidden, times Ligma's told, and warnings`);
  const before = toWorker.length;
  const whole = frame({ updateMode: 0 });
  await send(whole);
  is([toWorker.length - before, toWorker.at(-1).params.frame === whole], [1, true], `${what}: the whole scene to Figma's worker`);
  is([hook.push("/other/"), hook.replace(true), hook.rest(), hook.toWorker], [false, false, true, true], `${what}: asked for again`);
};
await check("frames that aren't as expected have Figma's renderer draw the tab again, from the first or later", async () => {
  const odd = {
    "no scene": { renderTreeForest: undefined },
    "a scene of something else": { renderTreeForest: [new Float32Array(3)] },
    "no layers": { renderLayers: undefined },
    "layers of something else": { renderLayers: [] },
    "no kind": { updateMode: "whole" },
  };
  for (const [what, more] of Object.entries(odd)) {
    await anotherTab(async (tab) => {
      const one = frame(more);
      await tab.send(one);
      is(tab.toWorker.at(-1)?.params.frame === one, true, `${what}: left with Figma's worker`);
      await handedBack(tab, what);
    });
    // Of a version of Figma where all of them are
    await anotherTab(
      async ({ send, hook, toWorker }) => {
        for (let i = 0; i < 3; i++) await send(frame(more));
        is([toWorker.length, hook.toWorker, hook.ready(), hook.skipped.size], [3, true, false, 0], `${what}, from the first`);
      },
      { ask: false },
    );
  }
  await anotherTab(async ({ post, hook, toWorker }) => {
    await post("sendCanvasFrameToRenderWorker");
    is([toWorker.length, hook.toWorker], [1, true], "with nothing at all");
  });
});
await check("frames sent by another name, or none, leave Figma's worker all it's sent", async () => {
  await anotherTab(
    async ({ send, hook, toWorker }) => {
      await send(frame({ updateMode: 0 }), "sendFrame");
      is([toWorker.length, hook.toWorker], [1, true], "by another name");
    },
    { ask: false },
  );
  const { setTimeout } = page;
  let due = null;
  page.setTimeout = (run, ms, ...rest) => (ms === 30000 ? ((due = run), 0) : setTimeout(run, ms, ...rest));
  try {
    await anotherTab(
      async ({ post, hook, toWorker }) => {
        // One of its fonts isn't as expected either
        await post("init", { fonts: [null, { family: 1 }, { family: "Inter" }] });
        is([toWorker.length, hook.toWorker, hook.error], [1, false, null], "as its worker starts");
        page.document.hidden = true;
        due();
        is(hook.toWorker, false, "none come while it's hidden");
        page.document.hidden = false;
        due();
        is([hook.toWorker, hook.error], [true, null], "none come");
        is(await post("getCanvasPresentedSceneGeneration"), undefined, "Ligma's answer for Figma's worker");
      },
      { ask: false },
    );
  } finally {
    Object.assign(page, { setTimeout });
    page.document.hidden = false;
  }
});
// A tab with idle_worker.js, whose worker answers as Figma's does: it does
// nothing about most of what it's sent till it's set up, and throws if it's
// told to start before. `steps` is what it was sent, by name
const idleTab = (run, { backend = "webgpu", refuses = false, manager = true, ...how } = {}) => {
  const steps = [];
  let restarts = 0;
  return anotherTab(
    async (tab) => {
      const { post, hook } = tab;
      if (manager) hook.canvasWorker = { recoverFromCanvasFrameError: () => restarts++ };
      await post("probeCapabilities", { role: "canvas" });
      // Figma waits for its answer
      await wait(10);
      const [told, started] = [await post("init", { workerRole: "canvas", fonts: [], canvas: "the canvas" }), await post("start", {})];
      return run({ ...tab, steps, told, started, restarts: () => restarts });
    },
    {
      ask: false,
      ...how,
      start: (tab) => {
        let setUp = false;
        page.MessagePort.prototype.postMessage = function (message, move) {
          const { method, id, params } = message;
          steps.push(method);
          tab.toWorker.push(message);
          const reply = (result) => setTimeout(() => this.dispatchEvent({ data: { jsonrpc: "2.0", id, ...result } }), 3);
          if (method === "probeCapabilities") reply({ result: { supported: true, backend } });
          else if (method === "init" && refuses) reply({ error: { code: 0, message: "no memory" } });
          else if (method === "init") reply({ result: { id: "initialized", usingWebGPU: backend === "webgpu", moved: move } }), setTimeout(() => (setUp = true), 2);
          else if (method === "start") reply(setUp ? { result: { id: "started" } } : { error: { code: 0, message: "not set up" } });
          else if (id != null) reply({ result: { from: "Figma's worker", params } });
        };
        (0, eval)(idleCode);
      },
    },
  );
};
await check("Figma's worker isn't set up while Ligma draws, and is before anything it has to do", async () => {
  for (const backend of ["webgpu", "webgl"])
    await idleTab(async ({ steps, told, started, post, port, hook }) => {
      is([told, started], [{ id: "initialized", usingWebGPU: backend === "webgpu" }, { id: "started" }], "what Figma's told");
      const quiet = [
        ["setColorProfiles", { canvasColorProfile: 1 }],
        ["canvasResize", { width: 1 }],
        ["setPageBackgrounded", { backgrounded: true }],
        ["canvasResize", { width: 2 }],
        ["forwardCustomEffectRuntimeRPC", { method: "reloadEffectIfChanged", codeComponentId: "1:2" }],
        ["sendFrameActionsToRenderWorker", { frameNumber: 1 }],
        ["flushRenderWorkerHudSamples", {}],
      ];
      for (const [method, params] of quiet) is(await post(method, params), {}, method);
      // Sent with no id, as it's not to be answered
      const answers = port.answers.length;
      for (const at of [1, 2]) port.postMessage({ jsonrpc: "2.0", method: "forwardCustomEffectRuntimeRPC", params: { method: "updateFrameState", frameState: { at } } });
      await post("getMemoryMetrics", {});
      is([port.answers.length - answers, !!port.answers.at(-1).error], [1, true], "nothing to say of its memory, and no more said");
      is([steps, hook.idleWorker.held, hook.idleWorker.woken], [["probeCapabilities"], 1, 0], "what it was sent");
      // An export, with what's sent as it's set up
      const sent = ["beginExportTreeAssembly", "canvasResize", "commitExportTreeAssembly"].map((method, i) => post(method, { width: 3 + i }));
      await Promise.all(sent);
      await wait(20);
      is(steps.slice(1), ["init", "start", "setColorProfiles", "setPageBackgrounded", "canvasResize", "forwardCustomEffectRuntimeRPC", "beginExportTreeAssembly", "canvasResize", "commitExportTreeAssembly"], "what it was sent then");
      is([hook.idleWorker.woken, hook.idleWorker.by, hook.idleWorker.failed], [1, "beginExportTreeAssembly", null], "why");
      is(port.answers.slice(-3).map(({ result }) => [result.from, result.params.width]), [["Figma's worker", 3], ["Figma's worker", 4], ["Figma's worker", 5]], "its answers");
      is((await post("setPageBackgrounded", { backgrounded: false }), steps.at(-1)), "setPageBackgrounded", "from then on");
    }, { backend });
});
await check("Figma's worker is set up as it's to draw again, and gets the whole scene after", () =>
  idleTab(async ({ steps, toWorker, send, hook }) => {
    await send(frame({ updateMode: 0 }));
    hook.push("/other/");
    is(hook.replace(true), true, "drawn by Ligma");
    await send(frame());
    is(steps, ["probeCapabilities"], "while Ligma draws");
    hook.push(null);
    hook.replace(false);
    const whole = frame({ updateMode: 0 });
    await send(whole);
    await wait(20);
    is([steps.slice(1), toWorker.at(-1).params.frame === whole], [["init", "start", "sendCanvasFrameToRenderWorker"], true], "handed back");
  }));
await check("Figma's worker is set up as ever where it's for exports, Ligma's given up, or it isn't as expected", async () => {
  await idleTab(async ({ steps, post, hook }) => {
    is(steps, ["probeCapabilities", "init", "start"], "with no way to start it again");
    is(hook.idleWorker, undefined, "counted");
    await post("setPageBackgrounded", {});
    is(steps.length, 4, "sent on");
  }, { manager: false });
  await idleTab(async ({ steps, post, hook }) => {
    hook.canvasWorker = { recoverFromCanvasFrameError() {} };
    const { length } = steps;
    page.MessagePort.prototype.postMessage.call(new MessagePort(), { id: 90, method: "init", params: { workerRole: "canvas" } });
    is(steps.length, length + 1, "one that never said what it can do");
    const other = new MessagePort();
    other.postMessage({ id: 91, method: "probeCapabilities", params: { role: "export" } });
    await wait(5);
    other.postMessage({ id: 92, method: "init", params: { workerRole: "export" } });
    is(steps.slice(-2), ["probeCapabilities", "init"], "the one for exports");
    await post("start", {});
  });
  // Set up in vain: Figma starts it again, once, and nothing's left waiting here
  await idleTab(async ({ steps, post, restarts, hook }) => {
    await post("convertToBitmapFromRenderTree", {});
    await wait(20);
    is([restarts(), hook.idleWorker.failed, steps.at(-1)], [1, "no memory", "init"], "told to start again");
    await post("setPageBackgrounded", {});
    is(steps.at(-1), "setPageBackgrounded", "kept no longer");
  }, { refuses: true });
});
await check("a frame that can't be handed over has the whole scene sent, and Figma's renderer draws if none can for a second", async () => {
  // By the test's own clock, as a computer busy with others takes any time
  const began = performance.now();
  let later = 0;
  performance.now = () => began + later;
  const failing = (tab, how) => async (more) => {
    if (how === "on its way") tab.answer = 500;
    // Read as it's made, not copied by the test
    const one = frame(more);
    if (how !== "on its way") Object.defineProperty(one, "canvasToPixels", { get() { throw new Error("changed"); }, enumerable: true });
    const result = await tab.send(one);
    await wait(2);
    tab.answer = 204;
    return result;
  };
  try {
    for (const how of ["in making it", "on its way"]) {
      await anotherTab(async (tab) => {
        const { hook, send, frames } = tab;
        const fail = failing(tab, how);
        // Figma, told a frame wasn't taken, sends the whole scene
        for (const updateMode of [1, 0]) {
          let { frameApplied } = await fail({ updateMode });
          is([hook.error, hook.replacing], [null, true], `${how}: after one`);
          if (frameApplied) ({ frameApplied } = await send(frame()));
          is(frameApplied, false, `${how}: whether it's asked for`);
          await send(frame({ updateMode: 0 }));
          is([hook.wantFull, frames().at(-1).mode], [false, 0], `${how}: the whole scene`);
        }
        for (let i = 0; i < 6; i++) await fail();
        is(hook.error, null, `${how}: after a few in a moment`);
        // One, none for long, as while another tab's shown, and two at once
        await send(frame({ updateMode: 0 }));
        await fail();
        later += 60000;
        for (let i = 0; i < 2; i++) await fail();
        is([hook.error, hook.replacing], [null, true], `${how}: after two in a moment, and one long before`);
        // On and on, as many as come in a second
        for (let i = 0; i < 3; i++) {
          is(hook.error, null, `${how}: ${i} in half a second`);
          later += 170;
          await fail();
        }
        await handedBack(tab, how);
      });
      // Each a while in coming, as in a big file
      await anotherTab(async (tab) => {
        for (let i = 0; i < 3; i++) {
          is(tab.hook.error, null, `${how}: ${i} far apart`);
          later += 4000;
          await failing(tab, how)();
        }
        await handedBack(tab, `${how}, far apart`);
      });
    }
  } finally {
    delete performance.now;
  }
});
await check("with Figma's app, its bindings or its settings gone or changed, frames still come as they are", async () => {
  const changed = {
    "no app": () => delete page._fullscreen_,
    "an app without its view": () => (page._fullscreen_ = {}),
    "a view of something else": () => (page._fullscreen_.getViewportInfo = () => ({ left: 0, top: 0, zoom: 1 })),
    "a view that can't be read": () => (page._fullscreen_.getViewportInfo = () => { throw new Error("changed"); }),
    "an app that can't be changed": () => Object.freeze(page._fullscreen_),
    "no settings": () => (page.__ligmaNative = { settings() { throw new Error("changed"); }, guides() { throw new Error("changed"); } }),
    "nothing of page.js": () => delete page.__ligmaNative,
    "bindings that fail": () => (page.RenderWorkerCanvasCppBindings = { requestFullFrameAfterTransportFailure() { throw new Error("changed"); } }),
  };
  for (const [what, start] of Object.entries(changed)) {
    await anotherTab(async (tab) => {
      const { hook, send, frames, rendered } = tab;
      start();
      hook.resync();
      const first = await send(frame());
      // Not one it asks for again from bindings it hasn't
      is(first.frameApplied, false, `${what}: a frame turned down for the whole scene`);
      await send(frame({ updateMode: 0 }));
      for (let i = 0; i < 5; i++) await send(frame()), rendered(2);
      is([hook.error, frames().length, frames().map(({ seq }) => seq).join()], [null, 8, "1,2,3,4,5,6,7,8"], what);
    });
  }
  let asked = 0;
  await anotherTab(async ({ hook, send }) => {
    page.RenderWorkerCanvasCppBindings = { requestFullFrameAfterTransportFailure: () => asked++ };
    hook.resync();
    is([asked, (await send(frame())).frameApplied], [1, true], "as Figma is, it's asked for the whole scene and no frame's turned down");
  });
});
await check("frames that come twice, out of order or of 60 MB get to Ligma as they came", async () => {
  await anotherTab(async ({ send, frames, hook, posts }) => {
    const [one, two] = [frame(), frame()];
    for (const each of [two, one, one, two]) is((await send(each)).frameApplied, true, "taken");
    is([frames().length, hook.error], [5, null], "all of them");
    const whole = frame({ updateMode: 0, renderTreeForest: Array.from({ length: 60 }, () => new Uint8Array(1 << 20)) });
    is((await send(whole)).frameApplied, true, "a large one");
    is([frames().at(-1).mode, posts.at(-1)[1].length > 60 << 20, hook.error], [0, true, null], "as it came");
  });
});
await check("a frame Ligma takes leaves the page none of what it's posted with, as one posted does", async () => {
  await anotherTab(async ({ port, frames, posts, hook, toWorker }) => {
    const post = async (each, as = (list) => list) => {
      let closed = 0;
      const list = [...each.renderTreeForest.map(({ buffer }) => buffer), each.uiCommands.buffer, { close: () => closed++ }];
      port.postMessage({ jsonrpc: "2.0", id: 0, method: "sendCanvasFrameToRenderWorker", params: { frame: each } }, as(list));
      await wait(20);
      return [list.slice(0, -1).map(({ byteLength }) => byteLength), closed];
    };
    const large = (more) => frame({ renderTreeForest: [new Uint8Array(40).fill(1), new Uint8Array(2 << 20).fill(2)], ...more });
    is(await post(large()), [[0, 0, 0], 1], "as a request");
    const [, body] = posts.at(-1);
    is([body.at(-1801), body.at(-1), frames().length, body.length > 2 << 20], [2, 3, 2, true], "all of it to Ligma");
    is(await post(large(), (transfer) => ({ transfer })), [[0, 0, 0], 1], "by another way to say what");
    const buffer = new ArrayBuffer(64 + (4 << 20));
    tell("sharedbufferreceived", { additionalData: { ligmaFrames: true }, getBuffer: () => buffer });
    is([await post(large()), hook.ringed], [[[0, 0, 0], 1], 1], "through the memory shared with Ligma");
    is(new Uint8Array(buffer).filter((byte) => byte === 2).length >= 2 << 20, true, "all of it there too");
    hook.replace(false);
    const before = toWorker.length;
    is([await post(large({ updateMode: 0 })), toWorker.length - before, hook.error], [[[40, 2 << 20, 1800], 0], 1, null], "left to Figma's worker as it is");
  });
});
await check("a page left with 100,000 nodes keeps nothing of the list of them", async () => {
  await anotherTab(async ({ port, hook }) => {
    const buffer = new ArrayBuffer(64 + (8 << 20));
    tell("sharedbufferreceived", { additionalData: { ligmaFrames: true }, getBuffer: () => buffer });
    const send = (more) => port.postMessage({ jsonrpc: "2.0", id: 0, method: "sendCanvasFrameToRenderWorker", params: { frame: frame(more) } });
    const held = async () => {
      // What the checks before left goes with it
      for (let i = 0; i < 3; i++) await wait(20), gc();
      return process.memoryUsage().arrayBuffers / 1e6;
    };
    send();
    const before = await held();
    const releasedNodeIds = Array.from({ length: 100000 }, (_, i) => 1000000 + i);
    send({ releasedNodeIds });
    const body = new Uint8Array(buffer, 64, new Float64Array(buffer, 0, 1)[0]);
    ok(Buffer.from(body.buffer, body.byteOffset, body.length).includes("1099999]"), "all of them to Ligma");
    const kept = (await held()) - before;
    ok(kept < 1, `${kept.toFixed(1)} MB kept`);
    is(hook.error, null, "gone wrong");
  });
});
await check("memory the browser takes back has frames come as requests", async () => {
  await anotherTab(async ({ send, frames, hook, rendered }) => {
    const buffer = new ArrayBuffer(65536 + 64);
    tell("sharedbufferreceived", { additionalData: { ligmaFrames: true }, getBuffer: () => buffer });
    await send(frame());
    is([frames().length, new Float64Array(buffer, 0, 1)[0] > 0], [1, true], "through the memory");
    structuredClone(buffer, { transfer: [buffer] });
    rendered(3);
    await send(frame());
    is([frames().length, hook.error], [2, null], "as a request");
  });
});
await check("which nodes are animated is worked out as the scene or page changes, and else only between frames with the view still", () => anotherTab(async (tab) => {
  // As Figma's is, `hasAnimatedCustomEffectOrDescendant` in it
  const patch = patches.findLast(({ match }) => match.includes("getPlaybackNodes(){"));
  const Manager = (0, eval)(`(${patch.source("class { _codeComponents = new Map(); getPlaybackNodes(){ return this.walk() } }")})`);
  let [walks, animated, inFrame, walkedInFrame, resized] = [0, ["1:1"], false, 0, 0];
  const manager = Object.assign(new Manager(), { walk: () => (walks++, inFrame && walkedInFrame++, animated.map((guid) => ({ guid }))) });
  const { now } = performance;
  let later = 0;
  performance.now = () => now.call(performance) + later;
  const { dispatchEvent } = page;
  page.dispatchEvent = ({ type }) => (type === "resize" && resized++, true);
  const idle = [];
  page.requestIdleCallback = (run) => idle.push(run);
  const root = { canvasRootNodeId: 7 };
  // One of the page's frames, in which Figma asks a few times
  const drawn = (more) => {
    inFrame = true;
    let nodes;
    for (let i = 0; i < 4; i++) nodes = manager.getPlaybackNodes();
    inFrame = false;
    tab.port.postMessage({ jsonrpc: "2.0", id: 0, method: "sendCanvasFrameToRenderWorker", params: { frame: frame({ ...root, ...more }) } });
    return nodes.map(({ guid }) => guid).join();
  };
  const walked = async (run) => {
    const before = walks;
    await run();
    return walks - before;
  };
  try {
    drawn();
    is(await walked(() => drawn()), 0, "again for nothing");
    // A pan of 5 s at 125 frames a second
    walkedInFrame = 0;
    for (let i = 0; i < 625; i++) {
      later += 8;
      drawn({ canvasToPixels: { scale: 0.5, offset: { x: i, y: 0 } } });
      await null;
    }
    is([walkedInFrame, idle.length], [0, 0], "in a pan's frames, and between them");
    animated = ["1:1", "1:2"];
    await wait(250);
    is(idle.length, 1, "looks as it's still");
    is(await walked(() => idle.pop()()), 1, "as the page is idle");
    is([resized, drawn()], [1, "1:1,1:2"], "drawn again as there's another, with it");
    is(await walked(() => wait(300)), 0, "at rest after");
    is(idle.length, 0, "looks at rest");
    // An edit, another page, and an effect whose code's come
    drawn({ renderTreeForest: new Uint8Array(17) });
    is(await walked(() => drawn()), 1, "after an edit");
    root.canvasRootNodeId = 8;
    drawn();
    is(await walked(() => drawn()), 1, "after another page is shown");
    manager._codeComponents.set("an effect", {});
    is(await walked(() => drawn()), 1, "after an effect's code has come");
    // A drag doesn't, but for its end
    tab.hook.panels.dragging = true;
    drawn({ renderTreeForest: new Uint8Array(17) });
    is(await walked(() => drawn()), 0, "in a drag");
    tab.hook.panels.dragging = false;
    // One gone, as with its file
    manager.walk = () => { throw new Error("gone"); };
    later += 1100;
    drawn();
    await wait(250);
    idle.pop()();
  } finally {
    delete performance.now;
    delete page.requestIdleCallback;
    page.dispatchEvent = dispatchEvent;
  }
}));
await check("components that read a context are told of its changes, and not held once they're off the page", () => {
  const contexts = page.__ligmaContexts;
  const context = {};
  const provider = { tag: 10, type: { _context: context } };
  const component = () => ({ tag: 0, lanes: 0, return: provider, alternate: null, dependencies: { lanes: 0, firstContext: { context, next: null } } });
  const [kept, other] = [component(), component()];
  contexts.begin(provider, context);
  for (let i = 0; i < 600; i++) contexts.step({ tag: 0 });
  contexts.found(kept);
  contexts.finish();
  const idle = [];
  page.requestIdleCallback = (run) => idle.push(run);
  try {
    const readers = context.__ligmaReaders;
    let most = 0;
    for (let i = 0; i < 50000; i++) {
      const gone = component();
      readers.add(gone);
      most = Math.max(most, readers.size);
      // As React leaves them
      gone.return = gone.dependencies = null;
      if (i % 1000 === 999) idle.splice(0).forEach((run) => run());
    }
    // One that reads nothing for now, and one being made again
    const [empty, remade] = [component(), Object.assign(component(), { return: null, dependencies: null, alternate: kept })];
    empty.dependencies = null;
    for (const reader of [other, empty, remade]) readers.add(reader);
    while (!idle.length) readers.add({ return: null, dependencies: null, alternate: null });
    is([idle.length, readers.size > 4000], [1, true], "asked for once, and nothing gone as they're added");
    idle.pop()();
    is([most <= 6000, readers.size, readers.has(empty), readers.has(remade)], [true, 4, true, true], "held");
    const scheduled = [];
    is([contexts.tell(provider, context, 4, (at) => scheduled.push(at)), kept.lanes, other.lanes, scheduled.length], [true, 4, 4, 2], "told");
  } finally {
    delete page.requestIdleCallback;
  }
});
// What each frame costs the page by what's going on, with layout guides shown,
// as they are at first: reads of Figma's plugin API and the layers it makes for
// them, both slow, searches and layouts, bytes copied and made, and time.
// Counted as at 125 frames a second, but for the last two
const costs = [];
const cost = async (name, count, { selected = 0, dragging = false, each, first = () => {} }) => {
  let [reads, made, copied] = [0, 0, 0];
  const read = (object, values) => {
    for (const key in values) Object.defineProperty(object, key, { configurable: true, enumerable: true, get: () => (reads++, values[key]) });
    return object;
  };
  const grid = { pattern: "GRID", visible: true, sectionSize: 10, color: { r: 1, g: 0, b: 0, a: 0.1 } };
  const current = read({}, { id: `0:${costs.length + 5}`, children: [] });
  const layers = Array.from({ length: 1000 }, (_, i) => {
    const at = [(i % 40) * 120, Math.floor(i / 40) * 120];
    scene.set(`9:${i}`, { type: "FRAME", reversedChildrenGuids: [] });
    return read({ parent: current, children: [] }, { id: `9:${i}`, type: "FRAME", visible: true, width: 100, height: 100, absoluteTransform: [[1, 0, at[0]], [0, 1, at[1]]], layoutGrids: i % 5 ? [] : [grid] });
  });
  read(current, { children: layers });
  scene.set(`0:${costs.length + 5}`, { type: "PAGE", reversedChildrenGuids: layers.map((_, i) => `9:${i}`).reverse() });
  Object.defineProperty(current, "selection", { get: () => (reads++, (made += selected), layers.slice(0, selected)) });
  const viewport = read({}, { zoom: 0.5, bounds: { x: 0, y: 0, width: 100, height: 100 } });
  page.figma = read({ getNodeById: (id) => (made++, layers[id.split(":")[1]] ?? null) }, { currentPage: current, viewport });
  shown.guides = true;
  const sent = Array.from({ length: count }, (_, i) => frame({ canvasRootNodeId: 7, ...each(i) }));
  const run = (some, clock = () => {}) => {
    for (const one of some) {
      clock();
      const time = (page.document.timeline.currentTime += 8);
      first();
      tell("pointermove", { timeStamp: performance.now(), target: page.document.body, buttons: dragging ? 1 : 0 });
      requestAnimationFrame(() => (page._fullscreen_.onFrame(), send(one)));
      for (let i = 0; i < 4; i++) requestAnimationFrame(() => {});
      for (const callback of page.frames.splice(0)) callback(time);
      positions[1] = positions[0];
      port.answers = [];
    }
  };
  // The page's layers found, and all of it run a few times
  run(sent.slice(0, 1));
  await wait(150);
  hook.panels.dragging = dragging;
  for (let i = 0; i < 10; i++) run(sent.slice(0, count / 10));
  await wait(250);
  const { set } = Uint8Array.prototype;
  const before = { ...counts };
  [reads, made] = [0, 0];
  Object.defineProperty(Uint8Array.prototype, "set", { configurable: true, value(from, at) { return (copied += from.length), set.call(this, from, at); } });
  const { now } = performance;
  let at = now.call(performance);
  performance.now = () => at;
  run(sent, () => (at += 8));
  delete performance.now;
  delete Uint8Array.prototype.set;
  const counted = { reads, made, searches: counts.queries - before.queries, layouts: counts.layouts - before.layouts, copied: copied / 1024 };
  gc();
  const from = process.memoryUsage().heapUsed;
  const since = performance.now();
  run(sent);
  const took = performance.now() - since;
  const garbage = process.memoryUsage().heapUsed - from;
  hook.panels.dragging = false;
  shown.guides = false;
  await wait(120);
  for (const key in counted) counted[key] /= count;
  costs.push([name, { ...counted, "KB made": garbage / 1024 / count, µs: (took * 1000) / count }]);
  return counted;
};
const COUNT = 400;
const moves = (i) => ({ canvasToPixels: { scale: 0.5, offset: { x: -(i % 200), y: 0 } } });
const still = { canvasToPixels: { scale: 0.5, offset: { x: 0, y: 0 } } };
const edit = (bytes) => ({ ...still, renderTreeForest: [new Uint8Array(bytes)] });
const pan = await cost("pan", COUNT, { each: moves });
await cost("zoom", COUNT, { each: (i) => ({ canvasToPixels: { scale: 0.5 + (i % 100) / 1000, offset: { x: 0, y: 0 } } }) });
await cost("drag of a layer", COUNT, { selected: 1, dragging: true, each: () => edit(400) });
const lot = await cost("drag of 500", COUNT, { selected: 500, dragging: true, each: () => edit(40_000) });
await cost("typing", COUNT, { selected: 1, each: () => edit(3000) });
await cost("a frame of what's as it was", COUNT, { each: () => still });
await cost("opening a big page", COUNT, { each: (i) => ({ ...edit(200_000), updateMode: i ? 1 : 0 }) });
const show = (visibilityState) => {
  Object.assign(page.document, { hidden: visibilityState === "hidden", visibilityState });
  tell("visibilitychange");
};
await cost("switching to the tab", COUNT, { first: () => (show("hidden"), show("visible"), tell("resize")), each: () => still });
await check("nothing's asked of the plugin API as only the view moves, but for guides of a page shown since", async () => {
  ok(pan.reads < 0.1 && !pan.made, `${pan.reads} read a frame, ${pan.made} made`);
  const told = (more) => (send(frame({ ...still, ...more })), taken().header.guides);
  const pageOf = (id, sectionSize) => {
    const grid = { pattern: "GRID", visible: true, sectionSize, color: { r: 1, g: 0, b: 0, a: 0.1 } };
    const node = { id: `${id}:1`, type: "FRAME", visible: true, width: 10, height: 10, absoluteTransform: [[1, 0, 0], [0, 1, 0]], layoutGrids: [grid], children: [] };
    scene.set(node.id, { type: "FRAME", reversedChildrenGuids: [] });
    scene.set(id, { type: "PAGE", reversedChildrenGuids: [node.id] });
    return { page: { id, selection: [], children: [node] }, node };
  };
  const [one, other] = [pageOf("20:0", 20), pageOf("21:0", 30)];
  const show = ({ page: currentPage }) => (page.figma = { currentPage, viewport: { zoom: 0.5, bounds: { x: 0, y: 0, width: 100, height: 100 } }, getNodeById: (id) => [one, other].find(({ node }) => node.id === id)?.node ?? null });
  shown.guides = true;
  show(one);
  told({ updateMode: 0 });
  await wait(200);
  const first = told({ updateMode: 0 });
  // Its nodes known to Figma's worker, so nothing's sent but another root
  show(other);
  told({ canvasRootNodeId: 8 });
  await wait(200);
  const second = told({});
  shown.guides = false;
  is([first, second].map((guides) => guides?.map(({ grids }) => grids[0].size)), [[20], [30]], "sizes of those shown");
});
await check("a drag of 500 doesn't have Figma make them all each frame, and copies' guides are in the frame they come with", async () => {
  ok(lot.made < 60, `${lot.made} made a frame`);
  const at = (x, id, layoutGrids) => ({ id, type: "FRAME", visible: true, width: 10, height: 10, absoluteTransform: [[1, 0, x], [0, 1, 0]], layoutGrids, children: [] });
  const grid = { pattern: "GRID", visible: true, sectionSize: 7, color: { r: 1, g: 0, b: 0, a: 0.1 } };
  let selection = Array.from({ length: 30 }, (_, i) => at(i * 20, `22:${i + 1}`, []));
  scene.set("22:0", { type: "PAGE", reversedChildrenGuids: [] });
  let asked = 0;
  page.figma = { currentPage: { id: "22:0", children: [], get selection() { return asked++, selection; } }, viewport: { zoom: 0.5, bounds: { x: 0, y: 0, width: 100, height: 100 } }, getNodeById: () => null };
  shown.guides = true;
  const move = () => (send(frame(edit(4000))), taken().header.guides);
  tell("pointerdown", { button: 0, target: page.document.body });
  for (let i = 0; i < 20; i++) move();
  ok(asked <= 3, `asked ${asked} times in 20 frames`);
  // Alt pressed as they're dragged has Figma drag copies of them instead
  selection = Array.from({ length: 30 }, (_, i) => at(i * 20, `23:${i + 1}`, i ? [] : [grid]));
  tell("keydown", { key: "Alt" });
  const copies = move();
  shown.guides = false;
  send(frame());
  taken();
  is(copies?.map(({ grids }) => grids[0].size), [7], "sizes of the copies'");
});
await check("guides of many frames are read a little at a time between frames, all of them as they are", async () => {
  // As slow as Figma's, some 20 us a frame
  const slow = (values) => {
    const node = { ...values };
    Object.defineProperty(node, "absoluteTransform", {
      get: () => {
        const since = performance.now();
        while (performance.now() - since < 0.02);
        inOne++;
        return [[1, 0, values.x + moved], [0, 1, 0]];
      },
    });
    return node;
  };
  let moved = 0;
  let inOne = 0;
  const grid = { pattern: "GRID", visible: true, sectionSize: 7, color: { r: 1, g: 0, b: 0, a: 0.1 } };
  const children = Array.from({ length: 1500 }, (_, i) => slow({ id: `24:${i + 1}`, type: "FRAME", visible: true, width: 1, height: 1, x: i, layoutGrids: [grid], children: [] }));
  for (const { id } of children) scene.set(id, { type: "FRAME", reversedChildrenGuids: [] });
  scene.set("24:0", { type: "PAGE", reversedChildrenGuids: children.map(({ id }) => id).reverse() });
  page.figma = { currentPage: { id: "24:0", children, selection: [] }, viewport: { zoom: 0.5, bounds: { x: 0, y: 0, width: 100, height: 100 } }, getNodeById: (id) => children[id.split(":")[1] - 1] ?? null };
  shown.guides = true;
  const from = () => {
    send(frame(still));
    return taken().header.guides?.map(({ frame: [x] }) => x);
  };
  send(frame({ ...still, updateMode: 0 }));
  taken();
  await wait(500);
  from();
  moved = 4000;
  send(frame(edit(4000)));
  taken();
  // How many are read at most without a breath for the page
  let most = 0;
  let all;
  for (const until = performance.now() + 600; performance.now() < until; ) {
    inOne = 0;
    await new Promise((resolve) => setImmediate(resolve));
    most = Math.max(most, inOne);
    all ??= from();
  }
  shown.guides = false;
  send(frame());
  taken();
  is([all?.length, all?.filter((x) => x < 4000).length], [1500, 0], "those read, and those as they were");
  ok(most < 300, `${most} read at once`);
  return `${most} at once`;
});
await check("no frames are handed over once Ligma's given up, by what it has every tab run", async () => {
  const [, script] = /eval\("(window\.__ligmaHook[^"]*push\(null\))"\)/.exec(read(path.join(from, "run.rs")));
  send(frame());
  ok(taken().header, "none before");
  const passed = counts["passed on"] ?? 0;
  (0, eval)(script);
  send(frame());
  is([taken().header, counts["passed on"] ?? 0, hook.pushTo], [null, passed + 1, null], "after");
  // Nor is the page woken each frame, for as long as it's shown
  page.figma = { currentPage: { id: "0:1", selection: [] }, viewport: { zoom: 1, bounds: { x: 0, y: 0, width: 100, height: 100 } } };
  let woken = 0;
  for (let i = 0; i < 20; i++) {
    const due = page.frames.splice(0);
    woken += due.length;
    for (const callback of due) callback((page.document.timeline.currentTime += 8));
    await wait(2);
  }
  ok(woken < 5, `woken for ${woken} of 20 frames`);
  // A tab it never had anything of
  delete window.__ligmaHook;
  (0, eval)(script);
  window.__ligmaHook = hook;
});
// A stand-in for Figma's engine: values its wasm has by number, in a table of
// their own, and some ways they're read of it, with image_files.js in the page
// and Ligma to answer it. As the real one, it gives its wasm only what that
// calls, by short names, which `_JsValue_new` isn't among, and its bindings
// are the page's only as it starts: whoever uses them has them from a module
const engine = (change = (code) => code) => {
  const disk = new Map();
  const reads = [];
  const ahead = [];
  const patches = [];
  const slow = { by: 25 };
  // What Ligma shares with the page, once it's told
  const memory = new Uint8Array(7000);
  let told;
  const share = (number) => told({ additionalData: { ligmaFiles: number }, getBuffer: () => memory.buffer });
  const page = vm.createContext({
    __ligmaModules: { patch: (more) => patches.push(...more) },
    chrome: { webview: { addEventListener: (name, on) => (told = on) } },
    location: { hostname: "www.figma.com", origin: "https://www.figma.com" }, __ligmaHook: { pushTo: "/__ligma_native/x/" }, performance, setTimeout, structuredClone, Blob, AbortSignal,
    crypto: globalThis.crypto, requestIdleCallback: (run) => setTimeout(run), WebAssembly: { instantiate: (code, imports) => imports, instantiateStreaming: (code, imports) => imports },
    XMLHttpRequest: class {
      open(method, url, async) {
        Object.assign(this, { hash: url.match(/^https:\/\/www\.figma\.com\/__ligma_native\/x\/file-(.*)$/)[1], async });
      }
      overrideMimeType(type) {
        this.type = type;
      }
      send() {
        reads.push(this.hash);
        const [hash, number, at] = this.hash.split("-");
        const bytes = this.async === false && /x-user-defined/.test(this.type) && disk.get(hash);
        if (number) {
          this.status = bytes && number === "2" ? 204 : 409;
          if (this.status === 204) memory.fill(0), memory.set(bytes.subarray(+at, +at + memory.length));
          return;
        }
        this.status = bytes ? 200 : 409;
        this.responseText = bytes ? Array.from(bytes, (byte) => String.fromCharCode(byte < 128 ? byte : 0xf700 + byte)).join("") : "";
      }
    },
    fetch: async (url, { body, signal }) => {
      if (url.endsWith("files-back")) {
        const hashes = JSON.parse(body);
        ahead.push(hashes);
        await Promise.race([wait(slow.by), new Promise((resolve) => signal.addEventListener("abort", resolve))]);
        signal.throwIfAborted();
        if (!hashes.every((hash) => disk.has(hash))) return { status: 409 };
        return { status: 200, arrayBuffer: async () => new Blob(hashes.map((hash) => disk.get(hash))).arrayBuffer() };
      }
      const digest = (bytes) => bytes && createHash("sha256").update(bytes).digest("hex");
      return { status: 200, json: async () => Object.entries(JSON.parse(body).files).filter(([hash, sum]) => digest(disk.get(hash)) === sum).map(([hash]) => hash) };
    },
  });
  vm.runInContext("window = top = globalThis", page);
  vm.runInContext(filesCode.replace("const UNREAD = 20000", "const UNREAD = 40").replace("const EVERY = 5000", "const EVERY = 10").replace("const BATCH = 4 << 20", "const BATCH = 65000").replace("const PATIENCE = 5000", "const PATIENCE = 400"), page);
  const engine = vm.runInContext(change(`(() => {
    const values = [, null];
    const unused = [];
    const memory = new Uint8Array(1e6);
    const held = new Map();
    function _JsValue_new(value) {
      if (value === undefined) return 0;
      if (value === null) return 1;
      const at = unused.length ? unused.pop() : values.length;
      values[at] = value;
      return at;
    }
    function _JsValue_newArray() {
      return _JsValue_new([]);
    }
    function _JsValue_deleteSlot(at) {
      if (at < 2) return;
      values[at] = undefined;
      unused.push(at);
    }
    function _JsValue_length(at) {
      return values[at]?.length ?? 0;
    }
    function _JsValue_isUint8Array(at) {
      return values[at] instanceof Uint8Array;
    }
    function _JsValue_isUndefined(at) {
      return values[at] === undefined;
    }
    function _JsValue_isNull(at) {
      return values[at] === null;
    }
    const { a: wasm } = WebAssembly.instantiateStreaming(null, { a: { u: _JsValue_deleteSlot, Hy: _JsValue_isNull, Cy: _JsValue_isUint8Array, By: _JsValue_isUndefined, zy: _JsValue_length, d: _JsValue_newArray } });
    globalThis.ImageCppBindings = Object.create(null);
    ImageCppBindings.imageDownloaded = (hash, bytes) => void held.set(hash, _JsValue_new(bytes));
    const bindings = { ImageCppBindings: globalThis.ImageCppBindings };
    delete globalThis.ImageCppBindings;
    return {
      bindings,
      put: _JsValue_new,
      free: wasm.u,
      length: wasm.zy,
      isBytes: wasm.Cy,
      isUndefined: wasm.By,
      isNull: wasm.Hy,
      held,
      value: (at) => values[at],
      copied: (at) => {
        memory.set(values[at].subarray(0, 20000), 64);
        return memory.slice(64, 20064);
      },
      byteAt: (at, i) => values[at][i],
      again: (at) => _JsValue_new(values[at]),
      same: (at, other) => values[at].every((byte, i) => byte === values[other][i]),
      inList: (at) => {
        const list = [];
        list.push(values[at]);
        _JsValue_new(list);
        return list[0];
      },
      cloned: (at) => structuredClone({ image: values[at] }).image,
      blob: (at) => new Blob([values[at]]),
    };
  })()`), page);
  const { imageFiles } = page.__ligmaHook;
  const bytesOf = (name, size = 20000) => Uint8Array.from({ length: size }, (_, i) => (name.charCodeAt(name.length - 1) * 31 + i * 7 + (i >> 8)) & 255);
  // As the page's own arrays, made there
  const array = vm.runInContext("(bytes) => Uint8Array.from(bytes)", page);
  const download = (hash, { size, onDisk = true } = {}) => {
    if (onDisk) disk.set(hash, bytesOf(hash, size));
    engine.bindings.ImageCppBindings.imageDownloaded(hash, array(bytesOf(hash, size)));
    return engine.held.get(hash);
  };
  const until = async (done, what) => {
    for (const from = performance.now(); !done(); await wait(5)) if (performance.now() - from > 2000) throw new Error(`${what}: ${JSON.stringify(imageFiles)}`);
    for (let i = 0; i < 3; i++) {
      await wait(5);
      gc();
    }
  };
  return { ...engine, page, share, disk, reads, ahead, slow, patches, imageFiles, bytesOf, array, download, until };
};
const same = (a, b) => a?.length === b.length && Buffer.compare(Buffer.from(a), Buffer.from(b)) === 0;
await check("an image file that's let go of is read back whichever way it's looked at, and as it was", async () => {
  const { put, length, isBytes, isUndefined, isNull, held, value, copied, byteAt, again, same: equal, inList, cloned, blob, imageFiles, bytesOf, array, download, until, reads } = engine();
  is(imageFiles.off, null, "off");
  const ways = {
    "copied to the wasm": copied,
    "a byte of it": (entry, hash) => (byteAt(entry, 100) === bytesOf(hash)[100] ? bytesOf(hash) : null),
    "copied to another entry": (entry) => value(again(entry)),
    "put in a list": inList,
    "given to Figma's scripts": value,
    cloned,
    "in a Blob": async (entry) => new Uint8Array(await blob(entry).arrayBuffer()),
    compared: (entry, hash) => (equal(entry, put(array(bytesOf(hash)))) ? bytesOf(hash) : null),
  };
  const names = Object.keys(ways);
  names.forEach((name, i) => download(`h${i}`));
  await until(() => imageFiles.letGo === names.length, "let go");
  const before = reads.length;
  is(names.map((name, i) => [length, isBytes, isUndefined, isNull].map((ask) => ask(held.get(`h${i}`))).join()), names.map(() => "20000,true,false,false"), "what's asked of each without reading it");
  is(reads.length, before, "files read for that");
  for (const [i, name] of names.entries()) {
    const got = await ways[name](held.get(`h${i}`), `h${i}`);
    ok(same(got, bytesOf(`h${i}`)) && reads.length === before + i + 1, `${name}: ${got?.length} bytes, ${reads.length - before} files read`);
  }
  is(imageFiles.letGo, 0, "still let go of, though read");
  await until(() => imageFiles.letGo === names.length + 1, "let go of again, with the copy");
  await wait(30);
  // All but the one in that list, which is still read
  is([Math.round(imageFiles.heldMB * 1e3) / 1e3, imageFiles.off], [0.02, null], "MB of them still held");
});
await check("an image file comes back through memory Ligma shares, and without it where it doesn't", async () => {
  const { value, share, imageFiles, bytesOf, download, until, reads } = engine();
  const entries = ["h1", "h2"].map((hash) => download(hash));
  await until(() => imageFiles.letGo === 2, "both");
  for (const [i, [number, asked]] of [[2, ["h1-2-0", "h1-2-7000", "h1-2-14000"]], [1, ["h2-1-0", "h2"]]].entries()) {
    share(number);
    reads.length = 0;
    ok(same(value(entries[i]), bytesOf(`h${i + 1}`)), `other bytes with ${number}`);
    is(reads, asked, "what's asked of Ligma");
  }
  is(imageFiles.off, null, "off");
});
await check("image files about to be read come back many at once, before the page would wait for them", async () => {
  const { value, held, disk, reads, ahead, slow, imageFiles, bytesOf, download, until } = engine();
  const names = Array.from({ length: 12 }, (_, i) => `h${i}`);
  names.forEach((name) => download(name));
  await until(() => imageFiles.letGo === 12, "let go");
  reads.length = 0;
  const rest = imageFiles.back(names);
  await imageFiles.back(["h0", "unknown"]);
  is([ahead.length, imageFiles.letGo], [2, 9], "requests as the first is there, and files still to come");
  await rest;
  // Longer than one's kept unread
  is([ahead.map((hashes) => hashes.length).join(), imageFiles.letGo], ["3,3,3,3", 0], "asked for, and still let go of");
  ok(names.every((name) => same(value(held.get(name)), bytesOf(name))), "other bytes");
  is([reads.length, imageFiles.ahead], [0, 12], "waited for");
  await imageFiles.back(names);
  is(ahead.length, 4, "requests, for ones that are there");
  await until(() => imageFiles.letGo === 12, "let go of again");
  // Any that don't come are read as they're looked at
  disk.delete("h1");
  await imageFiles.back(["h0", "h1"]);
  is([imageFiles.letGo, same(value(held.get("h0")), bytesOf("h0")), reads.length], [12, true, 1], "read then");
  // With no answer, a plugin's soon goes on, and the next doesn't wait again
  slow.by = 1e4;
  const took = [];
  for (const name of ["h2", "h3"]) {
    const from = performance.now();
    await imageFiles.back([name], 50);
    took.push(performance.now() - from);
  }
  ok(took[0] >= 45 && took[0] < 250 && took[1] < 40, `waited for ${took.map(Math.round)} ms`);
  ok(same(value(held.get("h2")), bytesOf("h2")), "other bytes after that");
  await imageFiles.back(["h4"]);
  slow.by = 5;
  await imageFiles.back(["h5"]);
  const before = reads.length;
  is([same(value(held.get("h5")), bytesOf("h5")), reads.length - before], [true, 0], "once it answers again");
});
await check("Figma saving a copy of the file, or giving a plugin an image, has its files come back first", async () => {
  const { page, patches, imageFiles } = engine();
  const order = [];
  page.said = (what) => order.push(what);
  imageFiles.back = async (hashes) => {
    order.push(`back ${hashes}`);
    await wait(5);
    order.push("there");
  };
  const run = async (code, given) => {
    const [patch, ...others] = patches.filter(({ match }) => match.every((part) => (typeof part === "string" ? code.includes(part) : part.test(code))));
    ok(patch && !others.length, `${others.length + !!patch} patches for ${code}`);
    await vm.runInContext(`(${patch.source(code)})`, page)(...given);
    return order.splice(0).join();
  };
  const read = (hash) => (page.said(`read ${hash}`), 1);
  is(
    await run('async function(doc,x){let found={},none=[],all=doc.attemptActiveDocumentSave("save-as-actual");for(let h of all){let b=x.Files.getCompressedImage(h);b?found[h]=b:none.push(h)}}', [{ attemptActiveDocumentSave: () => ["h1", "h2"] }, { Files: { getCompressedImage: read } }]),
    "back h1,h2,there,read h1,read h2",
    "as it's saved",
  );
  is(
    await run('(x,y)=>{async function get(h){try{return(0,x.now)().getImageBytes(h)}catch{return await y.loadImageByHash(h),(0,x.now)().getImageBytes(h)}}return get("h1")}', [{ now: () => ({ getImageBytes: read }) }, {}]),
    "back h1,there,read h1",
    "for a plugin",
  );
});
await check("only image files Figma downloaded and Ligma has the very bytes of are let go of", async () => {
  const { put, free, length, isBytes, value, disk, held, imageFiles, bytesOf, array, download, until, reads } = engine();
  const own = put(array(bytesOf("made")));
  disk.set("made", bytesOf("made"));
  download("nowhere", { onDisk: false });
  download("other");
  disk.set("other", bytesOf("others"));
  download("little", { size: 5000 });
  const changed = download("changed");
  const last = download("ok");
  await until(() => imageFiles.letGo === 2, "the two of them");
  // One written to since it's come back is another
  value(changed)[3] ^= 255;
  await wait(200);
  gc();
  is([imageFiles.letGo, length(last), value(changed)[3]], [1, 20000, bytesOf("changed")[3] ^ 255], "let go of");
  const before = reads.length;
  for (const entry of [own, ...["nowhere", "other", "little"].map((hash) => held.get(hash))]) ok(value(entry).length >= 5000, "gone");
  is(reads.length, before, "read of the others");
  // An entry that's freed is had by something else
  free(last);
  const other = {};
  is([put(other) === last, value(last) === other, imageFiles.letGo, length(last), isBytes(last)], [true, true, 0, 0, false], "the entry it had");
});
await check("an image file that can't be read back is an error, never other bytes, and no more are let go of", async () => {
  const { length, value, disk, imageFiles, bytesOf, download, until } = engine();
  const [gone, short] = ["gone", "short"].map((hash) => download(hash));
  await until(() => imageFiles.letGo === 2, "both");
  disk.delete("gone");
  disk.set("short", bytesOf("short").slice(1));
  for (const entry of [gone, short]) {
    let error;
    try {
      value(entry);
    } catch (thrown) {
      error = thrown;
    }
    ok(/bytes/.test(error?.message), `${error}`);
  }
  // Should it be there again after all
  disk.set("gone", bytesOf("gone"));
  ok(same(value(gone), bytesOf("gone")), "not read once it's back");
  download("next");
  await wait(150);
  is([imageFiles.letGo, length(short), !!imageFiles.off], [1, 20000, true], "let go of after");
});
await check("image files are left alone where Figma's engine isn't as expected", async () => {
  for (const [what, change] of [
    ["another length", (code) => code.replace("?.length ?? 0", "?.length + 1")],
    ["no such function", (code) => code.replaceAll("_JsValue_isNull", "_JsValue_nothing")],
    ["another table", (code) => code.replace("const values = [, null];", "const values = Object.setPrototypeOf([, null], Object.create(Array.prototype));")],
  ]) {
    const { value, length, held, imageFiles, download, reads } = engine(change);
    download("h1");
    await wait(120);
    is([!!imageFiles.off, imageFiles.letGo, value(held.get("h1")).length, reads.length], [true, 0, 20000, 0], what);
    ok(length(held.get("h1")) >= 20000, what);
  }
});
// Figma's outline mode, which it draws `each` bytes of for all of the page, as
// its canvas view has it, and the message it shows as it's switched
const outline = { on: false, each: 0, told: new Set(), messages: 0, counted: 0 };
class Setting {
  handle = 5;
  getCopy() {
    return outline.on;
  }
  subscribeFromJs(run) {
    outline.told.add(run);
  }
}
modules[2].view.canvasViewState = () => ({ activeCanvasRetinaMode: preference(false), showFrameGridsViewOnly: preference(false), showOutlines: new Setting() });
outline.told.add(() => page.quiet || outline.messages++);
const act = function (action) {
  // reportUnregisteredTrigger
  if (action !== "toggle-outlines") throw new Error(action);
  page._fullscreen_.logFullscreenActionToDatadogRum(action);
  outline.on = !outline.on;
  outline.drawn = false;
  for (const run of outline.told) run();
};
page._fullscreen_.logFullscreenActionToDatadogRum = () => outline.counted++;
modules[4] = { a: act };
sources[4] = '{source:"cpp"},x.reportUnregisteredTrigger(e),x.triggerAction(e)';
// By its source, as it's looked for by that
page.quiet = false;
modules[5] = { a: (0, eval)("(function c(e){quiet=!0;try{e()}finally{quiet=!1}})") };
sources[5] = 'type:"settings_changed" fileLoadTime';
// Its engine's window, which draws a frame as it's given another size, and
// the layer it has the pointer over, which it finds in the next frame
const win = {
  size: [1920, 1080],
  updateSize(...size) {
    this.size = size;
    outlined.draw();
  },
  updateDevicePixelRatio() {},
};
modules[6] = { w: win };
sources[6] = "x.HTMLWindow}";
const pointer = { over: null, asked: null, picked: [] };
// The page's layers as Figma's list of them has them, and its engine, which
// says which have changed since it was last asked
const layer = (id, more = {}) => ({ guid: id, type: "RECTANGLE", visible: true, derivedWidth: 10, derivedHeight: 20, privateRelativeTransform: { m00: 1, m01: 0, m02: 5, m10: 0, m11: 1, m12: 6 }, childrenGuids: [], hasPaintedFill: true, strokePaints: [], strokeAlign: "INSIDE", strokeWeight: 1, ...more });
const listed = { layers: new Map(), changed: new Set(), page: "0:1", mapped: [], read: 0 };
const put = (id, more) => void (listed.layers.set(id, layer(id, { ...listed.layers.get(id), ...more })), listed.changed.add(id));
const many = (from, count) => Array.from({ length: count }, (_, i) => `${from}:${i}`);
for (const [page, from] of [
  ["0:1", 1],
  ["0:2", 2],
]) {
  put(page, { type: "CANVAS", childrenGuids: [`${from}:0`, `${from}:1`, `${from}:9`, `${from}00:1`] });
  for (const id of many(`${from}00`, 3000)) put(id);
  put(`${from}00:1`, { type: "FRAME", childrenGuids: many(`${from}00`, 3000).slice(2) });
  put(`${from}:0`, { type: "INSTANCE", isInstance: true, symbolId: `${from}:5`, visible: false });
  put(`${from}:5`, { type: "SYMBOL", isComponentish: true, childrenGuids: [`${from}:6`] });
  put(`${from}:6`, { type: "TEXT", fillGeometry: [{ data: "M 0 0 L 1 0 Z" }, { data: "M 2 0 L 3 0 Z" }] });
  put(`${from}:1`, { type: "FRAME", isGroup: true, childrenGuids: [`${from}:2`, `${from}:3`] });
  put(`${from}:2`, { type: "VECTOR", strokePaints: [{}], strokeAlign: "CENTER", strokeWeight: 9, strokeGeometry: [{ data: "M 9 9 L 8 8" }], vectorDataInfo: { data: { vectorNetworkBlob: 0, normalizedSize: { x: 5, y: 40 } }, blobs: [{ bytes: new Uint8Array([1, 2, 3, 4, 5]) }] } });
  put(`${from}:3`, { mask: true, cornerRadiusValues: { topLeft: 4 }, fillGeometry: [{ data: "M 0 4 L 1 1" }], strokePaints: [{}], strokeGeometry: [{ data: "M 0 0" }] });
  put(`${from}:9`, { type: "BOOLEAN_OPERATION", fillGeometry: [] });
}
const helpers = {
  flushChangedNodes() {
    const all = [...listed.changed];
    listed.changed.clear();
    return all;
  },
  setMapping: (of, mapping) => void listed.mapped.push([of, mapping]),
};
modules[7] = { a: helpers };
sources[7] = "i=e.AccessibilityHelpers,a=e.More";
// The rows Ligma has of them, as outline_layers.rs reads them, by number
const ligma = { order: [], rows: new Map(), begun: null, next: 0, early: new Map(), fails: 0 };
const rowsOf = (bytes) => {
  const data = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let at = 0;
  const int = () => data.getUint32((at += 4) - 4, true);
  const float = () => data.getFloat32((at += 4) - 4, true);
  const text = () => {
    const length = int();
    at += (length + 3) & ~3;
    return Buffer.from(bytes.subarray(at - ((length + 3) & ~3)).subarray(0, length));
  };
  const begun = int();
  if (begun !== ligma.begun) Object.assign(ligma, { rows: new Map(), begun, next: 0, early: new Map() });
  const nth = int();
  if (nth !== ligma.next) return void ligma.early.set(nth, bytes);
  ligma.next++;
  const read = [];
  while (at < bytes.length) {
    const n = int();
    const bits = int();
    read.push(n);
    ligma.order.push(n);
    if (bits & 2048) {
      ligma.rows.delete(n);
      continue;
    }
    const row = { n, bits, to: Array.from({ length: 6 }, float), size: [float(), float()] };
    if ((bits & 15) === 2) Object.assign(row, { by: [float(), float()], network: [...text()] });
    if ((bits & 15) === 3) row.path = text().toString();
    if (bits & 512) {
      const how = (row.stroke = [float(), int()])[1];
      if (how & 32) row.stroke.push(text().toString(), text().toString());
      else row.stroke.push(float());
      if (how & 64) row.stroke.push(text().toString());
    }
    if (bits & 1024) row.like = int();
    row.inside = Array.from({ length: int() }, int);
    ligma.rows.set(n, row);
  }
  is(at, bytes.length, "all of it read");
  if (ligma.early.has(ligma.next)) rowsOf(ligma.early.get(ligma.next));
  return read;
};
// How many of them can be reached from the page
const reached = (n = 0) => (ligma.rows.has(n) ? 1 + ligma.rows.get(n).inside.reduce((count, n) => count + reached(n), 0) : 0);
const outlined = (() => {
  const { getViewportInfo, updateViewportInfo, logFullscreenActionToDatadogRum } = page._fullscreen_;
  // Another of Figma's app, which the hook hasn't followed yet
  const app = { getViewportInfo, updateViewportInfo, logFullscreenActionToDatadogRum };
  const view = { zoom: 1, x: 0, y: 0 };
  let at = "";
  // It draws again as the setting changes, even to what it was
  outline.told.add(() => (at = ""));
  // Figma's own part of a page's frame: it sends one only as something's new
  const draw = (more = {}) => {
    if (pointer.asked !== null) {
      pointer.picked.push([outline.on, win.size[0] - 320]);
      pointer.over = pointer.asked;
      pointer.asked = null;
      at = "";
    }
    const now = JSON.stringify([view, outline.on, win.size]);
    if (now === at && !more.renderTreeForest) return;
    at = now;
    const { zoom, x, y } = view;
    if (win.size[0] === 1920) info = { ...info, offsetX: x, offsetY: y, zoomScale: zoom };
    send(frame({ canvasToPixels: { scale: zoom, offset: { x: -x * zoom, y: -y * zoom } }, uiCommands: new Uint8Array(1800 + (outline.on ? outline.each : 0)), canvasRootNodeId: listed.page === "0:1" ? 7 : 8, ...more }));
    take();
  };
  let more = {};
  let drawn = 0;
  app.onFrame = () => {
    drawn++;
    win.updateSize === own || win.updateSize();
    draw(more);
  };
  const own = win.updateSize;
  return {
    view,
    draw,
    drawn: () => drawn,
    start() {
      const graph = {
        scene: 160,
        getCurrentPage: () => listed.layers.get(listed.page),
        get: (id) => (listed.read++, listed.layers.get(id)),
      };
      hook.sceneGraph = () => () => graph;
      const { fetch } = page;
      page.fetch = async (url, options) => {
        if (!String(url).endsWith("layers")) return fetch(url, options);
        if (ligma.fails-- > 0) throw new TypeError("Failed to fetch");
        rowsOf(options.body);
        return { ok: true };
      };
      (0, eval)(outlinesCode);
      page._fullscreen_ = app;
      Object.assign(hook, { toWorker: false, pushTo: "/secret/" });
      // The view's as it was in the page's frame before, as in a file that's
      // just been opened
      requestAnimationFrame(() => {});
      for (const callback of page.frames.splice(0)) callback(0);
      const { zoomScale: scale, offsetX, offsetY, width, height } = info;
      send(frame({ canvasToPixels: { scale, offset: { x: width / 2 - offsetX * scale, y: height / 2 - offsetY * scale } } }));
      taken();
      ok(app.onFrame.toString().includes("outlines"), "Figma's frames go by it from the first on");
    },
    // A frame of the page's, and what was sent in it
    frame(changes = {}) {
      more = changes;
      parts = [];
      app.onFrame();
      more = {};
      return this.sent();
    },
    sent() {
      const sent = [];
      take();
      // A frame comes in pieces where there's no room for all of it
      for (const { flags, bytes } of parts.splice(0).filter(({ flags }) => !(flags & 4))) {
        if (flags & 2) sent.push(Buffer.concat([sent.pop(), bytes]));
        else sent.push(Buffer.from(bytes));
      }
      return sent.map((body) => JSON.parse(body.subarray(4, 4 + body.readUInt32LE(0)).toString())).map(({ outlines, unseen, layered, ox, ui }) => ({ outlines, unseen, ox, ui, rows: layered && rowsOf(new Uint8Array(Buffer.from(layered, "base64"))) }));
    },
    user: () => new Setting().getCopy(),
    toggle: () => act("toggle-outlines"),
  };
})();
// Frames as they come while nothing's touched
const quiet = async (ms) => {
  parts = [];
  await wait(ms);
  return outlined.sent();
};
const edited = { renderTreeForest: [new Uint8Array(40)] };
await check("outline mode is off for Figma from its first frame on, and the page's layers are read a bit at a time", async () => {
  outline.each = 3_000_000;
  outlined.start();
  is(outlined.frame().map(({ outlines, ui }) => [outlines, ui]), [[undefined, 1800]], "before");
  await wait(100);
  outlined.frame();
  is([listed.read, listed.mapped], [0, []], "before it's ever on");
  outlined.toggle();
  is(outlined.frame().map(({ outlines, ui }) => [outlines, ui]), [[true, 1800]], "the first frame");
  is([outline.on, outlined.user(), outline.messages, outline.counted], [false, true, 1, 1], "Figma's setting, as its interface has it, messages and actions counted");
  ok(listed.read < 1000, `${listed.read} layers read in a frame`);
  for (let i = 0; i < 400 && ligma.rows.size < 3007; i++) {
    outlined.view.x = i + 1;
    const [{ outlines, ui }] = outlined.frame();
    is([outlines, ui], [true, 1800], "a frame as it moves");
    await wait(5);
  }
  is([ligma.rows.size, reached()], [3007, 3005], "layers");
  is(listed.mapped, [[160, 3]], "Figma's engine was told");
});
await check("a layer's row says what it's drawn by", () => {
  const all = [...ligma.rows.values()];
  const [instance, group, boolean, frame] = ligma.rows.get(0).inside.map((n) => ligma.rows.get(n));
  is([instance.bits, instance.size, instance.to], [1 | 16 | 32 | 1024, [10, 20], [1, 0, 5, 0, 1, 6]], "a hidden instance");
  const component = ligma.rows.get(instance.like);
  is([component.bits, ligma.rows.get(component.inside[0]).path], [1 | 32, "M 0 0 L 1 0 Z M 2 0 L 3 0 Z "], "its component");
  is(group.bits, 256, "a group");
  const [vector, round] = group.inside.map((n) => ligma.rows.get(n));
  is([vector.bits, vector.by, vector.network, vector.stroke], [2 | 512, [2, 0.5], [1, 2, 3, 4, 5], [4.5, 0, 4]], "a vector with a stroke");
  is([round.bits, round.path, round.stroke], [3 | 64 | 512, "M 0 4 L 1 1 ", [1, 256, 4]], "a mask with a stroke inside it");
  is([boolean.bits, frame.bits, frame.inside.length], [1 | 128, 1, 2998], "a boolean operation, and a frame");
  ok(all.every(({ to }) => to.every(Number.isFinite)), "places");
  // Of a shape and a frame, and a stroke alone
  const before = ["100:5", "100:6", "100:7"].map((id) => listed.layers.get(id));
  put("100:5", { hasPaintedFill: false });
  put("100:6", { hasPaintedFill: false, type: "FRAME" });
  put("100:7", { hasPaintedFill: false, strokePaints: [{ visible: false }, {}] });
  const [{ rows }] = outlined.frame(edited);
  is(rows.map((n) => ligma.rows.get(n).bits).reverse(), [0, 1, 1 | 512], "with nothing painted");
  put("100:7", { strokePaints: [{ visible: false }, { opacity: 0 }], strokeAlign: "OUTSIDE" });
  is(outlined.frame(edited)[0].rows.map((n) => ligma.rows.get(n).bits), [0], "with its stroke off");
  for (const node of before) put(node.guid, node);
  outlined.frame(edited);
});
await check("how a stroke goes is sent for Ligma to make its outline, and Figma's own only where it isn't the same all along", () => {
  const stroke = { strokePaints: [{}], strokeAlign: "OUTSIDE", strokeWeight: 3, strokeMiterLimit: 2, strokeGeometry: [{ data: "M 1 1" }], fillGeometry: [{ data: "M 2 2" }] };
  const before = listed.layers.get("100:5");
  const shown = (more) => {
    put("100:5", { ...stroke, ...more });
    return ligma.rows.get(outlined.frame(edited)[0].rows[0]).stroke;
  };
  is(shown({ strokeCapOrMixed: "ROUND", strokeJoinOrMixed: "BEVEL" }), [3, 1 | 2 | 16, 2], "its ends and corners");
  is(shown({ strokeCapOrMixed: "SQUARE", strokeJoinOrMixed: "ROUND", dashPattern: [] }), [3, 1 | 4 | 8, 2], "others");
  const vector = { type: "VECTOR", strokeCapOrMixed: "NONE", strokeJoinOrMixed: "MITER" };
  is(shown(vector), [3, 1 | 64, 2, "M 2 2 "], "outside a vector");
  is(shown({ ...vector, strokeAlign: "INSIDE" }), [3, 256 | 64, 2, "M 2 2 "], "inside one");
  is(shown({ ...vector, strokeAlign: "CENTER" }), [1.5, 0, 2], "on a vector");
  is(shown({ ...vector, strokeAlign: "CENTER", cornerRadiusOrMixed: "mixed" }), [1.5, 64 | 128, 2, "M 2 2 "], "on one with round corners");
  for (const uneven of [{ strokeCapOrMixed: Symbol() }, { dashPattern: [3, 4] }, { borderStrokeWeightsIndependent: true }, { dynamicStrokeSettings: { wiggle: 1 } }, { strokeBrushGuid: "1:2" }, { variableWidthPoints: [{}] }]) {
    is(shown({ ...vector, dashPattern: [], borderStrokeWeightsIndependent: false, dynamicStrokeSettings: { wiggle: 0 }, strokeBrushGuid: "-1:-1", variableWidthPoints: [], ...uneven }), [3, 33, "", ""], Object.keys(uneven)[0]);
  }
  listed.layers.delete("100:5");
  put("100:5", before);
  outlined.frame(edited);
});
await check("Figma's outline of a layer's stroke is sent as it's asked for, and with what changes from then on", async () => {
  await wait(50);
  const vector = [...ligma.rows.values()].find(({ bits }) => bits & 512).n;
  const read = listed.read;
  hook.outlines.strokes([vector, vector, 1e6]);
  await wait(50);
  is([ligma.rows.get(vector).stroke, listed.read - read], [[4.5, 32, "M 9 9 L 8 8 ", ""], 1], "once");
  const id = [...listed.layers.keys()].find((id) => id.startsWith("1") && id.endsWith(":2") && listed.layers.get(id).strokeGeometry);
  put(id, { strokeGeometry: [{ data: "M 7 7" }] });
  outlined.frame(edited);
  is(ligma.rows.get(vector).stroke, [4.5, 32, "M 7 7 ", ""], "as it's changed");
  put(id, { strokeAlign: "OUTSIDE", fillGeometry: [{ data: "M 3 3" }] });
  outlined.frame(edited);
  is(ligma.rows.get(vector).stroke, [9, 33, "M 7 7 ", "M 3 3 "], "outside of it");
});
await check("a text is read after the rest, and never goes without its outline again", async () => {
  const id = [...listed.layers.keys()].find((id) => listed.layers.get(id).type === "TEXT");
  const text = [...ligma.rows.values()].filter(({ path }) => path?.startsWith("M 0 0 L 1 0")).map(({ n }) => n);
  is(text.length, 1, "texts");
  const came = ligma.order.filter((n) => n === text[0]).length;
  is([came, ligma.order.at(-1) === text[0] || ligma.order.lastIndexOf(text[0]) > 3000], [2, true], "its rows");
  put(id, { fillGeometry: [{ data: "M5 5" }] });
  put("100:9", { derivedWidth: 6 });
  outlined.frame(edited);
  is([ligma.rows.get(text[0]).path, ligma.order.filter((n) => n === text[0]).length], ["M5 5 ", 3], "changed");
});
await check("what changes goes along with its frame, and only that", async () => {
  await wait(50);
  const before = listed.read;
  outlined.view.x = -1;
  is(outlined.frame().map(({ rows }) => rows), [undefined], "as the view moves");
  put("100:7", { derivedWidth: 77 });
  const [{ rows }] = outlined.frame(edited);
  is([rows.length, ligma.rows.get(rows[0]).size[0], listed.read - before < 5], [1, 77, true], "one");
  // A new one, in a frame that has another less
  put("1:20", { derivedWidth: 33 });
  put("100:1", { childrenGuids: [...listed.layers.get("100:1").childrenGuids.slice(1), "1:20"] });
  listed.layers.delete("100:2");
  listed.changed.add("100:2");
  is(outlined.frame(edited)[0].rows.length, 3, "one new and one gone");
  is([ligma.rows.size, reached()], [3007, 3005], "layers");
  // Of another page
  listed.changed.add("200:3");
  is(outlined.frame(edited)[0].rows, undefined, "another page's");
});
await check("what Figma reads the page out loud with still gets its changes", () => {
  helpers.setMapping(160, 4);
  put("100:8", { derivedWidth: 5 });
  outlined.frame(edited);
  is([helpers.flushChangedNodes(160), helpers.flushChangedNodes(160)], [["100:8"], []], "changes");
  helpers.setMapping(160, 0);
  is(listed.mapped.slice(1), [[160, 4], [160, 3]], "and Ligma after");
});
await check("more changes than fit in a frame come after it", async () => {
  for (const id of many("100", 3000).slice(3)) put(id, { type: "ELLIPSE", fillGeometry: [{ data: "M 0 0 C 1 1 2 2 3 3 ".repeat(20) }] });
  const start = performance.now();
  is(outlined.frame(edited)[0].rows, undefined, "with it");
  ok(performance.now() - start < 60, `${performance.now() - start} ms in a frame`);
  await wait(400);
  is([...ligma.rows.values()].filter(({ path }) => path?.length > 100).length, 2997, "layers");
});
await check("another page's are read as it's shown, and a body that's lost is sent again", async () => {
  const { begun } = ligma;
  ligma.fails = 1;
  listed.page = "0:2";
  outlined.frame(edited);
  await wait(700);
  is([ligma.rows.size, reached(), ligma.begun > begun, ligma.fails], [3007, 3005, true, -ligma.next], "layers");
});
await check("what's in view is read before the rest", async () => {
  const { offsetX, offsetY } = info;
  const inside = listed.layers.get("100:1").childrenGuids.filter((id) => listed.layers.has(id));
  // Every other one's in view, and the frame they're in is as it goes past it
  const place = (i) => ({ x: i % 2 ? 1e7 : offsetX + 10, y: offsetY + 10, w: 5, h: 5 });
  listed.layers.get("100:1").absoluteBoundingBox = { x: offsetX - 1e6, y: offsetY - 1e6, w: 1e8, h: 1e8 };
  inside.forEach((id, i) => (listed.layers.get(id).absoluteBoundingBox = place(i)));
  ligma.order = [];
  listed.page = "0:1";
  outlined.frame(edited);
  await wait(500);
  is([ligma.rows.size, reached()], [3007, 3005], "layers");
  const frame = [...ligma.rows.values()].find(({ inside }) => inside.length > 2000);
  const nth = new Map(ligma.order.map((n, at) => [n, at]));
  const at = (odd) => frame.inside.filter((_, i) => i % 2 === odd).map((n) => nth.get(n));
  ok(Math.max(...at(0)) < Math.min(...at(1)), "in view first");
  listed.page = "0:2";
  outlined.frame(edited);
  await wait(500);
});
await check("a page is read ahead with outline mode off, for it to be there at once", async () => {
  const { setTimeout } = globalThis;
  outlined.toggle();
  outlined.frame();
  // No wait for the file to have been open
  globalThis.setTimeout = (run, ms, ...more) => setTimeout(run, ms === 1000 ? 0 : ms, ...more);
  try {
    listed.page = "0:1";
    ligma.rows.clear();
    outlined.frame(edited);
    for (let i = 0; i < 100 && ligma.rows.size < 3007; i++) await wait(20);
    is([ligma.rows.size, reached()], [3007, 3005], "layers");
  } finally {
    globalThis.setTimeout = setTimeout;
  }
  outlined.toggle();
  listed.page = "0:2";
  outlined.frame(edited);
  await wait(500);
});
await check("a page being read ahead as nothing's going on is read at once as outline mode goes on", async () => {
  const { setTimeout } = globalThis;
  const { slices } = page.__ligmaModules;
  outlined.toggle();
  outlined.frame();
  // Never idle, and no wait for the file to have been open
  page.__ligmaModules.slices = () => ({ next: () => new Promise(() => {}) });
  globalThis.setTimeout = (run, ms, ...more) => setTimeout(run, ms === 1000 ? 0 : ms, ...more);
  try {
    listed.page = "0:1";
    ligma.rows.clear();
    outlined.frame(edited);
    await wait(50);
    is(ligma.rows.size, 0, "layers with outline mode off");
    outlined.toggle();
    outlined.frame();
    await wait(500);
    is([ligma.rows.size, reached()], [3007, 3005], "layers");
  } finally {
    globalThis.setTimeout = setTimeout;
    page.__ligmaModules.slices = slices;
  }
  listed.page = "0:2";
  outlined.frame(edited);
  await wait(500);
});
await check("what's under the pointer is found in outline mode, in a window of a few pixels, and drawn without", async () => {
  for (const over of ["1:1", "1:2"]) {
    await wait(260);
    pointer.picked = [];
    pointer.asked = over;
    tell("pointermove", { buttons: 0, timeStamp: performance.now(), target: page.document.body });
    const sent = outlined.frame();
    is([pointer.picked, pointer.over], [[[true, 8]], over], "found");
    is(sent.filter(({ unseen }) => !unseen).map(({ outlines, ui }) => [outlines, ui]), [[true, 1800]], "shown");
    ok(sent.length > 1, "no frames to find it in");
    is([outline.on, win.size], [false, [1920, 1080]], "after");
  }
  // Nothing more is drawn for it
  const drawn = outlined.drawn();
  await quiet(700);
  is(outlined.drawn() - drawn, 0, "frames with nothing touched");
});
await check("it isn't looked for as the view moves, but once that's still", async () => {
  pointer.picked = [];
  for (let i = 0; i < 20; i++) {
    for (const type of ["wheel", "pointermove"]) tell(type, { buttons: 0, timeStamp: performance.now(), target: page.document.body });
    outlined.view.x = 1000 + i;
    is(outlined.frame().map(({ unseen }) => unseen), [undefined], "a frame");
    await wait(5);
  }
  pointer.asked = "1:3";
  await wait(500);
  is([pointer.picked, outline.on], [[[true, 8]], false], "found");
});
await check("Figma has outline mode on as it hears of a press or a key, and off again for its frame", async () => {
  for (const type of ["pointerdown", "pointerup", "keydown"]) {
    tell(type, { buttons: type === "pointerdown" ? 1 : 0, timeStamp: performance.now(), target: page.document.body });
    is(outline.on, true, type);
    is([outlined.frame(edited).every(({ outlines }) => outlines), outline.on, outlined.user()], [true, false, true], `after ${type}`);
  }
});
await check("without Figma's plugin API, as while a plugin starts, they're Ligma's all the same", async () => {
  const { figma } = page;
  try {
    page.figma = undefined;
    for (let i = 0; i < 4; i++) {
      outlined.view.x = 2000 + i;
      put("200:7", { derivedWidth: i });
      is(outlined.frame(edited).map(({ outlines, rows }) => [outlines, rows.length]), [[true, 1]], "a frame");
      await wait(100);
    }
  } finally {
    page.figma = figma;
  }
  is([hook.error, hook.outlines.error], [null, undefined], "errors");
});
await check("switched off by the user while Figma has it off, it's off, said once", async () => {
  outlined.view.x = 180;
  outlined.frame();
  is([outline.on, outlined.user()], [false, true], "before");
  const before = outline.messages;
  outlined.toggle();
  await wait(5);
  is([outline.on, outlined.user(), outline.messages - before], [false, false, 1], "after");
  put("200:7", { derivedWidth: 9 });
  is(outlined.frame(edited).map(({ outlines, rows }) => [outlines, rows]), [[undefined, undefined]], "frames");
  // And what's changed meanwhile comes as it's on again
  outlined.toggle();
  is(outlined.frame(edited).map(({ outlines, rows }) => [outlines, rows?.length]), [[true, 1]], "on again");
});
await check("a layer that can't be read is left out, and what else goes wrong leaves outlines to Figma", async () => {
  Object.defineProperty(listed.layers.get("200:9"), "type", { get: () => { throw new Error("gone"); } });
  listed.changed.add("200:9");
  put("200:10", { derivedWidth: 3 });
  is(outlined.frame(edited)[0].rows.length, 1, "rows");
  ok(/gone/.test(hook.outlines.error), "the error");
  hook.outlines.error = undefined;
  hook.outlines.off();
  outlined.view.x = 181;
  is([outlined.frame().map(({ outlines, ui }) => [outlines, ui]), outlined.user()], [[[undefined, 3_001_800]], true], "Figma's own");
});
await check("nothing went wrong", async () => is([hook.error, hook.outlines.error, uncaught], [null, undefined, []], "the hook's error, outline mode's, and the page's"));

const failed = checks.filter(([, error]) => error).length;
for (const [name, error, said] of checks) console.log(`${error ? "FAILED" : "passed"}  ${name}${error ? `\n        ${error}` : said ? ` (${said})` : ""}`);
const columns = Object.keys(costs[0][1]);
console.log(`\n${"each frame of".padEnd(30)}${columns.map((name) => name.padStart(10)).join("")}`);
for (const [name, cost] of costs) console.log(name.padEnd(30) + columns.map((column) => cost[column].toFixed(1).padStart(10)).join(""));
console.log(`\n${failed ? `${failed} of ${checks.length} failed` : `all ${checks.length} passed`}`);
process.exit(failed ? 1 : 0);
