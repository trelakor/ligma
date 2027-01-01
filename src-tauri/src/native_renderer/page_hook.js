// Experimental native renderer, the part that runs as a Figma tab starts
// (see native_renderer.rs). Ligma's renderer takes the place of Figma's here
//
// Figma's threaded renderer has its main thread send each frame to a render
// worker: the scene as a render tree (Kiwi, see rt.rs), what goes over it
// (selection, handles, labels, as `uiCommands`, see overlay.rs) and the
// view, which the worker draws and answers. Its gate is turned on here.
// Every frame goes to Ligma once it asks (`push`). Once Ligma says it's
// drawing (`replace(true)`), frames no longer go to Figma's worker at all:
// Ligma answers them as the worker would and draws them, scene and overlay,
// under the tab, where they show through its canvas
//
// When anything here doesn't look as expected, it stays out of the way and
// Figma renders as it always has
(() => {
  if (window.__ligmaHook || location.hostname !== "www.figma.com" || window.top !== window) return;
  // Ligma's renderer was turned off since the tab opened (see `reload_tabs`
  // in run.rs)
  try {
    if (sessionStorage.getItem("ligmaNativeOff")) return;
  } catch {}

  // Now on the system's clock, which Ligma times frames against.
  // performance.now() drifts from it, by a second over a long session, and
  // Date.now() keeps to it only to the ms, rounded down, so the drift is the
  // most Date.now() has been ahead, set again once that's over a ms off
  let drift = null;
  const origin = performance.timeOrigin;
  const systemNow = () => {
    const precise = origin + performance.now();
    const ahead = Date.now() - precise;
    if (drift == null || ahead > drift || ahead < drift - 1) drift = ahead;
    return precise + drift;
  };

  // A set that doesn't keep what's in it alive
  class WeakRefs {
    refs = new Set();
    known = new WeakMap();
    gone = new FinalizationRegistry((ref) => this.refs.delete(ref));
    get size() {
      return this.refs.size;
    }
    has(value) {
      return this.refs.has(this.known.get(value));
    }
    add(value) {
      if (this.has(value)) return;
      const ref = new WeakRef(value);
      this.known.set(value, ref);
      this.refs.add(ref);
      this.gone.register(value, ref);
    }
    clear() {
      this.refs.clear();
    }
    *[Symbol.iterator]() {
      for (const ref of this.refs) {
        const value = ref.deref();
        if (value) yield value;
      }
    }
  }

  let edits = 0;
  const hook = (window.__ligmaHook = {
    // Ligma draws frames, Figma's worker gets none
    replacing: false,
    // Left hidden and let go of by Ligma: neither it nor Figma's worker
    // takes frames, till Ligma asks for them again as it's shown (`rest`)
    resting: false,
    // Where to hand Ligma each frame, an address on this site Ligma answers
    // itself (see `Frames` in run.rs), set by Ligma
    pushTo: null,
    frames: 0,
    sent: 0,
    ringed: 0,
    answered: 0,
    // Set when the next frame should be a full scene, which Figma's asked
    // for (see `wantWhole`)
    wantFull: false,
    // Whether Figma was asked for it, rather than told a frame wasn't taken
    askedFull: false,
    // Frames turned down for it, as Figma couldn't be asked
    turnedDown: 0,
    // Why Figma's renderer draws the tab till it loads again (`giveUp`)
    error: null,
    // Memory Ligma shares with the page (see page.js)
    shared: null,
    // Figma's interface fonts, as its worker is given them
    fonts: null,
    // Frames go to Figma's worker: not from the start, as Ligma draws the
    // tab from its first frame, nor from when Ligma asks for them, till it
    // hands drawing back (`worker`), or never asks (`HAND_BACK`)
    toWorker: false,
    // Figma's image publishers that left images for its worker undecoded
    // meanwhile. One Figma's done with has none left to hand over
    skipped: new WeakRefs(),
    // One given an image made smaller as Ligma handed drawing back has Figma
    // decode it again
    again: (publisher) =>
      queueMicrotask(() => {
        try {
          publisher.abandonInFlightDecodes();
        } catch {}
      }),
    // Figma's noise octaves, once worked out (see below)
    octaves: null,
  });

  // Figma's noise hashes each octave's seed with `sin` of numbers so large
  // that the result is down to how this GPU rounds, so they're worked out
  // here, on the GPU Figma uses, as its shader does: for each of the four
  // fields, each of the three octaves' seed and its two gradient scales. Each
  // layer's noise or texture has a seed of its own, added to each field's.
  // Seed 0's as the page starts, in design files alone, so they're there
  // before Figma's first frame, and others as Ligma asks for them
  const octavesOf = async (seeds) => {
    const device = await (await navigator.gpu?.requestAdapter())?.requestDevice();
    if (!device) return null;
    try {
      const module = device.createShaderModule({
        code: `
          @group(0) @binding(0) var<storage, read_write> out: array<f32>;
          @group(0) @binding(1) var<storage, read> seeds: array<i32>;
          fn hash(x: f32) -> f32 { return fract(sin(x * 91.3458f + 12.345f) * 43758.547f); }
          fn octave(seed: i32, octave: i32) -> f32 {
            let a = f32(seed);
            let b = f32(octave);
            return fract(sin(a * 91.3458f + b * 57.123f + 12.345f) * 43758.547f);
          }
          @compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id: vec3<u32>) {
            for (var field = 0; field < 4; field++) {
              for (var i = 0; i < 3; i++) {
                let s = octave(seeds[id.x] + field, i);
                let at = id.x * 36u + u32((field * 3 + i) * 3);
                out[at] = s;
                out[at + 1u] = hash(s + 2.6457f);
                out[at + 2u] = hash(s + 3.6055f);
              }
            }
          }`,
      });
      const pipeline = device.createComputePipeline({ layout: "auto", compute: { module, entryPoint: "main" } });
      const size = seeds.length * 36 * 4;
      const output = device.createBuffer({ size, usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC });
      const input = device.createBuffer({ size: seeds.length * 4, usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST });
      const readback = device.createBuffer({ size, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST });
      device.queue.writeBuffer(input, 0, new Int32Array(seeds));
      const group = device.createBindGroup({
        layout: pipeline.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: { buffer: output } },
          { binding: 1, resource: { buffer: input } },
        ],
      });
      const encoder = device.createCommandEncoder();
      const pass = encoder.beginComputePass();
      pass.setPipeline(pipeline);
      pass.setBindGroup(0, group);
      pass.dispatchWorkgroups(seeds.length);
      pass.end();
      encoder.copyBufferToBuffer(output, 0, readback, 0, size);
      device.queue.submit([encoder.finish()]);
      await readback.mapAsync(GPUMapMode.READ);
      const all = Array.from(new Float32Array(readback.getMappedRange()));
      readback.unmap();
      return seeds.map((_, i) => all.slice(i * 36, i * 36 + 36));
    } finally {
      device.destroy();
    }
  };
  if (/^\/(design|file)\//.test(location.pathname)) octavesOf([0]).then((octaves) => octaves && (hook.octaves = octaves[0])).catch(() => {});
  // Those of each seed Ligma asked for, sent to it once worked out, and
  // kept, for the visual tests' recordings too
  const seeded = (hook.seeded = new Map());
  hook.seeds = (seeds) => {
    const wanted = [...new Set(seeds)].filter((seed) => Number.isInteger(seed) && !seeded.has(seed));
    for (const seed of wanted) seeded.set(seed, null);
    const send = () => {
      const known = Object.fromEntries(seeds.filter((seed) => seeded.get(seed)).map((seed) => [seed, seeded.get(seed)]));
      if (hook.pushTo && Object.keys(known).length) fetch(location.origin + hook.pushTo + "octaves", { method: "POST", body: JSON.stringify(known), cache: "no-store", credentials: "omit" }).catch(() => {});
    };
    if (!wanted.length) return send();
    octavesOf(wanted)
      .then((octaves) => {
        if (!octaves) return;
        wanted.forEach((seed, i) => seeded.set(seed, octaves[i]));
        send();
      })
      .catch(() => {})
      .finally(() => wanted.forEach((seed) => seeded.get(seed) || seeded.delete(seed)));
  };

  // How long Figma's canvas waits for Ligma, from the tab's first frame or
  // from when Ligma asks for its frames, before Figma's worker draws it
  // after all, as when Ligma reads the page another way
  const HAND_BACK = 4000;
  let unasked = 0;
  // Figma's worker draws the tab, sent the whole scene
  const handBackNow = () => {
    worker(true);
    wantWhole();
  };
  // What Figma sends isn't as expected, as after it's changed, so its own
  // renderer draws the tab from here on, till it loads again. Whatever Ligma
  // was at is undone as it is when it's Ligma that hands it back, and Ligma's
  // told, as nothing more comes
  function giveUp(why) {
    if (hook.error) return;
    hook.error = String(why);
    console.warn(`Ligma: Figma's renderer draws this tab, as what it sends isn't as expected: ${hook.error}`);
    const to = hook.pushTo;
    hook.pushTo = null;
    hook.resting = false;
    clearTimeout(handBack);
    clearTimeout(unasked);
    if (hook.replacing) {
      hook.replacing = false;
      under(false);
    }
    handBackNow();
    dispatchEvent(new Event("resize"));
    if (to) fetch(location.origin + to + "failed", { method: "POST", body: hook.error, cache: "no-store", credentials: "omit" }).catch(() => {});
  }
  // A frame that couldn't be handed over: the whole scene's sent for it. Given
  // up on once `LOST` in a row can't, over a second or more, as frames of a
  // moment may all fail for one reason. The time between two counts for no
  // more than `LOST_APART`, as none may be sent for long, as while the tab's
  // hidden
  const LOST = 3;
  const LOST_FOR = 1000;
  const LOST_APART = 500;
  const lost = { frames: 0, time: 0, last: 0 };
  function lostFrame(why) {
    const now = performance.now();
    lost.time = lost.frames++ ? lost.time + Math.min(now - lost.last, LOST_APART) : 0;
    lost.last = now;
    if (lost.frames >= LOST && lost.time >= LOST_FOR) giveUp(why);
    else wantWhole();
  }

  // Figma draws the tab should Ligma not ask for its frames, as when it
  // couldn't start. Not while it's hidden, as Ligma asks for a tab's frames
  // once it's shown: till then neither renderer draws it
  const handBackUnasked = () => {
    clearTimeout(unasked);
    unasked = setTimeout(() => {
      if (hook.pushTo || hook.toWorker) return;
      if (document.hidden) document.addEventListener("visibilitychange", handBackUnasked, { once: true });
      else handBackNow();
    }, HAND_BACK);
  };
  // With its worker started but no frame sent by this long after, Figma may
  // draw some other way, so its worker's no longer kept from what Figma hands
  // it, till Ligma asks for frames. While the tab's hidden none are due
  const NO_FRAMES = 30000;
  const framesDue = () => {
    clearTimeout(unasked);
    unasked = setTimeout(() => {
      if (hook.frames || hook.toWorker) return;
      if (document.hidden) document.addEventListener("visibilitychange", framesDue, { once: true });
      else worker(true);
    }, NO_FRAMES);
  };

  // Figma's threaded renderer, behind a gate it reads once as it starts
  let options;
  try {
    Object.defineProperty(window, "INITIAL_OPTIONS", {
      configurable: true,
      get: () => options,
      set(value) {
        try {
          if (value?.feature_flags && typeof value.feature_flags === "object") value.feature_flags.fullscreen_use_threaded_rendering = true;
        } catch {}
        options = value;
      },
    });
  } catch {}

  // Figma's bindings for asking its scene of the canvas worker, which its
  // code puts on the page as it loads and takes off once it has them (see
  // `wantWhole`)
  let canvasBindings = null;
  try {
    Object.defineProperty(window, "RenderWorkerCanvasCppBindings", {
      configurable: true,
      get: () => canvasBindings,
      set(value) {
        canvasBindings = value;
      },
    });
  } catch {}

  // A reference to a node Figma's worker doesn't have, which it turns down,
  // so Figma sends it the whole scene again
  const UNREADABLE = new Uint8Array([0x02, 0x01, 0x02, 0x38, 0xff, 0xff, 0xff, 0x7f, 0x3a, 0x01, 0x00, 0x00, 0x00]);

  // The scene, which Figma sends as one buffer or, since November 2026, as
  // slices of one, 8 MB each for a whole scene
  const forestParts = (forest) => (forest instanceof Uint8Array ? [forest] : Array.isArray(forest) && forest.every((part) => part instanceof Uint8Array) ? forest : null);
  const forestLength = (forest) => {
    if (!Array.isArray(forest)) return forest.length;
    let length = 0;
    for (const part of forest) length += part.length;
    return length;
  };

  const looksLikeFrame = (frame) =>
    frame && forestParts(frame.renderTreeForest) && frame.renderLayers?.staticLayer && typeof frame.updateMode === "number";

  // The media each of Figma's workers was handed with the frames it got,
  // by the port to it. Figma has its worker let go of media it no longer
  // shows, the worker throws for any it was never handed, as when Ligma
  // took the frame it came with, and Figma restarts a worker that throws,
  // till after two it gives up on its canvas with "An error occurred"
  const handed = new WeakMap();
  const media = (params) => [
    ...(params?.imageUpdates ?? []).map((update) => `image ${update.imageHash}`),
    ...(params?.emojiUpdates ?? []).map((update) => `emoji ${update.emojiIdString}`),
    ...(params?.videoUpdates ?? []).map((update) => `video ${update.nodeId}:${update.fillIndex}`),
  ];
  const releases = {
    releaseCanvasImageFromRenderWorker: (params) => `image ${params?.imageHash}`,
    releaseCanvasEmojiFromRenderWorker: (params) => `emoji ${params?.emojiIdString}`,
    releaseVideoTextureFromRenderWorker: (params) => `video ${params?.resourceKey}:${params?.fillIndex}`,
  };
  // Whether a frame carries what Figma can't send again, so that should it
  // be turned down, Figma restarts its worker rather than sending the whole
  // scene, which counts toward giving up
  const unrepeatable = (params) =>
    media(params).length > 0 ||
    !!params?.elementUpdates?.length ||
    !!params?.elementRetirements?.length ||
    !!params?.frame?.canvasOverlayImageUpdate?.added?.length ||
    !!params?.frame?.canvasOverlayImageUpdate?.removed?.length;
  // The whole scene is wanted with the next frames. Figma's asked for it as
  // it asks itself once a frame hasn't reached its worker, so no frame's
  // turned down: Figma reports each one turned down as an error, restarts
  // its worker for one it can't send again or while it's sending the whole
  // scene, and after two restarts gives up on its canvas with "An error
  // occurred". Should Figma no longer have that, or the whole scene not
  // come within `ASKED_FOR` ms, a frame's turned down
  const ASKED_FOR = 2000;
  let askedAt = 0;
  function wantWhole() {
    hook.wantFull = true;
    askedAt = performance.now();
    try {
      hook.askedFull = typeof canvasBindings?.requestFullFrameAfterTransportFailure === "function";
      if (hook.askedFull) canvasBindings.requestFullFrameAfterTransportFailure();
    } catch {
      hook.askedFull = false;
    }
  }
  function hadWhole() {
    hook.wantFull = false;
    hook.askedFull = false;
  }
  // Whether a frame's turned down now for the whole scene that's wanted.
  // Never one Figma can't send again, as then it restarts its worker
  function turnDown(params) {
    if (!hook.wantFull || params.frame.updateMode === 0) return false;
    if (hook.askedFull && performance.now() - askedAt < ASKED_FOR) return false;
    if (unrepeatable(params)) return false;
    hook.turnedDown++;
    return true;
  }
  // Whether Figma's worker was turned down a frame for the whole scene and
  // hasn't had it yet. It'd turn down what's sent till then, which hasn't
  // what it changes, and Figma restarts a worker that turns down a second
  // frame, or one it can't send again
  let workerBehind = false;

  // Figma talks to its worker in JSON-RPC over a MessagePort
  const post = MessagePort.prototype.postMessage;
  MessagePort.prototype.postMessage = function (message) {
    let method;
    try {
      method = message?.method;
      if (method === "init" && Array.isArray(message.params?.fonts)) {
        if (!hook.frames && !hook.toWorker) framesDue();
        hook.fonts = message.params.fonts;
        sendFonts();
        sendSchema();
      } else if (method === "sendCanvasFrameToRenderWorker") {
        if (frame(message.params)) {
          handOver(arguments[1]);
          answer(this, message);
          return;
        }
        const had = handed.get(this) ?? new Set();
        handed.set(this, had);
        for (const key of media(message.params)) had.add(key);
      } else if (typeof method === "string" && Object.hasOwn(releases, method)) {
        if (!handed.get(this)?.delete(releases[method](message.params))) {
          reply(this, message, {});
          return;
        }
      } else if (method === "getCanvasPresentedSceneGeneration" && !hook.toWorker && lastTaken) {
        // Asked after Figma's worker restarts or a frame isn't taken, as
        // when Ligma asks for the whole scene, till what's shown has caught
        // up with what was taken, or Figma restarts its worker again. While
        // Ligma takes the frames, it's what shows them
        reply(this, message, lastTaken.generation);
        return;
      } else if (method === "sampleColorRegionFromRenderTree" && hook.pushTo && !hook.toWorker) {
        sample(this, message);
        return;
      } else if (method && !hook.toWorker && message.params?.frame?.renderTreeForest) {
        giveUp(`frames come as ${method}`);
      }
    } catch (error) {
      // Figma's worker gets what's passed on, and with it all it needs
      if (method === "sendCanvasFrameToRenderWorker") giveUp(error);
    }
    return post.apply(this, arguments);
  };

  // What Figma's worker answers a frame: whether it took it, and how far
  // it's got, as the worker's counters, which are strings. Ligma takes
  // every frame, and shows it within a frame or two, but for one turned
  // down for the whole scene. Those it takes in place of Figma's worker
  // are all taken
  let lastTaken = null;
  function answer(port, message) {
    const f = message.params.frame;
    const taken = hook.toWorker || !turnDown(message.params);
    if (taken) lastTaken = { revision: String(f.transportRevision ?? "0"), generation: String(f.sceneGeneration ?? "0") };
    // A whole scene, asked for or not, is what's wanted, but for one lost
    if (!taken || (f.updateMode === 0 && !lost.frames)) hadWhole();
    const last = lastTaken ?? { revision: "0", generation: "0" };
    const result = {
      frameApplied: taken,
      continuousMetrics: null,
      gpuMetricsFrameNumber: "0",
      lastAppliedTransportRevision: last.revision,
      lastUICommandsDecodedSceneGeneration: last.generation,
      lastCommittedSceneGeneration: last.generation,
      lastPresentedSceneGeneration: last.generation,
      lastConvergedSceneGeneration: last.generation,
    };
    hook.answered++;
    reply(port, message, result);
  }
  function reply(port, message, result) {
    const data = { jsonrpc: "2.0", id: message.id, result };
    queueMicrotask(() => port.dispatchEvent(new MessageEvent("message", { data })));
  }

  // The eyedropper asks Figma's worker for the pixels around the pointer,
  // which has no scene while Ligma draws, so Ligma's asked instead, for one
  // place at a time. Those asked for meanwhile are all answered with the
  // last one's, as the pointer's there by then
  const SAMPLED_WITHIN = 1000;
  let sampling = null;
  let sampled = 0;
  let unsampled = [];
  function sample(port, message) {
    const { canvasSpacePosition, viewportSpacePosition } = message.params?.input ?? {};
    if (!canvasSpacePosition || !viewportSpacePosition) return reply(port, message, { pixels: new ArrayBuffer(0), width: 0, height: 0 });
    unsampled.push({ port, message });
    if (!sampling) askSample();
  }
  function askSample() {
    sampling = unsampled.length ? unsampled : null;
    unsampled = [];
    if (!sampling) return;
    const { canvasSpacePosition: at, viewportSpacePosition: on, canvasScale, devicePixelRatio: dpr, size } = sampling.at(-1).message.params.input;
    const scale = canvasScale * dpr;
    // As the canvas's pixels are on screen, the pointer in the middle one
    const [x, y] = ["x", "y"].map((axis) => at[axis] - ((on[axis] * dpr) % 1) / scale);
    const id = ++sampled;
    const none = () => hook.sampled(id, 0, []);
    fetch(location.origin + hook.pushTo + "sample", { method: "POST", body: JSON.stringify({ id, x, y, scale, size }), cache: "no-store", credentials: "omit" }).catch(none);
    setTimeout(none, SAMPLED_WITHIN);
  }
  // Called by Ligma with the pixels, RGBA, `size` by `size`
  hook.sampled = (id, size, pixels) => {
    if (id !== sampled || !sampling) return;
    for (const { port, message } of sampling) reply(port, message, { pixels: Uint8Array.from(pixels).buffer, width: size, height: size });
    askSample();
  };

  // As a file opens, Figma sends the rest of its scene in batches about a
  // second apart. At times the batches stopped with nodes in view never sent,
  // as on 2026-11-16 with 2,749 of them, images and all, till their bounds
  // were asked for 60 s later. So once the batches stop, the bounds of what's
  // big enough in view to be missed are asked for, which takes in all that's
  // in each. Asked of every node, as they once were, Figma sent a few more nodes
  // each time, in 220 frames where the batches take 12, which kept it and
  // Ligma busy for minutes on a file of 100,000
  const ASKED = 200;
  const ASKED_SIZE = 48;
  const SETTLED = 2000;
  const OPENING = 60000;
  let opened = -Infinity;
  let settling = 0;
  // The walk going on: one starting ends the one before
  let walk = 0;
  function loading(f, length) {
    if (f.updateMode === 0) opened = performance.now();
    if (length < 16384 || performance.now() - opened > OPENING) return;
    clearTimeout(settling);
    settling = setTimeout(() => askBounds().catch(() => {}), SETTLED);
    sceneGraph();
  }
  // What's read of Figma's own modules, here and in page.js, which comes too
  // late to have them as Figma runs them
  const SCENE_GRAPH = "getActiveTSSceneGraph:()=>";
  window.__ligmaModules?.take([SCENE_GRAPH, "_tryS3ArtifactFallback", "knownCodeComponentIds(){", "get activeCanvasPixelPreview(){", "get shouldStayZoomedToFit(){"]);
  // Figma's scene, whose nodes have their children's ids. A node's
  // `children` in the plugin API makes a node of every one of them at once,
  // which froze the page 260 ms for 1,137
  let graph = null;
  let graphLook = null;
  // Where Figma hasn't run it by this long after the page began, in ms,
  // it's looked for among the modules
  const LOOKED_FOR = 15000;
  const sceneGraph = () => {
    graph ??= window.__ligmaModules?.taken.get(SCENE_GRAPH)?.getActiveTSSceneGraph ?? null;
    if (graph || performance.now() < LOOKED_FOR) return graph;
    graphLook ??= window.__ligmaModules?.look((source, id, require) => {
      if (!graph && source.includes(SCENE_GRAPH)) graph = require(id).getActiveTSSceneGraph;
    });
    graphLook?.soon();
    return graph;
  };
  hook.sceneGraph = sceneGraph;
  async function askBounds() {
    const mine = ++walk;
    const figma = window.figma;
    const view = figma?.viewport?.bounds;
    if (!view || !figma.currentPage) return;
    const least = ASKED_SIZE / figma.viewport.zoom;
    const seen = (box) =>
      box && box.width >= least && box.height >= least && box.x < view.x + view.width && box.x + box.width > view.x && box.y < view.y + view.height && box.y + box.height > view.y;
    const started = performance.now();
    let nodes = 0;
    // In the page's idle time, as slices between its frames held up the
    // frames of a pan as the file opened
    const slices = window.__ligmaModules.slices();
    await slices.next();
    const under = (node) => {
      try {
        const ids = sceneGraph()?.().get(node.id)?.reversedChildrenGuids;
        if (Array.isArray(ids)) return [...ids].reverse();
      } catch {}
      return node.children ?? [];
    };
    // Those furthest out first
    let level = under(figma.currentPage);
    while (level.length && nodes < ASKED) {
      const next = [];
      for (const at of level) {
        if (nodes >= ASKED) break;
        if (!slices.room()) await slices.next();
        if (mine !== walk) return;
        try {
          const node = typeof at === "string" ? figma.getNodeById(at) : at;
          if (!node?.visible || !seen(node.absoluteBoundingBox)) continue;
          nodes++;
          void node.absoluteRenderBounds;
          if ("children" in node) next.push(...under(node));
        } catch {}
      }
      level = next;
    }
    hook.boundsAsked = { nodes, ms: Math.round(performance.now() - started) };
  }

  // Media Figma hands its worker with a frame, let go of, as Ligma gets its
  // own
  function release(params) {
    const close = (what) => {
      try {
        what?.close?.();
      } catch {}
    };
    for (const update of params.imageUpdates ?? []) close(update.image);
    for (const update of params.videoUpdates ?? []) close(update.frame);
    for (const update of params.emojiUpdates ?? []) close(update.image);
  }

  // What Figma posts a frame with, to be its worker's and no longer the
  // page's. Not posted, the page would keep it till its memory's next gone
  // over, which in a big file is seldom: 60 MB and more for a whole scene.
  // A large part takes half a millisecond to let go of, so each has a task
  // of its own
  const LARGE = 1 << 20;
  function handOver(posted) {
    const letGo = (what) => {
      try {
        if (what instanceof ArrayBuffer) what.transfer(0);
        else what?.close?.();
      } catch {
        // Handed over already
      }
    };
    for (const what of Array.isArray(posted) ? posted : (posted?.transfer ?? [])) {
      if (what?.byteLength > LARGE) setTimeout(letGo, 0, what);
      else letGo(what);
    }
  }

  // Whether a frame changes the scene, rather than only the view or what's
  // over it (see `Frame::edits` in tree.rs)
  const changes = (f, length) => layersIn(f, length) || !!f.releasedNodeIds?.length;
  // Whether it has any layers, as it does unless it only lets go of some
  const layersIn = (f, length) => f.updateMode === 0 || length > 16;

  // What the frame before drew the canvas from, another for another page
  let rootSent = null;

  // Which nodes have animated custom effects, which Figma works out by going
  // over the page several times a frame, 3 to 5 ms in a file with many. It
  // reads its scene and which page is shown, and nothing of the view. It's
  // gone over again as those may have changed, or as the code of another
  // effect has come, which may say it's animated. What else there may be is
  // looked for each second it's asked for, but between frames and with the
  // view still, as it'd cost a pan a frame each time. A drag's moves and
  // resizes don't change it
  const PLAYBACK_FOR = 1000;
  const playback = { of: null, nodes: null, edits: 0, effects: 0, at: 0, due: false };
  const playbackAgain = () => {
    playback.due = false;
    const { of, nodes, edits: before } = playback;
    // Gone over since, as something changed
    if (before !== edits || performance.now() - playback.at < PLAYBACK_FOR) return;
    try {
      playbackNow(of);
    } catch {
      return void (playback.nodes = null);
    }
    // Figma draws again with those, as it may do nothing till it's asked to
    if (nodes?.length !== playback.nodes?.length || nodes?.some((node, i) => node.guid !== playback.nodes[i].guid)) dispatchEvent(new Event("resize"));
  };
  const playbackNow = (of) => {
    const nodes = of.__ligmaPlaybackNodes();
    Object.assign(playback, { of, nodes, edits, effects: of._codeComponents?.size, at: performance.now() });
    return nodes;
  };
  hook.playbackNodes = (of) => {
    const { nodes } = playback;
    if (!nodes || playback.of !== of || playback.edits !== edits || playback.effects !== of._codeComponents?.size) return playbackNow(of);
    if (!playback.due && performance.now() - playback.at >= PLAYBACK_FOR) {
      playback.due = true;
      hook.still().then(() => (window.requestIdleCallback ? requestIdleCallback(playbackAgain, { timeout: PLAYBACK_FOR }) : setTimeout(playbackAgain)));
    }
    return nodes;
  };

  // True when Ligma takes the frame in place of Figma's worker
  function frame(params) {
    const f = params?.frame;
    if (!looksLikeFrame(f)) {
      if (!hook.toWorker || hook.pushTo) giveUp("unexpected frame");
      return false;
    }
    hook.frames++;
    if (hook.frames === 1) {
      nowReady();
      handBackUnasked();
    }
    const length = forestLength(f.renderTreeForest);
    const edited = changes(f, length);
    if (!hook.toWorker) {
      try {
        loading(f, length);
      } catch {}
    }
    if (f.canvasRootNodeId !== rootSent || (!hook.panels?.dragging && edited)) edits++;
    rootSent = f.canvasRootNodeId;
    if (hook.pushTo) {
      try {
        send(f, edited);
      } catch (error) {
        lostFrame(error);
      }
    }
    if (!hook.toWorker) {
      release(params);
      return true;
    }
    if (f.updateMode === 0) {
      hadWhole();
      workerBehind = false;
    } else if (!workerBehind && turnDown(params)) {
      hadWhole();
      workerBehind = true;
      f.renderTreeForest = Array.isArray(f.renderTreeForest) ? [UNREADABLE.slice()] : UNREADABLE.slice();
      f.updateMode = 1;
      f.releasedNodeIds = [];
    } else if (workerBehind || hook.wantFull) {
      // Taken in its place till it has the whole scene. What media it
      // misses that the scene shows, it asks Figma for
      release(params);
      return true;
    }
    hook.workerScene = true;
    return false;
  }

  // Figma's interface fonts, for Ligma to draw the overlay's text with
  // Each sent once, one that failed sent again with the next push
  const fontsSent = new Set();
  function sendFonts() {
    if (!hook.fonts || !hook.pushTo) return;
    for (const font of hook.fonts) {
      const { family, url } = font ?? {};
      if (typeof url !== "string" || typeof family !== "string" || fontsSent.has(family)) continue;
      fontsSent.add(family);
      fetch(url)
        .then((response) => (response.ok ? response.arrayBuffer() : Promise.reject(new Error(`${response.status}`))))
        .then((body) => fetch(location.origin + hook.pushTo + `font-${encodeURIComponent(family)}`, { method: "POST", body, cache: "no-store", credentials: "omit" }))
        .catch(() => fontsSent.delete(family));
    }
  }

  // The render tree's schema in the Figma build running, read out of its
  // wasm (from the cache, as Figma's loaded it) on a worker of its own, so
  // Ligma reads frames as this build writes them. Handed over once a tab
  // starts pushing frames, and again once it pushes to somewhere else
  let schema = null;
  let schemaTo = null;
  function sendSchema() {
    const url = window.Fig?.fullscreenURLs?.["compiled_wasm.wasm"];
    if (!schema && typeof url === "string") {
      schema = new Promise((resolve) => {
        try {
          const source = `const find = ${findSchema};
onmessage = async (event) => {
  try {
    const response = await fetch(event.data, { credentials: "omit" });
    postMessage(response.ok ? find(new Uint8Array(await response.arrayBuffer())) : null);
  } catch {
    postMessage(null);
  }
};`;
          const address = URL.createObjectURL(new Blob([source], { type: "text/javascript" }));
          const reader = new Worker(address);
          const done = (bytes) => {
            reader.terminate();
            URL.revokeObjectURL(address);
            resolve(bytes);
          };
          reader.onmessage = (event) => done(event.data instanceof Uint8Array ? event.data : null);
          reader.onerror = () => done(null);
          reader.postMessage(url);
        } catch {
          resolve(null);
        }
      });
    }
    if (!schema || !hook.pushTo || schemaTo === hook.pushTo) return;
    const to = (schemaTo = hook.pushTo);
    schema
      .then((bytes) => bytes && fetch(location.origin + to + "schema", { method: "POST", body: bytes, cache: "no-store", credentials: "omit" }))
      .catch(() => schemaTo === to && (schemaTo = null));
  }

  // Each frame as Figma's main thread sends it, in order: a little-endian
  // length, that much JSON of what Ligma needs to draw it, then the forest.
  // A frame lost on the way has Figma send the whole scene again
  const session = Math.random().toString(36).slice(2, 8);
  let seq = 0;
  let rect = null;
  const measure = () => {
    const canvas = document.querySelector(".gpu-view-content canvas");
    if (!canvas) return null;
    const r = canvas.getBoundingClientRect();
    // A canvas Figma's made again is 300 by 150 till it sizes it, where
    // what holds it is already the size it'll be. Measured again each
    // frame till they agree
    const box = canvas.parentElement?.getBoundingClientRect();
    if (box && (Math.abs(r.width - box.width) > 2 || Math.abs(r.height - box.height) > 2)) {
      return [box.left, box.top, box.width, box.height];
    }
    rect = [r.left, r.top, r.width, r.height];
    if (!canvas.__ligmaMeasured) {
      canvas.__ligmaMeasured = true;
      new ResizeObserver(() => (rect = null)).observe(canvas);
    }
    return rect;
  };
  addEventListener("resize", () => (rect = null));
  // The part of the canvas in the window. Figma's canvas is laid out no
  // larger than it, but should its styles go missing it grows with what
  // holds it, 300,000 pixels tall, and Ligma would draw all of it
  const inWindow = ([x, y, width, height]) => {
    const left = Math.max(x, 0);
    const top = Math.max(y, 0);
    return [left, top, Math.max(0, Math.min(x + width, innerWidth) - left), Math.max(0, Math.min(y + height, innerHeight) - top)];
  };
  const encoder = new TextEncoder();
  // Where each frame's length and JSON are written, used again for the next,
  // but for those of one with far more, as a big page left lists all its nodes
  const headers = new Uint8Array(1 << 16);
  const headed = (json) => {
    const most = 4 + json.length * 3;
    const into = most > headers.length ? new Uint8Array(most) : headers;
    const { written } = encoder.encodeInto(json, into.subarray(4));
    new DataView(into.buffer).setUint32(0, written, true);
    return into.subarray(0, 4 + written);
  };
  // What the page went through since the frame before, for Ligma's trace:
  // the pointer moves it got, by when the browser had them and when the page
  // ran them, and its long tasks, so time a frame took to come can be put
  // down to input coming late or the page being busy
  // Ligma times frames by `moves` and `last` alone. The rest is worked out
  // only while it traces, as counting the page's elements each second and
  // naming the scripts of its long frames take the page's own time
  const pageLog = { moves: 0, first: 0, last: 0, ran: 0, long: [] };
  let tracing = false;
  const moved = (event) => {
    if (!pageLog.moves) pageLog.first = event.timeStamp;
    pageLog.moves++;
    pageLog.last = event.timeStamp;
    if (tracing) pageLog.ran = Math.max(pageLog.ran, performance.now() - event.timeStamp);
  };
  for (const type of ["pointermove", "wheel"]) addEventListener(type, moved, { capture: true, passive: true });
  const trace = () => {
    tracing = true;
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        if (entry.duration < 30 || pageLog.long.length > 8) continue;
        const scripts = (entry.scripts ?? [])
          .filter((script) => script.duration > 5)
          .map((script) => `${script.invoker}|${(script.sourceURL ?? "").split("/").pop().slice(0, 40)}|${script.sourceFunctionName}|${Math.round(script.duration)}`);
        pageLog.long.push({ at: Math.round(entry.startTime), ms: Math.round(entry.duration), block: Math.round(entry.blockingDuration), layout: Math.round(entry.styleAndLayoutStart ? entry.startTime + entry.duration - entry.styleAndLayoutStart : 0), scripts });
      }
    }).observe({ type: "long-animation-frame" });
  };
  // The page's memory, about once a second, and once what the browser says
  // the machine is
  let memoryAt = -Infinity;
  let described = false;
  function pageMemory() {
    const now = performance.now();
    if (now - memoryAt < 1000) return undefined;
    memoryAt = now;
    const mb = (bytes) => Math.round(bytes / 1048576);
    const heap = performance.memory;
    const out = { heap: heap ? [mb(heap.usedJSHeapSize), mb(heap.totalJSHeapSize), mb(heap.jsHeapSizeLimit)] : null, dom: document.getElementsByTagName("*").length, canvases: document.getElementsByTagName("canvas").length };
    if (!described) {
      described = true;
      out.cores = navigator.hardwareConcurrency;
      out.ram = navigator.deviceMemory;
      out.agent = navigator.userAgent;
    }
    return out;
  }
  function pageSince() {
    const now = performance.now();
    const tenths = (ms) => Math.round(ms * 10) / 10;
    const log = { frame: tenths(now - (document.timeline?.currentTime ?? now)), moves: pageLog.moves, last: tenths(now - pageLog.last) };
    if (tracing) Object.assign(log, { first: tenths(now - pageLog.first), ran: Math.round(pageLog.ran), long: pageLog.long, memory: pageMemory() });
    pageLog.moves = 0;
    if (!tracing) return log;
    pageLog.ran = 0;
    pageLog.long = [];
    return log;
  }
  // Any change in a frame, even of one layer, has Figma go over all of its
  // file: 60 ms a frame of a pan, where one that only moves the view takes
  // 13. With an image or two of a file's hundreds done each frame as it
  // opens, all of them were. Ligma draws images it has itself, so Figma's
  // told its own have come, and are decoded, once the view's been still,
  // many at a time
  const watchView = (() => {
    const STILL = 150;
    const EVERY = 200;
    const AT_LAST = 30000;
    // Looked at this often meanwhile: later than that by as long again, the
    // page was held up, and if that's a frame of the move, as on a slow
    // computer, what moves the view next is yet to be handled. Told then,
    // Figma would go over all of its file for the next frame, held up again
    const BEAT = 50;
    const LATELY = 1000;
    let due = 0;
    let heldUp = -Infinity;
    let at = [];
    let moved = -Infinity;
    let last = -Infinity;
    let timer = 0;
    const waiting = [];
    const tell = () => {
      timer = 0;
      const now = performance.now();
      if (now - due > BEAT && due - moved < STILL + BEAT) heldUp = now;
      const wait = Math.min(Math.max(Math.max(moved, heldUp) + STILL, last + EVERY), (waiting[0]?.since ?? now) + AT_LAST) - now;
      if (wait > 0 && !hook.toWorker) {
        due = now + Math.min(wait, BEAT);
        return void (timer = setTimeout(tell, due - now));
      }
      last = now;
      for (const { resolve } of waiting.splice(0)) resolve();
    };
    // Whether the view's on the move, when Ligma's other scripts leave what
    // can wait: a few milliseconds of theirs is a frame of a fast screen
    hook.moving = () => !hook.toWorker && performance.now() - moved < STILL;
    // Resolves once Figma may be told
    hook.still = () =>
      new Promise((resolve) => {
        const now = performance.now();
        waiting.push({ resolve, since: now });
        if (timer) return;
        // Whether it was held up since the view moved isn't known
        if (now - moved < LATELY) heldUp = Math.max(heldUp, now + BEAT - STILL);
        due = now;
        tell();
      });
    return ({ canvasToPixels: { scale = 1, offset } = {} }) => {
      if (Object.is(scale, at[0]) && Object.is(offset?.x, at[1]) && Object.is(offset?.y, at[2])) return;
      at = [scale, offset?.x, offset?.y];
      moved = performance.now();
    };
  })();
  // What Figma drew the canvas from last, which is another for another page
  let canvasRoot = null;
  function send(f, edited) {
    // One had for what's under the pointer in outline mode isn't shown
    const unseen = hook.outlines?.unseen();
    if (!unseen) watchView(f);
    const whole = rect ?? measure() ?? [0, 0, innerWidth, innerHeight];
    const [cx, cy, cw, ch] = inWindow(whole);
    const dpr = f.devicePixelRatio ?? devicePixelRatio;
    const ui = f.uiCommands instanceof Uint8Array ? f.uiCommands : new Uint8Array(0);
    const color = f.backgroundColor ?? {};
    let settings = null;
    let guides;
    try {
      settings = window.__ligmaNative?.settings?.() ?? null;
      const { scale = 1, offset } = f.canvasToPixels ?? {};
      if (!unseen) guides = window.__ligmaNative?.guides?.([-(offset?.x ?? 0) / scale, -(offset?.y ?? 0) / scale, (whole[2] * dpr) / scale, (whole[3] * dpr) / scale], edited || f.canvasRootNodeId !== canvasRoot, f.updateMode === 0);
      if (!unseen) canvasRoot = f.canvasRootNodeId;
    } catch {}
    // While a frame's dragged or an auto layout's items slide, Figma draws
    // the scene in parts, so they move without it being sent again, and the
    // root is all but those
    const { staticLayer, dynamicLayers } = f.renderLayers;
    const layers = dynamicLayers?.length
      ? dynamicLayers.map((layer) => ({
          root: layer.treeRootId,
          x: layer.offsetToInitialAbsTransform?.x ?? 0,
          y: layer.offsetToInitialAbsTransform?.y ?? 0,
          opacity: layer.opacity ?? 1,
          masks: Array.from(layer.maskAlphaRootIds ?? []),
        }))
      : undefined;
    const view = {
      // From the corner of the canvas's part in the window
      ox: (f.canvasToPixels?.offset?.x ?? 0) - (cx - whole[0]) * dpr,
      oy: (f.canvasToPixels?.offset?.y ?? 0) - (cy - whole[1]) * dpr,
      scale: f.canvasToPixels?.scale ?? 1,
      dpr,
    };
    const shown = { x: -view.ox / view.scale, y: -view.oy / view.scale, width: (cw * dpr) / view.scale, height: (ch * dpr) / view.scale };
    const header = headed(
      JSON.stringify({
        session,
        seq: ++seq,
        mode: f.updateMode,
        root: layers ? staticLayer.treeRootId : f.canvasRootNodeId,
        layers,
        released: Array.from(f.releasedNodeIds ?? []),
        ...(hook.outlines?.header(view, shown, f.canvasRootNodeId) ?? view),
        bg: [color.red ?? 0, color.green ?? 0, color.blue ?? 0, color.alpha ?? 0],
        checker: f.checkerboardStyle ?? 0,
        grid: !!f.pixelGrid,
        preview: f.isPixelPreviewEnabled ? settings?.preview || 1 : 0,
        outline: settings?.outline ?? -1,
        cx,
        cy,
        cw,
        ch,
        visible: document.visibilityState === "visible",
        at: systemNow(),
        ui: ui.length,
        guides,
        page: pageSince(),
      }),
    );
    // Written from where Figma left them, not copied into one buffer first,
    // which for a whole scene held the page up for tens of milliseconds
    const chunks = [header, ...forestParts(f.renderTreeForest), ui];
    hook.sent++;
    if (ring(chunks)) {
      lost.frames = 0;
      if (unseen) return;
      // Handed over by now, whatever comes of this
      try {
        sentFrame(seq, viewOf(f, whole, dpr));
      } catch {}
      return;
    }
    fetch(location.origin + hook.pushTo + `f${session}-${seq}`, { method: "POST", body: new Blob(chunks), cache: "no-store", credentials: "omit" })
      .then((response) => {
        if (response.status !== 204) throw new Error(`${response.status}`);
        lost.frames = 0;
      })
      // Those on their way as it's let go of aren't lost
      .catch((error) => hook.pushTo && lostFrame(error));
  }

  // What Figma puts over the canvas as HTML, comment pins, cursors and the
  // rest, isn't at a frame's view when the frame's sent. Figma's own renderer
  // draws in a worker, which shows a frame an update of the page after it's
  // sent, so Figma tells its interface of a view only then. Ligma shows a
  // frame as it comes, so it has the interface told in the update that sent
  // it (see `lead`), and the HTML moves in the same one. Chrome puts the HTML
  // on screen once that update's drawn, a few milliseconds after the page's
  // frame callbacks end. So Ligma's told, as each of those ends, the latest
  // frame whose view the HTML is at, through the ring, and can hold a frame
  // till then, both reaching the screen together (see `Hub::drawn` in
  // present.rs). Not from a task after the page's frame, which the page's
  // other tasks held up by milliseconds, a refresh or more of a fast screen
  //
  // The view Figma's interface was last told of: the canvas's part of the
  // page, the point of the canvas in the middle of it and the zoom. A new
  // object each time it's told. Null where it's not as expected, as no frame
  // would ever be found at it, and Ligma would hold each for it
  const PLACED = ["x", "y", "width", "height", "offsetX", "offsetY", "zoomScale"];
  const told = () => {
    try {
      const info = window._fullscreen_?.getViewportInfo?.();
      // Till Figma's app is there, and on pages without one, asked for at
      // each frame, where throwing takes many times as long as the rest
      if (!info) return null;
      for (const name of PLACED) if (typeof info[name] !== "number") return null;
      return info;
    } catch {
      return null;
    }
  };
  // The views of the frames sent last, as Figma tells its interface of one,
  // and how far apart in device pixels two are the same: Figma keeps them
  // as 32 bit floats, so far from the canvas's origin they're that coarse
  const VIEWS = 64;
  const views = [];
  function viewOf(f, whole, dpr) {
    const info = told();
    const to = f.canvasToPixels;
    if (!info || !(to?.scale > 0)) return null;
    const [x, y] = [to.offset?.x ?? 0, to.offset?.y ?? 0];
    return {
      x: ((info.x - whole[0] + info.width / 2) * dpr - x) / to.scale,
      y: ((info.y - whole[1] + info.height / 2) * dpr - y) / to.scale,
      scale: to.scale,
      zoom: to.scale / dpr,
      slack: 0.01 + 5e-7 * (Math.abs(x) + Math.abs(y)),
    };
  }
  const htmlAt = (view, info) =>
    Math.abs(view.zoom - info.zoomScale) <= 1e-6 * view.zoom && Math.abs(view.x - info.offsetX) * view.scale < view.slack && Math.abs(view.y - info.offsetY) * view.scale < view.slack;

  // Figma's app, whose `updateViewportInfo` tells its interface of a view,
  // and that as Figma has it, or null where it's not as expected
  let app = null;
  let tell = null;
  // The last view the interface was told of ahead of Figma, and what it was
  // told. Figma then telling it the same is no news: passed on, it'd have
  // the interface rendered again for it, a millisecond or two of each frame
  let led = null;
  let ledTo = null;
  // The view of the last frame sent, till the interface's told of it
  let leads = null;
  function follow() {
    if (app === window._fullscreen_) return;
    app = window._fullscreen_;
    const own = app?.updateViewportInfo;
    const ownFrame = app?.onFrame;
    tell = typeof own === "function" && own.length === 9 && typeof ownFrame === "function" ? own : null;
    led = null;
    if (!tell) return;
    // Right after the app's part of the page's frame, as Figma tells it
    // during that: comment pins are placed next in the same frame, and told
    // any later they'd be a frame behind
    app.onFrame = function () {
      const run = () => ownFrame.apply(this, arguments);
      const result = hook.outlines ? hook.outlines.frame(run) : run();
      lead();
      return result;
    };
    app.updateViewportInfo = function (x, y, width, height, offsetX, offsetY, zoomScale, isZooming, isPanning) {
      const info = led && this === app ? told() : null;
      const same = info && info === ledTo && info.x === x && info.y === y && info.width === width && info.height === height && info.zoomScale === zoomScale && info.isZooming === isZooming && info.isPanning === isPanning;
      if (same && htmlAt(led, { offsetX, offsetY, zoomScale })) return;
      led = null;
      return own.apply(this, arguments);
    };
  }
  // The zoom has to be Figma's to the last bit, as its comment pins take a
  // hair's difference between two for a zoom under way, and hide till it's
  // over. A frame has it only times the screen's scale, so it's the one told
  // before, where that's the same, or else asked for
  function zoomOf(view, info) {
    const same = (zoom) => Math.abs(view.zoom - zoom) <= 1e-6 * view.zoom;
    if (same(info.zoomScale)) return info.zoomScale;
    const zoom = window.figma?.viewport?.zoom;
    return same(zoom) ? zoom : null;
  }
  function lead() {
    const view = leads;
    leads = null;
    const info = view && tell && told();
    if (!info || htmlAt(view, info)) return;
    try {
      const zoom = zoomOf(view, info);
      if (!zoom) return;
      tell.call(app, info.x, info.y, info.width, info.height, view.x, view.y, zoom, info.isZooming, info.isPanning);
      led = view;
      ledTo = told();
    } catch {
      // Told by Figma alone, as late as it does
      tell = null;
    }
  }

  let inFrame = 0;
  const requestFrame = window.requestAnimationFrame;
  window.requestAnimationFrame = function (callback) {
    if (typeof callback !== "function") return requestFrame.apply(window, arguments);
    return requestFrame.call(window, (time) => {
      inFrame++;
      try {
        return callback(time);
      } finally {
        inFrame--;
        if (!inFrame) ended(time);
      }
    });
  };
  // The latest frame Ligma's been told the HTML is at, the page's frame that
  // moved the HTML there, and what was looked at last, to look again only
  // once something's new
  let shown = 0;
  let movedIn = -1;
  let looked = null;
  let lookedTo = 0;
  let asked = false;
  // `at` is when the page's frame that moved the HTML ended, for Ligma to
  // show the frame as Chrome shows the HTML, or 0 where the HTML hasn't moved
  // `taken` once Chrome has taken that frame of the page's to draw
  const mark = new Float64Array(3);
  const marked = [new Uint8Array(mark.buffer)];
  const drawn = (at, taken = 0) => {
    mark[0] = shown;
    mark[1] = at;
    mark[2] = taken;
    ring(marked, RING_DRAWN);
  };
  // The page's frame ends with its layout, painting and handing over to
  // Chrome's compositor, which take from nothing to milliseconds after its
  // callbacks. A task can't run before that, and one this urgent runs next
  const postTask = window.scheduler?.postTask?.bind(window.scheduler);
  const URGENT = { priority: "user-blocking" };
  const nowTaken = () => drawn(systemNow(), 1);
  const ignore = () => {};
  let takes = -1;
  function htmlMoved(time) {
    drawn(systemNow());
    if (takes === time || !postTask) return;
    takes = time;
    postTask(nowTaken, URGENT).catch(ignore);
  }
  // A frame callback of the page's has ended
  function ended(time) {
    lead();
    const info = told();
    if (info === looked && seq === lookedTo) {
      // Told of each later callback of a frame that moved the HTML, as the
      // frame ends with the last
      if (movedIn === time) htmlMoved(time);
      return;
    }
    looked = info;
    lookedTo = seq;
    let latest = 0;
    if (info) {
      for (let i = views.length - 1; i >= 0 && !latest; i--) if (views[i].view && htmlAt(views[i].view, info)) latest = views[i].seq;
    } else {
      // Figma's app isn't where it was: as before, the frames sent by now
      latest = seq;
    }
    if (latest > shown) {
      shown = latest;
      movedIn = time;
      htmlMoved(time);
    } else if (movedIn === time) {
      htmlMoved(time);
    }
  }
  function sentFrame(seq, view) {
    views.push({ seq, view });
    if (views.length > VIEWS) views.shift();
    // From the first on, moved or not, for outline mode
    follow();
    // The HTML's been there since a frame of the page's before, as when
    // the view's not moved: nothing of the page's to wait for
    const info = told();
    if (view && info && info === looked && htmlAt(view, info)) {
      shown = seq;
      drawn(0);
      return;
    }
    // Figma's worker, when it draws, shows frames as late as Figma has it
    leads = hook.toWorker ? null : view;
    if (inFrame || asked) return;
    // Sent outside the page's frames: looked at as the next ends, should no
    // callback of Figma's run in it
    asked = true;
    requestFrame.call(window, (time) => {
      asked = false;
      ended(time);
    });
  }

  // Memory shared with Ligma that frames go through (see `read_ring` in
  // run.rs): the bytes written in all and those Ligma has read, then parts of
  // frames, round. A frame bigger than what's free goes in parts, waiting for
  // Ligma to read the ones before, which it does within a millisecond or so.
  // A part flagged `RING_DRAWN` is no frame's: it's the last frame sent the
  // page has drawn its own part of, and when
  const RING_HEADER = 64;
  const RING_PART = 4 << 20;
  const RING_WAIT = 100;
  const RING_DRAWN = 4;
  let shared = null;
  // Once Ligma's not read for RING_WAIT, frames go as requests a while,
  // twice as long each time in a row, from a second up to half a minute
  // `ready` is another number each time Ligma's to look at the tab, which it
  // sees where it reads frames, so it needn't ask the page now and then
  let ringRest = 0;
  let ringRested = 0;
  let ready = performance.timeOrigin;
  const nowReady = () => {
    if (shared && hook.frames) shared.positions[3] = ++ready;
  };
  window.chrome?.webview?.addEventListener("sharedbufferreceived", (event) => {
    if (!event.additionalData?.ligmaFrames) return;
    const buffer = event.getBuffer();
    const positions = new Float64Array(buffer, 0, 4);
    // Starting from what Ligma has read
    positions[0] = positions[1];
    shared = { positions, bytes: new Uint8Array(buffer, RING_HEADER), view: new DataView(buffer, RING_HEADER), capacity: buffer.byteLength - RING_HEADER };
    ringRest = 0;
    ringRested = 0;
    nowReady();
  });
  // With nothing written for a while, Ligma stops looking for what is, and
  // says so in the ring's third number. It's told here once something's about
  // to be, by input, which Figma takes longer to draw for than this takes to
  // reach Ligma, and else as it's written. Told after it's written too, as it
  // may have stopped looking meanwhile
  function wake() {
    if (!shared?.positions[2] || !hook.pushTo) return;
    shared.positions[2] = 0;
    fetch(location.origin + hook.pushTo + "wake", { method: "POST", cache: "no-store", credentials: "omit" }).catch(() => {});
  }
  for (const type of ["pointermove", "pointerdown", "wheel", "keydown"]) addEventListener(type, wake, { capture: true, passive: true });
  function ring(chunks, flags = 0) {
    if (!shared || (ringRest && performance.now() < ringRest)) return false;
    // Taken back by the browser
    if (!shared.positions.length) shared = null;
    if (!shared) return false;
    wake();
    const { positions, bytes, view, capacity } = shared;
    let length = 0;
    for (const part of chunks) length += part.length;
    // Where the next byte to write is: in which chunk, and how far into it
    let chunk = 0;
    let within = 0;
    let offset = 0;
    let waiting = 0;
    let read = positions[1];
    do {
      const written = positions[0];
      const at = written % capacity;
      const free = capacity - (written - positions[1]);
      const end = capacity - at;
      const rest = length - offset;
      // Too little before the end for a part worth writing
      if (end - 8 < Math.min(rest, 4096) && free >= end) {
        if (end >= 8) view.setUint32(at, 0xffffffff, true);
        positions[0] = written + end;
        continue;
      }
      const part = Math.min(rest, RING_PART, Math.min(free, end) - 8);
      if (part <= 0 || (part < rest && part < 4096)) {
        // Ligma reading, or not: then frames go as requests a while
        const now = performance.now();
        if (positions[1] !== read) {
          read = positions[1];
          waiting = now;
        } else if (!waiting) {
          waiting = now;
        } else if (now - waiting > RING_WAIT) {
          if (!offset) {
            ringRested = Math.min(ringRested ? ringRested * 2 : 1000, 30000);
            ringRest = now + ringRested;
          }
          return false;
        }
        continue;
      }
      view.setUint32(at, part, true);
      // The first of several says how long they are together, in KB
      const more = offset + part < length;
      view.setUint32(at + 4, (more ? 1 : 0) | (offset ? 2 : 0) | flags | (more && !offset ? Math.min(Math.ceil(length / 1024), 0xffffff) << 8 : 0), true);
      for (let left = part, to = at + 8; left > 0; ) {
        const from = chunks[chunk];
        const take = Math.min(left, from.length - within);
        if (take > 0) bytes.set(within === 0 && take === from.length ? from : from.subarray(within, within + take), to);
        to += take;
        left -= take;
        within += take;
        if (within >= from.length) {
          chunk++;
          within = 0;
        }
      }
      positions[0] = written + 8 + Math.ceil(part / 8) * 8;
      offset += part;
    } while (offset < length);
    ringRested = 0;
    hook.ringed++;
    wake();
    return true;
  }

  // What's behind Figma's canvas made transparent, but for a backing of the
  // page's own background everywhere else, so the tab shows Ligma's layer
  // only where the canvas is. The backing is four strips of plain color
  // around the canvas, which Chrome keeps no pixels for. One layer the size
  // of the window with the canvas cut out of it took 30 MB of video memory
  const STYLE = "ligma-native-under";
  let watcher = null;
  let style = null;
  const hole = () => {
    const canvas = document.querySelector(".gpu-view-content canvas") ?? document.querySelector("canvas");
    if (!canvas || !style) return;
    const own = canvas.getBoundingClientRect();
    // What holds the canvas, while it's a canvas Figma's made again and
    // not yet sized (see `measure`)
    const box = canvas.parentElement?.getBoundingClientRect();
    const r = box && (Math.abs(own.width - box.width) > 2 || Math.abs(own.height - box.height) > 2) ? box : own;
    const [w, h] = [innerWidth, innerHeight];
    const strip = (selector, left, top, width, height) => `
      ${selector} {
        content: ""; position: fixed; z-index: -1; pointer-events: none;
        background: var(--color-bg, #2c2c2c);
        left: ${left}px; top: ${top}px; width: ${Math.max(0, width)}px; height: ${Math.max(0, height)}px;
      }`;
    // Over the panels' color appearance.rs gives them (its `SEAM`)
    const css = `
      html > body[data-ligma-editor], html .gpu-view-content, html .gpu-view-content > canvas {
        background-color: transparent !important; background-image: none !important;
      }
      html .gpu-view-content > canvas { opacity: 0 !important; }
      ${strip("html::before", 0, 0, w, r.top)}
      ${strip("html::after", 0, r.bottom, w, h - r.bottom)}
      ${strip("body::before", 0, r.top, r.left, r.height)}
      ${strip("body::after", r.right, r.top, w - r.right, r.height)}`;
    // Set again only as it changes, as it has all of the page styled again,
    // and Ligma has Figma draw by telling it the window's changed size
    if (style.textContent !== css) style.textContent = css;
  };
  // Again while it's on where Figma's put another canvas in
  const under = (on) => {
    watcher?.disconnect();
    watcher = null;
    removeEventListener("resize", hole);
    if (!on) {
      style?.remove();
      style = null;
      return;
    }
    if (!style) {
      // Measured before it's put in, as after it all of the page would be
      // styled and laid out again for that, 40 ms as a file opens, and once
      // more as it's told where the canvas is. One that's already in is only
      // told that by the watcher, once the page has been laid out anyway
      style = document.createElement("style");
      style.id = STYLE;
      hole();
      document.head.append(style);
    }
    const canvas = document.querySelector(".gpu-view-content canvas");
    if (canvas) {
      watcher = new ResizeObserver(hole);
      watcher.observe(canvas);
      if (canvas.parentElement) watcher.observe(canvas.parentElement);
    }
    addEventListener("resize", hole);
  };

  // While something is dragged on the canvas, Figma's side panels wait for
  // the drag to end. Redrawing them took about 15 of the 25 ms each frame of
  // a drag took, so the canvas followed the mouse at 40 fps. Figma redraws
  // them from its store's listeners, which it flushes once a frame, and from
  // its scene's deferrable listeners, which it lets run later anyway. What
  // Figma draws on the canvas, the size label included, keeps up. They catch
  // up once the canvas has had no input for `QUIET` ms after, as that takes
  // Figma's main thread 60 ms or so, which would hold up a pan or a hover
  // started right after
  const QUIET = 120;
  const panels = { dragging: false, holding: false, flush: null, deferred: new Set() };
  hook.panels = panels;
  {
    let down = null;
    let input = 0;
    let waiting = 0;
    const onCanvas = (target) => target instanceof Element && !!target.closest(".gpu-view-content");
    const catchUp = () => {
      waiting = 0;
      if (panels.dragging) return;
      const quiet = performance.now() - input;
      if (quiet < QUIET) {
        waiting = setTimeout(catchUp, QUIET - quiet);
        return;
      }
      panels.holding = false;
      const deferred = [...panels.deferred];
      panels.deferred.clear();
      for (const listeners of deferred) {
        try {
          listeners.runDeferredListeners();
        } catch {}
      }
      const flush = panels.flush;
      panels.flush = null;
      try {
        flush?.();
      } catch {}
    };
    const end = () => {
      down = null;
      if (!panels.dragging) return;
      panels.dragging = false;
      edits++;
      input = performance.now();
      // After Figma has seen the drag end
      if (!waiting) waiting = setTimeout(catchUp, QUIET);
    };
    const touched = (event) => {
      if (panels.holding && onCanvas(event.target)) input = performance.now();
    };
    addEventListener("wheel", touched, { capture: true, passive: true });
    addEventListener("pointermove", touched, { capture: true, passive: true });
    addEventListener("pointerdown", (event) => (down = event.button === 0 && onCanvas(event.target) ? [event.clientX, event.clientY] : null), true);
    addEventListener(
      "pointermove",
      (event) => {
        if (!down || panels.dragging) return;
        if (!(event.buttons & 1)) return end();
        if (Math.hypot(event.clientX - down[0], event.clientY - down[1]) > 2) panels.dragging = panels.holding = true;
      },
      true,
    );
    addEventListener("pointerup", end, true);
    addEventListener("pointercancel", end, true);
    addEventListener("blur", end);
    window.__ligmaModules?.patch([
      {
        // Flushes the store's listeners, which Figma calls each frame: the
        // export that takes nothing, as seen on 2026-11-13
        match: ["BeforeReactRender", "AfterReactRender", "subscribeImmediate"],
        getter: (value) =>
          typeof value !== "function" || value.length !== 0
            ? value
            : function () {
                if (panels.holding) {
                  panels.flush = value;
                  return;
                }
                panels.flush = null;
                return value.apply(this, arguments);
              },
      },
      {
        // Figma makes each frame in its animation frame but sends it to its
        // worker from a task queued after the page's own update, behind
        // whatever else is queued by then. A click that selects queued its
        // frame behind the side panels' update, 85 to 115 ms. Frames Ligma
        // takes don't reach the worker, so they're sent as they're made
        match: ["queueCanvasFrameToRenderWorker(", '"sendCanvasFrameToRenderWorker"'],
        source: (source) =>
          source.replace(
            /(\.request\("sendCanvasFrameToRenderWorker",[\w$]+,([\w$]+)\)\),\2,)!0\)/,
            "$1!(window.__ligmaHook&&!window.__ligmaHook.toWorker))",
          ),
      },
      {
        // Which nodes have animated custom effects (see `playbackNodes`)
        match: ["getPlaybackNodes(){", "hasAnimatedCustomEffectOrDescendant"],
        source: (source) =>
          source.replace(
            "getPlaybackNodes(){",
            "getPlaybackNodes(){return window.__ligmaHook?.playbackNodes?.(this)??this.__ligmaPlaybackNodes()}__ligmaPlaybackNodes(){",
          ),
      },
      {
        // The layers panel places its rows with 3D translations, for which
        // Chrome gives each row a layer of its own. Moved in 2D
        // they're drawn in the panel's layer
        many: true,
        match: ["translate3d(0px, ${", /displayName="Object(?:Row|sPanelView)"/],
        source: (source) => source.replace(/translate3d\(0px, (\$\{[^`]*?\})px, 0\)/g, "translate(0px, $1px)"),
      },
      {
        // Figma decodes each image a frame shows, at each size it's shown,
        // and hands the pixels to its worker. Ligma decodes its own, so
        // while Ligma draws they're left undecoded: hundreds as a file
        // opens, which held the main thread up and hundreds of MB of video
        // memory. They're marked as not yet handed over, so Figma hands
        // them all over when its worker draws again (see `worker`)
        match: ["_attemptPublish(", "_publishWhenDecoded(", "abandonInFlightDecodes(){"],
        source: (source) =>
          source.replace(
            /_attemptPublish\(([\w$]+),([\w$]+),([\w$]+)\)\{/,
            (all, publication, session, given) =>
              `${all}{const h=window.__ligmaHook;if(h&&!h.toWorker&&h.skipped){if(${given}?.kind==="pixels")try{${given}.decoded.image?.close?.()}catch{}h.skipped.add(this);return!0}if(h?.isSmall?.(${given}?.decoded?.image)){try{${given}.decoded.image.close()}catch{}h.again(this);return!0}}`,
          ),
      },
      {
        // Listeners some of which may run later
        match: ["deferrableListeners", "runDeferredListeners"],
        getter: (value) =>
          typeof value !== "function" || !value.prototype?.runDeferredListeners
            ? value
            : class extends value {
                runDeferredListeners(...args) {
                  if (!panels.holding) return super.runDeferredListeners(...args);
                  panels.deferred.add(this);
                  this.deferredCancel = () => panels.deferred.delete(this);
                }
              },
      },
    ]);
  }

  // React tells the components that read a context its value changed by
  // walking all of what's under its provider for them. Figma provides the
  // view's x, y, zoom and the like that way, around nearly all of its UI, so
  // each step of a pan or zoom walked some 6,600 components for each that
  // changed, for the 6 or so that read them, 3 ms of a zoom's frame. Once a
  // provider's walk has gone through that many, the context's readers are
  // kept as they read it, and only they're told, as the walk would have
  // told them. Contexts read by classes, which are told differently, or
  // with parts rendered on a server under them, are left to the walk
  const BIG_WALK = 500;
  // The components that read a context. React clears those it's taken off
  // the page, but in here they'd be held for as long as their context is
  // but for `tell`, and one that never changes is never told of
  const READERS_MOST = 4000;
  class Readers extends Set {
    most = READERS_MOST;
    add(reader) {
      super.add(reader);
      if (this.size > this.most) {
        this.most = Infinity;
        const prune = () => {
          for (const at of this) if (!at.return && !at.dependencies && !at.alternate) this.delete(at);
          this.most = Math.max(READERS_MOST, this.size * 2);
        };
        window.requestIdleCallback ? requestIdleCallback(prune) : setTimeout(prune);
      }
      return this;
    }
  }
  window.__ligmaContexts = {
    walked: new WeakSet(),
    walk: null,
    // The walk before, its readers kept if it was big enough to be worth it
    finish() {
      const walk = this.walk;
      this.walk = null;
      if (!walk) return;
      const { provider, context } = walk;
      if (walk.unsafe) {
        context.__ligmaWalkOnly = true;
        delete context.__ligmaReaders;
      } else if (walk.steps >= BIG_WALK) {
        for (const reader of walk.readers) context.__ligmaReaders.add(reader);
        this.walked.add(provider);
        if (provider.alternate) this.walked.add(provider.alternate);
        context.__ligmaBig = true;
      } else if (!context.__ligmaBig) delete context.__ligmaReaders;
    },
    begin(provider, context) {
      this.finish();
      if (context.__ligmaWalkOnly) return;
      context.__ligmaReaders ??= new Readers();
      this.walk = { provider, context, steps: 0, readers: [], unsafe: false };
    },
    step(fiber) {
      const walk = this.walk;
      if (!walk) return;
      walk.steps++;
      if (fiber.tag === 18) walk.unsafe = true;
    },
    found(fiber) {
      const walk = this.walk;
      if (!walk) return;
      walk.readers.push(fiber);
      if (fiber.tag === 1) walk.unsafe = true;
    },
    // Tells `context`'s readers under `provider`, as the walk does, unless
    // the provider hasn't been walked since its readers were kept
    tell(provider, context, lanes, schedule) {
      this.finish();
      const readers = context.__ligmaReaders;
      if (!readers || context.__ligmaWalkOnly || !(this.walked.has(provider) || (provider.alternate && this.walked.has(provider.alternate)))) return false;
      for (const reader of readers) {
        let reads = false;
        for (let at = reader.dependencies?.firstContext; at; at = at.next) if (at.context === context) reads = true;
        // Removed from the page, or no longer reading it
        if (!reads) {
          readers.delete(reader);
          continue;
        }
        if (reader.tag === 1) {
          context.__ligmaWalkOnly = true;
          return false;
        }
        // Told only by the provider nearest above it
        let above = reader.return;
        while (above && !(above.tag === 10 && above.type?._context === context)) above = above.return;
        if (!above) {
          readers.delete(reader);
          continue;
        }
        if (above !== provider && above !== provider.alternate) continue;
        reader.lanes |= lanes;
        if (reader.alternate) reader.alternate.lanes |= lanes;
        schedule(reader.return, lanes, above);
        reader.dependencies.lanes |= lanes;
      }
      return true;
    },
  };
  window.__ligmaModules?.patch([
    {
      // React's own: where it reads a context and where it walks for those
      // that read one (see `__ligmaContexts`). Left as it is unless each
      // part is found once
      match: ["memoizedValue:", "firstContext:", "._currentValue"],
      source: (source) => {
        const read = source.match(/function ([\w$]+)\(([\w$]+)\)\{var ([\w$]+)=\2\._currentValue;if\(([\w$]+)!==\2\)if\(\2=\{context:\2,memoizedValue:\3,next:null\},null===([\w$]+)\)\{if\(null===([\w$]+)\)throw/);
        const walk = source.match(/\}else for\(null!==\(([\w$]+)=([\w$]+)\.child\)&&\(\1\.return=\2\);null!==\1;\)\{var ([\w$]+)=\1\.dependencies;if\(null!==\3\)\{([\w$]+)=\1\.child;for\(var ([\w$]+)=\3\.firstContext;null!==\5;\)\{if\(\5\.context===([\w$]+)\)\{/);
        if (!read || !walk || source.split(read[0]).length !== 2 || source.split(walk[0]).length !== 2) return source;
        const [, reader, provider, deps, child, at, context] = walk;
        const quote = (name) => name.replace(/\$/g, "\\$");
        // Where the walk tells a reader: the lanes it's told of and what
        // schedules the work on the way to it
        const told = source
          .slice(walk.index)
          .match(new RegExp(`${quote(reader)}\\.lanes\\|=([\\w$]+),null!==\\(${quote(at)}=${quote(reader)}\\.alternate\\)&&\\(${quote(at)}\\.lanes\\|=\\1\\),([\\w$]+)\\(${quote(reader)}\\.return,\\1,${quote(provider)}\\)`));
        if (!told) return source;
        const [, lanes, schedule] = told;
        // The context read and the component rendering, which reads it
        const [, , readsOf, , , , rendering] = read;
        const L = "window.__ligmaContexts";
        return source
          .replace(read[0], () => read[0].replace("{var ", `{${readsOf}.__ligmaReaders&&${rendering}&&${readsOf}.__ligmaReaders.add(${rendering});var `))
          .replace(
            walk[0],
            () =>
              `}else if(!${L}||!${L}.tell(${provider},${context},${lanes},${schedule}))for(${L}&&${L}.begin(${provider},${context}),null!==(${reader}=${provider}.child)&&(${reader}.return=${provider});null!==${reader};){${L}&&${L}.step(${reader});var ${deps}=${reader}.dependencies;if(null!==${deps}){${child}=${reader}.child;for(var ${at}=${deps}.firstContext;null!==${at};){if(${at}.context===${context}){${L}&&${L}.found(${reader});`,
          );
      },
    },
  ]);

  // Images brought in, pasted, dropped or picked, handed to Ligma as soon
  // as they're in the page, under the SHA-1 of their bytes that Figma names
  // them by. Read back from Figma, behind its main thread busy with the
  // import, they came some 450 ms after the new node was drawn without
  // them. Kept a while for page.js (`image`) in case Ligma asks first
  const IMPORTED_KEEP = 30000;
  const IMPORTED_MOST = 64 << 20;
  hook.imported = new Map();
  {
    let held = 0;
    const forget = (hash, bytes) => {
      if (hook.imported.get(hash) !== bytes) return;
      hook.imported.delete(hash);
      held -= bytes.length;
    };
    const keep = (hash, bytes) => {
      if (hook.imported.has(hash)) return;
      for (const [oldest, kept] of hook.imported) {
        if (held + bytes.length <= IMPORTED_MOST) break;
        forget(oldest, kept);
      }
      hook.imported.set(hash, bytes);
      held += bytes.length;
      setTimeout(() => forget(hash, bytes), IMPORTED_KEEP);
    };
    // Hashed and handed over off the main thread, which Figma keeps busy
    // with the import, and which held each up till after Ligma had asked
    const HANDING = `onmessage = async ({ data: { image, to } }) => {
      const bytes = image instanceof Blob ? new Uint8Array(await image.arrayBuffer()) : image;
      const digest = await crypto.subtle.digest("SHA-1", bytes);
      const hash = Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, "0")).join("");
      if (to) fetch(to + "i" + hash, { method: "POST", body: bytes, cache: "no-store", credentials: "omit" }).catch(() => {});
      postMessage({ hash, bytes }, [bytes.buffer]);
    };`;
    let handing;
    const handOver = async (image) => {
      const to = hook.pushTo && !hook.toWorker ? location.origin + hook.pushTo : null;
      if (handing === undefined) {
        try {
          handing = new Worker(URL.createObjectURL(new Blob([HANDING], { type: "text/javascript" })));
          handing.onmessage = ({ data }) => keep(data.hash, data.bytes);
        } catch {
          handing = null;
        }
      }
      if (handing) return handing.postMessage({ image, to }, image instanceof Blob ? [] : [image.buffer]);
      const bytes = image instanceof Blob ? new Uint8Array(await image.arrayBuffer()) : image;
      const digest = await crypto.subtle.digest("SHA-1", bytes);
      const hash = Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, "0")).join("");
      if (to) fetch(to + `i${hash}`, { method: "POST", body: bytes, cache: "no-store", credentials: "omit" }).catch(() => {});
      keep(hash, bytes);
    };
    const imported = (file) => {
      if (!(file instanceof Blob) || !file.type.startsWith("image/") || file.size > IMPORTED_MOST) return;
      importedAt = performance.now();
      handOver(file).catch(() => {});
    };
    const files = (list) => {
      for (const file of list ?? []) imported(file);
    };
    // An image past 4096 pixels Figma makes smaller, and its image worker
    // encodes again, named by the SHA-1 of what the worker gives back. Read
    // back from Figma, a photo of 6000 by 4000 came half a second after the
    // new node, where the worker's done some 200 ms before it. Taken before
    // Figma's own listener, which goes on to make the node
    const ENCODED_WITHIN = 10000;
    let importedAt = -Infinity;
    const encoding = new WeakMap();
    const encoded = (ids, data) => {
      if (!ids.delete(data?.id)) return;
      const bytes = data.result?.encodedImage;
      if (bytes instanceof Uint8Array && bytes.length <= IMPORTED_MOST) handOver(bytes.slice()).catch(() => {});
    };
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (data) {
      try {
        if (data?.operation === "encode" && data.request?.type?.startsWith?.("image/") && performance.now() - importedAt < ENCODED_WITHIN) {
          let ids = encoding.get(this);
          if (!ids) {
            ids = new Set();
            encoding.set(this, ids);
            this.addEventListener("message", (event) => encoded(ids, event.data), true);
          }
          ids.add(data.id);
          // So Ligma waits for it rather than asking for it behind Figma
          if (hook.pushTo && !hook.toWorker) fetch(location.origin + hook.pushTo + "encoding", { method: "POST", body: "", cache: "no-store", credentials: "omit" }).catch(() => {});
        }
      } catch {}
      return post.apply(this, arguments);
    };
    addEventListener("paste", (event) => files(event.clipboardData?.files), true);
    addEventListener("drop", (event) => files(event.dataTransfer?.files), true);
    addEventListener("change", (event) => event.target instanceof HTMLInputElement && event.target.type === "file" && files(event.target.files), true);
  }

  // The browser only frees what Figma destroyed as its GPU's next given
  // something to do, and once the last preview is drawn nothing is: what
  // drew them, atlases of 64 MB, stayed for as long as the file was open.
  // So once Figma's done destroying, the GPU's given nothing to do
  const FREE_AFTER = 500;
  const freeing = new WeakMap();
  const freeSoon = (device) => {
    if (!device) return;
    clearTimeout(freeing.get(device));
    const free = () => {
      try {
        device.queue.submit([device.createCommandEncoder().finish()]);
      } catch {}
    };
    freeing.set(device, setTimeout(free, FREE_AFTER));
  };

  // While Ligma draws the canvas, Figma's main thread draws previews, exports
  // and what its shaders make for a few seconds now and then, and keeps the
  // textures for it for good, 150 MB of them. So one it hasn't used for
  // `PARK_AFTER` ms is parked: its pixels are copied off the GPU, packed (see
  // `packed`), as most of a preview's target is blank, and it's destroyed. As
  // Figma next uses it, it's made again with those same pixels, ahead of what
  // uses it. Figma keeps the texture, views and bind groups it has, and those
  // made of the new texture go in their place in each call that takes them.
  // One with a use not submitted yet can't be parked, nor one in a render
  // bundle, as what's in a bundle can't be changed. This is under what stands
  // in for images below, so it parks the textures they're drawn with too.
  // One that packs to more than a `PARK_WITHIN`th of its size, as photos and
  // most of what shaders draw do in any way that loses nothing, would only
  // move from the GPU's memory to the computer's. It stays, `dense`, and
  // isn't looked through again till something's drawn or copied to it
  const PARK_AFTER = 10000;
  // Each time one's brought back, or found dense, it waits twice as long, up
  // to this
  const PARK_AT_MOST = 80000;
  const PARK_WITHIN = 4;
  // Smaller ones aren't worth it, 128 px square
  const PARK_FROM = 65536;
  // Copied off the GPU, and looked through, this much at a time
  const PARK_BAND = 1 << 18;
  // How many there are, what they'd take on the GPU and what their pixels
  // take off it, those left as they're dense, the same by label (`kinds`),
  // what was read off the GPU in all, and how many were ever parked and
  // brought back
  // Set while an image's smaller copy is made, for it to be followed even if
  // it's too small to park, as it may be made larger: `enlarge` does that in
  // place, so the views and bind groups Figma has of it draw the larger one
  let following = false;
  let enlarge = null;
  hook.parked = { now: 0, freedMB: 0, keptMB: 0, dense: 0, denseMB: 0, kinds: {}, readMB: 0, parked: 0, back: 0, backMs: 0, longestMs: 0, failed: 0 };
  try {
    const { createTexture, createBindGroup, createCommandEncoder } = GPUDevice.prototype;
    const { createView, destroy } = GPUTexture.prototype;
    const { writeTexture, copyExternalImageToTexture, submit } = GPUQueue.prototype;
    const { beginRenderPass, beginComputePass, finish, copyTextureToBuffer } = GPUCommandEncoder.prototype;
    // Each of Figma's textures that may be parked: `real` is the one on the
    // GPU, Figma's own at first, or null while parked, and `version` counts
    // them. `last` is when it was last used, by `clock`, `by` the encoder
    // that last took it and `others` those before that may still hold it
    const states = new WeakMap();
    // Each view of one: what it's of, Figma's descriptor, and the view of
    // the texture it has now
    const viewsOf = new WeakMap();
    // Each bind group with one in it, with what it takes to make it again
    const groups = new WeakMap();
    const tracked = new Set();
    let clock = 0;
    // Looked over now and then for those not used for a while, till there's
    // none that may yet be parked
    let sweeping = false;
    const sweepSoon = () => {
      sweeping = true;
      setTimeout(sweep, PARK_AFTER / 5);
    };

    // Whether each device is lost, and all it had with it
    const devices = new WeakMap();
    const deviceOf = (device) => {
      let of = devices.get(device);
      if (!of) {
        devices.set(device, (of = { lost: false }));
        const known = of;
        device.lost.then(() => (known.lost = true));
      }
      return of;
    };
    // Each encoder, its passes and its commands: whether they're submitted.
    // Those Figma drops don't count once they're collected
    const encoders = new WeakMap();
    const pending = (encoder) => !!encoder && !encoder.submitted && !!encoder.ref.deref();
    const unsubmitted = (state) => {
      for (const encoder of state.others) if (!pending(encoder)) state.others.delete(encoder);
      return state.others.size > 0 || pending(state.by);
    };

    const texel = (format) => (/^stencil8$|^r8unorm$/.test(format) ? 1 : /^(rg8unorm|r16float)$/.test(format) ? 2 : /^((rgba|bgra)8unorm(-srgb)?|rg16float)$/.test(format) ? 4 : format === "rgba16float" ? 8 : 0);
    const parkable = (descriptor) => {
      const bytes = texel(descriptor?.format);
      if (!bytes || (descriptor.sampleCount ?? 1) !== 1 || (descriptor.dimension ?? "2d") !== "2d" || descriptor.usage & (GPUTextureUsage.TRANSIENT_ATTACHMENT ?? 0)) return null;
      const { size } = descriptor;
      const [width, height = 1, layers = 1] = Array.isArray(size) ? size : [size?.width, size?.height, size?.depthOrArrayLayers];
      return layers === 1 && (following || width * height * bytes >= PARK_FROM) ? { width, height, bytes } : null;
    };
    GPUDevice.prototype.createTexture = function (descriptor) {
      const of = parkable(descriptor);
      if (!of) return createTexture.apply(this, arguments);
      const { usage } = descriptor;
      const own = { ...descriptor, size: [of.width, of.height], usage: usage | GPUTextureUsage.COPY_SRC };
      const texture = createTexture.call(this, own);
      if (own.usage !== usage) Object.defineProperty(texture, "usage", { value: usage });
      own.usage |= GPUTextureUsage.COPY_DST;
      const levels = own.mipLevelCount ?? 1;
      let size = 0;
      for (let level = 0; level < levels; level++) size += Math.max(1, of.width >> level) * Math.max(1, of.height >> level) * of.bytes;
      const now = ++clock;
      const state = { ...of, device: this, on: deviceOf(this), descriptor: own, levels, size, real: texture, version: 0, pieces: null, last: now, by: null, others: new Set(), seen: 0, since: 0, wait: PARK_AFTER, pinned: size < PARK_FROM, dense: false, dead: false };
      states.set(texture, state);
      tracked.add(new WeakRef(state));
      sweeping || sweepSoon();
      return texture;
    };

    // Its pixels are for the caller to write
    enlarge = (texture, width, height) => {
      const state = states.get(texture);
      if (!state || state.dead || state.on.lost || state.levels > 1) return false;
      const old = state.real;
      const descriptor = { ...state.descriptor, size: [width, height] };
      state.real = createTexture.call(state.device, descriptor);
      Object.assign(state, { descriptor, width, height, size: width * height * state.bytes, pieces: null, pinned: false, dense: false, last: ++clock });
      sweeping || sweepSoon();
      state.version++;
      Object.defineProperties(texture, { width: { value: width, configurable: true }, height: { value: height, configurable: true } });
      if (old && !unsubmitted(state)) destroy.call(old);
      return true;
    };

    const waitLonger = (state) => (state.wait = Math.min(state.wait * 2, PARK_AT_MOST));
    // Made again with its pixels, even as Figma's about to clear it, as it
    // may yet drop the encoder that would
    const bringBack = (state) => {
      const start = performance.now();
      const { device, descriptor, bytes, pieces } = state;
      const texture = createTexture.call(device, descriptor);
      for (const { level, left, y, wide, height, data } of pieces)
        writeTexture.call(device.queue, { texture, mipLevel: level, origin: [left / bytes, y] }, unpacked(data, Math.ceil(wide / 4), height), { bytesPerRow: Math.ceil(wide / 4) * 4, rowsPerImage: height }, [wide / bytes, height]);
      state.real = texture;
      state.pieces = null;
      state.version++;
      waitLonger(state);
      const took = performance.now() - start;
      hook.parked.back++;
      hook.parked.backMs += took;
      hook.parked.longestMs = Math.max(hook.parked.longestMs, took);
    };
    // Its texture for something that uses it now, in an encoder or not, and
    // may change it (`writes`), as anything may that takes one for storage
    const use = (state, by, writes) => {
      state.last = ++clock;
      sweeping || sweepSoon();
      if (writes || state.descriptor.usage & GPUTextureUsage.STORAGE_BINDING) state.dense = false;
      if (by && by !== state.by) {
        if (state.by && !state.by.submitted) state.others.add(state.by);
        state.by = by;
      }
      if (!state.real && !state.dead) bringBack(state);
    };
    const viewNow = (of) => {
      const { state } = of;
      if (of.version !== state.version && !state.dead) {
        of.view = createView.call(state.real, of.descriptor);
        of.version = state.version;
      }
      return of.view;
    };
    // A view, or a texture given as one, to use in its place
    const inPlace = (view, by, writes = false) => {
      const of = view && viewsOf.get(view);
      const state = of ? of.state : view && states.get(view);
      if (!state) return view;
      use(state, by, writes);
      return of ? viewNow(of) : (state.real ?? view);
    };
    const place = (where, by, writes) => {
      const state = where && states.get(where.texture);
      if (!state) return where;
      use(state, by, writes);
      return !state.real || state.real === where.texture ? where : { ...where, texture: state.real };
    };

    GPUTexture.prototype.createView = function (descriptor) {
      const state = states.get(this);
      if (!state) return createView.apply(this, arguments);
      // Of one that's parked, it's made as it's used
      const view = createView.call(state.real ?? this, descriptor);
      viewsOf.set(view, { state, descriptor: descriptor && { ...descriptor }, view, version: state.real ? state.version : -1 });
      return view;
    };
    GPUTexture.prototype.destroy = function () {
      const state = states.get(this);
      if (state && !state.dead) {
        state.dead = true;
        state.last = ++clock;
        sweeping || sweepSoon();
        state.pieces = null;
        if (state.real && state.real !== this) destroy.call(state.real);
      }
      return destroy.call(this);
    };

    const sameGroup = (device, descriptor) => createBindGroup.call(device, { ...descriptor, entries: descriptor.entries.map((e) => ({ ...e, resource: inPlace(e.resource, null) })) });
    const copied = (resource) => (Object.getPrototypeOf(resource) === Object.prototype ? { ...resource } : resource);
    const versions = (of) => {
      let sum = 0;
      for (const state of of) sum += state.version;
      return sum;
    };
    GPUDevice.prototype.createBindGroup = function (descriptor) {
      const entries = descriptor?.entries;
      let of = null;
      let same = true;
      if (Array.isArray(entries))
        for (const entry of entries) {
          const resource = entry?.resource;
          const state = resource && (viewsOf.get(resource)?.state ?? states.get(resource));
          if (!state) continue;
          (of ??= []).push(state);
          if (inPlace(resource, null) !== resource) same = false;
        }
      if (!of) return createBindGroup.apply(this, arguments);
      const own = { ...descriptor, entries: entries.map((e) => ({ ...e, resource: copied(e.resource) })) };
      const group = same ? createBindGroup.call(this, descriptor) : sameGroup(this, own);
      groups.set(group, { device: this, descriptor: own, of, group, version: versions(of) });
      return group;
    };
    const groupNow = (kept, by, pinned) => {
      const { of } = kept;
      for (const state of of) {
        use(state, by, false);
        if (pinned) state.pinned = true;
      }
      const version = versions(of);
      if (version !== kept.version) {
        if (!of.some((state) => state.dead)) kept.group = sameGroup(kept.device, kept.descriptor);
        kept.version = version;
      }
      return kept.group;
    };
    for (const [pass, pinned] of [
      [GPURenderPassEncoder, false],
      [GPUComputePassEncoder, false],
      [GPURenderBundleEncoder, true],
    ]) {
      const { setBindGroup } = pass.prototype;
      pass.prototype.setBindGroup = function (index, group) {
        const kept = group && groups.get(group);
        if (!kept) return setBindGroup.apply(this, arguments);
        const now = groupNow(kept, encoders.get(this), pinned);
        if (now === group) return setBindGroup.apply(this, arguments);
        const args = [...arguments];
        args[1] = now;
        return setBindGroup.apply(this, args);
      };
    }

    const inside = (pass, by) => {
      if (by) encoders.set(pass, by);
      return pass;
    };
    GPUCommandEncoder.prototype.beginComputePass = function () {
      return inside(beginComputePass.apply(this, arguments), encoders.get(this));
    };
    GPUCommandEncoder.prototype.beginRenderPass = function (descriptor) {
      const by = encoders.get(this);
      const swap = (a) => {
        if (!a) return a;
        const view = inPlace(a.view, by, true);
        const resolveTarget = inPlace(a.resolveTarget, by, true);
        return view === a.view && resolveTarget === a.resolveTarget ? a : { ...a, view, ...(resolveTarget && { resolveTarget }) };
      };
      const colors = descriptor?.colorAttachments;
      if (!Array.isArray(colors)) return inside(beginRenderPass.apply(this, arguments), by);
      const colorAttachments = colors.map(swap);
      const depth = descriptor.depthStencilAttachment;
      const depthStencilAttachment = swap(depth);
      if (depthStencilAttachment === depth && colorAttachments.every((a, i) => a === colors[i])) return inside(beginRenderPass.apply(this, arguments), by);
      return inside(beginRenderPass.call(this, { ...descriptor, colorAttachments, ...(depth && { depthStencilAttachment }) }), by);
    };
    for (const [name, at] of [
      ["copyTextureToTexture", [0, 1]],
      ["copyTextureToBuffer", [0]],
      ["copyBufferToTexture", [1]],
    ]) {
      const copy = GPUCommandEncoder.prototype[name];
      GPUCommandEncoder.prototype[name] = function (...args) {
        const by = encoders.get(this);
        for (const i of at) args[i] = place(args[i], by, i === 1);
        return copy.apply(this, args);
      };
    }
    GPUQueue.prototype.writeTexture = function (destination, data, layout, size) {
      return writeTexture.call(this, place(destination, null, true), data, layout, size);
    };
    GPUQueue.prototype.copyExternalImageToTexture = function (source, destination, copySize) {
      return copyExternalImageToTexture.call(this, source, place(destination, null, true), copySize);
    };

    GPUDevice.prototype.createCommandEncoder = function () {
      const encoder = createCommandEncoder.apply(this, arguments);
      encoders.set(encoder, { submitted: false, ref: new WeakRef(encoder) });
      return encoder;
    };
    GPUCommandEncoder.prototype.finish = function () {
      const commands = finish.apply(this, arguments);
      const of = encoders.get(this);
      if (of) {
        of.ref = new WeakRef(commands);
        encoders.set(commands, of);
      }
      return commands;
    };
    GPUQueue.prototype.submit = function (commands) {
      if (!Array.isArray(commands)) commands = [...commands];
      const submitted = submit.call(this, commands);
      for (const one of commands) {
        const of = encoders.get(one);
        if (of) of.submitted = true;
      }
      return submitted;
    };

    // Rows of `across` words each, packed so that nothing's lost and they're
    // quick to unpack: words as they are, one repeated, or as in the row
    // above, each led by how many shifted by which of those it is
    const AS_IS = 0;
    const REPEATED = 1;
    const AS_ABOVE = 2;
    // Shorter ones go as they are, so it's never more than a word longer
    const LEAST = 4;
    // Used again each time, all but for the largest stencils, as so much made
    // for each band has the browser stop to collect it
    const scratches = [];
    const scratch = (which, length) => (length > PARK_BAND / 2 ? new Uint32Array(length) : (scratches[which] ??= new Uint32Array(PARK_BAND / 2)).subarray(0, length));
    const squeezed = (words, across, to) => {
      const { length } = words;
      let size = 0;
      let plain = -1;
      for (let at = 0; at < length; ) {
        const word = words[at];
        let repeated = at + 1;
        while (repeated < length && words[repeated] === word) repeated++;
        let above = at;
        if (at >= across) while (above < length && words[above] === words[above - across]) above++;
        const end = Math.max(repeated, above);
        if (end - at < LEAST) {
          if (plain < 0) to[(plain = size++)] = AS_IS;
          to[plain] += 4;
          to[size++] = word;
          at++;
          continue;
        }
        plain = -1;
        to[size++] = ((end - at) << 2) | (above === end ? AS_ABOVE : REPEATED);
        if (above !== end) to[size++] = word;
        at = end;
      }
      return to.slice(0, size);
    };
    // In as few calls as can be rather than word by word, as it's run too
    // seldom for the browser to have made it fast
    const unpacked = (data, across, height) => {
      const words = scratch(0, across * height);
      for (let from = 0, at = 0; from < data.length; ) {
        const kind = data[from] & 3;
        const end = at + (data[from++] >>> 2);
        if (kind === REPEATED) words.fill(data[from++], at, end);
        else if (kind === AS_IS) {
          if (end - at > 8) words.set(data.subarray(from, from + end - at), at);
          else for (let i = 0; at + i < end; i++) words[at + i] = data[from + i];
          from += end - at;
        } else {
          // Twice as many rows each time, as those copied can be copied too
          const row = at - across;
          for (let to = at; to < end; to += to - row) words.copyWithin(to, row, Math.min(to, row + end - to));
        }
        at = end;
      }
      return words;
    };
    // What's not blank in rows copied off the GPU, `stride` bytes each, in
    // tiles of 256 bytes by 64 rows, joined where they can be, or all of it
    // when it's to be `whole`
    const TILE = 256;
    const TILE_ROWS = 64;
    const packed = (mapped, stride, bytes, level, top, width, height, whole) => {
      const words = new Uint32Array(mapped);
      const across = stride / TILE;
      let pieces = [];
      for (let y = 0; y < height; y += TILE_ROWS) {
        const rows = Math.min(TILE_ROWS, height - y);
        for (let tile = 0, from = -1; tile <= across; tile++) {
          let blank = true;
          for (let row = 0; tile < across && blank && row < rows; row++) {
            const start = ((y + row) * stride + tile * TILE) / 4;
            let any = 0;
            for (let i = 0; i < TILE / 4; i++) any |= words[start + i];
            blank = any === 0;
          }
          if (!blank && from < 0) from = tile;
          if (!blank || from < 0) continue;
          const left = from * TILE;
          const wide = Math.min(tile * TILE, width * bytes) - left;
          from = -1;
          const above = pieces.find((piece) => piece.left === left && piece.wide === wide && piece.y + piece.height === top + y);
          if (above) above.height += rows;
          else pieces.push({ level, left, y: top + y, wide, height: rows });
        }
      }
      if (whole && pieces.length) pieces = [{ level, left: 0, y: top, wide: width * bytes, height }];
      const all = scratch(0, words.length);
      const to = scratch(1, words.length + 1);
      for (const piece of pieces) {
        const { left, wide, height } = piece;
        // In whole words, the last with what's past the row's end in it
        const across = Math.ceil(wide / 4);
        for (let row = 0; row < height; row++) {
          const start = ((piece.y - top + row) * stride + left) / 4;
          all.set(words.subarray(start, start + across), row * across);
        }
        piece.data = squeezed(all.subarray(0, across * height), across, to);
      }
      return pieces;
    };
    const park = async (state) => {
      const { device, real, width, height, bytes, last, descriptor } = state;
      const queue = device.queue;
      // Left for later while the view moves too
      const not = () => state.last !== last || state.on.lost || hook.toWorker || hook.moving();
      if (not() || unsubmitted(state)) return;
      // Stencils can only be copied and written whole
      const whole = descriptor.format === "stencil8";
      const strideOf = (width) => Math.ceil((width * bytes) / 256) * 256;
      const most = strideOf(width);
      const band = whole ? most * height : Math.min(most * height, Math.max(PARK_BAND, most * TILE_ROWS));
      let buffer = null;
      const pieces = [];
      let kept = 0;
      try {
        for (let level = 0; level < state.levels; level++) {
          const across = Math.max(1, width >> level);
          const down = Math.max(1, height >> level);
          const stride = strideOf(across);
          const rows = whole ? down : Math.max(TILE_ROWS, Math.floor(band / stride / TILE_ROWS) * TILE_ROWS);
          for (let y = 0; y < down; y += rows) {
            const tall = Math.min(rows, down - y);
            const size = stride * tall;
            device.pushErrorScope("out-of-memory");
            device.pushErrorScope("validation");
            buffer ??= device.createBuffer({ label: "Ligma parking", size: band, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST });
            const encoder = createCommandEncoder.call(device);
            copyTextureToBuffer.call(encoder, { texture: real, mipLevel: level, origin: [0, y] }, { buffer, bytesPerRow: stride, rowsPerImage: tall }, [across, tall]);
            submit.call(queue, [finish.call(encoder)]);
            const errors = [device.popErrorScope(), device.popErrorScope()];
            const [wrong, ...others] = await Promise.all([...errors, buffer.mapAsync(GPUMapMode.READ, 0, size)]);
            if (wrong || others[0]) throw wrong ?? others[0];
            if (not()) return;
            hook.parked.readMB += size / 1e6;
            const found = packed(buffer.getMappedRange(0, size), stride, bytes, level, y, across, tall, whole);
            buffer.unmap();
            for (const { data } of found) kept += data.byteLength;
            if (kept * PARK_WITHIN > state.size) {
              state.dense = true;
              waitLonger(state);
              return;
            }
            pieces.push(...found);
          }
        }
        state.real = null;
        state.pieces = pieces;
        destroy.call(real);
        hook.parked.parked++;
      } catch {
        // Left as it is from now on
        state.pinned = true;
        if (!state.on.lost) hook.parked.failed++;
      } finally {
        buffer?.destroy();
        freeSoon(device);
      }
    };
    // Those not used for long enough parked, one at a time
    const sweep = async () => {
      const now = performance.now();
      const idle = [];
      for (const ref of tracked) {
        const state = ref.deref();
        if (!state || state.dead || state.on.lost) tracked.delete(ref);
        else if (state.seen !== state.last) {
          state.seen = state.last;
          state.since = now;
          if (state.others.size) unsubmitted(state);
        } else if (state.real && !state.pinned && !state.dense && now - state.since >= state.wait) idle.push(ref);
      }
      for (const ref of idle) {
        const state = ref.deref();
        if (state) await park(state);
      }
      const none = () => ({ now: 0, freedMB: 0, keptMB: 0, dense: 0, denseMB: 0 });
      const all = none();
      const kinds = {};
      for (const ref of tracked) {
        const state = ref.deref();
        if (!state?.pieces && !state?.dense) continue;
        for (const of of [all, (kinds[state.descriptor.label || "unlabelled"] ??= none())]) {
          of[state.pieces ? "now" : "dense"]++;
          of[state.pieces ? "freedMB" : "denseMB"] += state.size / 1e6;
          for (const { data } of state.pieces ?? []) of.keptMB += data.byteLength / 1e6;
        }
      }
      Object.assign(hook.parked, all, { kinds });
      sweeping = false;
      for (const ref of tracked) {
        const state = ref.deref();
        if (state && (state.dead || (state.real && !state.pinned && !state.dense && !state.on.lost))) return sweepSoon();
      }
    };
  } catch {}

  // Figma's main thread decodes the images in a file as it opens and copies
  // each to its own GPU, for what it still draws itself while Ligma draws the
  // canvas: layer previews, thumbnails and exports. Of 319 in a file, it drew
  // with 28. So each is given a stand-in texture of a pixel, which tells
  // Figma its own size, and its pixels are kept as Figma decoded them, off
  // the GPU, till Figma first draws with it, as it makes a bind group with
  // it, or copies to or from it. It's made then, at once, with those pixels,
  // and used in the stand-in's place from then on. Figma draws with most of
  // those it does within seconds of decoding them, for layer previews, which
  // need no more than `PREVIEW` pixels across, so as soon as it's decoded an
  // image is kept no larger than that, 4 MB rather than up to 64. An image
  // not drawn with after `KEEP_FULL` ms is kept only `SAFETY` pixels across.
  // Both are made where Figma decodes it, in its worker (`inWorker`), as
  // made here each held Figma up 10 ms or more, with thousands in a file.
  // Before Figma draws layers for an export, a thumbnail or a
  // preview, it makes sure their images are loaded (`loadAllImagesUnder`),
  // and those it's about to draw are decoded again then, as Figma decoded
  // them (`imagesNeeded`). What it draws without asking gets the smaller copy
  // (counted in `fromSafety`). Most are never drawn at all, so it's the pixels
  // of a copy that small packed that are kept, unpacked as they're drawn
  // Held 30 s, a file of 1,700 images opening kept 1.5 GB of them at once
  const KEEP_FULL = 5000;
  const SAFETY = 128;
  const PREVIEW = 1024;
  // Images Figma decodes for thumbnails, no larger than this across
  const THUMBNAIL = 512;
  // The most bytes of `PREVIEW` copies kept at once, of those Figma's drawn
  // none with yet, and of those it's yet to be told of. The oldest past it
  // are kept only `SAFETY` across then and there: a file's hundreds decoded
  // in a few seconds, or during a pan, took 2.4 MB each
  const PREVIEWS_MOST = 48 << 20;
  // Images Figma decodes larger than it draws, made smaller on a canvas, it
  // writes as bytes (`written`) rather than copying from a bitmap, and those
  // are kept the same way
  // The most MB there's been of each that `PREVIEWS_MOST` holds down, and the
  // least it could be for all those drawn so far to be as they were
  hook.images = { deferred: 0, written: 0, drawn: 0, fromSafety: 0, shrunk: 0, restored: 0, failed: 0, keptMB: 0, packed: 0, untoldMostMB: 0, undrawnMostMB: 0, undrawnNeededMB: 0, there: 0, stretched: 0, scaled: 0, twice: 0 };
  // Runs in Figma's decoding worker before its own code. What `asked` marks
  // comes back made smaller, with its size, its smallest copy and the hash of
  // its file. Anything else, or whatever goes wrong, comes back as it was
  const inWorker = (PREVIEW, SAFETY) => {
    const asked = new Map();
    addEventListener("message", ({ data }) => {
      const mark = data?.ligma;
      const array = data?.request?.array ?? data?.array;
      if (!mark || !(array instanceof Uint8Array)) return;
      const hash = crypto.subtle.digest("SHA-1", array).then((digest) => Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, "0")).join(""));
      hash.catch(() => {});
      asked.set(data.id, { mark, hash });
    });
    const post = self.postMessage.bind(self);
    const smaller = (bitmap, most) => {
      const scale = most / Math.max(bitmap.width, bitmap.height);
      return createImageBitmap(bitmap, {
        resizeWidth: Math.max(1, Math.round(bitmap.width * scale)),
        resizeHeight: Math.max(1, Math.round(bitmap.height * scale)),
        resizeQuality: "high",
        premultiplyAlpha: "none",
        colorSpaceConversion: "none",
      });
    };
    // A small bitmap's pixels, with nothing asked of the GPU. Not by a canvas,
    // which gives the colors of see-through ones back a little off. Null if
    // they're in a way that isn't known
    const pixelsOf = async (bitmap) => {
      const frame = new VideoFrame(bitmap, { timestamp: 0 });
      try {
        const [, first, clear] = frame.format?.match(/^(RGB|BGR)(A|X)$/) ?? [];
        const pixels = new Uint32Array(bitmap.width * bitmap.height);
        if (!first || frame.allocationSize() !== pixels.byteLength) return null;
        await frame.copyTo(pixels);
        const solid = clear === "X" ? 0xff000000 : 0;
        if (first === "BGR") for (let i = 0; i < pixels.length; i++) pixels[i] = (pixels[i] & 0xff00ff00) | ((pixels[i] & 255) << 16) | ((pixels[i] >>> 16) & 255) | solid;
        else if (solid) for (let i = 0; i < pixels.length; i++) pixels[i] |= solid;
        return pixels;
      } finally {
        frame.close();
      }
    };
    // Those in about a third of their bytes, each as it is, the way QOI has
    // them (qoiformat.org), or null if they take no fewer
    const pack = async (bitmap) => {
      const { width, height } = bitmap;
      const pixels = await pixelsOf(bitmap);
      if (!pixels) return null;
      const out = new Uint8Array(pixels.length * 5 + 1);
      const seen = new Uint32Array(64);
      let last = 0xff000000;
      let at = 0;
      let run = 0;
      for (const pixel of pixels) {
        if (pixel === last) {
          if (++run === 63) {
            out[at++] = 0xfe;
            run = 0;
          }
          continue;
        }
        if (run) out[at++] = 0xc0 | (run - 1);
        run = 0;
        const [r, g, b] = [pixel & 255, (pixel >> 8) & 255, (pixel >> 16) & 255];
        const place = (r * 3 + g * 5 + b * 7) & 63;
        // By how much each differs from the last, which wraps around
        const green = ((g - (last >> 8)) << 24) >> 24;
        const red = (((r - last) << 24) >> 24) - green;
        const blue = (((b - (last >> 16)) << 24) >> 24) - green;
        const [x, y, z] = [red + green + 2, green + 2, blue + green + 2];
        if (seen[place] === pixel) out[at++] = place;
        else if ((pixel ^ last) >>> 24) {
          out[at++] = 0xff;
          out[at++] = r;
          out[at++] = g;
          out[at++] = b;
          out[at++] = pixel >>> 24;
        }
        else if ((x | y | z) >>> 2 === 0) out[at++] = 0x40 | (x << 4) | (y << 2) | z;
        else if (green >= -32 && green < 31 && red >= -8 && red < 8 && blue >= -8 && blue < 8) {
          out[at++] = 0x80 | (green + 32);
          out[at++] = ((red + 8) << 4) | (blue + 8);
        } else {
          out[at++] = 0xbf;
          out[at++] = r;
          out[at++] = g;
          out[at++] = b;
        }
        seen[place] = last = pixel;
      }
      if (run) out[at++] = 0xc0 | (run - 1);
      return at < pixels.byteLength ? { packed: out.slice(0, at), width, height } : null;
    };
    const answer = async (message, transfer, { mark, hash }) => {
      const result = message.result ?? message;
      const { bitmap } = result;
      const { width, height } = bitmap;
      const across = Math.max(width, height);
      const ligma = { token: mark.token, hash: await hash.catch(() => null), width, height, tiny: null, packed: null };
      let sent = transfer;
      try {
        // One Figma asked for smaller it makes so from the whole
        const [mostWide, mostHigh] = mark.most;
        const over = (mostWide > 0 && width > mostWide) || (mostHigh > 0 && height > mostHigh);
        // Unless it's a long one, of under half the pixels it may have
        const fits = !over || (mark.long && mostWide > 0 && mostHigh > 0 && width * height < mostWide * mostHigh * 0.5);
        if (fits && ligma.hash && across > SAFETY) {
          const tiny = await smaller(bitmap, SAFETY);
          const small = across > PREVIEW ? await smaller(bitmap, PREVIEW) : bitmap;
          if (small !== bitmap) bitmap.close();
          result.bitmap = small;
          ligma.tiny = tiny;
          sent = [small, tiny];
          ligma.packed = await pack(tiny);
          if (ligma.packed) sent.push(ligma.packed.packed.buffer);
        }
      } catch {}
      result.ligma = ligma;
      post(message, sent);
    };
    self.postMessage = (message, transfer) => {
      const found = asked.get(message?.id);
      if (found) asked.delete(message.id);
      if (found && (message.result ?? message)?.bitmap instanceof ImageBitmap) answer(message, transfer, found);
      else post(message, transfer);
    };
  };
  // The pixels its `pack` packed
  const unpack = ({ packed, width, height }) => {
    const pixels = new Uint32Array(width * height);
    const seen = new Uint32Array(64);
    let last = 0xff000000;
    for (let i = 0, at = 0; i < pixels.length; ) {
      const byte = packed[at++];
      if (byte >= 0xc0 && byte < 0xff) {
        pixels.fill(last, i, (i += byte - 0xbf));
        continue;
      }
      if (byte < 0x40) last = seen[byte];
      else {
        let r, g, b;
        let alpha = last >>> 24;
        if (byte === 0xff) [r, g, b, alpha] = [packed[at++], packed[at++], packed[at++], packed[at++]];
        else if (byte === 0xbf) [r, g, b] = [packed[at++], packed[at++], packed[at++]];
        else if (byte < 0x80) {
          r = (last + (byte >> 4) - 6) & 255;
          g = ((last >> 8) + ((byte >> 2) & 3) - 2) & 255;
          b = ((last >> 16) + (byte & 3) - 2) & 255;
        } else {
          const green = (byte & 63) - 32;
          const others = packed[at++];
          r = (last + green + (others >> 4) - 8) & 255;
          g = ((last >> 8) + green) & 255;
          b = ((last >> 16) + green + (others & 15) - 8) & 255;
        }
        last = ((alpha << 24) | (b << 16) | (g << 8) | r) >>> 0;
        seen[(r * 3 + g * 5 + b * 7) & 63] = last;
      }
      pixels[i++] = last;
    }
    return new ImageData(new Uint8ClampedArray(pixels.buffer), width, height);
  };
  hook.imageWorker = () => `try{(${inWorker})(${PREVIEW},${SAFETY})}catch{}`;
  try {
    const createTexture = GPUDevice.prototype.createTexture;
    const createView = GPUTexture.prototype.createView;
    const destroy = GPUTexture.prototype.destroy;
    const close = ImageBitmap.prototype.close;
    const copyExternal = GPUQueue.prototype.copyExternalImageToTexture;
    const write = GPUQueue.prototype.writeTexture;
    // Each stand-in's image: its device, Figma's descriptor and size, its
    // texture once drawn with (`version` counts new ones), till then its
    // pixels, and how Figma decoded them
    const images = new WeakMap();
    // Each view of a stand-in: its image, Figma's view descriptor, and the
    // view made of the image's texture
    const views = new WeakMap();
    // Each image Figma decoded on the main thread: its hash and the rest of
    // what it was decoded with
    const decodes = new WeakMap();
    // Images by hash, for an export's
    const byHash = new Map();
    let io = null;
    // Pixels kept, which Figma closing doesn't close
    const kept = new WeakSet();
    let keptBytes = 0;
    // The pixels a bitmap has, where one made smaller says its image's size
    const wide = Object.getOwnPropertyDescriptor(ImageBitmap.prototype, "width").get;
    const high = Object.getOwnPropertyDescriptor(ImageBitmap.prototype, "height").get;
    const pixels = (bitmap) => (bitmap.packed ? bitmap : { width: wide.call(bitmap), height: high.call(bitmap) });
    const bytesOf = (bitmap) => bitmap.packed?.length ?? wide.call(bitmap) * high.call(bitmap) * 4;
    // Those that came smaller from the worker: the smallest copy of each
    const smalls = new WeakMap();
    // Those smallest copies' pixels packed, kept in their place
    const packs = new WeakMap();
    // All that hold fewer pixels than they say, or none
    const lesser = new WeakSet();
    const keep = (bitmap) => {
      kept.add(bitmap);
      keptBytes += bytesOf(bitmap);
      hook.images.keptMB = Math.round(keptBytes / 1e6);
    };
    const letGo = (bitmap) => {
      if (!bitmap || !kept.has(bitmap)) return;
      kept.delete(bitmap);
      keptBytes -= bytesOf(bitmap);
      hook.images.keptMB = Math.round(keptBytes / 1e6);
      if (bitmap.packed) return;
      try {
        close.call(bitmap);
      } catch {}
    };
    ImageBitmap.prototype.close = function () {
      if (kept.has(this)) return;
      const tiny = smalls.get(this);
      if (tiny) close.call(tiny);
      smalls.delete(this);
      return close.call(this);
    };
    // What's kept of an image let go of, its bitmap or its bytes
    const release = (pending) => {
      if (!pending) return;
      if (pending.bitmap) letGo(pending.bitmap);
      if (pending.tiny) letGo(pending.tiny);
      if (pending.data) {
        keptBytes -= pending.data.byteLength;
        hook.images.keptMB = Math.round(keptBytes / 1e6);
        pending.data = null;
      }
    };

    // Images Figma decoded to bytes in the last few seconds, to tell which
    // each written image is, by its size and a few of its pixels
    const RECENT = 10000;
    let recent = [];
    const sample = (bytes) => {
      const out = [];
      for (let i = 1; i < 8; i++) out.push(bytes[Math.floor((bytes.length * i) / 8 / 4) * 4 + (i % 4)]);
      return out.join();
    };
    const decodedAs = (bytes, width, height) => {
      const now = performance.now();
      recent = recent.filter((entry) => now - entry.at < RECENT);
      const same = recent.filter((entry) => entry.width === width && entry.height === height);
      const pixels = sample(bytes);
      const found = same.find((entry) => entry.sample === pixels) ?? (same.length === 1 ? same[0] : null);
      if (found) recent = recent.filter((entry) => entry !== found);
      return found?.decode ?? null;
    };

    // What the image being asked of the worker is marked with, while Figma
    // asks for it, and whether it was
    let asking = null;
    let marked = false;
    let tokens = 0;
    const hashing = new Map();
    // Those that came back smaller, till Figma has them
    const cameSmaller = new Set();
    // A digest reads its bytes before it returns, all but shared ones, so
    // they needn't be copied for it
    const hashOf = (bytes) => {
      const shared = window.SharedArrayBuffer && (bytes.buffer ?? bytes) instanceof SharedArrayBuffer;
      return crypto.subtle.digest("SHA-1", shared ? bytes.slice() : bytes).then((digest) => [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join(""));
    };
    const posted = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (data) {
      if (asking && data && (data.array ?? data.request?.array) instanceof Uint8Array && data.id !== undefined && (data.operation ?? "decode") === "decode") {
        data.ligma = asking;
        marked = true;
      }
      return posted.apply(this, arguments);
    };
    // What the worker sends back, before Figma has it
    hook.decodedThere = (data) => {
      const result = data?.result ?? data;
      const ligma = result?.ligma;
      if (!ligma) return;
      delete result.ligma;
      if (ligma.hash) {
        hashing.get(ligma.token)?.(ligma.hash);
        hashing.delete(ligma.token);
      }
      const { bitmap } = result;
      if (!ligma.tiny || !(bitmap instanceof ImageBitmap)) return;
      Object.defineProperties(bitmap, { width: { value: ligma.width }, height: { value: ligma.height } });
      smalls.set(bitmap, ligma.tiny);
      if (ligma.packed) packs.set(ligma.tiny, ligma.packed);
      if (wide.call(bitmap) !== ligma.width) {
        lesser.add(bitmap);
        cameSmaller.add(ligma.token);
      }
      hook.images.there++;
    };
    let astray = 0;
    // Whether Figma draws its canvas in the page, as with its threaded
    // renderer gone, or failed to start: it's then for that canvas that it
    // decodes images and makes their textures, so they're left as they are.
    // A canvas its worker draws can't have a context in the page
    const contexts = new Set();
    const canvases = window.HTMLCanvasElement?.prototype;
    const getContext = canvases?.getContext;
    if (getContext)
      canvases.getContext = function (kind) {
        const context = getContext.apply(this, arguments);
        if (context && !hook.frames && /^webg/.test(kind)) contexts.add(new WeakRef(this));
        return context;
      };
    const drawsItself = () => {
      if (hook.frames) return false;
      for (const ref of contexts) {
        const canvas = ref.deref();
        if (!canvas?.isConnected || !canvas.closest(".gpu-view-content")) continue;
        worker(true);
        return true;
      }
      return false;
    };
    // Whether a bitmap's smaller than its image, which Figma's worker, drawing
    // the canvas, can't be given
    hook.isSmall = (bitmap) => lesser.has(bitmap);
    // Figma's copy of an image for its worker: while Ligma draws it's only
    // ever closed (see `_attemptPublish`)
    hook.copyOf = (bitmap) => {
      if (!(bitmap instanceof ImageBitmap)) return structuredClone(bitmap);
      const copy = hook.toWorker ? structuredClone(bitmap) : { close() {} };
      if (!hook.toWorker || lesser.has(bitmap)) lesser.add(copy);
      return copy;
    };
    // One Figma has no more use for itself, which it hands its worker as it
    // is: a copy of it where it's kept here, to be closed once it's drawn or
    // made smaller. Figma restarts its worker for each frame it can't send as
    // an image in it is closed, and gives up on its canvas after a few
    hook.lastOf = (bitmap) => (hook.toWorker && kept.has(bitmap) ? hook.copyOf(bitmap) : bitmap);

    // Figma's told of an image once the view's still. Made out here, as from
    // where it's decoded this would hold its file till then, 100 MB of them
    // in a pan as a file opens
    // The pixels of those it's yet to be told of are held to `PREVIEWS_MOST`
    const untold = new Map();
    let untoldBytes = 0;
    const toldOf = (result) => {
      untoldBytes -= untold.get(result) ?? 0;
      untold.delete(result);
    };
    const onceStill = (result) => {
      const { bitmap } = result ?? {};
      if (smalls.has(bitmap)) {
        untold.set(result, bytesOf(bitmap));
        untoldBytes += bytesOf(bitmap);
        for (const [oldest] of untold) {
          if (untoldBytes <= PREVIEWS_MOST) break;
          toldOf(oldest);
          justTiny(oldest);
        }
        hook.images.untoldMostMB = Math.max(hook.images.untoldMostMB, Math.round(untoldBytes / 1e6));
      }
      return hook.still().then(() => (toldOf(result), result));
    };
    // The smallest copy in place of the larger, saying it's as big as it does
    const justTiny = (result) => {
      const { bitmap } = result;
      const tiny = smalls.get(bitmap);
      if (Math.max(wide.call(bitmap), high.call(bitmap)) <= THUMBNAIL) return;
      try {
        result.bitmap = tiny;
      } catch {}
      if (result.bitmap !== tiny) return;
      Object.defineProperties(tiny, { width: { value: bitmap.width }, height: { value: bitmap.height } });
      lesser.add(tiny);
      if (decodes.has(bitmap)) decodes.set(tiny, decodes.get(bitmap));
      smalls.delete(bitmap);
      close.call(bitmap);
      hook.images.shrunk++;
    };
    // How Figma decodes images on the main thread, as its wasm gets it
    hook.imageIo = (value) => {
      if (!value || typeof value.decodeImage !== "function" || value.__ligmaDecode) return value;
      const decode = value.decodeImage;
      value.__ligmaDecode = decode;
      value.decodeImage = function (bytes, ...rest) {
        // As Figma has it: its type, the most it's to be across (0 for as it
        // is), whether a bitmap will do, and whether it's to be no more than
        // Figma's viewer takes either
        const [, mostWide, mostHigh, bitmaps, capped] = rest;
        const cap = capped ? hook.mostAcross?.() : 0;
        const within = (most) => (cap > 0 ? (most > 0 ? Math.min(most, cap) : cap) : most);
        const mark = !drawsItself() && !hook.toWorker && bitmaps && cap !== undefined ? { token: ++tokens, most: [within(mostWide), within(mostHigh)], long: !!capped } : null;
        asking = mark;
        marked = false;
        let decoded;
        try {
          decoded = decode.apply(this, arguments);
        } finally {
          asking = null;
        }
        // Should Figma change so that none is asked of its worker anymore,
        // it's all as it was before, but slower
        if (!marked && !hook.toWorker && !hook.images.there && ++astray === 50) console.warn("Ligma: Figma's images aren't made smaller in its worker, so opening large files holds the page up");
        // Where Figma then wanted the whole to make its own smaller one from,
        // it's decoded again
        if (marked)
          decoded = Promise.resolve(decoded).then((result) => {
            if (!cameSmaller.delete(mark.token) || result?.bitmap) return result;
            hook.images.twice++;
            return decode.apply(this, arguments);
          });
        try {
          if (!(bytes instanceof Uint8Array || bytes instanceof ArrayBuffer)) return decoded;
          let hash;
          if (marked) {
            // Hashed there. The bytes stay as they are, for where the worker
            // gave up on them
            hash = new Promise((resolve) => hashing.set(mark.token, resolve));
            const settle = () => {
              const resolve = hashing.get(mark.token);
              if (!resolve) return;
              hashing.delete(mark.token);
              resolve(hashOf(bytes));
            };
            Promise.resolve(decoded).then(settle, settle);
          } else hash = hashOf(bytes);
          hash.catch(() => {});
          Promise.resolve(decoded).then(
            (result) => {
              if (result?.bitmap instanceof ImageBitmap) decodes.set(result.bitmap, { hash, rest });
              else if (result?.rgba instanceof Uint8Array && result.width > 1 && result.height > 1) {
                recent.push({ width: result.width, height: result.height, sample: sample(result.rgba), decode: { hash, rest }, at: performance.now() });
                if (recent.length > 64) recent.shift();
              }
            },
            () => {},
          );
        } catch {}
        return hook.toWorker ? decoded : Promise.resolve(decoded).then(onceStill);
      };
      const scale = value.scaleImage;
      if (typeof scale === "function")
        value.scaleImage = function (bitmap, width, height) {
          if (lesser.has(bitmap) && (width > wide.call(bitmap) || height > high.call(bitmap))) hook.images.scaled++;
          return scale.apply(this, arguments);
        };
      io = value;
      return value;
    };
    window.__ligmaModules?.patch([
      {
        // The worker Figma decodes images in, of which it has two kinds
        many: true,
        match: ["importScripts(", "workerUnavailable", "this.worker.onmessage="],
        source: (source) => {
          const starts = source.match(/new Blob\(\[`(?=[^`]*?try \{\s*importScripts\()/);
          const answers = source.match(/this\.worker\.onmessage=([\w$]+)=>\{/);
          if (!starts || !answers) return source;
          return source
            .replace(starts[0], () => `${starts[0]}\${window.__ligmaHook?.imageWorker?.()??""}`)
            .replace(answers[0], () => `${answers[0]}window.__ligmaHook?.decodedThere?.(${answers[1]}.data);`);
        },
      },
      {
        // Figma copies each image it decodes for its worker, all of its
        // pixels, on the main thread, which is let go of while Ligma draws
        match: ["publishDecodedImage(", /publishDecodedImage\([^)]*\)\{[^}]*\?structuredClone\(/],
        source: (source) =>
          source.replace(
            /(publishDecodedImage\([^)]*\)\{[^}]*\?)structuredClone\(([\w$]+)\)(:\2(?![\w$.(]))?/,
            (all, before, image, last) => `${before}(window.__ligmaHook?.copyOf?.(${image})??structuredClone(${image}))${last ? `:(window.__ligmaHook?.lastOf?.(${image})??${image})` : ""}`,
          ),
      },
      {
        // The most pixels across Figma's viewer takes, as its decoder's told
        match: ["?.maxImageDecodeSizeForViewer())", /\(\(\)=>[\w$]+\.[\w$]+\?\.maxImageDecodeSizeForViewer\(\)\)/],
        source: (source) =>
          source.replace(
            /\((\(\)=>[\w$]+\.[\w$]+\?\.maxImageDecodeSizeForViewer\(\))\)/,
            "((most=>(window.__ligmaHook&&(window.__ligmaHook.mostAcross=()=>most()??0),most))($1))",
          ),
      },
      {
        match: ["decodeImage(", "decodeAsync(", "cancelCurrentImageWorkers("],
        getter: (value) => hook.imageIo(value),
      },
      {
        // Where Figma's bindings hand it to its wasm, as its own module may
        // come with the page, before any patch can take it
        many: true,
        match: ["ImageIo:()=>", /ImageIo:\(\)=>[\w$]+\.[\w$]+,/],
        source: (source) => source.replace(/ImageIo:\(\)=>([\w$]+\.[\w$]+),/, "ImageIo:()=>window.__ligmaHook?.imageIo?.($1)??$1,"),
      },
      {
        // Figma's exports of a layer, for plugins and its own tools, from
        // before its images are loaded till it's done or has failed
        many: true,
        match: ["async loadImagesAndExport(", /\basync loadImagesAndExport\([\w$]+\)\{/],
        source: (source) =>
          source.replace(
            /\basync (loadImagesAndExport(?:WithMetadata)?)\(([\w$]+)\)\{/g,
            "$1(...a){const run=()=>this.__ligma_$1(...a),h=window.__ligmaHook;return h?.exporting?h.exporting(run,[this.guid],a[0]?.exportSettings):run()}async __ligma_$1($2){",
          ),
      },
      {
        // The same for layers exported by what Figma's image tools call
        match: ['Error("exportNodesWithBrowserCompression: no export settings provided")'],
        source: (source) =>
          source.replace(
            /\basync function ([\w$]+)\(([\w$]+),([\w$]+)\)\{(?=let [\w$]+=\3\.exportSettings\[0\];if\(![\w$]+\)throw Error\("exportNodesWithBrowserCompression:)/,
            "function $1(...a){const run=()=>__ligma_$1(...a),h=window.__ligmaHook;return h?.exporting?h.exporting(run,a[0].map(l=>l.guid),a[1]?.exportSettings):run()}async function __ligma_$1($2,$3){",
          ),
      },
      {
        // What Figma calls once its Export button's files are handed over,
        // and once a copy as PNG is made
        match: ["onDirectExportCompleted(){"],
        source: (source) =>
          source
            .replace("onDirectExportCompleted(){", '$&window.__ligmaHook?.exported?.("export-selected-exportables-direct");')
            .replace(/\basync writeDataToClipboard\([^)]*\)\{/, '$&window.__ligmaHook?.exported?.("copy for export");'),
      },
      {
        // One its export window runs, till it's done or has failed
        match: ["this.exportItemsWithFullscreen=async(", /\bthis\.exportItemsWithFullscreen=async\(/],
        source: (source) =>
          source.replace(
            /\bthis\.exportItemsWithFullscreen=async\(/,
            'this.exportItemsWithFullscreen=(...a)=>this.__ligmaExportItems(...a).finally(()=>window.__ligmaHook?.exported?.("export-picker")),this.__ligmaExportItems=async(',
          ),
      },
      {
        // One cancelled as its images came
        match: ['"File Export V1 Canceled",{attemptId:'],
        source: (source) => {
          const reason = source.match(/\bnodesToLoad:[\w$]+,reason:([\w$]+),savePartialCopy:/)?.[1];
          return reason ? source.replace(/\(0,[\w$]+\.[\w$]+\)\("File Export V1 Canceled",/, `window.__ligmaHook?.exported?.(${reason},true),$&`) : source;
        },
      },
      {
        // Before Figma draws layers for an export or a thumbnail
        match: ["loadAllImagesUnder(", "unresolvedImagesUnder(", "findImagesUnder("],
        source: (source) => {
          const bindings = source.match(/([\w$]+\.[\w$]+)\?\.findImagesUnder\(/)?.[1];
          const documents = source.match(/([\w$]+\.[\w$]+)\?\.getMutableActiveDocument\(\)/)?.[1];
          if (!bindings || !documents) return source;
          return source.replace(
            /\bloadAllImagesUnder\(([^)]*)\)\{/,
            (all, params) =>
              // Named so as not to hide the module's own names, which the
              // two found above are
              `__ligmaImagesUnder(__ligmaRoot,__ligmaKinds,__ligmaDoc){const __ligmaAt=__ligmaDoc??${documents}?.getMutableActiveDocument();return __ligmaAt&&${bindings}?.findImagesUnder(__ligmaAt,__ligmaRoot,__ligmaKinds)||[]}` +
              `loadAllImagesUnder(...a){const h=window.__ligmaHook,u=(roots=a[0])=>this.__ligmaImagesUnder(roots,a[1],a[4]),l=o=>this.__ligmaLoadAllImagesUnder(o,a[1],a[2],null,a[4]),e=h?.imagesComing?.(u,a[2],a[0],l),p=this.__ligmaLoadAllImagesUnder(...a);e&&p.then(e,e);return h?.imagesNeeded?p.then(r=>h.imagesNeeded(u,a[2],a[0],l).then(()=>r)):p}` +
              `__ligmaLoadAllImagesUnder(${params}){`,
          );
        },
      },
      {
        // Figma downloads image fills 3 at a time, so a file opened with a
        // thousand in view keeps its loading screen up for minutes, waiting
        // on a round trip each. Its image host takes many more at once
        match: ["this.MAX_REQUESTS=3,this.SINATRA_BATCH_SIZE="],
        // What asks for their addresses is kept for page.js to
        source: (source) => source.replace("this.MAX_REQUESTS=3,this.SINATRA_BATCH_SIZE=", "(window.__ligmaHook&&(window.__ligmaHook.imageManager=this)),this.MAX_REQUESTS=12,this.SINATRA_BATCH_SIZE="),
      },
      {
        // Figma's decoder draws an image it decodes larger than it'll draw
        // smaller on a canvas and reads it back. Drawn on the GPU, each
        // whole image goes to video memory first, 300 MB more for a few
        // large images, so it's drawn on the CPU
        match: ["decodeAsync(", "scaleImageBitmap("],
        source: (source) =>
          source.replace(
            /(let ([\w$]+)=document\.createElement\("canvas"\);function [\w$]+\([\w$]+\)\{[\w$]+=[\w$]+\}let [\w$]+=)\2\.getContext\("2d"\)/,
            '$1$2.getContext("2d",{willReadFrequently:!0})',
          ),
      },
    ]);

    const plain = (descriptor) => {
      const size = descriptor?.size;
      const [width, height, layers] = Array.isArray(size) ? size : [size?.width, size?.height, size?.depthOrArrayLayers];
      return (
        descriptor?.label === "Image" &&
        width > 1 &&
        height > 1 &&
        (layers ?? 1) === 1 &&
        (descriptor.mipLevelCount ?? 1) === 1 &&
        (descriptor.sampleCount ?? 1) === 1 &&
        (descriptor.dimension ?? "2d") === "2d" &&
        /^(rgba8unorm|bgra8unorm)(-srgb)?$/.test(descriptor.format) &&
        !descriptor.viewFormats?.length &&
        !drawsItself() && { width, height }
      );
    };
    GPUDevice.prototype.createTexture = function (descriptor) {
      const size = plain(descriptor);
      if (!size) {
        const texture = createTexture.apply(this, arguments);
        madeBy.set(texture, this);
        return texture;
      }
      const standIn = createTexture.call(this, { label: "Image", size: [1, 1], format: descriptor.format, usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST });
      Object.defineProperties(standIn, {
        width: { value: size.width },
        height: { value: size.height },
        usage: { value: descriptor.usage },
      });
      const image = { device: this, descriptor, size, texture: null, version: 0, pending: null, copied: null, decode: null, timer: 0, wantedBy: new Set() };
      images.set(standIn, image);
      collected.register(standIn, image);
      return standIn;
    };
    // Stand-ins Figma lets go of without destroying them
    const collected = new FinalizationRegistry((image) => {
      clearTimeout(image.timer);
      release(image.pending);
      image.pending = null;
      unwanted(image);
      recentGone(image);
    });
    const full = (image, bitmap) => bitmap.width === image.size.width && bitmap.height === image.size.height;
    // Whether what's kept of an image is smaller than it
    const smallerKept = (image, pending) => !!pending?.bitmap && !full(image, pixels(pending.bitmap));
    // A texture for the image with `pending`'s pixels
    const upload = (image, pending) => {
      if (pending.data) {
        const texture = createTexture.call(image.device, image.descriptor);
        const { width, height } = image.size;
        try {
          write.call(image.device.queue, { ...pending.destination, texture }, pending.data, { offset: 0, bytesPerRow: width * 4, rowsPerImage: height }, [width, height]);
        } catch {
          hook.images.failed++;
        }
        release(pending);
        return texture;
      }
      const bitmap = pending.bitmap;
      const { width, height } = pixels(bitmap);
      const small = !full(image, { width, height });
      following = small;
      let texture;
      try {
        texture = createTexture.call(image.device, small ? { ...image.descriptor, size: [width, height] } : image.descriptor);
      } finally {
        following = false;
      }
      try {
        copyExternal.call(image.device.queue, { ...pending.source, source: bitmap.packed ? unpack(bitmap) : bitmap }, { ...pending.destination, texture }, small ? [width, height] : pending.copySize);
      } catch {
        hook.images.failed++;
      }
      release(pending);
      return texture;
    };
    // The image's texture, made and given its pixels if not yet
    const made = (image) => {
      if (image.texture) return image.texture;
      const pending = image.pending;
      image.pending = null;
      unwanted(image);
      if (recentImages.has(image)) hook.images.undrawnNeededMB = Math.max(hook.images.undrawnNeededMB, Math.round(bytesSince(image) / 1e6));
      recentGone(image);
      clearTimeout(image.timer);
      if (pending) hook.images.drawn++;
      if (smallerKept(image, pending)) hook.images.fromSafety++;
      image.texture = pending ? upload(image, pending) : createTexture.call(image.device, image.descriptor);
      image.version++;
      return image.texture;
    };
    const texture = (t) => {
      const image = t && images.get(t);
      return image ? made(image) : t;
    };
    const view = (v) => {
      const of = v && views.get(v);
      if (!of) return v;
      const texture = made(of.image);
      if (!of.view || of.version !== of.image.version) {
        of.view = createView.call(texture, of.descriptor);
        of.version = of.image.version;
      }
      return of.view;
    };
    const madeBy = new WeakMap();
    const withTexture = (where) => (where && images.has(where.texture) ? { ...where, texture: texture(where.texture) } : where);

    GPUTexture.prototype.createView = function (descriptor) {
      const image = images.get(this);
      if (!image) return createView.apply(this, arguments);
      const standIn = createView.call(this);
      views.set(standIn, { image, descriptor, view: null, version: -1 });
      return standIn;
    };
    GPUTexture.prototype.destroy = function () {
      const image = images.get(this);
      if (image) {
        clearTimeout(image.timer);
        release(image.pending);
        image.pending = null;
        unwanted(image);
        recentGone(image);
        image.texture?.destroy();
      }
      freeSoon(image?.device ?? madeBy.get(this));
      return destroy.call(this);
    };

    // Figma's pixels for a stand-in, kept, as long as they're the whole of
    // an image Figma decoded; anything else makes its texture at once
    const whole = (source, destination, copySize, image) => {
      const size = Array.isArray(copySize) ? copySize : [copySize?.width, copySize?.height];
      const origin = (o) => !o || ((o.x ?? o[0] ?? 0) === 0 && (o.y ?? o[1] ?? 0) === 0);
      return (
        source?.source instanceof ImageBitmap &&
        full(image, source.source) &&
        size[0] === image.size.width &&
        (size[1] ?? 1) === image.size.height &&
        origin(source.origin) &&
        origin(destination.origin) &&
        (destination.mipLevel ?? 0) === 0
      );
    };
    // What's kept of the image made no more than `most` pixels across, unless
    // an export is yet to draw it
    const keepSmaller = (image, most) => {
      if (image.wantedBy.size) return;
      const pending = image.pending;
      const { width, height } = pending?.bitmap ? pixels(pending.bitmap) : image.size;
      if (most === SAFETY) recentGone(image);
      const scale = pending && most / Math.max(width, height);
      if (!(scale < 1)) return;
      if (most === SAFETY && pending.tiny) {
        const { tiny, bitmap, ...rest } = pending;
        image.pending = { ...rest, bitmap: tiny };
        letGo(bitmap);
        hook.images.shrunk++;
        return;
      }
      let source = pending.bitmap;
      if (!source) {
        try {
          source = new ImageData(new Uint8ClampedArray(pending.data.buffer, pending.data.byteOffset, width * height * 4), width, height);
        } catch {
          return;
        }
      }
      createImageBitmap(source, {
        resizeWidth: Math.max(1, Math.round(width * scale)),
        resizeHeight: Math.max(1, Math.round(height * scale)),
        resizeQuality: "high",
        premultiplyAlpha: "none",
        colorSpaceConversion: "none",
      }).then(
        (small) => {
          if (image.pending !== pending || image.wantedBy.size) return close.call(small);
          keep(small);
          // Bytes become a bitmap, copied in as Figma's bitmaps are
          image.pending = { source: pending.source ?? {}, destination: pending.destination, copySize: pending.copySize, bitmap: small };
          release(pending);
          hook.images.shrunk++;
        },
        () => {},
      );
    };
    // Kept as decoded, or, decoded again for an export, whole till it's
    // drawn or let go of
    const pend = (image, decoded, pending, again = false) => {
      // Told of the smallest copy itself, Figma closes that
      const bitmap = packs.get(decoded) ?? decoded;
      keep(bitmap);
      // Made smaller already, it stays that size here
      const smallest = smalls.get(decoded) ?? null;
      const tiny = packs.get(smallest) ?? smallest;
      smalls.delete(decoded);
      if (tiny) keep(tiny);
      if (tiny !== smallest) close.call(smallest);
      if ((tiny ?? bitmap).packed) hook.images.packed++;
      image.pending = { ...pending, bitmap, tiny };
      image.copied = { source: pending.source, destination: pending.destination };
      shrinkLater(image, again);
    };
    const shrinkLater = (image, again = false) => {
      if (!again) keepSmaller(image, PREVIEW);
      clearTimeout(image.timer);
      image.timer = setTimeout(() => keepSmaller(image, SAFETY), KEEP_FULL);
      recentGone(image);
      const bitmap = image.pending?.bitmap;
      if (again || !image.pending?.tiny || Math.max(wide.call(bitmap), high.call(bitmap)) <= THUMBNAIL) return;
      recentImages.set(image, bytesOf(bitmap));
      recentBytes += bytesOf(bitmap);
      for (const [oldest] of recentImages) {
        if (recentBytes <= PREVIEWS_MOST) break;
        recentGone(oldest);
        clearTimeout(oldest.timer);
        keepSmaller(oldest, SAFETY);
      }
      hook.images.undrawnMostMB = Math.max(hook.images.undrawnMostMB, Math.round(recentBytes / 1e6));
    };
    // Those with a `PREVIEW` copy yet to be drawn with, the oldest first
    const recentImages = new Map();
    let recentBytes = 0;
    // Of the image and all since
    const bytesSince = (image) => {
      let bytes = 0;
      let since = false;
      for (const [one, size] of recentImages) if ((since ||= one === image)) bytes += size;
      return bytes;
    };
    const recentGone = (image) => {
      recentBytes -= recentImages.get(image) ?? 0;
      recentImages.delete(image);
    };
    const pendBytes = (image, data, destination) => {
      keptBytes += data.byteLength;
      hook.images.keptMB = Math.round(keptBytes / 1e6);
      const size = [image.size.width, image.size.height];
      image.pending = { source: {}, destination, copySize: size, data };
      image.copied = { source: {}, destination };
      shrinkLater(image);
    };
    // Exports under way, each with the images it's yet to draw, which stay
    // whole till it has or it's over, however long that takes
    const exporting = new Set();
    // Those Figma's menus and panels run, by what for, the latest last
    const asked = [];
    const over = (one) => {
      one.over = true;
      for (const image of one.images) {
        image.wantedBy.delete(one);
        if (image.pending && !image.wantedBy.size) shrinkLater(image);
      }
      one.images.clear();
    };
    // One for `reason` is over, or the latest was cancelled before it began.
    // Figma runs them in turn, so where a later one waits it's one before
    // that, and any that never said it ended goes with it
    hook.exported = (reason, cancelled = false) => {
      const same = asked.filter((one) => one.reason === reason);
      const ended = cancelled ? same.slice(-1) : same.length > 1 ? same.slice(0, -1) : same;
      for (const one of ended) {
        asked.splice(asked.indexOf(one), 1);
        over(one);
      }
    };
    const unwanted = (image) => {
      for (const one of image.wantedBy) one.images.delete(image);
      image.wantedBy.clear();
    };
    // `layers` are the ids of those exported, and `settings` Figma's for it
    hook.exporting = async (run, layers = [], settings = []) => {
      const outside = !!settings?.some?.((one) => one?.contentsOnly === false);
      const one = { images: new Set(), over: false, layers, outside };
      exporting.add(one);
      try {
        return await run();
      } finally {
        exporting.delete(one);
        over(one);
      }
    };
    // Those whose hash isn't known yet
    const naming = new Set();
    // Whole pages Figma's loading the images of (`imagesComing`)
    const coming = new Set();
    const smallUnless = (needed, hash, refs) => {
      if (needed.has(hash)) return;
      for (const ref of refs) {
        const image = ref.deref();
        if (image?.pending) keepSmaller(image, SAFETY);
      }
    };
    // An image Figma decoded, found by its hash before an export
    const remember = (image, decode) => {
      if (!decode || image.decode) return;
      image.decode = decode;
      const ref = new WeakRef(image);
      const named = decode.hash.then(
        (hash) => {
          const list = (byHash.get(hash) ?? []).filter((r) => r.deref());
          list.push(ref);
          byHash.set(hash, list);
          for (const needed of coming) smallUnless(needed, hash, [ref]);
        },
        () => {},
      );
      naming.add(named);
      named.then(() => naming.delete(named));
    };
    // One made smaller, copied to a texture that isn't kept as a stand-in,
    // as big as it says it is, and again once it's been decoded whole
    const stretched = (queue, source, destination, copySize) => {
      hook.images.stretched++;
      const bitmap = source.source;
      const { width, height } = bitmap;
      const decode = decodes.get(bitmap);
      const canvas = new OffscreenCanvas(width, height);
      canvas.getContext("2d").drawImage(bitmap, 0, 0, wide.call(bitmap), high.call(bitmap), 0, 0, width, height);
      copyExternal.call(queue, { ...source, source: canvas }, withTexture(destination), copySize);
      if (!decode) return;
      const to = new WeakRef(destination.texture);
      const { texture: _, ...rest } = destination;
      again(decode, { width, height }).then(
        (sharp) => {
          const texture = to.deref();
          if (!sharp) return;
          if (texture) copyExternal.call(queue, { ...source, source: sharp }, withTexture({ ...rest, texture }), copySize);
          close.call(sharp);
        },
        () => {},
      );
    };
    GPUQueue.prototype.copyExternalImageToTexture = function (source, destination, copySize) {
      const image = images.get(destination?.texture);
      if (lesser.has(source?.source) && !(image && !image.texture && whole(source, destination, copySize, image))) return stretched(this, source, destination, copySize);
      if (!image) return copyExternal.apply(this, arguments);
      if (!image.texture && whole(source, destination, copySize, image)) {
        release(image.pending);
        const { source: bitmap, ...rest } = source;
        const { texture: _, ...to } = destination;
        pend(image, bitmap, { source: rest, destination: to, copySize });
        hook.images.deferred++;
        remember(image, decodes.get(bitmap));
        return;
      }
      const target = made(image);
      // A texture made smaller takes no other size
      if (target.width !== image.size.width || target.height !== image.size.height) return;
      return copyExternal.call(this, source, { ...destination, texture: target }, copySize);
    };

    // Images under the layers Figma is about to draw, at full size again
    // where kept or made smaller. Figma's own decoder decodes them, as it
    // did at first, from the file's bytes. An export waits for them as it
    // does for Figma's downloads, and fails if one can't be had, rather than
    // draw it smaller. Previews don't wait for more than `RESTORE_WAIT` ms
    const RESTORE_WAIT = 15000;
    // Figma's plugin API, as Ligma's own scripts have it (see plugin_api.rs)
    const figmaNow = () => window.__ligmaFigma?.() ?? window.figma;
    // An image decoded again, whole, as a bitmap of `size`
    const again = async (decode, size) => {
      if (!io?.__ligmaDecode) return null;
      const hash = await decode.hash;
      const bytes = await figmaNow()?.getImageByHash?.(hash)?.getBytesAsync?.();
      if (!bytes) return null;
      const result = await io.__ligmaDecode.call(io, bytes, ...decode.rest);
      let bitmap = result?.bitmap;
      const { width, height } = size;
      // Decoded to bytes, as Figma writes those
      if (!bitmap && result?.rgba instanceof Uint8Array && result.width === width && result.height === height) {
        bitmap = await createImageBitmap(new ImageData(new Uint8ClampedArray(result.rgba.buffer, result.rgba.byteOffset, width * height * 4), width, height), {
          premultiplyAlpha: "none",
          colorSpaceConversion: "none",
        }).catch(() => null);
      }
      if (bitmap instanceof ImageBitmap && wide.call(bitmap) === width && high.call(bitmap) === height) return bitmap;
      try {
        bitmap?.close?.();
      } catch {}
      return null;
    };
    const restore = async (image) => {
      const smaller = image.texture ? !full(image, image.texture) : smallerKept(image, image.pending);
      if (!smaller || !image.decode || !io?.__ligmaDecode) return;
      const bitmap = await again(image.decode, image.size);
      if (!bitmap) throw new Error("Ligma: an image couldn't be brought back whole");
      if (image.texture && image.copied) {
        const { source, destination } = image.copied;
        const size = [bitmap.width, bitmap.height];
        keep(bitmap);
        if (enlarge?.(image.texture, ...size)) {
          copyExternal.call(image.device.queue, { ...source, source: bitmap }, { ...destination, texture: image.texture }, size);
          letGo(bitmap);
        } else {
          // Bind groups made with the smaller one keep it till they're gone
          image.texture = upload(image, { ...image.copied, copySize: size, bitmap });
          image.version++;
        }
      } else if (image.pending) {
        const { source, destination, copySize } = image.pending;
        release(image.pending);
        pend(image, bitmap, { source, destination, copySize }, true);
      } else return close.call(bitmap);
      hook.images.restored++;
    };
    // A section or a slice is drawn with the layers over and under it, and
    // what's just around it, whose images Figma doesn't look for, as it has
    // them from drawing the canvas itself. As Ligma draws it, they may not be
    // loaded. A layer exported with what's around it is drawn the same way,
    // and for that one Figma loads all of its page's images
    const AROUND = 128;
    // How far a layer's shadows and blurs are taken to reach at most, as
    // Figma's slower to say how far they do
    const REACH = 1024;
    // How long it goes over a page's layers at a time. It doesn't wait for
    // the page to be idle, as whoever exports is waiting for it
    const BESIDES_FOR = 4;
    // The images a layer's painted with itself, or null if it's painted with
    // anything they can't be told from
    const painted = (layer) => {
      const found = [];
      for (const paints of [layer.fills ?? [], layer.strokes ?? []]) {
        if (!Array.isArray(paints)) return null;
        for (const paint of paints) {
          if (paint.visible === false) continue;
          if (paint.type === "IMAGE") found.push(paint.imageHash);
          else if (!/^(SOLID|GRADIENT_\w+)$/.test(paint.type)) return null;
        }
      }
      if (layer.effects?.some((effect) => !/_(SHADOW|BLUR)$/.test(effect.type))) return null;
      return found.filter(Boolean);
    };
    const HOLDERS = new Set(["FRAME", "GROUP", "SECTION", "COMPONENT", "COMPONENT_SET", "INSTANCE"]);
    // The ids of the layers drawn with those of `ids`, and the images of what
    // holds them, which has others that aren't. `loaded` says their images
    // are, and that each of `ids` is drawn with what's around it
    const besides = async (...args) => {
      const { figma } = window;
      try {
        return await lookBesides(...args);
      } catch (error) {
        // A plugin's run has put another API in place of the one read
        if (window.figma === figma) throw error;
        return besides(...args);
      }
    };
    const lookBesides = async (ids, loaded = false) => {
      const found = { layers: [], images: [] };
      let began = performance.now();
      const near = (box, area, by) => box && box.x < area.x + area.width + by && box.x + box.width > area.x - by && box.y < area.y + area.height + by && box.y + box.height > area.y - by;
      const within = (box, area) => box.x >= area.x && box.y >= area.y && box.x + box.width <= area.x + area.width && box.y + box.height <= area.y + area.height;
      const look = async (layers, area, but) => {
        for (const layer of layers) {
          if (performance.now() - began > BESIDES_FOR) {
            await new Promise((resolve) => setTimeout(resolve));
            began = performance.now();
          }
          if (layer.id === but || layer.removed || !layer.visible) continue;
          const box = layer.absoluteBoundingBox;
          if (!box || !(near(box, area, REACH) || layer.clipsContent === false) || !near(layer.absoluteRenderBounds ?? box, area, AROUND)) continue;
          const own = HOLDERS.has(layer.type) && layer.children?.length && !within(box, area) ? painted(layer) : null;
          if (!own || (own.length && !loaded)) {
            found.layers.push(layer.id);
            continue;
          }
          found.images.push(...own);
          await look(layer.children, area);
        }
      };
      for (const id of ids ?? []) {
        const given = await figmaNow()?.getNodeByIdAsync?.(id);
        const layer = window.__ligmaFigma?.of(given) ?? given;
        if (!layer || !(loaded || layer.type === "SECTION" || layer.type === "SLICE")) continue;
        for (const area of new Set([layer.absoluteBoundingBox, loaded && layer.absoluteRenderBounds])) {
          if (!area) continue;
          for (let inside = layer; inside.parent && inside.type !== "PAGE"; inside = inside.parent) {
            await look(inside.parent.children, area, inside.id);
            if (inside.parent.type === "PAGE") continue;
            const own = painted(inside.parent);
            if (own) found.images.push(...own);
            else found.layers.push(inside.parent.id);
          }
        }
      }
      return found;
    };
    // Figma loads the whole page for layers drawn with what's around them
    const isPage = async (roots) => (await figmaNow()?.getNodeByIdAsync?.(roots?.[0]))?.type === "PAGE";
    // The layers it's then for, or null if that can't be told
    const exportedOf = (reason, under) => (under.length ? under.flatMap((one) => (one.outside ? one.layers : [])) : reason === "export-selected-exportables-direct" ? window.figma.currentPage.selection.map((layer) => layer.id) : null);
    const imagesOf = (hashesUnder, layers, others) => new Set([...(hashesUnder([...layers, ...others.layers]) ?? []), ...others.images]);
    const exportsOf = (reason) => (/loadImagesAndExport/.test(reason) ? [...exporting] : []);
    const SMALL = /thumb|preview/i;
    // As Figma starts loading images. Of a whole page's, those the export
    // won't draw are kept smallest as they come, not `KEEP_FULL` ms later:
    // they may be hundreds, and Figma then draws for up to a minute with no
    // timer run meanwhile. Those of layers over a section are loaded along
    // with its own, rather than after. Returns what to call once Figma's are
    hook.imagesComing = (hashesUnder, reason, roots, load) => {
      reason = String(reason);
      if (UNDRAWN.test(reason) || SMALL.test(reason)) return;
      let needed = null;
      let over = false;
      (async () => {
        if (!(await isPage(roots))) {
          const others = await besides(roots);
          if (others.layers.length) await load?.(others.layers);
          return;
        }
        const layers = exportedOf(reason, exportsOf(reason));
        if (!layers?.length) return;
        needed = imagesOf(hashesUnder, layers, await besides(layers, true));
        if (over) return;
        coming.add(needed);
        for (const [hash, refs] of byHash) smallUnless(needed, hash, refs);
      })().catch(() => {});
      return () => {
        over = true;
        coming.delete(needed);
      };
    };
    // What Figma asks for images for without drawing any: a copy of the file,
    // saved with every image in it as it came, and a branch being merged
    const UNDRAWN = /^save-|^merge\./;
    hook.imagesNeeded = async (hashesUnder, reason, roots, load) => {
      reason = String(reason);
      if (UNDRAWN.test(reason)) return;
      // Thumbnails and previews are drawn with Figma's smaller decodes
      const small = SMALL.test(reason);
      const under = exportsOf(reason);
      const by = under.length ? under : [{ images: new Set(), over: false, reason }];
      if (!small && !under.length) asked.push(...by);
      let hashes = null;
      if (!small) {
        try {
          const page = await isPage(roots);
          const layers = page ? exportedOf(reason, under) : roots;
          if (layers?.length) {
            const others = await besides(layers, page);
            if (!page && others.layers.length) await Promise.resolve(load?.(others.layers)).catch(() => {});
            await Promise.all(naming);
            hashes = imagesOf(hashesUnder, layers, others);
            if (page) for (const [hash, refs] of byHash) smallUnless(hashes, hash, refs);
          }
        } catch {}
        await Promise.all(naming);
      }
      try {
        hashes ??= new Set(hashesUnder() ?? []);
      } catch {}
      const work = [];
      for (const hash of hashes ?? []) for (const ref of byHash.get(hash) ?? []) {
        const image = ref.deref();
        if (!image || (small && Math.max(image.size.width, image.size.height) > THUMBNAIL)) continue;
        if (!small && !image.texture)
          for (const one of by) {
            if (one.over) continue;
            one.images.add(image);
            image.wantedBy.add(one);
          }
        work.push(restore(image));
      }
      if (!small) return void (await Promise.all(work));
      if (work.length) await Promise.race([Promise.allSettled(work), new Promise((resolve) => setTimeout(resolve, RESTORE_WAIT))]);
    };

    // The whole of an image written as bytes, rows packed, kept like a
    // bitmap Figma copies in
    const wholeBytes = (destination, data, layout, size, image) => {
      const [width, height] = Array.isArray(size) ? size : [size?.width, size?.height];
      const origin = destination.origin;
      const bytes = image.size.width * image.size.height * 4;
      return (
        width === image.size.width &&
        (height ?? 1) === image.size.height &&
        (!origin || ((origin.x ?? origin[0] ?? 0) === 0 && (origin.y ?? origin[1] ?? 0) === 0)) &&
        (destination.mipLevel ?? 0) === 0 &&
        (layout?.offset ?? 0) === 0 &&
        layout?.bytesPerRow === image.size.width * 4 &&
        (layout.rowsPerImage ?? image.size.height) === image.size.height &&
        (ArrayBuffer.isView(data) || data instanceof ArrayBuffer) &&
        data.byteLength >= bytes
      );
    };
    GPUQueue.prototype.writeTexture = function (destination, data, layout, size) {
      const image = images.get(destination?.texture);
      if (image && !image.texture && wholeBytes(destination, data, layout, size, image)) {
        const length = image.size.width * image.size.height * 4;
        // Copied, as it's a view of Figma's memory, which it reuses
        const view = ArrayBuffer.isView(data) ? new Uint8Array(data.buffer, data.byteOffset, length) : new Uint8Array(data, 0, length);
        const bytes = view.slice();
        release(image.pending);
        const { texture: _, ...to } = destination;
        pendBytes(image, bytes, to);
        hook.images.deferred++;
        hook.images.written++;
        remember(image, decodedAs(bytes, image.size.width, image.size.height));
        return;
      }
      return write.call(this, withTexture(destination), data, layout, size);
    };
    const createBindGroup = GPUDevice.prototype.createBindGroup;
    GPUDevice.prototype.createBindGroup = function (descriptor) {
      const entries = descriptor?.entries;
      if (!entries?.some?.((e) => views.has(e?.resource))) return createBindGroup.apply(this, arguments);
      return createBindGroup.call(this, { ...descriptor, entries: entries.map((e) => (views.has(e?.resource) ? { ...e, resource: view(e.resource) } : e)) });
    };
    const beginRenderPass = GPUCommandEncoder.prototype.beginRenderPass;
    GPUCommandEncoder.prototype.beginRenderPass = function (descriptor) {
      const attached = (a) => a && (views.has(a.view) || views.has(a.resolveTarget));
      if (!descriptor?.colorAttachments?.some?.(attached) && !attached(descriptor?.depthStencilAttachment)) return beginRenderPass.apply(this, arguments);
      const swap = (a) => (attached(a) ? { ...a, view: view(a.view), resolveTarget: view(a.resolveTarget) } : a);
      return beginRenderPass.call(this, { ...descriptor, colorAttachments: descriptor.colorAttachments?.map(swap), depthStencilAttachment: swap(descriptor.depthStencilAttachment) });
    };
    for (const [name, at] of [
      ["copyTextureToTexture", [0, 1]],
      ["copyTextureToBuffer", [0]],
      ["copyBufferToTexture", [1]],
    ]) {
      const copy = GPUCommandEncoder.prototype[name];
      GPUCommandEncoder.prototype[name] = function (...args) {
        for (const i of at) args[i] = withTexture(args[i]);
        return copy.apply(this, args);
      };
    }
  } catch {}

  // Figma's worker keeps the scene and images of any frame it's drawn, and
  // the video memory for them, after Ligma takes over: 630 MB in a file
  // drawn once, as it is as Ligma starts. So once Ligma draws, the worker is
  // swapped for a fresh one, as Figma does when its worker crashes. Ligma
  // takes the scene Figma sends the new worker, and the worker gets it when
  // Ligma hands drawing back (`wantFull`)
  // Should Figma change, the worker is just kept, as it was before
  window.__ligmaModules?.patch([
    {
      // Figma's manager of its workers, the canvas's among them, as it
      // starts one
      match: ["restartWorker(", "spawnWorker(", "_role"],
      source: (source) =>
        source.replace(
          /\bspawnWorker\(\)\{/,
          (all) => `${all}"canvas"===this._role&&window.__ligmaHook&&(window.__ligmaHook.canvasWorker=this);`,
        ),
    },
  ]);
  let freshening = 0;
  let tries = 0;
  let warned = false;
  function freshWorker() {
    clearTimeout(freshening);
    if (!(hook.replacing || hook.resting) || hook.toWorker || !hook.workerScene) return;
    const manager = hook.canvasWorker;
    if (typeof manager?.restartWorker !== "function") {
      if (!warned) console.warn("Ligma: Figma's canvas worker wasn't found, so the memory it holds isn't freed");
      warned = true;
      return;
    }
    // Not mid export, which a restart would send down Figma's slower path,
    // nor while it starts. Given up on after a minute, as when it's failed.
    // Nor while the view's moved by hand lately, as Figma sends the whole
    // scene again after, which holds up its frames
    if (performance.now() - pageLog.last < 1000) {
      freshening = setTimeout(freshWorker, 1000);
      return;
    }
    // Nor while Figma's seeing a restart through, its own or this, as each
    // it hasn't seen through counts toward it giving up on its canvas
    const recovering = manager._canvasRecoveryRestarts !== 0 || manager._canvasRecoveryTimer != null || manager._canvasRecoveryExhausted !== false;
    if (manager._currentState !== "started" || recovering) {
      if (++tries < 60) freshening = setTimeout(freshWorker, 1000);
      return;
    }
    tries = 0;
    hook.workerScene = false;
    try {
      manager.restartWorker();
      hook.freshWorkers = (hook.freshWorkers ?? 0) + 1;
    } catch (error) {
      console.warn(`Ligma: Figma's canvas worker couldn't be started anew: ${error}`);
    }
    // Figma puts a new canvas in for the new worker
    if (hook.replacing) under(true);
  }

  // Whether frames go to Figma's worker. Images it was meant to get
  // meanwhile are decoded and sent along with the next frames
  function worker(on) {
    if (on && !hook.toWorker) {
      for (const publisher of hook.skipped) {
        try {
          publisher.abandonInFlightDecodes();
        } catch {}
      }
      hook.skipped.clear();
    }
    if (on !== hook.toWorker) workerBehind = false;
    hook.toWorker = on;
  }

  // Called by Ligma. True once Figma's threaded renderer is running and
  // frames have come through as expected
  hook.ready = () => hook.frames > 0 && !hook.error;
  hook.replace = (on) => {
    if (on && !hook.ready()) return false;
    if (on) hook.resting = false;
    if (hook.replacing === on) return true;
    hook.replacing = on;
    under(on);
    // Figma's worker needs the whole scene back when it draws it again,
    // which Figma's asked to send now, as nothing may change till later
    if (!on) wantWhole();
    worker(!on);
    if (on) freshWorker();
    else dispatchEvent(new Event("resize"));
    return true;
  };
  hook.resync = () => {
    wantWhole();
    return true;
  };
  // Called by Ligma with where to hand it frames, or null to stop, and
  // whether it traces them. Figma
  // then sends the whole scene, for Ligma to start from, or for its worker
  // when Ligma stops. Figma's canvas holds still till Ligma draws, a frame
  // or two, rather than its worker loading the whole scene and its images
  // again. Unless Ligma hasn't taken over by `HAND_BACK` ms, as when it
  // reads the page another way
  let handBack = 0;
  hook.push = (path, traced = false) => {
    if (hook.error) return !path;
    try {
      if (traced && !tracing) trace();
    } catch {}
    if (path) hook.resting = false;
    hook.pushTo = path;
    wantWhole();
    worker(!path);
    clearTimeout(handBack);
    clearTimeout(unasked);
    if (path) {
      sendFonts();
      sendSchema();
      handBack = setTimeout(() => !hook.replacing && !hook.toWorker && handBackNow(), HAND_BACK);
    } else dispatchEvent(new Event("resize"));
    return true;
  };
  // Called by Ligma for a tab left hidden that it lets go of: rather than
  // Figma's worker drawing it, loading its whole scene and images again
  // for nothing, no one does, and the worker's swapped for a fresh one to
  // free what it holds. Shown again, Ligma asks for its frames (`push`)
  // and draws it from the whole scene Figma then sends
  hook.rest = () => {
    if (hook.error) return true;
    clearTimeout(handBack);
    clearTimeout(unasked);
    hook.pushTo = null;
    wantWhole();
    hook.resting = true;
    worker(false);
    if (hook.replacing) {
      hook.replacing = false;
      under(false);
    }
    freshWorker();
    // Figma draws it should Ligma not ask for its frames once it's shown,
    // as when Ligma can't take it now
    handBackUnasked();
    return true;
  };
})();
