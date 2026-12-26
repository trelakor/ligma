// What scenes.js and edits.js are drawn with. capture.py runs it and them
// together in Figma's tab
const errors = [];
const rgb = (r, g, b) => ({ r, g, b });
const solid = (r, g = r, b = r, opacity = 1, more = {}) => [{ type: "SOLID", color: rgb(r, g, b), opacity, ...more }];
const stop = (position, r, g, b, a = 1) => ({ position, color: { r, g, b, a } });
const RAINBOW = [stop(0, 1, 0.3, 0.2), stop(0.35, 1, 0.8, 0.2), stop(0.65, 0.2, 0.7, 0.5), stop(1, 0.25, 0.3, 0.95)];
const TWO = [stop(0, 0.15, 0.45, 1), stop(1, 1, 0.35, 0.55)];
const gradient = (type, stops = TWO, gradientTransform = [[1, 0, 0], [0, 1, 0]], more = {}) => [{ type: `GRADIENT_${type}`, gradientStops: stops, gradientTransform, ...more }];
// The transform of a linear gradient turned by `degrees` about its middle
const turned = (degrees) => {
  const a = (degrees * Math.PI) / 180, c = Math.cos(a), s = Math.sin(a);
  return [[c, s, 0.5 - 0.5 * c - 0.5 * s], [-s, c, 0.5 + 0.5 * s - 0.5 * c]];
};
const shadow = (more = {}) => ({ type: "DROP_SHADOW", color: { r: 0, g: 0, b: 0, a: 0.4 }, offset: { x: 0, y: 6 }, radius: 12, spread: 0, visible: true, blendMode: "NORMAL", ...more });
const inner = (more = {}) => ({ ...shadow({ offset: { x: 0, y: 4 }, radius: 8, ...more }), type: "INNER_SHADOW" });
const blur = (radius, more = {}) => ({ type: "LAYER_BLUR", blurType: "NORMAL", radius, visible: true, ...more });
const behind = (radius, more = {}) => ({ type: "BACKGROUND_BLUR", blurType: "NORMAL", radius, visible: true, ...more });

// Shaders of Figma's gallery. The plugin API only takes those the file has, so
// each has to be picked once in Figma's panel first
const SHADERS = { dither: "55a4ca852373c81b69803326c5af7aa5f1af580b/8345", gooey: "21735e902a05a5a6705d9b6bed9b4f68c5073d58/603", mesh: "3f03519cd6fb9dd0902b984c6179893f45bedc85/8355" };
const shader = (which, properties = {}, more = {}) => ({ type: "SHADER", visible: true, id: SHADERS[which], properties, ...more });
// The settings the edits change: the dither's brightness, and the mesh's size
const bright = (value) => ({ "3193262262:1366395122": value });
const meshed = (value) => ({ "2849611793:731443280": value });

const put = (parent, n, x, y, w, h) => {
  parent.appendChild(n);
  if (w !== undefined) n.resize(w, h);
  n.x = x;
  n.y = y;
  return n;
};
const rect = (parent, x, y, w, h, fills = solid(0.6), more = {}) => Object.assign(put(parent, figma.createRectangle(), x, y, w, h), { fills, ...more });
const oval = (parent, x, y, w, h, fills = solid(0.6), more = {}) => Object.assign(put(parent, figma.createEllipse(), x, y, w, h), { fills, ...more });
const frame = (parent, x, y, w, h, fills = [], more = {}) => Object.assign(put(parent, figma.createFrame(), x, y, w, h), { fills, ...more });
const line = (parent, x, y, length, weight = 1, more = {}) => {
  const n = put(parent, figma.createLine(), x, y);
  n.resize(length, 0);
  return Object.assign(n, { strokes: solid(0.1), strokeWeight: weight, ...more });
};
const text = (parent, x, y, characters, fontSize = 14, more = {}) => {
  const { style = "Regular", ...rest } = more;
  const n = put(parent, figma.createText(), x, y);
  n.fontName = { family: "Inter", style };
  n.fontSize = fontSize;
  n.characters = characters;
  return Object.assign(n, { fills: solid(0.1, 0.1, 0.13), ...rest });
};
const vector = (parent, x, y, data, fills = solid(0.6), more = {}, windingRule = "NONZERO") => {
  const n = put(parent, figma.createVector(), x, y);
  n.vectorPaths = [].concat(data).map((data) => ({ windingRule, data }));
  Object.assign(n, { fills, strokes: [], ...more });
  n.x = x;
  n.y = y;
  return n;
};
const star = (parent, x, y, w, h, fills = solid(0.6), more = {}) => Object.assign(put(parent, figma.createStar(), x, y, w, h), { fills, ...more });
const group = (nodes, parent = figma.currentPage, more = {}) => Object.assign(figma.group(nodes, parent), more);
// `mask` masking `nodes`, in a group
const mask = (mask, nodes, parent = figma.currentPage, type) => {
  const g = group([mask, ...nodes], parent);
  g.insertChild(0, mask);
  mask.isMask = true;
  if (type) mask.maskType = type;
  return g;
};

// Cases side by side, five to a row. Each is drawn on the page by a function
// of its corner, 140 by 120 to draw in
const ROW = 5;
const cells = async (cases) => {
  let placed = 0;
  const page = figma.currentPage;
  for (const [name, make] of Object.entries(cases)) {
    const x = 10 + (placed % ROW) * 160, y = 10 + Math.floor(placed / ROW) * 140;
    placed++;
    const before = new Set(page.children.map((n) => n.id));
    try {
      await make(x, y, page);
    } catch (error) {
      errors.push(`${name}: ${String(error?.message ?? error).slice(0, 200)}`);
    }
    for (const n of [...page.children]) {
      if (before.has(n.id)) continue;
      n.name = name;
      // In a group, as Figma writes the name over a frame that isn't in
      // anything
      if (["FRAME", "COMPONENT", "INSTANCE"].includes(n.type)) figma.group([n], page, page.children.indexOf(n)).name = name;
    }
  }
};

// Images drawn here, so none is anyone else's
const picture = async (w, h, kind = "png", see = 1) => {
  const canvas = new OffscreenCanvas(w, h);
  const g = canvas.getContext("2d");
  const sky = g.createLinearGradient(0, 0, w, h);
  sky.addColorStop(0, `rgba(40,90,200,${see})`);
  sky.addColorStop(0.5, `rgba(250,180,90,${see})`);
  sky.addColorStop(1, `rgba(200,40,90,${see})`);
  g.fillStyle = sky;
  if (see < 1) {
    g.beginPath();
    g.ellipse(w / 2, h / 2, w * 0.46, h * 0.46, 0, 0, 7);
    g.fill();
  } else g.fillRect(0, 0, w, h);
  g.strokeStyle = "rgba(255,255,255,0.8)";
  g.lineWidth = Math.max(1, w / 100);
  for (let i = 1; i < 6; i++) {
    g.beginPath();
    g.arc(w * 0.3, h * 0.4, (i * w) / 14, 0, 7);
    g.stroke();
  }
  g.fillStyle = "rgba(20,20,40,0.85)";
  for (let i = 0; i < 12; i++) g.fillRect(w * 0.55 + (i % 4) * w * 0.1, h * 0.55 + Math.floor(i / 4) * h * 0.13, w * 0.06, h * 0.07);
  const blob = await canvas.convertToBlob({ type: `image/${kind}`, quality: 0.9 });
  return figma.createImage(new Uint8Array(await blob.arrayBuffer())).hash;
};
// An oval there whole, in rings of what's hardly there: 5 to 1 of 255 as they
// go out
const leftover = async (w, h) => {
  const canvas = new OffscreenCanvas(w, h), g = canvas.getContext("2d"), data = g.createImageData(w, h);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    const out = Math.hypot((x + 0.5) / w - 0.5, (y + 0.5) / h - 0.5) * 2;
    const ring = Math.ceil((out - 0.5) * 12);
    data.data.set(ring <= 0 ? [30, 90, 200, 255] : ring < 6 ? [255, 255, 255, 6 - ring] : [0, 0, 0, 0], (y * w + x) * 4);
  }
  g.putImageData(data, 0, 0);
  return figma.createImage(new Uint8Array(await (await canvas.convertToBlob({ type: "image/png" })).arrayBuffer())).hash;
};
const image = (imageHash, scaleMode = "FILL", more = {}) => [{ type: "IMAGE", imageHash, scaleMode, ...more }];
const LOREM = "A long time ago a designer drew a button. Then another, and soon the whole page was full of buttons, none of them quite lined up";

// A card as apps have them
const card = (parent, x, y, w = 200, h = 120, hue = 0) => {
  const f = frame(parent, x, y, w, h, solid(1), { cornerRadius: 12, strokes: solid(0.88, 0.89, 0.92), strokeWeight: 1, effects: [shadow({ color: { r: 0.1, g: 0.1, b: 0.2, a: 0.12 }, offset: { x: 0, y: 2 }, radius: 8 })], name: "card" });
  const tint = [[0.2, 0.45, 1], [1, 0.4, 0.3], [0.15, 0.7, 0.45], [0.6, 0.35, 0.95]][hue % 4];
  oval(f, 12, 12, 28, 28, solid(...tint));
  text(f, 50, 11, ["Revenue", "Sessions", "Retention", "Feedback"][hue % 4], 12, { style: "Semi Bold" });
  text(f, 50, 27, "Last 30 days", 10, { fills: solid(0.5, 0.5, 0.56) });
  line(f, 0, 52, w, 1, { strokes: solid(0.92, 0.92, 0.94) });
  for (let i = 0; i < 8; i++) {
    const tall = ((i * 37) % 40) + 4;
    rect(f, 14 + i * ((w - 28) / 8), h - 10 - tall, (w - 28) / 8 - 4, tall, solid(...tint, 0.35 + i * 0.08), { topLeftRadius: 2, topRightRadius: 2 });
  }
  return f;
};

// What an edit makes that's the whole file's and not a page's
const tidy = async () => {
  const made = [...figma.root.children.filter((p) => p.name === "__visual too"), ...(await figma.getLocalPaintStylesAsync()), ...(await figma.getLocalTextStylesAsync()), ...(await figma.getLocalEffectStylesAsync()), ...(await figma.variables.getLocalVariableCollectionsAsync())];
  for (const n of made) if (n.name.startsWith("__visual")) n.remove();
};

// A page of their own, emptied
const start = async () => {
  await figma.loadAllPagesAsync?.();
  let page = figma.root.children.find((p) => p.name === "__visual");
  if (!page) {
    page = figma.createPage();
    page.name = "__visual";
  }
  await figma.setCurrentPageAsync(page);
  for (const n of [...page.children]) n.remove();
  await tidy();
  page.backgrounds = solid(0.93, 0.93, 0.95);
  figma.currentPage.selection = [];
  for (const style of ["Regular", "Medium", "Semi Bold", "Bold", "Italic", "Thin", "Black"]) await figma.loadFontAsync({ family: "Inter", style });
};
