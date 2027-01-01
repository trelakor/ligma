// The images Figma decodes, made smaller in its own worker as Ligma draws the
// canvas, against stand-ins for the parts of Figma that `page_hook.js`
// patches, in a hidden browser of the computer's that reaches no network:
//
//   npm run test:images
//
// What Figma, exports and its own renderer then get must be what they'd have
// got before, and Figma's page mustn't be held up by it. Takes another
// page_hook.js to run instead, to compare with. `BROWSER` picks the browser,
// `GPU=1` runs it on the computer's GPU. What's checked of the textures
// Figma's done with (`PARKING`) runs in a tab of its own meanwhile
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawn } from "node:child_process";

const root = path.join(import.meta.dirname, "..");
const read = (file) => fs.readFileSync(file, "utf8").replace(/\r\n/g, "\n");
const hook = read(process.argv[2] ?? path.join(root, "src-tauri/src/native_renderer/page_hook.js"));
const counting = read(path.join(root, "src-tauri/src/native_renderer/gpu_count.js"));
// Without the 10 s wait before textures not used are let go of
const hasty = hook.replace("const PARK_AFTER = 10000;", "const PARK_AFTER = 400;");
if (hasty === hook) console.warn("PARK_AFTER isn't where it was in page_hook.js");
const page = read(path.join(root, "src-tauri/src/native_renderer/page.js"));
const modules = read(path.join(root, "src-tauri/src/modules.rs")).match(/const PAGE_JS: &str = r##"([\s\S]*?)"##;/)?.[1].replace("__LIGMA_COUNT_ALL__", "false");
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
  17(e, t, n) {
    n.d(t, { Images: () => Images, Layer: () => Layer });
    const all = { Bindings: { findImagesUnder: (at, root) => root.flatMap((layer) => (layer.hashes ? layer : Layer.all.get(layer)).hashes) }, Documents: { getMutableActiveDocument: () => ({}) } };
    // Figma's own loading: done as all its downloads are, each made once
    class Images {
      unresolvedImagesUnder(e,t,n){ const r=n??all.Documents?.getMutableActiveDocument(); return all.Bindings?.findImagesUnder(r,e,t) }
      loadAllImagesUnder(e,t,n,r=null,i,a={}){return Promise.all(e.map((id)=>{const l=Layer.all.get(id);return l.loading??=l.load?.()})).then(()=>({ totalImages: 0 }))}
    }
    // A layer, its images' hashes, and what draws it once they're loaded. One
    // exported with what's around it has its page's loaded
    class Layer {
      static all = new Map();
      constructor(hashes, draw, id = String(Layer.all.size)) { Object.assign(this, { hashes, draw, id }); Layer.all.set(id, this); this.images = new Images(); }
      get guid() { return this.id; }
      under(e) { return [e?.exportSettings?.some((one) => one.contentsOnly === !1) ? this.page : this.id]; }
      async loadImagesAndExport(e){await this.images.loadAllImagesUnder(this.under(e),0,"plugins.loadImagesAndExport");return this.draw(e)}
      async loadImagesAndExportWithMetadata(e){await this.images.loadAllImagesUnder(this.under(e),0,"plugins.loadImagesAndExport");return{data:await this.draw(e)}}
    }
  },
  // What Figma's own menus and panels export with: \`begin\` loads the images,
  // unless it's cancelled meanwhile, and what draws them says when it has
  18(e, t, n) {
    n.d(t, { app: () => app, Picker: () => Picker, begin: () => begin });
    const app = {
      onDirectExportCompleted(){(0,Object.is)({id:"export_completed"})},
      async writeDataToClipboard(e,t,n=!1){ return !0 }
    };
    class Picker {
      constructor(){this.closed=!1,this.exportItemsWithFullscreen=async(e,t)=>{if(this.closed)return;await t()},this.ready=!0}
    }
    const log = { sx() {} };
    const begin = async(e,t)=>{let {completeSaveAction:a,nodesToLoad:s,reason:o,savePartialCopy:d=!1}=e;await new (n(17).Images)().loadAllImagesUnder(s,0,o);t()?await a():(0,log.sx)("File Export V1 Canceled",{attemptId:1})};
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
    return createImageBitmap(bitmap, { resizeWidth: Math.max(1, Math.round(bitmap.width * scale)), resizeHeight: Math.max(1, Math.round(bitmap.height * scale)), resizeQuality: "high", ...plainly });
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
  // Exports as Figma runs them, each drawn once the check says so. The hook's
  // waits are run by the check too, so none takes as long as it's for
  const { Images, Layer } = n(17);
  const setTimer = window.setTimeout;
  const stopTimer = window.clearTimeout;
  let timers = new Map();
  const later = async () => {
    const due = [...timers.values()];
    timers.clear();
    for (const run of due) run();
    // Whatever's made smaller, made
    await wait(150);
  };
  const slowly = async (run) => {
    timers = new Map();
    window.setTimeout = (run, ms, ...rest) => {
      if (!(ms >= 1000)) return setTimer(run, ms, ...rest);
      const id = setTimer(() => {}, 0);
      timers.set(id, () => run(...rest));
      return id;
    };
    window.clearTimeout = (id) => (timers.delete(id), stopTimer(id));
    try {
      return await run();
    } finally {
      window.setTimeout = setTimer;
      window.clearTimeout = stopTimer;
    }
  };
  const signal = () => {
    let done;
    const told = new Promise((resolve, reject) => (done = { resolve, reject }));
    return Object.assign(told, done);
  };
  const imaged = async (width = 1500, height = 900) => {
    const file = await picture(width, height, { clear: true });
    const { bitmap } = await decode(file);
    const texture = textured(bitmap);
    bitmap.close();
    return { ...file, width, height, texture };
  };
  // Every pixel of the image as it's drawn, against what Figma alone draws
  const sharp = async (image, drawn) => is(apart(drawn, await texturedWhole(await wholeOf(image))), 0, "apart from what Figma alone draws");
  const drawnAs = (image) => readTexture(image.texture, image.width, image.height);
  // For one under 1024 px, as larger ones get there in two steps
  const small = async (image) => {
    const least = await shrunk(image, 128);
    is(apart(await readTexture(image.texture, ...real(least)), await texturedWhole(least)), 0, "apart from the 128 px copy");
  };
  for (const [name, start] of [
    ["exportAsync", (layer) => layer.loadImagesAndExport({})],
    ["an export with its size", async (layer) => (await layer.loadImagesAndExportWithMetadata({})).data],
    ["Figma's Export button and copying as PNG", async (layer) => (await layer.images.loadAllImagesUnder([layer.id], 0, "menu"), layer.draw())],
  ])
    await check(`${name} draws whole images, however long after they're loaded`, () =>
      slowly(async () => {
        // One brought back, and one that's still whole as it's asked for
        const image = await imaged();
        const little = await imaged(700, 500);
        await later();
        const late = await imaged(700, 500);
        const ready = signal();
        const layer = new Layer([image.hash, little.hash, late.hash], async () => (await ready, [await drawnAs(image), await drawnAs(little), await drawnAs(late)]));
        const exported = start(layer);
        await wait(300);
        for (let i = 0; i < 4; i++) await later();
        ready.resolve();
        const drawn = await exported;
        for (const [i, one] of [image, little, late].entries()) await sharp(one, drawn[i]);
      }),
    );
  const { app, Picker, begin } = n(18);
  const picker = new Picker();
  for (const [name, reason, run] of [
    ["Figma's Export button", "export-selected-exportables-direct", async (draw) => (await draw(), app.onDirectExportCompleted())],
    ["copying as PNG", "copy for export", async (draw) => (await draw(), app.writeDataToClipboard("image/png", new Uint8Array(4)))],
    ["Figma's export window", "export-picker", (draw) => picker.exportItemsWithFullscreen([], draw)],
  ])
    await check(`images ${name} never draws are whole till it's over, and no longer`, () =>
      slowly(async () => {
        const [first, second, third] = [await imaged(1000, 700), await imaged(1000, 700), await imaged(1000, 700)];
        await later();
        const ready = [signal(), signal()];
        const start = (image, draw, going = () => true) => begin({ completeSaveAction: () => run(draw), nodesToLoad: [new Layer([image.hash]).id], reason }, going);
        const { restored } = hook.images;
        const one = start(first, () => ready[0]);
        await wait(200);
        // Another begun before that's over, which draws its image later
        const two = start(second, async () => (await ready[1], sharp(second, await drawnAs(second))));
        await wait(200);
        is(hook.images.restored - restored, 2, "brought back");
        ready[0].resolve();
        await one;
        for (let i = 0; i < 3; i++) await later();
        await small(first);
        ready[1].resolve();
        await two;
        const [cancelled, last] = [await imaged(1000, 700), await imaged(1000, 700)];
        await later();
        await start(cancelled, null, () => false);
        await start(last, () => {});
        await later();
        await small(cancelled);
        await small(last);
        // One that fails as it draws is over once another is
        await start(third, async () => { throw new Error("failed"); }).catch(() => {});
        await start(await imaged(1000, 700), () => {});
        await later();
        await small(third);
      }),
    );
  await check("an image a preview drew small is whole in an export after, with the bind group Figma's kept", () =>
    slowly(async () => {
      // A small copy large enough to be parked, and one that isn't
      for (const [width, height] of [[900, 900], [1400, 500]]) {
        const image = await imaged(width, height);
        await later();
        await later();
        const layout = device.createBindGroupLayout({ entries: [{ binding: 0, visibility: GPUShaderStage.FRAGMENT, texture: {} }] });
        const bound = device.createBindGroup({ layout, entries: [{ binding: 0, resource: image.texture.createView() }] });
        const module = device.createShaderModule({ code: `@group(0) @binding(0) var image: texture_2d<f32>;
          @vertex fn corner(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f { return vec4f(f32(i & 1) * 4 - 1, f32(i >> 1) * 4 - 1, 0, 1); }
          @fragment fn color(@builtin(position) at: vec4f) -> @location(0) vec4f { return textureLoad(image, vec2u(at.xy / vec2f(${width}, ${height}) * vec2f(textureDimensions(image))), 0); }` });
        const pipeline = device.createRenderPipeline({ layout: device.createPipelineLayout({ bindGroupLayouts: [layout] }), vertex: { module }, fragment: { module, targets: [{ format: "rgba8unorm" }] } });
        const draw = async () => {
          const target = device.createTexture({ label: "Drawn", size: [width, height], format: "rgba8unorm", usage });
          const encoder = device.createCommandEncoder();
          const pass = encoder.beginRenderPass({ colorAttachments: [{ view: target.createView(), loadOp: "clear", storeOp: "store" }] });
          pass.setPipeline(pipeline);
          pass.setBindGroup(0, bound);
          pass.draw(3);
          pass.end();
          device.queue.submit([encoder.finish()]);
          return readTexture(target, width, height);
        };
        ok(apart(await draw(), await texturedWhole(await wholeOf(image))) > 0, "the preview drew it whole");
        await sharp(image, await new Layer([image.hash], draw).loadImagesAndExport({}));
      }
    }),
  );
  await check("a section's export has the images of the layers it's drawn with whole", () =>
    slowly(async () => {
      const [own, over, near, far, hidden] = [await imaged(), await imaged(), await imaged(), await imaged(1000, 700), await imaged(1000, 700)];
      // One that Figma's not loaded yet
      const unloaded = await picture(1500, 900);
      await later();
      await later();
      const box = (x, y) => ({ x, y, width: 400, height: 300 });
      const page = { id: "page", type: "PAGE", children: [] };
      const put = (images, at, type, draw, visible = true) => {
        const layer = new Layer(images.map((image) => image.hash), draw);
        page.children.push({ id: layer.id, type, visible, parent: page, absoluteBoundingBox: at, absoluteRenderBounds: at });
        return layer;
      };
      put([over], box(300, 200), "GROUP");
      put([near], box(440, 0), "SECTION");
      put([far], box(2000, 0), "SECTION");
      let loaded = false;
      let after = null;
      put([unloaded], box(0, 340), "SECTION").load = async () => {
        after = loaded;
        const { bitmap } = await decode(unloaded);
        Object.assign(unloaded, { width: 1500, height: 900, texture: textured(bitmap) });
        bitmap.close();
      };
      put([hidden], box(0, 0), "GROUP", null, false);
      // A page of many, on a page that's never idle
      for (let i = 0; i < 1200; i++) put([], box(5000, i), "GROUP");
      const section = put([own], box(0, 0), "SECTION", async () => [await drawnAs(own), await drawnAs(over), await drawnAs(near), unloaded.texture && (await drawnAs(unloaded))]);
      section.load = async () => {
        await wait(500);
        loaded = true;
      };
      for (const layer of page.children) {
        const { absoluteBoundingBox: at } = layer;
        for (const bounds of ["absoluteBoundingBox", "absoluteRenderBounds"])
          Object.defineProperty(layer, bounds, { get: () => { for (const from = performance.now(); performance.now() - from < 0.03; ); return at; } });
      }
      window.figma.getNodeByIdAsync = async (id) => page.children.find((layer) => layer.id === id) ?? null;
      const { requestIdleCallback } = window;
      window.requestIdleCallback = (run) => setTimer(run, 1000, { didTimeout: true, timeRemaining: () => 0 });
      const began = performance.now();
      try {
        const drawn = await section.loadImagesAndExport({});
        const took = performance.now() - began;
        ok(took < 3000, `it took ${Math.round(took)} ms`);
        ok(unloaded.texture, "one near it wasn't loaded");
        ok(!after, "one near it was only loaded after the section's own");
        for (const [i, one] of [own, over, near, unloaded].entries()) await sharp(one, drawn[i]);
        await small(far);
        await small(hidden);
      } finally {
        delete window.figma.getNodeByIdAsync;
        window.requestIdleCallback = requestIdleCallback;
      }
    }),
  );
  // A page of layers, each of images at a place, in whatever holds them
  const paged = async (run) => {
    const all = [];
    const page = { type: "PAGE", children: [], ...new Layer([], null) };
    const put = (images, [x, y, width, height], { type = "GROUP", parent = page, draw = null, ...rest } = {}) => {
      const layer = new Layer(images.map((image) => image.hash), draw);
      layer.page = page.id;
      const at = { x, y, width, height };
      const fills = images.map((image) => ({ type: "IMAGE", imageHash: image.hash }));
      const one = { id: layer.id, type, visible: true, parent, fills, strokes: [], effects: [], absoluteBoundingBox: at, absoluteRenderBounds: at, ...rest, layer };
      if (type !== "RECTANGLE") one.children = [];
      parent.children.push(one);
      all.push(one);
      // Images are found under all that holds them
      for (let up = parent; up; up = up.parent) Layer.all.get(up.id).hashes.push(...layer.hashes);
      return one;
    };
    window.figma.getNodeByIdAsync = async (id) => (id === page.id ? page : (all.find((one) => one.id === id) ?? null));
    window.figma.currentPage = Object.assign(page, { selection: [] });
    try {
      return await slowly(() => run(put, page));
    } finally {
      delete window.figma.getNodeByIdAsync;
      delete window.figma.currentPage;
    }
  };
  for (const [name, start] of [
    ["exported", (layer) => layer.loadImagesAndExport({ exportSettings: [{ contentsOnly: false }] })],
    ["exported by Figma's Export button", async (layer, page) => {
      page.selection = [{ id: layer.id }];
      await layer.images.loadAllImagesUnder([page.id], 0, "export-selected-exportables-direct");
      return layer.draw();
    }],
  ])
    await check(`a layer ${name} with what's around it has the images drawn there whole, and none of the rest of its page`, () =>
      paged(async (put, page) => {
        const [own, over, behind, inside] = [await imaged(), await imaged(), await imaged(), await imaged()];
        const rest = [await imaged(1000, 700), await imaged(1000, 700), await imaged(1000, 700)];
        for (let i = 0; i < 3; i++) await later();
        // Two that came with the export, one of them drawn, and whole as it came
        const [fresh, came] = [await imaged(1000, 700), await imaged()];
        const holder = put([behind], [0, 0, 4000, 3000], { type: "FRAME" });
        const drawn = [own, over, behind, inside];
        const exported = put([own], [100, 100, 400, 300], { type: "RECTANGLE", parent: holder, draw: async () => {
          const pictures = await Promise.all([...drawn, fresh].map(drawnAs));
          await small(came);
          return pictures;
        } });
        put([fresh], [450, 100, 100, 100], { type: "RECTANGLE" });
        put([came], [6000, 0, 400, 300], { type: "RECTANGLE" });
        // One over it, in a frame much larger, along with one that's not
        const large = put([], [300, 0, 3600, 2900], { type: "FRAME" });
        put([over], [300, 200, 400, 300], { type: "RECTANGLE", parent: large });
        put([rest[0]], [3000, 2000, 400, 300], { type: "RECTANGLE", parent: large });
        put([rest[1]], [2000, 2000, 400, 300], { type: "RECTANGLE", parent: holder });
        put([rest[2]], [9000, 0, 400, 300], { type: "RECTANGLE" });
        // One drawn far outside the frame it's in
        const spilling = put([], [8000, 0, 100, 100], { type: "FRAME", clipsContent: false, absoluteRenderBounds: { x: 0, y: 0, width: 8100, height: 400 } });
        put([inside], [200, 100, 200, 200], { type: "RECTANGLE", parent: spilling });
        const { restored } = hook.images;
        const pictures = await start(exported.layer, page);
        for (const [i, image] of [...drawn, fresh].entries()) await sharp(image, pictures[i]);
        is(hook.images.restored - restored, drawn.length, "brought back whole");
        for (const image of rest) await small(image);
      }),
    );
  await check("images of a page that come while it's loaded for an export are kept at 128 px at once, but for those drawn, which aren't decoded again", () =>
    paged(async (put, page) => {
      const own = await imaged(1000, 700);
      const exported = put([own], [0, 0, 400, 300], { type: "RECTANGLE", draw: () => drawnAs(own) });
      Layer.all.get(page.id).load = async () => {
        await wait(100);
        const came = await imaged();
        await wait(50);
        await small(came);
      };
      const { restored } = hook.images;
      await sharp(own, await exported.layer.loadImagesAndExport({ exportSettings: [{ contentsOnly: false }] }));
      is(hook.images.restored - restored, 0, "brought back whole");
    }),
  );
  await check("a slice's export has the images of the layers under it whole", () =>
    paged(async (put) => {
      const [under, away] = [await imaged(), await imaged(1000, 700)];
      await later();
      await later();
      put([under], [0, 0, 800, 600], { type: "RECTANGLE" });
      put([away], [3000, 0, 800, 600], { type: "RECTANGLE" });
      const slice = put([], [100, 100, 200, 200], { type: "SLICE", draw: () => drawnAs(under) });
      await sharp(under, await slice.layer.loadImagesAndExport({ exportSettings: [{ contentsOnly: true }] }));
      await small(away);
    }),
  );
  await check("a copy of the file is saved, and a branch merged, without bringing any image back whole", () =>
    slowly(async () => {
      const image = await imaged(1000, 700);
      await later();
      const { restored } = hook.images;
      const layer = new Layer([image.hash]);
      for (const reason of ["save-as", "save-partial-copy", "merge.waitForImagesToLoad"]) await layer.images.loadAllImagesUnder([layer.id], 0, reason);
      is(hook.images.restored - restored, 0, "brought back");
      await later();
      await small(image);
      // One that's still whole isn't kept so either
      const late = await imaged(1000, 700);
      await layer.images.loadAllImagesUnder([new Layer([late.hash]).id], 0, "save-as");
      await later();
      await small(late);
    }),
  );
  await check("an export waits for its images, however slowly they come back", () =>
    slowly(async () => {
      const image = await imaged();
      await later();
      const coming = signal();
      const { getImageByHash } = window.figma;
      window.figma.getImageByHash = (hash) => ({ getBytesAsync: async () => (await coming, files.get(hash).slice()) });
      try {
        let done = false;
        const exported = new Layer([image.hash], () => drawnAs(image)).loadImagesAndExport({}).finally(() => (done = true));
        exported.catch(() => {});
        await wait(100);
        for (let i = 0; i < 4; i++) await later();
        ok(!done, "it went on without them");
        coming.resolve();
        await sharp(image, await exported);
      } finally {
        window.figma.getImageByHash = getImageByHash;
      }
    }),
  );
  await check("an export fails if an image can't be had, rather than draw it small", () =>
    slowly(async () => {
      const image = await imaged();
      await later();
      const { getImageByHash } = window.figma;
      window.figma.getImageByHash = () => ({ getBytesAsync: async () => { throw new Error("offline"); } });
      let drew = false;
      try {
        await new Layer([image.hash], () => (drew = true)).loadImagesAndExport({}).then(() => { throw new Error("it didn't fail"); }, () => {});
        ok(!drew, "it drew it");
      } finally {
        window.figma.getImageByHash = getImageByHash;
      }
      await sharp(image, await new Layer([image.hash], () => drawnAs(image)).loadImagesAndExport({}));
    }),
  );
  await check("of two exports at once, the one still going keeps its images whole", () =>
    slowly(async () => {
      const [first, both, second] = [await imaged(1000, 700), await imaged(), await imaged()];
      await later();
      const ready = [signal(), signal()];
      const one = new Layer([first.hash, both.hash], () => ready[0]).loadImagesAndExport({});
      await wait(200);
      const two = new Layer([both.hash, second.hash], async () => (await ready[1], [await drawnAs(both), await drawnAs(second)])).loadImagesAndExport({});
      await wait(200);
      ready[0].resolve();
      await one;
      for (let i = 0; i < 3; i++) await later();
      await small(first);
      ready[1].resolve();
      const drawn = await two;
      await sharp(both, drawn[0]);
      await sharp(second, drawn[1]);
    }),
  );
  await check("an export that fails, is cancelled or never draws an image leaves none whole", () =>
    slowly(async () => {
      for (const end of [(ready) => ready.reject(new Error("cancelled")), (ready) => ready.resolve()]) {
        const image = await imaged(1000, 700);
        await later();
        const { restored } = hook.images;
        const ready = signal();
        const exported = new Layer([image.hash], () => ready).loadImagesAndExport({});
        exported.catch(() => {});
        await wait(300);
        await later();
        is(hook.images.restored - restored, 1, "brought back");
        end(ready);
        await exported.catch(() => {});
        await later();
        await small(image);
      }
    }),
  );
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
  await check("one Figma's done with isn't held for its images", async () => {
    const publishers = Array.from({ length: 5 }, () => {
      const publisher = new Publisher("gone");
      publisher._attemptPublish(1, 2, { kind: "pixels", decoded: {} });
      return new WeakRef(publisher);
    });
    const held = () => publishers.filter((publisher) => publisher.deref()).length;
    for (let i = 0; i < 20 && held(); i++) await wait(20), gc();
    is(held(), 0, "held");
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
  await check("one it hands its worker as it is stays whole as Ligma lets go of its own", async () => {
    hook.toWorker = true;
    try {
      const file = await picture(1500, 900);
      const { bitmap } = await decode(file);
      const texture = textured(bitmap);
      const image = copies.publishDecodedImage(0, false, bitmap);
      for (let i = 0; i < 50 && real(bitmap)[0]; i++) await wait(20);
      is([real(bitmap)[0], real(image)], [0, [1500, 900]], "pixels of Ligma's, and of the worker's");
      is(apart(readBitmap(image), readBitmap(await wholeOf(file))), 0, "apart from the whole");
      texture.destroy();
      const other = (await decode(file)).bitmap;
      ok(copies.publishDecodedImage(0, false, other) === other, "one that isn't kept was copied");
    } finally {
      hook.toWorker = false;
    }
  });
  await check("where Figma draws its canvas in the page itself, images are left as it decodes and draws them", async () => {
    const held = document.createElement("div");
    const canvas = document.createElement("canvas");
    // Others it draws on, for thumbnails, say nothing of it
    ok(document.createElement("canvas").getContext("webgl2") && canvas.getContext("webgpu"), "no contexts");
    is(real((await decode(await picture(1500, 900))).bitmap)[0], 1024, "pixels of one before it's on the page");
    held.className = "gpu-view-content";
    held.append(canvas);
    document.body.append(held);
    const deferred = hook.images.deferred;
    try {
      const file = await picture(1500, 900);
      const { bitmap } = await decode(file);
      is(real(bitmap), [1500, 900], "its pixels");
      is(apart(await readTexture(textured(bitmap), 1500, 900), await texturedWhole(await wholeOf(file))), 0, "apart from the whole");
      is([hook.images.deferred - deferred, hook.toWorker], [0, true], "kept to draw later, and all handed over");
    } finally {
      held.remove();
      hook.toWorker = false;
    }
    is([real((await decode(await picture(1500, 900))).bitmap)[0], canvas.width > 0], [1024, true], "pixels of one once it's off the page");
  });
  await check("of many photos at once, no more than 48 MB are kept larger than 128 px, for Figma to be told of or draw", async () => {
    const file = await picture(1920, 1080, { type: "image/jpeg" });
    const COUNT = 60;
    const large = (bitmaps) => bitmaps.filter((bitmap) => real(bitmap)[0] === 1024).length;
    const most = Math.floor((48 << 20) / (1024 * 576 * 4));
    // The view on the move till all are decoded
    const { still } = hook;
    let rested;
    const resting = new Promise((resolve) => (rested = resolve));
    hook.still = () => resting;
    const there = hook.images.there;
    const decoding = Array.from({ length: COUNT }, () => decode(file));
    try {
      while (hook.images.there - there < COUNT) await wait(10);
      await wait(100);
    } finally {
      hook.still = still;
      rested();
    }
    const bitmaps = (await Promise.all(decoding)).map(({ bitmap }) => bitmap);
    is(bitmaps.every(({ width, height }) => width === 1920 && height === 1080), true, "their sizes to Figma");
    is(large(bitmaps), most, "kept at 1024 px till Figma's told");
    // Told of them at once, and drawn none of
    const before = hook.images.keptMB;
    const more = [];
    for (let i = 0; i < COUNT; i++) more.push((await decode(file)).bitmap);
    const textures = [...bitmaps, ...more].map((bitmap) => textured(bitmap));
    for (const bitmap of [...bitmaps, ...more]) bitmap.close();
    const kept = hook.images.keptMB - before;
    ok(kept < 60, `${kept} MB kept`);
    // The latest is as it was, and any is whole for an export
    const small = await shrunk(file, 1024);
    is(apart(await readTexture(textures.at(-1), 1024, 576), await texturedWhole(small)), 0, "apart from the 1024 px copy");
    await hook.imagesNeeded(() => [file.hash], "export");
    is(apart(await readTexture(textures[0], 1920, 1080), await texturedWhole(await wholeOf(file))), 0, "the first, apart from the whole");
    for (const texture of textures) texture.destroy();
    is(hook.images.keptMB <= before, true, `kept once they're gone: ${hook.images.keptMB} MB of ${before}`);
    return `${kept} MB of ${Math.round((COUNT * 2 * 1024 * 576 * 4) / 1e6)}`;
  });
  await check("the 128 px copies of photos take under half their pixels' bytes, and are drawn as they were", () =>
    slowly(async () => {
      const held = async (file, count = 1) => {
        const images = [];
        for (let i = 0; i < count; i++) {
          const { bitmap } = await decode(file);
          images.push({ ...file, texture: textured(bitmap) });
          bitmap.close();
        }
        return images;
      };
      const before = hook.images.keptMB;
      const photos = await held(await picture(640, 480, { type: "image/jpeg" }), 300);
      await later();
      const kept = hook.images.keptMB - before;
      const whole = Math.round((300 * 128 * 96 * 4) / 1e6);
      ok(kept < whole / 2, `${kept} MB kept of ${whole}`);
      // As a logo or a cut-out is: none of it around, some of it at the edges
      const cut = new OffscreenCanvas(640, 480);
      const round = cut.getContext("2d");
      for (let i = 0; i < 40; i++) {
        round.fillStyle = `hsl(${i * 31} 80% ${30 + i}% / ${i % 3 ? 1 : 0.4})`;
        round.beginPath();
        round.arc(320, 240, 200 - i * 4, 0, 7);
        round.fill();
      }
      // One of each kind: one color, a pixel high once small, hardly any color twice in
      // a row, that see-through, and see-through
      const flat = new OffscreenCanvas(300, 200);
      const noise = new OffscreenCanvas(256, 256);
      const fog = new OffscreenCanvas(256, 256);
      const [plain, dots, mist] = [flat, noise, fog].map((canvas) => canvas.getContext("2d"));
      plain.fillStyle = "#c08040";
      plain.fillRect(0, 0, 300, 200);
      const random = dots.createImageData(256, 256);
      let seed = 1;
      for (let i = 0; i < random.data.length; i++) random.data[i] = i % 4 === 3 ? 255 : (seed = (seed * 48271) % 2147483647) >> 8;
      dots.putImageData(random, 0, 0);
      // Of every alpha, more of it at the bottom
      for (let i = 3; i < random.data.length; i += 4) random.data[i] = i >> 10;
      mist.putImageData(random, 0, 0);
      const asFile = async (canvas) => {
        const type = "image/png";
        const bytes = new Uint8Array(await (await canvas.convertToBlob({ type })).arrayBuffer());
        return { bytes, type };
      };
      const cuts = await held(await asFile(cut), 100);
      await later();
      const both = hook.images.keptMB - before;
      ok(both - kept < whole / 6, `${both - kept} MB kept of ${Math.round(whole / 3)} of those see-through`);
      const others = [await asFile(flat), await asFile(noise), await asFile(fog), await picture(4096, 2), await picture(640, 480, { clear: true })];
      const all = [photos[0], photos.at(-1), cuts[0], cuts.at(-1)];
      for (const file of others) all.push(...(await held(file)));
      await later();
      for (const image of all) await small(image);
      const began = performance.now();
      for (const { texture } of photos.slice(1, 101)) device.createCommandEncoder().copyTextureToTexture({ texture }, { texture: device.createTexture({ size: [1, 1], format: "rgba8unorm", usage }) }, [1, 1]);
      const each = (performance.now() - began) / 100;
      for (const { texture } of [...photos, ...cuts, ...all]) texture.destroy();
      is(hook.images.keptMB <= before, true, `kept once they're gone: ${hook.images.keptMB} MB of ${before}`);
      return `${kept} MB of ${whole}, ${both - kept} of those see-through, ${each.toFixed(2)} ms to draw one`;
    }));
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

// Textures Figma's done with for now, let go of and brought back, against
// ones Ligma doesn't touch, made with `natives`
const NATIVES = `window.__natives = { createTexture: GPUDevice.prototype.createTexture, createBindGroup: GPUDevice.prototype.createBindGroup, setBindGroup: GPURenderPassEncoder.prototype.setBindGroup, beginRenderPass: GPUCommandEncoder.prototype.beginRenderPass, createView: GPUTexture.prototype.createView };`;
const PARKING = async () => {
  const natives = window.__natives;
  const { parked } = window.__ligmaHook;
  if (!parked) return [["textures Figma's done with are let go of", "none are", ""]];
  const checks = [];
  const is = (value, expected, what) => {
    if (JSON.stringify(value) !== JSON.stringify(expected)) throw new Error(`${what}: ${JSON.stringify(value)}, not ${JSON.stringify(expected)}`);
  };
  const ok = (value, what) => { if (!value) throw new Error(what); };
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const device = await (await navigator.gpu.requestAdapter()).requestDevice();
  const { queue } = device;
  const errors = [];
  device.onuncapturederror = (event) => errors.push(event.error.message);
  const U = GPUTextureUsage;
  const drawn = U.TEXTURE_BINDING | U.COPY_DST | U.RENDER_ATTACHMENT;

  // Each check's own, destroyed after it
  let made = [];
  const texture = (descriptor) => {
    const one = device.createTexture({ format: "rgba8unorm", usage: drawn, ...descriptor });
    made.push(one);
    return one;
  };
  // The same texture twice, Figma's and one that's never let go of
  const both = (descriptor) => {
    const full = { format: "rgba8unorm", usage: drawn, ...descriptor };
    const control = natives.createTexture.call(device, { ...full, usage: full.usage | U.COPY_SRC });
    made.push(control);
    return [texture(descriptor), control];
  };
  const check = async (name, run) => {
    try {
      checks.push([name, null, (await run()) ?? ""]);
    } catch (error) {
      checks.push([name, String(error?.message ?? error), ""]);
    }
    for (const one of made) one.destroy();
    made = [];
    for (let i = 0; i < 100 && parked.now; i++) await wait(20);
  };
  const allParked = async (count) => {
    for (let i = 0; i < 400 && parked.now !== count; i++) await wait(20);
    is(parked.now, count, "parked");
  };
  // Detail that packs to nothing smaller, each byte its own
  const detail = (i, seed) => (Math.imul(i + seed, 2654435761) >>> 13) & 0x7b;
  const dense = (width, height, bytes, seed) => Uint8Array.from({ length: width * height * bytes }, (_, i) => detail(i, seed));
  // Flat colors with a little of it between them, and parts that are blank
  const noise = (width, height, bytes, seed, blank = () => false) => {
    const out = new Uint8Array(width * height * bytes);
    for (let y = 0, i = 0; y < height; y++)
      for (let x = 0; x < width; x++)
        for (let b = 0; b < bytes; b++, i++)
          if (!blank(x, y)) out[i] = (x * bytes) % 256 < 20 || y % 50 < 2 ? detail(i, seed) : detail((((x * bytes) >> 8) + Math.floor(y / 50) * 7) * 4 + b, seed) | 1;
    return out;
  };
  const fill = (to, data, width, height, bytes, mipLevel = 0) => queue.writeTexture({ texture: to, mipLevel }, data, { bytesPerRow: width * bytes, rowsPerImage: height }, [width, height]);
  const read = async (from, bytes = 4, mipLevel = 0) => {
    const width = Math.max(1, from.width >> mipLevel);
    const height = Math.max(1, from.height >> mipLevel);
    const row = Math.ceil((width * bytes) / 256) * 256;
    const buffer = device.createBuffer({ size: row * height, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ });
    const encoder = device.createCommandEncoder();
    encoder.copyTextureToBuffer({ texture: from, mipLevel }, { buffer, bytesPerRow: row, rowsPerImage: height }, [width, height]);
    queue.submit([encoder.finish()]);
    await buffer.mapAsync(GPUMapMode.READ);
    const mapped = new Uint8Array(buffer.getMappedRange());
    const out = new Uint8Array(width * height * bytes);
    for (let y = 0; y < height; y++) out.set(mapped.subarray(y * row, y * row + width * bytes), y * width * bytes);
    buffer.destroy();
    return out;
  };
  const differ = (a, b) => a.length !== b.length || a.some((value, i) => value !== b[i]);
  const same = (a, b, what) => ok(!differ(a, b), `${what} differs`);
  const alike = async ([one, control], what, bytes = 4, level = 0) => {
    const pixels = await read(control, bytes, level);
    ok(pixels.some((value) => value), `${what} is blank`);
    same(await read(one, bytes, level), pixels, what);
  };

  const module = device.createShaderModule({
    code: `
      @group(0) @binding(0) var source: texture_2d<f32>;
      @vertex fn corner(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f { return vec4f(f32(i & 1u) * 4 - 1, f32(i >> 1u) * 4 - 1, 0, 1); }
      @fragment fn copied(@builtin(position) at: vec4f) -> @location(0) vec4f { return textureLoad(source, vec2u(at.xy) % textureDimensions(source), 0); }
      @fragment fn plain() -> @location(0) vec4f { return vec4f(0.2, 0.4, 0.6, 0.5); }
      @group(0) @binding(1) var<storage, read_write> sums: array<u32>;
      @compute @workgroup_size(64) fn sum(@builtin(global_invocation_id) id: vec3u) {
        let at = vec2u(id.x % 64, id.x / 64);
        sums[id.x] = pack4x8unorm(textureLoad(source, at, 0));
      }`,
  });
  const blend = { color: { srcFactor: "one", dstFactor: "one-minus-src-alpha" }, alpha: { srcFactor: "one", dstFactor: "one-minus-src-alpha" } };
  const pipeline = (entryPoint, more = {}, target = {}) => device.createRenderPipeline({ layout: "auto", vertex: { module }, fragment: { module, entryPoint, targets: [{ format: "rgba8unorm", ...target }] }, ...more });
  const copying = pipeline("copied");
  const washing = pipeline("plain", {}, { blend });
  const grouped = (view, layout = copying.getBindGroupLayout(0)) => device.createBindGroup({ layout, entries: [{ binding: 0, resource: view }] });
  const pass = (view, loadOp, run, more = {}) => {
    const encoder = device.createCommandEncoder();
    const drawing = encoder.beginRenderPass({ colorAttachments: [{ view, loadOp, storeOp: "store" }], ...more });
    run(drawing);
    drawing.end();
    queue.submit([encoder.finish()]);
  };
  const wash = (view, loadOp = "load") =>
    pass(view, loadOp, (drawing) => {
      drawing.setPipeline(washing);
      drawing.setScissorRect(40, 30, 100, 90);
      drawing.draw(3);
    });

  await check("a texture not used for a while is given back, and drawn with again as it was, with the bind group kept", async () => {
    const before = window.__ligmaGpuBytes;
    const from = texture({ size: [1143, 1143] });
    const target = texture({ size: { width: 700, height: 500 } });
    fill(from, noise(1143, 1143, 4, 1, (x, y) => x > 500 || y > 300), 1143, 1143, 4);
    const group = grouped(from.createView());
    const view = target.createView();
    const draw = () => pass(view, "clear", (drawing) => (drawing.setPipeline(copying), drawing.setBindGroup(0, group), drawing.draw(3)));
    draw();
    const pixels = await read(target);
    ok(pixels.some((value) => value), "nothing's drawn");
    const full = window.__ligmaGpuBytes - before;
    ok(full >= 1143 * 1143 * 4 + 700 * 500 * 4, `only ${full} bytes used`);
    await allParked(2);
    await wait(50);
    is(parked.kinds.unlabelled?.now, 2, "parked, by label");
    ok(window.__ligmaGpuBytes - before < full - 1143 * 1143 * 4, `${window.__ligmaGpuBytes - before} bytes still used of ${full}`);
    is([from.width, from.height, from.usage, from.format], [1143, 1143, drawn, "rgba8unorm"], "what it says of itself");
    const kept = parked.keptMB;
    for (let round = 0; round < 2; round++) {
      draw();
      same(await read(target), pixels, `draw ${round}`);
    }
    return `${(full / 1e6).toFixed(1)} MB off the GPU, ${kept.toFixed(2)} MB kept`;
  });
  await check("what's in a render target stays under what's drawn over it later", async () => {
    const pair = both({ size: [901, 600] });
    const data = noise(901, 600, 4, 2, (x, y) => (x >> 6) % 3 === 0 && y > 100);
    const views = pair.map((one) => (fill(one, data, 901, 600, 4), one.createView()));
    views.forEach((view) => wash(view));
    await allParked(1);
    views.forEach((view) => wash(view));
    await alike(pair, "a target drawn over");
    await allParked(1);
    views.forEach((view) => wash(view, "clear"));
    await alike(pair, "a target cleared");
    // Made while it's parked
    await allParked(1);
    pair.forEach((one) => wash(one.createView()));
    await alike(pair, "one seen through a new view");
  });
  await check("copies to and from a parked texture are right, in part too", async () => {
    const pairs = [3, 4, 5, 6].map((seed) => {
      const pair = both({ size: [512, 300], usage: drawn | U.COPY_SRC });
      pair.forEach((one) => fill(one, noise(512, 300, 4, seed), 512, 300, 4));
      return pair;
    });
    await allParked(4);
    const data = noise(256, 40, 4, 9);
    const bytes = device.createBuffer({ size: data.length, usage: GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST });
    queue.writeBuffer(bytes, 0, data);
    const canvas = new OffscreenCanvas(64, 64);
    const context = canvas.getContext("2d");
    context.fillStyle = "#38c";
    context.fillRect(0, 0, 64, 64);
    for (const side of [0, 1]) {
      const [a, b, c, d] = pairs.map((pair) => pair[side]);
      const encoder = device.createCommandEncoder();
      encoder.copyTextureToTexture({ texture: a, origin: [5, 6] }, { texture: b, origin: [70, 80] }, [130, 140]);
      encoder.copyBufferToTexture({ buffer: bytes, bytesPerRow: 1024 }, { texture: c, origin: { x: 9, y: 9 } }, [256, 40]);
      queue.submit([encoder.finish()]);
      queue.writeTexture({ texture: c, origin: [200, 200] }, data, { bytesPerRow: 1024 }, [256, 40]);
      queue.copyExternalImageToTexture({ source: canvas }, { texture: d, origin: [33, 44] }, [64, 64]);
    }
    for (const [i, pair] of pairs.entries()) await alike(pair, `texture ${i}`);
    bytes.destroy();
  });
  await check("so are those of other formats, sizes and smaller levels", async () => {
    const kinds = [["r8unorm", 1, 1003, 333, 1], ["rg8unorm", 2, 700, 130, 1], ["bgra8unorm", 4, 333, 777, 4], ["rgba8unorm", 4, 1030, 1100, 11], ["rgba16float", 8, 300, 200, 1]];
    const pairs = kinds.map(([format, bytes, width, height, mipLevelCount], seed) => {
      const pair = both({ size: [width, height], format, mipLevelCount, viewFormats: format === "rgba8unorm" ? ["rgba8unorm-srgb"] : [] });
      for (let level = 0; level < mipLevelCount; level++) {
        const [w, h] = [Math.max(1, width >> level), Math.max(1, height >> level)];
        const data = noise(w, h, bytes, seed + level + 1, (x) => x > 90 && x < 200);
        pair.forEach((one) => fill(one, data, w, h, bytes, level));
      }
      return pair;
    });
    await allParked(kinds.length);
    pairs[3][0].createView({ format: "rgba8unorm-srgb", baseMipLevel: 1, mipLevelCount: 1 });
    // The smallest levels can be a texel, which may be blank
    for (const [i, [format, bytes, , , levels]] of kinds.entries()) for (let level = 0; level < Math.min(levels, 7); level++) await alike(pairs[i], `${format} level ${level}`, bytes, level);
    const target = both({ size: [300, 300] });
    await allParked(kinds.length + 1);
    for (const side of [0, 1]) {
      const group = grouped(pairs[3][side].createView({ format: "rgba8unorm-srgb", baseMipLevel: 1, mipLevelCount: 1 }));
      pass(target[side].createView(), "clear", (drawing) => (drawing.setPipeline(copying), drawing.setBindGroup(0, group), drawing.draw(3)));
    }
    await alike(target, "one drawn from an sRGB view of a level");
  });
  await check("a stencil keeps what's in it", async () => {
    const face = (compare, passOp) => ({ compare, passOp });
    const stencil = (compare, passOp) => ({ format: "stencil8", stencilFront: face(compare, passOp), stencilBack: face(compare, passOp) });
    const setting = pipeline("plain", { depthStencil: stencil("always", "replace") });
    const testing = pipeline("plain", { depthStencil: stencil("equal", "keep") }, { blend });
    const stencils = both({ size: [512, 512], format: "stencil8", usage: U.RENDER_ATTACHMENT });
    const targets = both({ size: [512, 512] });
    const draw = (side, using, stencilLoadOp, scissor) =>
      pass(targets[side].createView(), "clear", (drawing) => {
        drawing.setPipeline(using);
        drawing.setStencilReference(7);
        drawing.setScissorRect(...scissor);
        drawing.draw(3);
      }, { depthStencilAttachment: { view: stencils[side].createView(), stencilLoadOp, stencilStoreOp: "store", stencilClearValue: 0 } });
    for (const side of [0, 1]) draw(side, setting, "clear", [50, 60, 200, 100]);
    await allParked(2);
    for (const side of [0, 1]) draw(side, testing, "load", [0, 0, 512, 512]);
    await alike(targets, "what's drawn through it");
    await allParked(2);
    for (const side of [0, 1]) draw(side, testing, "clear", [0, 0, 512, 512]);
    ok(!(await read(targets[0])).some((value) => value), "drawn through one that's cleared");
  });
  await check("a compute pass takes a parked one, and what's in a render bundle stays", async () => {
    const [one, bundled, target] = [1, 2, 3].map(() => texture({ size: [256, 256] }));
    const data = noise(256, 256, 4, 11);
    for (const to of [one, bundled]) fill(to, data, 256, 256, 4);
    const summing = device.createComputePipeline({ layout: "auto", compute: { module, entryPoint: "sum" } });
    const sums = device.createBuffer({ size: 4096 * 4, usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC });
    const group = device.createBindGroup({ layout: summing.getBindGroupLayout(0), entries: [{ binding: 0, resource: one.createView() }, { binding: 1, resource: { buffer: sums } }] });
    const bundling = device.createRenderBundleEncoder({ colorFormats: ["rgba8unorm"] });
    bundling.setPipeline(copying);
    bundling.setBindGroup(0, grouped(bundled.createView()));
    bundling.draw(3);
    const bundle = bundling.finish();
    await allParked(2);
    await wait(600);
    is(parked.now, 2, "parked, all but the one in the bundle");
    const out = device.createBuffer({ size: 4096 * 4, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST });
    const encoder = device.createCommandEncoder();
    const computing = encoder.beginComputePass();
    computing.setPipeline(summing);
    computing.setBindGroup(0, group);
    computing.dispatchWorkgroups(64);
    computing.end();
    encoder.copyBufferToBuffer(sums, 0, out, 0, 4096 * 4);
    queue.submit([encoder.finish()]);
    await out.mapAsync(GPUMapMode.READ);
    const summed = new Uint8Array(out.getMappedRange());
    for (let i = 0; i < 4096 * 4; i++) if (summed[i] !== data[Math.floor(i / 256) * 1024 + (i % 256)]) throw new Error(`the compute pass read ${summed[i]} at ${i}`);
    pass(target.createView(), "clear", (drawing) => drawing.executeBundles([bundle]));
    same(await read(target), data, "what the bundle drew");
    for (const buffer of [sums, out]) buffer.destroy();
  });
  await check("one an encoder has taken isn't parked till that's submitted, or Figma's dropped it", async () => {
    const pair = both({ size: [300, 300] });
    pair.forEach((one) => fill(one, noise(300, 300, 4, 12), 300, 300, 4));
    const encoders = pair.map((one) => {
      const encoder = device.createCommandEncoder();
      const drawing = encoder.beginRenderPass({ colorAttachments: [{ view: one.createView(), loadOp: "load", storeOp: "store" }] });
      drawing.setPipeline(washing);
      drawing.setScissorRect(10, 10, 50, 50);
      drawing.draw(3);
      drawing.end();
      return encoder;
    });
    await wait(1000);
    is(parked.now, 0, "parked with an encoder open");
    const commands = encoders.map((encoder) => encoder.finish());
    await wait(600);
    is(parked.now, 0, "parked with commands not submitted");
    queue.submit(commands);
    await allParked(1);
    await alike(pair, "what they drew");
    await allParked(1);
    (() => device.createCommandEncoder().copyTextureToTexture({ texture: pair[0] }, { texture: pair[1] }, [9, 9]))();
    await wait(600);
    is(parked.now, 0, "parked with one still held");
    for (let i = 0; i < 50 && !parked.now; i++) gc(), await wait(20);
    is(parked.now, 1, "parked once that's dropped");
  });
  await check("one written while it's copied off the GPU keeps what's written", async () => {
    const pair = both({ size: [400, 400] });
    pair.forEach((one) => fill(one, noise(400, 400, 4, 13), 400, 400, 4));
    const { mapAsync } = GPUBuffer.prototype;
    const late = noise(400, 400, 4, 14);
    let writes = 0;
    GPUBuffer.prototype.mapAsync = function () {
      if (this.label === "Ligma parking" && !writes++) pair.forEach((one) => fill(one, late, 400, 400, 4));
      return mapAsync.apply(this, arguments);
    };
    await allParked(1);
    GPUBuffer.prototype.mapAsync = mapAsync;
    ok(writes > 1, "it wasn't copied again");
    await alike(pair, "what's written");
  });
  await check("nothing's looked over once all are given back or stay, till one's used again", async () => {
    const back = texture({ size: [256, 256] });
    const stays = texture({ size: [256, 256] });
    wash(back.createView(), "clear");
    fill(stays, dense(256, 256, 4, 3), 256, 256, 4);
    await allParked(1);
    for (let i = 0; i < 400 && !parked.dense; i++) await wait(20);
    await wait(300);
    const later = window.setTimeout;
    let looks = 0;
    // As often as `sweep` runs here
    window.setTimeout = (run, ms, ...rest) => (ms === 80 && looks++, later(run, ms, ...rest));
    try {
      await wait(1000);
      is(looks, 0, "looks in a second");
      wash(back.createView());
      is(parked.back > 0 && looks > 0, true, "looked over again");
    } finally {
      window.setTimeout = later;
    }
    await allParked(1);
  });
  await check("one in steady use is never parked", async () => {
    const before = parked.parked;
    const from = texture({ size: [512, 512] });
    const target = texture({ size: [512, 512] });
    const group = grouped(from.createView());
    const view = target.createView();
    for (let start = performance.now(); performance.now() - start < 2000; await wait(50)) pass(view, "clear", (drawing) => (drawing.setPipeline(copying), drawing.setBindGroup(0, group), drawing.draw(3)));
    is(parked.parked - before, 0, "parked");
  });
  await check("none is parked while the view moves", async () => {
    const hook = window.__ligmaHook;
    const { moving } = hook;
    const one = texture({ size: [512, 512] });
    fill(one, noise(512, 512, 4, 18), 512, 512, 4);
    hook.moving = () => true;
    await wait(1000);
    hook.moving = moving;
    is(parked.now, 0, "parked");
    await allParked(1);
  });
  await check("one that packs badly stays where it is, and is only looked through again once it's changed", async () => {
    const pair = both({ size: [1024, 1024], label: "Photo" });
    const target = texture({ size: [256, 256], label: "Target" });
    const data = dense(1024, 1024, 4, 21);
    pair.forEach((one) => fill(one, data, 1024, 1024, 4));
    const read0 = parked.readMB;
    for (let i = 0; i < 400 && !parked.dense; i++) await wait(20);
    const once = parked.readMB - read0;
    is([parked.kinds.Photo?.dense, parked.kinds.Photo?.now], [1, 0], "left as dense, and parked");
    ok(once < 1.5, `${once} MB of its 4 were read`);
    const group = grouped(pair[0].createView());
    const view = target.createView();
    pass(view, "clear", (drawing) => (drawing.setPipeline(copying), drawing.setBindGroup(0, group), drawing.draw(3)));
    // What's drawn of it is as dense
    for (let i = 0; i < 400 && !parked.kinds.Target?.dense; i++) await wait(20);
    await wait(1200);
    is([parked.kinds.Photo.dense, parked.kinds.Target?.dense], [1, 1], "left as dense once drawn with");
    ok(parked.readMB - read0 - once < 0.5, "it was read again");
    // The rest of it blank, there's little left to keep
    const flat = noise(1024, 1024, 4, 22, (x, y) => y > 300);
    pair.forEach((one) => fill(one, flat, 1024, 1024, 4));
    await allParked(1);
    is([parked.kinds.Photo.now, parked.kinds.Photo.dense], [1, 0], "parked once changed, and dense");
    await alike(pair, "it");
    return `${once.toFixed(1)} MB of 4.2 read once`;
  });
  await check("what repeats across or down packs small, and is as it was", async () => {
    const down = new Uint8Array(512 * 512 * 4).map((_, i) => detail(i % 2048, 23));
    const across = new Uint8Array(512 * 512 * 4).map((_, i) => detail((i >> 11) * 4 + (i % 4), 24) | 1);
    const pairs = [down, across].map((data) => {
      const pair = both({ size: [512, 512] });
      pair.forEach((one) => fill(one, data, 512, 512, 4));
      return pair;
    });
    await allParked(2);
    const { keptMB } = parked;
    ok(keptMB < 0.1, `${keptMB} MB kept`);
    for (const pair of pairs) await alike(pair, "it");
  });
  await check("those that can't be put back exactly are left alone", async () => {
    texture({ size: [512, 512], sampleCount: 4, usage: U.RENDER_ATTACHMENT });
    texture({ size: [512, 512], format: "depth24plus", usage: U.RENDER_ATTACHMENT });
    texture({ size: [64, 64, 64], dimension: "3d", usage: U.TEXTURE_BINDING });
    texture({ size: [512, 512, 2], usage: U.TEXTURE_BINDING });
    await wait(1000);
    is(parked.now, 0, "parked");
  });
  await check("one destroyed while parked lets go of its pixels, and fails as it would after", async () => {
    const before = window.__ligmaGpuBytes;
    const one = texture({ size: [512, 512] });
    fill(one, noise(512, 512, 4, 15), 512, 512, 4);
    const view = one.createView();
    await allParked(1);
    ok(parked.keptMB > 0, "nothing's kept");
    one.destroy();
    await allParked(0);
    is([parked.keptMB, window.__ligmaGpuBytes - before], [0, 0], "kept, and still used");
    device.pushErrorScope("validation");
    wash(view);
    ok(await device.popErrorScope(), "drawing to it worked");
  });
  await check("an image drawn with is given back too, and drawn again as it was", async () => {
    const canvas = new OffscreenCanvas(900, 700);
    const context = canvas.getContext("2d");
    for (let i = 0; i < 300; i++) (context.fillStyle = `hsl(${i * 37} 80% 50%)`), context.fillRect((i * 97) % 900, (i * 61) % 700, 90, 70);
    const bitmap = await createImageBitmap(canvas);
    const image = texture({ label: "Image", size: [900, 700] });
    queue.copyExternalImageToTexture({ source: bitmap }, { texture: image }, [900, 700]);
    const group = grouped(image.createView());
    const target = texture({ size: [900, 700] });
    const draw = () => pass(target.createView(), "clear", (drawing) => (drawing.setPipeline(copying), drawing.setBindGroup(0, group), drawing.draw(3)));
    draw();
    const pixels = await read(target);
    await allParked(2);
    draw();
    same(await read(target), pixels, "it");
  });
  await check("a lost device is no trouble", async () => {
    const other = await (await navigator.gpu.requestAdapter()).requestDevice();
    const one = other.createTexture({ size: [512, 512], format: "rgba8unorm", usage: drawn });
    other.queue.writeTexture({ texture: one }, noise(512, 512, 4, 16), { bytesPerRow: 2048 }, [512, 512]);
    await allParked(1);
    other.destroy();
    await other.lost;
    const encoder = other.createCommandEncoder();
    encoder.beginRenderPass({ colorAttachments: [{ view: one.createView(), loadOp: "load", storeOp: "store" }] }).end();
    other.queue.submit([encoder.finish()]);
    one.destroy();
    await allParked(0);
  });
  await check("the calls Figma makes the most take little longer, and one's parked and brought back quickly", async () => {
    const from = texture({ size: [1024, 1024] });
    const target = texture({ size: [256, 256] });
    const view = from.createView();
    const group = grouped(view);
    const layout = copying.getBindGroupLayout(0);
    const count = 3000;
    const timed = (run) => {
      const times = [0, 1, 2, 3, 4].map(() => {
        const start = performance.now();
        run();
        return ((performance.now() - start) * 1000) / count;
      });
      return Math.min(...times);
    };
    const setting = (set) =>
      timed(() => {
        const encoder = device.createCommandEncoder();
        const drawing = encoder.beginRenderPass({ colorAttachments: [{ view: target.createView(), loadOp: "clear", storeOp: "store" }] });
        for (let i = 0; i < count; i++) set.call(drawing, 0, group);
        drawing.end();
        queue.submit([encoder.finish()]);
      });
    const grouping = (create) => timed(() => { for (let i = 0; i < count; i++) create.call(device, { layout, entries: [{ binding: 0, resource: view }] }); });
    const set = [natives.setBindGroup, GPURenderPassEncoder.prototype.setBindGroup].map(setting);
    const create = [natives.createBindGroup, GPUDevice.prototype.createBindGroup].map(grouping);
    ok(set[1] - set[0] < 1, `setBindGroup takes ${(set[1] - set[0]).toFixed(2)} µs more`);
    ok(create[1] - create[0] < 10, `createBindGroup takes ${(create[1] - create[0]).toFixed(2)} µs more`);
    fill(from, noise(1024, 1024, 4, 17), 1024, 1024, 4);
    await allParked(2);
    const { backMs, back } = parked;
    wash(view);
    is(parked.back - back, 1, "brought back");
    const say = (pair) => pair.map((time) => time.toFixed(2)).join(" to ");
    return `setBindGroup ${say(set)} µs, createBindGroup ${say(create)} µs, 4 MB back in ${(parked.backMs - backMs).toFixed(1)} ms, the longest ${parked.longestMs.toFixed(1)} ms`;
  });
  await check("nothing went wrong on the GPU as textures came and went", async () => {
    await queue.onSubmittedWorkDone();
    is([errors.slice(0, 3), parked.failed], [[], 0], "its errors, and failures");
  });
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
    "--js-flags=--expose-gc",
    "--disable-background-timer-throttling",
    "--disable-backgrounding-occluded-windows",
    "--disable-renderer-backgrounding",
    // On the CPU, so it's the same everywhere and leaves the GPU be
    ...(process.env.GPU ? [] : ["--use-webgpu-adapter=swiftshader"]),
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
  for (let i = 0; i < 600 && running.exitCode === null && !fs.existsSync(portFile); i++) await wait(100);
  const port = fs.readFileSync(portFile, "utf8").split("\n")[0];
  // A tab with Figma's page in it, and `scripts` run as it starts
  const open = async (scripts) => {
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
    for (const source of scripts) await send("Page.addScriptToEvaluateOnNewDocument", { source });
    await send("Page.navigate", { url: "https://www.figma.com/design/test" });
    await load;
    return { send, evaluate };
  };
  const [{ send, evaluate }, parking] = await Promise.all([open([modules, hook]), open([counting, NATIVES, modules, hasty])]);
  // The one that waits for frames in front, as they stop in one that's behind
  await send("Page.bringToFront");
  const [checks, others] = await Promise.all([evaluate(`(${CHECKS})()`), parking.evaluate(`(${PARKING})()`)]);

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

  checks.push(...others);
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
