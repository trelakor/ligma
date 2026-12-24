// The images Figma decodes, made smaller in its own worker as Ligma draws the
// canvas, against stand-ins for the parts of Figma that `page_hook.js`
// patches, in a hidden browser of the computer's that reaches no network:
//
//   npm run test:images
//
// What Figma, exports and its own renderer then get must be what they'd have
// got before, and Figma's page mustn't be held up by it. Takes another
// page_hook.js to run instead, to compare with. `BROWSER` picks the browser
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawn } from "node:child_process";

const root = path.join(import.meta.dirname, "..");
const read = (file) => fs.readFileSync(file, "utf8").replace(/\r\n/g, "\n");
const hook = read(process.argv[2] ?? path.join(root, "src-tauri/src/native_renderer/page_hook.js"));
const page = read(path.join(root, "src-tauri/src/native_renderer/page.js"));
const modules = read(path.join(root, "src-tauri/src/modules.rs")).match(/pub const PAGE_JS: &str = r##"([\s\S]*?)"##;/)?.[1];
if (!modules) throw new Error("PAGE_JS isn't where it was in modules.rs");

const browser = [
  process.env.BROWSER,
  "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
].find((file) => file && fs.existsSync(file));
if (!browser) throw new Error("no Chromium browser found, set BROWSER to one");

// Decodes as Figma's worker does, answering as each of its two kinds expects
const WORKER = `onmessage = async ({ data }) => {
  const { array, type } = data.request ?? data;
  try {
    const bitmap = await createImageBitmap(new Blob([array], { type }), { premultiplyAlpha: "none", colorSpaceConversion: "none" });
    const result = { bitmap, isMultiFrameGIF: false, colorProfile: 0, convertedJPEG: null };
    self.postMessage(data.request ? { id: data.id, result } : { id: data.id, ...result }, [bitmap]);
  } catch (error) {
    self.postMessage({ id: data.id, error: String(error) });
  }
};`;

// Stand-ins for Figma's modules, with what the patches look for in them
const CHUNK = `(self.rspackChunk_figma_web_bundler = self.rspackChunk_figma_web_bundler || []).push([[1], {
  11(e, t, n) {
    n.d(t, { Plain: () => Plain });
    class Plain {
      constructor(url) {
        this.next = 0; this.waiting = new Map();
        const blob = new Blob([\`try { importScripts("\${url}"); } catch (e) { postMessage({ workerUnavailable: true }) }\`], { type: "application/javascript" });
        this.worker = new Worker(URL.createObjectURL(blob)), this.worker.onmessage=e=>{ const d = e.data; const w = this.waiting.get(d.id); this.waiting.delete(d.id); w ? w(d) : d.bitmap?.close(); }
      }
      decode(array, type) { return new Promise((done) => { const id = this.next++; this.waiting.set(id, done); this.worker.postMessage({ array, type, id }); }); }
      cancel() { this.waiting.clear(); }
    }
  },
  12(e, t, n) {
    n.d(t, { Asking: () => Asking });
    class Asking {
      constructor(url) {
        this.next = 0; this.waiting = new Map();
        const blob = new Blob([\`self.onmessageerror = () => self.postMessage({ workerUnavailable: true }); try { importScripts(\${JSON.stringify(url)}); } catch (error) { self.postMessage({ workerUnavailable: true }); }\`], { type: "application/javascript" });
        this.worker = new Worker(URL.createObjectURL(blob)), this.worker.onmessage=e=>{ const d = e.data; if ("workerUnavailable" in d) return; const w = this.waiting.get(d.id); this.waiting.delete(d.id); w ? w(d.result) : d.result?.bitmap?.close(); }
      }
      decode(array, type) { return new Promise((done) => { const id = this.next++; this.waiting.set(id, done); this.worker.postMessage({ id, operation: "decode", request: { array, type } }, []); }); }
      cancel() { this.waiting.clear(); }
    }
  },
  13(e, t, n) {
    n.d(t, { ImageIo: () => io });
    const url = new URL("/decode-worker.js", location.href).href;
    const plain = new (n(11).Plain)(url), asking = new (n(12).Asking)(url);
    const io = {
      kind: "plain",
      cap: null,
      decodeImage(bytes, type, mostWide, mostHigh, bitmaps, capped, worker) { return this.decodeAsync(bytes, type, mostWide, mostHigh, bitmaps, capped, worker); },
      async decodeAsync(bytes, type, mostWide, mostHigh, bitmaps, capped, worker) {
        const { bitmap } = await (this.kind === "plain" ? plain : asking).decode(bytes, type);
        const { width, height } = bitmap;
        // The viewer's limit as the image arrives, but for long ones of under
        // half the pixels it allows
        const cap = capped ? this.cap() : 0;
        const most = [mostWide, mostHigh].map((m) => Math.min(m || Infinity, cap || Infinity));
        const long = capped && width * height < (most[0] * most[1]) / 2 && most[0] < Infinity;
        const scale = long ? 1 : Math.min(1, most[0] / width, most[1] / height);
        if (bitmaps && scale === 1) return { bitmap, width, height };
        const canvas = new OffscreenCanvas(Math.round(width * scale), Math.round(height * scale));
        const context = canvas.getContext("2d");
        context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
        bitmap.close();
        return { rgba: new Uint8Array(context.getImageData(0, 0, canvas.width, canvas.height).data.buffer), width: canvas.width, height: canvas.height };
      },
      cancelCurrentImageWorkers() { plain.cancel(); asking.cancel(); },
    };
  },
  14(e, t, n) {
    n.d(t, { Publisher: () => Publisher });
    class Publisher {
      constructor(name) { this.name = name; this.abandoned = 0; this.published = []; }
      abandonInFlightDecodes(){ this.abandoned++; }
      _publishWhenDecoded(a, b, c) { return this._attemptPublish(a, b, c); }
      _attemptPublish(a,b,c){ this.published.push(c); return !0; }
    }
  },
  15(e, t, n) {
    n.d(t, { copies: () => copies });
    const viewer = { most: 4096, maxImageDecodeSizeForViewer() { return this.most; } }, all = { viewer };
    const tell = (cap) => (n(13).ImageIo.cap = cap);
    (0,tell)(()=>all.viewer?.maxImageDecodeSizeForViewer());
    const copies = { viewer, publishDecodedImage(e,r,t){ return r?structuredClone(t):t } };
  },
}]);`;

// What runs in the page, each check by name
const CHECKS = async () => {
  const made = {};
  const n = (id) => {
    if (made[id]) return made[id];
    const chunk = window.rspackChunk_figma_web_bundler.find((c) => c[1][id]);
    chunk[1][id]({ exports: (made[id] = {}) }, made[id], n);
    return made[id];
  };
  n.d = (to, getters) => { for (const key in getters) Object.defineProperty(to, key, { enumerable: true, get: getters[key] }); };
  const io = n(13).ImageIo;
  const { Publisher } = n(14);
  const { copies } = n(15);
  const hook = window.__ligmaHook;
  const checks = [];
  const check = async (name, run) => {
    try {
      const said = await run();
      checks.push([name, null, said ?? ""]);
    } catch (error) {
      checks.push([name, String(error?.message ?? error), ""]);
    }
  };
  const is = (value, expected, what) => {
    if (JSON.stringify(value) !== JSON.stringify(expected)) throw new Error(`${what}: ${JSON.stringify(value)}, not ${JSON.stringify(expected)}`);
  };
  const ok = (value, what) => { if (!value) throw new Error(what); };
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const native = { width: Object.getOwnPropertyDescriptor(ImageBitmap.prototype, "width").get, height: Object.getOwnPropertyDescriptor(ImageBitmap.prototype, "height").get };
  const real = (bitmap) => [native.width.call(bitmap), native.height.call(bitmap)];
  const plainly = { premultiplyAlpha: "none", colorSpaceConversion: "none" };

  // A picture of its own for each `seed`, with fine detail and, when `clear`,
  // see-through parts, as a file
  let seeds = 0;
  const files = new Map();
  const picture = async (width, height, { clear = false, type = "image/png" } = {}) => {
    const canvas = new OffscreenCanvas(width, height);
    const context = canvas.getContext("2d");
    const seed = ++seeds;
    const wash = context.createLinearGradient(0, 0, width, height);
    wash.addColorStop(0, `hsl(${(seed * 47) % 360} 80% 50% / ${clear ? 0.2 : 1})`);
    wash.addColorStop(1, `hsl(${(seed * 47 + 160) % 360} 70% 40%)`);
    context.fillStyle = wash;
    context.fillRect(0, 0, width, height);
    for (let i = 0; i < 160; i++) {
      context.fillStyle = `hsl(${(i * 31 + seed) % 360} 90% ${30 + (i % 50)}%)`;
      context.fillRect((i * 97 * seed) % width, (i * 61) % height, 1 + (i % 9) * (width / 200), 1 + (i % 5) * (height / 150));
    }
    const bytes = new Uint8Array(await (await canvas.convertToBlob({ type, quality: 0.9 })).arrayBuffer());
    const hash = [...new Uint8Array(await crypto.subtle.digest("SHA-1", bytes))].map((b) => b.toString(16).padStart(2, "0")).join("");
    files.set(hash, bytes);
    return { bytes, hash, type };
  };
  let fetched = [];
  window.figma = { getImageByHash: (hash) => (fetched.push(hash), files.has(hash) ? { getBytesAsync: async () => files.get(hash).slice() } : null) };

  const readBitmap = (bitmap) => {
    const [width, height] = real(bitmap);
    const canvas = new OffscreenCanvas(width, height);
    const context = canvas.getContext("2d", { willReadFrequently: true });
    context.drawImage(bitmap, 0, 0);
    return context.getImageData(0, 0, width, height).data;
  };
  // The most any two values differ by
  const apart = (a, b) => {
    if (a.length !== b.length) return Infinity;
    let most = 0;
    for (let i = 0; i < a.length; i++) most = Math.max(most, Math.abs(a[i] - b[i]));
    return most;
  };
  const wholeOf = ({ bytes, type }) => createImageBitmap(new Blob([bytes], { type }), plainly);
  const shrunk = async (file, most) => {
    const bitmap = await wholeOf(file);
    const scale = most / Math.max(bitmap.width, bitmap.height);
    return createImageBitmap(bitmap, { resizeWidth: Math.round(bitmap.width * scale), resizeHeight: Math.round(bitmap.height * scale), resizeQuality: "high", ...plainly });
  };
  // As Figma asks for nearly all of a file's images
  const decode = (file, most = 0) => io.decodeImage(file.bytes, file.type, most, most, true, true, true);

  const adapter = await navigator.gpu.requestAdapter();
  const device = await adapter.requestDevice();
  const errors = [];
  device.onuncapturederror = (event) => errors.push(event.error.message);
  const usage = GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST | GPUTextureUsage.COPY_SRC | GPUTextureUsage.RENDER_ATTACHMENT;
  const textured = (bitmap, label = "Image") => {
    const size = [bitmap.width, bitmap.height];
    const texture = device.createTexture({ label, size, format: "rgba8unorm", usage });
    device.queue.copyExternalImageToTexture({ source: bitmap }, { texture }, size);
    return texture;
  };
  const readTexture = async (texture, width, height) => {
    const row = Math.ceil((width * 4) / 256) * 256;
    const buffer = device.createBuffer({ size: row * height, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ });
    const encoder = device.createCommandEncoder();
    encoder.copyTextureToBuffer({ texture }, { buffer, bytesPerRow: row }, [width, height]);
    device.queue.submit([encoder.finish()]);
    await buffer.mapAsync(GPUMapMode.READ);
    const from = new Uint8Array(buffer.getMappedRange());
    const out = new Uint8ClampedArray(width * height * 4);
    for (let y = 0; y < height; y++) out.set(from.subarray(y * row, y * row + width * 4), y * width * 4);
    buffer.destroy();
    return out;
  };
  // As the smaller copy of a file is, once it's in a texture
  const texturedWhole = async (bitmap) => {
    const [width, height] = real(bitmap);
    const texture = device.createTexture({ label: "Compared", size: [width, height], format: "rgba8unorm", usage });
    device.queue.copyExternalImageToTexture({ source: bitmap }, { texture }, [width, height]);
    return readTexture(texture, width, height);
  };

  for (const kind of ["plain", "asking"]) {
    await check(`an image decoded in Figma's ${kind} worker says its own size and is kept at 1024`, async () => {
      io.kind = kind;
      const there = hook.images.there;
      const file = await picture(1920, 1080, { clear: true });
      const { bitmap, width, height } = await decode(file);
      is([width, height, bitmap.width, bitmap.height], [1920, 1080, 1920, 1080], "its size");
      is(real(bitmap), [1024, 576], "its pixels");
      is(hook.images.there - there, 1, "made in the worker");
      is(apart(readBitmap(bitmap), readBitmap(await shrunk(file, 1024))), 0, "apart from one made in the page");
    });
  }
  await check("tall and small images come at the size they're kept", async () => {
    for (const [width, height, pixels] of [[500, 3000, [171, 1024]], [600, 400, [600, 400]], [100, 90, [100, 90]], [4096, 1, [1024, 1]]]) {
      const { bitmap } = await decode(await picture(width, height));
      is([bitmap.width, bitmap.height], [width, height], "its size");
      is(real(bitmap), pixels, `pixels of ${width}x${height}`);
    }
  });
  await check("one Figma wants smaller is made so from the whole", async () => {
    const file = await picture(3000, 2000, { type: "image/jpeg" });
    const { rgba, width, height } = await decode(file, 1500);
    is([width, height], [1500, 1000], "its size");
    const canvas = new OffscreenCanvas(1500, 1000);
    const context = canvas.getContext("2d");
    context.drawImage(await wholeOf(file), 0, 0, 1500, 1000);
    is(apart(rgba, context.getImageData(0, 0, 1500, 1000).data), 0, "apart from Figma's");
  });
  await check("so is one larger than Figma's viewer takes, but for a long one", async () => {
    copies.viewer.most = 1200;
    try {
      const { rgba, width, height } = await decode(await picture(1800, 1500));
      is([width, height, !!rgba], [1200, 1000, true], "its size");
      is(real((await decode(await picture(1600, 300))).bitmap), [1024, 192], "a long one's pixels");
      is(hook.images.twice, 0, "decoded twice");
    } finally {
      copies.viewer.most = 4096;
    }
  });
  await check("should the limit change as one's decoded, it's decoded again whole", async () => {
    const file = await picture(1800, 1500);
    const decoding = decode(file);
    copies.viewer.most = 1200;
    try {
      const { rgba, width, height } = await decoding;
      const canvas = new OffscreenCanvas(1200, 1000);
      const context = canvas.getContext("2d");
      context.drawImage(await wholeOf(file), 0, 0, 1200, 1000);
      is([width, height, hook.images.twice], [1200, 1000, 1], "its size, and decoded twice");
      is(apart(rgba, context.getImageData(0, 0, 1200, 1000).data), 0, "apart from Figma's");
    } finally {
      copies.viewer.most = 4096;
    }
  });
  await check("one that can't be decoded fails as it would, and the next still works", async () => {
    let failed = false;
    await decode({ bytes: new Uint8Array(64), type: "image/png" }).then((r) => (failed = !r?.bitmap), () => (failed = true));
    ok(failed, "it was decoded");
    is(real((await decode(await picture(1300, 900))).bitmap), [1024, 709], "the next one's pixels");
  });
  await check("the file's bytes are left with Figma", async () => {
    const file = await picture(1400, 700);
    const before = file.bytes.slice();
    await decode(file);
    is(apart(file.bytes, before), 0, "changed by");
  });
  await check("what's drawn with is the 1024 px copy, then exports get the whole", async () => {
    const file = await picture(1800, 1200, { clear: true });
    const { bitmap } = await decode(file);
    const texture = textured(bitmap);
    bitmap.close();
    is([texture.width, texture.height], [1800, 1200], "the texture's size to Figma");
    const small = await shrunk(file, 1024);
    is(apart(await readTexture(texture, ...real(small)), await texturedWhole(small)), 0, "apart from the 1024 px copy");
    await hook.imagesNeeded(() => [file.hash], "export");
    const whole = await wholeOf(file);
    is(apart(await readTexture(texture, 1800, 1200), await texturedWhole(whole)), 0, "apart from the whole, after an export asks");
  });
  await check("one not drawn with for 5 s is kept at 128 px, and still whole for an export", async () => {
    const files = [await picture(1700, 1100), await picture(1700, 1100, { clear: true })];
    const textures = [];
    for (const file of files) {
      const { bitmap } = await decode(file);
      textures.push(textured(bitmap));
      bitmap.close();
    }
    const kept = hook.images.keptMB;
    await wait(5600);
    ok(hook.images.keptMB < kept, `still ${hook.images.keptMB} MB kept of ${kept}`);
    const small = await shrunk(files[0], 128);
    is(apart(await readTexture(textures[0], ...real(small)), await texturedWhole(small)), 0, "apart from the 128 px copy");
    await hook.imagesNeeded(() => [files[1].hash], "export");
    is(apart(await readTexture(textures[1], 1700, 1100), await texturedWhole(await wholeOf(files[1]))), 0, "apart from the whole");
  });
  await check("a texture Ligma doesn't stand in for gets the whole", async () => {
    const file = await picture(1600, 1000);
    const { bitmap } = await decode(file);
    const before = hook.images.stretched;
    const texture = textured(bitmap, "Something else");
    const whole = await texturedWhole(await wholeOf(file));
    ok(apart(await readTexture(texture, 1600, 1000), new Uint8ClampedArray(whole.length)) > 0, "nothing's drawn at first");
    is(hook.images.stretched - before, 1, "stretched at first");
    for (let i = 0; i < 40 && apart(await readTexture(texture, 1600, 1000), whole); i++) await wait(50);
    is(apart(await readTexture(texture, 1600, 1000), whole), 0, "apart from the whole");
  });
  await check("Figma's copy for its own renderer isn't made while Ligma draws", async () => {
    const { bitmap } = await decode(await picture(1500, 900));
    const publisher = new Publisher("main");
    const copy = copies.publishDecodedImage(0, true, bitmap);
    ok(!(copy instanceof ImageBitmap), "it was copied");
    publisher._attemptPublish(1, 2, { kind: "pixels", decoded: { image: copy } });
    is(publisher.published.length, 0, "given to Figma's renderer");
    ok(hook.skipped.has(publisher), "not kept to hand over later");
    is(real(bitmap), [1024, 614], "the page's own");
  });
  await check("switched to Figma's renderer, it's only given whole images", async () => {
    const early = (await decode(await picture(1500, 900))).bitmap;
    const waiting = copies.publishDecodedImage(0, true, early);
    hook.toWorker = true;
    try {
      const publisher = new Publisher("late");
      for (const image of [waiting, copies.publishDecodedImage(0, true, early)]) publisher._attemptPublish(1, 2, { kind: "pixels", decoded: { image } });
      await wait(0);
      is([publisher.published.length, publisher.abandoned], [0, 2], "given to it, and decoded again");
      const file = await picture(1500, 900);
      const { bitmap } = await decode(file);
      is(real(bitmap), [1500, 900], "pixels of one decoded since");
      const image = copies.publishDecodedImage(0, true, bitmap);
      publisher._attemptPublish(1, 2, { kind: "pixels", decoded: { image } });
      is(publisher.published.length, 1, "given to it since");
      is(apart(readBitmap(image), readBitmap(await wholeOf(file))), 0, "apart from the whole");
    } finally {
      hook.toWorker = false;
    }
  });
  await check("images Figma gave up on don't pile up", async () => {
    const files = await Promise.all([1, 2, 3].map(() => picture(1500, 900)));
    const closed = [];
    const close = ImageBitmap.prototype.close;
    ImageBitmap.prototype.close = function () { closed.push(real(this)[0]); return close.call(this); };
    for (const file of files) decode(file);
    io.cancelCurrentImageWorkers();
    await decode(await picture(200, 200));
    const large = () => closed.filter((width) => width === 1024).length;
    for (let i = 0; i < 40 && large() < 3; i++) await wait(50);
    ImageBitmap.prototype.close = close;
    is(large(), 3, "closed");
  });
  await check("what Figma destroys is freed once it's done, by giving the GPU something to do once", async () => {
    const submit = device.queue.submit;
    let submits = 0;
    device.queue.submit = function (...args) {
      submits++;
      return submit.apply(this, args);
    };
    const textures = Array.from({ length: 5 }, () => device.createTexture({ label: "TileAtlas", size: [256, 256], format: "rgba8unorm", usage }));
    for (const texture of textures) {
      texture.destroy();
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    is(submits, 0, "submits while it's destroying");
    await new Promise((resolve) => setTimeout(resolve, 1200));
    delete device.queue.submit;
    is(submits, 1, "submits after");
  });
  await check("nothing went wrong on the GPU", async () => {
    await device.queue.onSubmittedWorkDone();
    is(errors, [], "its errors");
    is(hook.images.failed, 0, "failed copies");
  });

  // The time images as large as a photo take of the page, for the one who
  // measures it
  const many = [];
  for (let i = 0; i < 40; i++) many.push(await picture(1920, 1080, { type: "image/jpeg" }));
  window.__many = async () => {
    const textures = [];
    await Promise.all(many.map(async (file) => {
      const { bitmap } = await decode(file);
      textures.push(textured(bitmap));
      copies.publishDecodedImage(0, true, bitmap)?.close();
      bitmap.close();
    }));
    await wait(5600);
    window.__textures = textures;
    return many.length;
  };
  return checks;
};

const profile = fs.mkdtempSync(path.join(os.tmpdir(), "ligma-images-"));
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
    // On the CPU, so it's the same everywhere and leaves the GPU be
    "--use-webgpu-adapter=swiftshader",
    "--enable-unsafe-webgpu",
    "--enable-unsafe-swiftshader",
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
  const pages = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
  const socket = new WebSocket(pages.find((p) => p.type === "page").webSocketDebuggerUrl);
  await new Promise((resolve, reject) => ((socket.onopen = resolve), (socket.onerror = reject)));
  let ids = 0;
  const waiting = new Map();
  const send = (method, params = {}) =>
    new Promise((resolve, reject) => {
      waiting.set(++ids, { resolve, reject });
      socket.send(JSON.stringify({ id: ids, method, params }));
    });
  const answer = (requestId, type, body) =>
    send("Fetch.fulfillRequest", { requestId, responseCode: 200, responseHeaders: [{ name: "content-type", value: type }], body: Buffer.from(body).toString("base64") });
  let loaded;
  const load = new Promise((resolve) => (loaded = resolve));
  socket.onmessage = ({ data }) => {
    const { id, method, params, result, error } = JSON.parse(data);
    if (id) {
      const { resolve, reject } = waiting.get(id);
      waiting.delete(id);
      return error ? reject(new Error(error.message)) : resolve(result);
    }
    if (method === "Page.loadEventFired") loaded();
    if (method !== "Fetch.requestPaused") return;
    const { pathname } = new URL(params.request.url);
    if (pathname === "/chunk.js") answer(params.requestId, "text/javascript", CHUNK);
    else if (pathname === "/decode-worker.js") answer(params.requestId, "text/javascript", WORKER);
    else if (pathname === "/design/test") answer(params.requestId, "text/html", '<!doctype html><title>Images</title><script src="/chunk.js"></script>');
    else if (pathname.includes("/img/")) answer(params.requestId, "image/png", "a photo");
    else send("Fetch.failRequest", { requestId: params.requestId, errorReason: "Aborted" });
  };
  const evaluate = async (expression) => {
    const { result, exceptionDetails } = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  };
  await send("Page.enable");
  await send("Fetch.enable", { patterns: [{ urlPattern: "*" }] });
  await send("Page.addScriptToEvaluateOnNewDocument", { source: modules });
  await send("Page.addScriptToEvaluateOnNewDocument", { source: hook });
  await send("Page.navigate", { url: "https://www.figma.com/design/test" });
  await load;
  const checks = await evaluate(`(${CHECKS})()`);

  await send("Performance.enable");
  const busy = async () => (await send("Performance.getMetrics")).metrics.find((m) => m.name === "TaskDuration").value * 1000;
  const before = await busy();
  const count = await evaluate("window.__many()");
  const each = (await busy()) - before;
  // Made smaller in the page, each took 10 ms or more
  const most = 5;
  checks.push([`${count} photos hold the page up under ${most} ms each`, each / count < most ? null : `${(each / count).toFixed(1)} ms each`, `${(each / count).toFixed(1)} ms`]);

  // Figma's told of images as they come, but for while the view moves
  await evaluate(page);
  const told = await evaluate(`(async () => {
    const still = window.__ligmaHook.still;
    let rested;
    const get = async (name) => {
      const request = new XMLHttpRequest();
      const events = [];
      const came = new Promise((resolve) => {
        request.open("GET", "/figma-alpha/img/0123/4567/" + name.repeat(32));
        request.responseType = "arraybuffer";
        request.addEventListener("load", () => events.push("load " + request.response.byteLength));
        request.onreadystatechange = () => request.readyState === 4 && events.push("done");
        request.addEventListener("loadend", () => resolve(events.push("end")));
      });
      request.send();
      return { request, events, came };
    };
    const first = await get("a");
    await first.came;
    window.__ligmaHook.still = () => new Promise((resolve) => (rested = resolve));
    const moving = await get("b");
    const left = await get("c");
    for (let i = 0; i < 100 && (moving.request.readyState !== 4 || left.request.readyState !== 4); i++) await new Promise((resolve) => setTimeout(resolve, 20));
    await new Promise((resolve) => setTimeout(resolve, 50));
    const before = moving.events.length + left.events.length;
    window.__ligmaHook.still = still;
    rested();
    await Promise.race([moving.came, left.came]);
    return [first.events, before, moving.events.length ? moving.events : left.events];
  })()`);
  const once = ["done", "load 7", "end"];
  checks.push(["Figma's told an image has come once the view's still", JSON.stringify(told) === JSON.stringify([once, 0, once]) ? null : JSON.stringify(told)]);

  for (const [name, error, said] of checks) {
    if (error) failed++;
    console.log(`${error ? "FAILED" : "passed"}  ${name}${error ? `\n        ${error}` : said ? ` (${said})` : ""}`);
  }
  console.log(failed ? `${failed} of ${checks.length} failed` : `all ${checks.length} passed`);
  await send("Browser.close").catch(() => {});
} finally {
  running.kill();
  await wait(300);
  try {
    fs.rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  } catch {}
}
process.exit(failed ? 1 : 0);
