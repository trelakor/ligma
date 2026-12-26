(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window) return;
  const KEY = "ligma-gradients";
  let state = __LIGMA_GRADIENTS__;
  try {
    const stored = JSON.parse(localStorage.getItem(KEY));
    if (stored?.rev > state.rev) state = stored;
  } catch {}

  // The plugin API, if the file can be edited
  const api = () => {
    const figma = window.figma;
    try {
      return figma?.currentPage && figma.editorType === "figma" ? figma : null;
    } catch {
      return null;
    }
  };
  const paintsOf = (node, list) => {
    try {
      return Array.isArray(node[list]) ? node[list] : [];
    } catch {
      return [];
    }
  };
  const clamp = (value, low, high) => Math.min(high, Math.max(low, value));
  const image = (paint) => paint?.type === "IMAGE" && !!paint.imageHash;
  const gradient = (paint) => typeof paint?.type === "string" && paint.type.startsWith("GRADIENT_");
  const LISTS = ["fills", "strokes"];

  // ---------- What each image was made from ----------

  // `{ [hash]: def }` on the layer (shared plugin data `ligma`/`gradient`),
  // where `def` is one of
  //   { kind: "grain", paint, grain, w, h }: one of Figma's gradients made
  //     grainy, `paint` its type, transform and stops
  //   { kind: "points", points, blend, grain, w, h }: a multi-point
  //     gradient, each point `{ x, y, color }` in the layer's box, 0 to 1
  // `grain` is `{ on, amount, size, seed }`, `w` and `h` the layer's size
  // when it was made, and `pad`, for a stroke, how far past the layer's box
  // the image goes
  //
  // While its picker's open the paint is one of Figma's gradients instead,
  // so Figma's own editor changes it, and what Ligma adds is in `OPEN`:
  // `{ list, index, def, hash, session, at }`, `hash` the image it was
  const PLUGIN = "ligma";
  const DATA = "gradient";
  const OPEN = "gradient-open";
  const madeOn = (node) => {
    try {
      const made = JSON.parse(node.getSharedPluginData(PLUGIN, DATA) || "{}");
      return made && typeof made === "object" ? made : {};
    } catch {
      return {};
    }
  };
  // Kept only for images the layer still shows
  const keepMade = (node, made) => {
    const used = new Set(LISTS.flatMap((list) => paintsOf(node, list)).filter(image).map((paint) => paint.imageHash));
    const kept = Object.fromEntries(Object.entries(made).filter(([hash]) => used.has(hash)));
    node.setSharedPluginData(PLUGIN, DATA, Object.keys(kept).length ? JSON.stringify(kept) : "");
  };
  const defOf = (node, paint) => (image(paint) ? madeOn(node)[paint.imageHash] ?? null : null);

  const GRAIN = () => ({ on: false, amount: 100, size: 0.25, seed: (Math.random() * 2 ** 31) | 0 });
  const grainOf = (grain) => ({ ...GRAIN(), ...(grain && typeof grain === "object" ? grain : {}) });
  // A gradient paint as kept: only what draws it
  const strip = (paint) => ({ type: paint.type, gradientTransform: paint.gradientTransform.map((row) => [...row]), gradientStops: paint.gradientStops.map(({ position, color }) => ({ position, color: { ...color } })) });
  const signature = (def) => JSON.stringify(def, (key, value) => (typeof value === "number" ? Math.round(value * 1e4) / 1e4 : value));

  // ---------- Drawing them ----------

  // The most pixels an image gets, and its longest side, as Figma's own
  // limit. Sharp up to twice the layer's size, for high density screens,
  // and grainy ones up to four times, so a fine grain is a pixel across
  // rather than a block of them
  const PIXELS = 4_200_000;
  const SIDE = 4096;
  const sizeFor = (def) => {
    const pad = def.pad ?? 0;
    const [w, h] = [def.w + 2 * pad, def.h + 2 * pad];
    const grain = def.grain?.on ? grainOf(def.grain) : null;
    const want = grain ? clamp(1 / Math.max(0.05, grain.size), 2, 4) : 2;
    const scale = Math.min(want, Math.sqrt(PIXELS / Math.max(1, w * h)), SIDE / Math.max(1, w, h));
    return [Math.max(1, Math.round(w * scale)), Math.max(1, Math.round(h * scale))];
  };

  // One shader draws both the image that goes in the file and what's shown
  // over the canvas while it's edited, so they're the same to the grain.
  // Over the canvas each screen pixel is the average of the image's pixels
  // under it, as Figma scales the image. `u` and `v` take a pixel to the
  // layer's box, 0 to 1. A grain takes one of the colors around it, the
  // nearer ones more often, so they thin out into each other rather than
  // blur
  const MOST = 64;
  const KINDS = { GRADIENT_LINEAR: 0, GRADIENT_RADIAL: 1, GRADIENT_ANGULAR: 2, GRADIENT_DIAMOND: 3, POINTS: 4, SOLID: 5 };
  const VERTEX = `#version 300 es
    void main() { gl_Position = vec4(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0, 0.0, 1.0); }`;
  const FRAGMENT = `#version 300 es
    precision highp float;
    precision highp int;
    uniform vec3 u, v, ta, tb;
    uniform vec2 box, texels;
    uniform float height, pad, power, amount, cell, opacity;
    uniform int kind, count, samples;
    uniform uint seed;
    uniform vec4 colors[${MOST}];
    uniform vec2 places[${MOST}];
    out vec4 result;
    float noise(ivec2 at) {
      uint h = uint(at.x) * 0x27d4eb2du ^ uint(at.y) * 0x165667b1u ^ seed;
      h = (h ^ (h >> 15)) * 0x85ebca6bu;
      h = (h ^ (h >> 13)) * 0xc2b2ae35u;
      return float((h ^ (h >> 16)) >> 8) / 16777216.0;
    }
    // The color at a point, smooth, or with a roll of 0 to 1, a grain's
    vec4 at(vec2 p, float roll) {
      if (kind == 5) return colors[0];
      if (kind == 4) {
        float weights[${MOST}];
        float sum = 0.0;
        for (int i = 0; i < count; i++) {
          vec2 d = (places[i] - p) * box;
          weights[i] = pow(dot(d, d) + 1e-4, -power / 2.0);
          sum += weights[i];
        }
        vec4 color = vec4(0.0);
        float left = roll * sum;
        for (int i = 0; i < count; i++) {
          if (roll < 0.0) color += colors[i] * weights[i] / sum;
          else if (left < weights[i] || i == count - 1) return colors[i];
          left -= weights[i];
        }
        return color;
      }
      vec2 g = vec2(dot(ta, vec3(p, 1.0)), dot(tb, vec3(p, 1.0)));
      vec2 c = g - 0.5;
      float t = kind == 0 ? g.x : kind == 1 ? 2.0 * length(c) : kind == 2 ? fract(atan(c.y, c.x) / 6.283185307 + 1.0) : 2.0 * (abs(c.x) + abs(c.y));
      t = clamp(t, 0.0, 1.0);
      int k = 0;
      while (k < count - 1 && places[k + 1].x < t) k++;
      int n = min(count - 1, k + 1);
      float gap = places[n].x - places[k].x;
      float w = gap > 0.0 ? clamp((t - places[k].x) / gap, 0.0, 1.0) : 0.0;
      return roll < 0.0 ? mix(colors[k], colors[n], w) : roll < w ? colors[n] : colors[k];
    }
    void main() {
      vec4 sum = vec4(0.0);
      vec2 cells = box / cell;
      vec2 low = -pad / box;
      vec2 all = 1.0 - 2.0 * low;
      for (int y = 0; y < samples; y++) for (int x = 0; x < samples; x++) {
        vec2 pixel = vec2(gl_FragCoord.x, height - gl_FragCoord.y) - 0.5 + (vec2(x, y) + 0.5) / float(samples);
        vec2 p = clamp(vec2(dot(u, vec3(pixel, 1.0)), dot(v, vec3(pixel, 1.0))), low, low + all);
        vec4 color = vec4(0.0);
        if (amount < 1.0) color = at(p, -1.0);
        if (amount > 0.0) {
          vec2 c = floor(((min(floor((p - low) / all * texels), texels - 1.0) + 0.5) / texels * all + low) * cells);
          color = mix(color, at(min(low + all, (c + 0.5) / cells), noise(ivec2(c))), amount);
        }
        sum += vec4(color.rgb * color.a, color.a);
      }
      result = sum / float(samples * samples) * opacity;
    }`;
  // Where Figma's canvas shows more than the layer's plain gradient: its
  // handles, guides, measurements and selection. `seen` is Figma's canvas,
  // `plain` what the gradient alone would be there and `mask` the layer's
  // shape. At the shape's edge, or where Ligma can't tell what's under it
  // (`sure`), only the colors Figma draws those in count. In `hush`, where
  // a multi-point one's carrier has its handles, only the guides' red does
  const CUT = `#version 300 es
    precision highp float;
    uniform sampler2D seen, plain, mask;
    uniform vec2 origin, whole;
    uniform vec4 hush;
    uniform float height;
    uniform bool sure;
    out vec4 result;
    float near(vec3 c, vec3 to) { return 1.0 - smoothstep(0.12, 0.3, distance(c, to)); }
    void main() {
      vec2 pixel = vec2(gl_FragCoord.x, height - gl_FragCoord.y);
      vec4 c = texture(seen, (origin + pixel) / whole);
      result = vec4(0.0);
      if (c.a < 0.99) return;
      ivec2 spot = ivec2(gl_FragCoord.xy);
      ivec2 last = textureSize(plain, 0) - 1;
      float off = 9.0;
      float inside = 1.0;
      for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++) {
        ivec2 to = clamp(spot + ivec2(x, y), ivec2(0), last);
        off = min(off, distance(c.rgb, texelFetch(plain, to, 0).rgb));
        inside = min(inside, texelFetch(mask, ivec2(to.x, last.y - to.y), 0).a);
      }
      float red = near(c.rgb, vec3(0.949, 0.282, 0.133));
      float known = max(red, max(near(c.rgb, vec3(1.0)), max(near(c.rgb, vec3(0.051, 0.6, 1.0)), near(c.rgb, vec3(0.592, 0.278, 1.0)))));
      bool quiet = pixel.x > hush.x && pixel.y > hush.y && pixel.x < hush.z && pixel.y < hush.w;
      float cut = quiet ? red : sure && inside > 0.99 ? 1.0 : known;
      result = vec4(cut * smoothstep(0.05, 0.12, off));
    }`;
  const programOf = (gl, fragment) => {
    const program = gl.createProgram();
    for (const [type, source] of [[gl.VERTEX_SHADER, VERTEX], [gl.FRAGMENT_SHADER, fragment]]) {
      const shader = gl.createShader(type);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program) || "shader");
    const places = {};
    return { program, at: (name) => (places[name] ??= gl.getUniformLocation(program, name)) };
  };
  let gpu = null;
  const painter = () => {
    if (gpu && !gpu.gl.isContextLost()) return gpu;
    const canvas = document.createElement("canvas");
    const gl = canvas.getContext("webgl2", { antialias: false, depth: false, premultipliedAlpha: true, preserveDrawingBuffer: true });
    if (!gl) throw new Error("no WebGL");
    const { program, at } = programOf(gl, FRAGMENT);
    gl.bindVertexArray(gl.createVertexArray());
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    gpu = { canvas, gl, at, program, cutter: null };
    return gpu;
  };
  const rgba = ({ r, g, b, a = 1 }) => [r, g, b, a];
  // `defs` drawn one over the other, each with an `opacity`, `width` by
  // `height` pixels. `{ color }` is a solid
  const paintAll = (defs, width, height, u, v, scale = null) => {
    const { canvas, gl, at, program } = painter();
    gl.useProgram(program);
    if (canvas.width !== width || canvas.height !== height) Object.assign(canvas, { width, height });
    gl.viewport(0, 0, width, height);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.uniform3fv(at("u"), u);
    gl.uniform3fv(at("v"), v);
    gl.uniform1f(at("height"), height);
    for (const { def, color, opacity = 1 } of defs) {
      const grain = def?.grain?.on ? grainOf(def.grain) : null;
      let places = [0, 0];
      let colors = color && rgba(color);
      let kind = KINDS.SOLID;
      if (def?.kind === "points") {
        kind = KINDS.POINTS;
        const points = def.points.slice(0, MOST);
        places = points.flatMap(({ x, y }) => [x, y]);
        colors = points.flatMap((point) => rgba(point.color));
        gl.uniform1f(at("power"), 1 + ((100 - clamp(def.blend ?? 50, 0, 100)) / 100) * 5);
      } else if (def) {
        kind = KINDS[def.paint.type];
        const stops = [...def.paint.gradientStops].sort((p, q) => p.position - q.position).slice(0, MOST);
        places = stops.flatMap((stop) => [stop.position, 0]);
        colors = stops.flatMap((stop) => rgba(stop.color));
        gl.uniform3fv(at("ta"), def.paint.gradientTransform[0]);
        gl.uniform3fv(at("tb"), def.paint.gradientTransform[1]);
      }
      const texels = def ? sizeFor(def) : [1, 1];
      gl.uniform1i(at("kind"), kind);
      gl.uniform1i(at("count"), places.length / 2);
      gl.uniform2fv(at("places"), places);
      gl.uniform4fv(at("colors"), colors);
      gl.uniform2f(at("box"), def?.w ?? 1, def?.h ?? 1);
      gl.uniform2fv(at("texels"), texels);
      gl.uniform1f(at("pad"), def?.pad ?? 0);
      gl.uniform1f(at("amount"), grain ? clamp(grain.amount, 0, 100) / 100 : 0);
      gl.uniform1f(at("cell"), grain ? Math.max(0.05, grain.size) : 1);
      gl.uniform1ui(at("seed"), (grain?.seed ?? 0) >>> 0);
      gl.uniform1f(at("opacity"), opacity);
      gl.uniform1i(at("samples"), grain && scale ? clamp(Math.ceil(scale * texels[0]), 1, 6) : 1);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    }
    return canvas;
  };
  // What Ligma's drawing leaves uncovered, as a canvas to cut out of it
  const cutAll = (defs, width, height, u, v, { seen, mask, origin, whole, hush, sure }) => {
    const { canvas, gl } = painter();
    gpu.cutter ??= { ...programOf(gl, CUT), frame: gl.createFramebuffer(), textures: [0, 1, 2].map(() => gl.createTexture()) };
    const { program, at, frame, textures } = gpu.cutter;
    const load = (i, source) => {
      gl.activeTexture(gl.TEXTURE0 + i);
      gl.bindTexture(gl.TEXTURE_2D, textures[i]);
      for (const name of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, name, gl.NEAREST);
      for (const name of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, name, gl.CLAMP_TO_EDGE);
      if (source) gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
      else gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
    };
    load(0, seen);
    load(1, null);
    load(2, mask);
    gl.bindFramebuffer(gl.FRAMEBUFFER, frame);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, textures[1], 0);
    paintAll(defs, width, height, u, v);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.useProgram(program);
    ["seen", "plain", "mask"].forEach((name, i) => gl.uniform1i(at(name), i));
    gl.uniform2fv(at("origin"), origin);
    gl.uniform2fv(at("whole"), whole);
    gl.uniform4fv(at("hush"), hush);
    gl.uniform1f(at("height"), height);
    gl.uniform1i(at("sure"), sure ? 1 : 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    return canvas;
  };
  const encode = async (def) => {
    const [width, height] = sizeFor(def);
    const [x, y] = [(def.pad ?? 0) / def.w, (def.pad ?? 0) / def.h];
    const canvas = paintAll([{ def }], width, height, [(1 + 2 * x) / width, 0, -x], [0, (1 + 2 * y) / height, -y]);
    const blob = await new Promise((resolve) => canvas.toBlob(resolve, "image/png"));
    if (!blob) throw new Error("no image");
    return new Uint8Array(await blob.arrayBuffer());
  };

  // ---------- Putting them in the file ----------

  // A new image draws nothing in the file until Figma's loaded it, so it's
  // put on a tiny layer first, until that draws something, as Ligma
  // adjustments do (color_adjustments.js). Each is marked with this tab's
  // session and when it was last used, so one left behind is told from one
  // someone else is still using
  const LOADER = "gradient-loader";
  const SESSION = Math.random().toString(36).slice(2);
  const stamp = (loader) => {
    try {
      loader.setSharedPluginData(PLUGIN, LOADER, `${SESSION}:${Date.now()}`);
    } catch {}
  };
  const makeLoader = (figma, node) => {
    const loader = figma.createRectangle();
    loader.name = "Ligma loading";
    stamp(loader);
    figma.currentPage.insertChild(0, loader);
    loader.resizeWithoutConstraints(2, 2);
    const box = node.absoluteBoundingBox;
    loader.x = box ? box.x + box.width / 2 - 1 : 0;
    loader.y = box ? box.y + box.height / 2 - 1 : 0;
    return loader;
  };
  const dropLoader = (loader) => {
    try {
      if (loader && !loader.removed) loader.remove();
    } catch {}
  };
  const dropStrayLoaders = (figma) => {
    try {
      for (const child of figma.currentPage.children.slice(0, 8)) {
        const mark = child.getSharedPluginData(PLUGIN, LOADER);
        if (!mark) continue;
        const [session, at] = mark.split(":");
        if (session !== SESSION && !(Date.now() - Number(at) < 60000)) child.remove();
      }
    } catch {}
  };
  const loaded = async (loader, hash) => {
    try {
      stamp(loader);
      loader.fills = [{ type: "IMAGE", imageHash: hash, scaleMode: "FILL" }];
      const canvas = new OffscreenCanvas(2, 2);
      const context = canvas.getContext("2d", { willReadFrequently: true });
      const until = performance.now() + 2000;
      const late = new Promise((resolve) => setTimeout(resolve, 2000, null));
      while (performance.now() < until && !loader.removed) {
        const bytes = await Promise.race([loader.exportAsync({ format: "PNG", constraint: { type: "WIDTH", value: 2 } }), late]);
        if (!bytes) return;
        const bitmap = await createImageBitmap(new Blob([bytes], { type: "image/png" }));
        context.clearRect(0, 0, 2, 2);
        context.drawImage(bitmap, 0, 0, 2, 2);
        bitmap.close();
        const { data } = context.getImageData(0, 0, 2, 2);
        for (let i = 3; i < data.length; i += 4) if (data[i]) return;
      }
    } catch {}
  };
  // A stroke's image goes past the layer's box, as the stroke does
  const imagePaint = (hash, from, { w, h, pad = 0 }) => ({ type: "IMAGE", imageHash: hash, ...(pad ? { scaleMode: "CROP", imageTransform: [[w / (w + 2 * pad), 0, pad / (w + 2 * pad)], [0, h / (h + 2 * pad), pad / (h + 2 * pad)]] } : { scaleMode: "FILL" }), opacity: from?.opacity ?? 1, blendMode: from?.blendMode ?? "NORMAL", visible: from?.visible !== false });

  // A new image for `def`, loaded, its hash
  const make = async (figma, node, def, loader) => {
    const hash = figma.createImage(await encode(def)).hash;
    await loaded(loader, hash);
    return hash;
  };

  // ---------- Grainy gradients ----------

  // A grainy gradient is one image paint. Its type, stops and handles are
  // kept as a gradient paint (`def.paint`), which takes the image's place
  // while its picker's open and once grain's off

  // Its handles in the layer's box, 0 to 1, as Figma's: `from` and `to` a
  // linear one's start and end, the others' center and edge, and `w` the
  // width of the others, so a radial one can be an ellipse
  const LINEAR = "GRADIENT_LINEAR";
  const handlesOf = (paint) => {
    const [[a, c, e], [b, d, f]] = paint.gradientTransform;
    const det = a * d - b * c || 1;
    const back = (gx, gy) => ({ x: (d * (gx - e) - c * (gy - f)) / det, y: (a * (gy - f) - b * (gx - e)) / det });
    return paint.type === LINEAR ? { from: back(0, 0.5), to: back(1, 0.5), w: back(0, 1) } : { from: back(0.5, 0.5), to: back(1, 0.5), w: back(0.5, 1) };
  };
  // And back: the transform that puts the handles there
  const transformOf = (type, { from, to, w }) => {
    const [ux, uy] = [to.x - from.x, to.y - from.y];
    let [vx, vy] = [w.x - from.x, w.y - from.y];
    if (Math.abs(ux * vy - vx * uy) < 1e-9) [vx, vy] = [-uy || 1e-6, ux];
    const det = ux * vy - vx * uy;
    const s = [vy / det, -vx / det, -(vy * from.x - vx * from.y) / det];
    const t = [-uy / det, ux / det, -(-uy * from.x + ux * from.y) / det];
    const half = (row) => [row[0] / 2, row[1] / 2, row[2] / 2 + 0.5];
    return type === LINEAR ? [s, half(t)] : [half(s), half(t)];
  };
  // The width handle square to the line from `from` to `to` in the layer's
  // own units, `ratio` times as long as that line
  const square = (from, to, ratio, W, H) => {
    const [ux, uy] = [(to.x - from.x) * W, (to.y - from.y) * H];
    return { x: from.x + (-uy * ratio) / W, y: from.y + (ux * ratio) / H };
  };
  // Left by an earlier Ligma, which put a grainy gradient's own gradient
  // back right below its image, clear or hidden, while its picker was
  // open. Taken away once a layer's picked with no picker open
  const leftover = (paint) => gradient(paint) && (paint.visible === false || (paint.opacity ?? 1) === 0);
  const tidied = new Set();
  const tidy = (node) => {
    if (tidied.has(node.id)) return;
    tidied.add(node.id);
    for (const list of LISTS) {
      const paints = [...paintsOf(node, list)];
      const kept = paints.filter((paint, i) => !(leftover(paint) && defOf(node, paints[i + 1])?.kind === "grain"));
      if (kept.length === paints.length) continue;
      try {
        node[list] = kept;
      } catch {}
    }
  };

  // ---------- Multi-point gradients ----------

  // Points to start from, from a gradient's stops: each where its stop
  // falls on the gradient's line, or around its center for an angular one
  const pointsFrom = (paint) => {
    let inverse;
    try {
      const [[a, c, e], [b, d, f]] = paint.gradientTransform;
      const det = a * d - b * c || 1;
      inverse = (gx, gy) => [(d * (gx - e) - c * (gy - f)) / det, (a * (gy - f) - b * (gx - e)) / det];
    } catch {
      inverse = (gx, gy) => [gx, gy];
    }
    const stops = paint?.gradientStops ?? [];
    const points = stops.map(({ position, color }) => {
      const [gx, gy] =
        paint.type === "GRADIENT_LINEAR"
          ? [position, 0.5]
          : paint.type === "GRADIENT_ANGULAR"
            ? [0.5 + 0.35 * Math.cos(position * 2 * Math.PI), 0.5 + 0.35 * Math.sin(position * 2 * Math.PI)]
            : [0.5 + position / 2, 0.5];
      const [x, y] = inverse(gx, gy);
      return { x: clamp(x, 0, 1), y: clamp(y, 0, 1), color: { ...color } };
    });
    // Two at the same spot would be one
    const apart = points.filter((p, i) => !points.slice(0, i).some((q) => Math.hypot(p.x - q.x, p.y - q.y) < 0.02));
    if (apart.length >= 2) return apart;
    return [
      { x: 0.15, y: 0.15, color: { r: 1, g: 0.25, b: 0.4, a: 1 } },
      { x: 0.85, y: 0.2, color: { r: 1, g: 0.8, b: 0.2, a: 1 } },
      { x: 0.2, y: 0.85, color: { r: 0.2, g: 0.4, b: 1, a: 1 } },
      { x: 0.85, y: 0.85, color: { r: 0.3, g: 0.9, b: 0.6, a: 1 } },
    ];
  };

  // And back: a gradient of `type` through the two points furthest apart,
  // each point a stop where it falls along the line between them
  const paintFromPoints = (def, type) => {
    const { points, w: W, h: H } = def;
    let pair = [0, 1];
    let far = -1;
    for (let i = 0; i < points.length; i++) {
      for (let j = i + 1; j < points.length; j++) {
        const d = Math.hypot((points[i].x - points[j].x) * W, (points[i].y - points[j].y) * H);
        if (d > far) [far, pair] = [d, [i, j]];
      }
    }
    const [from, to] = pair.map((i) => ({ x: points[i].x, y: points[i].y }));
    const [ux, uy] = [(to.x - from.x) * W, (to.y - from.y) * H];
    const length = ux * ux + uy * uy || 1;
    const gradientStops = points
      .map(({ x, y, color }) => ({ position: clamp((((x - from.x) * W * ux + (y - from.y) * H * uy) / length), 0, 1), color: { ...color } }))
      .sort((p, q) => p.position - q.position);
    return { type, gradientTransform: transformOf(type, { from, to, w: square(from, to, 1, W, H) }), gradientStops };
  };

  // ---------- The picker ----------

  const PICKER = '[data-testid="paint-picker-v2-modal"]';
  const ROW = '[data-testid="paint-panel-color-value-container"]';
  const KEY_PATTERN = /-(\d+)-(\d+)$/;
  const OURS = "[data-ligma-gradient]";
  // The paint whose picker is open, `{ list, index, section }`, as Ligma
  // adjustments find it: its row is marked selected, and names its section
  // and paint in `data-onboarding-key`
  const sectionsOf = () => {
    const ids = [];
    for (const row of document.querySelectorAll(ROW)) {
      const match = KEY_PATTERN.exec(row.dataset.onboardingKey ?? "");
      if (match && !ids.includes(match[1])) ids.push(match[1]);
    }
    return ids;
  };
  const openPaint = (node) => {
    const row = document.querySelector(`${ROW}[class*="paintPanelValueSelected--"]`);
    const match = KEY_PATTERN.exec(row?.dataset.onboardingKey ?? "");
    if (!match) return null;
    const ids = sectionsOf();
    let list = ids.indexOf(match[1]) > 0 ? "strokes" : "fills";
    const index = Number(match[2]);
    if (!paintsOf(node, list)[index]) list = list === "fills" ? "strokes" : "fills";
    return paintsOf(node, list)[index] ? { list, index, section: match[1] } : null;
  };

  // Figma's own controls act on presses Ligma makes for them
  const press = (target) => {
    if (!target) return;
    const { x, y, width, height } = target.getBoundingClientRect();
    const at = { bubbles: true, cancelable: true, button: 0, detail: 1, view: window, clientX: x + width / 2, clientY: y + height / 2 };
    for (const type of ["pointerdown", "mousedown", "pointerup", "mouseup", "click"]) target.dispatchEvent(new (type.startsWith("pointer") ? PointerEvent : MouseEvent)(type, at));
  };
  // The rows of the open gradient's stops, in order, and the picked one
  const stopRows = () => [...document.querySelectorAll(`${PICKER} [class*="gradient_stop_list--color"]`)].map((color) => color.closest('[class*="raw_components--singleRow--"]') ?? color.parentElement);
  const pickedRow = () => Math.max(0, stopRows().findIndex((row) => row.matches('[class*="raw_components--rowSelected"]')));
  // Figma's color picker, a second window like the paint's
  const colorShown = () => {
    const picker = document.querySelector(PICKER);
    return !!picker && [...document.getElementsByClassName(picker.className)].some((box) => box !== picker && box.getClientRects().length > 0);
  };
  // Opens it for a stop. Figma drops a press made while it's still taking
  // the last one, and one on an open picker's own chit closes it, so it's
  // pressed until it shows
  const openColor = (i, tries = 4) => {
    const chit = stopRows()[i]?.querySelector('[class*="color_controls--chitWrapper"] button');
    if (!chit) return;
    press(chit);
    setTimeout(() => !dragging && tries > 1 && !colorShown() && openColor(i, tries - 1), 90);
  };

  const S = OURS;
  const EDITOR = '[class*="gradient_editor--root"]';
  const POINTS = "[data-ligma-gradient-points]";
  const CHECKER = "repeating-conic-gradient(#d9d9d9 0 25%, #fff 0 50%) 0 0 / 8px 8px";
  const style = document.createElement("style");
  style.textContent = `
    ${S} { font-family: var(--font-family-default, Inter, sans-serif); font-size: 11px; line-height: 16px; letter-spacing: 0.005em; font-weight: 450; color: var(--color-text); -webkit-font-smoothing: antialiased; cursor: default; user-select: none; }
    ${S} button { font: inherit; color: inherit; cursor: default; }
    ${S} input { font: inherit; color: inherit; }
    ${S} [hidden], ${S}[hidden] { display: none !important; }
    ${S} :focus-visible { outline: 1px solid var(--color-border-selected, #0d99ff); outline-offset: -1px; }
    ${S}[data-ligma-gradient="section"] { border-top: 1px solid var(--color-border); padding: 4px 0; margin-top: 8px; }
    ${S} .head { display: flex; align-items: center; height: 32px; padding: 0 8px 0 16px; }
    ${S} .head .title { flex: 1; font-weight: 550; white-space: nowrap; display: flex; align-items: center; gap: 8px; }
    ${S} .head .end { display: flex; align-items: center; gap: 4px; }
    ${S} .tag { padding: 0 4px; border-radius: 4px; box-shadow: inset 0 0 0 1px var(--color-border); color: var(--color-text-secondary); font-weight: 450; }
    ${S} .icon { display: grid; place-items: center; flex: none; width: 24px; height: 24px; padding: 0; border: 0; border-radius: 5px; background: none; color: var(--color-icon); }
    ${S} .icon svg path { fill: currentColor; }
    ${S} .icon:hover { background: var(--color-bg-hover); }
    ${S} .switch { position: relative; flex: none; width: 24px; height: 14px; padding: 0; border: 0; border-radius: 7px; background: var(--color-bg-tertiary, #ffffff33); }
    ${S} .switch::after { content: ""; position: absolute; top: 2px; left: 2px; width: 10px; height: 10px; border-radius: 5px; background: #fff; }
    ${S} .switch[aria-checked="true"] { background: var(--color-bg-brand, #0d99ff); }
    ${S} .switch[aria-checked="true"]::after { transform: translateX(10px); }
    ${S} .row { display: flex; align-items: center; gap: 8px; height: 32px; padding: 0 8px 0 16px; }
    ${S} .row .label { flex: none; width: 48px; align-self: stretch; display: flex; align-items: center; color: var(--color-text-secondary); white-space: nowrap; cursor: ew-resize; }
    html[data-ligma-gradient-scrub], html[data-ligma-gradient-scrub] * { cursor: ew-resize !important; }
    ${S} .field { flex: none; width: 56px; height: 24px; box-sizing: border-box; padding: 0 0 0 8px; border: 1px solid var(--color-bg-secondary, #383838); border-radius: 5px; outline: 0; background: var(--color-bg-secondary, #383838); font-variant-numeric: tabular-nums; }
    ${S} .field:hover { border-color: var(--color-border-strong, #555); }
    ${S} .field:focus { border-color: var(--color-border-selected, #0d99ff); }
    ${S} .track { position: relative; flex: 1; height: 24px; touch-action: none; outline: 0; }
    ${S} .track::before { content: ""; position: absolute; left: 0; right: 0; top: 10px; height: 4px; border-radius: 2px; background: var(--color-bg-secondary, #383838); }
    ${S} .track .fill { position: absolute; left: 0; top: 10px; height: 4px; border-radius: 2px; background: var(--color-icon-tertiary, #ffffff66); }
    ${S} .track .knob { position: absolute; top: 6px; width: 12px; height: 12px; margin-left: -6px; border-radius: 50%; background: #fff; box-shadow: 0 0 0 0.5px rgb(0 0 0 / 0.2), 0 1px 3px rgb(0 0 0 / 0.35); }
    ${S} .track:focus-visible .knob { box-shadow: 0 0 0 2px var(--color-border-selected, #0d99ff); }
    ${S}[data-ligma-gradient="pad"] { padding: 0 16px 4px; }
    ${S} .pad { position: relative; border-radius: 5px; touch-action: none; outline: 0; background: ${CHECKER}; }
    ${S} .pad:focus-visible { box-shadow: 0 0 0 1px var(--color-border-selected, #0d99ff); }
    ${S} .pad canvas { display: block; width: 100%; height: 100%; border-radius: 5px; }
    ${S} .note { margin-top: 4px; color: var(--color-text-secondary); }
    ${S} .pt { position: absolute; width: 14px; height: 14px; margin: -7px 0 0 -7px; box-sizing: border-box; border: 2px solid #fff; border-radius: 50%; box-shadow: 0 0 0 1px rgb(0 0 0 / 0.3), 0 1px 3px rgb(0 0 0 / 0.35); touch-action: none; outline: 0; pointer-events: auto; }
    ${S} .pt.on { box-shadow: 0 0 0 2px var(--color-border-selected, #0d99ff), 0 1px 3px rgb(0 0 0 / 0.35); }
    ${S}[data-ligma-gradient="handles"] { position: fixed; overflow: hidden; pointer-events: none; }
    ${S}[data-ligma-gradient="handles"] canvas { position: absolute; pointer-events: none; background: none !important; }
    ${S}[data-ligma-gradient="handles"] .block { position: absolute; pointer-events: auto; }
    ${POINTS} [class*="gradient_editor--gradientActions"], ${POINTS} [class*="gradient_control--panel"] { display: none !important; }
    ${POINTS} [class*="gradient_editor--control"] { margin-top: 0 !important; padding-top: 0 !important; }
    ${POINTS} div:has(> label[aria-label="Gradient stop position"]) { display: none !important; }
    ${POINTS} [class*="gradient_stop_list--color"] { grid-column: 2 / -5 !important; width: auto !important; }
    ${POINTS} [class*="gradient_stop_list--color"] > *, ${POINTS} [class*="color_controls--colorInputs"] { flex: 1; width: 100% !important; }
    ${POINTS} [class*="gradient_editor--stopsHeaderLabel"], ${POINTS} [class*="gradient_editor--paintTypeSelect"] [class*="select--inputText"] { font-size: 0 !important; }
    ${POINTS} [class*="gradient_editor--stopsHeaderLabel"]::after { content: "Points"; font-size: 11px; }
    ${POINTS} [class*="gradient_editor--paintTypeSelect"] [class*="select--inputText"]::after { content: "Multi-point"; font-size: 11px; }
    ${S}[data-ligma-gradient="option"] { color: inherit; }
    ${S}[data-ligma-gradient="option"]:hover { background: var(--color-bg-menu-selected, #0d99ff); color: var(--color-text-menu, #fff); }
    ${S}[data-ligma-gradient="separator"] { position: absolute; left: 0; right: 0; height: 1px; margin: 0; background: var(--color-border-menu, #ffffff1a); }
    [role="listbox"]:has(> * > [role="menu"] [data-ligma-gradient="option"]) { height: auto !important; }
    [data-ligma-gradient-label] > span { display: none !important; }
    [data-ligma-gradient-label]::after { content: attr(data-ligma-gradient-label); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }`;

  const element = (tag, props = {}, ...children) => {
    const node = Object.assign(document.createElement(tag), props);
    node.append(...children.filter((child) => child != null));
    return node;
  };
  const SHUFFLE = '<svg width="24" height="24" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M15.646 6.646a.5.5 0 0 1 .708 0l2 2a.5.5 0 0 1 0 .708l-2 2a.5.5 0 0 1-.708-.708L16.793 9.5H15.5a3 3 0 0 0-2.4 1.2l-3.4 4.533A4 4 0 0 1 6.5 16.5h-1a.5.5 0 0 1 0-1h1a3 3 0 0 0 2.4-1.2l3.4-4.533A4 4 0 0 1 15.5 8.5h1.293l-1.147-1.146a.5.5 0 0 1 0-.708M5 8a.5.5 0 0 1 .5-.5h1a4 4 0 0 1 3.2 1.6l.25.333a.5.5 0 0 1-.8.6l-.25-.333A3 3 0 0 0 6.5 8.5h-1A.5.5 0 0 1 5 8m7.85 6.067a.5.5 0 0 1 .7.1l.25.333a3 3 0 0 0 2.4 1.2h1.293l-1.147-1.146a.5.5 0 0 1 .708-.708l2 2a.5.5 0 0 1 0 .708l-2 2a.5.5 0 0 1-.708-.708l1.147-1.146H15.5a4 4 0 0 1-3.2-1.6l-.25-.333a.5.5 0 0 1 .1-.7"/></svg>';

  // Presses go through the router below, ahead of Figma: an element with
  // `press(event)` starts a drag of its own, `end(moved)` once it's let go
  let dragging = null;
  const drag = (event, move, end) => {
    event.preventDefault();
    try {
      event.target.setPointerCapture(event.pointerId);
    } catch {}
    const held = {
      moved: false,
      move: (event) => {
        held.moved = true;
        move(event);
      },
      end: () => {
        if (dragging !== held) return;
        dragging = null;
        end?.(held.moved);
      },
    };
    dragging = held;
    event.target.addEventListener("lostpointercapture", held.end, { once: true });
  };

  // A slider, its value in a field beside it, dragged across or typed in,
  // or scrubbed by its label. `set(value, done)`, `done` once it's let go
  const slider = (label, { min, max, step = 1, unit = "", def }, get, set) => {
    const track = element("div", { className: "track", tabIndex: 0 });
    track.setAttribute("role", "slider");
    track.setAttribute("aria-label", label);
    const fill = track.appendChild(element("div", { className: "fill" }));
    const knob = track.appendChild(element("div", { className: "knob" }));
    const round = (value) => clamp(Math.round(value / step) * step, min, max);
    const valueAt = (event) => {
      const box = track.getBoundingClientRect();
      return round(min + ((event.clientX - box.left - 6) / (box.width - 12)) * (max - min));
    };
    track.press = (event) => {
      track.focus({ preventScroll: true });
      set(valueAt(event), false);
      drag(event, (event) => set(valueAt(event), false), () => set(get(), true));
    };
    track.addEventListener("dblclick", () => set(def, true));
    track.key = (event) => {
      const by = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[event.key];
      if (by === undefined) return false;
      set(round(get() + by * step * (event.shiftKey ? 10 : 1)), true);
      return true;
    };
    const digits = step < 0.1 ? 2 : 0;
    const read = () => `${get().toFixed(digits)}${unit}`;
    const input = element("input", { type: "text", className: "field", spellcheck: false, autocomplete: "off" });
    input.setAttribute("aria-label", label);
    const take = () => {
      const number = Number.parseFloat(input.value);
      if (Number.isFinite(number)) set(round(number), true);
      input.value = read();
    };
    input.addEventListener("change", take);
    input.key = (event) => {
      if (event.key === "Enter" || event.key === "Escape") {
        if (event.key === "Enter") take();
        else input.value = read();
        input.blur();
        return true;
      }
      if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return false;
      set(round(get() + (event.key === "ArrowUp" ? 1 : -1) * step * (event.shiftKey ? 10 : 1)), true);
      input.value = read();
      input.select();
      return true;
    };
    const name = element("span", { className: "label" }, label);
    name.press = (event) => {
      const [x, from] = [event.clientX, get()];
      document.documentElement.dataset.ligmaGradientScrub = "";
      drag(
        event,
        (event) => set(round(from + (event.clientX - x) * step * (event.shiftKey ? 10 : 1)), false),
        () => {
          delete document.documentElement.dataset.ligmaGradientScrub;
          set(get(), true);
        },
      );
    };
    const row = element("div", { className: "row" }, name, track, input);
    row.show = () => {
      const at = `calc(6px + (100% - 12px) * ${(get() - min) / (max - min)})`;
      knob.style.left = at;
      fill.style.width = at;
      track.setAttribute("aria-valuenow", String(get()));
      if (document.activeElement !== input) input.value = read();
    };
    return row;
  };

  const css = ({ r, g, b }) => `rgb(${Math.round(r * 255)} ${Math.round(g * 255)} ${Math.round(b * 255)})`;

  // ---------- Editing ----------

  // While a grainy or multi-point gradient's picker is open, its paint is
  // one of Figma's gradients, so Figma's own editor, color picker and
  // canvas handles change it, and Ligma draws what it looks like over the
  // layer. The image is made once, when the picker closes. A multi-point
  // one's colors are the stops of that gradient, each point's `pos` its
  // stop's position
  //
  // Each edit is `{ node, list, index, base, def, hash, was, raw, state }`:
  // `base` what's kept in `OPEN`, `def` that with the paint as it is now,
  // `hash` and `was` the image it had and what that was made from, and
  // `state` one of
  //   open: its picker is
  //   passive: undone back into, shown until another layer's picked
  //   baking: its image is being made
  const edits = new Map();
  let edit = null;
  const keyOf = (node, list, index) => `${node.id}:${list}:${index}`;
  const openOn = (node) => {
    try {
      const raw = node.getSharedPluginData(PLUGIN, OPEN);
      const data = raw ? JSON.parse(raw) : null;
      return data?.def ? { ...data, raw } : null;
    } catch {
      return null;
    }
  };
  const canon = (def) => {
    const color = ({ r, g, b, a = 1 }) => ({ r, g, b, a });
    const { on, amount, size, seed } = grainOf(def.grain);
    const rest = { grain: { on, amount, size, seed }, w: def.w, h: def.h, ...(def.pad ? { pad: def.pad } : {}) };
    if (def.kind === "points") return { kind: "points", points: def.points.map((point) => ({ x: point.x, y: point.y, color: color(point.color) })), blend: def.blend ?? 50, ...rest };
    const paint = strip(def.paint);
    return { kind: "grain", paint: { ...paint, gradientStops: paint.gradientStops.map((stop) => ({ position: stop.position, color: color(stop.color) })) }, ...rest };
  };
  const same = (a, b) => signature(canon(a)) === signature(canon(b));
  const commit = () => {
    try {
      api()?.commitUndo();
    } catch {}
  };

  // The gradient a multi-point one's colors are kept in, its line short and
  // in the middle of the layer, under Ligma's drawing
  const CARRIER = [0.45, 0.55];
  const posOf = (i, count) => i / Math.max(1, count - 1);
  const carrier = (points) => ({
    type: LINEAR,
    gradientTransform: transformOf(LINEAR, { from: { x: CARRIER[0], y: 0.5 }, to: { x: CARRIER[1], y: 0.5 }, w: { x: CARRIER[0], y: 0.6 } }),
    gradientStops: points.map(({ color }, i) => ({ position: posOf(i, points.length), color: { r: color.r, g: color.g, b: color.b, a: color.a ?? 1 } })),
  });
  const baseOf = (def) =>
    def.kind === "points"
      ? { kind: "points", points: def.points.map(({ x, y }, i) => ({ x, y, pos: posOf(i, def.points.length) })), blend: def.blend ?? 50, grain: grainOf(def.grain) }
      : { kind: "grain", grain: grainOf(def.grain) };
  const pointColorAt = (def, x, y) => {
    const power = 1 + ((100 - (def.blend ?? 50)) / 100) * 5;
    const weights = def.points.map((point) => Math.pow(((point.x - x) * def.w) ** 2 + ((point.y - y) * def.h) ** 2 + 1e-6, -power / 2));
    const sum = weights.reduce((p, q) => p + q, 0);
    return Object.fromEntries(["r", "g", "b", "a"].map((key) => [key, def.points.reduce((total, point, i) => total + (point.color[key] ?? 1) * weights[i], 0) / sum]));
  };
  // The emptiest place for a point added from Figma's + button
  const emptiest = (points) => {
    let best = { x: 0.5, y: 0.5 };
    let far = -1;
    for (let i = 1; i < 10; i++) {
      for (let j = 1; j < 10; j++) {
        const [x, y] = [i / 10, j / 10];
        const d = Math.min(...points.map((point) => Math.hypot(point.x - x, point.y - y)));
        if (d > far + 1e-6) [far, best] = [d, { x, y }];
      }
    }
    return best;
  };

  const keep = (current) => {
    const { node, list, index, base, hash } = current;
    const raw = JSON.stringify({ list, index, def: base, hash, was: current.was, session: SESSION, at: Date.now() });
    node.setSharedPluginData(PLUGIN, OPEN, raw);
    current.raw = raw;
  };
  const put = (current, next) => {
    const { node, list, index } = current;
    const paints = [...paintsOf(node, list)];
    const was = paints[index];
    paints[index] = { ...next, opacity: was?.opacity ?? 1, blendMode: was?.blendMode ?? "NORMAL", visible: was?.visible !== false };
    node[list] = paints;
  };
  // How far past its box a layer's stroke goes, corners included
  const reach = (node) => {
    if (node.strokeAlign === "INSIDE") return 0;
    const sides = [node.strokeWeight, node.strokeTopWeight, node.strokeRightWeight, node.strokeBottomWeight, node.strokeLeftWeight].filter((side) => typeof side === "number");
    return Math.max(0, ...sides) * (node.strokeAlign === "OUTSIDE" ? 2 : 1);
  };
  // What it is now, from its paint, or null if that's no gradient
  const read = (current) => {
    const { node, list, index, base } = current;
    const paint = paintsOf(node, list)[index];
    if (!gradient(paint)) return null;
    const pad = list === "strokes" ? reach(node) : 0;
    const size = { w: node.width, h: node.height, ...(pad ? { pad } : {}) };
    if (base.kind === "grain") return { kind: "grain", paint: strip(paint), grain: base.grain, ...size };
    const stops = [...paint.gradientStops].sort((p, q) => p.position - q.position);
    let grew = false;
    const points = stops.map((stop) => {
      let point = base.points.find(({ pos }) => Math.abs(pos - stop.position) < 5e-4);
      if (!point) {
        point = { ...emptiest(base.points), pos: stop.position };
        base.points.push(point);
        grew = true;
      }
      return { x: point.x, y: point.y, pos: point.pos, color: { ...stop.color } };
    });
    if (grew) keep(current);
    return { kind: "points", points, blend: base.blend, grain: base.grain, ...size };
  };

  const track = (node, list, index, data) => {
    const key = keyOf(node, list, index);
    let current = edits.get(key);
    if (!current) {
      current = { key, node, list, index, state: "open" };
      edits.set(key, current);
      current.over = overlay(current);
      if (edits.size === 1) requestAnimationFrame(tick);
    }
    Object.assign(current, data);
    return current;
  };
  const dispose = (current) => {
    if (edits.get(current.key) === current) edits.delete(current.key);
    if (edit === current) edit = null;
    current.state = "done";
    current.over.root.remove();
  };
  // `def` in place of the paint at `index`: an image of Ligma's (`hash`)
  // whose picker's opening, or one of Figma's gradients
  const begin = (node, list, index, def, hash = null) => {
    if (!style.isConnected) document.head.append(style);
    const current = track(node, list, index, { base: baseOf(def), hash, was: hash ? canon(def) : null, state: "open", openedAt: -1e9 });
    keep(current);
    if (hash || def.kind === "points") put(current, def.kind === "points" ? carrier(def.points) : strip(def.paint));
    current.def = read(current);
    current.over.draw();
    return current;
  };
  // One left open: undone back into, or by a tab that closed meanwhile
  const adopt = (node, data, state) => {
    if (!gradient(paintsOf(node, data.list)[data.index])) {
      node.setSharedPluginData(PLUGIN, OPEN, "");
      return null;
    }
    const current = track(node, data.list, data.index, { base: data.def, hash: data.hash, was: data.was, raw: data.raw, state });
    current.def = read(current);
    return current;
  };
  // Grain off: Figma's gradient stays as it is
  const letGo = (current) => {
    current.node.setSharedPluginData(PLUGIN, OPEN, "");
    commit();
    dispose(current);
  };
  // Its picker closed: the image is made and takes the gradient's place,
  // Ligma's drawing over it until it has
  const failed = new Set();
  const close = async (current) => {
    if (current.state === "baking" || current.state === "done") return;
    current.state = "baking";
    const { node, list, index } = current;
    const figma = api();
    let loader = null;
    try {
      const def = figma && read(current);
      if (!def) return dispose(current);
      let hash = current.hash;
      if (!hash || !current.was || !same(def, current.was)) {
        loader = makeLoader(figma, node);
        hash = await make(figma, node, def, loader);
      }
      if (current.state !== "baking" || node.removed) return;
      const now = read(current);
      if (!now) return dispose(current);
      if (!same(now, def)) {
        current.state = "passive";
        dropLoader(loader);
        loader = null;
        return close(current);
      }
      const paints = [...paintsOf(node, list)];
      paints[index] = imagePaint(hash, paints[index], def);
      const made = madeOn(node);
      made[hash] = canon(def);
      node.setSharedPluginData(PLUGIN, DATA, JSON.stringify(made));
      node.setSharedPluginData(PLUGIN, OPEN, "");
      current.raw = "";
      node[list] = paints;
      keepMade(node, made);
      dropLoader(loader);
      loader = null;
      commit();
      current.state = "shown";
      setTimeout(() => current.state === "shown" && dispose(current), 150);
    } catch {
      failed.add(current.key);
      dispose(current);
      figma?.notify("Couldn't make the gradient's image, so it's smooth for now. Open its color to try again", { error: true, timeout: 4000 });
    } finally {
      dropLoader(loader);
    }
  };

  // Changes to what Ligma keeps, shown at once and kept once they're done
  const change = (current, base, done) => {
    current.base = base;
    current.def = read(current) ?? current.def;
    panel.show();
    if (!done) return;
    keep(current);
    commit();
  };
  // And to a multi-point one's points, with their colors
  const setPoints = (current, points) => {
    current.base = { ...current.base, points: baseOf({ kind: "points", points }).points };
    put(current, carrier(points));
    change(current, current.base, true);
  };
  const toGrain = (current, type) => {
    const { def, base } = current;
    put(current, paintFromPoints(def, type));
    if (!base.grain.on) return letGo(current);
    current.def = null;
    change(current, { kind: "grain", grain: base.grain }, true);
  };
  const toPoints = (node, list, index) => {
    const paint = paintsOf(node, list)[index];
    if (!gradient(paint)) return;
    const was = edits.get(keyOf(node, list, index));
    const points = pointsFrom(paint);
    begin(node, list, index, { kind: "points", points, blend: 50, grain: was?.base.grain ?? GRAIN(), w: node.width, h: node.height });
    commit();
    run();
  };

  // Every frame an edit's open: what the file says now, drawn if it's new.
  // Figma's canvas can only be read in the frame it's drawn in, after it's
  // drawn, so this waits for a resize observer's turn, which comes after
  // every animation frame callback
  const beat = element("div");
  beat.style.cssText = "position: fixed; left: 0; top: 0; width: 1px; height: 1px; visibility: hidden; pointer-events: none; contain: strict";
  const beats = new ResizeObserver(() => beat.isConnected && frame());
  const tick = () => {
    if (!edits.size) {
      beats.disconnect();
      beat.remove();
      return;
    }
    requestAnimationFrame(tick);
    if (!beat.isConnected) {
      document.body.append(beat);
      beats.observe(beat);
    }
    beat.style.width = beat.style.width === "1px" ? "2px" : "1px";
  };
  const frame = () => {
    look();
    for (const current of [...edits.values()]) {
      try {
        const { node, state } = current;
        if (node.removed) {
          dispose(current);
          continue;
        }
        if (state !== "shown" && !dragging) {
          const raw = node.getSharedPluginData(PLUGIN, OPEN);
          if (raw !== current.raw) {
            // Undone, redone or changed by someone else
            const data = openOn(node);
            if (!data || keyOf(node, data.list, data.index) !== current.key) {
              dispose(current);
              continue;
            }
            Object.assign(current, { base: data.def, hash: data.hash, was: data.was, raw });
          }
          const paint = paintsOf(node, current.list)[current.index];
          if (!gradient(paint)) {
            // Made something else in the picker, or removed
            node.setSharedPluginData(PLUGIN, OPEN, "");
            dispose(current);
            continue;
          }
          if (current.base.kind === "points" && paint.type !== LINEAR) {
            toGrain(current, paint.type);
            continue;
          }
        }
        if (state !== "shown") current.def = read(current) ?? current.def;
        current.over.draw();
        if (edit === current) panel.show();
      } catch {}
    }
  };

  // ---------- Over the canvas ----------

  let canvasNow = null;
  const figmaCanvas = () => {
    if (canvasNow?.isConnected && canvasNow.clientWidth > 200) return canvasNow;
    let area = 0;
    canvasNow = null;
    for (const canvas of document.querySelectorAll("canvas")) {
      if (canvas.closest(OURS)) continue;
      const { width, height } = canvas.getBoundingClientRect();
      if (width * height > area) [canvasNow, area] = [canvas, width * height];
    }
    return canvasNow;
  };
  // The last frame Figma drew. One it didn't draw in reads as clear, which
  // leaves this as it was
  const seen = document.createElement("canvas");
  const seenContext = seen.getContext("2d");
  const look = () => {
    const canvas = figmaCanvas();
    if (!canvas?.width) return;
    if (seen.width !== canvas.width || seen.height !== canvas.height) Object.assign(seen, { width: canvas.width, height: canvas.height });
    seenContext.drawImage(canvas, 0, 0);
  };
  // Figma's canvas can change with nothing of the layer's new, as when a
  // guide shows, mostly while there's input
  let inputAt = -1e9;
  for (const type of ["pointermove", "pointerdown", "pointerup", "keydown", "keyup", "wheel"]) addEventListener(type, () => (inputAt = performance.now()), { capture: true, passive: true });
  const solid = (paint) => paint?.type === "SOLID" && paint.visible !== false;
  const topOf = (node) => paintsOf(node, "fills").filter((paint) => paint.visible !== false).at(-1);
  const bounds = (node) => {
    try {
      return node.absoluteRenderBounds ?? null;
    } catch {
      return null;
    }
  };
  const covers = (a, b) => a.x <= b.x + 0.5 && a.y <= b.y + 0.5 && a.x + a.width >= b.x + b.width - 0.5 && a.y + a.height >= b.y + b.height - 0.5;
  const meets = (a, b) => a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;
  // What's round the layer: `cuts`, the boxes of layers over it, which show
  // through Ligma's drawing, `clips`, the frames it's clipped by, and
  // `under`, the color behind it, for a gradient that's partly clear, with
  // `flat` when there's nothing else there
  const surroundings = (node) => {
    const box = node.absoluteBoundingBox;
    const [cuts, clips] = [[], []];
    let under = null;
    let flat = true;
    let page = null;
    if (!box) return { cuts, clips, under, flat: false, page };
    const over = (layer) => {
      if (cuts.length >= 200 || layer.visible === false || layer.name === "Ligma loading") return;
      const b = bounds(layer);
      if (b && meets(b, box) && !covers(b, box)) cuts.push(b);
    };
    if ("children" in node) node.children.forEach(over);
    for (let child = node, parent = node.parent; parent && "children" in parent; child = parent, parent = parent.parent) {
      const at = parent.children.indexOf(child);
      parent.children.slice(at + 1).forEach(over);
      if (!under && at > 200) flat = false;
      for (let i = at - 1; !under && i >= Math.max(0, at - 200); i--) {
        const below = parent.children[i];
        const reach = below.visible !== false && bounds(below);
        if (reach && meets(reach, box)) flat &&= covers(reach, box) && !below.children?.length;
        const top = below.visible !== false && ["RECTANGLE", "FRAME"].includes(below.type) && topOf(below);
        const b = top && solid(top) && (top.opacity ?? 1) === 1 && bounds(below);
        if (b && covers(b, box)) under = top.color;
      }
      if (parent.type === "PAGE") {
        page = parent;
        const back = parent.backgrounds?.find(solid);
        if (!under && (back?.opacity ?? 1) < 1) flat = false;
        under ??= back?.color;
        break;
      }
      const top = topOf(parent);
      if (!under && top) flat &&= solid(top) && (top.opacity ?? 1) === 1;
      if (!under && solid(top)) under = top.color;
      if (parent.clipsContent && parent.absoluteBoundingBox) clips.push(parent.absoluteBoundingBox);
    }
    return { cuts, clips, under, flat: flat && !!under, page };
  };

  // Ligma's drawing over the layer, right after Figma's canvas in the page,
  // so its panels stay over it, with holes where Figma draws its handles.
  // Figma's canvas still gets every press but those on a multi-point's
  const overlay = (current) => {
    const { node } = current;
    const root = element("div");
    root.dataset.ligmaGradient = "handles";
    const live = root.appendChild(element("canvas"));
    const context = live.getContext("2d");
    const block = root.appendChild(element("div", { className: "block" }));
    const marks = [];
    let view = null;
    let drawn = "";
    let round = null;
    let shape = null;

    // From the layer's box, 0 to 1, to the screen, from the canvas's
    // corner, and back
    const toScreen = ({ x, y }) => {
      const { m, W, H } = view;
      return [m[0] * x * W + m[2] * y * H + m[4], m[1] * x * W + m[3] * y * H + m[5]];
    };
    const fromScreen = (sx, sy) => {
      const { m, W, H } = view;
      const [dx, dy] = [sx - m[4], sy - m[5]];
      const det = m[0] * m[3] - m[1] * m[2] || 1;
      return { x: (m[3] * dx - m[2] * dy) / det / W, y: (m[0] * dy - m[1] * dx) / det / H };
    };

    // Figma's handles, as it draws them: the line, a dot at each end, and
    // each stop in a box beside the line, or outside an angular one's ring
    const holes = (def) => {
      const path = new Path2D();
      const handles = handlesOf(def.paint);
      const [from, to, w] = [handles.from, handles.to, handles.w].map(toScreen);
      const linear = def.paint.type === LINEAR;
      const dot = ([x, y], r) => {
        path.moveTo(x + r, y);
        path.arc(x, y, r, 0, 7);
      };
      const box = ([x, y], [nx, ny]) => {
        const at = (n, t) => [x + nx * n - ny * t, y + ny * n + nx * t];
        [at(2, -3), at(2, 3), at(6, 3), at(6, 13), at(30, 13), at(30, -13), at(6, -13), at(6, -3)].forEach(([px, py], i) => (i ? path.lineTo(px, py) : path.moveTo(px, py)));
        path.closePath();
      };
      const length = Math.hypot(to[0] - from[0], to[1] - from[1]) || 1;
      // The other side in a flipped layer
      const side = (view.m[0] * view.m[3] - view.m[1] * view.m[2] < 0 ? -1 : 1) / length;
      const normal = [(to[1] - from[1]) * side, -(to[0] - from[0]) * side];
      [[from, 1.5], [to, 1.5], [to, -1.5], [from, -1.5]].forEach(([[x, y], k], i) => path[i ? "lineTo" : "moveTo"](x + normal[0] * k, y + normal[1] * k));
      path.closePath();
      dot(from, 5);
      dot(to, 5);
      if (!linear) dot(w, 5);
      let ring = null;
      if (def.paint.type === "GRADIENT_ANGULAR") {
        const [ux, uy, vx, vy] = [to[0] - from[0], to[1] - from[1], w[0] - from[0], w[1] - from[1]];
        const turn = Math.sign(ux * vy - uy * vx) || 1;
        ring = new Path2D();
        for (let i = 0; i <= 90; i++) {
          const a = (i / 90) * 2 * Math.PI;
          ring.lineTo(from[0] + ux * Math.cos(a) + vx * Math.sin(a), from[1] + uy * Math.cos(a) + vy * Math.sin(a));
        }
        for (const { position } of def.paint.gradientStops) {
          const a = position * 2 * Math.PI;
          const [tx, ty] = [(-ux * Math.sin(a) + vx * Math.cos(a)) * turn, (-uy * Math.sin(a) + vy * Math.cos(a)) * turn];
          const size = Math.hypot(tx, ty) || 1;
          box([from[0] + ux * Math.cos(a) + vx * Math.sin(a), from[1] + uy * Math.cos(a) + vy * Math.sin(a)], [ty / size, -tx / size]);
        }
      } else for (const { position } of def.paint.gradientStops) box([from[0] + (to[0] - from[0]) * position, from[1] + (to[1] - from[1]) * position], normal);
      return { path, ring };
    };

    // The layer's paints from the bottom up, those Ligma can draw
    const stack = () => {
      const { list, index, def } = current;
      const all = [];
      paintsOf(node, list).forEach((paint, i) => {
        const opacity = (paint.opacity ?? 1) * (node.opacity ?? 1);
        if (paint.visible === false || opacity === 0) return;
        if (i === index) all.push({ def, opacity, own: true });
        else if (paint.type === "SOLID") all.push({ color: paint.color, opacity });
        else if (gradient(paint)) all.push({ def: { kind: "grain", paint: strip(paint), w: def.w, h: def.h }, opacity });
        else {
          const made = defOf(node, paint);
          if (made) all.push({ def: made, opacity });
        }
      });
      const own = all.findIndex((each) => each.own);
      if (own < 0) return [];
      const colors = def.kind === "points" ? def.points : def.paint.gradientStops;
      return all[own].opacity === 1 && colors.every(({ color }) => (color.a ?? 1) === 1) ? all.slice(own) : [{ color: round.under ?? { r: 1, g: 1, b: 1 } }, ...all];
    };

    // The same as Figma draws it now, and whether that's all there is there
    const plainly = (paints) => {
      const { list, index, def } = current;
      const all = paintsOf(node, list);
      // Already an image, or removed
      if (!gradient(all[index])) return { plain: paints, sure: false };
      const own = strip(all[index]);
      const plain = paints.map((each) => (each.own ? { ...each, def: { kind: "grain", paint: own, w: def.w, h: def.h } } : each));
      const shown = paints[0].color ? all : all.slice(index);
      let sure = (!paints[0].color || round.flat) && !shown.some((paint) => paint.visible !== false && !(paint.type === "SOLID" || gradient(paint) || defOf(node, paint)));
      sure &&= !shown.some((paint) => paint.visible !== false && (paint.blendMode ?? "NORMAL") !== "NORMAL");
      sure &&= !node.effects?.some((effect) => effect.visible !== false && effect.type !== "DROP_SHADOW") && api()?.root.documentColorProfile !== "DISPLAY_P3";
      for (let each = node; sure && each && each.type !== "PAGE"; each = each.parent) sure = (each.opacity ?? 1) === 1 && ["NORMAL", "PASS_THROUGH", undefined].includes(each.blendMode);
      return { plain, sure };
    };

    let cutAt = 0;
    const draw = () => {
      const figma = api();
      const canvas = figmaCanvas();
      const { def } = current;
      if (!figma || !canvas || !def) return;
      if (root.previousElementSibling !== canvas) canvas.after(root);
      const now = performance.now();
      if (!round || now - round.at > 1000) {
        round = { at: now, ...surroundings(node) };
        shape = null;
      }
      const rect = canvas.getBoundingClientRect();
      const { x, y } = figma.viewport.bounds;
      const { zoom } = figma.viewport;
      const [[a, c, e], [b, d, f]] = node.absoluteTransform;
      const { width: W, height: H } = node;
      view = { rect, zoom, x, y, W, H, m: [a * zoom, b * zoom, c * zoom, d * zoom, (e - x) * zoom, (f - y) * zoom] };
      const ratio = devicePixelRatio;
      const grow = def.pad ?? 0;
      const corners = [[-grow / W, -grow / H], [1 + grow / W, -grow / H], [-grow / W, 1 + grow / H], [1 + grow / W, 1 + grow / H]].map(([x, y]) => toScreen({ x, y }));
      const x0 = Math.max(0, Math.floor(Math.min(...corners.map((p) => p[0])) * ratio));
      const y0 = Math.max(0, Math.floor(Math.min(...corners.map((p) => p[1])) * ratio));
      const width = Math.min(Math.ceil(rect.width * ratio), Math.ceil(Math.max(...corners.map((p) => p[0])) * ratio)) - x0;
      const height = Math.min(Math.ceil(rect.height * ratio), Math.ceil(Math.max(...corners.map((p) => p[1])) * ratio)) - y0;
      const paints = stack();
      live.hidden = width < 1 || height < 1 || !paints.length || round.page?.id !== figma.currentPage.id;
      const key = JSON.stringify([rect.left, rect.top, rect.width, rect.height, view.m, W, H, paints, round.cuts, round.clips, current.state === "open", current.list]);
      if (key !== drawn || now - inputAt < 600 || now - cutAt > 200) {
        drawn = key;
        cutAt = now;
        Object.assign(root.style, { left: `${rect.left}px`, top: `${rect.top}px`, width: `${rect.width}px`, height: `${rect.height}px` });
        placeMarks();
        if (!live.hidden) {
          // A pixel of the drawing to the layer's box
          const [o, px, py] = [fromScreen(x0 / ratio, y0 / ratio), fromScreen((x0 + 1) / ratio, y0 / ratio), fromScreen(x0 / ratio, (y0 + 1) / ratio)];
          const u = [px.x - o.x, py.x - o.x, o.x];
          const v = [px.y - o.y, py.y - o.y, o.y];
          const painted = paintAll(paints, width, height, u, v, Math.hypot(u[0], u[1]));
          if (live.width !== width || live.height !== height) Object.assign(live, { width, height });
          Object.assign(live.style, { left: `${x0 / ratio}px`, top: `${y0 / ratio}px`, width: `${width / ratio}px`, height: `${height / ratio}px` });
          context.setTransform(1, 0, 0, 1, 0, 0);
          context.globalCompositeOperation = "source-over";
          context.clearRect(0, 0, width, height);
          context.save();
          const screen = () => context.setTransform(ratio, 0, 0, ratio, -x0, -y0);
          const boxPath = (boxes) => {
            const path = new Path2D();
            for (const box of boxes) path.rect((box.x - x) * zoom, (box.y - y) * zoom, box.width * zoom, box.height * zoom);
            return path;
          };
          screen();
          for (const box of round.clips) context.clip(boxPath([box]));
          if (!shape) {
            shape = { path: new Path2D(), rule: "nonzero" };
            const outline = (name) => {
              let parts = [];
              try {
                parts = node[name] ?? [];
              } catch {}
              const path = new Path2D();
              for (const { data } of parts) path.addPath(new Path2D(data));
              return parts.length ? { path, rule: parts.some((part) => part.windingRule === "EVENODD") ? "evenodd" : "nonzero" } : null;
            };
            const inner = outline("fillGeometry");
            if (current.list === "strokes") {
              // Figma gives an inside or outside stroke at twice its width, on
              // both sides of the edge
              shape = { ...(outline("strokeGeometry") ?? shape), side: inner && node.strokeAlign !== "CENTER" ? node.strokeAlign : null, inner };
            } else if (inner) shape = inner;
            else shape.path.rect(0, 0, W, H);
          }
          context.transform(...view.m);
          if (shape.side === "INSIDE") context.clip(shape.inner.path, shape.inner.rule);
          if (shape.side === "OUTSIDE") {
            const outside = new Path2D();
            outside.rect(-1e5, -1e5, 2e5 + W, 2e5 + H);
            outside.addPath(shape.inner.path);
            context.clip(outside, "evenodd");
          }
          context.fill(shape.path, shape.rule);
          // Half a pixel past the edge where it's partly clear, so Figma's
          // smooth one doesn't show round it
          if (paints[0].color) {
            context.lineWidth = 1 / (Math.hypot(view.m[0], view.m[1]) * ratio);
            context.stroke(shape.path);
          }
          context.setTransform(1, 0, 0, 1, 0, 0);
          context.globalCompositeOperation = "source-in";
          context.drawImage(painted, 0, 0);
          const hush = def.kind === "points" && current.state === "open" ? [block.offsetLeft * ratio - x0, block.offsetTop * ratio - y0, (block.offsetLeft + block.offsetWidth) * ratio - x0, (block.offsetTop + block.offsetHeight) * ratio - y0] : [0, 0, 0, 0];
          const { plain, sure } = plainly(paints);
          const cut = cutAll(plain, width, height, u, v, { seen, mask: live, origin: [x0, y0], whole: [rect.width * ratio, rect.height * ratio], hush, sure });
          context.globalCompositeOperation = "destination-out";
          context.drawImage(cut, 0, 0);
          screen();
          context.globalCompositeOperation = "destination-out";
          context.fill(boxPath(round.cuts));
          if (def.kind === "grain" && current.state === "open") {
            const { path, ring } = holes(def);
            context.fill(path);
            context.lineWidth = 3;
            if (ring) context.stroke(ring);
          }
          context.restore();
        }
      }
    };

    // A multi-point one's points, dragged on the canvas as in the pad
    const placeMarks = () => {
      const { def } = current;
      const points = def.kind === "points" && current.state === "open" ? def.points : [];
      block.hidden = !points.length;
      if (points.length) {
        const [p, q] = [toScreen({ x: CARRIER[0], y: 0.5 }), toScreen({ x: CARRIER[1], y: 0.5 })];
        Object.assign(block.style, { left: `${Math.min(p[0], q[0]) - 32}px`, top: `${Math.min(p[1], q[1]) - 32}px`, width: `${Math.abs(p[0] - q[0]) + 64}px`, height: `${Math.abs(p[1] - q[1]) + 64}px` });
      }
      fitMarks(marks, root, points.length, (event) => {
        const p = fromScreen(event.clientX - view.rect.left, event.clientY - view.rect.top);
        return [p.x, p.y];
      });
      points.forEach((point, i) => {
        const [x, y] = toScreen(point);
        Object.assign(marks[i].style, { left: `${x}px`, top: `${y}px`, background: css(point.color) });
      });
    };
    return {
      root,
      marks,
      draw: () => {
        try {
          draw();
        } catch (error) {
          if (!overlay.warned) console.warn("Ligma gradients:", error);
          overlay.warned = true;
          live.hidden = true;
        }
      },
    };
  };

  // ---------- A multi-point's points ----------

  let picked = 0;
  // Figma's row for it is picked too, which its color picker follows
  const pick = (i) => {
    picked = i;
    press(stopRows()[i]);
    panel.show();
  };
  const movePoint = (i, [x, y], done = false) => {
    const { base, def } = edit;
    const pos = def.points[i]?.pos;
    change(edit, { ...base, points: base.points.map((point) => (point.pos === pos ? { ...point, x: clamp(x, 0, 1), y: clamp(y, 0, 1) } : point)) }, done);
  };
  const removePoint = () => {
    if (edit.def.points.length > 2) setPoints(edit, edit.def.points.filter((_, i) => i !== picked));
  };
  const pointKeys = (event) => {
    if (!edit || edit.def.kind !== "points") return false;
    if (event.key === "Delete" || event.key === "Backspace") {
      removePoint();
      return true;
    }
    const by = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[event.key];
    const point = edit.def.points[picked];
    if (!by || !point) return false;
    const k = event.shiftKey ? 10 : 1;
    movePoint(picked, [point.x + (by[0] * k) / edit.def.w, point.y + (by[1] * k) / edit.def.h], true);
    return true;
  };
  // A press on a point picks it and drags it, and a second one opens
  // Figma's color picker for its color
  let lastPress = { i: -1, at: 0 };
  const grab = (event, i, toPoint) => {
    const twice = lastPress.i === i && performance.now() - lastPress.at < 400;
    lastPress = { i: twice ? -1 : i, at: performance.now() };
    if (picked !== i || pickedRow() !== i) pick(i);
    const [x, y] = [event.clientX, event.clientY];
    let away = false;
    drag(
      event,
      (event) => {
        if (!away && Math.hypot(event.clientX - x, event.clientY - y) < 2) return;
        away = true;
        movePoint(i, toPoint(event));
      },
      () => {
        if (away) movePoint(i, [edit.def.points[i].x, edit.def.points[i].y], true);
        else if (twice) openColor(i);
      },
    );
  };
  const fitMarks = (marks, parent, count, toPoint) => {
    while (marks.length < count) {
      const mark = parent.appendChild(element("div", { className: "pt", tabIndex: -1 }));
      mark.press = (event) => {
        mark.focus({ preventScroll: true });
        grab(event, marks.indexOf(mark), toPoint);
      };
      mark.key = pointKeys;
      marks.push(mark);
    }
    while (marks.length > count) marks.pop().remove();
    marks.forEach((mark, i) => mark.classList.toggle("on", i === picked));
  };

  // ---------- In Figma's gradient editor ----------

  // What Ligma adds to it: grain under the stops, and for a multi-point
  // gradient the pad of its points in place of the ramp. `at` is the paint
  // its picker's open for
  const panel = (() => {
    let at = null;
    let shown = "";
    const get = () => edit?.base.grain ?? GRAIN();
    const set = (grain, done) => edit && change(edit, { ...edit.base, grain }, done);
    const toggle = element("button", { type: "button", className: "switch" });
    toggle.setAttribute("role", "switch");
    toggle.setAttribute("aria-label", "Grain");
    toggle.addEventListener("click", () => {
      if (!edit) {
        const paint = at && paintsOf(at.node, at.list)[at.index];
        if (!gradient(paint)) return;
        edit = begin(at.node, at.list, at.index, { kind: "grain", paint: strip(paint), grain: { ...GRAIN(), on: true }, w: at.node.width, h: at.node.height });
        commit();
      } else if (edit.base.kind === "grain") letGo(edit);
      else set({ ...get(), on: !get().on }, true);
      show();
    });
    const amount = slider("Amount", { min: 0, max: 100, unit: "%", def: 100 }, () => get().amount, (value, done) => set({ ...get(), amount: value }, done));
    const size = slider("Size", { min: 0.1, max: 4, step: 0.05, unit: "px", def: 0.25 }, () => get().size, (value, done) => set({ ...get(), size: value }, done));
    const shuffle = element("button", { type: "button", className: "icon", title: "Shuffle grain", innerHTML: SHUFFLE });
    shuffle.setAttribute("aria-label", "Shuffle grain");
    shuffle.addEventListener("click", () => set({ ...get(), seed: (Math.random() * 2 ** 31) | 0 }, true));
    const blend = slider("Blend", { min: 0, max: 100, def: 50 }, () => edit?.base.blend ?? 50, (value, done) => edit && change(edit, { ...edit.base, blend: value }, done));
    const title = element("span", { className: "title" }, "Grain", element("span", { className: "tag", textContent: "Ligma" }));
    const section = element("div", {}, blend, element("div", { className: "head" }, title, element("div", { className: "end" }, shuffle, toggle)), amount, size);
    section.dataset.ligmaGradient = "section";

    const pad = element("div", { className: "pad", tabIndex: 0 });
    pad.setAttribute("aria-label", "Gradient points");
    const preview = pad.appendChild(element("canvas"));
    const dots = [];
    const padAt = (event) => {
      const box = pad.getBoundingClientRect();
      return [clamp((event.clientX - box.left) / box.width, 0, 1), clamp((event.clientY - box.top) / box.height, 0, 1)];
    };
    pad.press = (event) => {
      if (!edit) return;
      pad.focus({ preventScroll: true });
      const [x, y] = padAt(event);
      const { def } = edit;
      const i = def.points.length;
      if (i >= MOST) return;
      setPoints(edit, [...def.points, { x, y, color: pointColorAt(def, x, y) }]);
      picked = i;
      show();
      // Its row's there once Figma's shown the new stop
      setTimeout(() => stopRows().length > i && press(stopRows()[i]), 120);
      drag(event, (event) => movePoint(i, padAt(event)), (moved) => moved && movePoint(i, [edit.def.points[i].x, edit.def.points[i].y], true));
    };
    pad.key = pointKeys;
    const padBox = element("div", {}, pad, element("div", { className: "note", textContent: "Double-click a point for its color" }));
    padBox.dataset.ligmaGradient = "pad";

    const show = () => {
      const on = !!edit && get().on;
      const def = edit?.def;
      const points = def?.kind === "points" ? def.points : null;
      if (points && !dragging) {
        const row = pickedRow();
        if (stopRows().length === points.length) picked = row;
      }
      const key = JSON.stringify([!!edit, edit?.base, def, picked, padBox.isConnected]);
      if (key === shown) return;
      shown = key;
      toggle.setAttribute("aria-checked", String(on));
      shuffle.hidden = amount.hidden = size.hidden = !on;
      blend.hidden = !points;
      if (on) [amount, size].forEach((row) => row.show());
      edit?.over.marks.forEach((mark, i) => mark.classList.toggle("on", i === picked));
      if (!points) return;
      blend.show();
      const width = 208;
      const height = clamp(Math.round((width * def.h) / Math.max(1, def.w)), 64, 200);
      pad.style.height = `${height}px`;
      const [pw, ph] = [Math.round(width * devicePixelRatio), Math.round(height * devicePixelRatio)];
      if (preview.width !== pw || preview.height !== ph) Object.assign(preview, { width: pw, height: ph });
      const context = preview.getContext("2d");
      context.clearRect(0, 0, pw, ph);
      try {
        context.drawImage(paintAll([{ def }], pw, ph, [1 / pw, 0, 0], [0, 1 / ph, 0], 1 / pw), 0, 0);
      } catch {}
      fitMarks(dots, pad, points.length, padAt);
      points.forEach((point, i) => Object.assign(dots[i].style, { left: `${point.x * 100}%`, top: `${point.y * 100}%`, background: css(point.color) }));
    };
    // Into the picker, `next` its paint, or out of it
    const mount = (picker, next) => {
      at = next;
      const root = next && picker?.querySelector(EDITOR);
      const points = !!root && edit?.base.kind === "points";
      for (const old of document.querySelectorAll(POINTS)) if (old !== root || !points) delete old.dataset.ligmaGradientPoints;
      if (!root) {
        section.remove();
        padBox.remove();
        return;
      }
      if (root.nextElementSibling !== section) root.after(section);
      if (points) {
        root.dataset.ligmaGradientPoints = "";
        const row = root.querySelector('[class*="gradient_editor--gradientSettingsRow"]');
        if (row && row.nextElementSibling !== padBox) row.after(padBox);
      } else padBox.remove();
      show();
    };
    return { mount, show };
  })();

  // ---------- Multi-point in Figma's gradient type menu ----------

  const TYPES = ["Linear", "Radial", "Angular", "Diamond"];
  const decorateMenu = () => {
    const content = document.querySelector('[data-testid="select-dropdown-content"]');
    if (!content || content.querySelector('[data-ligma-gradient="option"]')) return;
    const options = [...content.querySelectorAll('[role="option"]')];
    if (options.length !== TYPES.length || !options.every((option, i) => option.getAttribute("aria-label") === TYPES[i])) return;
    const figma = api();
    const node = figma?.currentPage.selection.length === 1 ? figma.currentPage.selection[0] : null;
    const at = node && openPaint(node);
    if (!at || !gradient(paintsOf(node, at.list)[at.index])) return;
    const last = options[options.length - 1];
    const top = Number.parseFloat(last.style.top) || 80;
    const height = Number.parseFloat(last.style.height) || 24;
    const separator = element("div");
    separator.dataset.ligmaGradient = "separator";
    separator.style.top = `${top + height + 4}px`;
    const option = last.cloneNode(true);
    option.removeAttribute("id");
    option.setAttribute("aria-label", "Multi-point");
    option.setAttribute("aria-selected", "false");
    option.dataset.ligmaGradient = "option";
    option.classList.forEach((name) => name.startsWith("select--optionFocused") && option.classList.remove(name));
    option.style.top = `${top + height + 9}px`;
    // Picked, for a multi-point one, which is linear to Figma. Linear then
    // makes it one
    const points = edit?.base.kind === "points";
    const check = option.querySelector('[class*="select--check"]');
    const linear = options[0].querySelector('[class*="select--check"]');
    if (check) check.innerHTML = points && linear ? linear.innerHTML : "";
    const leave = () => content.closest('[role="menu"]')?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", code: "Escape", keyCode: 27, bubbles: true }));
    if (points) {
      if (linear) linear.style.visibility = "hidden";
      options[0].dataset.ligmaGradient = "linear";
      options[0].press = (event) => {
        event.preventDefault();
        leave();
        toGrain(edit, LINEAR);
        run();
      };
    }
    const text = option.querySelector('[class*="select--optionText"]') ?? option;
    text.textContent = "Multi-point";
    option.press = (event) => {
      event.preventDefault();
      // Escape closes Figma's menu, not the picker, while the menu has focus
      leave();
      if (!points) toPoints(node, at.list, at.index);
    };
    content.append(separator, option);
    const grow = height + 9;
    for (const box of [content]) {
      const h = Number.parseFloat(box.style.height);
      if (Number.isFinite(h)) box.style.height = `${h + grow}px`;
      const m = Number.parseFloat(box.style.minHeight);
      if (Number.isFinite(m)) box.style.minHeight = `${m + grow}px`;
    }
  };

  // ---------- The fill rows ----------

  // Rows of Ligma's gradients name them, not Image
  const NAMES = { GRADIENT_LINEAR: "Linear", GRADIENT_RADIAL: "Radial", GRADIENT_ANGULAR: "Angular", GRADIENT_DIAMOND: "Diamond" };
  const labelRows = (figma) => {
    const node = figma && figma.currentPage.selection.length === 1 ? figma.currentPage.selection[0] : null;
    const ids = sectionsOf();
    const open = node && openOn(node);
    for (const row of document.querySelectorAll(ROW)) {
      const label = row.querySelector('[class*="paint_panels--typeContainer"]');
      if (!label) continue;
      let text = "";
      const match = node && KEY_PATTERN.exec(row.dataset.onboardingKey ?? "");
      if (match) {
        const list = ids.indexOf(match[1]) > 0 ? "strokes" : "fills";
        const paint = paintsOf(node, list)[Number(match[2])];
        const now = open && open.list === list && open.index === Number(match[2]) && gradient(paint) ? open.def : null;
        const def = now ?? defOf(node, paint);
        if (def?.kind === "points") text = "Multi-point";
        else if (def?.kind === "grain") text = `${NAMES[now ? paint.type : def.paint?.type] ?? "Gradient"} grain`;
      }
      if (text) {
        if (label.dataset.ligmaGradientLabel !== text) label.dataset.ligmaGradientLabel = text;
      } else if (label.dataset.ligmaGradientLabel) delete label.dataset.ligmaGradientLabel;
    }
  };

  // ---------- Keeping up with the picker ----------

  // Undo can land in the middle of an edit whose picker's closed. It's
  // shown as it was there, not made an image again, which would be a new
  // step and lose what can be redone
  let undoAt = -1e9;
  const undoing = () => performance.now() - undoAt < 1500;
  const OPENING = 1200;
  const single = (figma) => (figma?.currentPage.selection.length === 1 ? figma.currentPage.selection[0] : null);

  const decorate = () => {
    const figma = state.on ? api() : null;
    const picker = document.querySelector(PICKER);
    const node = single(figma);
    if (node && !style.isConnected) document.head.append(style);
    labelRows(figma);
    const at = picker && node ? openPaint(node) : null;
    let current = null;
    if (at) {
      decorateMenu();
      const paint = paintsOf(node, at.list)[at.index];
      const def = defOf(node, paint);
      const key = keyOf(node, at.list, at.index);
      current = edits.get(key) ?? null;
      if (current?.state === "shown") current = null;
      if (!current && def && !undoing() && !failed.has(paint.imageHash)) current = begin(node, at.list, at.index, def, paint.imageHash);
      const data = !current && gradient(paint) && openOn(node);
      if (data && keyOf(node, data.list, data.index) === key) current = adopt(node, data, "open");
      if (current) current.state = "open";
      failed.delete(key);
      dropStrayLoaders(figma);
    }
    edit = current;
    panel.mount(picker, at && gradient(paintsOf(node, at.list)[at.index]) ? { node, ...at } : null);
    for (const each of [...edits.values()]) {
      if (each === current) continue;
      if (each.state === "open" && !figma) close(each);
      else if (each.state === "open" && performance.now() - each.openedAt > OPENING) undoing() && each.node === node ? (each.state = "passive") : close(each);
      else if (each.state === "passive" && each.node !== node) close(each);
    }
    if (!at && node && !picker) {
      tidy(node);
      const data = openOn(node);
      const key = data && keyOf(node, data.list, data.index);
      // Someone else may still have its picker open
      const theirs = data && data.session !== SESSION && Date.now() - data.at < 120_000;
      if (data && !edits.has(key) && !failed.has(key) && !theirs) {
        const left = adopt(node, data, "passive");
        if (left && !undoing()) close(left);
      }
    }
  };

  // Presses, keys and drags in Ligma's own controls go to them alone, ahead
  // of Figma, which would otherwise drag the picker by them, nudge the
  // selection with arrows or close the picker on Escape. Registered before
  // Figma's page code, so first
  const inside = (event) => event.target instanceof Element && !!event.target.closest(OURS);
  const only = (event) => event.stopImmediatePropagation();
  // A stop above the ramp opens its color when it's clicked, not dragged
  let stopPress = null;
  const stopIndex = (stop) => {
    const { x } = stop.getBoundingClientRect();
    return [...document.querySelectorAll(`${PICKER} [class*="gradient_control--stopNewUI"]`)].filter((each) => each !== stop && each.getClientRects().length && each.getBoundingClientRect().x < x).length;
  };
  addEventListener(
    "pointerdown",
    (event) => {
      if (!(event.target instanceof Element)) return;
      if (!inside(event)) {
        if (event.button !== 0 || !event.isTrusted) return;
        const stop = edit?.base.kind === "grain" && event.target.closest(`${PICKER} [class*="gradient_control--stopNewUI"]`);
        stopPress = stop ? { x: event.clientX, y: event.clientY, i: stopIndex(stop) } : null;
        // The row of one of Ligma's: its gradient's put in before Figma
        // opens the picker, so that opens on its gradient editor
        const row = event.target.closest(`${ROW} button`)?.closest(ROW);
        const match = row && state.on && KEY_PATTERN.exec(row.dataset.onboardingKey ?? "");
        const node = match && single(api());
        if (!node) return;
        const [list, index] = [sectionsOf().indexOf(match[1]) > 0 ? "strokes" : "fills", Number(match[2])];
        const paint = paintsOf(node, list)[index];
        const def = defOf(node, paint);
        if (!def || edits.has(keyOf(node, list, index))) return;
        try {
          begin(node, list, index, def, paint.imageHash).openedAt = performance.now();
          setTimeout(run, OPENING + 50);
        } catch {}
        return;
      }
      if (event.button === 0) {
        for (let node = event.target; node instanceof Element; node = node.parentElement) {
          if (node.press) {
            node.press(event);
            break;
          }
          if (node.matches(OURS)) break;
        }
      }
      only(event);
    },
    true,
  );
  for (const type of ["mousedown", "mouseup", "pointerup", "pointercancel"]) {
    addEventListener(
      type,
      (event) => {
        if (type === "pointerup" && stopPress && event.isTrusted) {
          const { x, y, i } = stopPress;
          stopPress = null;
          // Once Figma's done with the click, which picks the stop
          if (Math.hypot(event.clientX - x, event.clientY - y) < 3) setTimeout(() => openColor(i), 60);
        }
        if (!dragging && !inside(event)) return;
        if (!event.isTrusted) return;
        if (type === "pointerup" || type === "pointercancel") dragging?.end();
        only(event);
      },
      true,
    );
  }
  // Clicks reach Ligma's buttons, but Figma never sees one on an entry of
  // its menu that Ligma added or took
  addEventListener("click", (event) => event.target instanceof Element && event.target.closest('[data-ligma-gradient="option"], [data-ligma-gradient="linear"]') && only(event), true);
  for (const type of ["pointermove", "mousemove"]) {
    addEventListener(
      type,
      (event) => {
        if (!dragging) return;
        if (type === "pointermove") dragging.move(event);
        only(event);
      },
      true,
    );
  }
  addEventListener(
    "keydown",
    (event) => {
      if ((event.ctrlKey || event.metaKey) && ["z", "y"].includes(event.key.toLowerCase())) {
        undoAt = performance.now();
        setTimeout(run, 100);
        return;
      }
      if (!inside(event)) return;
      const handled = event.target.key?.(event);
      if (handled) event.preventDefault();
      if (handled || event.key.startsWith("Arrow") || event.key === "Delete" || event.key === "Backspace" || event.target instanceof HTMLInputElement) only(event);
    },
    true,
  );

  // Figma's page changes all the time, so it's looked at once a frame at
  // most, and a few times a second with no picker open
  let queued = false;
  let lastRun = 0;
  const run = () => {
    queued = false;
    lastRun = performance.now();
    try {
      decorate();
    } catch {}
  };
  new MutationObserver((records) => {
    if (queued || records.every((record) => record.target.closest?.(OURS))) return;
    queued = true;
    const wait = document.querySelector(PICKER) || edits.size ? 0 : lastRun + 100 - performance.now();
    if (wait > 0) setTimeout(() => requestAnimationFrame(run), wait);
    else requestAnimationFrame(run);
  }).observe(document, { childList: true, subtree: true, attributes: true, attributeFilter: ["class"] });

  window.__ligmaGradients = {
    // For Ligma adjustments (color_adjustments.js): images Ligma made as
    // gradients aren't photos to adjust
    owns: (node, paint) => state.on && !!defOf(node, paint),
    set: (next) => {
      try {
        localStorage.setItem(KEY, JSON.stringify(next));
      } catch {}
      state = next;
      decorate();
    },
  };
  const sync = () => {
    try {
      const stored = JSON.parse(localStorage.getItem(KEY));
      if (stored?.rev > state.rev) {
        state = stored;
        decorate();
      }
    } catch {}
  };
  addEventListener("storage", (event) => event.key === KEY && sync());
  document.addEventListener("visibilitychange", () => document.visibilityState === "visible" && sync());
})()
