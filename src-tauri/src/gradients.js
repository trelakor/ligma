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
  // when it was made
  const PLUGIN = "ligma";
  const DATA = "gradient";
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
  const PREVIEW = 1024;
  const sizeFor = (def, maxSide = 0) => {
    const { w, h } = def;
    const grain = def.grain?.on ? grainOf(def.grain) : null;
    const want = grain ? clamp(1 / Math.max(0.05, grain.size), 2, 4) : 2;
    let scale = Math.min(want, Math.sqrt(PIXELS / Math.max(1, w * h)), SIDE / Math.max(1, w, h));
    if (maxSide) scale = Math.min(scale, maxSide / Math.max(1, w, h));
    return [Math.max(1, Math.round(w * scale)), Math.max(1, Math.round(h * scale))];
  };

  // The same number for the same cell and seed, every time, 0 to 1
  const noise = (x, y, seed) => {
    let h = Math.imul(x | 0, 0x27d4eb2d) ^ Math.imul(y | 0, 0x165667b1) ^ seed;
    h = Math.imul(h ^ (h >>> 15), 0x85ebca6b);
    h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35);
    return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
  };

  // Where a point of the layer's box, 0 to 1, falls along a gradient, 0 to
  // 1, as Figma draws each type
  const along = (paint) => {
    const [[a, c, e], [b, d, f]] = paint.gradientTransform;
    const type = paint.type;
    return (u, v) => {
      const gx = a * u + c * v + e;
      const gy = b * u + d * v + f;
      const t =
        type === "GRADIENT_LINEAR"
          ? gx
          : type === "GRADIENT_ANGULAR"
            ? (Math.atan2(gy - 0.5, gx - 0.5) / (2 * Math.PI) + 1) % 1
            : type === "GRADIENT_DIAMOND"
              ? 2 * (Math.abs(gx - 0.5) + Math.abs(gy - 0.5))
              : 2 * Math.hypot(gx - 0.5, gy - 0.5);
      return clamp(t, 0, 1);
    };
  };

  // Each kind as `(u, v, out)`, the smooth color at a point into `out`, and
  // `(u, v, roll, out)`, the color a grain there takes: one of the colors
  // around it, the nearer ones more often, so they thin out into each
  // other rather than blur
  const samplerOf = (def) => {
    if (def.kind === "points") {
      const points = def.points.map(({ x, y, color }) => ({ x: x * def.w, y: y * def.h, c: [color.r, color.g, color.b, color.a ?? 1] }));
      const power = 1 + ((100 - clamp(def.blend ?? 50, 0, 100)) / 100) * 5;
      const weights = new Float64Array(points.length);
      const weigh = (u, v) => {
        const px = u * def.w;
        const py = v * def.h;
        let sum = 0;
        for (let i = 0; i < points.length; i++) {
          const d2 = (points[i].x - px) ** 2 + (points[i].y - py) ** 2;
          weights[i] = 1 / Math.pow(d2 + 1e-6, power / 2);
          sum += weights[i];
        }
        return sum;
      };
      return {
        smooth: (u, v, out) => {
          const sum = weigh(u, v);
          out[0] = out[1] = out[2] = out[3] = 0;
          for (let i = 0; i < points.length; i++) {
            const k = weights[i] / sum;
            for (let j = 0; j < 4; j++) out[j] += points[i].c[j] * k;
          }
        },
        grain: (u, v, roll, out) => {
          let left = roll * weigh(u, v);
          let i = 0;
          while (i < points.length - 1 && left >= weights[i]) left -= weights[i++];
          for (let j = 0; j < 4; j++) out[j] = points[i].c[j];
        },
      };
    }
    const stops = def.paint.gradientStops.map(({ position, color }) => ({ at: position, c: [color.r, color.g, color.b, color.a ?? 1] })).sort((p, q) => p.at - q.at);
    const at = along(def.paint);
    const span = (t) => {
      let k = 0;
      while (k < stops.length - 1 && stops[k + 1].at < t) k++;
      const [s0, s1] = [stops[k], stops[Math.min(stops.length - 1, k + 1)]];
      return [s0, s1, s1.at > s0.at ? clamp((t - s0.at) / (s1.at - s0.at), 0, 1) : 0];
    };
    return {
      smooth: (u, v, out) => {
        const [s0, s1, w] = span(at(u, v));
        for (let j = 0; j < 4; j++) out[j] = s0.c[j] + (s1.c[j] - s0.c[j]) * w;
      },
      grain: (u, v, roll, out) => {
        const [s0, s1, w] = span(at(u, v));
        const c = roll < w ? s1.c : s0.c;
        for (let j = 0; j < 4; j++) out[j] = c[j];
      },
    };
  };

  // `def` drawn `width` by `height` pixels, RGBA. Grains are square cells
  // `grain.size` points across in the layer's own units, so they stay the
  // same at any image size, each one color throughout
  const draw = (def, width, height) => {
    const data = new Uint8ClampedArray(width * height * 4);
    const sampler = samplerOf(def);
    const grain = def.grain?.on ? grainOf(def.grain) : null;
    const amount = grain ? clamp(grain.amount, 0, 100) / 100 : 0;
    const cell = grain ? Math.max(0.05, grain.size) : 1;
    const cellsX = def.w / cell;
    const cellsY = def.h / cell;
    const smooth = [0, 0, 0, 0];
    const picked = [0, 0, 0, 0];
    let o = 0;
    for (let y = 0; y < height; y++) {
      const v = (y + 0.5) / height;
      const cy = Math.floor(v * cellsY);
      for (let x = 0; x < width; x++) {
        const u = (x + 0.5) / width;
        if (amount < 1) sampler.smooth(u, v, smooth);
        if (amount > 0) {
          const cx = Math.floor(u * cellsX);
          sampler.grain(Math.min(1, (cx + 0.5) / cellsX), Math.min(1, (cy + 0.5) / cellsY), noise(cx, cy, grain.seed), picked);
        }
        for (let j = 0; j < 4; j++) data[o + j] = 255 * (amount <= 0 ? smooth[j] : amount >= 1 ? picked[j] : smooth[j] + (picked[j] - smooth[j]) * amount);
        o += 4;
      }
    }
    return data;
  };
  const encode = async (def, maxSide) => {
    const [width, height] = sizeFor(def, maxSide);
    const canvas = new OffscreenCanvas(width, height);
    canvas.getContext("2d").putImageData(new ImageData(draw(def, width, height), width, height), 0, 0);
    return new Uint8Array(await (await canvas.convertToBlob({ type: "image/png" })).arrayBuffer());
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
  const imagePaint = (hash, from) => ({ type: "IMAGE", imageHash: hash, scaleMode: "FILL", opacity: from?.opacity ?? 1, blendMode: from?.blendMode ?? "NORMAL", visible: from?.visible !== false });

  // A new image for `def`, loaded, its hash
  const make = async (figma, node, def, maxSide, loader) => {
    const hash = figma.createImage(await encode(def, maxSide)).hash;
    await loaded(loader, hash);
    return hash;
  };

  // ---------- Grainy gradients ----------

  // A grainy gradient is one image paint, changed only in Ligma's own
  // gradient editor in the picker, as Figma's can't change an image. Its
  // type, stops and handles are kept as a gradient paint (`def.paint`), so
  // switching grain off gives Figma's own gradient back as it was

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
  const ratioOf = ({ from, to, w }, W, H) => {
    const [ux, uy] = [(to.x - from.x) * W, (to.y - from.y) * H];
    const [vx, vy] = [(w.x - from.x) * W, (w.y - from.y) * H];
    return (ux * vy - uy * vx) / (ux * ux + uy * uy || 1) || 1;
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

  // Sized and colored as Figma's own gradient editor, measured from it, in
  // Figma's own color variables so both themes follow
  const S = OURS;
  const CHECKER = "repeating-conic-gradient(#d9d9d9 0 25%, #fff 0 50%) 0 0 / 8px 8px";
  const style = document.createElement("style");
  style.textContent = `
    ${S} { font-family: var(--font-family-default, Inter, sans-serif); font-size: 11px; line-height: 16px; letter-spacing: 0.005em; font-weight: 450; color: var(--color-text); -webkit-font-smoothing: antialiased; cursor: default; user-select: none; }
    ${S}[data-ligma-gradient="section"] { position: relative; padding: 0 0 8px; border-top: 1px solid var(--color-border); }
    ${S}[data-ligma-gradient="section"].editor { border-top: 0; padding-bottom: 0; }
    ${S}[data-ligma-gradient="section"].busy::before { content: ""; position: absolute; top: 0; left: 0; right: 0; height: 1px; background: linear-gradient(90deg, transparent, var(--color-bg-brand, #0d99ff), transparent) no-repeat; background-size: 40% 100%; animation: ligma-gradient-busy 900ms linear infinite; }
    @keyframes ligma-gradient-busy { from { background-position: -70% 0; } to { background-position: 170% 0; } }
    @media (prefers-reduced-motion: reduce) { ${S}[data-ligma-gradient="section"].busy::before { animation: none; background: var(--color-bg-brand, #0d99ff); } }
    [data-ligma-gradient-hidden] { display: none !important; }
    ${S} button { font: inherit; color: inherit; cursor: default; }
    ${S} input { font: inherit; color: inherit; }
    ${S} input::selection { background: var(--color-bg-selected-strong, #0d99ff66); }
    ${S} [hidden] { display: none !important; }
    ${S} :focus-visible { outline: 1px solid var(--color-border-selected, #0d99ff); outline-offset: -1px; }
    ${S} .icon { display: grid; place-items: center; flex: none; width: 24px; height: 24px; padding: 0; border: 0; border-radius: 5px; background: none; color: var(--color-icon); }
    ${S} .icon svg path { fill: currentColor; }
    ${S} .icon:hover { background: var(--color-bg-hover); }
    ${S} .icon[disabled] { opacity: 0.3; background: none; }
    ${S} .typerow { display: flex; align-items: center; height: 48px; padding: 0 8px 0 16px; }
    ${S} .select { display: flex; align-items: center; width: 96px; height: 24px; box-sizing: border-box; padding: 0 0 0 7px; border: 1px solid var(--color-border, #444); border-radius: 5px; background: var(--color-bg, #2c2c2c); text-align: left; }
    ${S} .select span { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    ${S} .select svg { flex: none; }
    ${S} .select svg path { fill: var(--color-icon); }
    ${S} .select:hover, ${S} .select[aria-expanded="true"] { border-color: var(--color-border-strong, #555); }
    ${S} .actions { display: flex; gap: 4px; margin-left: auto; }
    ${S} .gctl { position: relative; height: 56px; touch-action: none; outline: 0; }
    ${S} .ramp { position: absolute; left: 16px; top: 16px; width: 208px; height: 32px; border-radius: 5px; overflow: hidden; background: ${CHECKER}; }
    ${S} .ramp div { position: absolute; inset: 0; box-shadow: inset 0 0 0 1px rgb(0 0 0 / 0.1); border-radius: 5px; }
    ${S} .holder { position: absolute; top: 0; width: 24px; height: 30px; margin-left: -12px; }
    ${S} .holder .box { position: relative; width: 24px; height: 24px; border-radius: 5px; background: var(--color-bg-secondary, #383838); }
    ${S} .holder .box i { position: absolute; left: 5px; top: 5px; width: 14px; height: 14px; box-sizing: border-box; border: 1px solid rgb(255 255 255 / 0.1); border-radius: 2px; background: ${CHECKER}; overflow: hidden; }
    ${S} .holder .box i b { position: absolute; inset: 0; }
    ${S} .holder .arrow { position: absolute; left: 6px; top: 24px; width: 0; height: 0; border: 6px solid transparent; border-top-color: var(--color-bg-secondary, #383838); border-bottom: 0; }
    ${S} .holder.on { z-index: 1; }
    ${S} .holder.on .box { background: var(--color-bg-brand, #0c8ce9); }
    ${S} .holder.on .arrow { border-top-color: var(--color-bg-brand, #0c8ce9); }
    ${S} .gctl:focus-visible .holder.on .box { box-shadow: 0 0 0 1px var(--color-bg), 0 0 0 2px var(--color-border-selected, #0d99ff); }
    ${S} .head { display: flex; align-items: center; height: 32px; padding: 0 8px 0 16px; margin-bottom: 4px; }
    ${S} .head .title { flex: 1; font-weight: 550; white-space: nowrap; display: flex; align-items: center; gap: 8px; }
    ${S} .head .end { display: flex; align-items: center; gap: 4px; }
    ${S} .tag { padding: 0 4px; border-radius: 4px; box-shadow: inset 0 0 0 1px var(--color-border); color: var(--color-text-secondary); font-weight: 450; }
    ${S} .grain { border-top: 1px solid var(--color-border); margin-top: 8px; padding: 4px 0 8px; }
    ${S} .grain .head { height: 40px; margin: 0; }
    ${S} .srow { display: flex; align-items: center; gap: 8px; height: 32px; padding: 0 8px 0 16px; outline: 0; }
    ${S} .srow.on { background: var(--color-bg-selected, #394360); }
    ${S} .field { width: 48px; height: 24px; box-sizing: border-box; padding: 0 0 0 8px; border: 1px solid var(--color-bg-secondary, #383838); border-radius: 5px; outline: 0; background: var(--color-bg-secondary, #383838); font-variant-numeric: tabular-nums; text-align: left; }
    ${S} .field:hover { border-color: var(--color-border-strong, #555); }
    ${S} .field:focus { border-color: var(--color-border-selected, #0d99ff); }
    ${S} .combo { display: flex; align-items: center; width: 128px; height: 24px; box-sizing: border-box; border: 1px solid var(--color-bg-secondary, #383838); border-radius: 5px; background: var(--color-bg-secondary, #383838); }
    ${S} .combo.wide { width: 184px; }
    ${S} .combo:hover { border-color: var(--color-border-strong, #555); }
    ${S} .combo:focus-within { border-color: var(--color-border-selected, #0d99ff); }
    ${S} .combo input { min-width: 0; height: 22px; padding: 0; border: 0; outline: 0; background: none; font-variant-numeric: tabular-nums; }
    ${S} .combo .hex { flex: 1; padding-left: 4px; text-transform: uppercase; }
    ${S} .combo .alpha { flex: none; width: 25px; padding-left: 7px; box-sizing: content-box; border-left: 1px solid transparent; }
    ${S} .combo:focus-within .alpha { border-left-color: var(--color-border); }
    ${S} .combo .pct { flex: none; width: 16px; color: var(--color-text-secondary); }
    ${S} .chit { position: relative; flex: none; width: 16px; height: 16px; margin-left: 3px; padding: 0; border: 0; border-radius: 20%; background: ${CHECKER}; overflow: hidden; }
    ${S} .chit b { position: absolute; inset: 0; box-shadow: inset 0 0 0 1px rgb(0 0 0 / 0.1); border-radius: inherit; }
    ${S} .row { display: flex; align-items: center; gap: 8px; height: 32px; padding: 0 8px 0 16px; }
    ${S} .row .label { flex: none; width: 56px; color: var(--color-text-secondary); white-space: nowrap; }
    ${S} .row .label.scrub { align-self: stretch; display: flex; align-items: center; cursor: ew-resize; }
    html[data-ligma-gradient-scrub], html[data-ligma-gradient-scrub] * { cursor: ew-resize !important; }
    ${S} .track { position: relative; flex: 1; height: 24px; touch-action: none; outline: 0; }
    ${S} .track::before { content: ""; position: absolute; left: 0; right: 0; top: 10px; height: 4px; border-radius: 2px; background: var(--color-bg-secondary, #383838); }
    ${S} .track .fill { position: absolute; left: 0; top: 10px; height: 4px; border-radius: 2px; background: var(--color-icon-tertiary, #ffffff66); }
    ${S} .track .knob { position: absolute; top: 6px; width: 12px; height: 12px; margin-left: -6px; box-sizing: border-box; border-radius: 50%; background: #fff; box-shadow: 0 0 0 0.5px rgb(0 0 0 / 0.2), 0 1px 3px rgb(0 0 0 / 0.35); }
    ${S} .track:focus-visible .knob { box-shadow: 0 0 0 2px var(--color-border-selected, #0d99ff); }
    ${S} .switch { position: relative; flex: none; width: 24px; height: 14px; padding: 0; border: 0; border-radius: 7px; background: var(--color-bg-tertiary, #ffffff33); }
    ${S} .switch::after { content: ""; position: absolute; top: 2px; left: 2px; width: 10px; height: 10px; border-radius: 5px; background: #fff; transition: transform 120ms; }
    ${S} .switch[aria-checked="true"] { background: var(--color-bg-brand, #0d99ff); }
    ${S} .switch[aria-checked="true"]::after { transform: translateX(10px); }
    ${S} .pad { position: relative; margin: 0 16px 4px; border-radius: 5px; box-shadow: inset 0 0 0 1px var(--color-border); touch-action: none; outline: 0; background: ${CHECKER}; }
    ${S} .pad:focus-visible { box-shadow: 0 0 0 1px var(--color-border-selected, #0d99ff); }
    ${S} .pad canvas { display: block; width: 100%; height: 100%; border-radius: 5px; }
    ${S} .note { margin: 0 16px 4px; color: var(--color-text-secondary); }
    ${S} .pt, [data-ligma-gradient="handles"] .pt { position: absolute; width: 14px; height: 14px; margin: -7px 0 0 -7px; box-sizing: border-box; border: 2px solid #fff; border-radius: 50%; box-shadow: 0 0 0 1px rgb(0 0 0 / 0.3), 0 1px 3px rgb(0 0 0 / 0.35); touch-action: none; }
    ${S} .pt.on, [data-ligma-gradient="handles"] .pt.on { box-shadow: 0 0 0 2px var(--color-border-selected, #0d99ff), 0 1px 3px rgb(0 0 0 / 0.35); }
    [data-ligma-gradient="handles"] { position: fixed; overflow: hidden; pointer-events: none; }
    [data-ligma-gradient="handles"] > * { pointer-events: auto; }
    [data-ligma-gradient="handles"] canvas.preview { position: absolute; left: 0; top: 0; transform-origin: 0 0; pointer-events: none; }
    [data-ligma-gradient="handles"] svg { position: absolute; inset: 0; width: 100%; height: 100%; overflow: visible; pointer-events: none; }
    [data-ligma-gradient="handles"] svg .line { stroke: #fff; stroke-width: 1; filter: drop-shadow(0 0 1px rgb(0 0 0 / 0.5)); }
    [data-ligma-gradient="handles"] svg .hit { stroke: transparent; stroke-width: 10; pointer-events: stroke; }
    [data-ligma-gradient="handles"] .end { position: absolute; width: 8px; height: 8px; margin: -4px 0 0 -4px; border-radius: 50%; background: #fff; box-shadow: 0 0 0 1px rgb(0 0 0 / 0.25), 0 1px 2px rgb(0 0 0 / 0.3); touch-action: none; }
    [data-ligma-gradient="handles"] .end::before { content: ""; position: absolute; inset: -6px; border-radius: 50%; }
    [data-ligma-gradient="handles"] .end.on { box-shadow: 0 0 0 1.5px var(--color-border-selected, #0d99ff); }
    [data-ligma-gradient="handles"] .stop { position: absolute; width: 15px; height: 15px; margin: -7.5px 0 0 -7.5px; box-sizing: border-box; border: 2px solid #fff; border-radius: 2px; transform: rotate(45deg); box-shadow: 0 0 0 1px rgb(0 0 0 / 0.2), 0 1px 3px rgb(0 0 0 / 0.3); touch-action: none; }
    [data-ligma-gradient="handles"] .stop.on { box-shadow: 0 0 0 1.5px var(--color-border-selected, #0d99ff), 0 1px 3px rgb(0 0 0 / 0.3); }
    ${S}[data-ligma-gradient="menu"], ${S}[data-ligma-gradient="popover"] { position: fixed; z-index: 2147483000; }
    ${S}[data-ligma-gradient="menu"] { min-width: 112px; padding: 8px; border-radius: 13px; background: var(--color-bg-menu, #1e1e1e); color: var(--color-text-menu, #fff); box-shadow: var(--elevation-400-menu-panel, 0 2px 5px rgb(0 0 0 / 0.15), 0 10px 16px rgb(0 0 0 / 0.12)); }
    ${S}[data-ligma-gradient="menu"] .item { display: flex; align-items: center; gap: 4px; height: 24px; padding: 0 16px 0 4px; border-radius: 5px; white-space: nowrap; }
    ${S}[data-ligma-gradient="menu"] .item:hover { background: var(--color-bg-menu-selected, #0d99ff); }
    ${S}[data-ligma-gradient="menu"] .item .check { width: 16px; height: 16px; display: grid; place-items: center; }
    ${S}[data-ligma-gradient="menu"] .item .check path { fill: currentColor; }
    ${S}[data-ligma-gradient="menu"] .sep { height: 1px; margin: 8px -8px; background: var(--color-border-menu, #ffffff1a); }
    ${S}[data-ligma-gradient="popover"] { width: 240px; overflow: hidden; border-radius: 13px; background: var(--color-bg); }
    ${S} .sb { position: relative; height: 240px; touch-action: none; outline: 0; }
    ${S} .sb::before, ${S} .sb::after { content: ""; position: absolute; inset: 0; }
    ${S} .sb::before { background: linear-gradient(90deg, #fff, transparent); }
    ${S} .sb::after { background: linear-gradient(0deg, #000, transparent); }
    ${S} .sb .knob, ${S} .bar .knob { position: absolute; z-index: 1; width: 12px; height: 12px; margin: -6px 0 0 -6px; box-sizing: border-box; border: 2px solid #fff; border-radius: 50%; box-shadow: 0 0 0 1px rgb(0 0 0 / 0.2), inset 0 0 0 1px rgb(0 0 0 / 0.2); }
    ${S} .popbody { display: flex; align-items: center; gap: 8px; padding: 12px 16px 16px 8px; }
    ${S} .bars { flex: 1; display: flex; flex-direction: column; gap: 12px; }
    ${S} .bar { position: relative; height: 12px; border-radius: 6px; touch-action: none; outline: 0; }
    ${S} .bar .knob { top: 6px; }
    ${S} .bar.hue { background: linear-gradient(90deg, #f00, #ff0 16.67%, #0f0 33.33%, #0ff 50%, #00f 66.67%, #f0f 83.33%, #f00); }
    ${S} .bar.alpha { background: ${CHECKER.replace("8px 8px", "6px 6px")}; }
    ${S} .bar.alpha i { position: absolute; inset: 0; border-radius: 6px; }
    ${S} .bar:focus-visible .knob, ${S} .sb:focus-visible .knob { box-shadow: 0 0 0 2px var(--color-border-selected, #0d99ff); }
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
  const svg = (html) => {
    const holder = document.createElement("span");
    holder.innerHTML = html;
    return holder.firstChild;
  };
  // Figma's own icons
  const icon = (d) => `<svg width="24" height="24" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="${d}"/></svg>`;
  const MINUS = icon("M18 11.5a.5.5 0 0 1-.5.5h-11a.5.5 0 0 1 0-1h11a.5.5 0 0 1 .5.5");
  const PLUS = icon("M11.5 6a.5.5 0 0 1 .5.5V11h4.5a.5.5 0 0 1 0 1H12v4.5a.5.5 0 0 1-1 0V12H6.5a.5.5 0 0 1 0-1H11V6.5a.5.5 0 0 1 .5-.5");
  const CHEVRON = icon("M13.647 10.647a.5.5 0 0 1 .707.707l-2.5 2.5a.5.5 0 0 1-.707 0l-2.5-2.5a.5.5 0 0 1 .707-.707l2.146 2.146z");
  const FLIP = icon("M14.647 12.647a.5.5 0 0 1 .707 0l2.5 2.5a.5.5 0 0 1 0 .707l-2.5 2.5a.5.5 0 1 1-.707-.707L16.293 16H6.5a.5.5 0 0 1 0-1h9.793l-1.646-1.646a.5.5 0 0 1 0-.707m-6-7a.5.5 0 1 1 .707.707L7.707 8H17.5a.5.5 0 0 1 0 1H7.707l1.647 1.646a.5.5 0 1 1-.708.707l-2.5-2.5a.5.5 0 0 1 0-.707z");
  const ROTATE = icon("M10.94 9.44a1.5 1.5 0 0 1 2.121 0l3.501 3.5a1.5 1.5 0 0 1 0 2.122l-3.501 3.5a1.5 1.5 0 0 1-2.121 0l-3.5-3.5a1.5 1.5 0 0 1 0-2.122zm1.414.708a.5.5 0 0 0-.707 0l-3.5 3.5a.5.5 0 0 0 0 .707l3.5 3.5a.5.5 0 0 0 .707 0l3.5-3.5a.5.5 0 0 0 0-.707zm-2.828-4.38a3.5 3.5 0 0 1 4.95 0L16 7.293V6a.5.5 0 1 1 1 0v2.5a.5.5 0 0 1-.5.5H14a.5.5 0 0 1 0-1h1.293l-1.525-1.525a2.5 2.5 0 0 0-3.535 0L7.854 8.854a.5.5 0 0 1-.707-.708z");
  const CHECK = '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true"><path d="M12.854 4.646a.5.5 0 0 1 0 .708l-6 6a.5.5 0 0 1-.708 0l-3-3a.5.5 0 1 1 .708-.708L6.5 10.293l5.646-5.647a.5.5 0 0 1 .708 0"/></svg>';
  const SHUFFLE = icon("M15.646 6.646a.5.5 0 0 1 .708 0l2 2a.5.5 0 0 1 0 .708l-2 2a.5.5 0 0 1-.708-.708L16.793 9.5H15.5a3 3 0 0 0-2.4 1.2l-3.4 4.533A4 4 0 0 1 6.5 16.5h-1a.5.5 0 0 1 0-1h1a3 3 0 0 0 2.4-1.2l3.4-4.533A4 4 0 0 1 15.5 8.5h1.293l-1.147-1.146a.5.5 0 0 1 0-.708M5 8a.5.5 0 0 1 .5-.5h1a4 4 0 0 1 3.2 1.6l.25.333a.5.5 0 0 1-.8.6l-.25-.333A3 3 0 0 0 6.5 8.5h-1A.5.5 0 0 1 5 8m7.85 6.067a.5.5 0 0 1 .7.1l.25.333a3 3 0 0 0 2.4 1.2h1.293l-1.147-1.146a.5.5 0 0 1 .708-.708l2 2a.5.5 0 0 1 0 .708l-2 2a.5.5 0 0 1-.708-.708l1.147-1.146H15.5a4 4 0 0 1-3.2-1.6l-.25-.333a.5.5 0 0 1 .1-.7");
  const DROPPER = icon("M16.44 6.56a1.5 1.5 0 0 0-2.12 0l-1.97 1.97-.65-.65a.5.5 0 1 0-.7.7l.64.65-4.35 4.35a1.5 1.5 0 0 0-.41.77l-.36 1.79a.5.5 0 0 0 .59.59l1.79-.36a1.5 1.5 0 0 0 .77-.41l4.35-4.35.65.64a.5.5 0 0 0 .7-.7l-.65-.65 1.97-1.97a1.5 1.5 0 0 0 0-2.12zm-4.79 3.08 1.71 1.71-4.35 4.35a.5.5 0 0 1-.26.14l-1.05.21.21-1.05a.5.5 0 0 1 .14-.26z");
  const iconButton = (html, label, click) => {
    const button = element("button", { type: "button", className: "icon" }, svg(html));
    button.setAttribute("aria-label", label);
    button.title = label;
    if (click) button.addEventListener("click", click);
    return button;
  };

  // Presses go through the router below, ahead of Figma: an element with
  // `press(event)` starts a drag of its own, `end(moved)` once it's let go.
  // Shift pressed or let go mid-drag moves it again, so snapping follows
  // the key
  let dragging = null;
  let lastMove = null;
  const drag = (event, move, end) => {
    event.preventDefault();
    try {
      event.target.setPointerCapture(event.pointerId);
    } catch {}
    lastMove = event;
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

  // One menu or popover open at a time, closed by a press anywhere else or
  // Escape
  let float = null;
  let closedBy = null;
  const openFloat = (next) => {
    closeFloat();
    float = next;
    document.body.append(next.element);
  };
  const closeFloat = () => {
    if (!float) return;
    const current = float;
    float = null;
    current.element.remove();
    current.closed?.();
  };
  // Below `anchor`, or beside the picker, inside the window
  const place = (box, x, y) => {
    const { width, height } = box.getBoundingClientRect();
    box.style.left = `${clamp(x, 8, innerWidth - width - 8)}px`;
    box.style.top = `${clamp(y, 8, innerHeight - height - 8)}px`;
  };

  // Figma's fields: Enter takes what's typed, Escape puts back what was
  // there, up and down arrows step a number
  const field = (className, label, read, write, step = 0) => {
    const input = element("input", { type: "text", className, spellcheck: false, autocomplete: "off" });
    input.setAttribute("aria-label", label);
    const take = () => {
      if (!write(input.value)) input.value = read();
    };
    input.addEventListener("change", take);
    input.key = (event) => {
      if (event.key === "Enter") {
        take();
        input.blur();
        return true;
      }
      if (event.key === "Escape") {
        input.value = read();
        input.blur();
        return true;
      }
      if (step && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
        const value = Number.parseFloat(input.value);
        if (!Number.isFinite(value)) return true;
        input.value = String(Math.round((value + (event.key === "ArrowUp" ? 1 : -1) * step * (event.shiftKey ? 10 : 1)) * 100) / 100);
        take();
        input.select();
        return true;
      }
      return false;
    };
    input.show = () => {
      if (document.activeElement !== input) input.value = read();
    };
    return input;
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
    const digits = step < 0.1 ? 2 : step < 1 ? 1 : 0;
    const value = field(
      "field",
      label,
      () => `${get().toFixed(digits)}${unit}`,
      (text) => {
        const number = Number.parseFloat(text);
        if (!Number.isFinite(number)) return false;
        set(round(number), true);
        return true;
      },
      step,
    );
    const name = element("span", { className: "label scrub" }, label);
    name.press = (event) => {
      const [x, from] = [event.clientX, get()];
      drag(
        event,
        (event) => {
          document.documentElement.dataset.ligmaGradientScrub = "";
          set(round(from + (event.clientX - x) * step * (event.shiftKey ? 10 : 1)), false);
        },
        () => {
          delete document.documentElement.dataset.ligmaGradientScrub;
          set(get(), true);
        },
      );
    };
    const row = element("div", { className: "row" }, name, track, value);
    row.show = () => {
      const at = (get() - min) / (max - min);
      knob.style.left = `calc(6px + (100% - 12px) * ${at})`;
      fill.style.width = `calc(6px + (100% - 12px) * ${at})`;
      track.setAttribute("aria-valuenow", String(get()));
      value.show();
    };
    return row;
  };
  const toggle = (label, get, set) => {
    const button = element("button", { type: "button", className: "switch" });
    button.setAttribute("role", "switch");
    button.setAttribute("aria-label", label);
    button.addEventListener("click", () => set(!get()));
    button.show = () => button.setAttribute("aria-checked", String(!!get()));
    return button;
  };
  const head = (title, ...end) => element("div", { className: "head" }, element("span", { className: "title" }, ...[title].flat()), element("div", { className: "end" }, ...end));

  const hex = ({ r, g, b }) => [r, g, b].map((v) => Math.round(clamp(v, 0, 1) * 255).toString(16).padStart(2, "0")).join("").toUpperCase();
  const fromHex = (text) => {
    let digits = text.trim().replace(/^#/, "");
    if (digits.length === 3) digits = [...digits].map((d) => d + d).join("");
    if (digits.length === 1 || digits.length === 2) digits = digits.padStart(2, digits).repeat(3);
    if (!/^[0-9a-f]{6}$/i.test(digits)) return null;
    return { r: parseInt(digits.slice(0, 2), 16) / 255, g: parseInt(digits.slice(2, 4), 16) / 255, b: parseInt(digits.slice(4, 6), 16) / 255 };
  };
  const css = ({ r, g, b, a = 1 }) => `rgb(${Math.round(r * 255)} ${Math.round(g * 255)} ${Math.round(b * 255)} / ${a})`;
  // A chit's color as Figma's: solid on the left, at its opacity on the
  // right, over the checkerboard
  const alphaSplit = (color) => ((color.a ?? 1) >= 1 ? css(color) : `linear-gradient(90deg, ${css({ ...color, a: 1 })} 50%, ${css(color)} 50%)`);
  const toHsv = ({ r, g, b }) => {
    const max = Math.max(r, g, b);
    const d = max - Math.min(r, g, b);
    let h = 0;
    if (d) h = (max === r ? (g - b) / d + 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4) / 6 % 1;
    return { h, s: max ? d / max : 0, v: max };
  };
  const fromHsv = (h, s, v) => {
    const f = (n) => {
      const k = (n + h * 6) % 6;
      return v - v * s * clamp(Math.min(k, 4 - k), 0, 1);
    };
    return { r: f(5), g: f(3), b: f(1) };
  };

  // ---------- The color picker ----------

  // Figma's color picker, for a stop or point: saturation and brightness,
  // hue, opacity and the eyedropper. Each move shows at once, over the
  // canvas too, and goes into the file once it's let go
  const colorPicker = (anchor, get, set) => {
    const box = element("div");
    box.dataset.ligmaGradient = "popover";
    let hue = toHsv(get()).h;
    const sb = element("div", { className: "sb", tabIndex: 0 });
    sb.setAttribute("aria-label", "Saturation and brightness");
    const sbKnob = sb.appendChild(element("div", { className: "knob" }));
    const hueBar = element("div", { className: "bar hue", tabIndex: 0 });
    hueBar.setAttribute("aria-label", "Hue");
    const hueKnob = hueBar.appendChild(element("div", { className: "knob" }));
    const alphaBar = element("div", { className: "bar alpha", tabIndex: 0 });
    alphaBar.setAttribute("aria-label", "Opacity");
    const alphaFill = alphaBar.appendChild(element("i"));
    const alphaKnob = alphaBar.appendChild(element("div", { className: "knob" }));
    const dropper = iconButton(DROPPER, "Pick color", async () => {
      if (!window.EyeDropper) return;
      try {
        const { sRGBHex } = await new window.EyeDropper().open();
        const color = fromHex(sRGBHex);
        if (color) {
          hue = toHsv(color).h;
          set({ ...get(), ...color }, true);
        }
      } catch {}
    });
    dropper.hidden = !window.EyeDropper;
    box.append(sb, element("div", { className: "popbody" }, dropper, element("div", { className: "bars" }, hueBar, alphaBar)));

    const within = (event, node) => {
      const r = node.getBoundingClientRect();
      return [clamp((event.clientX - r.left) / r.width, 0, 1), clamp((event.clientY - r.top) / r.height, 0, 1)];
    };
    const color = () => get();
    const hsvNow = () => {
      const now = toHsv(color());
      return { ...now, h: now.s > 0 && now.v > 0 ? now.h : hue };
    };
    const put = (h, s, v, done) => {
      hue = h;
      set({ ...color(), ...fromHsv(h, s, v) }, done);
    };
    const bind = (node, apply) => {
      node.press = (event) => {
        node.focus({ preventScroll: true });
        apply(within(event, node), false);
        drag(event, (event) => apply(within(event, node), false), () => apply(null, true));
      };
    };
    bind(sb, (at, done) => {
      const { h, s, v } = hsvNow();
      at ? put(h, at[0], 1 - at[1], done) : put(h, s, v, done);
    });
    bind(hueBar, (at, done) => {
      const { h, s, v } = hsvNow();
      put(at ? Math.min(at[0], 0.9999) : h, s, v, done);
    });
    bind(alphaBar, (at, done) => set({ ...color(), a: at ? Math.round(at[0] * 100) / 100 : color().a ?? 1 }, done));
    const nudge = (node) => (event) => {
      const by = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1] }[event.key];
      if (!by) return false;
      const k = event.shiftKey ? 0.1 : 0.01;
      const { h, s, v } = hsvNow();
      if (node === sb) put(h, clamp(s + by[0] * k, 0, 1), clamp(v + by[1] * k, 0, 1), true);
      else if (node === hueBar) put(clamp(h + by[0] * k, 0, 0.9999), s, v, true);
      else set({ ...color(), a: clamp(Math.round(((color().a ?? 1) + by[0] * k) * 100) / 100, 0, 1) }, true);
      return true;
    };
    for (const node of [sb, hueBar, alphaBar]) node.key = nudge(node);

    box.show = () => {
      const { h, s, v } = hsvNow();
      const c = color();
      sb.style.background = css({ ...fromHsv(h, 1, 1), a: 1 });
      sbKnob.style.left = `${s * 100}%`;
      sbKnob.style.top = `${(1 - v) * 100}%`;
      sbKnob.style.background = css({ ...c, a: 1 });
      hueKnob.style.left = `calc(6px + (100% - 12px) * ${h})`;
      hueKnob.style.background = css({ ...fromHsv(h, 1, 1), a: 1 });
      alphaFill.style.background = `linear-gradient(90deg, ${css({ ...c, a: 0 })}, ${css({ ...c, a: 1 })})`;
      alphaKnob.style.left = `calc(6px + (100% - 12px) * ${c.a ?? 1})`;
      alphaKnob.style.background = css(c);
    };
    const pop = {
      element: box,
      anchor,
      show: box.show,
      closed: () => {
        if (colorOpen === pop) colorOpen = null;
      },
    };
    openFloat(pop);
    colorOpen = pop;
    // Beside the picker, level with what opened it, as Figma's
    const picker = anchor.closest(PICKER)?.getBoundingClientRect();
    const at = anchor.getBoundingClientRect();
    const shell = anchor.closest(PICKER);
    if (shell) box.style.boxShadow = getComputedStyle(shell).boxShadow;
    box.show();
    const width = 240;
    const left = picker ? (picker.left - width - 8 >= 8 ? picker.left - width - 8 : picker.right + 8) : at.left;
    place(box, left, at.top - 120);
    return pop;
  };
  let colorOpen = null;
  // A chit that opens it, or closes it again
  const chitFor = (what, get, set) => {
    const chit = element("button", { type: "button", className: "chit" }, element("b"));
    chit.setAttribute("aria-label", `${what} color`);
    chit.press = (event) => {
      event.preventDefault();
      chit.picks?.();
      if (closedBy === chit) return;
      colorPicker(chit, get, set);
    };
    chit.show = () => {
      chit.firstChild.style.background = alphaSplit(get());
    };
    return chit;
  };

  // ---------- The type menu, as Figma's ----------

  const typeMenu = (anchor, options, current, choose) => {
    const box = element("div");
    box.dataset.ligmaGradient = "menu";
    box.setAttribute("role", "menu");
    for (const option of options) {
      if (!option) {
        box.append(element("div", { className: "sep" }));
        continue;
      }
      const [id, text] = option;
      const item = box.appendChild(element("div", { className: "item" }, element("span", { className: "check" }, id === current ? svg(CHECK) : null), element("span", { textContent: text })));
      item.setAttribute("role", "menuitemradio");
      item.setAttribute("aria-checked", String(id === current));
      item.press = (event) => {
        event.preventDefault();
        closeFloat();
        if (id !== current) choose(id);
      };
    }
    anchor.setAttribute("aria-expanded", "true");
    openFloat({ element: box, anchor, closed: () => anchor.setAttribute("aria-expanded", "false") });
    const at = anchor.getBoundingClientRect();
    place(box, at.left - 8, at.bottom + 4);
  };
  const typeSelect = (options, get, choose) => {
    const label = element("span");
    const button = element("button", { type: "button", className: "select" }, label, svg(CHEVRON));
    button.setAttribute("aria-label", "Paint type");
    button.setAttribute("aria-haspopup", "menu");
    button.press = (event) => {
      event.preventDefault();
      if (closedBy === button) return;
      typeMenu(button, options, get(), choose);
    };
    button.show = () => {
      label.textContent = options.find((option) => option?.[0] === get())?.[1] ?? "";
    };
    return button;
  };

  // ---------- Editing ----------

  // The open edit, `{ kind, node, list, index, def, hash, ui }`: `switch`
  // for one of Figma's gradients, `grain` or `points` for Ligma's. Each
  // editor's `def` is ahead of the file while something's dragged
  let edit = null;

  // Each change puts a new image in, one at a time, the latest winning.
  // Where the canvas can show it drawn over the layer, that's all a change
  // does until it's let go. Elsewhere quick small images go in meanwhile
  const request = (current, def, quick = false) => {
    current.quick = quick;
    current.want = def;
    current.sig = signature(def);
    pump(current);
  };
  const pump = async (current) => {
    if (current.busy) return;
    current.busy = true;
    current.ui?.classList.add("busy");
    try {
      while (current.want && !current.ended) {
        const def = current.want;
        const sig = signature(def);
        const quick = current.quick;
        current.want = null;
        await putDef(current, def, quick ? PREVIEW : 0);
        clearTimeout(current.fullTimer);
        if (quick) {
          current.fullTimer = setTimeout(() => {
            if (!current.want && current.sig === sig && !current.ended) {
              current.quick = false;
              current.want = def;
              pump(current);
            }
          }, 400);
        } else {
          try {
            api()?.commitUndo();
          } catch {}
        }
      }
    } catch (error) {
      api()?.notify(String(error?.message ?? error).includes("too") ? "Couldn't keep the gradient on the layer" : "Couldn't make the gradient, try a smaller grain or layer", { error: true, timeout: 3000 });
    } finally {
      current.busy = false;
      current.ui?.classList.remove("busy");
    }
  };
  const putDef = async (current, def, maxSide) => {
    const figma = api();
    const { node, list } = current;
    if (!figma || node.removed) return false;
    current.loader ??= makeLoader(figma, node);
    const hash = await make(figma, node, def, maxSide, current.loader);
    if (current.ended && !current.flushing) return false;
    const paints = [...paintsOf(node, list)];
    const at = current.index;
    if (paints[at]?.imageHash !== current.hash) return false;
    const made = madeOn(node);
    made[hash] = def;
    paints[at] = { ...paints[at], imageHash: hash };
    node.setSharedPluginData(PLUGIN, DATA, JSON.stringify(made));
    node[list] = paints;
    keepMade(node, made);
    current.hash = hash;
    if (!maxSide) {
      current.fileSig = signature(def);
      current.fileAt = performance.now();
    }
    return true;
  };
  const finish = async (current) => {
    if (!current || current.ended) return;
    current.ended = true;
    clearTimeout(current.fullTimer);
    if (colorOpen || float?.anchor?.closest?.(OURS)) closeFloat();
    current.ui?.cleanup?.();
    current.ui?.remove();
    // A quick image still showing gets its full one
    if (current.def && current.sig && (current.quick || current.want)) {
      current.flushing = true;
      try {
        while (current.busy) await new Promise((resolve) => setTimeout(resolve, 30));
        if (current.want || current.quick) await putDef(current, current.want ?? current.def, 0);
      } catch {}
    }
    dropLoader(current.loader);
    try {
      api()?.commitUndo();
    } catch {}
  };

  // A paint in place of the one at `index`, made from `def`, in one undo
  // step, keeping its opacity, blend and visibility
  const replace = async (node, list, index, def, from) => {
    const figma = api();
    const loader = makeLoader(figma, node);
    try {
      const hash = await make(figma, node, def, 0, loader);
      const next = [...paintsOf(node, list)];
      if (signature(next[index]) !== signature(from)) return false;
      next[index] = imagePaint(hash, from);
      const made = madeOn(node);
      made[hash] = def;
      node.setSharedPluginData(PLUGIN, DATA, JSON.stringify(made));
      node[list] = next;
      keepMade(node, made);
      figma.commitUndo();
      return true;
    } catch {
      figma.notify("Couldn't make the gradient, try a smaller grain or layer", { error: true, timeout: 3000 });
      return false;
    } finally {
      dropLoader(loader);
    }
  };
  // Grain switched on for a gradient of Figma's: it becomes a grainy one,
  // and the picker, on the same paint, shows Ligma's editor
  const grainOn = (node, list, index) => {
    const source = paintsOf(node, list)[index];
    if (!gradient(source)) return;
    replace(node, list, index, { kind: "grain", paint: strip(source), grain: { ...GRAIN(), on: true }, w: node.width, h: node.height }, source);
  };
  // An open grainy or multi-point gradient made into something else: one
  // of Figma's gradients, given as its paint, or another of Ligma's, given
  // as its `def`. The picker then shows that one's editor
  const become = async (current, next) => {
    const { node, list, index } = current;
    // The last change goes in first, so undo steps stay in order
    while (current.busy) await new Promise((resolve) => setTimeout(resolve, 30));
    current.want = null;
    current.quick = false;
    if (current.ended) return;
    if (next.kind) {
      await putDef(current, { ...next, w: node.width, h: node.height }, 0);
    } else {
      const paints = [...paintsOf(node, list)];
      const image = paints[index];
      if (image?.imageHash !== current.hash) return;
      paints[index] = { ...next, opacity: image.opacity ?? 1, blendMode: image.blendMode ?? "NORMAL", visible: image.visible !== false };
      node[list] = paints;
      keepMade(node, madeOn(node));
    }
    try {
      api()?.commitUndo();
    } catch {}
  };
  // Grain off for a grainy gradient: Figma's own gradient back, as the
  // editor left it
  const grainOff = (current) => become(current, { ...current.def.paint });

  // ---------- The grain switch, under Figma's gradient stops ----------

  const switchSection = (current) => {
    const section = element("div");
    section.dataset.ligmaGradient = "section";
    const on = toggle("Grain", () => false, () => grainOn(current.node, current.list, current.index));
    on.title = "Make the gradient of grains";
    const top = head(["Grain", element("span", { className: "tag", textContent: "Ligma" })], on);
    top.style.height = "40px";
    top.style.margin = "0";
    section.append(top);
    section.show = () => on.show();
    return section;
  };

  // ---------- Over the canvas ----------

  // The canvas's view, for what's drawn over it
  const figmaCanvas = () => {
    let best = null;
    let area = 0;
    for (const canvas of document.querySelectorAll("canvas")) {
      if (canvas.closest(OURS)) continue;
      const { width, height } = canvas.getBoundingClientRect();
      if (width * height > area) [best, area] = [canvas, width * height];
    }
    return best;
  };

  // Where the layer's shape is plain enough to draw it over: its own fill,
  // the top one, on a rectangle, ellipse or empty frame. There, a change
  // draws at once on a canvas over the layer while its image is made
  const SHAPES = new Set(["RECTANGLE", "ELLIPSE", "FRAME", "COMPONENT", "INSTANCE"]);
  const drawable = (current) => {
    const { node, list, index } = current;
    try {
      if (list !== "fills" || !SHAPES.has(node.type)) return false;
      if ("children" in node && node.children.length) return false;
      if (node.type === "ELLIPSE" && node.arcData && (node.arcData.innerRadius > 0 || Math.abs(node.arcData.endingAngle - node.arcData.startingAngle - 2 * Math.PI) > 1e-3)) return false;
      const paints = paintsOf(node, "fills");
      if (paints.slice(index + 1).some((paint) => paint.visible !== false && (paint.opacity ?? 1) > 0)) return false;
      return !paints[index]?.blendMode || ["NORMAL", "PASS_THROUGH"].includes(paints[index].blendMode);
    } catch {
      return false;
    }
  };
  const PREVIEW_PIXELS = 320_000;

  // Over the canvas, where the layer is, right after Figma's canvas in the
  // page, so its panels and the picker stay over it: the live drawing of
  // the gradient, and handles. `paint(view)` places the handles each frame
  const overlay = (current, paint) => {
    const root = element("div");
    root.dataset.ligmaGradient = "handles";
    const live = root.appendChild(element("canvas", { className: "preview" }));
    live.hidden = true;
    const NS = "http://www.w3.org/2000/svg";
    const lines = root.appendChild(document.createElementNS(NS, "svg"));
    let view = null;
    const look = () => {
      const figma = api();
      const canvas = figmaCanvas();
      if (!figma || !canvas || current.node.removed) return null;
      const rect = canvas.getBoundingClientRect();
      return { canvas, rect, bounds: figma.viewport.bounds, zoom: figma.viewport.zoom, t: current.node.absoluteTransform, W: current.node.width, H: current.node.height };
    };
    // A point of the layer's box, 0 to 1, on the screen, from the canvas's
    // corner, and back
    const toScreen = ({ x, y }) => {
      const { bounds, zoom, t, W, H } = view;
      const [[a, c, e], [b, d, f]] = t;
      return [(a * x * W + c * y * H + e - bounds.x) * zoom, (b * x * W + d * y * H + f - bounds.y) * zoom];
    };
    const fromScreen = (sx, sy) => {
      const { bounds, zoom, t, W, H } = view;
      const [[a, c, e], [b, d, f]] = t;
      const [ax, ay] = [bounds.x + sx / zoom, bounds.y + sy / zoom];
      const det = a * d - b * c || 1;
      return { x: (d * (ax - e) - c * (ay - f)) / det / W, y: (a * (ay - f) - b * (ax - e)) / det / H };
    };
    const pointer = (event) => [event.clientX - view.rect.left, event.clientY - view.rect.top];

    // The live drawing, kept until the file shows the same
    let drawn = "";
    const drawLive = () => {
      const now = signature(current.def);
      const settled = current.fileSig === now && !current.busy && !current.want && !dragging && performance.now() - (current.fileAt ?? 0) > 150;
      if (!current.drawing || settled || !drawable(current)) {
        current.drawing = false;
        live.hidden = true;
        return;
      }
      const { zoom, t, W, H, bounds } = view;
      const [[a, c, e], [b, d, f]] = t;
      const node = current.node;
      const screenW = Math.hypot(a, b) * W * zoom * devicePixelRatio;
      const screenH = Math.hypot(c, d) * H * zoom * devicePixelRatio;
      const fine = grainOf(current.def.grain).on ? 2 : 1;
      const scale = Math.min(fine, Math.sqrt(PREVIEW_PIXELS / Math.max(1, screenW * screenH)));
      const pw = clamp(Math.round(screenW * scale), 2, 4096);
      const ph = clamp(Math.round(screenH * scale), 2, 4096);
      const key = `${now}:${pw}:${ph}`;
      if (key !== drawn) {
        drawn = key;
        if (live.width !== pw || live.height !== ph) Object.assign(live, { width: pw, height: ph });
        live.getContext("2d").putImageData(new ImageData(draw({ ...current.def, w: W, h: H }, pw, ph), pw, ph), 0, 0);
      }
      const fill = paintsOf(node, current.list)[current.index];
      let radius = "0";
      try {
        radius = node.type === "ELLIPSE" ? "50%" : ["topLeftRadius", "topRightRadius", "bottomRightRadius", "bottomLeftRadius"].map((key) => `${node[key] ?? 0}px`).join(" ");
      } catch {}
      Object.assign(live.style, {
        width: `${W}px`,
        height: `${H}px`,
        borderRadius: radius,
        opacity: String((fill?.opacity ?? 1) * (node.opacity ?? 1)),
        transform: `matrix(${a * zoom}, ${b * zoom}, ${c * zoom}, ${d * zoom}, ${(e - bounds.x) * zoom}, ${(f - bounds.y) * zoom})`,
      });
      live.hidden = false;
    };

    let frame = 0;
    const tick = () => {
      frame = requestAnimationFrame(tick);
      view = look();
      if (!view) return;
      if (root.previousElementSibling !== view.canvas) view.canvas.after(root);
      Object.assign(root.style, { left: `${view.rect.left}px`, top: `${view.rect.top}px`, width: `${view.rect.width}px`, height: `${view.rect.height}px` });
      drawLive();
      paint();
    };
    frame = requestAnimationFrame(tick);
    return {
      root,
      lines,
      NS,
      toScreen,
      fromScreen,
      pointer,
      ready: () => !!view,
      cleanup: () => {
        cancelAnimationFrame(frame);
        root.remove();
      },
    };
  };
  const svgEl = (over, name, className) => {
    const node = document.createElementNS(over.NS, name);
    node.setAttribute("class", className);
    over.lines.append(node);
    return node;
  };
  const setLine = (line, [x1, y1], [x2, y2]) => {
    line.setAttribute("x1", String(x1));
    line.setAttribute("y1", String(y1));
    line.setAttribute("x2", String(x2));
    line.setAttribute("y2", String(y2));
  };
  // The nearest of the 45° turns from `anchor` to `[x, y]`, on screen, as
  // Shift snaps Figma's handles
  const snap = (anchor, [x, y]) => {
    const [dx, dy] = [x - anchor[0], y - anchor[1]];
    const angle = Math.round(Math.atan2(dy, dx) / (Math.PI / 4)) * (Math.PI / 4);
    const length = Math.hypot(dx, dy);
    return [anchor[0] + Math.cos(angle) * length, anchor[1] + Math.sin(angle) * length];
  };

  // Changes show at once in the editor and over the canvas, and go into
  // the file as an image once they're let go
  const changer = (current, section) => (next, done) => {
    current.def = next;
    section.show();
    colorOpen?.show();
    if (drawable(current)) {
      current.drawing = true;
      if (done) request(current, next, false);
    } else if (done) request(current, next, false);
    else if (performance.now() - (current.liveAt ?? 0) > 250) {
      current.liveAt = performance.now();
      request(current, next, true);
    }
  };

  // The grain's switch, its controls and Shuffle, for both editors.
  // `off()` for a grainy gradient, which grain off turns back into Figma's
  const grainPart = (current, change, off = null) => {
    const get = () => grainOf(current.def.grain);
    const put = (grain, done) => change({ ...current.def, grain }, done);
    const grainSwitch = toggle("Grain", () => get().on, (value) => (off && !value ? off() : put({ ...get(), on: value }, true)));
    const amount = slider("Amount", { min: 0, max: 100, unit: "%", def: 100 }, () => get().amount, (value, done) => put({ ...get(), amount: value }, done));
    const size = slider("Size", { min: 0.1, max: 4, step: 0.05, unit: "px", def: 0.25 }, () => get().size, (value, done) => put({ ...get(), size: value }, done));
    const shuffle = iconButton(SHUFFLE, "Shuffle grain", () => put({ ...get(), seed: (Math.random() * 2 ** 31) | 0 }, true));
    const top = head(["Grain", element("span", { className: "tag", textContent: "Ligma" })], shuffle, grainSwitch);
    const part = element("div", { className: "grain" }, top, amount, size);
    part.show = () => {
      const on = get().on;
      grainSwitch.show();
      shuffle.hidden = amount.hidden = size.hidden = !on;
      amount.show();
      size.show();
    };
    return part;
  };

  // A row of a stop or point, as Figma's: its chit, hex and opacity, and a
  // button to remove it, with `lead` before them
  const colorFields = (what, get, set, wide) => {
    const chit = chitFor(what, get, set);
    const hexField = field(
      "hex",
      `${what} color`,
      () => hex(get()),
      (text) => {
        const color = fromHex(text);
        if (!color) return false;
        set({ ...get(), ...color }, true);
        return true;
      },
    );
    const alpha = field(
      "alpha",
      `${what} opacity`,
      () => String(Math.round((get().a ?? 1) * 100)),
      (text) => {
        const value = Number.parseFloat(text);
        if (!Number.isFinite(value)) return false;
        set({ ...get(), a: clamp(value, 0, 100) / 100 }, true);
        return true;
      },
      1,
    );
    const combo = element("div", { className: wide ? "combo wide" : "combo" }, chit, hexField, alpha, element("span", { className: "pct", textContent: "%" }));
    combo.chit = chit;
    combo.show = () => {
      chit.show();
      hexField.show();
      alpha.show();
    };
    return combo;
  };

  // ---------- The gradient editor, for a grainy gradient ----------

  const TYPE_OPTIONS = [
    ["GRADIENT_LINEAR", "Linear"],
    ["GRADIENT_RADIAL", "Radial"],
    ["GRADIENT_ANGULAR", "Angular"],
    ["GRADIENT_DIAMOND", "Diamond"],
  ];
  const ALL_TYPES = [...TYPE_OPTIONS, null, ["POINTS", "Multi-point"]];
  // The color a gradient has at `at`, 0 to 1, between its stops
  const stopColorAt = (stops, at) => {
    const sorted = [...stops].sort((p, q) => p.position - q.position);
    let k = 0;
    while (k < sorted.length - 1 && sorted[k + 1].position < at) k++;
    const [s0, s1] = [sorted[k], sorted[Math.min(sorted.length - 1, k + 1)]];
    const w = s1.position > s0.position ? clamp((at - s0.position) / (s1.position - s0.position), 0, 1) : 0;
    return Object.fromEntries(["r", "g", "b", "a"].map((key) => [key, (s0.color[key] ?? 1) + ((s1.color[key] ?? 1) - (s0.color[key] ?? 1)) * w]));
  };
  const rampCss = (stops) => `linear-gradient(90deg, ${[...stops].sort((p, q) => p.position - q.position).map((stop) => `${css(stop.color)} ${stop.position * 100}%`).join(", ")})`;
  const RAMP = 208;

  const gradientSection = (current) => {
    const section = element("div", { className: "editor" });
    section.dataset.ligmaGradient = "section";
    let picked = 0;
    const def = () => current.def;
    const change = changer(current, section);
    const stops = () => def().paint.gradientStops;
    const W = () => def().w;
    const H = () => def().h;
    const withPaint = (paint) => ({ ...def(), paint });
    const withStops = (list) => withPaint({ ...def().paint, gradientStops: list });
    const withStop = (i, stop) => withStops(stops().map((each, j) => (j === i ? stop : each)));
    const setHandles = (handles, done) => {
      current.handles = handles;
      change(withPaint({ ...def().paint, gradientTransform: transformOf(def().paint.type, handles) }), done);
    };
    const pick = (i) => {
      picked = i;
      if (colorOpen) closeFloat();
      section.show();
    };
    const addAt = (position) => {
      picked = stops().length;
      change(withStops([...stops(), { position, color: stopColorAt(stops(), position) }]), true);
    };
    const remove = (i = picked) => {
      if (stops().length <= 2) return;
      if (colorOpen) closeFloat();
      change(withStops(stops().filter((_, j) => j !== i)), true);
    };
    const keys = (event) => {
      if (event.key === "Delete" || event.key === "Backspace") {
        remove();
        return true;
      }
      const by = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
      if (!by) return false;
      const stop = stops()[picked];
      change(withStop(picked, { ...stop, position: clamp(Math.round((stop.position + by * (event.shiftKey ? 0.1 : 0.01)) * 1000) / 1000, 0, 1) }), true);
      return true;
    };

    // Its type, and Flip and Rotate, as Figma's
    const type = typeSelect(
      ALL_TYPES,
      () => def().paint.type,
      (next) => {
        if (next === "POINTS") {
          become(current, { kind: "points", points: pointsFrom(def().paint), blend: 50, grain: def().grain });
          return;
        }
        const was = current.handles;
        // A linear one's start becomes the others' center, as in Figma
        const handles = { ...was, w: square(was.from, was.to, next === LINEAR ? 1 : Math.abs(ratioOf(was, W(), H())) || 1, W(), H()) };
        current.handles = handles;
        change(withPaint({ ...def().paint, type: next, gradientTransform: transformOf(next, handles) }), true);
      },
    );
    const flip = iconButton(FLIP, "Flip gradient", () => change(withStops(stops().map((stop) => ({ ...stop, position: 1 - stop.position }))), true));
    const rotate = iconButton(ROTATE, "Rotate gradient", () => {
      const { from, to, w } = current.handles;
      const center = def().paint.type === LINEAR ? { x: (from.x + to.x) / 2, y: (from.y + to.y) / 2 } : from;
      const turn = (p) => {
        const [dx, dy] = [(p.x - center.x) * W(), (p.y - center.y) * H()];
        return { x: center.x - dy / W(), y: center.y + dx / H() };
      };
      setHandles({ from: turn(from), to: turn(to), w: turn(w) }, true);
    });
    const typeRow = element("div", { className: "typerow" }, type, element("div", { className: "actions" }, flip, rotate));

    // The stops above a ramp of the gradient: press the ramp to add one,
    // drag one along it to move it
    const control = element("div", { className: "gctl", tabIndex: 0 });
    control.setAttribute("aria-label", "Gradient stops");
    const ramp = control.appendChild(element("div", { className: "ramp" }, element("div")));
    const holders = [];
    const positionAt = (event) => {
      const box = ramp.getBoundingClientRect();
      return Math.round(clamp((event.clientX - box.left) / box.width, 0, 1) * 1000) / 1000;
    };
    control.press = (event) => {
      control.focus({ preventScroll: true });
      const hit = event.target.closest?.(".holder");
      if (hit) pick(holders.indexOf(hit));
      else addAt(positionAt(event));
      const [i, x] = [picked, event.clientX];
      let away = !hit;
      let dragged = false;
      drag(
        event,
        (event) => {
          if (!away && Math.abs(event.clientX - x) < 3) return;
          away = dragged = true;
          let position = positionAt(event);
          if (event.shiftKey) position = Math.round(position * 10) / 10;
          change(withStop(i, { ...stops()[i], position }), false);
        },
        () => dragged && change(def(), true),
      );
    };
    control.key = keys;

    // Then a row for each, in order, as Figma lists them
    const add = iconButton(PLUS, "Add gradient stop", () => {
      const sorted = [...stops()].sort((p, q) => p.position - q.position);
      const at = sorted.indexOf(stops()[picked]);
      const [p, q] = at < sorted.length - 1 ? [sorted[at], sorted[at + 1]] : [sorted[at - 1], sorted[at]];
      addAt(Math.round(((p.position + q.position) / 2) * 1000) / 1000);
    });
    const list = element("div");
    const rows = [];
    const stopRow = () => {
      const row = element("div", { className: "srow", tabIndex: -1 });
      const index = () => row.index;
      const position = field(
        "field",
        "Gradient stop position",
        () => `${Math.round(stops()[index()].position * 100)}%`,
        (text) => {
          const value = Number.parseFloat(text);
          if (!Number.isFinite(value)) return false;
          change(withStop(index(), { ...stops()[index()], position: clamp(value, 0, 100) / 100 }), true);
          return true;
        },
        1,
      );
      const color = colorFields(
        "Gradient stop",
        () => stops()[index()].color,
        (next, done) => change(withStop(index(), { ...stops()[index()], color: next }), done),
      );
      const drop = iconButton(MINUS, "Delete gradient stop", () => remove(index()));
      row.append(position, color, drop);
      color.chit.picks = () => picked !== index() && pick(index());
      row.press = (event) => {
        if (event.target === row) {
          row.focus({ preventScroll: true });
          event.preventDefault();
        }
        if (picked !== index()) pick(index());
      };
      row.addEventListener("focusin", () => picked !== index() && pick(index()));
      row.key = keys;
      row.show = () => {
        row.classList.toggle("on", index() === picked);
        position.show();
        color.show();
        drop.disabled = stops().length <= 2;
      };
      return row;
    };

    const grain = grainPart(current, change, () => grainOff(current));
    section.append(typeRow, control, head("Stops", add), list, grain);

    // On the canvas, as Figma's: a line from start to end, the stops along
    // it as diamonds, and the width handle of the types that have one
    const over = overlay(current, () => {
      const handles = current.handles;
      const [from, to, w] = [handles.from, handles.to, handles.w].map(over.toScreen);
      setLine(line, from, to);
      setLine(hit, from, to);
      const linear = def().paint.type === LINEAR;
      widthLine.style.display = linear ? "none" : "";
      ends[2].hidden = linear;
      if (!linear) setLine(widthLine, from, w);
      [from, to, w].forEach(([x, y], i) => Object.assign(ends[i].style, { left: `${x}px`, top: `${y}px` }));
      ends.forEach((end, i) => end.classList.toggle("on", held === i));
      // Each stop beside the line, on its left, as Figma draws them
      const length = Math.hypot(to[0] - from[0], to[1] - from[1]) || 1;
      const [nx, ny] = [(to[1] - from[1]) / length, -(to[0] - from[0]) / length];
      while (diamonds.length < stops().length) {
        const diamond = over.root.appendChild(element("div", { className: "stop", tabIndex: -1 }));
        diamond.press = (event) => {
          diamond.focus({ preventScroll: true });
          pick(diamonds.indexOf(diamond));
          slide(event, picked);
        };
        diamond.key = keys;
        diamonds.push(diamond);
      }
      while (diamonds.length > stops().length) diamonds.pop().remove();
      stops().forEach((stop, i) => {
        const [x, y] = [from[0] + (to[0] - from[0]) * stop.position + nx * 16, from[1] + (to[1] - from[1]) * stop.position + ny * 16];
        Object.assign(diamonds[i].style, { left: `${x}px`, top: `${y}px`, background: css({ ...stop.color, a: 1 }) });
        diamonds[i].classList.toggle("on", i === picked);
      });
    });
    const line = svgEl(over, "line", "line");
    const widthLine = svgEl(over, "line", "line");
    const hit = svgEl(over, "line", "hit");
    const diamonds = [];
    let held = -1;
    // A stop slid along the line
    const onLine = (event) => {
      const [from, to] = [over.toScreen(current.handles.from), over.toScreen(current.handles.to)];
      const [x, y] = over.pointer(event);
      const [dx, dy] = [to[0] - from[0], to[1] - from[1]];
      return Math.round(clamp(((x - from[0]) * dx + (y - from[1]) * dy) / (dx * dx + dy * dy || 1), 0, 1) * 1000) / 1000;
    };
    const slide = (event, i) => {
      drag(
        event,
        (event) => change(withStop(i, { ...stops()[i], position: event.shiftKey ? Math.round(onLine(event) * 10) / 10 : onLine(event) }), false),
        (moved) => moved && change(def(), true),
      );
    };
    hit.press = (event) => {
      addAt(onLine(event));
      slide(event, picked);
    };
    // Its handles: a linear one's ends each move alone, the others' center
    // moves all of it, and their width stays square to the line
    const ends = [0, 1, 2].map((i) => {
      const end = over.root.appendChild(element("div", { className: "end", tabIndex: -1 }));
      end.press = (event) => {
        end.focus({ preventScroll: true });
        held = i;
        const start = { ...current.handles };
        const startAt = over.pointer(event);
        const ratio = ratioOf(start, W(), H());
        drag(
          event,
          (event) => {
            const now = current.handles;
            const linear = def().paint.type === LINEAR;
            let at = over.pointer(event);
            if (i === 0 && !linear) {
              const [dx, dy] = [at[0] - startAt[0], at[1] - startAt[1]];
              const move = (p) => {
                const [x, y] = over.toScreen(p);
                return over.fromScreen(x + dx, y + dy);
              };
              setHandles({ from: move(start.from), to: move(start.to), w: move(start.w) }, false);
              return;
            }
            if (i === 2) {
              const [from, to] = [now.from, now.to];
              const p = over.fromScreen(...at);
              const [ux, uy] = [(to.x - from.x) * W(), (to.y - from.y) * H()];
              const [px, py] = [(p.x - from.x) * W(), (p.y - from.y) * H()];
              const r = (-uy * px + ux * py) / (ux * ux + uy * uy || 1);
              setHandles({ from, to, w: square(from, to, Math.abs(r) < 0.01 ? Math.sign(r || 1) * 0.01 : r, W(), H()) }, false);
              return;
            }
            const anchor = i === 0 ? now.to : now.from;
            if (event.shiftKey) at = snap(over.toScreen(anchor), at);
            const p = over.fromScreen(...at);
            const [from, to] = i === 0 ? [p, now.to] : [now.from, p];
            setHandles({ from, to, w: square(from, to, linear ? 1 : ratio, W(), H()) }, false);
          },
          (moved) => {
            held = -1;
            if (moved) change(def(), true);
          },
        );
      };
      end.key = (event) => {
        const by = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[event.key];
        if (!by) return keys(event);
        const k = event.shiftKey ? 10 : 1;
        const shift = (p) => {
          const [x, y] = over.toScreen(p);
          return over.fromScreen(x + by[0] * k, y + by[1] * k);
        };
        const now = current.handles;
        const linear = def().paint.type === LINEAR;
        const next = i === 0 && !linear ? { from: shift(now.from), to: shift(now.to), w: shift(now.w) } : i === 0 ? { ...now, from: shift(now.from) } : i === 1 ? { ...now, to: shift(now.to) } : { ...now, w: shift(now.w) };
        if (i < 2) next.w = square(next.from, next.to, linear ? 1 : ratioOf(now, W(), H()), W(), H());
        setHandles(next, true);
        return true;
      };
      return end;
    });

    section.show = () => {
      picked = clamp(picked, 0, stops().length - 1);
      type.show();
      ramp.firstChild.style.background = rampCss(stops());
      while (holders.length < stops().length) {
        const holder = control.appendChild(element("div", { className: "holder" }, element("div", { className: "box" }, element("i", {}, element("b"))), element("div", { className: "arrow" })));
        holders.push(holder);
      }
      while (holders.length > stops().length) holders.pop().remove();
      stops().forEach((stop, i) => {
        holders[i].style.left = `${16 + stop.position * RAMP}px`;
        holders[i].querySelector("b").style.background = alphaSplit(stop.color);
        holders[i].classList.toggle("on", i === picked);
      });
      const order = stops()
        .map((stop, i) => [stop.position, i])
        .sort((p, q) => p[0] - q[0])
        .map(([, i]) => i);
      while (rows.length < order.length) rows.push(list.appendChild(stopRow()));
      while (rows.length > order.length) rows.pop().remove();
      order.forEach((i, k) => {
        rows[k].index = i;
        rows[k].show();
      });
      grain.show();
    };
    section.cleanup = over.cleanup;
    return section;
  };

  // ---------- The multi-point editor ----------

  const pointsSection = (current) => {
    const section = element("div", { className: "editor" });
    section.dataset.ligmaGradient = "section";
    let picked = 0;
    const def = () => current.def;
    const change = changer(current, section);
    const withPoint = (i, point) => ({ ...def(), points: def().points.map((each, j) => (j === i ? point : each)) });
    const pick = (i) => {
      picked = i;
      if (colorOpen) closeFloat();
      section.show();
    };
    const addAt = (x, y) => {
      const out = [0, 0, 0, 0];
      samplerOf({ ...def(), grain: null }).smooth(x, y, out);
      picked = def().points.length;
      change({ ...def(), points: [...def().points, { x, y, color: { r: out[0], g: out[1], b: out[2], a: out[3] } }] }, true);
    };
    const remove = (i = picked) => {
      if (def().points.length <= 2) return;
      if (colorOpen) closeFloat();
      change({ ...def(), points: def().points.filter((_, j) => j !== i) }, true);
    };
    const movePoint = (i, toPoint) => (event) => {
      const [x, y] = toPoint(event);
      change(withPoint(i, { ...def().points[i], x: clamp(x, 0, 1), y: clamp(y, 0, 1) }), false);
    };
    const keys = (event) => {
      if (event.key === "Delete" || event.key === "Backspace") {
        remove();
        return true;
      }
      const by = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[event.key];
      if (!by) return false;
      const point = def().points[picked];
      const k = event.shiftKey ? 10 : 1;
      change(withPoint(picked, { ...point, x: clamp(point.x + (by[0] * k) / def().w, 0, 1), y: clamp(point.y + (by[1] * k) / def().h, 0, 1) }), true);
      return true;
    };

    // Its type: one of Figma's, from its points, or grainy if it's grainy
    const type = typeSelect(
      ALL_TYPES,
      () => "POINTS",
      (next) => {
        const paint = paintFromPoints(def(), next);
        const grain = grainOf(def().grain);
        become(current, grain.on ? { kind: "grain", paint, grain } : paint);
      },
    );
    const typeRow = element("div", { className: "typerow" }, type);

    // The pad: the layer's box, the gradient in it and its points
    const pad = element("div", { className: "pad", tabIndex: 0 });
    pad.setAttribute("aria-label", "Gradient points");
    const preview = pad.appendChild(element("canvas"));
    const dots = [];
    const at = (event) => {
      const box = pad.getBoundingClientRect();
      return [(event.clientX - box.left) / box.width, (event.clientY - box.top) / box.height];
    };
    pad.press = (event) => {
      pad.focus({ preventScroll: true });
      const hit = event.target.closest?.(".pt");
      if (hit) pick(dots.indexOf(hit));
      else {
        const [x, y] = at(event);
        addAt(clamp(x, 0, 1), clamp(y, 0, 1));
      }
      drag(event, movePoint(picked, at), (moved) => moved && change(def(), true));
    };
    pad.key = keys;

    const add = iconButton(PLUS, "Add point", () => addAt(0.5, 0.5));
    const list = element("div");
    const rows = [];
    const pointRow = () => {
      const row = element("div", { className: "srow", tabIndex: -1 });
      const color = colorFields(
        "Point",
        () => def().points[row.index].color,
        (next, done) => change(withPoint(row.index, { ...def().points[row.index], color: next }), done),
        true,
      );
      const drop = iconButton(MINUS, "Delete point", () => remove(row.index));
      row.append(color, drop);
      color.chit.picks = () => picked !== row.index && pick(row.index);
      row.press = (event) => {
        if (event.target === row) {
          row.focus({ preventScroll: true });
          event.preventDefault();
        }
        if (picked !== row.index) pick(row.index);
      };
      row.addEventListener("focusin", () => picked !== row.index && pick(row.index));
      row.key = keys;
      row.show = () => {
        row.classList.toggle("on", row.index === picked);
        color.show();
        drop.disabled = def().points.length <= 2;
      };
      return row;
    };
    const blend = slider("Blend", { min: 0, max: 100, def: 50 }, () => def().blend ?? 50, (value, done) => change({ ...def(), blend: value }, done));
    const grain = grainPart(current, change);
    const note = element("div", { className: "note", textContent: "Click to add a point, drag to move one" });
    section.append(typeRow, pad, note, head("Points", add), list, blend, grain);

    // Its points on the canvas too, as After Effects' 4-Color Gradient
    // shows them
    const over = overlay(current, () => {
      while (marks.length < def().points.length) {
        const mark = over.root.appendChild(element("div", { className: "pt", tabIndex: -1 }));
        mark.press = (event) => {
          mark.focus({ preventScroll: true });
          const i = marks.indexOf(mark);
          pick(i);
          drag(
            event,
            movePoint(i, (event) => {
              const p = over.fromScreen(...over.pointer(event));
              return [p.x, p.y];
            }),
            (moved) => moved && change(def(), true),
          );
        };
        mark.key = keys;
        marks.push(mark);
      }
      while (marks.length > def().points.length) marks.pop().remove();
      def().points.forEach((point, i) => {
        const [x, y] = over.toScreen(point);
        Object.assign(marks[i].style, { left: `${x}px`, top: `${y}px`, background: css({ ...point.color, a: 1 }) });
        marks[i].classList.toggle("on", i === picked);
      });
    });
    const marks = [];

    let drawnPad = "";
    section.show = () => {
      const d = def();
      const points = d.points;
      picked = clamp(picked, 0, points.length - 1);
      type.show();
      // The pad keeps the layer's shape, within the picker's width
      const width = Math.max(120, section.clientWidth - 32 || 208);
      const height = clamp(Math.round((width * d.h) / Math.max(1, d.w)), 64, 200);
      pad.style.height = `${height}px`;
      const [pw, ph] = [Math.round(width * Math.min(2, devicePixelRatio)), Math.round(height * Math.min(2, devicePixelRatio))];
      const key = `${signature(d)}:${pw}:${ph}`;
      if (key !== drawnPad) {
        drawnPad = key;
        if (preview.width !== pw || preview.height !== ph) Object.assign(preview, { width: pw, height: ph });
        // Grain drawn in the pad as it is on the layer, zoomed to fit
        preview.getContext("2d").putImageData(new ImageData(draw(d, pw, ph), pw, ph), 0, 0);
      }
      while (dots.length < points.length) dots.push(pad.appendChild(element("div", { className: "pt" })));
      while (dots.length > points.length) dots.pop().remove();
      points.forEach((point, i) => {
        dots[i].style.background = css({ ...point.color, a: 1 });
        dots[i].classList.toggle("on", i === picked);
        dots[i].style.left = `${point.x * 100}%`;
        dots[i].style.top = `${point.y * 100}%`;
      });
      while (rows.length < points.length) rows.push(list.appendChild(pointRow()));
      while (rows.length > points.length) rows.pop().remove();
      rows.forEach((row, i) => {
        row.index = i;
        row.show();
      });
      blend.show();
      grain.show();
    };
    section.cleanup = over.cleanup;
    return section;
  };

  // A multi-point gradient in place of the open gradient, from its stops
  const toPoints = (node, list, index) => {
    const source = paintsOf(node, list)[index];
    if (!gradient(source)) return;
    replace(node, list, index, { kind: "points", points: pointsFrom(source), blend: 50, grain: { ...GRAIN(), on: false }, w: node.width, h: node.height }, source);
  };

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
    const check = option.querySelector('[class*="select--check"]');
    if (check) check.textContent = "";
    const text = option.querySelector('[class*="select--optionText"]') ?? option;
    text.textContent = "Multi-point";
    option.press = (event) => {
      event.preventDefault();
      const { list, index } = at;
      // Escape closes Figma's menu, not the picker, while the menu has focus
      content.closest('[role="menu"]')?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", code: "Escape", keyCode: 27, bubbles: true }));
      toPoints(node, list, index);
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

  // ---------- The fill rows and the picker's type tabs ----------

  // Rows of Ligma's gradients name them, not Image
  const NAMES = { GRADIENT_LINEAR: "Linear", GRADIENT_RADIAL: "Radial", GRADIENT_ANGULAR: "Angular", GRADIENT_DIAMOND: "Diamond" };
  const labelRows = (figma) => {
    const node = figma && figma.currentPage.selection.length === 1 ? figma.currentPage.selection[0] : null;
    const ids = sectionsOf();
    for (const row of document.querySelectorAll(ROW)) {
      const label = row.querySelector('[class*="paint_panels--typeContainer"]');
      if (!label) continue;
      let text = "";
      const match = node && KEY_PATTERN.exec(row.dataset.onboardingKey ?? "");
      if (match) {
        const list = ids.indexOf(match[1]) > 0 ? "strokes" : "fills";
        const def = defOf(node, paintsOf(node, list)[Number(match[2])]);
        if (def?.kind === "points") text = "Multi-point";
        else if (def?.kind === "grain") text = `${NAMES[def.paint?.type] ?? "Gradient"} grain`;
      }
      if (text) {
        if (label.dataset.ligmaGradientLabel !== text) label.dataset.ligmaGradientLabel = text;
      } else if (label.dataset.ligmaGradientLabel) delete label.dataset.ligmaGradientLabel;
    }
  };

  // The picker's tabs show Gradient picked for Ligma's gradients, not
  // Image, and pressing it gives back Figma's own gradient
  let tabClass = "";
  const isTabClass = (name) => name.startsWith("paint_type_group_tabs--selected");
  const markTabs = (picker) => {
    const tabs = [...(picker.querySelector("fieldset")?.children ?? [])];
    const on = tabs.find((tab) => [...tab.classList].some(isTabClass));
    const mine = tabs.find((tab) => tab.querySelector('input[value^="GRADIENT_"]'));
    if (!mine) return;
    tabClass = (on && [...on.classList].find(isTabClass)) || tabClass;
    if (!tabClass) return;
    if (on && on !== mine) {
      on.classList.remove(tabClass);
      on.dataset.ligmaGradientUntab = "";
    }
    if (!mine.classList.contains(tabClass)) mine.classList.add(tabClass);
    mine.dataset.ligmaGradientTab = "";
  };
  const unmarkTabs = () => {
    for (const tab of document.querySelectorAll("[data-ligma-gradient-tab]")) {
      tab.classList.remove(tabClass);
      delete tab.dataset.ligmaGradientTab;
    }
    for (const tab of document.querySelectorAll("[data-ligma-gradient-untab]")) {
      tab.classList.add(tabClass);
      delete tab.dataset.ligmaGradientUntab;
    }
  };

  // ---------- Keeping up with the picker ----------

  const end = () => {
    for (const hidden of document.querySelectorAll("[data-ligma-gradient-hidden]")) delete hidden.dataset.ligmaGradientHidden;
    unmarkTabs();
    if (!edit) return null;
    const current = edit;
    edit = null;
    return finish(current);
  };
  const EDITORS = { switch: switchSection, grain: gradientSection, points: pointsSection };
  const begin = (kind, node, at, def, hash) => {
    edit = { kind, node, list: at.list, index: at.index, key: `${node.id}:${at.list}:${at.index}:${kind}`, def, hash, sig: def ? signature(def) : null, fileSig: def ? signature(def) : null };
    if (kind === "grain") edit.handles = handlesOf(def.paint);
    edit.ui = EDITORS[kind](edit);
    return edit;
  };

  const decorate = () => {
    const figma = state.on ? api() : null;
    labelRows(figma);
    const picker = document.querySelector(PICKER);
    const single = figma && figma.currentPage.selection.length === 1 ? figma.currentPage.selection[0] : null;
    const node = picker ? single : null;
    const at = node && openPaint(node);
    if (!at) {
      end();
      closeFloat();
      if (!picker && single) tidy(single);
      return;
    }
    if (!style.isConnected) document.head.append(style);
    decorateMenu();
    const paint = paintsOf(node, at.list)[at.index];
    const def = defOf(node, paint);
    const type = picker.querySelector("fieldset")?.getAttribute("value");

    // Figma's own gradients get the grain switch under their stops, and
    // Ligma's, which are images, its own editor in place of the image's
    // settings
    let kind = null;
    if (gradient(paint) && type?.startsWith("GRADIENT_")) kind = "switch";
    else if (def && type === "IMAGE" && (def.kind === "grain" || def.kind === "points")) kind = def.kind;
    const key = kind && `${node.id}:${at.list}:${at.index}:${kind}`;
    if (edit && edit.key !== key) end();
    if (!kind) return;

    if (!edit) {
      const current = begin(kind, node, at, def, paint.imageHash ?? null);
      // Sized since it was made: made again at its new size
      if (def && (Math.abs(def.w - node.width) > 0.5 || Math.abs(def.h - node.height) > 0.5)) {
        current.def = { ...def, w: node.width, h: node.height };
        request(current, current.def, false);
      }
      dropStrayLoaders(figma);
    }

    if (kind === "switch") {
      const root = picker.querySelector('[class*="gradient_editor--root"]');
      if (!root) return;
      if (root.nextElementSibling !== edit.ui) root.after(edit.ui);
    } else {
      const top = picker.querySelector('[class*="color_picker_v2--typeAndBlendMode"]');
      if (!top) return;
      markTabs(picker);
      // Figma's image crop bar, as the fill is an image to it
      for (const bar of document.querySelectorAll("[data-secondary-toolbelt]")) {
        if (bar.dataset.ligmaGradientHidden === undefined && bar.textContent.includes("Crop")) bar.dataset.ligmaGradientHidden = "";
      }
      if (top.nextElementSibling !== edit.ui) top.after(edit.ui);
      for (let sibling = edit.ui.nextElementSibling; sibling; sibling = sibling.nextElementSibling) {
        if (!sibling.matches(OURS) && sibling.dataset.ligmaGradientHidden === undefined) sibling.dataset.ligmaGradientHidden = "";
      }
      if (edit.hash !== paint.imageHash && !edit.busy && !edit.want && !dragging) {
        // Changed by undo or someone else: the editor shows what's there
        edit.hash = paint.imageHash;
        edit.def = def;
        edit.sig = edit.fileSig = signature(def);
        if (kind === "grain") edit.handles = handlesOf(def.paint);
        colorOpen?.show();
      }
    }
    edit.ui.show();
  };

  // Presses, keys and drags in Ligma's own controls go to them alone, ahead
  // of Figma, which would otherwise drag the picker by them, nudge the
  // selection with arrows or close the picker on Escape. Registered before
  // Figma's page code, so first
  const inside = (event) => event.target instanceof Element && !!event.target.closest(OURS);
  const only = (event) => event.stopImmediatePropagation();
  const BOUNDS = '[data-ligma-gradient="section"], [data-ligma-gradient="handles"], [data-ligma-gradient="menu"], [data-ligma-gradient="popover"]';
  // The Gradient tab, while it's shown picked for one of Ligma's
  const gradientTab = (event) => event.target instanceof Element && event.target.closest("[data-ligma-gradient-tab]") && (edit?.kind === "grain" || edit?.kind === "points");
  addEventListener(
    "pointerdown",
    (event) => {
      // A press outside an open menu or color picker closes it, and one on
      // what opened it doesn't open it again
      closedBy = null;
      if (float && !(event.target instanceof Element && float.element.contains(event.target))) {
        closedBy = float.anchor ?? null;
        closeFloat();
      }
      if (gradientTab(event)) {
        only(event);
        event.preventDefault();
        if (event.button === 0) edit.kind === "grain" ? grainOff(edit) : become(edit, paintFromPoints(edit.def, LINEAR));
        return;
      }
      if (!inside(event)) return;
      if (event.button === 0) {
        for (let node = event.target; node instanceof Element; node = node.parentElement) {
          if (node.press) {
            node.press(event);
            break;
          }
          if (node.matches(BOUNDS)) break;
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
        if (gradientTab(event)) {
          only(event);
          event.preventDefault();
          return;
        }
        if (!dragging && !inside(event)) return;
        if (type === "pointerup" || type === "pointercancel") dragging?.end();
        only(event);
      },
      true,
    );
  }
  // Clicks reach Ligma's buttons, but Figma never sees one on the menu
  // entry Ligma added to its own menu, or on the Gradient tab it's taken
  addEventListener(
    "click",
    (event) => {
      if (gradientTab(event) || (event.target instanceof Element && event.target.closest('[data-ligma-gradient="option"]'))) {
        only(event);
        event.preventDefault();
      }
    },
    true,
  );
  for (const type of ["pointermove", "mousemove"]) {
    addEventListener(
      type,
      (event) => {
        if (!dragging) return;
        if (type === "pointermove") {
          lastMove = event;
          dragging.move(event);
        }
        only(event);
      },
      true,
    );
  }
  const again = (event) => {
    if (!dragging || event.key !== "Shift" || !lastMove) return;
    const { clientX, clientY, target, pointerId } = lastMove;
    dragging.move({ clientX, clientY, target, pointerId, shiftKey: event.type === "keydown" });
  };
  addEventListener(
    "keydown",
    (event) => {
      again(event);
      if (float && event.key === "Escape") {
        closeFloat();
        event.preventDefault();
        only(event);
        return;
      }
      if (!inside(event)) return;
      const handled = event.target.key?.(event);
      if (handled) event.preventDefault();
      if (handled || event.key.startsWith("Arrow") || event.key === "Delete" || event.key === "Backspace" || event.target instanceof HTMLInputElement) only(event);
    },
    true,
  );
  addEventListener("keyup", again, true);

  // Figma's page changes all the time, so it's looked at a few times a
  // second at most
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
    const wait = lastRun + 100 - performance.now();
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
