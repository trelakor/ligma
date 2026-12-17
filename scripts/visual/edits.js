// Edits the visual tests play back, as Figma sends them: what's on the page
// first, then what's done to it a step at a time. Once all of it's drawn
// the canvas has to look as if it had been opened that way, with nothing
// left over from before
const busy = (p) => {
  // Something around what's edited, to show what's left over on it
  for (let i = 0; i < 12; i++) rect(p, (i % 4) * 200, Math.floor(i / 4) * 230, 180, 210, gradient("LINEAR", i % 2 ? RAINBOW : TWO), { opacity: 0.35 });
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
};
