// Extrude 3D and Long Shadow following their original, against a stand-in for
// Figma whose layers take as long to read as in its page:
//
//   npm run test:effects
//
// What's changed is made again once and undone with its original, and no part
// of looking for changes holds the page up for long, or runs as the view moves
import fs from "node:fs";
import path from "node:path";
import assert from "node:assert/strict";

const file = process.argv[2] ?? path.join(import.meta.dirname, "../src-tauri/src/effects.rs");
const code = fs.readFileSync(file, "utf8").replace(/\r\n/g, "\n");
const from = code.indexOf("  const roughly = (m)");
const to = code.indexOf("  // ---------- Ligma effects in the right panel ----------");
assert(from > 0 && to > from, "the follower isn't where it was");

const LAYERS = 400;
const spin = (ms) => {
  const till = performance.now() + ms;
  while (performance.now() < till);
};
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const byId = new Map();
const at = (x = 0) => [[1, 0, x], [0, 1, 0]];
let ids = 0;
const make = (type, more = {}) => {
  const node = { id: `1:${++ids}`, type, visible: true, removed: false, parent: null, absoluteTransform: at(), getSharedPluginData: () => "", ...more };
  for (const child of node.children ?? []) child.parent = node;
  byId.set(node.id, node);
  return node;
};
const layer = (data) => {
  const node = make("VECTOR", { data, vectorPaths: [{ data }], strokeGeometry: [], strokes: [] });
  Object.defineProperty(node, "fillGeometry", { get: () => (spin(0.14), [{ data: node.data }]) });
  Object.defineProperty(node, "fills", { get: () => (spin(0.09), []) });
  return node;
};
const group = (layers) => {
  const source = make("GROUP", { children: Array.from({ length: layers }, (_, i) => layer(`M${i}`)), getSharedPluginData: () => "source" });
  return make("GROUP", { children: [source, layer("made")], follows: true });
};
const big = group(LAYERS);
const small = group(3);
const page = { id: "0:1", type: "PAGE", selection: [], findAllWithCriteria: () => (spin(5), [big, small]) };
for (const node of [big, small]) node.parent = page;
const undone = [];
const figma = { currentPage: page, viewport: { center: { x: 0, y: 0 }, zoom: 1 }, getNodeById: (id) => byId.get(id) ?? null, triggerUndo: () => undone.pop()?.() };

// How long each part of it ran for
let ran = [];
const timed = (run) => (...args) => {
  const start = performance.now();
  run(...args);
  ran.push(performance.now() - start);
};
const remade = [];
const spec = { follows: true, defaults: { follow: true } };
const effect = { id: "extrude", spec, of: (node) => (node?.follows ? node : null), saved: () => ({}) };
const listeners = {};
const scope = {
  window: { figma, requestIdleCallback: true },
  document: { visibilityState: "visible" },
  addEventListener: (type, run) => (listeners[type] = run),
  requestIdleCallback: (run) => setTimeout(timed(() => run({ timeRemaining: () => 40 })), 1),
  setInterval: (run, ms) => setInterval(timed(run), ms),
  api: () => figma, state: { on: true }, HOLDERS: ["GROUP", "FRAME", "COMPONENT"], PLUGIN: "ligma", EFFECTS: [effect],
  repeating: null, disintegrating: null, crushing: null, filtering: null, filling: null, vectoring: null, restacking: null,
  invert: (m) => m, multiply: (_, m) => m, isOff: () => false, effectOf: (node) => (effect.of(node) ? effect : null), sourceOf: (node) => node.children.find((child) => child.getSharedPluginData() === "source") ?? null,
  shapesOf: () => [], fitHolder: () => {}, stackOf: () => [], restackAbove: () => {},
  syncMade: (current) => {
    const { group } = current;
    const was = [...group.children];
    remade.push(group.id);
    group.children = [was[0], layer(`made ${remade.length}`)];
    undone.push(() => (group.children = was));
  },
};
spec.make = () => [];
// Those made before are let go of by syncMade here
for (const node of byId.values()) node.remove ??= () => {};
new Function(...Object.keys(scope), code.slice(from, to))(...Object.values(scope));

const results = [];
const check = (name, good, found) => {
  results.push(good);
  console.log(`${good ? "ok  " : "FAIL"} ${name}: ${found}`);
};
const busy = () => ran.reduce((all, ms) => all + ms, 0);
const during = async (ms) => {
  ran = [];
  await wait(ms);
  return { share: (busy() / ms) * 100, longest: Math.max(0, ...ran) };
};

const opened = await during(3000);
check("holds the page up for at most 12 ms at once as it opens", opened.longest < 12, `${opened.longest.toFixed(1)} ms`);
const rest = await during(9000);
check("holds the page up for at most 12 ms at once at rest", rest.longest < 12, `${rest.longest.toFixed(1)} ms`);
check("takes at most 6% of the page's time at rest", rest.share < 6, `${rest.share.toFixed(1)}%`);
check("makes nothing again that hasn't changed", !remade.length, `${remade.length} made`);
const panning = setInterval(() => (figma.viewport.center.x += 5), 8);
await wait(50);
const moving = await during(5000);
clearInterval(panning);
check("does next to nothing while the view moves", moving.share < 1, `${moving.share.toFixed(2)}%`);
await wait(500);
for (const [name, node] of [["small", small], ["big", big]]) {
  const source = node.children[0];
  page.selection = [source.children[0]];
  listeners.pointerdown?.();
  const was = source.children[0].data;
  remade.length = 0;
  undone.length = 0;
  source.children[0].data = "edited";
  const since = performance.now();
  while (!remade.length && performance.now() - since < 6000) await wait(10);
  const took = performance.now() - since;
  check(`makes a ${name} one again soon after an edit`, remade.length === 1 && took < 2500, `${remade.length} made in ${took.toFixed(0)} ms`);
  await wait(1200);
  check("and once", remade.length === 1, `${remade.length} made`);
  // Undo brings back what was made before, then takes back the edit
  const [madeBefore] = undone.splice(0);
  undone.push(() => (source.children[0].data = was));
  listeners.keydown?.();
  madeBefore();
  await wait(2500);
  check("undone with its original", source.children[0].data === was && remade.length === 1, `${source.children[0].data}, ${remade.length} made`);
}
remade.length = 0;
page.selection = [];
await wait(1600);
small.children[0].children[1].data = "edited by someone else";
await wait(6500);
check("follows what others edit", remade.length === 1, `${remade.length} made`);
const failed = results.filter((good) => !good).length;
console.log(failed ? `${failed} of ${results.length} failed` : `All ${results.length} passed`);
process.exit(failed ? 1 : 0);
