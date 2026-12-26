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

  // Its handles, `from` and `to` in the layer's box, 0 to 1: a linear
  // one's start and end, the others' center and edge
  const LINEAR = "GRADIENT_LINEAR";
  const handlesOf = (paint) => {
    const [[a, c, e], [b, d, f]] = paint.gradientTransform;
    const det = a * d - b * c || 1;
    const back = (gx, gy) => ({ x: (d * (gx - e) - c * (gy - f)) / det, y: (a * (gy - f) - b * (gx - e)) / det });
    return paint.type === LINEAR ? { from: back(0, 0.5), to: back(1, 0.5) } : { from: back(0.5, 0.5), to: back(1, 0.5) };
  };
  // And back: the transform that puts `from` and `to` there, square to the
  // line between them in the layer's box, as Figma's own handles leave it
  const transformOf = (type, from, to) => {
    const [dx, dy] = [to.x - from.x || 1e-6, to.y - from.y];
    const det = dx * dx + dy * dy;
    const rows = [
      [dx / det, dy / det, -(dx * from.x + dy * from.y) / det],
      [-dy / det, dx / det, (dy * from.x - dx * from.y) / det],
    ];
    if (type === LINEAR) return [rows[0], [rows[1][0], rows[1][1], rows[1][2] + 0.5]];
    return rows.map((row) => [row[0] / 2, row[1] / 2, row[2] / 2 + 0.5]);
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

  // ---------- The picker ----------

  const PICKER = '[data-testid="paint-picker-v2-modal"]';
  const ROW = '[data-testid="paint-panel-color-value-container"]';
  const KEY_PATTERN = /-(\d+)-(\d+)$/;
  const OURS = "[data-ligma-gradient]";
  const visible = (node) => node.getClientRects().length > 0;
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

  const S = OURS;
  const style = document.createElement("style");
  style.textContent = `
    ${S} { font-family: var(--font-family-default, Inter, sans-serif); font-size: 11px; line-height: 16px; letter-spacing: 0.005em; color: var(--color-text); -webkit-font-smoothing: antialiased; cursor: default; user-select: none; }
    ${S}[data-ligma-gradient="section"] { position: relative; padding: 0 16px 8px; border-top: 1px solid var(--color-border); }
    ${S}[data-ligma-gradient="section"].busy::before { content: ""; position: absolute; top: -1px; left: 0; right: 0; height: 1px; background: linear-gradient(90deg, transparent, var(--color-bg-brand, #0d99ff), transparent) no-repeat; background-size: 40% 100%; animation: ligma-gradient-busy 900ms linear infinite; }
    @keyframes ligma-gradient-busy { from { background-position: -70% 0; } to { background-position: 170% 0; } }
    @media (prefers-reduced-motion: reduce) { ${S}[data-ligma-gradient="section"].busy::before { animation: none; background: var(--color-bg-brand, #0d99ff); } }
    [data-ligma-gradient-hidden] { display: none !important; }
    ${S} button { font: inherit; color: inherit; cursor: default; }
    ${S} [hidden] { display: none !important; }
    ${S} :focus-visible { outline: 1px solid var(--color-border-selected, #0d99ff); outline-offset: -1px; }
    ${S} .head { display: flex; align-items: center; gap: 4px; height: 40px; }
    ${S} .head .title { font-weight: 550; white-space: nowrap; }
    ${S} .tag { margin-left: 4px; padding: 0 4px; border-radius: 4px; box-shadow: inset 0 0 0 1px var(--color-border); color: var(--color-text-secondary); font-weight: 450; white-space: nowrap; }
    ${S} .head .end { margin-left: auto; display: flex; align-items: center; gap: 4px; }
    ${S} .text { height: 24px; padding: 0 6px; border: 0; border-radius: 5px; background: none; color: var(--color-text-secondary); white-space: nowrap; }
    ${S} .text:hover { background: var(--color-bg-hover); color: var(--color-text); }
    ${S} .switch { position: relative; flex: none; width: 24px; height: 14px; padding: 0; border: 0; border-radius: 7px; background: var(--color-bg-tertiary, #ffffff33); box-shadow: inset 0 0 0 1px var(--color-border); }
    ${S} .switch::after { content: ""; position: absolute; top: 2px; left: 2px; width: 10px; height: 10px; border-radius: 5px; background: var(--color-icon, #fff); transition: transform 120ms; }
    ${S} .switch[aria-checked="true"] { background: var(--color-bg-brand, #0d99ff); box-shadow: none; }
    ${S} .switch[aria-checked="true"]::after { transform: translateX(10px); background: #fff; }
    ${S} .row { display: grid; grid-template-columns: 64px 1fr 52px; column-gap: 4px; align-items: center; height: 32px; }
    ${S} .label { color: var(--color-text-secondary); white-space: nowrap; overflow: hidden; }
    ${S} .label.scrub { align-self: stretch; display: flex; align-items: center; cursor: ew-resize; }
    ${S} .value { width: 100%; height: 24px; box-sizing: border-box; padding: 0 4px; border: 0; border-radius: 5px; outline: 0; background: none; box-shadow: inset 0 0 0 1px transparent; color: var(--color-text); font: inherit; font-variant-numeric: tabular-nums; text-align: right; }
    ${S} .value:hover { box-shadow: inset 0 0 0 1px var(--color-border); }
    ${S} .value:focus { box-shadow: inset 0 0 0 1px var(--color-border-selected, #0d99ff); }
    html[data-ligma-gradient-scrub], html[data-ligma-gradient-scrub] * { cursor: ew-resize !important; }
    ${S} .track { position: relative; height: 16px; border-radius: 8px; background: var(--color-bg-secondary); box-shadow: inset 0 0 0 1px var(--color-border); touch-action: none; outline: 0; }
    ${S} .track .fill { position: absolute; top: 0; bottom: 0; left: 0; border-radius: 8px; background: var(--color-bg-brand, #0d99ff); }
    ${S} .track .knob { position: absolute; top: 0; width: 16px; height: 16px; margin-left: -8px; border-radius: 8px; background: #fff; box-shadow: 0 0 0 1px rgb(0 0 0 / 0.2), 0 1px 3px rgb(0 0 0 / 0.3); }
    ${S} .track:focus-visible .knob { outline: 1px solid var(--color-border-selected, #0d99ff); outline-offset: 1px; }
    ${S} .pad { position: relative; margin: 0 0 4px; border-radius: 5px; box-shadow: 0 0 0 1px var(--color-border); touch-action: none; outline: 0; background: repeating-conic-gradient(#808080 0 25%, #a0a0a0 0 50%) 0 0 / 10px 10px; }
    ${S} .pad:focus-visible { box-shadow: 0 0 0 1px var(--color-border-selected, #0d99ff); }
    ${S} .pad canvas { display: block; width: 100%; height: 100%; border-radius: 5px; }
    ${S} .dot, [data-ligma-gradient="handles"] .dot { position: absolute; width: 14px; height: 14px; margin: -7px 0 0 -7px; box-sizing: border-box; border: 2px solid #fff; border-radius: 50%; box-shadow: 0 0 0 1px rgb(0 0 0 / 0.35), 0 1px 4px rgb(0 0 0 / 0.4); touch-action: none; }
    ${S} .dot.on, [data-ligma-gradient="handles"] .dot.on { width: 18px; height: 18px; margin: -9px 0 0 -9px; box-shadow: 0 0 0 2px var(--color-border-selected, #0d99ff), 0 1px 4px rgb(0 0 0 / 0.4); }
    [data-ligma-gradient="handles"] { position: fixed; overflow: hidden; pointer-events: none; }
    [data-ligma-gradient="handles"] .dot { pointer-events: auto; }
    [data-ligma-gradient="handles"] canvas { position: absolute; left: 0; top: 0; transform-origin: 0 0; pointer-events: none; }
    ${S} .color { display: grid; grid-template-columns: 24px 1fr 48px 24px; gap: 4px; align-items: center; height: 32px; }
    ${S} .swatch { position: relative; width: 16px; height: 16px; margin: 4px; padding: 0; border: 0; border-radius: 3px; box-shadow: inset 0 0 0 1px rgb(0 0 0 / 0.2); overflow: hidden; }
    ${S} .swatch input { position: absolute; inset: 0; width: 100%; height: 100%; padding: 0; border: 0; opacity: 0; }
    ${S} .hex { text-align: left; text-transform: uppercase; }
    ${S} .icon { display: grid; place-items: center; width: 24px; height: 24px; padding: 0; border: 0; border-radius: 5px; background: none; color: var(--color-icon-secondary); }
    ${S} .icon:hover { background: var(--color-bg-hover); color: var(--color-icon); }
    ${S} .icon[disabled] { opacity: 0.4; background: none; }
    ${S} .note { margin: 2px 0 4px; color: var(--color-text-secondary); }
    ${S} .color.lead { grid-template-columns: 44px 24px 1fr 48px 24px; }
    ${S} .seg { display: flex; gap: 2px; height: 24px; margin: 0 0 8px; padding: 2px; box-sizing: border-box; border-radius: 6px; background: var(--color-bg-secondary); }
    ${S} .seg button { flex: 1; min-width: 0; padding: 0 2px; border: 0; border-radius: 4px; background: none; color: var(--color-text-secondary); white-space: nowrap; }
    ${S} .seg button:hover { color: var(--color-text); }
    ${S} .seg button[aria-checked="true"] { background: var(--color-bg); color: var(--color-text); box-shadow: 0 0 0 1px var(--color-border); }
    ${S} .gbar { position: relative; height: 24px; margin: 0 0 4px; border-radius: 5px; touch-action: none; outline: 0; background: repeating-conic-gradient(#808080 0 25%, #a0a0a0 0 50%) 0 0 / 8px 8px; }
    ${S} .gbar .ramp { position: absolute; inset: 0; border-radius: 5px; box-shadow: inset 0 0 0 1px var(--color-border); }
    ${S} .gbar:focus-visible { box-shadow: 0 0 0 1px var(--color-border-selected, #0d99ff); }
    ${S} .gstop { position: absolute; top: 50%; width: 14px; height: 14px; margin: -7px 0 0 -7px; box-sizing: border-box; border: 2px solid #fff; border-radius: 4px; box-shadow: 0 0 0 1px rgb(0 0 0 / 0.35), 0 1px 3px rgb(0 0 0 / 0.35); }
    ${S} .gstop.on { box-shadow: 0 0 0 2px var(--color-border-selected, #0d99ff), 0 1px 3px rgb(0 0 0 / 0.35); }
    [data-ligma-gradient="handles"] svg { position: absolute; inset: 0; width: 100%; height: 100%; overflow: visible; pointer-events: none; }
    [data-ligma-gradient="handles"] line { stroke: #fff; stroke-width: 1.5; filter: drop-shadow(0 0 1px rgb(0 0 0 / 0.6)); }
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
  const MINUS = '<svg width="24" height="24" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M7.5 12H16.5" stroke="currentColor" stroke-linecap="round"/></svg>';

  // Presses go through the router below, ahead of Figma: an element with
  // `press(event)` starts a drag of its own
  let dragging = null;
  const drag = (event, move, end) => {
    event.preventDefault();
    try {
      event.target.setPointerCapture(event.pointerId);
    } catch {}
    const held = {
      move,
      end: () => {
        if (dragging !== held) return;
        dragging = null;
        end?.();
      },
    };
    dragging = held;
    event.target.addEventListener("lostpointercapture", held.end, { once: true });
  };

  // A slider as Figma's, its value in a field beside it, dragged across or
  // typed in. `set(value, done)`, `done` once it's let go
  const slider = (label, { min, max, step = 1, unit = "", def }, get, set) => {
    const track = element("div", { className: "track", tabIndex: 0 });
    track.setAttribute("role", "slider");
    track.setAttribute("aria-label", label);
    const fill = track.appendChild(element("div", { className: "fill" }));
    const knob = track.appendChild(element("div", { className: "knob" }));
    const round = (value) => clamp(Math.round(value / step) * step, min, max);
    const valueAt = (event) => {
      const box = track.getBoundingClientRect();
      return round(min + ((event.clientX - box.left - 8) / (box.width - 16)) * (max - min));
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
    const field = element("input", { type: "text", className: "value", spellcheck: false, autocomplete: "off" });
    field.setAttribute("aria-label", label);
    const typed = () => {
      const value = Number.parseFloat(field.value);
      if (Number.isFinite(value)) set(round(value), true);
      else field.value = `${get().toFixed(digits)}${unit}`;
    };
    field.addEventListener("change", typed);
    field.key = (event) => {
      if (event.key === "Enter") {
        typed();
        field.blur();
        return true;
      }
      return false;
    };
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
    const row = element("div", { className: "row" }, name, track, field);
    row.show = () => {
      const at = (get() - min) / (max - min);
      knob.style.left = `calc(8px + (100% - 16px) * ${at})`;
      fill.style.width = `calc((100% - 16px) * ${at} + 16px)`;
      track.setAttribute("aria-valuenow", String(get()));
      if (document.activeElement !== field) field.value = `${get().toFixed(digits)}${unit}`;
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
  const head = (title, ...end) => element("div", { className: "head" }, element("span", { className: "title", textContent: title }), element("span", { className: "tag", textContent: "Ligma" }), element("div", { className: "end" }, ...end));

  // Grain's own controls, for both kinds of section
  const grainControls = (get, set) => {
    const amount = slider("Amount", { min: 0, max: 100, unit: "%", def: 100 }, () => get().amount, (value, done) => set({ ...get(), amount: value }, done));
    const size = slider("Size", { min: 0.1, max: 4, step: 0.05, unit: "px", def: 0.25 }, () => get().size, (value, done) => set({ ...get(), size: value }, done));
    const shuffle = element("button", { type: "button", className: "text", textContent: "Shuffle" });
    shuffle.title = "Scatter the grain another way";
    shuffle.addEventListener("click", () => set({ ...get(), seed: (Math.random() * 2 ** 31) | 0 }, true));
    const box = element("div", {}, amount, size);
    box.show = () => {
      box.hidden = !get().on;
      shuffle.hidden = !get().on;
      amount.show();
      size.show();
    };
    return { box, shuffle };
  };

  const hex = ({ r, g, b }) => [r, g, b].map((v) => Math.round(clamp(v, 0, 1) * 255).toString(16).padStart(2, "0")).join("").toUpperCase();
  const fromHex = (text) => {
    let digits = text.trim().replace(/^#/, "");
    if (digits.length === 3) digits = [...digits].map((d) => d + d).join("");
    if (!/^[0-9a-f]{6}$/i.test(digits)) return null;
    return { r: parseInt(digits.slice(0, 2), 16) / 255, g: parseInt(digits.slice(2, 4), 16) / 255, b: parseInt(digits.slice(4, 6), 16) / 255 };
  };
  const css = ({ r, g, b, a = 1 }) => `rgb(${Math.round(r * 255)} ${Math.round(g * 255)} ${Math.round(b * 255)} / ${a})`;

  // ---------- Editing ----------

  // The open edit, `{ kind, node, list, index, def, hash, ui }`: `switch`
  // for one of Figma's gradients, `grain` or `points` for Ligma's. Each
  // editor's `def` is ahead of the file while something's dragged
  let edit = null;

  // Each change puts a new image in: quick small ones while a control
  // moves, the full one once it stops. One at a time, the latest wins
  const request = (current, def, quick = performance.now() - (current.changedAt ?? -1e9) < 350) => {
    current.changedAt = performance.now();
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
      api()?.notify(String(error?.message ?? error).includes("too") ? "Couldn't keep the gradient on the layer" : "Couldn't make the gradient", { error: true, timeout: 2500 });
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
    return true;
  };
  const finish = async (current) => {
    if (!current || current.ended) return;
    current.ended = true;
    clearTimeout(current.fullTimer);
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
      figma.notify("Couldn't make the gradient", { error: true, timeout: 2500 });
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
  // And off: Figma's own gradient back, as the editor left it
  const grainOff = async (current) => {
    const { node, list, index } = current;
    // The last change goes in first, so undo steps stay in order
    while (current.busy) await new Promise((resolve) => setTimeout(resolve, 30));
    const paints = [...paintsOf(node, list)];
    const image = paints[index];
    if (paints[index]?.imageHash !== current.hash) return;
    paints[index] = { ...current.def.paint, opacity: image.opacity ?? 1, blendMode: image.blendMode ?? "NORMAL", visible: image.visible !== false };
    current.want = null;
    current.quick = false;
    node[list] = paints;
    keepMade(node, madeOn(node));
    try {
      api()?.commitUndo();
    } catch {}
  };

  // ---------- The grain switch, under Figma's gradient stops ----------

  const switchSection = (current) => {
    const section = element("div");
    section.dataset.ligmaGradient = "section";
    const on = toggle("Grain", () => false, () => grainOn(current.node, current.list, current.index));
    on.title = "Make the gradient of grains";
    section.append(head("Grain", on));
    section.show = () => on.show();
    return section;
  };

  // ---------- Shared by Ligma's editors ----------

  // The canvas's view, for the handles over it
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
  // Handles over the canvas, where the layer is, right after Figma's
  // canvas in the page, so its panels and the picker stay over them.
  // `spots()` gives `{ x, y, color, on }` in the layer's box, `press(i,
  // event)` starts a drag of one, `line` joins the first two
  const canvasHandles = (current, spots, press, line = false) => {
    const handles = element("div");
    handles.dataset.ligmaGradient = "handles";
    const NS = "http://www.w3.org/2000/svg";
    const path = document.createElementNS(NS, "svg");
    const stroke = document.createElementNS(NS, "line");
    path.append(stroke);
    if (line) handles.append(path);
    const dots = [];
    // A pointer's place in the layer's box
    const layerPoint = (event) => {
      const figma = api();
      const canvas = figmaCanvas();
      if (!figma || !canvas) return [0, 0];
      const rect = canvas.getBoundingClientRect();
      const view = figma.viewport.bounds;
      const zoom = figma.viewport.zoom;
      const ax = view.x + (event.clientX - rect.left) / zoom;
      const ay = view.y + (event.clientY - rect.top) / zoom;
      const [[a, c, e], [b, d, f]] = current.node.absoluteTransform;
      const det = a * d - b * c || 1;
      return [((d * (ax - e) - c * (ay - f)) / det) / current.node.width, ((a * (ay - f) - b * (ax - e)) / det) / current.node.height];
    };
    let frame = 0;
    const place = () => {
      frame = requestAnimationFrame(place);
      const figma = api();
      const canvas = figmaCanvas();
      if (!figma || !canvas || current.node.removed) return;
      if (handles.previousElementSibling !== canvas) canvas.after(handles);
      const rect = canvas.getBoundingClientRect();
      Object.assign(handles.style, { left: `${rect.left}px`, top: `${rect.top}px`, width: `${rect.width}px`, height: `${rect.height}px` });
      const view = figma.viewport.bounds;
      const zoom = figma.viewport.zoom;
      const [[a, c, e], [b, d, f]] = current.node.absoluteTransform;
      const { width, height } = current.node;
      const all = spots();
      while (dots.length < all.length) {
        const dot = handles.appendChild(element("div", { className: "dot", tabIndex: -1 }));
        dot.dataset.ligmaGradient = "dot";
        dot.press = (event) => {
          dot.focus({ preventScroll: true });
          press(dots.indexOf(dot), event);
        };
        dot.key = (event) => handles.key?.(event);
        dots.push(dot);
      }
      while (dots.length > all.length) dots.pop().remove();
      const screen = all.map((spot) => [(a * spot.x * width + c * spot.y * height + e - view.x) * zoom, (b * spot.x * width + d * spot.y * height + f - view.y) * zoom]);
      all.forEach((spot, i) => {
        const dot = dots[i];
        dot.style.left = `${screen[i][0]}px`;
        dot.style.top = `${screen[i][1]}px`;
        dot.style.background = css(spot.color);
        dot.classList.toggle("on", !!spot.on);
      });
      if (line && screen.length >= 2) {
        for (const [name, value] of [["x1", screen[0][0]], ["y1", screen[0][1]], ["x2", screen[1][0]], ["y2", screen[1][1]]]) stroke.setAttribute(name, String(value));
      }
    };
    frame = requestAnimationFrame(place);
    return {
      element: handles,
      layerPoint,
      cleanup: () => {
        cancelAnimationFrame(frame);
        handles.remove();
      },
    };
  };

  // A color's row: its swatch for the system's picker, hex and opacity,
  // and a button to remove what it's the color of. `set(color, done)`
  const colorRow = (what, get, set, remove, lead = null) => {
    const native = element("input", { type: "color" });
    const swatch = element("button", { type: "button", className: "swatch" }, native);
    swatch.setAttribute("aria-label", `${what} color`);
    native.addEventListener("input", () => {
      const color = fromHex(native.value);
      if (color) set({ ...get(), ...color }, false);
    });
    native.addEventListener("change", () => set(get(), true));
    const hexField = element("input", { type: "text", className: "value hex", spellcheck: false, autocomplete: "off" });
    hexField.setAttribute("aria-label", `${what} color hex`);
    hexField.addEventListener("change", () => {
      const color = fromHex(hexField.value);
      if (color) set({ ...get(), ...color }, true);
      else row.show();
    });
    const alpha = element("input", { type: "text", className: "value", spellcheck: false, autocomplete: "off" });
    alpha.setAttribute("aria-label", `${what} opacity`);
    alpha.addEventListener("change", () => {
      const value = Number.parseFloat(alpha.value);
      if (Number.isFinite(value)) set({ ...get(), a: clamp(value, 0, 100) / 100 }, true);
      else row.show();
    });
    for (const field of [hexField, alpha]) {
      field.key = (event) => {
        if (event.key !== "Enter") return false;
        field.dispatchEvent(new Event("change"));
        field.blur();
        return true;
      };
    }
    const drop = element("button", { type: "button", className: "icon" }, svg(MINUS));
    drop.setAttribute("aria-label", `Remove ${what.toLowerCase()}`);
    drop.title = `Remove ${what.toLowerCase()}`;
    drop.addEventListener("click", () => remove());
    const row = element("div", { className: lead ? "color lead" : "color" }, lead, swatch, hexField, alpha, drop);
    row.show = (removable) => {
      const color = get();
      swatch.style.background = css(color);
      if (document.activeElement !== native) native.value = `#${hex(color).toLowerCase()}`;
      if (document.activeElement !== hexField) hexField.value = hex(color);
      if (document.activeElement !== alpha) alpha.value = `${Math.round((color.a ?? 1) * 100)}%`;
      drop.disabled = !removable;
    };
    return row;
  };

  const segmented = (label, options, get, set) => {
    const seg = element("div", { className: "seg" });
    seg.setAttribute("role", "radiogroup");
    seg.setAttribute("aria-label", label);
    const buttons = options.map(([id, text]) => {
      const button = seg.appendChild(element("button", { type: "button", textContent: text }));
      button.setAttribute("role", "radio");
      button.addEventListener("click", () => set(id));
      return button;
    });
    seg.show = () => buttons.forEach((button, i) => button.setAttribute("aria-checked", String(options[i][0] === get())));
    return seg;
  };

  // Changes show at once in the editor and over the canvas, and go into
  // the file as images, quick ones while something's dragged
  const changer = (current, section) => (next, done) => {
    current.def = next;
    section.show();
    if (done) request(current, next, false);
    else if (performance.now() - (current.liveAt ?? 0) > 250) {
      current.liveAt = performance.now();
      request(current, next, true);
    }
  };

  // The grain's switch, its controls and Shuffle, for both editors.
  // `off()` for a grainy gradient, which grain off turns back into Figma's
  const grainPart = (current, change, off = null) => {
    const grainSwitch = toggle(
      "Grain",
      () => grainOf(current.def.grain).on,
      (value) => (off && !value ? off() : change({ ...current.def, grain: { ...grainOf(current.def.grain), on: value } }, true)),
    );
    const { box, shuffle } = grainControls(
      () => grainOf(current.def.grain),
      (grain, done) => change({ ...current.def, grain }, done),
    );
    const top = element("div", { className: "head" }, element("span", { className: "title", textContent: "Grain" }), element("div", { className: "end" }, shuffle, grainSwitch));
    const part = element("div", {}, top, box);
    part.show = () => {
      grainSwitch.show();
      box.show();
    };
    return part;
  };

  // ---------- The gradient editor, for a grainy gradient ----------

  const TYPE_OPTIONS = [
    ["GRADIENT_LINEAR", "Linear"],
    ["GRADIENT_RADIAL", "Radial"],
    ["GRADIENT_ANGULAR", "Angular"],
    ["GRADIENT_DIAMOND", "Diamond"],
  ];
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

  const gradientSection = (current) => {
    const section = element("div");
    section.dataset.ligmaGradient = "section";
    let picked = 0;
    const def = () => current.def;
    const change = changer(current, section);
    const stops = () => def().paint.gradientStops;
    const withPaint = (paint) => ({ ...def(), paint });
    const withStops = (list) => withPaint({ ...def().paint, gradientStops: list });
    const withStop = (i, stop) => withStops(stops().map((each, j) => (j === i ? stop : each)));
    const reshape = (from, to) => {
      current.handles = { from, to };
      return withPaint({ ...def().paint, gradientTransform: transformOf(def().paint.type, from, to) });
    };
    const remove = () => {
      if (stops().length <= 2) return;
      change(withStops(stops().filter((_, j) => j !== picked)), true);
    };

    const type = segmented(
      "Type",
      TYPE_OPTIONS,
      () => def().paint.type,
      (next) => {
        const { from, to } = current.handles;
        change(withPaint({ ...def().paint, type: next, gradientTransform: transformOf(next, from, to) }), true);
      },
    );
    // Flip, as Figma's: the stops run the other way
    const flip = element("button", { type: "button", className: "text", textContent: "Flip" });
    flip.title = "Flip gradient";
    flip.addEventListener("click", () => change(withStops(stops().map((stop) => ({ ...stop, position: 1 - stop.position }))), true));

    // The stops, on a bar of the gradient: press it to add one, drag one
    // along it to move it
    const bar = element("div", { className: "gbar", tabIndex: 0 });
    bar.setAttribute("aria-label", "Gradient stops");
    const ramp = bar.appendChild(element("div", { className: "ramp" }));
    const markers = [];
    const positionAt = (event) => {
      const box = bar.getBoundingClientRect();
      return Math.round(clamp((event.clientX - box.left - 7) / Math.max(1, box.width - 14), 0, 1) * 1000) / 1000;
    };
    bar.press = (event) => {
      bar.focus({ preventScroll: true });
      const hit = event.target.closest?.(".gstop");
      if (hit) picked = markers.indexOf(hit);
      else {
        const position = positionAt(event);
        picked = stops().length;
        change(withStops([...stops(), { position, color: stopColorAt(stops(), position) }]), true);
      }
      section.show();
      const i = picked;
      drag(
        event,
        (event) => change(withStop(i, { ...stops()[i], position: positionAt(event) }), false),
        () => change(def(), true),
      );
    };
    bar.key = (event) => {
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

    const position = element("input", { type: "text", className: "value", spellcheck: false, autocomplete: "off" });
    position.setAttribute("aria-label", "Stop position");
    position.addEventListener("change", () => {
      const value = Number.parseFloat(position.value);
      if (Number.isFinite(value)) change(withStop(picked, { ...stops()[picked], position: clamp(value, 0, 100) / 100 }), true);
      else section.show();
    });
    position.key = (event) => {
      if (event.key !== "Enter") return false;
      position.dispatchEvent(new Event("change"));
      position.blur();
      return true;
    };
    const color = colorRow(
      "Stop",
      () => stops()[picked].color,
      (next, done) => change(withStop(picked, { ...stops()[picked], color: next }), done),
      remove,
      position,
    );
    const grain = grainPart(current, change, () => grainOff(current));
    section.append(head("Gradient", flip), type, bar, color, grain);

    // Its handles on the canvas: the start and end of a linear one, the
    // center and edge of the rest, each the color of its end of the stops
    const ends = () => {
      const sorted = [...stops()].sort((p, q) => p.position - q.position);
      return [sorted[0].color, sorted[sorted.length - 1].color];
    };
    const canvas = canvasHandles(
      current,
      () => {
        const [first, last] = ends();
        return [
          { ...current.handles.from, color: first, on: true },
          { ...current.handles.to, color: last },
        ];
      },
      (i, event) => {
        drag(
          event,
          (event) => {
            const [x, y] = canvas.layerPoint(event);
            const { from, to } = current.handles;
            change(i === 0 ? reshape({ x, y }, to) : reshape(from, { x, y }), false);
          },
          () => change(def(), true),
        );
      },
      true,
    );

    section.show = () => {
      picked = clamp(picked, 0, stops().length - 1);
      type.show();
      ramp.style.background = rampCss(stops());
      while (markers.length < stops().length) markers.push(bar.appendChild(element("div", { className: "gstop" })));
      while (markers.length > stops().length) markers.pop().remove();
      stops().forEach((stop, i) => {
        markers[i].style.left = `calc(7px + (100% - 14px) * ${stop.position})`;
        markers[i].style.background = css(stop.color);
        markers[i].classList.toggle("on", i === picked);
      });
      if (document.activeElement !== position) position.value = `${Math.round(stops()[picked].position * 100)}%`;
      color.show(stops().length > 2);
      grain.show();
    };
    section.cleanup = canvas.cleanup;
    return section;
  };

  // ---------- The multi-point editor ----------

  const pointsSection = (current) => {
    const section = element("div");
    section.dataset.ligmaGradient = "section";
    let picked = 0;
    const def = () => current.def;
    const change = changer(current, section);
    const withPoint = (i, point) => ({ ...def(), points: def().points.map((each, j) => (j === i ? point : each)) });
    const addAt = (x, y) => {
      const out = [0, 0, 0, 0];
      samplerOf({ ...def(), grain: null }).smooth(x, y, out);
      picked = def().points.length;
      change({ ...def(), points: [...def().points, { x, y, color: { r: out[0], g: out[1], b: out[2], a: out[3] } }] }, true);
    };
    const remove = () => {
      if (def().points.length <= 2) return;
      change({ ...def(), points: def().points.filter((_, j) => j !== picked) }, true);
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
      const step = (event.shiftKey ? 10 : 1) / Math.max(def().w, def().h);
      change(withPoint(picked, { ...point, x: clamp(point.x + by[0] * step, 0, 1), y: clamp(point.y + by[1] * step, 0, 1) }), true);
      return true;
    };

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
      const hit = event.target.closest?.(".dot");
      if (hit) {
        picked = dots.indexOf(hit);
        section.show();
      } else {
        const [x, y] = at(event);
        addAt(clamp(x, 0, 1), clamp(y, 0, 1));
      }
      drag(event, movePoint(picked, at), () => change(def(), true));
    };
    pad.key = keys;

    const color = colorRow(
      "Point",
      () => def().points[picked].color,
      (next, done) => change(withPoint(picked, { ...def().points[picked], color: next }), done),
      remove,
    );
    const blend = slider("Blend", { min: 0, max: 100, def: 50 }, () => def().blend ?? 50, (value, done) => change({ ...def(), blend: value }, done));
    const grain = grainPart(current, change);
    const note = element("div", { className: "note", textContent: "Click to add a point, drag to move one" });
    section.append(head("Multi-point"), pad, note, color, blend, grain);

    // Its points on the canvas too, as After Effects' 4-Color Gradient
    // shows them
    const canvas = canvasHandles(
      current,
      () => def().points.map((point, i) => ({ ...point, on: i === picked })),
      (i, event) => {
        picked = i;
        section.show();
        drag(event, movePoint(i, (event) => canvas.layerPoint(event)), () => change(def(), true));
      },
    );
    canvas.element.key = keys;

    section.show = () => {
      const d = def();
      const points = d.points;
      picked = clamp(picked, 0, points.length - 1);
      // The pad keeps the layer's shape, within the picker's width
      const width = Math.max(120, section.clientWidth - 32 || 208);
      const height = clamp(Math.round((width * d.h) / Math.max(1, d.w)), 64, 200);
      pad.style.height = `${height}px`;
      const [pw, ph] = [Math.round(width * Math.min(2, devicePixelRatio)), Math.round(height * Math.min(2, devicePixelRatio))];
      if (preview.width !== pw || preview.height !== ph) Object.assign(preview, { width: pw, height: ph });
      // Grain drawn in the pad as it is on the layer, zoomed to fit
      preview.getContext("2d").putImageData(new ImageData(draw(d, pw, ph), pw, ph), 0, 0);
      while (dots.length < points.length) dots.push(pad.appendChild(element("div", { className: "dot" })));
      while (dots.length > points.length) dots.pop().remove();
      points.forEach((point, i) => {
        dots[i].style.background = css(point.color);
        dots[i].classList.toggle("on", i === picked);
        dots[i].style.left = `${point.x * 100}%`;
        dots[i].style.top = `${point.y * 100}%`;
      });
      color.show(points.length > 2);
      blend.show();
      grain.show();
    };
    section.cleanup = canvas.cleanup;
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

  // ---------- The fill rows ----------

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

  // ---------- Keeping up with the picker ----------

  const end = () => {
    for (const hidden of document.querySelectorAll("[data-ligma-gradient-hidden]")) delete hidden.dataset.ligmaGradientHidden;
    if (!edit) return null;
    const current = edit;
    edit = null;
    return finish(current);
  };
  const EDITORS = { switch: switchSection, grain: gradientSection, points: pointsSection };
  const begin = (kind, node, at, def, hash) => {
    edit = { kind, node, list: at.list, index: at.index, key: `${node.id}:${at.list}:${at.index}:${kind}`, def, hash, sig: def ? signature(def) : null };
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
      if (top.nextElementSibling !== edit.ui) top.after(edit.ui);
      for (let sibling = edit.ui.nextElementSibling; sibling; sibling = sibling.nextElementSibling) {
        if (!sibling.matches(OURS) && sibling.dataset.ligmaGradientHidden === undefined) sibling.dataset.ligmaGradientHidden = "";
      }
      if (edit.hash !== paint.imageHash && !edit.busy && !edit.want && !dragging) {
        // Changed by undo or someone else: the editor shows what's there
        edit.hash = paint.imageHash;
        edit.def = def;
        edit.sig = signature(def);
        if (kind === "grain") edit.handles = handlesOf(def.paint);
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
  addEventListener(
    "pointerdown",
    (event) => {
      if (!inside(event)) return;
      if (event.button === 0) {
        for (let node = event.target; node instanceof Element; node = node.parentElement) {
          if (node.press) {
            node.press(event);
            break;
          }
          if (node.matches('[data-ligma-gradient="section"], [data-ligma-gradient="handles"]')) break;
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
        if (!dragging && !inside(event)) return;
        if (type === "pointerup" || type === "pointercancel") dragging?.end();
        only(event);
      },
      true,
    );
  }
  // Clicks reach Ligma's buttons, but Figma never sees one on the menu
  // entry Ligma added to its own menu
  addEventListener("click", (event) => event.target instanceof Element && event.target.closest('[data-ligma-gradient="option"]') && only(event), true);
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
      if (!inside(event)) return;
      const handled = event.target.key?.(event);
      if (handled) event.preventDefault();
      if (handled || event.key.startsWith("Arrow") || event.key === "Delete" || event.key === "Backspace" || event.target instanceof HTMLInputElement) only(event);
    },
    true,
  );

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
