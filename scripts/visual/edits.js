// Edits the visual tests play back, as Figma sends them: what's on the page
// first, then what's done to it a step at a time. Once all of it's drawn
// the canvas has to look as if it had been opened that way, with nothing
// left over from before
const busy = (p) => {
  // Something around what's edited, to show what's left over on it
  for (let i = 0; i < 12; i++) rect(p, (i % 4) * 200, Math.floor(i / 4) * 230, 180, 210, gradient("LINEAR", i % 2 ? RAINBOW : TWO), { opacity: 0.35 });
};
// A component there, and a copy of it
const made = (p, x, y, w, h, fills = [], more = {}) => Object.assign(put(p, figma.createComponent(), x, y, w, h), { fills, ...more });
const copy = (component, parent, x = 0, y = 0) => put(parent, component.createInstance(), x, y);
const tiled = (source, more = {}) => [{ type: "PATTERN", sourceNodeId: source.id, tileType: "RECTANGULAR", scalingFactor: 1, spacing: { x: 0, y: 0 }, horizontalAlignment: "START", ...more }];
const ring = (count, offset) => ({ type: "REPEAT", repeatType: "RADIAL", count, unitType: "PIXELS", offset });
// What's drawn from something else, all in one group: a pattern, emoji, a
// squeezed photo, masks in masks and a ring
const everything = async (p, x, y) => {
  const source = frame(p, 2000, 0, 20, 20, solid(1, 0.8, 0.5));
  oval(source, 4, 4, 12, 12, solid(0.2, 0.3, 0.8));
  group([source]);
  const a = rect(p, x, y, 150, 110, solid(1), { cornerRadius: 16 });
  await a.setFillsAsync(tiled(source));
  const b = text(p, x + 170, y, "Hey 🎉🍕", 40, { style: "Bold" });
  const c = rect(p, x + 170, y + 60, 180, 30, image(await picture(600, 400), "CROP", { imageTransform: [[1, 0, 0], [0, 1, 0]] }));
  const inside = mask(oval(p, x, y + 130, 140, 140, solid(0)), [rect(p, x, y + 130, 150, 150, gradient("ANGULAR", RAINBOW))], p);
  const d = mask(star(p, x, y + 130, 150, 150, solid(0)), [inside], p);
  const n = rect(p, x + 250, y + 170, 24, 40, solid(0.9, 0.3, 0.4), { cornerRadius: 8, effects: [shadow({ radius: 6 })] });
  return group([a, b, c, d, figma.transformGroup([n], p, p.children.length, [ring(9, 40)])], p);
};
const EDITS = {
  move: [
    (p) => { busy(p); return { n: rect(p, 100, 100, 160, 120, solid(0.1, 0.7, 0.4)) }; },
    ...Array.from({ length: 8 }, (_, i) => ({ n }) => { n.x = 100 + i * 47.3; n.y = 100 + i * 31.7; }),
  ],
  "move with a shadow": [
    (p) => { busy(p); return { n: rect(p, 100, 100, 160, 120, solid(1), { cornerRadius: 16, effects: [shadow({ radius: 40, offset: { x: 0, y: 20 } })] }) }; },
    ...Array.from({ length: 6 }, (_, i) => ({ n }) => { n.x = 100 + i * 70; n.y = 100 + i * 25; }),
  ],
  "move a frame of things": [
    (p) => { busy(p); const n = group([card(p, 60, 60, 240, 160, 0)]); return { n }; },
    ...Array.from({ length: 6 }, (_, i) => ({ n }) => { n.x = 60 + i * 60; n.y = 60 + i * 40; }),
  ],
  "move off the view and back": [
    (p) => { busy(p); return { n: oval(p, 200, 200, 200, 200, solid(0.9, 0.3, 0.2)) }; },
    ({ n }) => { n.x = 5000; },
    ({ n }) => { n.x = 300; },
  ],
  "move under a blur": [
    (p) => { busy(p); const n = oval(p, 60, 200, 120, 120, solid(0.95, 0.2, 0.3)); rect(p, 200, 100, 340, 300, solid(1, 1, 1, 0.25), { cornerRadius: 24, effects: [behind(24)] }); return { n }; },
    ...Array.from({ length: 7 }, (_, i) => ({ n }) => { n.x = 60 + i * 80; }),
  ],
  "move what blurs": [
    (p) => { busy(p); oval(p, 200, 180, 160, 160, solid(0.95, 0.2, 0.3)); return { n: rect(p, 40, 60, 220, 180, solid(1, 1, 1, 0.25), { cornerRadius: 24, effects: [behind(16)] }) }; },
    ...Array.from({ length: 6 }, (_, i) => ({ n }) => { n.x = 40 + i * 70; n.y = 60 + i * 40; }),
    ({ n }) => { n.resize(120, 260); },
    ({ n }) => { n.rotation = 25; },
    ({ n }) => { n.effects = [behind(40)]; },
  ],
  "shader settings": [
    (p) => { busy(p); return { n: rect(p, 120, 100, 300, 220, solid(0.2, 0.4, 0.9), { cornerRadius: 20, effects: [shader("dither")] }) }; },
    ...[90, 70, 40, 60, 120].map((value) => ({ n }) => { n.effects = [shader("dither", bright(value))]; }),
  ],
  "shader picked": [
    (p) => { busy(p); return { n: rect(p, 120, 100, 300, 220, gradient("LINEAR", RAINBOW), { cornerRadius: 20 }) }; },
    ({ n }) => { n.effects = [shader("dither")]; },
    ({ n }) => { n.effects = [shader("gooey")]; },
    ({ n }) => { n.effects = [shader("dither"), shadow()]; },
    ({ n }) => { n.effects = [shader("dither"), shader("gooey")]; },
    ({ n }) => { n.effects = [shader("gooey", {}, { visible: false })]; },
    ({ n }) => { n.effects = []; },
  ],
  "move a shader": [
    (p) => { busy(p); return { n: rect(p, 60, 60, 240, 180, solid(0.9, 0.4, 0.3), { cornerRadius: 20, effects: [shader("dither")] }) }; },
    ...Array.from({ length: 6 }, (_, i) => ({ n }) => { n.x = 60 + i * 60.5; n.y = 60 + i * 45.25; }),
    ({ n }) => { n.rotation = 20; },
  ],
  "resize a shader": [
    (p) => { busy(p); return { n: rect(p, 100, 100, 200, 160, solid(0.3, 0.7, 0.5), { effects: [shader("dither")] }) }; },
    ...[[240, 180], [330, 260], [420, 120], [60, 60], [300, 300]].map(([w, h]) => ({ n }) => { n.resize(w, h); }),
  ],
  "edit under a shader": [
    (p) => { busy(p); const f = frame(p, 100, 80, 360, 280, solid(1), { cornerRadius: 24, clipsContent: true, effects: [shader("dither")] }); return { n: oval(f, 30, 60, 140, 140, solid(0.9, 0.2, 0.4)), t: text(f, 30, 20, "Under it", 28) }; },
    ...Array.from({ length: 4 }, (_, i) => ({ n }) => { n.x = 60 + i * 50; }),
    ({ t }) => { t.characters = "Under it, typed"; },
  ],
  "shader fill": [
    (p) => { busy(p); return { n: rect(p, 120, 100, 300, 220, solid(0.2, 0.4, 0.9), { cornerRadius: 20 }) }; },
    ({ n }) => { n.fills = [shader("mesh")]; },
    ...[40, 220].map((value) => ({ n }) => { n.fills = [shader("mesh", meshed(value))]; }),
    ({ n }) => { n.x = 200; n.y = 160; },
    ({ n }) => { n.resize(220, 300); },
    ({ n }) => { n.fills = [...solid(0.9, 0.8, 0.2), shader("mesh", {}, { opacity: 0.5 })]; },
    ({ n }) => { n.fills = solid(0.2, 0.4, 0.9); },
  ],
  "move under a blend": [
    (p) => { busy(p); const n = rect(p, 60, 150, 140, 140, solid(0.2, 0.8, 0.5)); rect(p, 220, 80, 300, 300, gradient("RADIAL", RAINBOW), { blendMode: "DIFFERENCE" }); return { n }; },
    ...Array.from({ length: 6 }, (_, i) => ({ n }) => { n.x = 60 + i * 75; }),
  ],
  "move under glass": [
    (p) => { busy(p); const n = rect(p, 60, 180, 140, 60, solid(0.1, 0.2, 0.8)); const g = frame(p, 220, 100, 280, 240, solid(1, 1, 1, 0.1), { cornerRadius: 40, effects: [{ type: "GLASS", visible: true, lightIntensity: 0.6, lightAngle: 45, refraction: 0.7, depth: 24, dispersion: 0.2, radius: 6 }] }); group([g]); return { n }; },
    ...Array.from({ length: 5 }, (_, i) => ({ n }) => { n.x = 60 + i * 90; }),
  ],
  "move a mask": [
    (p) => { busy(p); const n = oval(p, 100, 100, 160, 160, solid(0)); mask(n, [rect(p, 60, 60, 500, 400, gradient("ANGULAR", RAINBOW))], p); return { n }; },
    ...Array.from({ length: 5 }, (_, i) => ({ n }) => { n.x = 100 + i * 50; n.y = 100 + i * 30; }),
  ],
  resize: [
    (p) => { busy(p); return { n: rect(p, 80, 80, 100, 100, solid(0.2, 0.3, 0.9), { cornerRadius: 20, strokes: solid(0.1), strokeWeight: 4 }) }; },
    ...[[180, 120], [320, 60], [40, 300], [1, 1], [400, 300], [220.5, 140.25]].map(([w, h]) => ({ n }) => n.resize(w, h)),
  ],
  "resize what clips": [
    (p) => { busy(p); const n = frame(p, 60, 60, 300, 260, solid(1), { clipsContent: true, cornerRadius: 24 }); oval(n, 60, 40, 300, 300, gradient("RADIAL", RAINBOW)); text(n, 20, 20, "Clipped here", 30, { style: "Bold" }); group([n]); return { n }; },
    ...[[200, 260], [420, 100], [120, 400], [300, 300]].map(([w, h]) => ({ n }) => n.resizeWithoutConstraints(w, h)),
  ],
  recolor: [
    (p) => { busy(p); return { n: rect(p, 120, 120, 300, 240, solid(1, 0, 0)), t: text(p, 140, 400, "Recolored", 48, { style: "Bold" }) }; },
    ({ n, t }) => { n.fills = solid(0, 0.6, 0.2); t.fills = solid(0.9, 0.1, 0.5); },
    ({ n }) => { n.fills = gradient("LINEAR", RAINBOW); },
    ({ n }) => { n.fills = gradient("ANGULAR", TWO); },
    ({ n }) => { n.fills = []; },
    ({ n, t }) => { n.fills = solid(0.2, 0.2, 0.9, 0.5); t.fills = gradient("LINEAR"); },
  ],
  "scrub a gradient": [
    (p) => { busy(p); return { n: rect(p, 120, 120, 340, 260, gradient("LINEAR", RAINBOW)) }; },
    ...Array.from({ length: 6 }, (_, i) => ({ n }) => { n.fills = gradient(["LINEAR", "RADIAL"][i % 2], [stop(0, 1, 0.3, 0.2), stop(0.1 + i * 0.12, 0.2, 0.9, 0.4), stop(1, 0.2, 0.2, 0.9)], turned(i * 20)); }),
  ],
  opacity: [
    (p) => { busy(p); return { n: group([card(p, 100, 100, 260, 180, 1)]) }; },
    ...[0.7, 0.35, 0, 0.5, 1].map((opacity) => ({ n }) => { n.opacity = opacity; }),
  ],
  "hide and show": [
    (p) => { busy(p); return { n: group([card(p, 100, 100, 260, 180, 2)]), m: oval(p, 300, 240, 160, 160, solid(0.9, 0.5, 0.1), { effects: [shadow()] }) }; },
    ({ n }) => { n.visible = false; },
    ({ m }) => { m.visible = false; },
    ({ n }) => { n.visible = true; },
    ({ m, n }) => { m.visible = true; n.visible = false; },
  ],
  reorder: [
    (p) => { busy(p); return { all: Array.from({ length: 5 }, (_, i) => rect(p, 80 + i * 50, 80 + i * 40, 220, 180, solid(0.2 + i * 0.18, 0.5, 1 - i * 0.2))) }; },
    ({ all }, p) => p.appendChild(all[0]),
    ({ all }, p) => p.insertChild(0, all[3]),
    ({ all }, p) => p.appendChild(all[2]),
    ({ all }, p) => { for (const n of [...all].reverse()) p.appendChild(n); },
  ],
  "add and delete": [
    (p) => { busy(p); return { made: [] }; },
    ({ made }, p) => { for (let i = 0; i < 30; i++) made.push(oval(p, (i % 10) * 70, 40 + Math.floor(i / 10) * 90, 60, 60, solid((i % 5) * 0.2, 0.4, 0.8))); },
    ({ made }) => { made.forEach((n, i) => i % 3 === 0 && n.remove()); },
    ({ made }, p) => { card(p, 200, 200, 300, 200, 3); },
    ({ made }) => { for (const n of made) if (!n.removed) n.remove(); },
  ],
  "delete all of it": [
    (p) => { busy(p); card(p, 100, 100); text(p, 100, 300, "Gone soon", 60, { style: "Black" }); return {}; },
    (_, p) => { for (const n of [...p.children]) n.remove(); },
    (_, p) => { rect(p, 200, 200, 200, 200, solid(0.3, 0.6, 0.9)); },
  ],
  type: [
    (p) => { busy(p); return { t: text(p, 60, 100, "T", 56, { style: "Bold" }) }; },
    ...["Ty", "Typ", "Type", "Type f", "Type fast\nthen", "Type fast\nthen faster", "Type"].map((characters) => ({ t }) => { t.characters = characters; }),
  ],
  "text size": [
    (p) => { busy(p); return { t: text(p, 60, 100, "Sized", 12) }; },
    ...[16, 40, 120, 9, 64].map((size) => ({ t }) => { t.fontSize = size; }),
    ({ t }) => { t.fontName = { family: "Inter", style: "Black" }; },
  ],
  "corner radius": [
    (p) => { busy(p); return { n: rect(p, 100, 100, 300, 220, solid(0.15, 0.15, 0.2)) }; },
    ...[4, 30, 110, 0].map((cornerRadius) => ({ n }) => { n.cornerRadius = cornerRadius; }),
    ({ n }) => { n.topLeftRadius = 80; n.bottomRightRadius = 30; },
  ],
  stroke: [
    (p) => { busy(p); return { n: star(p, 140, 100, 260, 260, solid(1, 0.85, 0.3)) }; },
    ({ n }) => { n.strokes = solid(0.2, 0.2, 0.6); n.strokeWeight = 4; },
    ({ n }) => { n.strokeWeight = 40; },
    ({ n }) => { n.strokeAlign = "OUTSIDE"; },
    ({ n }) => { n.dashPattern = [20, 10]; },
    ({ n }) => { n.strokeWeight = 1; n.strokeAlign = "INSIDE"; },
    ({ n }) => { n.strokes = []; },
  ],
  "shadow radius": [
    (p) => { busy(p); return { n: rect(p, 160, 120, 220, 180, solid(1), { cornerRadius: 20 }) }; },
    ...[4, 60, 120, 20, 0].map((radius) => ({ n }) => { n.effects = [shadow({ radius, offset: { x: 0, y: radius / 2 } })]; }),
    ({ n }) => { n.effects = []; },
  ],
  "blur radius": [
    (p) => { busy(p); return { n: group([card(p, 140, 120, 260, 180, 0)]), m: rect(p, 60, 340, 500, 120, solid(1, 1, 1, 0.2), { effects: [behind(4)] }) }; },
    ...[2, 14, 50, 6].map((radius) => ({ n, m }) => { n.effects = [blur(radius)]; m.effects = [behind(radius * 2)]; }),
    ({ n, m }) => { n.effects = []; m.effects = []; },
  ],
  "swap an image": [
    async (p) => { busy(p); const a = await picture(600, 400), b = await picture(300, 500, "jpeg"), c = await picture(200, 200, "png", 0.6); return { n: rect(p, 100, 80, 340, 280, image(a)), a, b, c }; },
    ({ n, b }) => { n.fills = image(b); },
    ({ n, c }) => { n.fills = image(c, "FIT"); },
    ({ n, a }) => { n.fills = image(a, "TILE", { scalingFactor: 0.3 }); },
    ({ n, a }) => { n.fills = image(a, "FILL", { filters: { saturation: -1 } }); },
    ({ n, a }) => { n.fills = image(a, "CROP", { imageTransform: [[0.4, 0, 0.1], [0, 0.4, 0.5]] }); },
  ],
  "into a frame and out": [
    (p) => { busy(p); const f = frame(p, 220, 80, 260, 260, solid(1), { clipsContent: true, cornerRadius: 40 }); group([f]); return { f, n: oval(p, 80, 120, 200, 200, solid(0.9, 0.3, 0.5)) }; },
    ({ f, n }) => { f.appendChild(n); n.x = -80; n.y = 40; },
    ({ f }) => { f.clipsContent = false; },
    ({ f }) => { f.clipsContent = true; f.opacity = 0.5; },
    ({ f, n }, p) => { p.appendChild(n); n.x = 80; n.y = 220; f.opacity = 1; },
  ],
  "group and ungroup": [
    (p) => { busy(p); return { a: rect(p, 100, 100, 160, 120, solid(0.2, 0.5, 0.9)), b: oval(p, 200, 160, 160, 160, solid(0.9, 0.5, 0.2)) }; },
    (s, p) => { s.g = group([s.a, s.b], p); },
    ({ g }) => { g.opacity = 0.5; },
    ({ g }) => { g.rotation = 15; },
    ({ g }) => { g.blendMode = "MULTIPLY"; },
    ({ g }) => { figma.ungroup(g); },
  ],
  "mask and unmask": [
    (p) => { busy(p); const m = oval(p, 140, 100, 220, 220, solid(0)), under = rect(p, 100, 80, 360, 280, gradient("LINEAR", RAINBOW)); const g = group([m, under], p); g.insertChild(0, m); return { m, g }; },
    ({ m }) => { m.isMask = true; },
    ({ m }) => { m.maskType = "LUMINANCE"; m.fills = solid(0.6); },
    ({ m }) => { m.resize(120, 300); },
    ({ m }) => { m.isMask = false; },
  ],
  "a component's copies": [
    (p) => { busy(p); const c = figma.createComponent(); p.appendChild(c); c.resize(120, 90); c.x = 40; c.y = 40; c.fills = solid(1); c.cornerRadius = 10; const dot = oval(c, 10, 10, 40, 40, solid(0.2, 0.5, 1)); const t = text(c, 10, 60, "Copy", 14); const copies = Array.from({ length: 12 }, (_, i) => { const n = c.createInstance(); p.appendChild(n); n.x = 180 + (i % 4) * 135; n.y = 40 + Math.floor(i / 4) * 105; return n; }); group([c, ...copies]); return { c, dot, t }; },
    ({ dot }) => { dot.fills = solid(1, 0.3, 0.3); dot.resize(70, 40); },
    ({ t }) => { t.characters = "Changed"; },
    ({ c }) => { c.fills = solid(0.12); c.effects = [shadow()]; },
    ({ dot }) => { dot.visible = false; },
  ],
  "auto layout": [
    (p) => { busy(p); const f = frame(p, 60, 80, 400, 120, solid(1), { cornerRadius: 12 }); f.layoutMode = "HORIZONTAL"; f.itemSpacing = 10; f.paddingLeft = f.paddingRight = f.paddingTop = f.paddingBottom = 16; const items = Array.from({ length: 5 }, (_, i) => rect(f, 0, 0, 50, 60 + i * 6, solid(0.2 + i * 0.15, 0.4, 0.8), { cornerRadius: 6 })); group([f]); return { f, items }; },
    ({ f }) => { f.itemSpacing = 40; },
    ({ items }) => { items[1].resize(120, 80); },
    ({ f }) => { f.layoutMode = "VERTICAL"; },
    ({ items, f }) => { f.insertChild(0, items[4]); },
    ({ items }) => { items[2].visible = false; },
  ],
  rotate: [
    (p) => { busy(p); return { n: group([card(p, 180, 140, 240, 160, 1)]) }; },
    ...[10, 45, 90, 133.7, -20, 0].map((rotation) => ({ n }) => { n.rotation = rotation; }),
  ],
  "page color": [
    (p) => { busy(p); rect(p, 100, 100, 200, 200, solid(1, 1, 1, 0.5)); rect(p, 320, 100, 200, 200, solid(0.7), { blendMode: "MULTIPLY" }); return {}; },
    (_, p) => { p.backgrounds = solid(0.1, 0.1, 0.12); },
    (_, p) => { p.backgrounds = solid(1, 1, 1, 1, { visible: false }); },
    (_, p) => { p.backgrounds = solid(1, 0.95, 0.8); },
  ],
  "many at once": [
    (p) => { const all = Array.from({ length: 400 }, (_, i) => rect(p, (i % 25) * 32, Math.floor(i / 25) * 44, 28, 40, solid((i % 25) / 25, 0.5, Math.floor(i / 25) / 16), { cornerRadius: 4 })); return { all }; },
    ({ all }) => { for (const n of all) n.y += 13.5; },
    ({ all }) => { all.forEach((n, i) => i % 2 && (n.fills = solid(0.1))); },
    ({ all }) => { all.forEach((n, i) => i % 7 === 0 && n.remove()); },
  ],
  "a few big things": [
    (p) => { const a = rect(p, -2000, -2000, 5000, 5000, gradient("LINEAR", TWO)); busy(p); return { a }; },
    ({ a }) => { a.fills = solid(0.95, 0.9, 0.8); },
    ({ a }) => { a.resize(2400, 2350); },
    ({ a }) => { a.remove(); },
  ],
  "turn in 3D": [
    (p) => { busy(p); const f = frame(p, 120, 100, 340, 280, solid(1), { clipsContent: false }); f.scene3d = { perspective: 600, preserve3d: true }; const n = card(f, 70, 70, 200, 130, 3); group([f]); return { n }; },
    ...[20, 50, 89, 140, -30, 0].map((rotateY) => ({ n }) => { n.transform3d = { type: "FIXED_ORDER", translateZ: rotateY / 2, rotateX: 0, rotateY, rotateZ: 0 }; }),
  ],
  "switch a variant": [
    (p) => {
      busy(p);
      const all = [["Small", 90, solid(0.2, 0.5, 1)], ["Big", 150, gradient("LINEAR", RAINBOW)], ["Off", 90, solid(0.6)]].map(([name, w, fills], i) => {
        const n = made(p, 50, 50 + i * 80, w, 50, fills, { name: `Kind=${name}`, cornerRadius: 25, effects: i === 1 ? [shadow({ radius: 20 })] : [] });
        text(n, 16, 14, name, 16, { style: "Bold", fills: solid(1) });
        if (i < 2) oval(n, w - 40, 10, 30, 30, solid(1, 1, 1, 0.8));
        return n;
      });
      const copies = Array.from({ length: 9 }, (_, i) => copy(all[i % 3], p, 280 + (i % 3) * 160, 60 + Math.floor(i / 3) * 100));
      group([figma.combineAsVariants(all, p), ...copies]);
      return { all, copies };
    },
    ({ copies }) => { copies.forEach((n, i) => n.setProperties({ Kind: ["Big", "Off", "Small"][i % 3] })); },
    ({ copies }) => { copies[1].findOne((n) => n.type === "TEXT").characters = "Mine"; copies[2].fills = solid(0.8, 0.1, 0.4); },
    ({ copies }) => { for (const n of copies.slice(0, 3)) n.setProperties({ Kind: "Big" }); },
    ({ all }) => { all[1].fills = solid(0.1, 0.6, 0.4); all[1].effects = [shadow({ radius: 4 })]; },
  ],
  "swap an instance": [
    (p) => {
      busy(p);
      const round = made(p, 40, 40, 40, 40), square = made(p, 40, 100, 40, 40), panel = made(p, 40, 170, 160, 90, solid(1), { cornerRadius: 12, effects: [shadow()] });
      oval(round, 4, 4, 32, 32, solid(0.95, 0.3, 0.3));
      rect(square, 4, 4, 32, 32, gradient("LINEAR"), { cornerRadius: 6, effects: [shadow({ radius: 6 })] });
      const inside = copy(round, panel, 14, 24);
      text(panel, 66, 34, "Panel", 18);
      const copies = Array.from({ length: 6 }, (_, i) => copy(panel, p, 260 + (i % 2) * 200, 50 + Math.floor(i / 2) * 130));
      group([round, square, panel, ...copies]);
      return { round, square, inside, copies };
    },
    ({ copies, square }) => { copies[0].findOne((n) => n.type === "INSTANCE").swapComponent(square); },
    ({ inside, square }) => { inside.swapComponent(square); },
    ({ copies, round }) => { copies[1].swapComponent(round); },
    ({ copies }) => { const f = copies[2].detachInstance(); f.children[0].remove(); f.resize(120, 60); },
    ({ square }) => { square.children[0].fills = solid(0.1); square.children[0].effects = []; },
  ],
  "a component in components": [
    (p) => {
      busy(p);
      const icon = made(p, 40, 40, 30, 30), button = made(p, 40, 100, 130, 46, solid(0.2, 0.35, 0.95), { cornerRadius: 10 });
      const shape = star(icon, 2, 2, 26, 26, solid(1, 0.85, 0.3));
      Object.assign(button, { layoutMode: "HORIZONTAL", itemSpacing: 8, paddingLeft: 12, paddingTop: 8, paddingBottom: 8, paddingRight: 12, primaryAxisSizingMode: "AUTO" });
      copy(icon, button);
      text(button, 0, 0, "Press", 16, { fills: solid(1) });
      const copies = Array.from({ length: 12 }, (_, i) => { const n = copy(button, p, 220 + (i % 3) * 160, 40 + Math.floor(i / 3) * 90); if (i % 4 === 1) n.opacity = 0.5; if (i % 4 === 2) n.rotation = 15; if (i % 4 === 3) n.effects = [shadow()]; return n; });
      group([icon, button, ...copies]);
      return { icon, shape, button };
    },
    ({ shape }) => { shape.fills = solid(0.3, 1, 0.6); shape.rotation = 20; },
    ({ icon }) => { oval(icon, 16, 0, 14, 14, solid(1, 0.2, 0.3)); },
    ({ button }) => { button.itemSpacing = 24; button.cornerRadius = 23; },
    ({ icon }) => { icon.effects = [blur(3)]; },
    ({ icon, button }) => { icon.effects = []; button.children[1].remove(); },
  ],
  "component properties": [
    (p) => {
      busy(p);
      const a = made(p, 40, 40, 30, 30), b = made(p, 90, 40, 30, 30), row = made(p, 40, 100, 200, 50, solid(1), { cornerRadius: 10 });
      oval(a, 0, 0, 30, 30, solid(0.2, 0.7, 0.4));
      star(b, 0, 0, 30, 30, solid(0.95, 0.6, 0.1));
      const icon = copy(a, row, 10, 10), label = text(row, 50, 16, "Label", 14), dot = oval(row, 170, 17, 16, 16, solid(0.9, 0.2, 0.3), { effects: [shadow({ radius: 6 })] });
      const keys = { label: row.addComponentProperty("Label", "TEXT", "Label"), dot: row.addComponentProperty("Dot", "BOOLEAN", true), icon: row.addComponentProperty("Icon", "INSTANCE_SWAP", a.id) };
      label.componentPropertyReferences = { characters: keys.label };
      dot.componentPropertyReferences = { visible: keys.dot };
      icon.componentPropertyReferences = { mainComponent: keys.icon };
      const copies = Array.from({ length: 8 }, (_, i) => copy(row, p, 270 + (i % 2) * 230, 40 + Math.floor(i / 2) * 80));
      group([a, b, row, ...copies]);
      return { b, row, keys, copies };
    },
    ({ copies, keys }) => { copies.forEach((n, i) => n.setProperties({ [keys.label]: `Number ${i + 1}` })); },
    ({ copies, keys }) => { copies.forEach((n, i) => i % 3 && n.setProperties({ [keys.dot]: false })); },
    ({ copies, keys, b }) => { for (const n of copies.slice(2, 6)) n.setProperties({ [keys.icon]: b.id }); },
    ({ row, keys }) => { row.editComponentProperty(keys.dot, { defaultValue: false }); },
    ({ copies, keys }) => { for (const n of copies) n.setProperties({ [keys.dot]: true }); },
  ],
  "a slot": [
    (p) => {
      busy(p);
      const c = made(p, 40, 60, 200, 220, solid(1), { cornerRadius: 16, clipsContent: true, effects: [shadow()] });
      text(c, 14, 12, "Slot", 16, { style: "Bold" });
      const slot = Object.assign(put(c, c.createSlot(), 14, 44, 172, 160), { fills: solid(0.95), clipsContent: true });
      rect(slot, 10, 10, 60, 60, solid(0.2, 0.5, 1));
      const n = copy(c, p, 300, 60), other = copy(c, p, 530, 60);
      group([c, n, other]);
      return { slot, n };
    },
    ({ n }, p) => { n.findOne((s) => s.type === "SLOT").appendChild(oval(p, 40, 40, 160, 160, solid(0.9, 0.5, 0.2, 0.8))); },
    ({ slot }) => { slot.children[0].resize(120, 90); slot.fills = solid(0.85, 0.9, 1); },
    ({ n }) => { for (const child of [...n.findOne((s) => s.type === "SLOT").children]) child.remove(); },
  ],
  // Not a second mode, which Figma's free plan hasn't
  "shared variables": [
    (p) => {
      busy(p);
      const set = figma.variables.createVariableCollection("__visual"), LOOKS = { ground: ["COLOR", rgb(1, 1, 1), rgb(0.1, 0.1, 0.14)], ink: ["COLOR", rgb(0.1, 0.1, 0.15), rgb(0.95, 0.95, 1)], tint: ["COLOR", rgb(0.2, 0.4, 1), rgb(1, 0.6, 0.2)], corner: ["FLOAT", 6, 34], words: ["STRING", "Good morning", "Good night"], sun: ["BOOLEAN", true, false] };
      const vars = {}, put = (name, value) => vars[name].setValueForMode(set.defaultModeId, value);
      const all = (which) => { for (const [name, look] of Object.entries(LOOKS)) put(name, look[which]); };
      for (const [name, [type]] of Object.entries(LOOKS)) vars[name] = figma.variables.createVariable(name, set, type);
      all(1);
      const paint = (name) => [figma.variables.setBoundVariableForPaint(solid(1)[0], "color", vars[name])];
      group([0, 1, 2].map((i) => {
        const f = frame(p, 40 + i * 235, 80, 215, 300, paint("ground"), { effects: [shadow()], clipsContent: i !== 1 });
        for (const corner of ["topLeftRadius", "topRightRadius", "bottomLeftRadius", "bottomRightRadius"]) f.setBoundVariable(corner, vars.corner);
        oval(f, 130, 20, 60, 60, paint("tint")).setBoundVariable("visible", vars.sun);
        text(f, 20, 110, "Hello", 20, { style: "Bold", fills: paint("ink") }).setBoundVariable("characters", vars.words);
        rect(f, 20, 160, 175, 110, gradient("LINEAR", RAINBOW), { strokes: paint("tint"), strokeWeight: 8, opacity: 0.8 });
        return f;
      }));
      return { put, all };
    },
    ({ all }) => { all(2); },
    ({ put }) => { put("tint", rgb(0.9, 0.2, 0.7)); put("corner", 90); },
    ({ put }) => { put("sun", true); put("words", "Good evening everyone"); },
    ({ all }) => { all(1); },
  ],
  "shared styles": [
    async (p) => {
      busy(p);
      const color = figma.createPaintStyle(), type = figma.createTextStyle(), effect = figma.createEffectStyle();
      for (const style of [color, type, effect]) style.name = "__visual";
      color.paints = solid(0.2, 0.45, 1);
      Object.assign(type, { fontName: { family: "Inter", style: "Medium" }, fontSize: 16 });
      effect.effects = [shadow({ radius: 8 })];
      const all = [];
      for (let i = 0; i < 12; i++) {
        const x = 40 + (i % 4) * 180, y = 50 + Math.floor(i / 4) * 200;
        const n = i % 2 ? oval(p, x, y, 130, 100) : frame(p, x, y, 130, 100, solid(1), { cornerRadius: 14 }), t = text(p, x, y + 120, "Styled", 12);
        await n.setFillStyleIdAsync(color.id);
        await n.setEffectStyleIdAsync(effect.id);
        await t.setTextStyleIdAsync(type.id);
        if (i % 3 === 0) await t.setFillStyleIdAsync(color.id);
        all.push(n, t);
      }
      group(all);
      return { color, type, effect };
    },
    ({ color }) => { color.paints = solid(1, 0.4, 0.3); },
    ({ color }) => { color.paints = [...gradient("LINEAR", RAINBOW), ...solid(0, 0, 0, 0.2)]; },
    ({ type }) => { type.fontName = { family: "Inter", style: "Black" }; type.fontSize = 28; },
    ({ effect }) => { effect.effects = [shadow({ radius: 30, offset: { x: 0, y: 14 } }), inner()]; },
    ({ effect }) => { effect.effects = [blur(5)]; },
    ({ color, effect }) => { color.remove(); effect.effects = []; },
  ],
  "paste something big": [
    async (p) => { busy(p); return { photo: await picture(500, 300) }; },
    (s, p) => {
      const cards = Array.from({ length: 30 }, (_, i) => card(p, 10 + (i % 6) * 125, 10 + Math.floor(i / 6) * 95, 115, 85, i));
      s.g = group([rect(p, 0, 0, 770, 500, image(s.photo), { opacity: 0.6 }), ...cards, text(p, 30, 420, "All at once", 70, { style: "Black" })], p);
    },
    (s) => { s.twin = s.g.clone(); s.twin.x += 60; s.twin.y += 90; },
    ({ g }) => { g.remove(); },
    (s) => { s.twin.rescale(0.5); },
  ],
  "from frame to frame": [
    (p) => {
      busy(p);
      const a = frame(p, 40, 60, 260, 300, solid(1), { cornerRadius: 30, clipsContent: true });
      const b = frame(p, 380, 100, 300, 260, solid(0.12, 0.12, 0.2), { opacity: 0.6, rotation: -10, clipsContent: true });
      const c = frame(p, 60, 420, 500, 200, solid(1, 0.9, 0.7), { blendMode: "MULTIPLY", clipsContent: false, effects: [shadow()] });
      const n = card(a, 30, 40, 220, 160, 1);
      group([a, b, c]);
      return { a, b, c, n };
    },
    ({ b, n }) => { b.appendChild(n); n.x = 100; n.y = 60; },
    ({ c, n }) => { c.insertChild(0, n); n.x = 40; n.y = -40; },
    ({ b, c }) => { b.appendChild(c); c.x = -60; c.y = 120; },
    ({ a, n }, p) => { p.appendChild(n); n.x = 200; n.y = 200; a.remove(); },
  ],
  "reorder in an auto layout": [
    (p) => {
      busy(p);
      const f = frame(p, 60, 80, 560, 120, solid(1), { cornerRadius: 12 });
      Object.assign(f, { layoutMode: "HORIZONTAL", itemSpacing: -24, paddingLeft: 20, paddingTop: 20, counterAxisSizingMode: "FIXED", clipsContent: false });
      const items = Array.from({ length: 6 }, (_, i) => { const n = frame(f, 0, 0, 90, 70, solid(0.2 + i * 0.13, 0.4, 0.9 - i * 0.12), { cornerRadius: 16, effects: [shadow()] }); text(n, 12, 20, `${i + 1}`, 24, { fills: solid(1) }); return n; });
      group([f]);
      return { f, items };
    },
    ({ f, items }) => { f.insertChild(4, items[1]); },
    ({ f }) => { f.itemReverseZIndex = true; },
    ({ items }) => { items[3].layoutGrow = 1; },
    ({ f }) => { f.itemSpacing = 12; f.layoutWrap = "WRAP"; f.counterAxisSpacing = 10; f.resize(280, 300); },
    ({ items }) => { items[0].layoutPositioning = "ABSOLUTE"; items[0].x = 200; items[0].y = -30; },
  ],
  constraints: [
    (p) => {
      busy(p);
      const f = frame(p, 60, 60, 300, 240, solid(1), { cornerRadius: 20, clipsContent: true });
      const held = (n, horizontal, vertical) => Object.assign(n, { constraints: { horizontal, vertical } });
      held(rect(f, 0, 0, 300, 50, gradient("LINEAR", RAINBOW)), "STRETCH", "MIN");
      held(oval(f, 230, 170, 50, 50, solid(0.9, 0.2, 0.4), { effects: [shadow()] }), "MAX", "MAX");
      held(star(f, 110, 80, 80, 80, solid(1, 0.8, 0.2), { strokes: solid(0.1), strokeWeight: 4 }), "SCALE", "SCALE");
      held(text(f, 20, 60, "Held to a side", 14, { style: "Medium" }), "MIN", "CENTER");
      held(vector(f, 20, 170, "M 0 40 C 40 -20 80 60 120 0 L 120 50 L 0 50 Z", solid(0.2, 0.6, 0.5)), "STRETCH", "MAX");
      group([f]);
      return { f };
    },
    ...[[420, 260], [600, 480], [180, 160], [340, 90]].map(([w, h]) => ({ f }) => { f.resize(w, h); }),
  ],
  "edit a boolean": [
    (p) => {
      busy(p);
      const a = rect(p, 120, 120, 240, 200), b = oval(p, 260, 180, 220, 220), c = star(p, 180, 220, 140, 140);
      const n = Object.assign(figma.subtract([a, b, c], p), { fills: gradient("LINEAR", RAINBOW), effects: [shadow()] });
      return { n, a, b, c };
    },
    ({ b }) => { b.x += 60; b.resize(160, 260); },
    ({ n }) => { n.booleanOperation = "EXCLUDE"; },
    ({ a }) => { a.cornerRadius = 60; },
    ({ n }) => { n.strokes = solid(0.1); n.strokeWeight = 6; n.booleanOperation = "UNION"; },
    ({ c }) => { c.visible = false; },
    ({ a }, p) => { p.appendChild(a); a.x = 40; a.y = 380; },
  ],
  "move a vector's points": [
    async (p) => {
      busy(p);
      const n = put(p, figma.createVector(), 140, 120);
      const shape = async (points, bend, closed = true) => {
        const last = closed ? points.length : points.length - 1;
        const segments = Array.from({ length: last }, (_, i) => ({ start: i, end: (i + 1) % points.length, tangentStart: { x: bend, y: -bend }, tangentEnd: { x: -bend, y: bend } }));
        await n.setVectorNetworkAsync({ vertices: points.map(([x, y]) => ({ x, y })), segments, regions: closed ? [{ windingRule: "NONZERO", loops: [segments.map((_, i) => i)] }] : [] });
      };
      await shape([[0, 0], [240, 40], [300, 260], [40, 220]], 0);
      Object.assign(n, { fills: solid(0.3, 0.7, 0.9), strokes: solid(0.1, 0.1, 0.4), strokeWeight: 8 });
      return { n, shape };
    },
    ({ shape }) => shape([[0, 0], [240, 40], [420, 330], [40, 220]], 0),
    ({ shape }) => shape([[0, 0], [240, 40], [420, 330], [40, 220]], 50),
    ({ shape }) => shape([[-60, 60], [120, -60], [240, 40], [420, 330], [40, 220]], 20),
    ({ n }) => { n.strokeJoin = "ROUND"; n.strokeCap = "ROUND"; n.strokeWeight = 24; },
    ({ shape }) => shape([[-60, 60], [120, -60], [240, 40]], 0, false),
  ],
  "a pattern's source": [
    async (p) => {
      busy(p);
      const source = frame(p, 2000, 0, 24, 24, solid(1, 0.7, 0.3)), dot = oval(source, 5, 5, 14, 14, solid(0.2, 0.3, 0.8));
      group([source]);
      const all = [rect(p, 60, 60, 260, 200), oval(p, 380, 60, 240, 200), text(p, 60, 300, "Tiled", 150, { style: "Black" }), rect(p, 480, 340, 200, 160, solid(1))];
      for (const n of all.slice(0, 3)) await n.setFillsAsync(tiled(source));
      all[3].strokeWeight = 30;
      await all[3].setStrokesAsync(tiled(source));
      return { source, dot, all };
    },
    ({ dot }) => { dot.fills = solid(0.9, 0.1, 0.3); },
    ({ dot }) => { dot.resize(30, 10); dot.x = 0; },
    ({ source }) => { source.resize(40, 60); source.fills = solid(1, 1, 0.8, 0.5); },
    ({ source, all }) => all[0].setFillsAsync(tiled(source, { tileType: "HORIZONTAL_HEXAGONAL", scalingFactor: 0.7, spacing: { x: 0.2, y: 0.2 } })),
    ({ source }) => { source.clipsContent = false; source.children[0].y = 40; oval(source, 26, 0, 30, 30, solid(0.1, 0.7, 0.5)); },
    ({ all }) => { all[0].x += 40; all[1].resize(180, 320); },
    ({ source }) => { source.children[0].visible = false; source.children[1].opacity = 0.3; },
  ],
  "an image under adjustments": [
    async (p) => {
      busy(p);
      const a = await picture(600, 400), b = await picture(300, 500, "jpeg"), look = { filters: { exposure: 0.4, contrast: 0.3, saturation: -0.6 } };
      return { n: rect(p, 80, 80, 360, 260, image(a, "FILL", look), { cornerRadius: 30 }), o: oval(p, 420, 260, 220, 220, [...image(a), ...solid(0.2, 0.2, 1, 0.3)]), a, b, look };
    },
    ({ n, b, look }) => { n.fills = image(b, "FILL", look); },
    ({ n, b }) => { n.fills = image(b, "FILL", { filters: { temperature: 0.8, shadows: 0.6, highlights: -0.4 } }); },
    ({ o, a, b, look }) => { o.fills = [...image(a, "FILL", { opacity: 0.5, blendMode: "LUMINOSITY" }), ...image(b, "FIT", look)]; },
    ({ n, a, look }) => { n.fills = image(a, "FILL", look); n.resize(200, 380); },
    ({ n, a }) => { n.fills = image(a, "FILL", { rotation: 90 }); },
  ],
  "squeeze a photo": [
    async (p) => { busy(p); const photo = await picture(900, 600), whole = [[1, 0, 0], [0, 1, 0]]; return { photo, n: rect(p, 60, 60, 420, 280, image(photo, "CROP", { imageTransform: whole })), o: oval(p, 420, 300, 240, 240, image(photo, "CROP", { imageTransform: whole })) }; },
    ({ n }) => { n.resize(60, 280); },
    ({ n, o }) => { n.resize(600, 30); o.resize(240, 40); },
    ({ o, photo }) => { o.fills = image(photo, "CROP", { imageTransform: [[0.2, 0, 0.4], [0, 1, 0]] }); o.rotation = 30; },
    ({ n, o }) => { n.resize(420, 280); o.resize(120, 260); },
  ],
  "masks in masks": [
    (p) => {
      busy(p);
      const under = rect(p, 80, 60, 480, 400, gradient("ANGULAR", RAINBOW)), dot = oval(p, 330, 260, 120, 120, solid(1));
      const m = star(p, 180, 80, 320, 320, solid(0, 0, 0, 0.8)), inside = mask(m, [under, dot], p);
      const o = oval(p, 120, 90, 300, 300, solid(0)), outside = mask(o, [inside], p);
      return { under, dot, m, o, inside, outside };
    },
    ({ m }) => { m.x += 60; },
    ({ dot }) => { dot.fills = solid(0.1); dot.resize(200, 60); },
    ({ m, o }) => { m.maskType = "LUMINANCE"; m.fills = gradient("LINEAR", [stop(0, 1, 1, 1), stop(1, 0, 0, 0)]); o.effects = [blur(20)]; },
    ({ inside }) => { inside.opacity = 0.5; inside.blendMode = "MULTIPLY"; },
    ({ outside }, p) => { rect(outside, 300, 120, 200, 90, solid(0.2, 0.9, 0.5)); },
    ({ o }) => { o.remove(); },
  ],
  "repeat around": [
    (p) => {
      busy(p);
      const n = rect(p, 330, 260, 40, 80, gradient("LINEAR"), { cornerRadius: 12, effects: [shadow()] });
      return { n, g: figma.transformGroup([n], p, p.children.length, [ring(8, 120)]) };
    },
    ({ n }) => { n.fills = solid(1, 0.5, 0.2); n.resize(70, 50); },
    ({ g }) => { g.transformModifiers = [ring(14, 170)]; },
    ({ g }, p) => { g.appendChild(oval(p, 340, 250, 30, 30, solid(0.2, 0.3, 0.9, 0.7))); },
    ({ g }) => { g.opacity = 0.5; g.effects = [blur(4)]; },
    ({ g }) => { g.effects = []; g.transformModifiers = [{ type: "REPEAT", repeatType: "LINEAR", axis: "HORIZONTAL", count: 4, unitType: "PIXELS", offset: 20 }]; },
  ],
  "type emoji": [
    (p) => { busy(p); return { t: text(p, 60, 100, "So good", 48, { style: "Bold" }) }; },
    ({ t }) => { t.characters = "So good 🎉"; },
    ({ t }) => { t.characters = "So 🍕 good 🎉\n🚀🚀 up"; },
    ({ t }) => { t.fontSize = 90; },
    ({ t }) => { t.opacity = 0.4; t.effects = [shadow()]; },
    ({ t }) => { t.fontSize = 20; t.rotation = 20; },
    ({ t }) => { t.characters = "So 🍕"; t.fontSize = 120; },
  ],
  "text along a path": [
    (p) => {
      busy(p);
      const n = figma.createTextPath(vector(p, 80, 120, "M 0 120 C 120 -80 260 320 420 60"), 0, 0);
      Object.assign(n, { fontName: { family: "Inter", style: "Bold" }, fontSize: 28, characters: "Words that ride along a line", fills: solid(0.1, 0.2, 0.6) });
      return { n };
    },
    ({ n }) => { n.rescale(1.3); },
    ({ n }) => { n.characters = "Fewer words"; },
    ({ n }) => { n.fontSize = 60; n.fills = gradient("LINEAR", RAINBOW); },
    ({ n }) => { n.textPathStartData = { segment: 0, position: 0.4 }; },
    ({ n }) => { n.rotation = 25; n.effects = [shadow({ radius: 4 })]; },
  ],
  "hide deep in groups": [
    (p) => {
      busy(p);
      const dot = oval(p, 200, 180, 140, 140, solid(0.95, 0.3, 0.3)), one = group([dot, rect(p, 260, 220, 160, 120, solid(0.2, 0.6, 0.9, 0.7))], p);
      const two = group([one, text(p, 180, 330, "Deep down", 40, { style: "Bold" })], p, { opacity: 0.8 }), three = group([two, card(p, 420, 100, 200, 130, 2)], p, { effects: [shadow()] });
      return { dot, one, two, three: group([three], p, { rotation: 6 }) };
    },
    ({ dot }) => { dot.visible = false; },
    ({ two }) => { two.locked = true; two.visible = false; },
    ({ dot }) => { dot.visible = true; dot.fills = solid(0.2, 0.8, 0.4); },
    ({ two }) => { two.visible = true; two.locked = false; },
    ({ one, dot }) => { one.visible = false; dot.x -= 60; },
    ({ one }) => { one.visible = true; },
  ],
  "another page and back": [
    async (p) => {
      busy(p);
      const photo = await picture(400, 300), n = card(p, 100, 100, 240, 160, 0);
      rect(p, 380, 120, 260, 200, image(photo));
      const other = figma.createPage();
      Object.assign(other, { name: "__visual too", backgrounds: solid(0.15, 0.15, 0.2) });
      rect(other, 60, 60, 420, 300, image(photo), { effects: [shadow()] });
      card(other, 300, 260, 260, 180, 3);
      // Each page has a view of its own, and the one that's recorded is to stay
      const go = async (page) => { const { center, zoom } = figma.viewport; await figma.setCurrentPageAsync(page); figma.viewport.zoom = zoom; figma.viewport.center = center; };
      return { p, n, other, go };
    },
    ({ go, other }) => go(other),
    ({ other }) => { other.children[1].x += 60; },
    ({ go, p }) => go(p),
    ({ n }) => { n.x = 300; },
    async ({ go, other, p }) => { await go(other); await go(p); },
    ({ other }) => { other.remove(); },
  ],
  "edit under two blurs": [
    (p) => {
      busy(p);
      const n = card(p, 80, 160, 220, 150, 1), lit = { type: "GLASS", visible: true, lightIntensity: 0.6, lightAngle: 45, refraction: 0.6, depth: 16, dispersion: 0.2, radius: 4 };
      const a = frame(p, 180, 90, 260, 300, solid(1, 1, 1, 0.2), { cornerRadius: 30, effects: [behind(10)] }), b = frame(p, 300, 180, 320, 260, solid(0.2, 0.3, 1, 0.1), { cornerRadius: 40, effects: [lit] });
      text(a, 24, 24, "Over it", 24, { style: "Bold" });
      const top = rect(p, 380, 60, 160, 420, solid(0.9, 0.8, 0.2), { blendMode: "DIFFERENCE" });
      group([a, b]);
      return { n, a, b, top };
    },
    ({ n }) => { n.fills = solid(0.95, 0.3, 0.3); },
    ({ n }) => { n.x = 260; },
    ({ a }) => { a.effects = [behind(30)]; },
    ({ a, b }) => { a.x = 340; b.fills = solid(1, 0.2, 0.2, 0.2); },
    ({ top }, p) => { p.insertChild(12, top); },
    ({ n }) => { n.remove(); },
  ],
  "move a bit of everything": [
    async (p) => {
      busy(p);
      const n = await everything(p, 60, 60);
      return { n };
    },
    ({ n }) => { n.x += 37.5; n.y += 20.25; },
    ({ n }) => { n.x += 120; },
    ({ n }) => { n.opacity = 0.6; },
    ({ n }) => { n.rotation = 14; },
    ({ n }) => { n.rotation = 0; n.rescale(1.4); },
    (s) => { s.twin = s.n.clone(); s.twin.y += 160; },
  ],
};

// Drags by the mouse, while which Figma draws what's dragged apart from the
// rest: what's on the page, what's picked, and from where to where
const DRAGS = {
  "drag a shape": [(p) => { busy(p); return [rect(p, 200, 200, 160, 120, solid(0.1, 0.7, 0.4), { effects: [shadow()] })]; }, [280, 260], [420, 330]],
  "drag a frame": [(p) => { busy(p); return [card(p, 160, 160, 260, 180, 0)]; }, [300, 240], [390, 330]],
  "drag a frame in a frame": [(p) => { busy(p); const f = frame(p, 100, 100, 420, 320, solid(1), { clipsContent: true, cornerRadius: 30 }); return [card(f, 30, 40, 220, 150, 1)]; }, [220, 200], [330, 260]],
  "drag in an auto layout": [(p) => { busy(p); const f = frame(p, 80, 160, 480, 140, solid(1)); f.layoutMode = "HORIZONTAL"; f.itemSpacing = 14; f.paddingLeft = f.paddingTop = 16; const items = Array.from({ length: 5 }, (_, i) => rect(f, 0, 0, 70, 90, solid(0.2 + i * 0.15, 0.4, 0.8), { cornerRadius: 8 })); return [items[0]]; }, [130, 220], [330, 230]],
  "drag a shader": [(p) => { busy(p); return [rect(p, 140, 140, 220, 170, gradient("LINEAR", RAINBOW), { cornerRadius: 20, effects: [shader("dither"), shadow()] })]; }, [250, 220], [380, 320]],
  "drag what blurs": [(p) => { busy(p); oval(p, 300, 240, 160, 160, solid(0.95, 0.2, 0.3)); return [frame(p, 100, 100, 220, 160, solid(1, 1, 1, 0.3), { cornerRadius: 20, effects: [behind(14), shadow()] })]; }, [200, 180], [360, 310]],
  "drag two": [(p) => { busy(p); return [card(p, 60, 120, 200, 140, 2), card(p, 300, 200, 200, 140, 3)]; }, [150, 190], [230, 260]],
  "drag behind something": [(p) => { busy(p); const n = card(p, 120, 180, 220, 150, 0); rect(p, 320, 120, 220, 300, solid(1, 1, 1, 0.3), { effects: [behind(12)] }); return [n]; }, [220, 250], [380, 270]],
  "drag a bit of everything": [async (p) => { busy(p); return [await everything(p, 100, 100)]; }, [120, 120], [260, 230]],
  "drag over everything": [async (p) => { busy(p); await everything(p, 220, 120); return [rect(p, 60, 160, 140, 140, solid(0.1, 0.7, 0.4, 0.7))]; }, [130, 230], [420, 260]],
  "drag in masks": [(p) => { busy(p); const under = rect(p, 100, 60, 460, 440, solid(1)), n = oval(p, 200, 180, 160, 160, gradient("LINEAR", RAINBOW)); mask(oval(p, 120, 80, 420, 400, solid(0)), [mask(star(p, 140, 90, 380, 380, solid(0)), [under, n], p)], p); return [n]; }, [280, 260], [390, 300]],
  "drag a pattern's source": [async (p) => { busy(p); const f = frame(p, 60, 60, 60, 60, solid(1, 0.7, 0.3)); oval(f, 10, 10, 30, 30, solid(0.2, 0.3, 0.8)); await rect(p, 240, 100, 400, 360).setFillsAsync(tiled(f)); return [f]; }, [90, 90], [300, 260]],
};
