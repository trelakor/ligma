// Tests the image cache (src-tauri/src/image_cache.js) in a hidden browser:
// what's downloaded and what isn't, that a page can't tell the two apart,
// what's kept once it's full, and that it's all gone once it's off. `BROWSER`
// picks the browser. With `--picture <file>`, also draws its settings there
//
//   npm run test:image-cache
import { spawn } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const browser = [
  process.env.BROWSER,
  "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
].find((file) => file && fs.existsSync(file));
if (!browser) throw new Error("no Chromium browser found, set BROWSER to one");
const picture = process.argv.includes("--picture") ? process.argv[process.argv.indexOf("--picture") + 1] : null;

const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const source = fs.readFileSync(path.join(root, "src-tauri/src/image_cache.js"), "utf8");
// Written sooner, for the tests not to wait on it
const sooner = source.replace("WRITE_AFTER_MS = 2000", "WRITE_AFTER_MS = 20");
if (sooner === source) throw new Error("WRITE_AFTER_MS isn't there to change");

const KB = 1024;
const DAY = 24 * 3600e3;
// Images by hash
const images = new Map();
const image = (seed, size = 100 * KB) => {
  const bytes = crypto.createHash("shake256", { outputLength: size }).update(String(seed)).digest();
  const hash = crypto.createHash("sha1").update(bytes).digest("hex");
  images.set(hash, bytes);
  return hash;
};
let signed = 0;
const address = (hash) => `https://blobs.figma.com/blobs/us/download/figma-alpha/img/${hash.slice(0, 4)}/${hash.slice(4, 8)}/${hash.slice(8)}?X-Amz-Signature=${++signed}`;

const profile = fs.mkdtempSync(path.join(os.tmpdir(), "ligma-image-cache-"));
const running = spawn(
  browser,
  ["--headless=new", `--user-data-dir=${profile}`, "--remote-debugging-port=0", "--no-first-run", "--disable-extensions", "--disable-background-networking", "--disable-component-update", "--host-resolver-rules=MAP * ~NOTFOUND", "--disable-gpu", "about:blank"],
  { stdio: "ignore" },
);
let failed = 0;
let passed = 0;
const check = (what, is, expected) => {
  const [a, b] = [JSON.stringify(is), JSON.stringify(expected)];
  if (a === b) return passed++;
  failed++;
  console.log(`FAILED ${what}\n  is        ${a}\n  should be ${b}`);
};

try {
  const portFile = path.join(profile, "DevToolsActivePort");
  for (let i = 0; i < 200 && !fs.existsSync(portFile); i++) await wait(50);
  const port = fs.readFileSync(portFile, "utf8").split("\n")[0];

  // Downloads seen by the network since they were last asked about
  let downloads = [];
  // Answers with something else than the image
  let wrong = false;
  const newPage = async () => {
    const { webSocketDebuggerUrl } = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: "PUT" })).json();
    const socket = new WebSocket(webSocketDebuggerUrl);
    await new Promise((resolve, reject) => ((socket.onopen = resolve), (socket.onerror = reject)));
    let ids = 0;
    let loaded = () => {};
    const asked = new Map();
    const send = (method, params = {}) =>
      new Promise((resolve, reject) => {
        asked.set(++ids, { resolve, reject });
        socket.send(JSON.stringify({ id: ids, method, params }));
      });
    socket.onmessage = ({ data }) => {
      const { id, method, params, result, error } = JSON.parse(data);
      if (id) {
        const { resolve, reject } = asked.get(id);
        asked.delete(id);
        return error ? reject(new Error(error.message)) : resolve(result);
      }
      if (method === "Page.loadEventFired") loaded();
      if (method !== "Fetch.requestPaused") return;
      const { requestId, request } = params;
      const url = new URL(request.url);
      const fulfill = (body, type) =>
        send("Fetch.fulfillRequest", { requestId, responseCode: 200, responseHeaders: [{ name: "content-type", value: type }, { name: "access-control-allow-origin", value: "*" }, { name: "access-control-allow-headers", value: "*" }], body: Buffer.from(body).toString("base64") }).catch(() => {});
      if (url.pathname.includes("/img/")) {
        const hash = url.pathname.split("/").slice(-3).join("");
        if (request.method !== "OPTIONS") downloads.push(hash);
        return fulfill(wrong ? "not the image" : images.get(hash), "image/png");
      }
      if (url.pathname === "/settings.html") return fulfill(fs.readFileSync(path.join(root, "dist/settings.html")), "text/html");
      if (/^\/[\w-]+\.js$/.test(url.pathname)) return fulfill(fs.readFileSync(path.join(root, "dist", url.pathname)), "text/javascript");
      if (url.hostname !== "www.figma.com" || url.pathname === "/favicon.ico") return send("Fetch.failRequest", { requestId, errorReason: "Aborted" });
      fulfill(`<!doctype html><meta charset="utf-8"><title>${decodeURIComponent(url.pathname.split("/")[3] ?? "Home")} – Figma</title>`, "text/html");
    };
    await send("Page.enable");
    await send("Fetch.enable", { patterns: [{ urlPattern: "http*" }] });
    let script = null;
    return {
      send,
      // The page at `url` with the cache set as `config`, `days` from now
      async open(url, config, days = 0) {
        if (script) await send("Page.removeScriptToEvaluateOnNewDocument", { identifier: script });
        script = null;
        if (config) {
          const all = { on: true, limit: 1e9, files: [], only: false, ...config };
          const page = `const real = Date.now; Date.now = () => real() + ${days * DAY};\n${sooner.replace("__LIGMA_IMAGE_CACHE__", JSON.stringify({ rev: ++revision, ...all }))};\n(${helpers})();`;
          script = (await send("Page.addScriptToEvaluateOnNewDocument", { source: `{${page}}` })).identifier;
        }
        const load = new Promise((resolve) => (loaded = resolve));
        await send("Page.navigate", { url });
        await load;
      },
      async run(expression) {
        const late = wait(8000).then(() => Promise.reject(new Error(`no answer to ${expression.slice(0, 120)}`)));
        const { result, exceptionDetails } = await Promise.race([send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }), late]);
        if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
        return result.value;
      },
    };
  };
  let revision = 0;

  // Runs in the page: a download as Figma makes it, and what's told of it
  const helpers = () => {
    window.download = (url, { type = "arraybuffer", header, abortAfter, open = {} } = {}) =>
      new Promise((resolve) => {
        const request = open.request ?? new XMLHttpRequest();
        const events = [];
        request.onreadystatechange = () => events.push(`state ${request.readyState}`);
        for (const type of ["loadstart", "load", "error", "abort", "timeout"]) request[`on${type}`] = () => events.push(type);
        request.open("GET", url);
        request.responseType = type;
        if (header) request.setRequestHeader("x-other", "1");
        request.onloadend = async () => {
          events.push("loadend");
          const bytes = request.response instanceof Blob ? await request.response.arrayBuffer() : (request.response ?? new ArrayBuffer(0));
          const hash = Array.from(new Uint8Array(await crypto.subtle.digest("SHA-1", bytes)), (byte) => byte.toString(16).padStart(2, "0")).join("");
          // As many states of loading as there were chunks
          resolve({ status: request.status, hash, events: events.filter((event, i) => event !== "state 3" || events[i - 1] !== "state 3"), type: request.getResponseHeader("content-type"), request });
        };
        request.send();
        if (abortAfter === 0) request.abort();
        else if (abortAfter) setTimeout(() => request.abort(), abortAfter);
      });
    let asked = 0;
    window.ask = async (what) => {
      const id = ++asked;
      window.__ligmaImageCache.ask(id, what);
      while (!window.__ligmaImageCache.answers[id]) await new Promise((resolve) => setTimeout(resolve, 5));
      return window.__ligmaImageCache.answers[id];
    };
  };
  const page = await newPage();
  const get = (to, hash, options) => to.run(`download(${JSON.stringify(address(hash))}, ${JSON.stringify(options ?? {})}).then(({ request, ...rest }) => rest)`);
  // Downloads `hashes` in turn, and which of them came from the network
  const fetched = async (to, hashes, options) => {
    downloads = [];
    for (const hash of hashes) {
      const { status, hash: got } = await get(to, hash, options);
      if (status !== 200 || (got !== hash && !wrong)) throw new Error(`${hash} came as ${status} ${got}`);
    }
    // Till it's been written
    await wait(120);
    return downloads.map((hash) => hashes.indexOf(hash));
  };
  const kept = async (to) => (await to.run('ask("read")')).bytes / KB;
  const file = (key, name = "Name") => `https://www.figma.com/design/${key}/${name}`;
  const till = async (is) => {
    for (let i = 0; i < 100 && !(await is()); i++) await wait(50);
  };
  const databases = (to) => to.run(`(async () => [(await indexedDB.databases()).length, (await navigator.storageBuckets.keys()).length])()`);

  // Off, nothing's kept, and nothing made to keep it in
  const [a, b, c, d] = [1, 2, 3, 4].map((seed) => image(seed));
  await page.open(file("one"), { on: false });
  check("off, all's downloaded", await fetched(page, [a, a]), [0, 0]);
  check("off, there's no database", await databases(page), [0, 0]);
  const plain = await get(page, a);
  const aborted = await get(page, a, { abortAfter: 0 });

  // On
  await page.open(file("one"), {});
  check("on, it's downloaded once", [await fetched(page, [a, b]), await fetched(page, [a, b])], [[0, 1], []]);
  await page.open(file("one"), {});
  check("and not once it's opened again", await fetched(page, [a, b, c]), [2]);
  check("told of as a download is", await get(page, a), plain);
  check("nor as a Blob", await fetched(page, [a], { type: "blob" }), []);
  downloads = [];
  check("aborted as it's looked for", await get(page, a, { abortAfter: 0 }), aborted);
  await wait(100);
  check("asked for with more than an address, it's downloaded", await fetched(page, [a], { header: true }), [0]);
  check("the same request again", await page.run(`(async () => {
    const { request } = await download(${JSON.stringify(address(a))});
    const again = await download(${JSON.stringify(address(b))}, { open: { request } });
    return again.hash;
  })()`), b);
  check("what's kept", await kept(page), 300);
  const many = await page.run(`(async () => (await Promise.all(${JSON.stringify([a, b, c, a, b, c].map(address))}.map((url) => download(url)))).map(({ hash }) => hash))()`);
  check("many at once", many, [a, b, c, a, b, c]);

  // One that can't be read is downloaded
  downloads = [];
  await page.run(`(() => { const real = Blob.prototype.slice; window.back = () => (Blob.prototype.slice = real); Blob.prototype.slice = () => ({ arrayBuffer: () => Promise.reject() }); })()`);
  check("one that can't be read is told of as a download", await get(page, a), plain);
  check("and is one", downloads, [a]);
  await page.run("back()");
  await wait(120);
  check("and there again after", [await fetched(page, [a]), await kept(page)], [[], 300]);

  // Something else at an image's address
  wrong = true;
  await fetched(page, [d]);
  wrong = false;
  check("something else isn't kept", await fetched(page, [d]), [0]);

  // In another file too
  await page.open(file("two"), {});
  const e = image(5);
  check("in another file, it's there already", await fetched(page, [a, b, e]), [2]);
  check("and kept once", await kept(page), 500);
  await page.run(`__ligmaImageCache.apply({ on: true, rev: ${++revision}, limit: 1e9, files: ["two"], only: false })`);
  check("a file that's left out has none", await kept(page), 400);
  check("and keeps none", (await fetched(page, [e]), await fetched(page, [e, a])), [0, 1]);
  await page.open(file("one"), { files: ["two"] });
  check("where others do", await fetched(page, [a, b, c]), []);
  await page.open(file("one"), { files: ["two"], only: true });
  check("with only another chosen, it keeps none", (await fetched(page, [a, b]), await fetched(page, [a, b])), [0, 1]);
  await page.open(file("two"), { files: ["two"], only: true });
  check("where the chosen one does", (await fetched(page, [e]), await fetched(page, [e])), []);
  await page.run(`__ligmaImageCache.apply({ on: true, rev: ${++revision}, limit: 1e9, files: ["two"], only: true })`);
  check("and only its images are left", await kept(page), 100);
  await page.open(file("one"), {});
  check("cleared", (await page.run('ask("clear")')).bytes, 0);
  check("and downloaded again", await fetched(page, [a]), [0]);
  await page.run('ask("clear")');

  // More than fits
  const lots = Array.from({ length: 12 }, (_, i) => image(100 + i));
  const all = lots.map((_, i) => i);
  const limit = 500 * KB;
  await page.open(file("big"), { limit });
  check("within the limit", (await fetched(page, lots), await kept(page)), 500);
  await page.open(file("big"), { limit }, 1);
  check("the next day it's the same ones that are there", await fetched(page, lots), all.slice(5));
  await page.open(file("big"), { limit }, 20);
  check("weeks later new ones take the place of old ones", (await fetched(page, lots.slice(5, 8)), await fetched(page, lots.slice(5, 8))), []);
  check("still within the limit", await kept(page), 500);
  check("one larger than the limit", (await fetched(page, [image(200, 600 * KB)]), await kept(page)), 500);
  await page.run('ask("clear")');
  const often = lots.map((_, i) => image(300 + i));
  const fresh = lots.map((_, i) => image(400 + i));
  for (const day of [21, 22, 23, 24]) {
    await page.open(file("used"), { limit }, day);
    await fetched(page, day === 21 ? often.slice(0, 5) : often.slice(0, 3));
  }
  await page.open(file("new"), { limit }, 32);
  await fetched(page, fresh.slice(0, 2));
  check("once full, those used least go", await fetched(page, [...often.slice(0, 5), ...fresh.slice(0, 2)]), [3, 4]);
  const small = image(500, 4 * KB);
  check("a small one is worth a large one's place", (await fetched(page, [small]), await fetched(page, [small])), []);
  await page.run(`__ligmaImageCache.apply({ on: true, rev: ${++revision}, limit: ${250 * KB}, files: [], only: false })`);
  const less = await kept(page);
  check("a limit made smaller", less, 204);
  check("the total is what's there", await page.run(`(async () => {
    const bucket = await navigator.storageBuckets.open("ligma-images");
    const db = await new Promise((resolve) => (bucket.indexedDB.open("ligma-images").onsuccess = (event) => resolve(event.target.result)));
    const blobs = await new Promise((resolve) => (db.transaction("images").objectStore("images").getAll().onsuccess = (event) => resolve(event.target.result)));
    db.close();
    return blobs.reduce((sum, { size }) => sum + size, 0);
  })()`), less * KB);

  // Two tabs at once
  const other = await newPage();
  const on = { limit: 1e9 };
  await page.open(file("left"), on);
  await other.open(file("right"), on);
  // Its timers would be slowed down behind the other
  await page.send("Page.bringToFront");
  await page.run('ask("clear")');
  const both = lots.map((_, i) => image(600 + i));
  await Promise.all([page, other].map((to) => to.run(`Promise.all(${JSON.stringify(both.map(address))}.map((url) => download(url))).then(() => {})`)));
  await wait(1300);
  check("in two tabs at once, each is kept once", await kept(page), 1200);

  // How long 200 take, from the disk and from a network that's no way off
  await page.open(file("many"), on);
  const heavy = Array.from({ length: 200 }, (_, i) => image(1000 + i, 400 * KB));
  const time = () => page.run(`(async () => { const from = performance.now(); await Promise.all(${JSON.stringify(heavy.map(address))}.map((url) => download(url, { type: "blob" }))); return performance.now() - from; })()`);
  const first = await time();
  const from = Date.now();
  await till(async () => (await kept(page)) === 200 * 400 + 1200);
  const written = Date.now() - from;
  await page.open(file("many"), on);
  downloads = [];
  const again = await time();
  check("all of 80 MB from the disk", downloads.length, 0);

  // Off again
  await page.run(`__ligmaImageCache.apply({ on: false, rev: ${++revision}, limit: 1e9, files: [], only: false })`);
  await till(async () => !(await databases(page))[1]);
  check("turned off, it's downloaded", await fetched(page, [heavy[0]]), [0]);
  check("and nothing's left, another tab open or not", await databases(page), [0, 0]);
  await page.open(file("many"), on);
  await fetched(page, [a]);
  check("on again, there is", await databases(page), [0, 1]);
  await page.open("about:blank");
  await page.open("https://www.figma.com/files/recent", { on: false });
  await wait(10500);
  check("turned off with no page open, it's gone from the next", await databases(page), [0, 0]);

  // Its settings
  const settings = await newPage();
  const values = (text) => Object.fromEntries([...text.matchAll(/settings\.(\w+)|: "((?:discord|show)[A-Z]\w+)"/g)].map(([, key, listed]) => [key ?? listed, false]));
  const answers = {
    get_settings: { ...values(fs.readFileSync(path.join(root, "dist/settings.html"), "utf8")), interfaceScale: 100, interfaceFont: "", lightTheme: "figma", darkTheme: "figma", colorScheme: "light", appIcon: "ligma", framePalette: "rainbow", ligmaHomeStart: "home", keyboardShortcuts: {}, figmaFlags: {}, sleepTabsAfterMinutes: 30, maxHiddenTabsLoaded: null, imageCache: "all", imageCacheLimitGb: 5, imageCacheSkipped: { old: "Old" }, imageCacheChosen: {} },
    get_image_cache: { bytes: 1.9 * 1024 ** 3, open: { aaa: "First file", bbb: "<b>Second file</b>" } },
    clear_image_cache: { bytes: 0, open: {} },
    get_plugins: [],
    get_mcp_clients: [],
    get_interface_fonts: [],
  };
  await settings.send("Page.addScriptToEvaluateOnNewDocument", {
    source: `localStorage.setItem("settingsPage", "tab-images"); window.sent = [];
      window.__TAURI_INTERNALS__ = { invoke: async (name, args) => (name === "update_settings" && sent.push(args.changes), name === "update_settings" ? { ...(${JSON.stringify(answers)}).get_settings, ...args.changes } : (${JSON.stringify(answers)})[name] ?? null), transformCallback: () => 0, metadata: { currentWindow: { label: "settings" }, currentWebview: { label: "settings" } } };`,
  });
  await settings.open("https://www.figma.com/settings.html");
  await wait(300);
  const shown = () => settings.run(`[...document.querySelectorAll("#image-cache-used-row:not([hidden]) .label")].map((el) => el.innerText)`);
  check("settings show what's kept", await shown(), ["1.9 GB used"]);
  const files = () => settings.run(`[...document.querySelectorAll("#image-cache-files .row")].map((row) => row.innerText.trim() + (row.querySelector("input").checked ? " on" : " off"))`);
  const press = (what) => settings.run(`(async () => { ${what}; await new Promise((resolve) => setTimeout(resolve, 60)); return sent.splice(0); })()`);
  const pick = (option) => press(`document.getElementById("image-cache").click(); [...document.querySelectorAll(".menu [role=option]")].find((el) => el.textContent.trim() === "${option}").click()`);
  const flip = (key) => press(`document.querySelector('[data-cached-file="${key}"]').click()`);
  check("and the files it's for", await files(), ["<b>Second file</b> on", "First file on", "Old off"]);
  if (picture) {
    await settings.send("Emulation.setDeviceMetricsOverride", { width: 760, height: 720, deviceScaleFactor: 1, mobile: false });
    await settings.run(`document.getElementById("image-cache").closest("section").scrollIntoView()`);
    await wait(200);
    fs.writeFileSync(picture, Buffer.from((await settings.send("Page.captureScreenshot")).data, "base64"));
  }
  check("a file left out", [await flip("aaa"), await files()], [[{ imageCacheSkipped: { old: "Old", aaa: "First file" } }], ["<b>Second file</b> on", "First file off", "Old off"]]);
  check("and in again", await flip("old"), [{ imageCacheSkipped: { aaa: "First file" } }]);
  check("only chosen files", [await pick("Only files I choose"), await files()], [[{ imageCache: "chosen" }], ["<b>Second file</b> off", "First file off"]]);
  check("one chosen", [await flip("bbb"), await files()], [[{ imageCacheChosen: { bbb: "<b>Second file</b>" } }], ["<b>Second file</b> on", "First file off"]]);
  check("off", [await pick("Off"), await files()], [[{ imageCache: "off" }], []]);
  await pick("All files");
  check("the limit", await settings.run(`(async () => { const input = document.getElementById("image-cache-limit"); input.value = 12; input.dispatchEvent(new Event("change")); await new Promise((resolve) => setTimeout(resolve, 50)); return sent.splice(0); })()`), [{ imageCacheLimitGb: 12 }]);
  check("cleared from settings", (await settings.run(`document.getElementById("image-cache-clear").click()`), await wait(100), await shown()), []);

  console.log(`200 images of 400 KB: ${first.toFixed(0)} ms downloaded, kept ${written} ms later, ${again.toFixed(0)} ms from the disk`);
  console.log(failed ? `${failed} of ${failed + passed} failed` : `all ${passed} passed`);
} finally {
  running.kill();
  await wait(300);
  try {
    fs.rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  } catch {}
}
process.exit(failed ? 1 : 0);
