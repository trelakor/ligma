// The scenes the visual tests draw, each made from scratch on a page of its
// own by capture.py. Add to them freely, but changing one that's there
// changes its approved images too
// Glass like that of a design: a box and text of it, lit, frosted and
// spreading colors, over the page alone and partly over a glow
const litGlass = async (backgrounds) => {
  figma.currentPage.backgrounds = backgrounds;
  const glass = (more = {}) => ({ type: "GLASS", visible: true, lightIntensity: 1, lightAngle: 74, refraction: 0.5, depth: 30, dispersion: 1, radius: 8, splay: 1, ...more });
  const clear = solid(1, 1, 1, 0.1);
  const glow = (p, x, y) => oval(p, x, y, 70, 70, solid(1, 0.1, 0.6), { effects: [blur(14)] });
  const box = (more, inset = 20) => (x, y, p) => rect(p, x + inset, y + inset, 140 - 2 * inset, 120 - 2 * inset, clear, { cornerRadius: 24, effects: [glass(more)] });
  const word = (more) => (x, y, p) => text(p, x + 4, y + 22, "Aa", 64, { style: "Black", fills: clear, effects: [glass(more)] });
  await cells({
    box: box(),
    "box over a glow": (x, y, p) => { glow(p, x + 50, y + 60); box()(x, y, p); },
    text: word(),
    "text over a glow": (x, y, p) => { glow(p, x + 20, y + 40); word()(x, y, p); },
    "box, sharp": box({ radius: 0, dispersion: 0, splay: 0, lightAngle: 217, depth: 14 }),
    "box, unlit": box({ lightIntensity: 0 }),
    "box, dim": box({ lightIntensity: 0.3 }),
    circle: (x, y, p) => oval(p, x + 20, y + 10, 100, 100, clear, { effects: [glass()] }),
    "no fill": (x, y, p) => rect(p, x + 20, y + 20, 100, 80, [], { cornerRadius: 24, effects: [glass()] }),
    "text, unlit": word({ lightIntensity: 0 }),
  });
};

const SCENES = {
  async fills() {
    await cells({
      solid: (x, y, p) => rect(p, x, y, 140, 120, solid(0.2, 0.5, 0.9)),
      "see-through": (x, y, p) => { rect(p, x, y, 100, 80, solid(0.9, 0.3, 0.2)); rect(p, x + 40, y + 40, 100, 80, solid(0.1, 0.4, 0.9, 0.5)); },
      "three paints": (x, y, p) => rect(p, x, y, 140, 120, [...solid(1, 0.9, 0.3), ...gradient("LINEAR", [stop(0, 0, 0.5, 1, 0.8), stop(1, 0, 0.5, 1, 0)]), ...solid(1, 0, 0, 0.2)]),
      "hidden paint": (x, y, p) => rect(p, x, y, 140, 120, [...solid(0.3, 0.7, 0.4), ...solid(1, 0, 0, 1, { visible: false })]),
      "paint blends": (x, y, p) => rect(p, x, y, 140, 120, [...gradient("LINEAR", RAINBOW), ...solid(0.5, 0.8, 0.9, 1, { blendMode: "MULTIPLY" }), ...solid(0.2, 0.2, 0.4, 0.6, { blendMode: "SCREEN" })]),
      "layer opacity": (x, y, p) => { rect(p, x, y, 140, 50, solid(0)); rect(p, x + 20, y + 20, 100, 90, solid(1, 0.6, 0.1), { opacity: 0.4 }); },
      "group opacity": (x, y, p) => group([rect(p, x, y, 90, 80, solid(0.9, 0.2, 0.3)), oval(p, x + 40, y + 30, 100, 90, solid(0.2, 0.3, 0.9))], p, { opacity: 0.5 }),
      "fractions of a pixel": (x, y, p) => { for (let i = 0; i < 8; i++) rect(p, x + i * 17.3, y + i * 3.7, 10.5, 80.25, solid(0.15 + i * 0.1, 0.2, 0.5)); },
      tiny: (x, y, p) => { for (let i = 0; i < 12; i++) { rect(p, x + i * 11, y + 10, 0.25 + i * 0.25, 40, solid(0)); rect(p, x + i * 11, y + 70, 4, 0.1 + i * 0.1, solid(0)); } },
      "grey steps": (x, y, p) => { for (let i = 0; i < 14; i++) rect(p, x + i * 10, y, 10, 120, solid(i / 13)); },
      "on dark": (x, y, p) => { rect(p, x, y, 140, 120, solid(0.07)); for (let i = 0; i < 6; i++) rect(p, x + 10 + i * 21, y + 20, 16, 80, solid(1, 1, 1, 0.05 + i * 0.15)); },
      "a stroke over it": (x, y, p) => rect(p, x + 10, y + 10, 120, 100, solid(0.95, 0.8, 0.3), { strokes: solid(0.2, 0.2, 0.8, 0.5), strokeWeight: 16, strokeAlign: "CENTER" }),
      empty: (x, y, p) => { rect(p, x, y, 140, 120, []); rect(p, x + 50, y + 40, 40, 40, solid(0.4)); },
      "fading into clear": (x, y, p) => rect(p, x, y, 140, 120, gradient("LINEAR", [stop(0, 1, 0, 0), stop(1, 1, 0, 0, 0)])),
      overlapping: (x, y, p) => { for (let i = 0; i < 6; i++) rect(p, x + i * 14, y + i * 12, 70, 60, solid((i * 0.17) % 1, 0.4, 1 - i * 0.15, 0.7)); },
    });
  },

  // Shadows cut out from behind what's see-through, along edges that cross
  // pixels
  async cut() {
    const drop = { offset: { x: 5, y: 7 }, radius: 4, color: { r: 0, g: 0, b: 0, a: 0.7 } };
    const both = (make) => async (x, y, p) => { for (const [i, showShadowBehindNode] of [true, false].entries()) await make(p, x + i * 72, y, { effects: [shadow({ ...drop, showShadowBehindNode })] }); };
    const blue = (a) => solid(0.2, 0.4, 0.9, a);
    const circle = (a, more) => both((p, x, y, e) => oval(p, x + 5.3, y + 10.7, 50, 90, blue(a), { ...e, ...more }));
    const words = (a, size, more) => both((p, x, y, e) => text(p, x + 3.3, y + 15.7, size > 20 ? "Go" : "Going\nalong a\nline or\nthree", size, { style: "Black", fills: blue(a), ...e, ...more }));
    await cells({
      circle: circle(1),
      "circle, mostly there": circle(0.6),
      "circle, hardly there": circle(0.3),
      "a layer hardly there": circle(1, { opacity: 0.3 }),
      "a stroke hardly there": circle(0.3, { fills: [], strokes: blue(0.3), strokeWeight: 9 }),
      text: words(1, 38),
      "text, mostly there": words(0.6, 38),
      "text, hardly there": words(0.3, 38),
      "text in a layer hardly there": words(1, 38, { opacity: 0.3 }),
      "small text, hardly there": words(0.3, 14),
      "both fill and stroke": circle(0.3, { strokes: solid(0.9, 0.3, 0.1, 0.5), strokeWeight: 9 }),
      "two fills": circle(0.3, { fills: [...blue(0.3), ...solid(0.9, 0.3, 0.1, 0.3)] }),
      shaded: circle(0.3, { fills: gradient("LINEAR", [{ position: 0, color: { r: 0.2, g: 0.4, b: 0.9, a: 0.3 } }, { position: 1, color: { r: 0.9, g: 0.4, b: 0.2, a: 0.6 } }]) }),
      "text, shaded": words(0.3, 38, { fills: gradient("LINEAR", [{ position: 0, color: { r: 0.2, g: 0.4, b: 0.9, a: 0.3 } }, { position: 1, color: { r: 0.9, g: 0.4, b: 0.2, a: 0.6 } }]) }),
      "text with a stroke": words(0.3, 38, { strokes: solid(0.9, 0.3, 0.1, 0.5), strokeWeight: 3 }),
      "a frame": both((p, x, y, e) => { const f = frame(p, x + 4.3, y + 10.7, 52, 85, blue(0.3), { cornerRadius: 18, clipsContent: true, ...e }); oval(f, 20, 40, 50, 50, solid(0.9, 0.3, 0.1, 0.5)); }),
      "a group": both((p, x, y, e) => group([oval(p, x + 5.3, y + 10.7, 40, 50, blue(0.3)), oval(p, x + 15.3, y + 40.7, 40, 50, solid(0.9, 0.3, 0.1, 0.5))], p, e)),
      "text in a group": both((p, x, y, e) => group([text(p, x + 3.3, y + 5.7, "Go", 38, { style: "Black", fills: blue(0.3) }), oval(p, x + 5.3, y + 50.7, 40, 50, blue(0.3))], p, e)),
      star: both((p, x, y, e) => star(p, x + 2.3, y + 20.7, 60, 60, blue(0.3), e)),
      "blended": words(0.3, 38, { blendMode: "MULTIPLY" }),
    });
  },

  // Patterns whose tiles have another color at each edge, as Figma smooths
  // their texels but none into the next tile's
  async borders() {
    const p = figma.currentPage;
    let made = 0;
    const tile = (more, { w = 24, h = 24, edge = 5, over = 0, of } = {}) => {
      const source = frame(p, 2000 + made++ * 60, 0, w, h, of ?? solid(1, 0.95, 0.85), { clipsContent: false });
      if (!of) {
        rect(source, 0, 6, edge, h - 12, solid(0.9, 0.2, 0.1));
        rect(source, w - edge, 6, edge + over, h - 12, solid(0.1, 0.2, 0.9));
        rect(source, 6, 0, w - 12, edge, solid(0.1, 0.6, 0.3));
        rect(source, 6, h - edge, w - 12, edge + over, solid(0.5, 0.1, 0.6));
      }
      group([source]);
      return [{ type: "PATTERN", sourceNodeId: source.id, tileType: "RECTANGULAR", scalingFactor: 1, spacing: { x: 0, y: 0 }, horizontalAlignment: "START", ...more }];
    };
    const filled = (...of) => { const paint = tile(...of); return (x, y, p) => rect(p, x, y, 140, 120).setFillsAsync(paint); };
    const small = { scalingFactor: 0.4 }, close = { x: -0.25, y: -0.25 }, rows = { tileType: "HORIZONTAL_HEXAGONAL" }, columns = { tileType: "VERTICAL_HEXAGONAL" };
    const shades = [{ position: 0, color: { r: 0, g: 0.2, b: 1, a: 1 } }, { position: 1, color: { r: 1, g: 0.8, b: 0, a: 1 } }];
    const across = gradient("LINEAR", shades), down = gradient("LINEAR", shades, [[0, 1, 0], [-1, 0, 1]]), turned = tile(small);
    await cells({
      whole: filled({}),
      small: filled(small),
      "three quarters": filled({ scalingFactor: 0.75 }),
      "small rows": filled({ ...small, ...rows }),
      "small columns": filled({ ...small, ...columns }),
      "small and apart": filled({ ...small, spacing: { x: 0.25, y: 0.25 } }),
      closer: filled({ spacing: close }),
      "small and closer": filled({ ...small, spacing: close }),
      wide: filled({ scalingFactor: 0.5 }, { w: 36, h: 20 }),
      turned: async (x, y, p) => { const n = rect(p, x + 5, y + 5, 90, 80); await n.setFillsAsync(turned); n.rotation = -15; n.x = x + 35; },
      thin: filled({}, { edge: 1 }),
      "thin and small": filled(small, { edge: 1.5 }),
      "past its frame": filled(small, { over: 8 }),
      shaded: filled({ scalingFactor: 0.9 }, { of: across }),
      "shaded and small": filled(small, { of: across }),
      "shaded down": filled(small, { of: down }),
      "shaded, rows": filled({ ...small, ...rows }, { of: across }),
      "shaded, columns": filled({ scalingFactor: 0.9, ...columns }, { of: down }),
      "shaded and apart": filled({ ...small, spacing: { x: 0.3, y: 0.3 } }, { of: across }),
      "shaded and closer": filled({ ...small, spacing: close }, { of: across }),
    });
  },

  async gradients() {
    const squashed = [[0.7, 0.3, 0], [-0.3, 0.7, 0.3]];
    const full = (fills) => (x, y, p) => rect(p, x, y, 140, 120, fills);
    await cells({
      linear: full(gradient("LINEAR")),
      "linear turned": full(gradient("LINEAR", RAINBOW, turned(35))),
      "linear down": full(gradient("LINEAR", RAINBOW, turned(90))),
      radial: full(gradient("RADIAL")),
      "radial squashed": full(gradient("RADIAL", RAINBOW, squashed)),
      angular: full(gradient("ANGULAR")),
      "angular turned": (x, y, p) => oval(p, x + 10, y, 120, 120, gradient("ANGULAR", RAINBOW, turned(60))),
      diamond: full(gradient("DIAMOND")),
      "diamond turned": full(gradient("DIAMOND", RAINBOW, squashed)),
      "hard stops": full(gradient("LINEAR", [stop(0, 1, 0.8, 0), stop(0.33, 1, 0.8, 0), stop(0.33, 0.9, 0.2, 0.3), stop(0.66, 0.9, 0.2, 0.3), stop(0.66, 0.2, 0.3, 0.6), stop(1, 0.2, 0.3, 0.6)])),
      "clear in the middle": (x, y, p) => { rect(p, x, y + 45, 140, 30, solid(0)); rect(p, x, y, 140, 120, gradient("LINEAR", [stop(0, 1, 0, 0.4), stop(0.5, 1, 0, 0.4, 0), stop(1, 0, 0.6, 1)])); },
      "shorter than the box": full(gradient("LINEAR", TWO, [[3, 0, -1], [0, 3, -1]])),
      "longer than the box": full(gradient("LINEAR", RAINBOW, [[0.3, 0, 0.35], [0, 0.3, 0.35]])),
      "stops off the ends": full(gradient("LINEAR", [stop(0.3, 0, 0, 0), stop(0.7, 1, 1, 1)])),
      "nearly the same": full(gradient("LINEAR", [stop(0, 0.9, 0.9, 0.92), stop(1, 0.95, 0.95, 0.97)], turned(90))),
      "dark and slow": full(gradient("RADIAL", [stop(0, 0.14, 0.12, 0.2), stop(1, 0.03, 0.03, 0.05)])),
      "on a stroke": (x, y, p) => rect(p, x + 10, y + 10, 120, 100, [], { strokes: gradient("LINEAR", RAINBOW), strokeWeight: 14, cornerRadius: 20 }),
      "angular on a stroke": (x, y, p) => oval(p, x + 20, y + 10, 100, 100, [], { strokes: gradient("ANGULAR", [stop(0, 0.2, 0.4, 1, 0), stop(1, 0.2, 0.4, 1)]), strokeWeight: 12 }),
      "two over each other": full([...gradient("LINEAR", TWO), ...gradient("RADIAL", [stop(0, 1, 1, 1, 0.9), stop(1, 1, 1, 1, 0)])]),
      "opacity on the paint": full(gradient("LINEAR", RAINBOW, undefined, { opacity: 0.4 })),
    });
  },


  // Colors that change within a pixel or a few of a wide gradient, between
  // stops that share a place or almost do
  async steps() {
    const p = figma.currentPage, slant = [[1, 0.02, 0], [-0.02, 1, 0]];
    const dark = [0.1, 0.2, 0.6], light = [1, 0.9, 0.4];
    const there = (at, gap) => [stop(at, ...dark), stop(at + gap, ...light)], back = (at, gap) => [stop(at, ...light), stop(at + gap, ...dark)];
    const row = (type, stops) => (y) => rect(p, 10, y, 800, 44, gradient(type, stops, slant));
    const rows = [
      ...[0, 0.0001, 0.0005, 0.0015, 0.003, 0.006, 0.02].map((gap) => row("LINEAR", [...there(0.3, gap), ...back(0.7, gap)])),
      row("LINEAR", [...there(0.3, 0.0001), ...back(0.303, 0.0001), ...there(0.7, 0.0001), ...back(0.7006, 0.0001)]),
      (y) => { rect(p, 10, y, 800, 44, solid(0.1)); row("LINEAR", [stop(0.3, 1, 1, 1), stop(0.3003, 0, 0.8, 1, 0), stop(0.7, 0, 0.8, 1, 0), stop(0.72, 1, 1, 1)])(y); },
      row("RADIAL", [...there(0.4, 0.0001), ...back(0.8, 0.006)]),
      row("ANGULAR", [...there(0.3, 0.0001), ...back(0.8, 0.006)]),
      row("DIAMOND", [...there(0.4, 0.0001), ...back(0.8, 0.006)]),
    ];
    rows.forEach((make, i) => make(14 + i * 58));
  },

  async images() {
    const photo = await picture(800, 600, "jpeg"), wide = await picture(1200, 300), small = await picture(24, 18), clear = await picture(400, 400, "png", 0.7), big = await picture(3000, 2000, "jpeg");
    const full = (fills, more) => (x, y, p) => rect(p, x, y, 140, 120, fills, more);
    const tuned = (filters) => full(image(photo, "FILL", { filters }));
    await cells({
      fill: full(image(photo)),
      fit: full([...solid(0.2), ...image(wide, "FIT")]),
      crop: full(image(photo, "CROP", { imageTransform: [[0.4, 0, 0.3], [0, 0.4, 0.2]] })),
      "crop turned": full(image(photo, "CROP", { imageTransform: [[0.5, 0.2, 0.1], [-0.2, 0.5, 0.3]] })),
      tile: full(image(small, "TILE", { scalingFactor: 1 })),
      "tile turned": full(image(small, "TILE", { scalingFactor: 1.5, rotation: 90 })),
      "fill turned": full(image(wide, "FILL", { rotation: 90 })),
      "fill upside down": full(image(photo, "FILL", { rotation: 180 })),
      "blown up": full(image(small)),
      "shrunk a lot": (x, y, p) => { for (let i = 0; i < 6; i++) rect(p, x + (i % 3) * 46, y + Math.floor(i / 3) * 60, 40 - i * 5, 30 - i * 3, image(big)); },
      "see-through": (x, y, p) => { rect(p, x, y, 140, 120, solid(0.2, 0.6, 0.3)); rect(p, x, y, 140, 120, image(clear, "FIT")); },
      "half there": full(image(photo, "FILL", { opacity: 0.5 })),
      rounded: full(image(photo), { cornerRadius: 30 }),
      "in a circle": (x, y, p) => oval(p, x + 10, y, 120, 120, image(photo)),
      "on a stroke": (x, y, p) => rect(p, x + 10, y + 10, 120, 100, [], { strokes: image(photo), strokeWeight: 18 }),
      exposure: tuned({ exposure: 0.5 }),
      contrast: tuned({ contrast: -0.6 }),
      saturation: tuned({ saturation: -1 }),
      temperature: tuned({ temperature: 0.8, tint: -0.4 }),
      "highlights and shadows": tuned({ highlights: -0.8, shadows: 0.9 }),
      multiplied: full([...image(photo), ...solid(0.2, 0.5, 1, 1, { blendMode: "MULTIPLY" })]),
      "turned itself": (x, y, p) => { const n = rect(p, x, y, 100, 70, image(photo)); n.rotation = -25; n.x = x + 35; n.y = y; },
      "side by side": (x, y, p) => { for (let i = 0; i < 4; i++) rect(p, x + i * 35, y, 35, 120, image(photo, "CROP", { imageTransform: [[0.25, 0, i * 0.25], [0, 1, 0]] })); },
      "behind a gradient": full([...image(photo), ...gradient("LINEAR", [stop(0, 0, 0, 0, 0), stop(1, 0, 0, 0, 0.9)], turned(90))]),
    });
  },

  async strokes() {
    const box = (more) => (x, y, p) => rect(p, x + 20, y + 20, 100, 80, solid(0.85, 0.9, 1), { strokes: solid(0.15, 0.3, 0.7), strokeWeight: 8, ...more });
    const path = (more) => (x, y, p) => vector(p, x + 15, y + 20, "M 0 70 L 35 5 L 60 70 L 80 20 L 110 60", [], { strokes: solid(0.15), strokeWeight: 8, ...more });
    await cells({
      inside: box({ strokeAlign: "INSIDE" }),
      center: box({ strokeAlign: "CENTER" }),
      outside: box({ strokeAlign: "OUTSIDE" }),
      "inside rounded": box({ strokeAlign: "INSIDE", cornerRadius: 24 }),
      "outside rounded": box({ strokeAlign: "OUTSIDE", cornerRadius: 24 }),
      "each side its own": (x, y, p) => Object.assign(box({ strokeAlign: "INSIDE" })(x, y, p), { strokeTopWeight: 1, strokeRightWeight: 4, strokeBottomWeight: 12, strokeLeftWeight: 0 }),
      dashed: box({ dashPattern: [12, 6], strokeWeight: 3 }),
      dotted: box({ dashPattern: [0.01, 8], strokeCap: "ROUND", strokeWeight: 4 }),
      "dashed circle": (x, y, p) => oval(p, x + 20, y + 10, 100, 100, [], { strokes: solid(0.8, 0.2, 0.3), strokeWeight: 4, dashPattern: [14, 5, 3, 5] }),
      hairlines: (x, y, p) => [0.25, 0.5, 0.75, 1, 1.5, 2, 3].forEach((w, i) => line(p, x, y + 8 + i * 16, 140, w)),
      "hairlines turned": (x, y, p) => { for (let i = 0; i < 9; i++) line(p, x + 10, y + 110, 110, 1).rotation = i * 11; },
      "miter joins": path({ strokeJoin: "MITER" }),
      "round joins": path({ strokeJoin: "ROUND", strokeCap: "ROUND" }),
      "bevel joins": path({ strokeJoin: "BEVEL", strokeCap: "SQUARE" }),
      "half there": path({ opacity: 0.5 }),
      arrows: (x, y, p) => ["ARROW_LINES", "ARROW_EQUILATERAL", "TRIANGLE_FILLED", "CIRCLE_FILLED", "DIAMOND_FILLED"].forEach((strokeCap, i) => line(p, x + 10, y + 12 + i * 24, 115, 2, { strokeCap })),
      "two paints": box({ strokes: [...solid(0.9, 0.2, 0.2), ...solid(0.2, 0.2, 1, 0.5)], strokeWeight: 10 }),
      "see-through over its fill": box({ strokes: solid(0.9, 0.1, 0.1, 0.4), strokeWeight: 16, strokeAlign: "INSIDE" }),
      "thicker than the shape": (x, y, p) => rect(p, x + 50, y + 40, 40, 30, solid(1, 0.8, 0.2), { strokes: solid(0.2, 0.3, 0.6), strokeWeight: 30, strokeAlign: "INSIDE" }),
      curves: (x, y, p) => vector(p, x + 10, y + 10, "M 0 80 C 20 -40 60 -20 60 50 C 60 120 110 100 115 10", [], { strokes: solid(0.5, 0.2, 0.7), strokeWeight: 6, strokeCap: "ROUND" }),
    });
  },

  async corners() {
    const blue = solid(0.25, 0.45, 0.95);
    await cells({
      rounded: (x, y, p) => rect(p, x, y, 140, 120, blue, { cornerRadius: 20 }),
      "each its own": (x, y, p) => rect(p, x, y, 140, 120, blue, { topLeftRadius: 0, topRightRadius: 10, bottomRightRadius: 40, bottomLeftRadius: 60 }),
      pill: (x, y, p) => rect(p, x, y + 40, 140, 40, blue, { cornerRadius: 999 }),
      smooth: (x, y, p) => rect(p, x + 10, y, 120, 120, blue, { cornerRadius: 40, cornerSmoothing: 1 }),
      "a little smooth": (x, y, p) => rect(p, x + 10, y, 120, 120, blue, { cornerRadius: 30, cornerSmoothing: 0.6 }),
      "hardly rounded": (x, y, p) => { for (let i = 0; i < 6; i++) rect(p, x + i * 23, y, 20, 120, blue, { cornerRadius: 0.5 + i * 0.5 }); },
      ellipse: (x, y, p) => oval(p, x, y, 140, 120, blue),
      donut: (x, y, p) => oval(p, x + 10, y, 120, 120, blue, { arcData: { startingAngle: 0, endingAngle: Math.PI * 2, innerRadius: 0.6 } }),
      arc: (x, y, p) => oval(p, x + 10, y, 120, 120, blue, { arcData: { startingAngle: -1, endingAngle: 3.2, innerRadius: 0.4 } }),
      pie: (x, y, p) => { let at = 0; [0.4, 0.25, 0.2, 0.15].forEach((part, i) => oval(p, x + 10, y, 120, 120, solid(0.2 + i * 0.2, 0.4, 0.9 - i * 0.15), { arcData: { startingAngle: at, endingAngle: (at += part * Math.PI * 2), innerRadius: 0 } })); },
      polygon: (x, y, p) => { const n = figma.createPolygon(); n.pointCount = 6; put(p, n, x + 10, y, 120, 120); n.fills = blue; n.cornerRadius = 10; },
      star: (x, y, p) => star(p, x + 10, y, 120, 120, blue, { pointCount: 7, innerRadius: 0.5 }),
      "star rounded": (x, y, p) => star(p, x + 10, y, 120, 120, blue, { cornerRadius: 8, strokes: solid(0.1), strokeWeight: 3 }),
      "bigger than half": (x, y, p) => rect(p, x, y, 60, 120, blue, { cornerRadius: 50 }),
      "tiny dots": (x, y, p) => { for (let i = 0; i < 35; i++) oval(p, x + (i % 7) * 20, y + Math.floor(i / 7) * 24, 1 + i * 0.35, 1 + i * 0.35, solid(0.1)); },
    });
  },

  async vectors() {
    const crossed = "M 60 0 L 95 110 L 0 40 L 120 40 L 25 110 Z";
    const two = (p, x, y) => [rect(p, x + 10, y + 10, 80, 70), oval(p, x + 50, y + 40, 80, 70)];
    const joined = (how, more) => (x, y, p) => Object.assign(figma[how](two(p, x, y), p), { fills: solid(0.2, 0.6, 0.5), ...more });
    const ICONS = ["M 3 8 L 7 12 L 13 4", "M 8 2 L 8 14 M 2 8 L 14 8", "M 2 4 L 14 4 M 2 8 L 14 8 M 2 12 L 10 12", "M 8 2 C 4 2 2 5 2 8 C 2 11 5 14 8 14 C 11 14 14 11 14 8 C 14 5 11 2 8 2 M 8 5 L 8 8 L 10 10"];
    await cells({
      "winding nonzero": (x, y, p) => vector(p, x + 10, y + 5, crossed),
      "winding evenodd": (x, y, p) => vector(p, x + 10, y + 5, crossed, solid(0.6), {}, "EVENODD"),
      hole: (x, y, p) => vector(p, x + 10, y + 5, "M 0 0 L 120 0 L 120 110 L 0 110 Z M 30 30 L 30 80 L 90 80 L 90 30 Z", solid(0.3, 0.5, 0.4)),
      union: joined("union"),
      subtract: joined("subtract"),
      intersect: joined("intersect"),
      exclude: joined("exclude"),
      "union stroked": joined("union", { fills: solid(1, 0.9, 0.5), strokes: solid(0.2), strokeWeight: 4 }),
      blob: (x, y, p) => vector(p, x + 10, y + 5, "M 60 0 C 110 0 130 40 110 70 C 90 110 60 90 40 110 C 10 130 -10 70 10 40 C 20 20 30 0 60 0 Z", gradient("LINEAR", RAINBOW)),
      "cusps and loops": (x, y, p) => vector(p, x + 10, y + 10, "M 0 50 C 120 -60 -20 160 110 50 C 60 90 60 10 0 50 Z", solid(0.7, 0.3, 0.6), { strokes: solid(0.1), strokeWeight: 1 }),
      "spiral of points": (x, y, p) => { let d = "M 65 55"; for (let i = 1; i < 260; i++) d += ` L ${(65 + Math.cos(i * 0.15) * i * 0.21).toFixed(2)} ${(55 + Math.sin(i * 0.15) * i * 0.21).toFixed(2)}`; vector(p, x + 10, y, d, [], { strokes: solid(0.15, 0.2, 0.5), strokeWeight: 1.5 }); },
      icons: (x, y, p) => { for (let i = 0; i < 20; i++) vector(p, x + (i % 5) * 28, y + Math.floor(i / 5) * 30, ICONS[i % 4], [], { strokes: solid(0.2), strokeWeight: 1 + (i % 3) * 0.25, strokeCap: "ROUND", strokeJoin: "ROUND" }); },
      "wide and flat": (x, y, p) => vector(p, x, y + 50, "M 0 0 L 140 0.4 L 140 1 L 0 0.6 Z M 0 10 L 140 10.2 L 0 10.4 Z", solid(0)),
      "many pieces": (x, y, p) => { let d = ""; for (let i = 0; i < 140; i++) { const cx = (i % 14) * 10, cy = Math.floor(i / 14) * 12; d += `M ${cx} ${cy} L ${cx + 8} ${cy + 2} L ${cx + 3} ${cy + 9} Z `; } vector(p, x, y, d, solid(0.8, 0.35, 0.2)); },
      flipped: (x, y, p) => { vector(p, x, y, "M 0 0 L 100 20 L 40 100 Z", gradient("LINEAR")).relativeTransform = [[-1, 0, x + 120], [0, 1, y + 10]]; },
    });
  },

  async text() {
    const p = figma.currentPage;
    let [x, y] = [10, 10];
    for (const size of [6, 8, 9, 10, 11, 12, 13, 14, 16, 18, 20, 24, 32, 48]) { text(p, x, y, `Hamburgefonstiv ${size}`, size); y += Math.ceil(size * 1.35) + 2; }
    x = 440; y = 10;
    for (const style of ["Thin", "Regular", "Medium", "Semi Bold", "Bold", "Black", "Italic"]) { text(p, x, y, `${style} 0123456789`, 15, { style }); y += 23; }
    const next = (characters, size, more, step) => { text(p, x, y, characters, size, more); y += step; };
    next("Underlined gypsy", 16, { textDecoration: "UNDERLINE" }, 26);
    next("Struck through", 16, { textDecoration: "STRIKETHROUGH" }, 26);
    next("Wide apart", 14, { letterSpacing: { unit: "PIXELS", value: 4 } }, 24);
    next("Close together", 14, { letterSpacing: { unit: "PERCENT", value: -6 } }, 24);
    next("all in capitals", 14, { textCase: "UPPER" }, 24);
    next("Lined through and under", 12, { textDecoration: "UNDERLINE", textDecorationStyle: "WAVY" }, 26);
    next("Gradient", 40, { style: "Bold", fills: gradient("LINEAR", RAINBOW) }, 52);
    next("Outline", 40, { style: "Bold", fills: [], strokes: solid(0.2, 0.3, 0.9), strokeWeight: 1 }, 52);
    next("Faded", 30, { style: "Bold", opacity: 0.35 }, 0);
    x = 660; y = 10;
    for (const textAlignHorizontal of ["LEFT", "CENTER", "RIGHT", "JUSTIFIED"]) {
      const t = text(p, x, y, LOREM, 10, { textAlignHorizontal, textAutoResize: "HEIGHT" });
      t.resize(150, t.height); y += t.height + 10;
    }
    const cut = text(p, x, y, LOREM, 11, { textAutoResize: "HEIGHT", textTruncation: "ENDING", maxLines: 2 }); cut.resize(150, cut.height); y += 40;
    text(p, x, y + 60, "Turned text", 18).rotation = 20;
    text(p, x, y + 80, "Ünïcödé ąęß → ½ € ©", 14);
    rect(p, x, y + 110, 150, 60, solid(0.1, 0.1, 0.14));
    text(p, x + 10, y + 118, "Light on dark 11", 11, { fills: solid(1) });
    text(p, x + 10, y + 138, "Dim on dark 11", 11, { fills: solid(1, 1, 1, 0.5) });
  },

  async shadows() {
    const box = (effects, more = {}) => (x, y, p) => rect(p, x + 25, y + 20, 90, 75, solid(1), { effects, ...more });
    await cells({
      drop: box([shadow()]),
      "drop rounded": box([shadow({ radius: 20 })], { cornerRadius: 20 }),
      hard: box([shadow({ radius: 0, offset: { x: 8, y: 8 } })]),
      spread: box([shadow({ spread: 8, radius: 6 })], { cornerRadius: 12 }),
      "spread in": box([shadow({ spread: -10, radius: 10, offset: { x: 0, y: 18 } })]),
      "three of them": box([shadow({ offset: { x: 0, y: 1 }, radius: 2 }), shadow({ radius: 10, color: { r: 0.2, g: 0.2, b: 0.8, a: 0.3 } }), shadow({ offset: { x: 0, y: 14 }, radius: 24, color: { r: 0.9, g: 0.2, b: 0.4, a: 0.3 } })]),
      "colored glow": box([shadow({ offset: { x: 0, y: 0 }, radius: 24, color: { r: 0.2, g: 0.5, b: 1, a: 0.9 } })]),
      inner: box([inner()]),
      "inner rounded": box([inner({ radius: 16, offset: { x: 6, y: 6 } })], { cornerRadius: 24 }),
      "inner spread": box([inner({ spread: 8, radius: 4 })], { cornerRadius: 12 }),
      "inner and drop": box([inner({ color: { r: 1, g: 1, b: 1, a: 0.8 } }), shadow()], { fills: solid(0.3, 0.5, 0.9) }),
      "behind see-through": box([shadow({ showShadowBehindNode: true })], { fills: solid(0.3, 0.6, 1, 0.4) }),
      "not behind see-through": box([shadow({ showShadowBehindNode: false })], { fills: solid(0.3, 0.6, 1, 0.4) }),
      "of a stroke alone": box([shadow()], { fills: [], strokes: solid(0.2), strokeWeight: 6 }),
      "of text": (x, y, p) => text(p, x + 10, y + 30, "Shadow", 34, { style: "Bold", effects: [shadow({ radius: 6 })] }),
      "inside text": (x, y, p) => text(p, x + 10, y + 30, "Inner", 40, { style: "Bold", fills: solid(0.9, 0.6, 0.3), effects: [inner({ radius: 3, offset: { x: 1, y: 2 } })] }),
      "of a group": (x, y, p) => group([oval(p, x + 20, y + 20, 60, 60, solid(0.9, 0.4, 0.4)), rect(p, x + 60, y + 45, 55, 45, solid(0.4, 0.7, 0.5))], p, { effects: [shadow({ radius: 10 })] }),
      "of a star": (x, y, p) => star(p, x + 25, y + 15, 90, 90, solid(1, 0.8, 0.2), { effects: [shadow(), inner({ color: { r: 0.8, g: 0.3, b: 0, a: 0.6 } })] }),
      multiplied: (x, y, p) => { rect(p, x, y, 140, 120, gradient("LINEAR", RAINBOW)); box([shadow({ blendMode: "MULTIPLY", color: { r: 0.4, g: 0.2, b: 0.8, a: 0.8 } })])(x, y, p); },
      "of a frame that clips": (x, y, p) => oval(frame(p, x + 25, y + 20, 90, 75, [], { clipsContent: true, cornerRadius: 10, effects: [shadow()] }), 30, 30, 90, 90, solid(0.3, 0.5, 0.9)),
    });
  },

  async blurs() {
    const bars = (p, x, y) => { for (let i = 0; i < 7; i++) rect(p, x + i * 20, y, 12, 120, solid(0.9 - i * 0.12, 0.3, 0.2 + i * 0.1)); };
    const over = (more) => (x, y, p) => { bars(p, x, y); rect(p, x + 20, y + 20, 100, 80, solid(1, 1, 1, 0.3), { effects: [behind(10)], ...more }); };
    const slow = { blurType: "PROGRESSIVE", startRadius: 0, startOffset: { x: 0.5, y: 0 }, endOffset: { x: 0.5, y: 1 } };
    await cells({
      layer: (x, y, p) => rect(p, x + 20, y + 20, 100, 80, solid(0.2, 0.4, 0.9), { effects: [blur(8)] }),
      "a little": (x, y, p) => text(p, x + 10, y + 30, "Soft", 48, { style: "Bold", effects: [blur(1.5)] }),
      "a lot": (x, y, p) => oval(p, x + 30, y + 20, 80, 80, solid(0.9, 0.2, 0.5), { effects: [blur(50)] }),
      "a stroke": (x, y, p) => rect(p, x + 20, y + 20, 100, 80, [], { strokes: solid(0.1), strokeWeight: 6, effects: [blur(4)] }),
      "a group": (x, y, p) => group([oval(p, x + 20, y + 20, 60, 60, solid(0.9, 0.4, 0.4)), rect(p, x + 60, y + 45, 55, 45, solid(0.4, 0.7, 0.5))], p, { effects: [blur(6)] }),
      behind: over(),
      "behind rounded": over({ cornerRadius: 30, effects: [behind(20)] }),
      "behind with a stroke": over({ fills: solid(0, 0, 0, 0.3), cornerRadius: 16, strokes: solid(1, 1, 1, 0.5), strokeWeight: 1, effects: [behind(14)] }),
      "behind behind": (x, y, p) => { bars(p, x, y); rect(p, x + 5, y + 10, 90, 60, solid(1, 1, 1, 0.3), { effects: [behind(8)] }); rect(p, x + 50, y + 45, 85, 65, solid(0.2, 0.3, 1, 0.2), { effects: [behind(8)] }); },
      "behind nothing": (x, y, p) => rect(p, x + 20, y + 20, 100, 80, solid(1, 1, 1, 0.5), { effects: [behind(10)] }),
      "progressive layer": (x, y, p) => rect(p, x + 10, y + 10, 120, 100, gradient("LINEAR", RAINBOW), { effects: [{ ...blur(20), ...slow }] }),
      "progressive behind": (x, y, p) => { bars(p, x, y); rect(p, x, y, 140, 120, solid(1, 1, 1, 0.01), { effects: [{ ...behind(20), ...slow }] }); },
      "progressive text": (x, y, p) => text(p, x, y, LOREM, 10, { textAutoResize: "HEIGHT", effects: [{ ...blur(8), ...slow }] }).resize(140, 100),
      "behind in a card": (x, y, p) => { const f = frame(p, x, y, 140, 120, gradient("LINEAR", RAINBOW), { clipsContent: true, cornerRadius: 20 }); oval(f, 60, 20, 60, 60, solid(1)); frame(f, 0, 70, 140, 50, solid(1, 1, 1, 0.3), { effects: [behind(12)] }); },
      "with a shadow": (x, y, p) => rect(p, x + 25, y + 20, 90, 70, solid(0.3, 0.7, 0.5), { effects: [blur(4), shadow()] }),
      "behind turned": (x, y, p) => { bars(p, x, y); rect(p, x + 15, y + 40, 100, 60, solid(1, 1, 1, 0.3), { effects: [behind(10)], cornerRadius: 12, rotation: 30 }); },
      "behind in a turned frame": (x, y, p) => { const f = frame(p, x + 10, y + 40, 110, 80, gradient("LINEAR", RAINBOW), { rotation: 20 }); oval(f, 30, 10, 50, 50, solid(1)); rect(f, 20, 25, 70, 40, solid(0, 0, 0, 0.2), { effects: [behind(8)] }); },
    });
  },

  async textures() {
    const noise = (more) => ({ type: "NOISE", noiseType: "MONOTONE", noiseSize: 2, density: 0.5, color: { r: 0, g: 0, b: 0, a: 0.6 }, visible: true, ...more });
    const texture = (more) => ({ type: "TEXTURE", noiseSize: 4, radius: 8, clipToShape: false, visible: true, ...more });
    const glass = (more = {}) => ({ type: "GLASS", visible: true, lightIntensity: 0.6, lightAngle: 45, refraction: 0.6, depth: 14, dispersion: 0.3, radius: 4, ...more });
    const lens = (more, cornerRadius = 24) => (x, y, p) => {
      for (let i = 0; i < 12; i++) rect(p, x, y + i * 10, 140, 5, solid(0.2 + (i % 3) * 0.3, 0.4, 0.9 - i * 0.06));
      frame(p, x + 20, y + 20, 100, 80, solid(1, 1, 1, 0.1), { cornerRadius, effects: [glass(more)] });
    };
    await cells({
      noise: (x, y, p) => rect(p, x, y, 140, 120, solid(0.9, 0.7, 0.4), { effects: [noise()] }),
      "noise fine": (x, y, p) => rect(p, x, y, 140, 120, solid(0.9, 0.7, 0.4), { effects: [noise({ noiseSize: 0.5, density: 0.8 })] }),
      "noise two colors": (x, y, p) => rect(p, x, y, 140, 120, solid(0.9), { effects: [noise({ noiseType: "DUOTONE", noiseSize: 4, secondaryColor: { r: 1, g: 0, b: 0, a: 0.7 } })] }),
      "noise of every color": (x, y, p) => rect(p, x, y, 140, 120, solid(0.5), { effects: [noise({ noiseType: "MULTITONE", noiseSize: 3, opacity: 0.6 })] }),
      "noise on a circle": (x, y, p) => oval(p, x + 10, y, 120, 120, gradient("LINEAR"), { effects: [noise({ noiseSize: 1.5 }), shadow()] }),
      texture: (x, y, p) => rect(p, x + 10, y + 10, 120, 100, solid(0.3, 0.5, 0.8), { effects: [texture()] }),
      "texture clipped": (x, y, p) => rect(p, x + 10, y + 10, 120, 100, gradient("LINEAR", RAINBOW), { effects: [texture({ noiseSize: 8, radius: 14, clipToShape: true })] }),
      "texture on text": (x, y, p) => text(p, x, y + 30, "Rough", 44, { style: "Black", effects: [texture({ noiseSize: 2, radius: 5 })] }),
      glass: lens(),
      "glass frosted": lens({ radius: 20, dispersion: 0 }),
      "glass thick": lens({ depth: 40, refraction: 1 }, 40),
      "glass square": lens({ depth: 10 }, 0),
      "glass on glass": (x, y, p) => { lens()(x, y, p); frame(p, x + 60, y + 50, 70, 60, solid(0.5, 0.7, 1, 0.1), { cornerRadius: 30, effects: [glass({ depth: 20 })] }); },
    });
  },

  async glass() {
    const photo = await picture(400, 300);
    const glass = (more = {}) => ({ type: "GLASS", visible: true, lightIntensity: 0.6, lightAngle: 45, refraction: 0.8, depth: 20, dispersion: 0.3, radius: 3, ...more });
    const bars = (p, x, y) => { for (let i = 0; i < 12; i++) rect(p, x, y + i * 10, 140, 5, solid(0.2 + (i % 3) * 0.3, 0.4, 0.9 - i * 0.06)); };
    const lens = (make, more) => (x, y, p) => { bars(p, x, y); Object.assign(make(p, x, y), { effects: [glass(more)] }); };
    const clear = solid(1, 1, 1, 0.1);
    const box = (more = {}) => (p, x, y) => frame(p, x + 20, y + 20, 100, 80, clear, { cornerRadius: 24, ...more });
    await cells({
      "a circle": lens((p, x, y) => oval(p, x + 20, y + 10, 100, 100, clear)),
      "an oval": lens((p, x, y) => oval(p, x + 5, y + 25, 130, 70, clear)),
      "a star": lens((p, x, y) => star(p, x + 10, y, 120, 120, clear)),
      "half a ring": lens((p, x, y) => oval(p, x + 10, y + 5, 120, 120, clear, { arcData: { startingAngle: 0, endingAngle: 4, innerRadius: 0.4 } })),
      text: lens((p, x, y) => text(p, x, y + 10, "Aa", 90, { style: "Black", fills: clear })),
      "uneven corners": lens(box({ topLeftRadius: 40, topRightRadius: 0, bottomRightRadius: 20, bottomLeftRadius: 8 })),
      "smooth corners": lens(box({ cornerRadius: 36, cornerSmoothing: 1 })),
      "smooth uneven": lens(box({ topLeftRadius: 36, topRightRadius: 10, bottomRightRadius: 24, bottomLeftRadius: 0, cornerSmoothing: 0.6 })),
      turned: lens((p, x, y) => frame(p, x + 10, y + 50, 100, 60, clear, { cornerRadius: 20, rotation: 25 })),
      "a turned oval": lens((p, x, y) => oval(p, x + 15, y + 45, 100, 60, clear, { rotation: 20 })),
      "lit from above": lens(box(), { lightAngle: 90, lightIntensity: 1 }),
      "lit from the right": lens(box(), { lightAngle: 0, lightIntensity: 1 }),
      "not lit": lens(box(), { lightIntensity: 0 }),
      "all dispersed": lens(box(), { dispersion: 1, depth: 40 }),
      "a pill": lens((p, x, y) => frame(p, x + 5, y + 40, 130, 40, clear, { cornerRadius: 20 }), { depth: 30 }),
      "over a photo": (x, y, p) => { rect(p, x, y, 140, 120, image(photo)); frame(p, x + 15, y + 30, 110, 60, solid(1, 1, 1, 0.15), { cornerRadius: 30, effects: [glass({ radius: 6 }), shadow()] }); },
      "with things in it": (x, y, p) => { bars(p, x, y); const f = frame(p, x + 10, y + 20, 120, 80, clear, { cornerRadius: 20, clipsContent: true, strokes: solid(1, 1, 1, 0.6), strokeWeight: 1, effects: [glass()] }); text(f, 14, 14, "Glass", 24, { style: "Bold" }); oval(f, 80, 45, 50, 50, solid(0.9, 0.3, 0.4)); },
      "in a card": (x, y, p) => { const f = frame(p, x, y, 140, 120, gradient("LINEAR", RAINBOW), { clipsContent: true, cornerRadius: 20 }); oval(f, 60, 20, 60, 60, solid(1)); frame(f, 20, 60, 140, 80, clear, { cornerRadius: 24, effects: [glass()] }); },
      "half there": lens(box({ opacity: 0.5 })),
      "over nothing": (x, y, p) => frame(p, x + 20, y + 20, 100, 80, clear, { cornerRadius: 24, effects: [glass()] }),
    });
  },

  // Every setting of it, as far as each goes, on every kind of shape
  async glass_settings() {
    const photo = await picture(400, 300);
    const glass = (more = {}) => ({ type: "GLASS", visible: true, lightIntensity: 0.6, lightAngle: 45, refraction: 0.8, depth: 20, dispersion: 0.3, radius: 3, splay: 0, ...more });
    const all = { lightIntensity: 1, lightAngle: 74, refraction: 1, depth: 100, dispersion: 1, radius: 26, splay: 1 };
    const bars = (p, x, y) => { for (let i = 0; i < 12; i++) rect(p, x, y + i * 10, 140, 5, solid(0.2 + (i % 3) * 0.3, 0.4, 0.9 - i * 0.06)); rect(p, x + 65, y, 10, 120, solid(0.95, 0.75, 0.1)); };
    const lens = (make, more) => (x, y, p) => { bars(p, x, y); Object.assign(make(p, x, y), { effects: [glass(more)] }); };
    const clear = solid(1, 1, 1, 0.1);
    const box = (more = {}) => (p, x, y) => frame(p, x + 20, y + 20, 100, 80, clear, { cornerRadius: 24, ...more });
    const round = (p, x, y) => oval(p, x + 20, y + 10, 100, 100, clear);
    const letters = (p, x, y) => text(p, x, y + 10, "Aa", 90, { style: "Black", fills: clear });
    const uneven = box({ topLeftRadius: 40, topRightRadius: 0, bottomRightRadius: 20, bottomLeftRadius: 8 });
    await cells({
      splayed: lens(box(), { splay: 1 }),
      "half splayed": lens(box(), { splay: 0.5 }),
      "a splayed circle": lens(round, { splay: 1 }),
      "splayed text": lens(letters, { splay: 1 }),
      "splayed uneven": lens(uneven, { splay: 1 }),
      "all the way": lens(box(), all),
      "a circle all the way": lens(round, all),
      "text all the way": lens(letters, all),
      "uneven all the way": lens(uneven, all),
      "all but blurred": lens(box(), { ...all, radius: 0 }),
      "a circle all but blurred": lens(round, { ...all, radius: 0 }),
      "text all but blurred": lens(letters, { ...all, radius: 0 }),
      "very shallow": lens(box(), { depth: 1, refraction: 1, lightIntensity: 1 }),
      "a very shallow circle": lens(round, { depth: 1, refraction: 1, lightIntensity: 1 }),
      "only lit": lens(letters, { refraction: 0, dispersion: 0, radius: 0, lightIntensity: 1, lightAngle: 200 }),
      "only blurred": lens(box(), { refraction: 0, dispersion: 0, radius: 60, lightIntensity: 0 }),
      "only bent": lens(uneven, { refraction: 0.5, dispersion: 0, radius: 0, lightIntensity: 0, depth: 40 }),
      "in a turned frame": (x, y, p) => { bars(p, x, y); const f = frame(p, x + 15, y + 50, 110, 70, [], { rotation: 30 }); frame(f, 5, 5, 100, 60, clear, { cornerRadius: 20, effects: [glass({ splay: 0.4, lightIntensity: 1 })] }); },
      mirrored: (x, y, p) => { bars(p, x, y); const n = frame(p, x, y, 100, 80, clear, { topLeftRadius: 40, bottomRightRadius: 20, effects: [glass({ lightIntensity: 1 })] }); n.relativeTransform = [[-1, 0, n.x + 120], [0, 1, n.y + 20]]; },
      "with all else": (x, y, p) => { rect(p, x, y, 140, 120, image(photo)); rect(p, x + 20, y + 20, 100, 80, gradient("LINEAR", [stop(0, 1, 1, 1, 0.4), stop(1, 1, 1, 1, 0)]), { cornerRadius: 20, strokes: gradient("LINEAR", [stop(0, 1, 1, 1, 0.9), stop(1, 1, 1, 1, 0.1)]), strokeWeight: 2, effects: [glass({ splay: 0.3 }), inner({ color: { r: 1, g: 1, b: 1, a: 0.6 } }), shadow()] }); },
    });
  },

  // What shows what's behind it on a page with no background, where that's
  // see-through too
  async glass_clear() {
    figma.currentPage.backgrounds = solid(1, 1, 1, 1, { visible: false });
    const glass = (more = {}) => ({ type: "GLASS", visible: true, lightIntensity: 0.8, lightAngle: 74, refraction: 1, depth: 40, dispersion: 0.5, radius: 10, splay: 0.5, ...more });
    const clear = solid(1, 1, 1, 0.1);
    // Over half of it, striped so it'd be seen sharp through what's over it
    const card = (p, x, y, more = {}) => { const f = frame(p, x, y + 55, 140, 65, solid(1, 0.1, 0.6), { clipsContent: true, cornerRadius: 10, ...more }); for (let i = 0; i < 5; i++) rect(f, 10 + i * 28, 0, 10, 65, i % 2 ? solid(1) : solid(0.3, 0, 0.3)); return f; };
    const over = (make, more, under) => (x, y, p) => { card(p, x, y, under); Object.assign(make(p, x, y), { effects: [].concat(more ?? glass()) }); };
    const box = (more = {}) => (p, x, y) => frame(p, x + 20, y + 15, 100, 80, clear, { cornerRadius: 24, ...more });
    const round = (p, x, y) => oval(p, x + 20, y + 10, 100, 100, clear);
    const letters = (p, x, y) => text(p, x, y + 5, "Aa", 90, { style: "Black", fills: clear });
    const slow = { blurType: "PROGRESSIVE", startRadius: 0, startOffset: { x: 0.5, y: 0 }, endOffset: { x: 0.5, y: 1 } };
    await cells({
      "glass over half": over(box()),
      "a circle over half": over(round),
      "text over half": over(letters),
      "uneven over half": over(box({ topLeftRadius: 40, topRightRadius: 0, bottomRightRadius: 20, bottomLeftRadius: 8 })),
      "all the way": over(box(), glass({ lightIntensity: 1, depth: 100, dispersion: 1, radius: 26, splay: 1 })),
      "only lit": over(box(), glass({ refraction: 0, dispersion: 0, radius: 0, lightIntensity: 1 })),
      "over something half there": over(box(), glass(), { opacity: 0.5 }),
      "half there itself": over(box({ opacity: 0.5 })),
      "over a shadow": over(box(), glass(), { effects: [shadow({ radius: 30, spread: 4, color: { r: 1, g: 0, b: 0.8, a: 1 } })] }),
      "over more glass": (x, y, p) => { over(box())(x, y, p); oval(p, x + 70, y + 40, 60, 60, clear, { effects: [glass({ depth: 15 })] }); },
      turned: over((p, x, y) => frame(p, x + 10, y + 45, 100, 60, clear, { cornerRadius: 20, rotation: 25 })),
      "multiplied": over(box({ blendMode: "MULTIPLY" })),
      "over what blends": (x, y, p) => { card(p, x, y); rect(p, x + 30, y + 40, 60, 60, solid(0.5, 0.9, 0.4), { blendMode: "MULTIPLY" }); box()(p, x, y).effects = [glass()]; },
      "in a group half there": (x, y, p) => { const c = card(p, x, y), b = box()(p, x, y); b.effects = [glass()]; group([c, b], p, { opacity: 0.5 }); },
      "in a clear frame": (x, y, p) => { const f = frame(p, x, y, 140, 120, [], { clipsContent: true, cornerRadius: 30 }); card(f, 0, 0); box()(f, 0, 0).effects = [glass()]; },
      "a blur over half": over(box(), behind(16)),
      "text blurring half": over(letters, behind(16)),
      "a blur over half there": over(box(), behind(16), { opacity: 0.5 }),
      "a slow blur over half": over(box(), { ...behind(24), ...slow }),
      "a blur half there": over(box({ opacity: 0.5 }), behind(16)),
      "set to normal": over(box({ blendMode: "NORMAL", opacity: 0.6 })),
      "half there with what blends": (x, y, p) => { card(p, x, y); const f = box({ opacity: 0.5 })(p, x, y); f.effects = [glass()]; oval(f, 30, 20, 60, 60, solid(0.5, 0.9, 0.4), { blendMode: "MULTIPLY" }); },
      "masked": (x, y, p) => { card(p, x, y); const b = box()(p, x, y); b.effects = [glass()]; mask(oval(p, x + 30, y + 10, 90, 90), [b], p); },
      "with a shadow and a stroke": over(box({ strokes: solid(1, 1, 1, 0.5), strokeWeight: 2 }), [glass(), shadow(), inner({ color: { r: 1, g: 1, b: 1, a: 0.5 } })]),
      "in a frame half there": (x, y, p) => { const f = frame(p, x, y, 140, 120, solid(0.1, 0.4, 0.9, 0.3), { opacity: 0.5, blendMode: "PASS_THROUGH" }); card(f, 0, 0); box()(f, 0, 0).effects = [glass()]; },
    });
  },

  // Glass on what isn't a plain box of its own: it bends along the outline of
  // all that's in it
  async glass_groups() {
    const photo = await picture(400, 300);
    const glass = (more = {}) => ({ type: "GLASS", visible: true, lightIntensity: 0.1, lightAngle: 217, refraction: 0.6, depth: 33, dispersion: 0, radius: 1, splay: 0, ...more });
    const tint = solid(0.6, 0.95, 0.55, 0.2), uneven = { topLeftRadius: 13, topRightRadius: 11, bottomRightRadius: 40, bottomLeftRadius: 43 };
    const on = (make, more) => (x, y, p) => { rect(p, x, y, 140, 120, image(photo)); make(p, x + 20, y + 15).effects = [glass(more)]; };
    const round = (p, x, y, more = {}) => oval(p, x, y, 100, 85, tint, more);
    const masked = (kind, [dx, dy, w, h] = [0, 0, 100, 85], more = {}, type = "ALPHA", fills = solid(1)) => (p, x, y) => mask(kind(p, x, y, 100, 85, fills), [rect(p, x + dx, y + dy, w, h, tint, more)], p, type);
    const clipping = (...at) => (p, x, y) => { const f = frame(p, x, y, 100, 85, [], { clipsContent: true }); oval(f, ...at, tint); return f; };
    await cells({
      "a circle": on(round),
      "a circle in a group": on((p, x, y) => group([round(p, x, y)], p)),
      "two in a group": on((p, x, y) => group([rect(p, x, y, 60, 90, tint), rect(p, x + 35, y, 70, 50, tint)], p)),
      "masked by a circle": on(masked(oval)),
      "masked, the box bigger": on(masked(oval, [-10, -10, 120, 105])),
      "masked, the box smaller": on(masked(oval, [10, 10, 80, 65])),
      "masked, the box past a corner": on(masked(oval, [-10, -10, 110, 95])),
      "a box masked by a box": on(masked(rect, [10, 10, 110, 65])),
      "masked, uneven": on(masked(oval, [-10, 5, 110, 90], uneven), { splay: 0.877, dispersion: 0.2 }),
      "masked by its outline": on(masked(oval, undefined, {}, "VECTOR")),
      "masked by how light it is": on(masked(oval, undefined, {}, "LUMINANCE", solid(0.9))),
      "masked, shallow": on(masked(oval), { depth: 10, refraction: 0.8 }),
      "masked, deep": on(masked(oval), { depth: 90, splay: 0.3 }),
      "masked, lit": on(masked(oval), { lightIntensity: 0.8, splay: 0.3 }),
      "a clipping frame": on(clipping(0, 0, 100, 85)),
      "a clipping frame cutting it": on(clipping(0, -20, 120, 105)),
      "blurred in a group": on((p, x, y) => group([round(p, x, y, { effects: [blur(8)] })], p)),
      "half there in a group": on((p, x, y) => group([round(p, x, y, { opacity: 0.5 })], p)),
      "fading in a group": on((p, x, y) => group([oval(p, x, y, 100, 85, gradient("LINEAR", [stop(0, 1, 1, 1, 0), stop(1, 1, 1, 1, 0.5)]))], p)),
      "a star": on((p, x, y) => star(p, x, y, 100, 90, tint)),
      "uneven": on((p, x, y) => rect(p, x, y, 100, 85, tint, uneven), { splay: 0.877 }),
      "uneven, deep": on((p, x, y) => rect(p, x, y, 100, 85, tint, { ...uneven, topLeftRadius: 0 }), { splay: 0.5, depth: 80, refraction: 0.8 }),
      "one corner": on((p, x, y) => rect(p, x, y, 100, 85, tint, { bottomRightRadius: 45 }), { depth: 20, refraction: 0.8 }),
      "smoothed": on((p, x, y) => rect(p, x, y, 100, 85, tint, { cornerRadius: 30, cornerSmoothing: 0.8 }), { depth: 20, refraction: 0.8 }),
      "masked in a frame": (x, y, p) => { const f = frame(p, x, y, 140, 120, image(photo), { clipsContent: true, cornerRadius: 20 }); const g = masked(oval)(f, 60, 50); g.effects = [glass({ lightIntensity: 0.8 })]; },
    });
  },

  // Glass and blurs with the page under them and nothing else, where some
  // leave the shadow of what they're on and some take it out
  // Glass lit over nothing but the page and over something, as on a dark
  // page and one with its background hidden, where Figma adds the light to
  // the checkerboard
  glass_dark: () => litGlass(solid(0.11, 0.11, 0.12)),
  glass_checker: () => litGlass(solid(1, 1, 1, 1, { visible: false })),

  // Letters as deep and as spread out as glass gets, big, bending the edge of
  // what's beside them far into them, over a hidden background
  async glass_letters() {
    figma.currentPage.backgrounds = solid(1, 1, 1, 1, { visible: false });
    const deep = { type: "GLASS", visible: true, lightIntensity: 1, lightAngle: 122, refraction: 1, depth: 100, dispersion: 1, radius: 0, splay: 1 };
    const all = frame(figma.currentPage, 0, 0, 430, 430);
    rect(all, 343, -10, 300, 700, solid(1));
    rect(all, 400, -10, 300, 700, gradient("LINEAR", RAINBOW, turned(60)));
    rect(all, -10, 60, 140, 200, solid(0.9, 0.1, 0.4));
    text(all, -250, -110, "Aa", 480, { style: "Black", fills: solid(1, 1, 1, 0.1), effects: [deep] });
    figma.group([all], figma.currentPage);
  },

  // Noise and texture made in Figma's own effects panel, which gives each a
  // seed of its own, where plugins can't. capture.py makes them on a page of
  // their own, and they're copied, which keeps the seed, and made bigger
  // with what's under them, which keeps it too
  async seeded() {
    const from = figma.root.children.find((page) => page.name === "__seeds");
    if (!from) throw new Error("there's no __seeds page, capture.py makes it");
    await from.loadAsync();
    const copy = (name, scale, fills, inset = 0) => (x, y, p) => {
      const n = from.children.find((n) => n.name === name).clone();
      p.appendChild(n);
      n.rescale(scale);
      n.resize(140 - 2 * inset, 120 - 2 * inset);
      Object.assign(n, { x: x + inset, y: y + inset, fills });
    };
    await cells({
      noise: copy("noise", 8, solid(0.9, 0.7, 0.4)),
      "noise big": copy("other noise", 40, solid(0.95)),
      "noise fine": copy("other noise", 2, solid(0.4, 0.6, 0.9)),
      texture: copy("texture", 2, gradient("LINEAR", RAINBOW), 10),
      "texture coarse": copy("texture", 6, solid(0.3, 0.5, 0.8), 10),
    });
  },

  async glass_alone() {
    figma.currentPage.backgrounds = solid(0.95, 0.75, 0.55);
    const glass = { type: "GLASS", visible: true, lightIntensity: 0.8, lightAngle: 217, refraction: 0.6, depth: 20, dispersion: 0, radius: 4, splay: 0 };
    const cast = shadow({ color: { r: 0, g: 0.6, b: 0.5, a: 1 }, offset: { x: -7, y: 11 }, radius: 14, showShadowBehindNode: true });
    const tint = solid(0.6, 0.95, 0.55, 0.2), line = { strokes: solid(0.2), strokeWeight: 4 };
    const on = (make, effect = glass, more = {}, fills = tint) => (x, y, p) => make(p, x + 25, y + 20, 90, 80, fills, { effects: [cast, effect], ...more });
    const round = { cornerRadius: 16 };
    const holding = (effect, more = {}) => (x, y, p) => rect(frame(p, x + 25, y + 20, 90, 80, [], { effects: [cast, effect], clipsContent: false, ...round, ...more }), 20, 20, 90, 30, solid(0.9, 0.5, 0.2));
    const within = (more) => (x, y, p) => { group([on(rect, glass, round)(x, y, p), rect(p, x + 110, y + 90, 25, 25)], p, more); };
    await cells({
      "glass": on(rect, glass, round),
      "a blur": on(rect, behind(10), round),
      "glass half there": on(rect, glass, { ...round, opacity: 0.5 }),
      "glass partly over something": (x, y, p) => { rect(p, x + 5, y + 55, 60, 40, solid(0.9, 0.3, 0.2)); on(rect, glass, round)(x, y, p); },
      "a blur partly over something": (x, y, p) => { rect(p, x + 5, y + 55, 60, 40, solid(0.9, 0.3, 0.2)); on(rect, behind(10), round)(x, y, p); },
      "a clear frame": holding(glass),
      "a clear frame, blurring": holding(behind(10)),
      "a clear frame, half there": holding(glass, { opacity: 0.5 }),
      "a circle": on(oval),
      "a circle with a line": on(oval, glass, line),
      "a circle, blurring": on(oval, behind(10)),
      "text": (x, y, p) => text(p, x, y + 25, "Text", 60, { fills: tint, effects: [cast, glass] }),
      "a star": on(star),
      "uneven": on(rect, glass, { topLeftRadius: 30 }),
      "smoothed": on(rect, glass, { cornerRadius: 30, cornerSmoothing: 0.8 }),
      "with a line": on(rect, glass, line),
      "dashed": on(rect, glass, { ...line, dashPattern: [10, 6] }),
      "fading": on(rect, glass, round, gradient("LINEAR", [stop(0, 1, 0, 0, 0.5), stop(1, 1, 0, 0, 0)])),
      "two fills": on(rect, glass, round, [...tint, ...solid(1, 0, 0, 0.2)]),
      "multiplied": on(rect, glass, { ...round, blendMode: "MULTIPLY" }),
      "in a group half there": within({ opacity: 0.5 }),
      "in a normal group half there": within({ opacity: 0.5, blendMode: "NORMAL" }),
      "masked": (x, y, p) => mask(oval(p, x + 15, y + 5, 100, 100), [on(rect, glass, round)(x, y, p)], p),
      "in a clipping frame": (x, y, p) => rect(frame(p, x, y, 140, 120, [], { clipsContent: true }), 25, 20, 90, 80, tint, { ...round, effects: [cast, glass] }),
      "joined": (x, y, p) => { const b = figma.union([rect(p, x + 25, y + 20, 60, 50), oval(p, x + 55, y + 40, 60, 60)], p); Object.assign(b, { fills: tint, effects: [cast, glass] }); },
    });
  },

  // Glass and blurs on layers that blend or are half there, on those in them,
  // and in and over each other
  async glass_layers() {
    const photo = await picture(400, 300);
    const glass = (more = {}) => ({ type: "GLASS", visible: true, lightIntensity: 0.9, lightAngle: 70, refraction: 0.8, depth: 30, dispersion: 0.5, radius: 4, splay: 0.3, ...more });
    const amber = solid(0.97, 0.69, 0.36, 0.5), full = gradient("LINEAR", [stop(0, 0.2, 0.5, 1), stop(1, 1, 0.3, 0.5)]);
    const bars = (p, x, y) => { for (let i = 0; i < 7; i++) rect(p, x + i * 20, y + 10, 10, 100, i % 2 ? solid(0.1, 0.5, 0.2) : solid(0.6, 0.1, 0.5)); };
    const over = (make) => (x, y, p) => { bars(p, x, y); make(x, y, p); };
    const ring = (effects, more = {}, fills = amber) => (x, y, p) => oval(p, x + 10, y + 10, 120, 100, fills, { effects: [].concat(effects), ...more });
    const inside = (effects, more = {}) => (x, y, p) => { const f = frame(p, x, y, 140, 120, [], more); bars(f, 0, 0); ring(effects)(0, 0, f); return f; };
    const burning = (effects, blendMode, inner = "LINEAR_BURN") => over((x, y, p) => { const f = frame(p, x + 5, y + 5, 130, 110, amber, { blendMode, cornerRadius: 10, effects: [effects] }); rect(f, 40, 30, 70, 50, solid(0.675, 0.45, 0.38), { blendMode: inner }); });
    const grouped = (make, more = {}, effects = glass()) => over((x, y, p) => { group([].concat(make(x, y, p)), p, more).effects = [effects]; });
    const two = (x, y, p) => [oval(p, x + 10, y + 10, 90, 80, solid(0.2, 0.5, 1, 0.3)), rect(p, x + 50, y + 40, 80, 70, full.map((f) => ({ ...f, opacity: 0.6 })), { cornerRadius: 10 })];
    await cells({
      "normal, with a burn": burning(glass(), "NORMAL"),
      "darkened, with a burn": burning(glass(), "DARKEN"),
      "multiplied, blurring": burning(behind(16), "MULTIPLY", "NORMAL"),
      "a circle multiplied": over(ring(glass(), { blendMode: "MULTIPLY" })),
      "a circle multiplied, blurring": over(ring(behind(16), { blendMode: "MULTIPLY" })),
      "screened over nothing": ring(glass(), { blendMode: "SCREEN", opacity: 0.5 }),
      "in a multiplied frame": inside(glass(), { blendMode: "MULTIPLY" }),
      "blurring in a multiplied frame": inside(behind(16), { blendMode: "MULTIPLY" }),
      "in a blurred frame": inside(glass(), { effects: [blur(6)] }),
      "blurring in a blurred frame": inside(behind(16), { effects: [blur(6)] }),
      "in a normal frame half there": inside(glass(), { blendMode: "NORMAL", opacity: 0.5 }),
      "in a frame of glass": inside(glass(), { effects: [glass()], cornerRadius: 20 }),
      "in a frame that blurs": inside(glass(), { effects: [behind(10)], cornerRadius: 20, fills: solid(1, 1, 1, 0.2) }),
      "blurred itself": over(ring([glass(), blur(6)])),
      "masking": (x, y, p) => { bars(p, x, y); mask(ring(glass())(x, y, p), [rect(p, x, y, 140, 70, solid(0.2, 0.5, 0.9))], p); },
      "over glass": over((x, y, p) => { rect(p, x + 5, y + 50, 130, 50, solid(1, 1, 1, 0.1), { effects: [glass({ radius: 2 })] }); ring(glass())(x, y, p); }),
      "a group half there": grouped(ring([], {}, solid(0.2, 0.5, 1)), { opacity: 0.5 }),
      "a faded layer in a group": grouped(ring([], { opacity: 0.3 }, full)),
      "a photo in a group": grouped(ring([], {}, image(photo, "FILL", { opacity: 0.3 }))),
      "two in a group": grouped(two),
      "two in a group half there, blurring": grouped(two, { opacity: 0.5 }, behind(16)),
      "a multiplied layer in a group": grouped(ring([], { blendMode: "MULTIPLY" }, solid(0.2, 0.5, 1))),
      "a shadow in a group": grouped(ring([shadow({ offset: { x: 8, y: 8 } })], {}, solid(0.2, 0.5, 1))),
      "a clipping frame": over((x, y, p) => two(0, 0, frame(p, x + 5, y + 5, 130, 110, [], { effects: [glass()], clipsContent: true, cornerRadius: 30 }))),
      "text multiplied": over((x, y, p) => text(p, x, y, "Aa", 90, { style: "Black", fills: amber, blendMode: "MULTIPLY", effects: [glass()] })),
    });
  },

  // What fades out, or is cut out, and what shows its shape: its shadows,
  // and what shows what's behind it
  async fading() {
    const photo = await picture(400, 300), cut = await picture(200, 200, "png", 0.8);
    const fade = gradient("LINEAR", [stop(0, 0.2, 0.5, 1, 0), stop(0.3, 0.2, 0.5, 1, 0), stop(1, 1, 0.3, 0.5)]);
    const low = gradient("LINEAR", [stop(0, 0.2, 0.5, 1, 0), stop(0.5, 0.2, 0.5, 1, 0), stop(1, 1, 0.3, 0.5, 0.2)]);
    const glass = { type: "GLASS", visible: true, lightIntensity: 0.9, lightAngle: 70, refraction: 0.8, depth: 20, dispersion: 0.3, radius: 10, splay: 0 };
    const dark = { color: { r: 0, g: 0, b: 0, a: 1 } };
    const bars = (p, x, y) => { for (let i = 0; i < 7; i++) rect(p, x + i * 20, y + 10, 10, 100, i % 2 ? solid(0.1, 0.5, 0.2) : solid(0.6, 0.1, 0.5)); };
    const box = (fills, effect, more = {}) => (x, y, p) => { bars(p, x, y); rect(p, x + 15, y + 20, 110, 80, fills, { cornerRadius: 14, effects: [effect], ...more }); };
    const round = (fills, effect, more = {}) => (x, y, p) => { bars(p, x, y); oval(p, x + 15, y + 15, 110, 90, fills, { effects: [effect], ...more }); };
    const letters = (fills, effect) => (x, y, p) => { bars(p, x, y); text(p, x, y, "Aa", 90, { style: "Black", fills, effects: [effect] }); };
    const masked = (by, effect, type) => (x, y, p) => { bars(p, x, y); mask(oval(p, x + 5, y + 15, 130, 90, by), [rect(p, x + 15, y + 20, 110, 80, solid(1, 1, 1, 0.1), { cornerRadius: 14, effects: [effect] })], p, type); };
    const plain = (fills, effect, more = {}) => (x, y, p) => rect(p, x + 15, y + 15, 110, 90, fills, { effects: [effect], ...more });
    await cells({
      "glass": box(fade, glass),
      "barely there glass": box(low, glass),
      "a blur": box(fade, behind(16)),
      "a shadow": box(fade, shadow(dark)),
      "a shadow knocked out": box(fade, shadow({ ...dark, showShadowBehindNode: false })),
      "an inner shadow": box(fade, inner({ ...dark, radius: 16 })),
      "glass cut out": box(image(cut), glass),
      "a blur cut out": box(image(cut), behind(16)),
      "an inner shadow cut out": box(image(cut), inner({ ...dark, radius: 16 })),
      "a circle of glass": round(fade, glass),
      "a circle of photo": round(image(photo, "FILL", { opacity: 0.5 }), glass),
      "text of glass": letters(fade, glass),
      "text that blurs": letters(fade, behind(16)),
      "a line that blurs": box([], behind(16), { strokes: fade, strokeWeight: 14 }),
      "a line of glass": round([], glass, { strokes: fade, strokeWeight: 16 }),
      "almost nothing that blurs": box(solid(0.2, 0.5, 1, 0.004), behind(16)),
      "masked glass": masked(fade, glass),
      "masked, a blur": masked(fade, behind(16)),
      "masked, barely there": masked(low, glass),
      "masked by how light it is": masked(fade, behind(16), "LUMINANCE"),
      "masked, a shadow": masked(fade, shadow(dark)),
      "a fitted photo, inner": plain(image(photo, "FIT"), inner({ color: { r: 0.6, g: 0.8, b: 0.1, a: 1 }, offset: { x: -9, y: -6 }, radius: 13, spread: 8 })),
      "a fitted photo's shadow": plain(image(photo, "FIT"), shadow({ ...dark, offset: { x: 8, y: 8 }, radius: 4 })),
      "a fitted photo, blurring": (x, y, p) => { bars(p, x, y); plain(image(photo, "FIT", { opacity: 0.4 }), behind(8))(x, y, p); },
      "turning": box(gradient("ANGULAR", [stop(0, 0.2, 0.5, 1, 0), stop(1, 1, 0.3, 0.5)]), shadow(dark)),
    });
  },

  // Shadows, inner shadows, blurs and glass of photos, which cast where
  // they're opaque
  async photos() {
    const photo = await picture(400, 300), cut = await picture(200, 200, "png", 0.8);
    const lit = (more = {}) => inner({ color: { r: 0.75, g: 0.7, b: 0.05, a: 1 }, offset: { x: -8, y: -8 }, radius: 1, ...more });
    const cast = (more = {}) => shadow({ color: { r: 0.3, g: 0, b: 0.4, a: 0.6 }, offset: { x: 8, y: 8 }, radius: 6, ...more });
    const glass = { type: "GLASS", visible: true, lightIntensity: 0.6, lightAngle: 45, refraction: 0.8, depth: 10, dispersion: 0.3, radius: 3, splay: 0 };
    const flip = (n) => { n.relativeTransform = [[-1, 0, n.x + n.width], [0, 1, n.y]]; };
    const dash = { strokes: solid(0.05, 0.05, 0.6), strokeWeight: 2, strokeAlign: "INSIDE", dashPattern: [5, 10] }, round = { cornerRadius: 40 };
    const bars = (p, x, y) => { for (let i = 0; i < 7; i++) rect(p, x + i * 20, y + 10, 10, 100, i % 2 ? solid(0.1, 0.5, 0.2) : solid(0.6, 0.1, 0.5)); };
    const r = (effects, more = {}, fills = image(photo), after) => (x, y, p) => { const n = rect(p, x + 15, y + 15, 110, 90, fills, { effects: [].concat(effects), ...more }); after?.(n); };
    await cells({
      "inner shadow": r(lit(), round),
      "mirrored": r(lit(), round, image(photo), flip),
      "a dashed line": r(lit(), { ...dash, ...round }, image(photo), flip),
      "square": r(lit(), dash),
      "an oval": (x, y, p) => oval(p, x + 15, y + 15, 110, 90, image(photo), { effects: [lit()] }),
      "a star": (x, y, p) => star(p, x + 15, y + 10, 110, 100, image(photo), { effects: [lit()] }),
      "blurred": r(lit({ radius: 10 }), round),
      "spread": r(lit({ spread: 4 }), round),
      "fitted": r(lit(), round, image(photo, "FIT")),
      "cropped": r(lit(), round, image(photo, "CROP", { imageTransform: [[0.5, 0, 0.2], [0, 0.5, 0.3]] })),
      "see-through": r(lit(), round, image(cut)),
      "a shadow": r(cast(), round),
      "knocked out": r(cast({ showShadowBehindNode: false }), round),
      "a shadow, mirrored": r(cast(), round, image(photo), flip),
      "a see-through one's": r(cast(), {}, image(cut)),
      "a fitted one's": r(cast(), {}, image(photo, "FIT")),
      "a shadow, spread": r(cast({ spread: 6 }), round),
      "both": r([cast(), lit()], round),
      "blurred itself": r(blur(4), round),
      "a blur behind": (x, y, p) => { bars(p, x, y); r(behind(8), round, image(photo, "FILL", { opacity: 0.6 }))(x, y, p); },
      "glass over": (x, y, p) => { r([], {}, image(photo))(x, y, p); rect(p, x + 30, y + 30, 80, 60, solid(1, 1, 1, 0.1), { cornerRadius: 20, effects: [glass] }); },
      "in a frame": (x, y, p) => { const f = frame(p, x + 15, y + 15, 110, 90, image(photo), { effects: [lit()], ...round, clipsContent: true }); rect(f, 60, 40, 60, 60); },
      "masked": (x, y, p) => { mask(rect(p, x + 15, y + 15, 110, 90, image(photo), round), [rect(p, x, y, 140, 120, solid(0.4, 0.6, 0.9))], p).effects = [cast()]; },
      "a frame's shadow": (x, y, p) => { const f = frame(p, x + 15, y + 15, 110, 90, image(photo), { effects: [cast()], ...round }); rect(f, 20, 20, 40, 40, solid(0.9, 0.3, 0.2)); },
      "a line of photo": r(cast(), { ...round, strokes: image(photo), strokeWeight: 14 }, []),
    });
  },

  // The shadows of what's masked by how light its mask is, which is only as
  // wide as that lets through
  async silhouettes() {
    figma.currentPage.backgrounds = solid(0.95, 0.75, 0.55);
    const photo = await picture(400, 300), faint = await picture(40, 40, "png", 0.4);
    const cast = shadow({ color: { r: 0.8, g: 0, b: 0.5, a: 0.9 }, offset: { x: 12, y: 12 }, radius: 4, showShadowBehindNode: false }), under = { ...cast, showShadowBehindNode: true };
    const light = inner({ color: { r: 1, g: 0, b: 0, a: 1 }, offset: { x: 6, y: 6 } });
    const glass = { type: "GLASS", visible: true, lightIntensity: 0.8, lightAngle: 217, refraction: 0.6, depth: 20, dispersion: 0, radius: 4, splay: 0 };
    const on = (fills, effects, type = "LUMINANCE", its = solid(0.3, 0.6, 0.9)) => (x, y, p) => { const g = mask(oval(p, x + 15, y + 10, 100, 90, fills), [rect(p, x + 25, y + 15, 110, 80, its)], p, type); g.effects = [].concat(effects); return g; };
    const dim = gradient("LINEAR", [stop(0, 1, 1, 1), stop(1, 0, 0, 0)]);
    const fade = (r, g, b, a = 1, kind = "LINEAR") => gradient(kind, [stop(0, r, g, b, a), stop(1, r, g, b, 0)]);
    await cells({
      "white": on(solid(1), cast),
      "gray": on(solid(0.5), cast),
      "black": on(solid(0), cast),
      "half there": on(solid(1, 1, 1, 0.5), cast),
      "to black": on(dim, cast),
      "to clear": on(fade(1, 1, 1), cast),
      "to black, under": on(dim, under),
      "to clear, under": on(fade(1, 1, 1), under),
      "gray, under": on(solid(0.5), under),
      "a photo": on(image(photo), cast),
      "a faint picture": on(image(faint), under),
      "blue to clear": on(fade(0, 0, 1), under),
      "red around to clear": on(fade(1, 0, 0, 1, "ANGULAR"), under),
      "a red diamond to clear": on(fade(1, 0, 0, 1, "DIAMOND"), under),
      "faint to clear": on(fade(1, 1, 1, 0.3), under),
      "inside": on(dim, light),
      "inside gray": on(solid(0.5), light),
      "what's in it fading": on(solid(1), under, "LUMINANCE", fade(1, 0, 0)),
      "what's in it faint": on(solid(1), cast, "LUMINANCE", solid(0.3, 0.6, 0.9, 0.3)),
      "by how clear it is": on(fade(1, 1, 1), under, "ALPHA"),
      "by how clear it is, half there": on(solid(1, 1, 1, 0.5), [cast, light], "ALPHA"),
      "glass": on(dim, glass),
      "both, and blurred": on(dim, [cast, light, blur(3)]),
      "one in another": (x, y, p) => { mask(rect(p, x + 20, y + 10, 80, 90, solid(1)), [on(dim, [])(x, y, p)], p, "LUMINANCE").effects = [cast]; },
      "text": (x, y, p) => { mask(text(p, x, y + 20, "Text", 60, { style: "Bold", fills: fade(1, 1, 1) }), [rect(p, x, y + 10, 140, 100, solid(0.3, 0.6, 0.9))], p, "LUMINANCE").effects = [under]; },
    });
  },

  // Pictures cut out as they often are, with a little left around them that's
  // hardly there, which casts or not by how see-through the fill is too
  async leftovers() {
    figma.currentPage.backgrounds = solid(0.95, 0.75, 0.55);
    const left = await leftover(140, 100);
    const cast = shadow({ color: { r: 0.8, g: 0, b: 0.5, a: 1 }, offset: { x: 10, y: 10 }, radius: 0, showShadowBehindNode: false });
    const light = inner({ color: { r: 1, g: 0, b: 0, a: 1 }, offset: { x: 8, y: 8 }, radius: 0 });
    const glass = { type: "GLASS", visible: true, lightIntensity: 0.8, lightAngle: 217, refraction: 0.6, depth: 10, dispersion: 0, radius: 4, splay: 0 };
    const bars = (p, x, y) => { for (let i = 0; i < 14; i++) rect(p, x, y + i * 8, 140, 4, i % 2 ? solid(0.1, 0.5, 0.2) : solid(0.6, 0.1, 0.5)); };
    const cases = {};
    for (const [name, effect] of Object.entries({ shadow: cast, inside: light, blurred: behind(8), glass })) {
      for (const opacity of [1, 0.6, 0.5, 0.3, 0.1]) {
        cases[`${name}, ${opacity}`] = (x, y, p) => {
          if (name === "blurred" || name === "glass") bars(p, x, y);
          rect(p, x, y, 140, 100, image(left, "FILL", { opacity }), { effects: [effect] });
        };
      }
    }
    // So does how see-through the layer is, while a colour casts however
    // little there is of it
    cases["shadow, layer 0.5"] = (x, y, p) => rect(p, x, y, 140, 100, image(left), { opacity: 0.5, effects: [cast] });
    cases["inside, layer 0.3"] = (x, y, p) => rect(p, x, y, 140, 100, image(left), { opacity: 0.3, effects: [light] });
    cases["glass, layer 0.7"] = (x, y, p) => {
      bars(p, x, y);
      rect(p, x, y, 140, 100, image(left, "FILL", { opacity: 0.4 }), { opacity: 0.7, effects: [glass] });
    };
    cases["shadow, colour"] = (x, y, p) => oval(p, x, y, 130, 90, solid(0, 0, 0, 0.001), { effects: [cast] });
    cases["blurred, colour"] = (x, y, p) => {
      bars(p, x, y);
      oval(p, x, y, 140, 100, solid(0, 0, 0, 0.001), { effects: [behind(8)] });
    };
    await cells(cases);
  },

  // What blends in a layer that's see-through, or blends itself, or is over a
  // blur, up to their edges
  async burns() {
    const photo = await picture(400, 300);
    const amber = solid(0.97, 0.69, 0.36, 0.7), brown = solid(0.675, 0.45, 0.38), clipped = { clipsContent: true, cornerRadius: 20 };
    const on = (p, x, y, blendMode) => rect(p, x + 20, y + 20, 100, 80, brown, { blendMode });
    const inside = (mode, blendMode, more = {}) => (x, y, p) => on(frame(p, x, y, 140, 120, amber, { blendMode: mode, ...more }), 0, 0, blendMode);
    const masked = (type, fills, more = {}) => (x, y, p) => { Object.assign(mask(oval(p, x + 10, y + 10, 120, 100, fills), [rect(p, x, y, 140, 120, amber), on(p, x, y, "LINEAR_BURN")], p, type), more); };
    // Off whole pixels
    const over = (blendMode, more = {}) => (x, y, p) => { rect(p, x, y, 140, 120, image(photo)); rect(p, x + 31.2, y + 26.4, 64.3, 47.2, solid(0.7, 0.15, 0.85), { effects: [inner({ color: { r: 0.4, g: 0.6, b: 0.3, a: 1 }, offset: { x: 10, y: -2 }, radius: 10, blendMode })], ...more }); };
    const dodge = gradient("RADIAL", [stop(0, 0.4, 0.1, 0), stop(0.5, 0.9, 0.2, 0.45, 0), stop(1, 0.95, 0.8, 0.4, 0.25)], undefined, { blendMode: "LINEAR_DODGE" });
    const slow = { ...behind(1), blurType: "PROGRESSIVE", startRadius: 4, startOffset: { x: 0.94, y: 0 }, endOffset: { x: 0.01, y: 1 } };
    const tinting = shadow({ color: { r: 0.4, g: 0.75, b: 0.25, a: 1 }, offset: { x: -3, y: -8 }, radius: 11, spread: 2, blendMode: "SATURATION" });
    const blurring = (make) => (x, y, p) => { rect(p, x, y + 50, 140, 60, solid(0.8, 0.9, 0.4), { cornerRadius: 8 }); make(x, y, p); };
    await cells({
      "in normal": inside("NORMAL", "LINEAR_BURN"),
      "in darken": inside("DARKEN", "LINEAR_BURN"),
      "in darken, clipped": inside("DARKEN", "LINEAR_BURN", clipped),
      "in multiply, clipped": inside("MULTIPLY", "LINEAR_BURN", clipped),
      "a dodge in normal, clipped": inside("NORMAL", "LINEAR_DODGE", clipped),
      "a difference in screen, clipped": inside("SCREEN", "DIFFERENCE", clipped),
      "a multiply in multiply, clipped": inside("MULTIPLY", "MULTIPLY", clipped),
      "in what passes through, clipped": inside("PASS_THROUGH", "LINEAR_BURN", clipped),
      "in what passes half through": inside("PASS_THROUGH", "LINEAR_BURN", { opacity: 0.5 }),
      "in normal half there, clipped": inside("NORMAL", "LINEAR_BURN", { opacity: 0.5, ...clipped }),
      "in a clear frame": (x, y, p) => on(frame(p, x, y, 140, 120, [], { blendMode: "NORMAL", ...clipped }), 0, 0, "LINEAR_BURN"),
      "masked": masked("ALPHA", solid(0)),
      "masked in darken": masked("ALPHA", solid(0), { blendMode: "DARKEN" }),
      "masked by how light it is": masked("LUMINANCE", solid(0.7)),
      "an exclusion inside": over("EXCLUSION"),
      "an exclusion inside, round": over("EXCLUSION", { cornerRadius: 10, cornerSmoothing: 0.7 }),
      "a dodge inside": over("COLOR_DODGE"),
      "luminosity inside": over("LUMINOSITY"),
      "a line over its blur": blurring((x, y, p) => line(p, x + 30, y + 70, 80, 4, { strokes: dodge, effects: [tinting, slow], rotation: 28, strokeAlign: "INSIDE", opacity: 0.55 })),
      "a thick line over its blur": blurring((x, y, p) => line(p, x + 30, y + 80, 80, 14, { strokes: solid(0.4, 0.1, 0, 0.5), effects: [tinting, behind(4)], rotation: 28 })),
      "a level line over its blur": blurring((x, y, p) => line(p, x + 20, y + 60, 100, 4, { strokes: dodge, effects: [slow] })),
      "a fill over its blur": blurring((x, y, p) => rect(p, x + 30, y + 20, 80, 60, dodge, { effects: [behind(4)] })),
      "two fills over their blur": blurring((x, y, p) => rect(p, x + 30, y + 20, 80, 60, [...solid(0.2, 0.3, 0.9, 0.3), ...dodge], { effects: [tinting, behind(4)], opacity: 0.55 })),
      "a circle over its blur": blurring((x, y, p) => oval(p, x + 30, y + 20, 80, 60, dodge, { effects: [behind(4)] })),
      "six deep": (x, y, p) => { let f = frame(p, x, y, 140, 120, image(photo), { effects: [blur(1)] }); for (let i = 0; i < 5; i++) f = frame(f, 8, 8, 124 - i * 16, 104 - i * 16, solid(i % 2, 0.5, 1, 0.2), { effects: [blur(1), ...(i === 4 ? [behind(6)] : [])] }); },
    });
  },

  // Textures on what's mirrored, turned, clipped or lined, which go by its
  // own space
  async grain() {
    const photo = await picture(400, 300);
    const texture = (more = {}) => ({ type: "TEXTURE", visible: true, noiseSize: 4.5, radius: 10.5, clipToShape: true, ...more });
    const noise = { type: "NOISE", visible: true, noiseType: "MONOTONE", noiseSize: 3, density: 0.6, color: { r: 1, g: 1, b: 1, a: 1 } };
    const red = inner({ color: { r: 0.9, g: 0.25, b: 0.2, a: 0.85 }, offset: { x: -6, y: -12 }, radius: 2 });
    const tint = gradient("LINEAR", [stop(0, 0.2, 0.4, 0.9), stop(1, 0.95, 0.6, 0.2)]);
    const striped = (effects, after) => (x, y, p) => { const f = frame(p, x + 20, y + 20, 100, 80, solid(0.2, 0.3, 0.2), { effects: [].concat(effects) }); for (let i = 0; i < 5; i++) rect(f, i * 20, 0, 10, 80, solid(0.9, 0.8 - i * 0.15, 0.3)); for (let i = 0; i < 4; i++) rect(f, 0, 10 + i * 20, 100, 6, solid(0.2, 0.4 + i * 0.1, 0.9)); after?.(f); };
    const mirrored = (n) => { n.relativeTransform = [[-1, 0, n.x + n.width], [0, 1, n.y]]; }, tilted = (n) => { n.rotation = 30; };
    const on = (make, effects, more = {}, fills = tint) => (x, y, p) => make(p, x + 20, y + 15, 100, 90, fills, { effects: [].concat(effects), ...more });
    const free = texture({ clipToShape: false });
    await cells({
      "plain": striped(texture()),
      "mirrored": striped(texture(), mirrored),
      "turned": striped(texture(), tilted),
      "free": striped(free),
      "free, mirrored": striped(free, mirrored),
      "free, turned": striped(free, tilted),
      "coarse": striped(texture({ noiseSize: 12 })),
      "fine": striped(texture({ noiseSize: 1 })),
      "far": striped(texture({ radius: 40 })),
      "blurred too": striped([texture(), blur(3)]),
      "noise": striped(noise),
      "noise, mirrored": striped(noise, mirrored),
      "noise, turned": striped(noise, tilted),
      "a circle": on(oval, texture()),
      "a star": on(star, free),
      "half there": on(rect, texture(), { opacity: 0.5 }),
      "fading": on(oval, texture(), {}, gradient("LINEAR", [stop(0, 0.2, 0.4, 0.9, 0.2), stop(1, 0.95, 0.6, 0.2, 0.9)])),
      "with an inner shadow": on(oval, [texture(), red]),
      "with a line": on(oval, texture(), { strokes: solid(0.1, 0.1, 0.3), strokeWeight: 3 }),
      "with a photo's line": on(rect, [texture(), red], { strokes: image(photo, "FIT"), strokeWeight: 4, strokeAlign: "OUTSIDE" }, solid(0.2, 0.3, 0.2, 0.9)),
      "off whole pixels": (x, y, p) => rect(p, x + 20.5, y + 20.5, 100, 80, tint, { effects: [texture(), red] }),
      "a thin line": (x, y, p) => line(p, x + 20, y + 60, 100, 5, { effects: [texture()] }),
      "text": (x, y, p) => text(p, x, y + 30, "Grain", 50, { fills: solid(0.9, 0.5, 0.1), effects: [texture()] }),
      "with a shadow": on(rect, [free, shadow({ offset: { x: 6, y: 8 }, radius: 6 })]),
      "multiplied": (x, y, p) => { rect(p, x, y, 70, 120, solid(0.9, 0.7, 0.2)); on(rect, texture(), { blendMode: "MULTIPLY" })(x, y, p); },
    });
  },

  // Designs made up by random.js, in the ways a person wouldn't think of
  invented_light: () => invent(1, "light"),
  invented_clear: () => invent(2, "clear"),
  invented_dark: () => invent(3, "dark"),
  invented_color: () => invent(4, "color"),

  async masks() {
    const photo = await picture(400, 300);
    const stripes = (p, x, y) => Array.from({ length: 7 }, (_, i) => rect(p, x + i * 20, y, 20, 120, solid(0.9 - i * 0.12, 0.3 + i * 0.08, 0.3 + i * 0.1)));
    const circle = (p, x, y, fills = solid(0)) => oval(p, x + 20, y + 10, 100, 100, fills);
    const full = (p, x, y, fills) => rect(p, x, y, 140, 120, fills);
    const by = (make, type) => (x, y, p) => mask(make(p, x, y), stripes(p, x, y), p, type);
    const across = (a, b) => gradient("LINEAR", [a, b]);
    await cells({
      "by a circle": by(circle),
      "by text": by((p, x, y) => text(p, x, y + 20, "MASK", 50, { style: "Black" })),
      "by a gradient": by((p, x, y) => full(p, x, y, across(stop(0, 0, 0, 0, 0), stop(1, 0, 0, 0))), "ALPHA"),
      "by half there": by((p, x, y) => circle(p, x, y, solid(0, 0, 0, 0.5)), "ALPHA"),
      "by outline": by((p, x, y) => circle(p, x, y, solid(0, 0, 0, 0.2)), "VECTOR"),
      "by luminance": by((p, x, y) => full(p, x, y, across(stop(0, 0, 0, 0), stop(1, 1, 1, 1))), "LUMINANCE"),
      "by a blur": by((p, x, y) => oval(p, x + 30, y + 20, 80, 80, solid(0), { effects: [blur(12)] }), "ALPHA"),
      "by a group": by((p, x, y) => group([oval(p, x, y, 70, 70, solid(0)), rect(p, x + 60, y + 50, 70, 60, solid(0))], p)),
      "an image": (x, y, p) => mask(circle(p, x, y), [full(p, x, y, image(photo))], p),
      "by an image": by((p, x, y) => full(p, x, y, image(photo)), "LUMINANCE"),
      "a shadow": (x, y, p) => mask(rect(p, x, y, 100, 80, solid(0)), [rect(p, x + 20, y + 20, 90, 70, solid(1), { effects: [shadow()] })], p),
      "a mask in a mask": (x, y, p) => mask(rect(p, x, y, 140, 60, solid(0)), [mask(circle(p, x, y), stripes(p, x, y), p)], p),
      "in a frame": (x, y, p) => { const f = frame(p, x, y, 140, 120, solid(1), { clipsContent: true }); const m = oval(f, 20, 10, 100, 100, solid(0)); for (let i = 0; i < 4; i++) rect(f, i * 35, 0, 35, 120, solid(0.2 + i * 0.2, 0.5, 0.7)); m.isMask = true; },
      "blending in it": (x, y, p) => mask(circle(p, x, y), [full(p, x, y, solid(1, 0.8, 0.3)), rect(p, x + 40, y + 30, 100, 60, solid(0.3, 0.6, 1), { blendMode: "MULTIPLY" })], p),
      "half there as a whole": (x, y, p) => { mask(circle(p, x, y), stripes(p, x, y), p).opacity = 0.4; },
    });
  },

  async blends() {
    const modes = ["DARKEN", "MULTIPLY", "LINEAR_BURN", "COLOR_BURN", "LIGHTEN", "SCREEN", "LINEAR_DODGE", "COLOR_DODGE", "OVERLAY", "SOFT_LIGHT", "HARD_LIGHT", "DIFFERENCE", "EXCLUSION", "HUE", "SATURATION", "COLOR", "LUMINOSITY"];
    const under = (p, x, y) => rect(p, x, y, 140, 120, gradient("LINEAR", RAINBOW));
    const over = (p, x, y, blendMode) => rect(p, x + 20, y + 20, 100, 80, gradient("LINEAR", [stop(0, 0.1, 0.1, 0.1), stop(0.5, 0.2, 0.6, 0.9), stop(1, 0.95, 0.95, 0.95)], turned(90)), { blendMode });
    const pair = (p, x, y) => [over(p, x, y, "MULTIPLY"), oval(p, x + 10, y + 40, 50, 50, solid(1, 0.5, 0.2))];
    await cells({
      ...Object.fromEntries(modes.map((mode) => [mode.toLowerCase(), (x, y, p) => { under(p, x, y); over(p, x, y, mode); }])),
      "half there": (x, y, p) => { under(p, x, y); over(p, x, y, "MULTIPLY").opacity = 0.5; },
      "kept in its group": (x, y, p) => { under(p, x, y); group(pair(p, x, y), p, { blendMode: "NORMAL" }); },
      "through its group": (x, y, p) => { under(p, x, y); group(pair(p, x, y), p, { blendMode: "PASS_THROUGH" }); },
      "a group that blends": (x, y, p) => { under(p, x, y); group([oval(p, x + 10, y + 10, 80, 80, solid(1, 0.5, 0.2)), rect(p, x + 50, y + 40, 80, 70, solid(0.2, 0.5, 1))], p, { blendMode: "DIFFERENCE" }); },
      "with the page": (x, y, p) => { over(p, x, y, "DIFFERENCE"); oval(p, x, y + 50, 70, 70, solid(0, 1, 0), { blendMode: "EXCLUSION" }); },
      "in a frame that clips": (x, y, p) => rect(frame(p, x, y, 140, 120, gradient("LINEAR", TWO), { clipsContent: true, cornerRadius: 24 }), 60, 50, 100, 90, solid(0.9, 0.9, 0.2), { blendMode: "COLOR_BURN" }),
      "one on another": (x, y, p) => { under(p, x, y); over(p, x, y, "SCREEN"); rect(p, x + 40, y, 50, 120, solid(0.8, 0.3, 0.3), { blendMode: "HUE" }); },
      "under a blur": (x, y, p) => { under(p, x, y); over(p, x, y, "OVERLAY"); rect(p, x + 50, y + 30, 80, 60, solid(1, 1, 1, 0.2), { effects: [behind(8)] }); },
    });
  },

  async clips() {
    const fill = (f) => { oval(f, -20, -20, 80, 80, solid(0.9, 0.3, 0.3)); rect(f, 70, 60, 100, 80, gradient("LINEAR")); text(f, 10, 50, "Clipped text runs on", 18); return f; };
    const clip = (more, w = 120, h = 100) => (x, y, p) => fill(frame(p, x + 10, y + 10, w, h, solid(1), { clipsContent: true, ...more }));
    const pale = solid(0.8, 0.85, 1);
    await cells({
      square: clip({}),
      rounded: clip({ cornerRadius: 24 }),
      "not clipped": clip({ clipsContent: false }),
      "stroked inside": clip({ cornerRadius: 24, strokes: solid(0.2), strokeWeight: 6, strokeAlign: "INSIDE" }),
      "stroked outside": clip({ cornerRadius: 24, strokes: solid(0.2), strokeWeight: 6, strokeAlign: "OUTSIDE" }),
      turned: (x, y, p) => { const f = clip({ cornerRadius: 16 }, 100, 80)(x, y, p); f.rotation = 18; f.y = y + 35; },
      "in another": (x, y, p) => fill(frame(frame(p, x, y, 130, 110, pale, { clipsContent: true, cornerRadius: 40 }), 30, 30, 120, 100, solid(1), { clipsContent: true, cornerRadius: 20 })),
      "in another turned": (x, y, p) => { fill(frame(frame(p, x + 10, y, 110, 110, pale, { clipsContent: true }), 20, 60, 90, 70, solid(1), { clipsContent: true, cornerRadius: 10 })).rotation = 30; },
      "at a fraction": (x, y, p) => { const f = clip({ cornerRadius: 10 }, 99.5, 80.25)(x, y, p); f.x += 0.4; f.y += 0.7; },
      "half there": clip({ cornerRadius: 24, opacity: 0.5 }),
      "with a shadow": clip({ cornerRadius: 24, effects: [shadow()] }),
      "a blur cut off": (x, y, p) => oval(frame(p, x + 10, y + 10, 120, 100, solid(1), { clipsContent: true, cornerRadius: 16 }), 50, 40, 90, 90, solid(0.2, 0.4, 1), { effects: [blur(16)] }),
      "a row of them": (x, y, p) => { for (let i = 0; i < 4; i++) oval(frame(p, x + i * 35, y, 35, 120, solid(0.2 + i * 0.1, 0.3, 0.6), { clipsContent: true }), -10, 30, 55, 55, solid(1, 1, 1, 0.5)); },
      smooth: clip({ cornerRadius: 34, cornerSmoothing: 1 }),
      "filled to its edges": (x, y, p) => rect(frame(p, x + 10, y + 10, 120, 100, solid(1), { clipsContent: true, cornerRadius: 24 }), 0, 0, 120, 100, solid(0.2, 0.2, 0.25)),
    });
  },

  async transforms() {
    const tile = (p, x, y) => { const f = frame(p, x + 25, y + 25, 90, 60, gradient("LINEAR"), { cornerRadius: 8 }); text(f, 8, 8, "Aa", 24, { fills: solid(1) }); rect(f, 60, 34, 20, 16, solid(1, 0.9, 0.3)); return f; };
    const by = (a, b, c, d, e, f) => (x, y, p) => { tile(p, x, y).relativeTransform = [[a, b, x + c], [d, e, y + f]]; };
    const spun = (degrees) => { const a = (degrees * Math.PI) / 180, c = Math.cos(a), s = Math.sin(a); return by(c, -s, 70 - 45 * c + 30 * s, s, c, 60 - 45 * s - 30 * c); };
    await cells({
      "turned 15": spun(15),
      "turned 45": spun(45),
      "turned 90": spun(90),
      "turned 180": spun(180),
      "turned 0.5": spun(0.5),
      "flipped across": by(-1, 0, 115, 0, 1, 25),
      "flipped down": by(1, 0, 25, 0, -1, 85),
      "at a fraction": (x, y, p) => { const n = tile(p, x, y); n.x += 0.37; n.y += 0.61; },
      "turned in turned": (x, y, p) => { const f = frame(p, x + 10, y + 40, 100, 80, solid(0.85), { clipsContent: false, rotation: 12 }); rect(f, 20, 30, 50, 40, solid(0.3, 0.4, 0.9)).rotation = -30; text(f, 10, 5, "Nested", 16).rotation = 10; },
      "a ring of them": (x, y, p) => { for (let i = 0; i < 12; i++) rect(p, x + 70, y + 60, 40, 6, solid(0.1 + i * 0.07, 0.4, 0.8)).rotation = i * 30; },
    });
  },

  async patterns() {
    const p = figma.currentPage;
    const source = frame(p, 2000, 0, 24, 24, solid(1, 0.95, 0.85));
    oval(source, 4, 4, 10, 10, solid(0.9, 0.4, 0.2));
    rect(source, 14, 14, 8, 8, solid(0.2, 0.4, 0.9));
    group([source]);
    const paint = (more) => [{ type: "PATTERN", sourceNodeId: source.id, tileType: "RECTANGULAR", scalingFactor: 1, spacing: { x: 0, y: 0 }, horizontalAlignment: "START", ...more }];
    const filled = (more, make = (x, y, p) => rect(p, x, y, 140, 120)) => (x, y, p) => make(x, y, p).setFillsAsync(paint(more));
    await cells({
      plain: filled({}),
      spaced: filled({ spacing: { x: 0.5, y: 0.25 } }),
      bigger: filled({ scalingFactor: 2.3 }),
      smaller: filled({ scalingFactor: 0.4 }),
      "offset rows": filled({ tileType: "HORIZONTAL_HEXAGONAL" }),
      "offset columns": filled({ tileType: "VERTICAL_HEXAGONAL" }),
      centered: filled({ horizontalAlignment: "CENTER", scalingFactor: 1.7 }),
      "in a circle": filled({}, (x, y, p) => oval(p, x + 10, y, 120, 120)),
      "see-through": async (x, y, p) => { rect(p, x, y, 140, 60, solid(0)); await rect(p, x, y, 140, 120).setFillsAsync(paint({ opacity: 0.5 })); },
      turned: async (x, y, p) => { const n = rect(p, x + 5, y + 5, 90, 80); await n.setFillsAsync(paint({})); n.rotation = -15; n.x = x + 35; },
      "on a stroke": (x, y, p) => rect(p, x + 15, y + 15, 110, 90, [], { strokeWeight: 24 }).setStrokesAsync(paint({})),
    });
  },

  // What patterns are of besides plain shapes, and tiles that aren't square
  async tiles() {
    const p = figma.currentPage, ink = solid(0.1, 0.2, 0.6);
    let made = 0;
    const tile = (make, more = {}) => {
      const source = frame(p, 2000 + made++ * 60, 0, 24, 24, solid(1, 0.95, 0.85), { clipsContent: true });
      make(source);
      group([source]);
      return (x, y, p) => rect(p, x, y, 140, 120).setFillsAsync([{ type: "PATTERN", sourceNodeId: source.id, tileType: "RECTANGULAR", scalingFactor: 1, spacing: { x: 0, y: 0 }, horizontalAlignment: "START", ...more }]);
    };
    const dot = (f) => oval(f, 4, 4, 16, 16, solid(0.1, 0.2, 0.6, 0.5));
    await cells({
      text: tile((f) => text(f, 2, 3, "Ag", 14, { style: "Medium", fills: ink })),
      lines: tile((f) => [[5.3, 0.7], [12, 1], [18.5, 1.5]].forEach(([y, weight]) => line(f, 0, y, 24, weight, { strokes: ink }))),
      stroke: tile((f) => oval(f, 4, 4, 16, 16, [], { strokes: ink, strokeWeight: 1.5 })),
      turned: tile((f) => { rect(f, 6, 9, 14, 8, ink, { cornerRadius: 2 }).rotation = 20; }),
      gradient: tile((f) => rect(f, 4, 4, 16, 16, gradient("LINEAR", RAINBOW), { cornerRadius: 5 }), { scalingFactor: 1.3 }),
      "with a shadow": tile((f) => rect(f, 6, 6, 12, 10, solid(1), { cornerRadius: 3, effects: [shadow({ radius: 4, offset: { x: 0, y: 2 } })] })),
      "with a clip": tile((f) => rect(frame(f, 4, 4, 15, 15, solid(0.9, 0.4, 0.2), { cornerRadius: 7.5, clipsContent: true }), 7, 0, 9, 15, ink)),
      "see-through": tile(dot),
      wide: tile(dot, { spacing: { x: 2, y: 0 } }),
      "small and wide": tile(dot, { spacing: { x: 2, y: 0 }, scalingFactor: 0.25 }),
      "small and tall": tile(dot, { spacing: { x: 0, y: 2 }, scalingFactor: 0.25 }),
      small: tile(dot, { scalingFactor: 0.25 }),
    });
  },

  // Patterns of what reaches past its frame, each drawn over those before it,
  // row by row, and small ones, of plain shapes and of images
  async past() {
    const p = figma.currentPage, ink = solid(0.1, 0.2, 0.6);
    const photo = await picture(80, 80);
    let made = 0;
    const tile = (more, of = ink) => {
      const source = frame(p, 2000 + made++ * 80, 0, 24, 24, solid(1, 0.95, 0.85), { clipsContent: false });
      oval(source, 2, 4, 16, 16, of);
      rect(source, 18, 9, 14, 6, solid(0.9, 0.4, 0.2));
      rect(source, 9, 18, 6, 14, solid(0.1, 0.6, 0.3));
      group([source]);
      return (x, y, p) => rect(p, x, y, 140, 120).setFillsAsync([{ type: "PATTERN", sourceNodeId: source.id, tileType: "RECTANGULAR", scalingFactor: 1, spacing: { x: 0, y: 0 }, horizontalAlignment: "START", ...more }]);
    };
    const rows = { tileType: "HORIZONTAL_HEXAGONAL" }, columns = { tileType: "VERTICAL_HEXAGONAL" }, close = { spacing: { x: -0.25, y: -0.25 } };
    const cases = {};
    for (const [name, of] of Object.entries({ shapes: ink, image: image(photo) })) {
      Object.assign(cases, {
        [`${name}, rows`]: tile(rows, of),
        [`${name}, columns`]: tile(columns, of),
        [`${name}, rows apart`]: tile({ ...rows, spacing: { x: 0.3, y: 0.3 } }, of),
        [`${name}, rows closer`]: tile({ ...rows, ...close }, of),
        [`${name}, columns closer`]: tile({ ...columns, ...close }, of),
        [`${name}, small`]: tile({ scalingFactor: 0.06 }, of),
        [`${name}, small rows`]: tile({ ...rows, scalingFactor: 0.03 }, of),
      });
    }
    await cells(cases);
  },

  // What shares an edge meets without a line of what's under it, which
  // `seams.rs` looks for at many zooms
  async seams() {
    const dark = solid(0.12, 0.13, 0.18);
    await cells({
      "rows that touch": (x, y, p) => { for (let i = 0; i < 12; i++) rect(p, x, y + i * 10, 140, 10, dark); },
      "columns at fractions": (x, y, p) => { for (let i = 0; i < 12; i++) rect(p, x + (i * 140) / 12, y, 140 / 12, 120, dark); },
      "a grid that touches": (x, y, p) => { for (let i = 0; i < 48; i++) rect(p, x + (i % 8) * 17.5, y + Math.floor(i / 8) * 20, 17.5, 20, dark); },
      "halves of a square": (x, y, p) => { vector(p, x, y, "M 0 0 L 140 0 L 0 120 Z", dark); vector(p, x, y, "M 140 0 L 140 120 L 0 120 Z", dark); },
      "in a mask": (x, y, p) => mask(rect(p, x, y, 140, 120, solid(0), { cornerRadius: 20 }), Array.from({ length: 8 }, (_, i) => rect(p, x, y + i * 15, 140, 15, dark)), p),
      "in a rounded clip": (x, y, p) => { const f = frame(p, x, y, 140, 120, solid(1), { clipsContent: true, cornerRadius: 20 }); for (let i = 0; i < 8; i++) rect(f, 0, i * 15, 140, 15, dark); },
      "a fill over a fill": (x, y, p) => { rect(p, x, y, 140, 120, solid(1)); rect(p, x, y, 140, 120, dark); },
      "a card's separator": (x, y, p) => { const f = frame(p, x, y, 140, 120, solid(1), { clipsContent: true, cornerRadius: 12 }); rect(f, 0, 0, 140, 60, dark); rect(f, 0, 60, 140, 1, dark); rect(f, 0, 61, 140, 59, dark); },
      "a stroke inside its edge": (x, y, p) => rect(p, x, y, 140, 120, dark, { strokes: dark, strokeWeight: 5, strokeAlign: "INSIDE", cornerRadius: 16 }),
      "a stroke outside its edge": (x, y, p) => rect(p, x + 8, y + 8, 124, 104, dark, { strokes: dark, strokeWeight: 8, strokeAlign: "OUTSIDE", cornerRadius: 16 }),
      "see-through that touch": (x, y, p) => { for (let i = 0; i < 8; i++) rect(p, x + i * 17.5, y, 17.5, 120, solid(0.1, 0.1, 0.3, 0.6)); },
      "turned that touch": (x, y, p) => { const g = group(Array.from({ length: 6 }, (_, i) => rect(p, x + i * 15, y, 15, 70, dark)), p); g.rotation = -17; g.x = x + 30; g.y = y + 10; },
      "clips that touch": (x, y, p) => { for (let i = 0; i < 3; i++) rect(frame(p, x, y + i * 40, 140, 40, dark, { clipsContent: true }), 0, 0, 140, 40, dark); },
      "images that touch": async (x, y, p) => { const canvas = new OffscreenCanvas(40, 40), g = canvas.getContext("2d"); g.fillStyle = "rgb(31,33,46)"; g.fillRect(0, 0, 40, 40); const { hash } = figma.createImage(new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer())); for (let i = 0; i < 4; i++) rect(p, x + i * 35, y, 35, 120, image(hash)); },
      "gradients that touch": (x, y, p) => { for (let i = 0; i < 4; i++) rect(p, x + i * 35, y, 35, 120, gradient("LINEAR", [stop(0, 0.12, 0.13, 0.18), stop(1, 0.12, 0.13, 0.18)], turned(90))); },
    });
  },

  // One color, then one slow gradient, across every tile's edge
  async wide() {
    rect(figma.currentPage, 0, 0, 6000, 4000, solid(0.2, 0.4, 0.7));
    rect(figma.currentPage, 0, 4000, 6000, 4000, gradient("LINEAR", [stop(0, 0.1, 0.1, 0.3), stop(1, 0.9, 0.5, 0.3)], turned(30)));
  },

  // What apps look like: cards, lists, a table, a phone
  async interface() {
    const p = figma.currentPage, photo = await picture(600, 400, "jpeg");
    const app = frame(p, 0, 0, 880, 600, solid(0.97, 0.97, 0.98), { cornerRadius: 12, clipsContent: true });
    group([app]);
    const side = frame(app, 0, 0, 180, 600, solid(1), { strokes: solid(0.9), strokeWeight: 1 });
    oval(side, 16, 16, 24, 24, gradient("ANGULAR"));
    text(side, 48, 19, "Workspace", 13, { style: "Semi Bold" });
    ["Home", "Projects", "Drafts", "Shared with you", "Archive", "Settings"].forEach((name, i) => {
      const row = frame(side, 8, 60 + i * 34, 164, 30, i === 1 ? solid(0.93, 0.95, 1) : [], { cornerRadius: 6 });
      rect(row, 8, 8, 14, 14, solid(i === 1 ? 0.3 : 0.7), { cornerRadius: 3 });
      text(row, 30, 7, name, 12, { style: i === 1 ? "Semi Bold" : "Regular" });
    });
    text(app, 204, 22, "Projects", 22, { style: "Bold" });
    const button = frame(app, 760, 20, 96, 32, solid(0.15, 0.4, 1), { cornerRadius: 8, effects: [shadow({ radius: 4, offset: { x: 0, y: 1 }, color: { r: 0, g: 0.2, b: 0.7, a: 0.4 } }), inner({ radius: 0, offset: { x: 0, y: 1 }, color: { r: 1, g: 1, b: 1, a: 0.25 } })] });
    text(button, 14, 8, "New project", 11, { fills: solid(1), style: "Medium" });
    for (let i = 0; i < 4; i++) card(app, 204 + i * 166, 70, 154, 130, i);
    const table = frame(app, 204, 220, 420, 360, solid(1), { cornerRadius: 10, strokes: solid(0.9), strokeWeight: 1, clipsContent: true });
    for (let i = 0; i < 9; i++) {
      const row = frame(table, 0, i * 40, 420, 40, i === 0 ? solid(0.97, 0.97, 0.98) : []);
      line(row, 0, 40, 420, 1, { strokes: solid(0.93) });
      if (i) rect(row, 12, 8, 24, 24, image(photo), { cornerRadius: 12 });
      text(row, 46, 12, i ? `Project number ${i}` : "Name", 12, { style: i ? "Regular" : "Semi Bold" });
      text(row, 220, 13, i ? ["Today", "Yesterday", "Last week"][i % 3] : "Edited", 11, { fills: solid(0.45) });
      if (!i) continue;
      const tag = frame(row, 330, 10, 64, 20, solid(...[[0.88, 0.97, 0.9], [1, 0.95, 0.85], [0.95, 0.9, 1]][i % 3]), { cornerRadius: 10 });
      text(tag, 12, 4, ["Active", "Paused", "Review"][i % 3], 10, { fills: solid(...[[0.1, 0.5, 0.2], [0.7, 0.4, 0], [0.4, 0.2, 0.8]][i % 3]) });
    }
    const phone = frame(app, 660, 220, 180, 360, solid(0), { cornerRadius: 30, clipsContent: true, effects: [shadow({ radius: 30, offset: { x: 0, y: 12 } })] });
    const screen = frame(phone, 5, 5, 170, 350, image(photo), { cornerRadius: 26, clipsContent: true });
    frame(screen, 12, 240, 146, 98, solid(1, 1, 1, 0.25), { cornerRadius: 18, effects: [behind(16)], strokes: solid(1, 1, 1, 0.4), strokeWeight: 1 });
    text(screen, 24, 252, "Good evening", 16, { fills: solid(1), style: "Bold" });
    text(screen, 24, 274, "3 things left today", 11, { fills: solid(1, 1, 1, 0.8) });
    rect(screen, 55, 6, 60, 16, solid(0), { cornerRadius: 8 });
  },

  // Thousands of small things, as a big file shows far out
  async dense() {
    const p = figma.currentPage;
    for (let j = 0; j < 12; j++) for (let i = 0; i < 16; i++) {
      const f = frame(p, i * 260, j * 200, 240, 180, solid(1), { cornerRadius: 8, clipsContent: true });
      const hue = ((i * 7 + j * 3) % 10) / 10;
      rect(f, 0, 0, 240, 24, solid(hue, 0.5, 1 - hue));
      for (let k = 0; k < 9; k++) rect(f, 10 + (k % 3) * 76, 34 + Math.floor(k / 3) * 34, 68, 26, solid(0.6 + ((k * i) % 4) * 0.1, 0.75, 0.9 - (k % 3) * 0.1), { cornerRadius: 4 });
      if ((i + j) % 2 === 0) text(f, 10, 142, `Screen ${j * 16 + i}`, 14, { style: "Semi Bold" });
      if ((i + j) % 5 === 0) f.effects = [shadow()];
    }
    // Not in one group, so each is drawn and kept on its own
    for (const f of [...p.children]) group([f]);
  },

  // Far from the middle of the canvas, where a float has few bits left for
  // what's after the point
  async faraway() {
    const p = figma.currentPage;
    for (const [x, y] of [[0, 0], [100000, 0], [0, -250000], [400000, 400000]]) {
      rect(p, x, y, 140, 120, gradient("LINEAR"), { cornerRadius: 16 });
      text(p, x + 160, y, "Far away", 24, { style: "Bold" });
      line(p, x, y + 140, 300, 1);
      oval(p, x + 160.3, y + 40.7, 60, 60, solid(0.9, 0.3, 0.3), { effects: [shadow()] });
      for (let i = 0; i < 6; i++) rect(p, x + i * 23.4, y + 160, 23.4, 40, solid(0.12, 0.13, 0.18));
    }
  },

  // Vectors of hundreds of small parts, as traced pictures, halftones and
  // outlined text are, which far out are each far smaller than a pixel
  async specks() {
    let seed = 5; const random = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
    const dots = (size, gap, w = 120, h = 100) => { let d = ""; for (let y = 0; y < h; y += gap) for (let x = 0; x < w; x += gap) d += `M ${x} ${y} L ${x + size} ${y} L ${x + size} ${y + size} L ${x} ${y + size} Z `; return d; };
    const round = (r, gap, w = 120, h = 100) => { let d = ""; for (let y = r; y < h; y += gap) for (let x = r; x < w; x += gap) { const k = r * 0.5523; d += `M ${x - r} ${y} C ${x - r} ${y - k} ${x - k} ${y - r} ${x} ${y - r} C ${x + k} ${y - r} ${x + r} ${y - k} ${x + r} ${y} C ${x + r} ${y + k} ${x + k} ${y + r} ${x} ${y + r} C ${x - k} ${y + r} ${x - r} ${y + k} ${x - r} ${y} Z `; } return d; };
    const grain = (count, size, w = 120, h = 100) => { let d = ""; for (let i = 0; i < count; i++) { const x = random() * w, y = random() * h, a = random() * 6.28, p = [0, 2.1, 4.2].map((t) => `${(x + size * Math.cos(a + t)).toFixed(3)} ${(y + size * Math.sin(a + t)).toFixed(3)}`); d += `M ${p[0]} L ${p[1]} L ${p[2]} Z `; } return d; };
    const lines = (thick, gap, w = 120, h = 100) => { let d = ""; for (let y = 0; y < h; y += gap) d += `M 0 ${y} L ${w} ${y + 6} L ${w} ${y + 6 + thick} L 0 ${y + thick} Z `; return d; };
    const v = (data, fills = solid(0.1, 0.1, 0.3), rule = "NONZERO", more = {}) => (x, y, p) => vector(p, x + 10, y + 10, data, fills, more, rule);
    const outlined = (size, more = {}) => (x, y, p) => { const t = text(p, x, y, LOREM, size, { textAutoResize: "HEIGHT", ...more }); t.resize(140, 100); figma.flatten([t], p); };
    await cells({
      "dots of 2": v(dots(2, 4)),
      "dots of 1": v(dots(1, 2.5)),
      "dots of a half": v(dots(0.5, 1.5, 90, 75)),
      "dots of a quarter": v(dots(0.25, 1, 60, 50)),
      "few dots of a half": v(dots(0.5, 5)),
      "round of 2": v(round(1, 4)),
      "round of 1": v(round(0.5, 3)),
      "round of a half": v(round(0.25, 2, 90, 75)),
      "small, of dots of a half": v(dots(0.5, 1.5, 18, 15)),
      "small, of round of 1": v(round(0.5, 1.6, 16, 16)),
      "grain of 1": v(grain(1200, 1)),
      "grain of a half": v(grain(1600, 0.5)),
      "grain of a quarter": v(grain(1600, 0.25, 60, 50)),
      "lines of a half": v(lines(0.5, 2.5)),
      "lines of a tenth": v(lines(0.1, 1)),
      "text made a vector": outlined(12),
      "small text made a vector": outlined(6),
      "tiny text made a vector": outlined(3),
      "tiny text": (x, y, p) => text(p, x, y, LOREM, 3, { textAutoResize: "HEIGHT" }).resize(140, 100),
      "a word made a vector": (x, y, p) => { const t = text(p, x + 10, y + 10, "Word", 8); figma.flatten([t], p); },
      "dots in a gradient": v(dots(1, 2.5), gradient("LINEAR", RAINBOW)),
      "holes in a box": v("M 0 0 L 120 0 L 120 100 L 0 100 Z " + dots(1, 2.5), solid(0.1, 0.1, 0.3), "EVENODD"),
      "dots half there": v(dots(1, 2.5), solid(0.1, 0.1, 0.3, 0.5)),
      "strokes of a tenth": (x, y, p) => { let d = ""; for (let i = 0; i < 90; i++) d += `M 0 ${i} L 120 ${i + 5} `; vector(p, x + 10, y + 10, d, [], { strokes: solid(0.1), strokeWeight: 0.1 }); },
      "crosses": (x, y, p) => { let d = ""; for (let i = 0; i < 24; i++) for (let j = 0; j < 20; j++) d += `M ${i * 5} ${j * 5} L ${i * 5 + 3} ${j * 5 + 3} M ${i * 5 + 3} ${j * 5} L ${i * 5} ${j * 5 + 3} `; vector(p, x + 10, y + 10, d, [], { strokes: solid(0.1), strokeWeight: 0.5 }); },
    });
  },

  async sections() {
    const make = (parent, x, y, w, h, name, fills) => { const s = figma.createSection(); parent.appendChild(s); s.resizeWithoutConstraints(w, h); return Object.assign(s, { x, y, name, fills }); };
    const p = figma.currentPage;
    const a = make(p, 0, 40, 380, 260, "A section", solid(0.9, 0.95, 1));
    card(a, 20, 30);
    oval(a, 250, 40, 90, 90, solid(0.9, 0.5, 0.3));
    rect(make(a, 20, 170, 200, 70, "Inside another", solid(1, 0.95, 0.85)), 12, 12, 60, 40, solid(0.3));
    rect(make(p, 420, 40, 380, 260, "Half there", solid(0.2, 0.2, 0.3, 0.5)), 40, 40, 200, 120, gradient("LINEAR", RAINBOW), { blendMode: "MULTIPLY" });
    const c = make(p, 0, 360, 380, 200, "With a mask", solid(1));
    const m = oval(c, 20, 20, 140, 140, solid(0));
    for (let i = 0; i < 8; i++) rect(c, i * 40, 0, 40, 200, solid(0.2 + i * 0.1, 0.4, 0.8));
    m.isMask = true;
    const d = make(p, 420, 360, 380, 200, "Holds frames", solid(0.95));
    text(frame(d, 30, 40, 150, 120, solid(1), { effects: [shadow()] }), 10, 10, "In a section", 14);
    frame(d, 210, 40, 140, 120, solid(0.8, 1, 0.9));
  },

  async dark() {
    const p = figma.currentPage;
    p.backgrounds = solid(0.11, 0.11, 0.12);
    rect(p, 20, 20, 200, 140, solid(0.16, 0.16, 0.18), { cornerRadius: 14, strokes: solid(1, 1, 1, 0.08), strokeWeight: 1, effects: [shadow({ radius: 24 })] });
    text(p, 40, 36, "On a dark page", 16, { fills: solid(1) });
    text(p, 40, 62, LOREM, 11, { fills: solid(1, 1, 1, 0.55), textAutoResize: "HEIGHT" }).resize(160, 80);
    oval(p, 260, 20, 160, 160, gradient("RADIAL", [stop(0, 0.4, 0.5, 1, 0.8), stop(1, 0.4, 0.5, 1, 0)]));
    rect(p, 460, 20, 160, 140, solid(1, 1, 1, 0.05), { effects: [behind(20)], cornerRadius: 20 });
    rect(p, 20, 200, 160, 120, solid(1), { blendMode: "DIFFERENCE" });
    rect(p, 220, 200, 160, 120, solid(1, 0.4, 0.2), { blendMode: "SCREEN" });
    rect(p, 420, 200, 200, 120, gradient("LINEAR", RAINBOW), { blendMode: "OVERLAY" });
  },

  // No background, so the checkerboard shows through
  async clear() {
    const p = figma.currentPage;
    p.backgrounds = solid(1, 1, 1, 1, { visible: false });
    rect(p, 20, 20, 200, 140, solid(0.2, 0.5, 1, 0.5));
    oval(p, 260, 20, 160, 160, solid(1, 0.4, 0.3), { effects: [shadow({ radius: 24 })] });
    rect(p, 460, 20, 160, 140, solid(0.4, 0.8, 0.3), { blendMode: "MULTIPLY" });
    rect(p, 20, 200, 300, 120, solid(1, 1, 1, 0.2), { effects: [behind(10)] });
    text(p, 360, 220, "Over nothing", 30, { style: "Bold" });
  },

  async shaders() {
    const photo = await picture(800, 600, "jpeg");
    const box = (more, fills = solid(0.3, 0.5, 0.9)) => (x, y, p) => rect(p, x + 10, y + 10, 120, 100, fills, { effects: [shader("dither")], ...more });
    await cells({
      effect: box(),
      "on a photo": box({ cornerRadius: 16 }, image(photo)),
      "on text": (x, y, p) => text(p, x, y + 30, "Shade", 50, { style: "Black", effects: [shader("gooey")] }),
      "on a frame": (x, y, p) => { const f = frame(p, x, y, 140, 120, solid(1), { cornerRadius: 20, clipsContent: true, effects: [shader("dither")] }); oval(f, 70, 50, 100, 100, solid(0.9, 0.3, 0.4)); text(f, 12, 12, "In it", 22); },
      turned: box({ rotation: 25, cornerRadius: 10 }),
      "half there": (x, y, p) => { rect(p, x, y, 70, 120, solid(0.1)); box({ opacity: 0.5 })(x, y, p); },
      blended: (x, y, p) => { rect(p, x, y, 140, 120, gradient("LINEAR", RAINBOW)); box({ blendMode: "MULTIPLY" })(x, y, p); },
      "with a shadow": box({ effects: [shader("dither"), shadow()], cornerRadius: 24 }),
      "over a blur": (x, y, p) => { for (let i = 0; i < 7; i++) rect(p, x + i * 20, y, 12, 120, solid(0.9 - i * 0.12, 0.3, 0.2)); box({ effects: [behind(8), shader("dither")] }, solid(1, 1, 1, 0.4))(x, y, p); },
      "two of them": box({ effects: [shader("dither"), shader("gooey", {})] }),
      "cut by a frame": (x, y, p) => rect(frame(p, x + 20, y + 20, 90, 80, solid(1), { clipsContent: true, cornerRadius: 30 }), -20, -20, 100, 80, solid(0.2, 0.7, 0.4), { effects: [shader("dither")] }),
      fill: (x, y, p) => rect(p, x, y, 140, 120, [shader("mesh")]),
      "fill of a shape": (x, y, p) => star(p, x + 10, y, 120, 120, [shader("mesh")]),
      "fill turned": (x, y, p) => rect(p, x + 10, y + 50, 100, 70, [shader("mesh")], { rotation: 25, cornerRadius: 14 }),
      "fill half there": (x, y, p) => rect(p, x, y, 140, 120, [...solid(1, 0.9, 0.3), shader("mesh", {}, { opacity: 0.5 })]),
      "fill of text": (x, y, p) => text(p, x, y + 30, "Filled", 50, { style: "Black", fills: [shader("mesh")] }),
      "fill with an effect": (x, y, p) => rect(p, x + 10, y + 10, 120, 100, [shader("mesh")], { effects: [shader("gooey")], cornerRadius: 12 }),
      "masked": (x, y, p) => mask(oval(p, x + 20, y + 10, 100, 100, solid(0)), [rect(p, x, y, 140, 120, solid(0.8, 0.3, 0.6), { effects: [shader("dither")] })], p),
    });
  },

  async turned3d() {
    const turn = (n, rotateX, rotateY, rotateZ, translateZ = 0, more = {}) => Object.assign(n, { transform3d: { type: "FIXED_ORDER", translateZ, rotateX, rotateY, rotateZ, ...more } });
    const scene = (n, perspective, preserve3d = true) => Object.assign(n, { scene3d: { perspective, preserve3d } });
    const face = (parent, x = 30, y = 30, w = 80, h = 60, hue = 0) => { const f = frame(parent, x, y, w, h, gradient("LINEAR", hue ? RAINBOW : TWO), { cornerRadius: 8, strokes: solid(0.1), strokeWeight: 2 }); text(f, 8, 8, "3D", 20, { style: "Bold", fills: solid(1) }); return f; };
    const stage = (perspective, make, keep = true, more = {}) => (x, y, p) => { const f = frame(p, x, y, 140, 120, solid(1), { clipsContent: false, ...more }); if (perspective !== null) scene(f, perspective, keep); make(f); };
    await cells({
      across: stage(null, (f) => turn(face(f), 0, 40, 0)),
      down: stage(null, (f) => turn(face(f), 50, 0, 0)),
      "every way": stage(null, (f) => turn(face(f), 30, 30, 30)),
      "near the eye": stage(200, (f) => turn(face(f), 0, 40, 0)),
      "far from the eye": stage(900, (f) => turn(face(f), 60, 0, 0)),
      "through each other": stage(400, (f) => { turn(face(f), 0, 45, 0); turn(face(f, 30, 30, 80, 60, 1), 0, -45, 0); }),
      "one behind another": stage(400, (f) => { turn(face(f, 10, 10), 0, 0, 0, -80); turn(face(f, 40, 40, 80, 60, 1), 0, 0, 0, 60); }),
      "flat scene": stage(300, (f) => turn(face(f), 0, 50, 0), false),
      "its back hidden": stage(400, (f) => { turn(face(f, 5, 30, 60), 0, 180, 0, 0, { backfaceVisible: false }); turn(face(f, 75, 30, 60, 60, 1), 0, 180, 0, 0, { backfaceVisible: true }); }),
      "scene in a scene": stage(400, (f) => { const g = scene(frame(f, 20, 20, 100, 80, solid(0.9, 0.9, 0.95), { clipsContent: false }), 400); turn(g, 0, 30, 0); turn(face(g, 10, 10), 40, 0, 0, 20); }),
      "with a shadow": stage(400, (f) => { turn(face(f), 0, 40, 0).effects = [shadow()]; }),
      "with a blur": stage(400, (f) => { turn(face(f), 40, 0, 0).effects = [blur(3)]; }),
      clipped: stage(300, (f) => turn(face(f, 70, 50, 100, 80), 0, -50, 0, 40), true, { clipsContent: true, cornerRadius: 20 }),
      blending: stage(400, (f) => { turn(face(f), 0, 40, 0).blendMode = "MULTIPLY"; }, true, { fills: solid(0.95, 0.8, 0.3) }),
      "text lying down": stage(250, (f) => turn(text(f, 10, 20, "Layers turned\nin three\ndimensions stay\nsharp", 15), 55, 0, 0)),
    });
  },

  // Stripes under glass, for how Figma sees between the pixels of what's under
  // it: a row not bent, one a little blurred, one bent a little, one bent far
  // and one both, each at five heights
  async striped_glass() {
    let seed = 7; const rnd = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
    const S = []; let at = 0; while (at < 120) { const h = Math.round((2 + rnd() * 7) * 4) / 4; S.push([at, Math.min(h, 120 - at), Math.round(rnd() * 255) / 255]); at += h; }
    const stripes = (p, x, y) => { for (const [t, h, g] of S) rect(p, x, y + t, 140, h, solid(g, g, g)); };
    const glass = (more) => ({ type: "GLASS", visible: true, lightIntensity: 0, lightAngle: 45, refraction: 0, depth: 1, dispersion: 0, radius: 0, splay: 0, ...more });
    const c = (top, h, more) => (x, y, p) => { stripes(p, x, y); rect(p, x + 20, y + top, 100, h, [], { effects: [glass(more)] }); };
    const deep = { refraction: 1, depth: 18 }, soft = { radius: 3 };
    const T = [[20, 80], [20.5, 80], [21, 78], [22, 71.3], [23.7, 63]], out = {};
    [{}, soft, { refraction: 1, depth: 5 }, deep, { ...deep, ...soft }].forEach((more, r) => T.forEach(([t, h], i) => { out[`r${r}c${i}`] = c(t, h, more); }));
    await cells(out);
  },

  // Patterns where other paints go, and with what else a layer can have
  async patterned() {
    const p = figma.currentPage;
    const photo = await picture(400, 300);
    let made = 0;
    const tile = (make, w = 24, h = 24, fills = []) => { const f = frame(p, 2000 + made++ * 60, 0, w, h, fills, { clipsContent: true }); make(f); group([f]); return f.id; };
    const dots = tile((f) => { oval(f, 4, 4, 10, 10, solid(0.9, 0.4, 0.2)); rect(f, 14, 14, 8, 8, solid(0.2, 0.4, 0.9)); });
    const lines = tile((f) => rect(f, 0, 0, 2, 24, solid(0.1, 0.1, 0.3)), 6, 24);
    const pictured = tile((f) => rect(f, 0, 0, 30, 20, image(photo), { cornerRadius: 4 }), 32, 22);
    const soft = tile((f) => rect(f, 6, 6, 12, 12, solid(0.2, 0.7, 0.5), { effects: [shadow({ radius: 4, offset: { x: 2, y: 2 } })], opacity: 0.8 }));
    const paint = (sourceNodeId, more) => ({ type: "PATTERN", sourceNodeId, tileType: "RECTANGULAR", scalingFactor: 1, spacing: { x: 0, y: 0 }, horizontalAlignment: "START", ...more });
    const filled = (paints, make = (x, y, p) => rect(p, x, y, 140, 120)) => async (x, y, p) => { const n = make(x, y, p); await n.setFillsAsync([].concat(paints)); return n; };
    const box = (more) => (x, y, p) => rect(p, x + 15, y + 12, 110, 90, [], { cornerRadius: 16, ...more });
    const gold = solid(1, 0.8, 0.3)[0];
    await cells({
      "on text": filled(paint(dots, { scalingFactor: 0.5 }), (x, y, p) => text(p, x, y + 20, "Aa", 90, { style: "Black" })),
      "on small text": filled(paint(lines, { scalingFactor: 0.4 }), (x, y, p) => text(p, x, y + 20, "Lines in\nletters", 28, { style: "Bold" })),
      "on text's stroke": async (x, y, p) => { const n = text(p, x, y + 10, "Bg", 90, { style: "Black", fills: solid(1), strokeWeight: 6 }); await n.setStrokesAsync([paint(dots, { scalingFactor: 0.5 })]); },
      "over a color, multiplying": filled([gold, paint(dots, { blendMode: "MULTIPLY" })], box()),
      "over a photo, lit": filled([image(photo)[0], paint(dots, { blendMode: "SCREEN", opacity: 0.7 })], box()),
      "under a gradient": filled([paint(dots), gradient("LINEAR", [stop(0, 1, 1, 1, 0), stop(1, 1, 1, 1)])[0]], box()),
      "one over another": filled([gold, paint(lines), paint(dots, { tileType: "HORIZONTAL_HEXAGONAL" })], box()),
      "with a shadow": filled(paint(dots), box({ effects: [shadow({ offset: { x: 6, y: 8 } })] })),
      "with a shadow inside": filled([gold, paint(dots)], box({ effects: [inner({ radius: 14 })] })),
      "blurred": filled(paint(dots), box({ effects: [blur(4)] })),
      "with noise": filled([gold, paint(dots)], box({ effects: [{ type: "NOISE", visible: true, noiseType: "MONOTONE", noiseSize: 2, density: 0.5, color: { r: 0, g: 0, b: 0, a: 0.6 } }] })),
      "blurred by glass": async (x, y, p) => { await filled(paint(dots))(x, y, p); rect(p, x + 25, y + 20, 90, 80, solid(1, 1, 1, 0.2), { cornerRadius: 20, effects: [{ type: "GLASS", visible: true, lightIntensity: 0.9, lightAngle: 45, refraction: 0.8, depth: 20, dispersion: 0, radius: 4, splay: 0 }] }); },
      "as a mask": async (x, y, p) => { const m = rect(p, x, y, 140, 120); await m.setFillsAsync([paint(dots)]); mask(m, [rect(p, x, y, 140, 120, gradient("LINEAR", RAINBOW))], p); },
      "masked": async (x, y, p) => { const n = rect(p, x, y, 140, 120); await n.setFillsAsync([paint(dots)]); mask(oval(p, x + 10, y + 10, 110, 100, solid(0)), [n], p); },
      "a layer that blends": async (x, y, p) => { rect(p, x, y, 140, 120, gradient("LINEAR", RAINBOW)); const n = await filled(paint(dots, { scalingFactor: 1.5 }), box())(x, y, p); n.blendMode = "DIFFERENCE"; n.opacity = 0.8; },
      "of a photo": filled(paint(pictured), box()),
      "of a photo, apart": filled(paint(pictured, { tileType: "VERTICAL_HEXAGONAL", spacing: { x: 0.3, y: 0.3 }, scalingFactor: 1.4 }), box()),
      "of what has a shadow": filled(paint(soft), box()),
      "of what has a shadow, bigger": filled(paint(soft, { scalingFactor: 3.3 }), box()),
      "tiny": filled(paint(dots, { scalingFactor: 0.12 }), box()),
      "huge": filled(paint(dots, { scalingFactor: 9 }), box()),
      "on a line and a fill": async (x, y, p) => { const n = await filled([gold], (x, y, p) => star(p, x + 10, y, 120, 120, [], { strokeWeight: 14, strokeAlign: "INSIDE" }))(x, y, p); await n.setStrokesAsync([paint(lines, { scalingFactor: 1.6 })]); },
      "on dashes": async (x, y, p) => { const n = oval(p, x + 20, y + 10, 100, 100, [], { strokeWeight: 16, dashPattern: [20, 10] }); await n.setStrokesAsync([paint(dots, { scalingFactor: 0.7 })]); },
      "mirrored": async (x, y, p) => { const n = await filled(paint(dots, { spacing: { x: 0.2, y: 0 } }), box())(x, y, p); n.relativeTransform = [[-1, 0, x + 125], [0, 1, y + 12]]; },
      "a frame that clips": async (x, y, p) => { const f = frame(p, x + 10, y + 10, 120, 100, [], { cornerRadius: 30, clipsContent: true, strokes: solid(0.1), strokeWeight: 3 }); await f.setFillsAsync([paint(dots, { horizontalAlignment: "END" })]); oval(f, 60, 40, 90, 90, solid(0.3, 0.6, 0.9, 0.7)); },
    });
  },

  // Effects on what a pattern repeats, by itself and shown at another size
  async in_patterns() {
    let made = 0;
    const noise = (more) => ({ type: "NOISE", visible: true, noiseType: "MONOTONE", noiseSize: 2, density: 0.5, color: { r: 0.1, g: 0, b: 0.2, a: 1 }, ...more });
    const texture = (more) => ({ type: "TEXTURE", visible: true, noiseSize: 3, radius: 5, clipToShape: false, ...more });
    const glass = (more) => ({ type: "GLASS", visible: true, lightIntensity: 0.9, lightAngle: 45, refraction: 0.8, depth: 14, dispersion: 0.3, radius: 3, splay: 0.3, ...more });
    const red = (more) => inner({ color: { r: 0.8, g: 0.1, b: 0.1, a: 0.6 }, ...more });
    const bars = (f) => { for (let i = 0; i < 6; i++) rect(f, 5 + i * 20, 5, 10, 80, i % 2 ? solid(0.1, 0.5, 0.2) : solid(0.6, 0.1, 0.5)); };
    const card = (effects, more = {}) => (f) => rect(f, 11, 11, 88, 68, solid(0.4, 0.5, 0.95), { cornerRadius: 12, effects: [].concat(effects), ...more });
    const pane = (effects, more = {}) => (f) => { bars(f); rect(f, 17, 17, 76, 56, solid(1, 1, 1, 0.1), { cornerRadius: 24, effects: [].concat(effects), ...more }); };
    const over = (scalingFactor, make, more = {}) => async (x, y, p) => {
      const f = frame(p, 2000 + (made % 6) * 140, 120 * Math.floor(made++ / 6), 110, 90, [], { clipsContent: true });
      make(f);
      group([f]);
      const n = rect(p, x, y, 140, 120);
      await n.setFillsAsync([{ type: "PATTERN", sourceNodeId: f.id, tileType: "RECTANGULAR", scalingFactor, spacing: { x: 0, y: 0 }, horizontalAlignment: "START", ...more }]);
      return n;
    };
    await cells({
      "glass": over(0.5, pane(glass())),
      "glass, as big": over(1, pane(glass())),
      "glass, bigger": over(1.6, pane(glass())),
      "clear glass, tiny": over(0.25, pane(glass({ radius: 0 }))),
      "a star of glass": over(0.7, (f) => { bars(f); star(f, 15, 5, 80, 80, solid(1, 1, 1, 0.1), { effects: [glass({ depth: 8 })] }); }),
      "noise": over(0.5, card(noise())),
      "noise, bigger": over(1.4, card(noise({ noiseType: "DUOTONE", secondaryColor: { r: 1, g: 0.9, b: 0.2, a: 1 } }))),
      "noise, tiny": over(0.25, card(noise({ noiseType: "MULTITONE", opacity: 0.8 }))),
      "texture": over(0.5, card(texture())),
      "texture and noise": over(0.5, card([texture({ radius: 6 }), noise()])),
      "texture and noise, tiny": over(0.25, card([texture(), noise()])),
      "a shadow inside": over(0.5, card(red())),
      "a shadow inside, as big": over(1, card(red())),
      "a shadow inside, bigger": over(1.5, card(red())),
      "one that spreads": over(0.5, card(red({ spread: 6, offset: { x: 4, y: 0 } }), { cornerRadius: 0 })),
      "one in a circle": over(0.5, (f) => oval(f, 11, 11, 88, 68, solid(1), { effects: [red()] })),
      "shadows": over(0.5, card([shadow({ spread: 3 }), shadow({ offset: { x: 0, y: 1 }, radius: 2 })])),
      "blurring what's behind": over(0.5, pane({ type: "BACKGROUND_BLUR", radius: 8, visible: true })),
      "blurred": over(0.5, card(blur(5))),
      "blurred more as it goes": over(0.5, card(blur(12, { blurType: "PROGRESSIVE", startRadius: 0, startOffset: { x: 0, y: 0.5 }, endOffset: { x: 1, y: 0.5 } }))),
      "glass, every other moved": over(0.5, pane(glass()), { tileType: "HORIZONTAL_HEXAGONAL" }),
      "glass on what's turned": async (x, y, p) => { const n = await over(0.5, pane(glass()))(x, y, p); n.resize(90, 80); n.rotation = -20; n.x = x + 10; n.y = y + 35; },
      "glass on 3D": async (x, y, p) => { const f = frame(p, x, y, 140, 120, solid(0.93, 0.95, 1), { clipsContent: false }); f.scene3d = { perspective: 400, preserve3d: true }; const n = await over(0.5, pane(glass()))(20, 20, f); n.resize(100, 80); n.transform3d = { type: "FIXED_ORDER", translateZ: 0, rotateX: 20, rotateY: 35, rotateZ: 0 }; },
      "noise on 3D": async (x, y, p) => { const f = frame(p, x, y, 140, 120, solid(0.93, 0.95, 1), { clipsContent: false }); f.scene3d = { perspective: 400, preserve3d: true }; const n = await over(0.5, card(noise()))(20, 20, f); n.resize(100, 80); n.transform3d = { type: "FIXED_ORDER", translateZ: 0, rotateX: 20, rotateY: 35, rotateZ: 0 }; },
      "noise over a pattern of noise": async (x, y, p) => { const n = await over(0.5, card(noise()))(x + 10, y + 10, p); n.resize(120, 100); n.effects = [noise({ noiseSize: 5, color: { r: 1, g: 1, b: 1, a: 0.7 } })]; },
    });
  },

  // Whatever a layer can have, on ones turned in three dimensions, which
  // Skia draws rather than Vello
  async turned_things() {
    const turn = (n, rotateX, rotateY, more = {}) => Object.assign(n, { transform3d: { type: "FIXED_ORDER", translateZ: 0, rotateX, rotateY, rotateZ: 0 }, ...more });
    const stage = (make, more = {}) => async (x, y, p) => { const f = frame(p, x, y, 140, 120, solid(0.93, 0.95, 1), { clipsContent: false, ...more }); f.scene3d = { perspective: 400, preserve3d: true }; await make(f); };
    const face = (make) => stage((f) => turn(make(f), 20, 35));
    const card = (more, fills = gradient("LINEAR", RAINBOW)) => face((f) => rect(f, 20, 20, 100, 80, fills, { cornerRadius: 12, ...more }));
    const photo = await picture(400, 300), large = await picture(1600, 1200, "jpeg"), cutout = await picture(200, 200, "png", 0.8);
    const noise = (more) => ({ type: "NOISE", visible: true, noiseType: "MONOTONE", noiseSize: 3, density: 0.6, color: { r: 0.1, g: 0.1, b: 0.2, a: 1 }, ...more });
    const glass = { type: "GLASS", visible: true, lightIntensity: 0.9, lightAngle: 45, refraction: 0.8, depth: 20, dispersion: 0.3, radius: 3, splay: 0 };
    const across = { blurType: "PROGRESSIVE", startRadius: 0, startOffset: { x: 0, y: 0.5 }, endOffset: { x: 1, y: 0.5 } };
    const bars = (f) => { for (let i = 0; i < 7; i++) rect(f, i * 20, 0, 10, 120, i % 2 ? solid(0.1, 0.5, 0.2) : solid(0.6, 0.1, 0.5)); };
    const source = frame(figma.currentPage, 2000, 0, 24, 24, solid(1, 0.95, 0.85));
    oval(source, 4, 4, 10, 10, solid(0.9, 0.4, 0.2));
    group([source]);
    await cells({
      "a photo": card({}, image(photo)),
      "a photo, much smaller": card({}, image(large)),
      "a photo, tiled": card({}, image(cutout, "TILE", { scalingFactor: 0.15 })),
      "a photo, adjusted": card({}, image(photo, "FILL", { filters: { exposure: 0.2, contrast: 0.3, saturation: -0.6 } })),
      "a pattern": stage((f) => turn(rect(f, 20, 20, 100, 80), 20, 35).setFillsAsync([{ type: "PATTERN", sourceNodeId: source.id, tileType: "RECTANGULAR", scalingFactor: 1, spacing: { x: 0, y: 0 }, horizontalAlignment: "START" }])),
      "round, square and pointed gradients": card({}, [...gradient("RADIAL"), ...gradient("DIAMOND", TWO, undefined, { opacity: 0.5 }), ...gradient("ANGULAR", RAINBOW, undefined, { opacity: 0.4 })]),
      "paints that blend": card({}, [...solid(0.9, 0.7, 0.2), ...gradient("LINEAR", RAINBOW, undefined, { blendMode: "MULTIPLY" }), ...gradient("RADIAL", TWO, undefined, { blendMode: "HUE", opacity: 0.6 })]),
      "a dashed line": card({ strokes: solid(0.1), strokeWeight: 5, dashPattern: [12, 7], strokeCap: "ROUND" }),
      "lines inside and outside": face((f) => { const g = frame(f, 20, 20, 100, 80, solid(1), { strokes: gradient("LINEAR"), strokeWeight: 6, strokeAlign: "OUTSIDE", cornerRadius: 20, clipsContent: true }); star(g, 20, 5, 70, 70, solid(0.9, 0.7, 0.2), { strokes: solid(0.2, 0.2, 0.7), strokeWeight: 5, strokeAlign: "INSIDE" }); return g; }),
      "a shadow inside": card({ effects: [inner({ radius: 14, spread: 3 }), inner({ color: { r: 1, g: 1, b: 1, a: 0.8 }, offset: { x: 5, y: -5 }, radius: 0 })] }),
      "a shadow seen through": card({ effects: [shadow({ spread: 6, offset: { x: 8, y: 8 } })] }, solid(0.9, 0.4, 0.3, 0.5)),
      "noise": card({ effects: [noise()] }),
      "noise in two colors": card({ effects: [noise({ noiseType: "DUOTONE", noiseSize: 6, secondaryColor: { r: 1, g: 0.9, b: 0.2, a: 1 } })] }),
      "texture": card({ effects: [{ type: "TEXTURE", visible: true, noiseSize: 4, radius: 8, clipToShape: false }] }),
      "blurred more as it goes": card({ effects: [blur(12, across)] }),
      "by a mask": face((f) => { const m = oval(f, 25, 10, 90, 100, gradient("LINEAR", [stop(0, 0, 0, 0), stop(1, 0, 0, 0, 0)])); return mask(m, [rect(f, 20, 20, 100, 80, gradient("LINEAR", RAINBOW))], f); }),
      "by a mask's light": face((f) => { const m = oval(f, 25, 10, 90, 100, gradient("LINEAR", RAINBOW)); return mask(m, [rect(f, 20, 20, 100, 80, solid(0.1, 0.3, 0.7))], f, "LUMINANCE"); }),
      "a group half there": stage((f) => turn(group([rect(f, 20, 20, 70, 60, solid(0.9, 0.3, 0.3)), oval(f, 50, 40, 70, 60, solid(0.2, 0.4, 0.9))], f), 20, 35, { opacity: 0.5 })),
      "blending in it": face((f) => { const g = frame(f, 20, 20, 100, 80, gradient("LINEAR", RAINBOW), { clipsContent: true, cornerRadius: 12 }); oval(g, 20, 10, 60, 60, solid(0.3, 0.7, 0.9), { blendMode: "DIFFERENCE" }); g.blendMode = "NORMAL"; return g; }),
      "shapes made of shapes": face((f) => { const n = figma.subtract([rect(f, 20, 20, 100, 80, solid(0.5), { cornerRadius: 16 }), oval(f, 60, 40, 80, 80)], f); n.fills = gradient("LINEAR"); n.strokes = solid(0.1); n.strokeWeight = 2; return n; }),
      "text, underlined and shaded": face((f) => text(f, 15, 30, "Turned", 34, { style: "Bold", fills: gradient("LINEAR", RAINBOW), textDecoration: "UNDERLINE", effects: [shadow({ radius: 4, offset: { x: 3, y: 3 } })] })),
      "blurring in a circle": stage((f) => { bars(f); turn(oval(f, 25, 15, 90, 90, solid(1, 1, 1, 0.3), { effects: [behind(8)] }), 20, 35); }),
      "a circle of glass": stage((f) => { bars(f); turn(oval(f, 25, 15, 90, 90, solid(1, 1, 1, 0.1), { effects: [glass] }), 20, 35); }),
      "a star of glass": stage((f) => { bars(f); turn(star(f, 20, 10, 100, 100, solid(1, 1, 1, 0.1), { effects: [glass] }), 20, 35); }),
      "in it, blurring and a shadow": face((f) => { const g = frame(f, 20, 20, 100, 80, gradient("LINEAR", RAINBOW), { cornerRadius: 12, clipsContent: true }); rect(g, 15, 15, 70, 50, solid(1, 1, 1, 0.4), { cornerRadius: 8, effects: [behind(5), shadow()] }); return g; }),
    });
  },

  // What meets at an edge on layers turned in three dimensions: borders
  // around shapes, inside them and over their edges, and fills over fills,
  // dark on light, so whatever shows between them does
  async turned_edges() {
    const turn = (n) => Object.assign(n, { transform3d: { type: "FIXED_ORDER", translateZ: 0, rotateX: 20, rotateY: 35, rotateZ: 0 } });
    const on = (make) => async (x, y, p) => { const f = frame(p, x, y, 140, 120, solid(0.96, 0.98, 1), { clipsContent: false }); f.scene3d = { perspective: 500, preserve3d: true }; turn(make(f)); };
    const dark = solid(0.15, 0.1, 0.3), ink = solid(0.45, 0.05, 0.2);
    const edge = (strokeAlign, more = {}) => ({ strokes: ink, strokeWeight: 6, strokeAlign, ...more });
    const box = (more, fills = dark) => on((f) => rect(f, 20, 20, 100, 80, fills, { cornerRadius: 14, ...more }));
    const pointed = (more, fills = dark) => on((f) => star(f, 20, 10, 100, 100, fills, more));
    const round = (more, fills = dark) => on((f) => oval(f, 20, 15, 100, 90, fills, more));
    const word = (more, fills = dark) => on((f) => text(f, 15, 25, "Rag", 58, { style: "Bold", fills, ...more }));
    const cut = (more) => on((f) => { const n = figma.subtract([rect(f, 20, 15, 100, 90, dark, { cornerRadius: 16 }), oval(f, 70, 40, 70, 60)], f); return Object.assign(n, { fills: dark, ...more }); });
    const within = (more) => on((f) => { const g = frame(f, 22, 22, 96, 76, dark, { cornerRadius: 14, clipsContent: true, ...more }); oval(g, 30, 30, 90, 70, solid(0.1, 0.4, 0.3)); return g; });
    const half = solid(0.1, 0.5, 0.3, 0.5), rainbow = (more) => gradient("LINEAR", RAINBOW, undefined, more);
    await cells({
      "outside": box(edge("OUTSIDE")),
      "outside, a word": word(edge("OUTSIDE", { strokeWeight: 3 }), gradient("LINEAR")),
      "outside, a star": pointed(edge("OUTSIDE", { strokeWeight: 4 })),
      "outside, round and half there": round(edge("OUTSIDE", { strokes: solid(0.45, 0.05, 0.2, 0.5) })),
      "outside a frame": within(edge("OUTSIDE")),
      "inside, a word": word(edge("INSIDE", { strokeWeight: 2 })),
      "inside, a star": pointed(edge("INSIDE", { strokeWeight: 5 })),
      "inside, cut out": cut(edge("INSIDE")),
      "inside a frame": within(edge("INSIDE")),
      "inside, dashed": pointed(edge("INSIDE", { dashPattern: [10, 6] })),
      "over its edge": pointed(edge("CENTER")),
      "over its edge, a word": word(edge("CENTER", { strokeWeight: 2 })),
      "round what's half there": box(edge("OUTSIDE"), solid(0.15, 0.1, 0.3, 0.5)),
      "two lines": box(edge("OUTSIDE", { strokes: [...ink, ...half] })),
      "its sides apart": on((f) => rect(f, 20, 20, 100, 80, dark, { strokes: ink, strokeAlign: "INSIDE", strokeTopWeight: 2, strokeRightWeight: 8, strokeBottomWeight: 12, strokeLeftWeight: 4 })),
      "a fill over a fill": round({}, [...solid(1, 0.9, 0.2), ...dark]),
      "fills half there": round({}, [...dark, ...half, ...rainbow({ opacity: 0.4 })]),
      "fills that blend": round({}, [...dark, ...rainbow({ blendMode: "SCREEN", opacity: 0.4 }), { ...solid(0.3, 0.6, 0.9, 0.5)[0], blendMode: "OVERLAY" }]),
      "blending with what's under them": round({}, [...half, ...rainbow({ blendMode: "MULTIPLY" })]),
      "fills and a line outside": pointed(edge("OUTSIDE", { strokeWeight: 4 }), [...dark, ...rainbow({ opacity: 0.5 })]),
    });
  },

  // Layers turned in three dimensions that blur or bend what's behind them:
  // the frame they're in, layers turned beside them and the page
  async frosted() {
    const turn = (n, rotateX, rotateY, translateZ = 0, more = {}) => Object.assign(n, { transform3d: { type: "FIXED_ORDER", translateZ, rotateX, rotateY, rotateZ: 0 }, ...more });
    const scene = (n, perspective = 400, preserve3d = true) => Object.assign(n, { scene3d: { perspective, preserve3d } });
    const bars = (p, x, y, w = 140, h = 120) => { for (let i = 0; i < w / 20; i++) rect(p, x + i * 20, y, 10, h, i % 2 ? solid(0.1, 0.5, 0.2) : solid(0.6, 0.1, 0.5)); };
    const stage = (make, perspective = 400, preserve3d = true, more = {}) => (x, y, p) => { const f = frame(p, x, y, 140, 120, solid(1, 0.95, 0.8), { clipsContent: false, ...more }); if (perspective !== null) scene(f, perspective, preserve3d); make(f); };
    const pane = (f, effects = [behind(6)], more = {}) => frame(f, 25, 20, 90, 80, solid(1, 1, 1, 0.25), { cornerRadius: 12, effects, ...more });
    const glass = (more) => [{ type: "GLASS", visible: true, lightIntensity: 0.9, lightAngle: 45, refraction: 0.8, depth: 20, dispersion: 0, radius: 3, splay: 0, ...more }];
    const plain = (f, x = 25, y = 20, w = 90, h = 80) => { const g = frame(f, x, y, w, h, gradient("LINEAR", RAINBOW), { cornerRadius: 8 }); rect(g, 10, 30, 70, 12, solid(0.1)); return g; };
    const across = { blurType: "PROGRESSIVE", startRadius: 0, startOffset: { x: 0, y: 0.5 }, endOffset: { x: 1, y: 0.5 } };
    await cells({
      "blurring its frame": stage((f) => { bars(f, 0, 0); turn(pane(f), 20, 35); }),
      "glass over its frame": stage((f) => { bars(f, 0, 0); turn(pane(f, glass()), 20, 35); }),
      "blurring, seen from afar": stage((f) => { bars(f, 0, 0); turn(pane(f), 20, 35); }, null),
      "glass, only raised": stage((f) => { turn(plain(f, 50, 35, 60, 60), 0, 0, 20); turn(pane(f, glass({ dispersion: 0.4 })), 0, 0, 50); }, 400, true, { fills: [] }),
      "blurring one behind": stage((f) => { turn(plain(f), 0, -30, -40); turn(pane(f), 20, 35, 20); }, 400, true, { fills: [] }),
      "one in front of it": stage((f) => { bars(f, 0, 0); turn(pane(f), 0, 35, -40); turn(plain(f, 60, 40, 60, 60), 0, 0, 40); }),
      "blurring the page": (x, y, p) => { bars(p, x, y); stage((f) => turn(pane(f), 20, 35), 400, true, { fills: [] })(x, y, p); },
      "blurring both": (x, y, p) => { bars(p, x, y); stage((f) => { oval(f, 40, 30, 50, 50, solid(0.9, 0.3, 0.1)); turn(pane(f), 20, 35); }, 400, true, { fills: solid(1, 1, 1, 0.4) })(x, y, p); },
      "through one another": stage((f) => { turn(plain(f), 0, -40); turn(pane(f), 0, 40); }, 400, true, { fills: [] }),
      "in a scene in a scene": stage((f) => { bars(f, 0, 0); const g = scene(frame(f, 20, 20, 100, 80, solid(0.9, 0.9, 1, 0.5), { clipsContent: false })); turn(g, 0, 30); turn(pane(g, [behind(6)], { cornerRadius: 0 }), 30, 0, 20).resize(60, 50); }),
      "with a line and a shadow": stage((f) => { bars(f, 0, 0); turn(pane(f, [behind(6), shadow()], { strokes: solid(1), strokeWeight: 2 }), 20, 35); }),
      "glass, half there": stage((f) => { bars(f, 0, 0); turn(pane(f, glass(), { cornerRadius: 30, cornerSmoothing: 1 }), 0, 35, 40, { opacity: 0.6 }); }),
      "blurring more as it goes": stage((f) => { bars(f, 0, 0); turn(pane(f, [behind(16, across)]), 20, 35); }),
      "multiplying": stage((f) => { bars(f, 0, 0); turn(pane(f, undefined, { fills: solid(1, 0.8, 0.2, 0.6) }), 20, 35, 0, { blendMode: "MULTIPLY" }); }),
      "a flat scene": stage((f) => { bars(f, 0, 0); turn(pane(f), 20, 35); }, 400, false),
      "its frame blurs too": (x, y, p) => { bars(p, x, y); stage((f) => turn(plain(f), 20, 35), 400, true, { fills: solid(1, 1, 1, 0.3), effects: [behind(6)] })(x, y, p); },
      "not turned itself": stage((f) => { turn(plain(f), 0, 40, -20); pane(f); }, 400, true, { fills: [] }),
      "in one that's turned": stage((f) => { bars(f, 0, 0); const g = turn(plain(f, 10, 10, 120, 100), 20, 35); pane(g, [behind(6)]).resize(60, 50); }),
      "nearly edge on": stage((f) => { bars(f, 0, 0); turn(pane(f), 0, 75); }, 200),
      "its back": stage((f) => { bars(f, 0, 0); turn(pane(f), 0, 150); }),
      "two of them": stage((f) => { bars(f, 0, 0); turn(pane(f, undefined, { fills: solid(1, 0.6, 0.6, 0.4) }), 0, 35, 35).x = 10; turn(pane(f), 0, -20, 80); }),
      "much, near the eye": stage((f) => { bars(f, 0, 0); turn(pane(f, [behind(20)]), 40, 20, 30); }, 150),
      "only raised": stage((f) => { bars(f, 0, 0); turn(plain(f, 10, 15, 60, 60), 0, 0, 20); turn(pane(f), 0, 0, 50); }),
      "glass over one behind": stage((f) => { turn(plain(f), 0, -30, -40); turn(pane(f, glass({ dispersion: 0.5, radius: 0 })), 20, 35, 20); }, 400, true, { fills: [] }),
      "in a frame that clips": stage((f) => { bars(f, 0, 0); turn(pane(f, undefined, {}), 20, 35, 60); }, 300, true, { clipsContent: true, cornerRadius: 24 }),
    });
  },

  // Boxes, clips, lines and rounds in patterns whose edges are right on the
  // middles of texels or just past them
  async ties() {
    let made = 0;
    const over = (scalingFactor, make, bg) => async (x, y, p) => {
      const f = frame(p, 2000 + (made % 6) * 140, 120 * Math.floor(made++ / 6), 110, 90, bg ? solid(1) : [], { clipsContent: true });
      make(f); group([f]);
      const n = rect(p, x, y, 140, 120);
      await n.setFillsAsync([{ type: "PATTERN", sourceNodeId: f.id, tileType: "RECTANGULAR", scalingFactor, spacing: { x: 0, y: 0 }, horizontalAlignment: "START" }]);
      return n;
    };
    const boxes = (o, d, more = {}) => (f) => { rect(f, 10 + o, 10, 20 - o, 20, solid(0.8, 0, 0), more); rect(f, 40, 10, 20 + d, 20, solid(0, 0.5, 0), more); rect(f, 10, 40 + o, 20, 20 - o, solid(0, 0, 0.8), more); rect(f, 40, 40, 20, 20 + d, solid(0), more); rect(f, 74 + o, 44 + o, 20, 20, solid(0.6, 0, 0.6), more); };
    const clips = (o) => (f) => { for (const [x, y, w, h] of [[10 + o, 10, 20 - o, 20], [40, 10, 20 + o, 20], [10, 40 + o, 20, 20 - o], [40, 40, 20, 20 + o]]) { const g = frame(f, x, y, w, h, [], { clipsContent: true }); rect(g, -5, -5, 60, 60, solid(0.1, 0.3, 0.7)); } };
    const lines = (o) => (f) => { rect(f, 10 + o, 10 + o, 40, 40, [], { strokes: solid(0), strokeWeight: 3 + o, strokeAlign: "INSIDE" }); rect(f, 60, 10, 30, 30, [], { strokes: solid(0.8, 0, 0), strokeWeight: 3, strokeAlign: "CENTER" }); rect(f, 60, 50, 30, 30, solid(0, 0.6, 0.4), { cornerRadius: 6.5 }); };
    const fives = (f) => { for (let i = 0; i < 6; i++) rect(f, 5 + i * 20, 5, 10, 80, solid(0.1, 0.5, 0.2)); };
    const downs = (f) => { for (let i = 0; i < 5; i++) rect(f, 5, 5 + i * 20, 100, 10, solid(0.5, 0.1, 0.2)); };
    const rounds = (f) => { for (let i = 0; i < 6; i++) oval(f, 5 + (i % 3) * 32, 5 + Math.floor(i / 3) * 40, 25 + i, 25 + i, solid(0.1, 0.2, 0.7)); };
    await cells({
      a: over(0.5, boxes(0.5, 0.5), true), b: over(0.5, boxes(0.5, 0.5)), c: over(0.5, boxes(1.5, 1.5), true), d: over(1, boxes(0.25, 0.25), true), e: over(1, boxes(0.75, 0.75)),
      f: over(0.5, clips(0.5), true), g: over(0.5, clips(0.5)), h: over(0.25, clips(2)), i: over(0.5, lines(0.5), true), j: over(0.25, lines(2)),
      k: over(0.25, fives), l: over(0.25, fives, true), m: over(0.25, downs), n: over(0.25, downs, true), o: over(0.75, fives),
      p: over(0.25, boxes(2, 2), true), q: over(0.25, boxes(2, 2)), r: over(0.25, rounds, true), s: over(0.5, rounds), t: over(0.5, boxes(0.5, 0.5, { cornerRadius: 5 }), true),
      u: over(0.5, boxes(0.45, 0.45), true), v: over(0.5, boxes(0.55, 0.55), true), w: over(0.5, boxes(0.49, 0.49), true), x: over(0.5, boxes(0.51, 0.51), true), y: over(0.3, fives, true),
    });
  },

  // The same few colors in each of the kinds of files people bring to Figma,
  // made up by charts.py
  async formats() {
    const chart = (data, more) => (x, y, p) => { rect(p, x, y + 40, 140, 30, solid(0.1)); return rect(p, x, y, 140, 105, image(figma.createImage(Uint8Array.from(atob(data), (c) => c.charCodeAt(0))).hash, "FILL", more)); };
    await cells({
      ...Object.fromEntries(Object.entries(CHARTS).map(([name, data]) => [name, chart(data)])),
      "a PNG in Display P3, toned": chart(CHARTS["a PNG in Display P3"], { filters: { exposure: 0.2, contrast: 0.3, saturation: -0.4 } }),
    });
  },

  // Many layers turned in 3D that each blur or bend what's behind them
  // Glass whose corners aren't alike, or are smoothed, on the page and turned
  async glass_corners() {
    const bars = (p, x, y) => { for (let i = 0; i < 7; i++) rect(p, x + i * 20, y, 10, 120, i % 2 ? solid(0.1, 0.5, 0.2) : solid(0.6, 0.1, 0.5)); };
    const glass = (more) => [{ type: "GLASS", visible: true, lightIntensity: 0.9, lightAngle: 45, refraction: 0.8, depth: 20, dispersion: 0, radius: 2, splay: 0, ...more }];
    const pane = (f, corners, more) => frame(f, 20, 15, 100, 90, solid(1, 1, 1, 0.15), { ...corners, effects: glass(more) });
    const flat = (corners, more, rotation = 0) => (x, y, p) => { bars(p, x, y); const n = pane(p, corners, more); n.x += x; n.y += y; if (rotation) n.rotation = rotation; };
    const turned = (corners, more, rotateX = 20, rotateY = 35) => (x, y, p) => {
      const f = frame(p, x, y, 140, 120, solid(1, 0.95, 0.8), { clipsContent: false }); f.scene3d = { perspective: 400, preserve3d: true }; bars(f, 0, 0);
      pane(f, corners, more).transform3d = { type: "FIXED_ORDER", translateZ: 0, rotateX, rotateY, rotateZ: 0 };
    };
    const uneven = { topLeftRadius: 45, bottomRightRadius: 20 }, each = { topLeftRadius: 5, topRightRadius: 15, bottomRightRadius: 30, bottomLeftRadius: 45 };
    const smooth = { cornerRadius: 30, cornerSmoothing: 0.6 }, smoothest = { cornerRadius: 30, cornerSmoothing: 1 }, both = { ...each, cornerSmoothing: 0.6 };
    await cells({
      "uneven": flat(uneven), "each its own": flat(each), "smoothed": flat(smooth), "smoothed all it can be": flat(smoothest), "uneven and smoothed": flat(both),
      "uneven, turned": flat(uneven, {}, 15), "smoothed, splayed": flat(smooth, { splay: 0.6 }), "uneven, dispersed": flat(uneven, { dispersion: 0.8 }), "smoothed, clear": flat(smooth, { radius: 0 }), "each its own, deep": flat(each, { depth: 60 }),
      "uneven in 3D": turned(uneven), "each its own in 3D": turned(each), "smoothed in 3D": turned(smooth), "smoothed all it can be in 3D": turned(smoothest), "uneven and smoothed in 3D": turned(both),
      "alike in 3D": turned({ cornerRadius: 30 }), "smoothed, splayed in 3D": turned(smooth, { splay: 0.6 }), "uneven, dispersed in 3D": turned(uneven, { dispersion: 0.8 }, -30, 10), "uneven, clear in 3D": turned(uneven, { radius: 0 }), "each its own, deep in 3D": turned(each, { depth: 60 }, 0, -40),
    });
  },

  // Cut-out pictures with thin outlines, shown smaller than they are
  async stickers() {
    // A wavy shape with a white line around it `line` texels wide and thin
    // dark ones across it, see-through around that
    const sticker = async (w, h, line, kind = "png") => {
      const canvas = new OffscreenCanvas(w, h), g = canvas.getContext("2d");
      const shape = () => { g.beginPath(); for (let i = 0; i <= 240; i++) { const a = i / 120 * Math.PI, r = 0.4 + 0.045 * Math.sin(a * 9); g.lineTo(w * (0.5 + r * Math.cos(a)), h * (0.5 + r * Math.sin(a))); } g.closePath(); };
      if (kind != "png") { g.fillStyle = "rgb(40,60,120)"; g.fillRect(0, 0, w, h); }
      shape(); const fade = g.createLinearGradient(0, 0, w, h); fade.addColorStop(0, "rgb(220,60,70)"); fade.addColorStop(1, "rgb(60,30,140)");
      g.fillStyle = fade; g.fill(); g.save(); g.clip(); g.strokeStyle = "rgb(25,20,30)"; g.lineWidth = 2;
      for (let i = -h; i < w; i += 23) { g.beginPath(); g.moveTo(i, h); g.lineTo(i + h * 0.7, 0); g.stroke(); }
      g.restore(); shape(); g.strokeStyle = "white"; g.lineWidth = line; g.lineJoin = "round"; g.stroke();
      return figma.createImage(new Uint8Array(await (await canvas.convertToBlob({ type: "image/" + kind })).arrayBuffer())).hash;
    };
    const small = await sticker(280, 240, 2), mid = await sticker(400, 340, 3), big = await sticker(900, 760, 5), huge = await sticker(1800, 1500, 9), photo = await sticker(600, 500, 4, "jpeg");
    const on = (of, w, h, angle = 0, more = {}) => (x, y, p) => { rect(p, x, y, 140, 120, solid(0.13, 0.15, 0.2)); const n = rect(p, x + (140 - w) / 2, y + (120 - h) / 2, w, h, image(of, more.mode), more.with); if (angle) { const a = angle / 180 * Math.PI, c = Math.cos(a), s = Math.sin(a); n.relativeTransform = [[c, s, x + 70 - (c * w + s * h) / 2], [-s, c, y + 60 - (c * h - s * w) / 2]]; } return n; };
    await cells({
      "half": on(small, 130, 111), "half, turned": on(small, 120, 103, 14), "half, turned more": on(small, 100, 86, -38), "half, on its side": on(small, 120, 103, 90), "fitted": on(small, 130, 80, 0, { mode: "FIT" }),
      "a third": on(mid, 133, 113), "a third, turned": on(mid, 120, 102, 8), "a third, turned more": on(mid, 100, 85, 51), "a quarter": on(mid, 98, 83), "a quarter, turned": on(mid, 98, 83, -20),
      "a seventh": on(big, 130, 110), "a seventh, turned": on(big, 116, 98, 11), "far smaller": on(huge, 120, 100), "far smaller, turned": on(huge, 110, 92, -27), "tiny": on(big, 40, 34, 30),
      "a photo": on(photo, 130, 108), "a photo, turned": on(photo, 110, 92, 19), "with a shadow": on(mid, 120, 102, 0, { with: { effects: [shadow({ offset: { x: 4, y: 4 }, radius: 3 })] } }), "half there": on(mid, 120, 102, 12, { with: { opacity: 0.5 } }), "nearly all of it": on(small, 260 / 2, 223 / 2, 3),
    });
  },

  // Many layers turned in 3D that each blur or bend what's behind them
  async panes() {
    const turn = (n, rotateX, rotateY, translateZ = 0, more = {}) => Object.assign(n, { transform3d: { type: "FIXED_ORDER", translateZ, rotateX, rotateY, rotateZ: 0 }, ...more });
    const bars = (p, x, y, w = 140, h = 120) => { for (let i = 0; i < w / 20; i++) rect(p, x + i * 20, y, 10, h, i % 2 ? solid(0.1, 0.5, 0.2) : solid(0.6, 0.1, 0.5)); };
    const stage = (make, perspective = 400, more = {}, preserve3d = true) => (x, y, p) => { const f = frame(p, x, y, 140, 120, solid(1, 0.95, 0.8), { clipsContent: false, ...more }); if (perspective !== null) f.scene3d = { perspective, preserve3d }; make(f); };
    const glass = (more) => [{ type: "GLASS", visible: true, lightIntensity: 0.9, lightAngle: 45, refraction: 0.8, depth: 14, dispersion: 0, radius: 3, splay: 0, ...more }];
    const HUES = [[1, 0.6, 0.6], [0.6, 1, 0.6], [0.6, 0.6, 1], [1, 1, 0.5], [0.5, 1, 1], [1, 0.6, 1]];
    const pane = (f, i, x, y, w, h, effects = [behind(5)], see = 0.35) => frame(f, x, y, w, h, solid(...HUES[i % 6], see), { cornerRadius: 10, effects });
    // One behind another, each a little nearer and further right
    const row = (count, effects = () => [behind(5)], tilt = 25) => stage((f) => { bars(f, 0, 0); for (let i = 0; i < count; i++) turn(pane(f, i, 4 + (i * 60) / count, 6 + (i * 40) / count, 70, 66, effects(i)), 0, tilt, i * 12); });
    await cells({
      "three": row(3),
      "four": row(4),
      "five": row(5),
      "six": row(6),
      "ten": row(10, () => [behind(3)]),
      "four of glass": row(4, () => glass()),
      "six of glass": row(6, () => glass({ dispersion: 0.4 })),
      "glass and blurs": row(6, (i) => (i % 2 ? glass() : [behind(6)])),
      "five, only raised": row(5, undefined, 0),
      "five, blurring much": row(5, () => [behind(16)]),
      "over the page": (x, y, p) => { bars(p, x, y); stage((f) => { for (let i = 0; i < 5; i++) turn(pane(f, i, 4 + i * 12, 6 + i * 8, 70, 66), 0, 25, i * 12); }, 400, { fills: [] })(x, y, p); },
      "through one another": stage((f) => { bars(f, 0, 0); for (let i = 0; i < 5; i++) turn(pane(f, i, 25, 20, 90, 80), 0, -60 + i * 30, 0); }),
      "in one another": stage((f) => { bars(f, 0, 0); let at = f; for (let i = 0; i < 5; i++) { at = turn(pane(at, i, 6, 6, 120 - i * 16, 104 - i * 16), 0, 6, 0); at.clipsContent = false; } }),
      "in scenes in scenes": stage((f) => { bars(f, 0, 0); let at = f; for (let i = 0; i < 5; i++) { at = turn(pane(at, i, 6, 6, 120 - i * 16, 104 - i * 16), 0, 6, 8); at.clipsContent = false; at.scene3d = { perspective: 400, preserve3d: true }; } }),
      "seen from afar": stage((f) => { bars(f, 0, 0); for (let i = 0; i < 5; i++) turn(pane(f, i, 4 + i * 12, 6 + i * 8, 70, 66), 20, 35, i * 12); }, null),
      "with shapes between": stage((f) => { bars(f, 0, 0); for (let i = 0; i < 5; i++) { turn(pane(f, i, 4 + i * 12, 6 + i * 8, 70, 66), 0, 25, i * 14); turn(frame(f, 10 + i * 22, 30, 14, 60, solid(0.1), {}), 0, 25, i * 14 + 7); } }),
      "half there": stage((f) => { bars(f, 0, 0); for (let i = 0; i < 5; i++) turn(pane(f, i, 4 + i * 12, 6 + i * 8, 70, 66), 0, 25, i * 12, { opacity: 0.6 }); }),
      "all in one place": stage((f) => { bars(f, 0, 0); for (let i = 0; i < 6; i++) turn(pane(f, i, 25, 20, 90, 80, [behind(4)], 0.15), 0, 20, i * 6); }),
      "in a flat scene": stage((f) => { bars(f, 0, 0); for (let i = 0; i < 5; i++) turn(pane(f, i, 4 + i * 12, 6 + i * 8, 70, 66), 0, 25, i * 12); }, 400, {}, false),
      "none turned": stage((f) => { bars(f, 0, 0); for (let i = 0; i < 5; i++) pane(f, i, 4 + i * 12, 6 + i * 8, 70, 66); }),
    });
  },

  // Layers that blur or bend, each kind behind each other one, turned in 3D
  async seen_through() {
    const turn = (n, rotateX, rotateY, translateZ = 0, more = {}) => Object.assign(n, { transform3d: { type: "FIXED_ORDER", translateZ, rotateX, rotateY, rotateZ: 0 }, ...more });
    const bars = (p, x, y, w = 140, h = 120) => { for (let i = 0; i < w / 20; i++) rect(p, x + i * 20, y, 10, h, i % 2 ? solid(0.1, 0.5, 0.2) : solid(0.6, 0.1, 0.5)); };
    const stage = (make, perspective = 400, more = {}, preserve3d = true) => (x, y, p) => { const f = frame(p, x, y, 140, 120, solid(1, 0.95, 0.8), { clipsContent: false, ...more }); if (perspective !== null) f.scene3d = { perspective, preserve3d }; make(f); };
    const glass = (more) => [{ type: "GLASS", visible: true, lightIntensity: 0.9, lightAngle: 45, refraction: 0.8, depth: 14, dispersion: 0, radius: 3, splay: 0, ...more }];
    const HUES = [[1, 0.6, 0.6], [0.6, 1, 0.6], [0.6, 0.6, 1], [1, 1, 0.5], [0.5, 1, 1], [1, 0.6, 1]];
    const pane = (f, i, x, y, w, h, effects = [behind(5)], see = 0.35) => frame(f, x, y, w, h, solid(...HUES[i % 6], see), { cornerRadius: 10, effects });
    // The first behind, over all of its left half, the second before it all
    const two = (first, second, more = {}, third) => stage((f) => { bars(f, 0, 0); turn(pane(f, 0, 6, 12, 90, 84, first, 0.2), 0, 20, 0); turn(pane(f, 2, 30, 20, 100, 84, second, 0.2), 0, 20, 30, more); if (third) turn(pane(f, 1, 50, 40, 80, 60, third, 0.2), 0, 20, 60); });
    const across = { blurType: "PROGRESSIVE", startRadius: 0, startOffset: { x: 0, y: 0.5 }, endOffset: { x: 1, y: 0.5 } };
    await cells({
      "little over much": two([behind(16)], [behind(3)]),
      "much over little": two([behind(3)], [behind(16)]),
      "glass over much": two([behind(16)], glass()),
      "glass over little": two([behind(2)], glass({ radius: 10 })),
      "clear glass over some": two([behind(5)], glass({ radius: 0 })),
      "little over much glass": two(glass({ radius: 16 }), [behind(3)]),
      "much over little glass": two(glass({ radius: 2 }), [behind(16)]),
      "little over clear glass": two(glass({ radius: 0 }), [behind(2)]),
      "clear glass over glass": two(glass({ radius: 8 }), glass({ radius: 0 })),
      "glass over clear glass": two(glass({ radius: 0 }), glass({ radius: 8 })),
      "little, little, much": two([behind(16)], [behind(3)], {}, [behind(2)]),
      "blur, blur, glass": two([behind(10)], [behind(4)], {}, glass({ radius: 1 })),
      "blur, glass, blur": two([behind(12)], glass({ radius: 2 }), {}, [behind(2)]),
      "blur, glass, glass": two([behind(12)], glass({ radius: 2 }), {}, glass({ radius: 1 })),
      "glass, blur, glass": two(glass({ radius: 10 }), [behind(3)], {}, glass({ radius: 1 })),
      "over one that grows": two([behind(16, across)], [behind(2)]),
      "one that grows over it": two([behind(8)], [behind(16, across)]),
      "a layer blurred behind": two([{ type: "LAYER_BLUR", radius: 8, visible: true }], [behind(2)]),
      "a shadow behind": two([shadow({ radius: 10 }), behind(12)], [behind(2)]),
      "half there": two([behind(12)], [behind(2)], { opacity: 0.6 }),
    });
  },

  // Layers turned in three dimensions, blending with what's under them in
  // each way
  async turned_blends() {
    const modes = ["DARKEN", "MULTIPLY", "LINEAR_BURN", "COLOR_BURN", "LIGHTEN", "SCREEN", "LINEAR_DODGE", "COLOR_DODGE", "OVERLAY", "SOFT_LIGHT", "HARD_LIGHT", "DIFFERENCE", "EXCLUSION", "HUE", "SATURATION", "COLOR", "LUMINOSITY"];
    const turn = (n, rotateX, rotateY, more = {}) => Object.assign(n, { transform3d: { type: "FIXED_ORDER", translateZ: 0, rotateX, rotateY, rotateZ: 0 }, ...more });
    const grey = gradient("LINEAR", [stop(0, 0.1, 0.1, 0.1), stop(0.5, 0.2, 0.6, 0.9), stop(1, 0.95, 0.95, 0.95)], turned(90));
    const stage = (make, more = {}) => (x, y, p) => { const f = frame(p, x, y, 140, 120, gradient("LINEAR", RAINBOW), { clipsContent: false, ...more }); f.scene3d = { perspective: 400, preserve3d: true }; make(f); };
    const face = (f, more) => frame(f, 25, 20, 90, 80, grey, { cornerRadius: 12, ...more });
    await cells({
      ...Object.fromEntries(modes.map((mode) => [mode.toLowerCase(), stage((f) => turn(face(f), 20, 35, { blendMode: mode }))])),
      "half there": stage((f) => turn(face(f), 20, 35, { opacity: 0.5 })),
      "blending, half there": stage((f) => turn(face(f), 20, 35, { blendMode: "DIFFERENCE", opacity: 0.6 })),
      "blending in its scene": stage((f) => { turn(face(f), 0, 45); turn(face(f, { fills: solid(0.9, 0.7, 0.2) }), 0, -45, { blendMode: "MULTIPLY" }); }),
      "blending with the page": stage((f) => turn(face(f), 20, 35, { blendMode: "DIFFERENCE" }), { fills: [] }),
      "what's in it blends": stage((f) => { const g = turn(face(f), 20, 35); rect(g, 20, 20, 90, 30, solid(1, 0.5, 0.2), { blendMode: "MULTIPLY" }); }),
      "blurring what's behind": stage((f) => turn(face(f, { fills: solid(1, 1, 1, 0.3), effects: [behind(8)] }), 20, 35)),
      "glass": stage((f) => turn(face(f, { fills: solid(1, 1, 1, 0.1), effects: [{ type: "GLASS", visible: true, lightIntensity: 0.9, lightAngle: 45, refraction: 0.8, depth: 20, dispersion: 0.3, radius: 4, splay: 0 }] }), 20, 35)),
      "masked": stage((f) => { const g = turn(face(f, { fills: [] }), 20, 35); const m = oval(g, 5, 5, 70, 70, solid(0)); rect(g, 0, 0, 90, 40, solid(0.2, 0.7, 0.4)); m.isMask = true; }),
    });
  },

  // Patterns that start at the middle or the end of what they fill, across
  // and down, with tiles that don't fit it a whole number of times
  async aligned() {
    const p = figma.currentPage;
    const source = frame(p, 2000, 0, 24, 18, solid(1, 0.95, 0.85));
    oval(source, 2, 3, 9, 9, solid(0.9, 0.4, 0.2));
    rect(source, 14, 11, 8, 5, solid(0.2, 0.4, 0.9));
    group([source]);
    const paint = (more) => [{ type: "PATTERN", sourceNodeId: source.id, tileType: "RECTANGULAR", scalingFactor: 1, spacing: { x: 0, y: 0 }, horizontalAlignment: "CENTER", verticalAlignment: "CENTER", ...more }];
    const filled = (more, make = (x, y, p) => rect(p, x, y, 133, 115)) => (x, y, p) => make(x, y, p).setFillsAsync(paint(more));
    const rows = { tileType: "HORIZONTAL_HEXAGONAL" }, columns = { tileType: "VERTICAL_HEXAGONAL" }, apart = { spacing: { x: 0.4, y: 0.7 } }, end = { horizontalAlignment: "END", verticalAlignment: "END" };
    await cells({
      "in the middle": filled({}),
      "at the end": filled(end),
      "in the middle across": filled({ verticalAlignment: "START" }),
      "in the middle down": filled({ horizontalAlignment: "START" }),
      "at the end down": filled({ horizontalAlignment: "START", verticalAlignment: "END" }),
      "rows, in the middle": filled(rows),
      "rows, at the end": filled({ ...rows, ...end }),
      "rows apart, in the middle": filled({ ...rows, ...apart }),
      "rows apart, at the end": filled({ ...rows, ...apart, ...end }),
      "rows, small": filled({ ...rows, ...apart, scalingFactor: 0.37 }),
      "columns, in the middle": filled(columns),
      "columns, at the end": filled({ ...columns, ...end }),
      "columns apart, in the middle": filled({ ...columns, ...apart }),
      "columns apart, at the end": filled({ ...columns, ...apart, ...end }),
      "columns, small": filled({ ...columns, ...apart, scalingFactor: 0.37 }),
      "apart, in the middle": filled({ ...apart, scalingFactor: 1.3 }),
      "closer, in the middle": filled({ ...rows, spacing: { x: -0.2, y: -0.3 } }),
      "less than a tile": filled({ scalingFactor: 9 }),
      "less than a tile, at the end": filled({ ...columns, ...end, scalingFactor: 7 }),
      "in a circle": filled(rows, (x, y, p) => oval(p, x + 10, y, 115, 115)),
      "turned": async (x, y, p) => { const n = rect(p, x + 5, y + 5, 91, 77); await n.setFillsAsync(paint(columns)); n.rotation = -15; n.x = x + 35; },
      "on a stroke": (x, y, p) => rect(p, x + 15, y + 15, 103, 85, [], { strokeWeight: 24 }).setStrokesAsync(paint(rows)),
      "on a frame": async (x, y, p) => { const f = frame(p, x, y, 133, 115, [], { cornerRadius: 24, clipsContent: true }); await f.setFillsAsync(paint({ ...rows, ...apart })); },
      "in text": (x, y, p) => text(p, x, y, "Ag", 90, { style: "Black" }).setFillsAsync(paint({ ...columns, scalingFactor: 0.5 })),
      "half there over another": async (x, y, p) => { await rect(p, x, y, 133, 115).setFillsAsync([...paint({ scalingFactor: 1.5 }), ...paint({ ...rows, ...end, opacity: 0.5 })]); },
    });
  },

  // Each blend mode on one paint of a shape, which blends with the paints
  // under it alone, and on what's painted in more ways
  async paints() {
    const modes = ["DARKEN", "MULTIPLY", "LINEAR_BURN", "COLOR_BURN", "LIGHTEN", "SCREEN", "LINEAR_DODGE", "COLOR_DODGE", "OVERLAY", "SOFT_LIGHT", "HARD_LIGHT", "DIFFERENCE", "EXCLUSION", "HUE", "SATURATION", "COLOR", "LUMINOSITY"];
    const photo = await picture(400, 300);
    const greys = (more) => gradient("LINEAR", [stop(0, 0.1, 0.1, 0.1), stop(0.5, 0.2, 0.6, 0.9), stop(1, 0.95, 0.95, 0.95)], turned(90), more);
    const both = (blendMode, more) => [...gradient("LINEAR", RAINBOW), ...greys({ blendMode, ...more })];
    // A box, a stroke, text and an edge that's part of a pixel in each
    const all = (blendMode) => (x, y, p) => {
      rect(p, x, y, 140, 20, solid(0.3, 0.8, 0.5));
      rect(p, x, y + 10, 68, 50, both(blendMode));
      oval(p, x + 80, y + 8, 50, 50, both(blendMode, { opacity: 0.6 }));
      rect(p, x + 6, y + 72, 56, 38, solid(1), { strokes: both(blendMode), strokeWeight: 10, strokeAlign: "OUTSIDE", cornerRadius: 8 });
      text(p, x + 76, y + 64, "Ag", 44, { style: "Black", fills: both(blendMode) });
    };
    await cells({
      ...Object.fromEntries(modes.map((mode) => [mode.toLowerCase(), all(mode)])),
      "the lowest one, on nothing": (x, y, p) => { rect(p, x, y, 70, 120, solid(0.9, 0.7, 0.2)); rect(p, x + 20, y + 20, 100, 80, solid(0.2, 0.5, 0.9, 1, { blendMode: "MULTIPLY" })); },
      "over a see-through one": (x, y, p) => { rect(p, x, y, 70, 120, solid(0.9, 0.7, 0.2)); rect(p, x + 20, y + 20, 100, 80, [...solid(0.9, 0.2, 0.3, 0.4), ...solid(0.2, 0.5, 0.9, 0.8, { blendMode: "DIFFERENCE" })]); },
      "a photo by a color": (x, y, p) => rect(p, x, y, 140, 120, [...image(photo), ...solid(0.9, 0.2, 0.4, 1, { blendMode: "COLOR" })]),
      "a photo over a color": (x, y, p) => rect(p, x, y, 140, 120, [...solid(0.9, 0.6, 0.2), ...image(photo, "FILL", { blendMode: "HARD_LIGHT", opacity: 0.8 })], { cornerRadius: 30 }),
      "three in a row": (x, y, p) => rect(p, x, y, 140, 120, [...gradient("LINEAR", RAINBOW), ...solid(0.7, 0.9, 0.5, 1, { blendMode: "MULTIPLY" }), ...greys({ blendMode: "SCREEN" }), ...solid(0.2, 0.3, 0.9, 0.5, { blendMode: "OVERLAY" })]),
      "in a layer that blends": (x, y, p) => { rect(p, x, y, 140, 120, gradient("RADIAL", TWO)); rect(p, x + 15, y + 15, 110, 90, both("DIFFERENCE"), { blendMode: "MULTIPLY", opacity: 0.8 }); },
      "with a shadow and a blur": (x, y, p) => { rect(p, x + 5, y + 5, 60, 90, both("OVERLAY"), { effects: [shadow(), inner()] }); rect(p, x + 80, y + 15, 50, 80, both("COLOR_BURN"), { effects: [blur(5)] }); },
      "a frame's, under what's in it": (x, y, p) => { const f = frame(p, x, y, 140, 120, both("LUMINOSITY"), { clipsContent: true, cornerRadius: 24 }); rect(f, 60, 50, 100, 90, both("EXCLUSION")); },
    });
  },

  // Noise of each kind, in sizes, amounts and ways to blend, on what isn't
  // a box
  async noises() {
    const tint = gradient("LINEAR", [stop(0, 0.2, 0.4, 0.9), stop(1, 0.95, 0.6, 0.2)]);
    const photo = await picture(400, 300);
    const noise = (more = {}) => ({ type: "NOISE", visible: true, noiseType: "MONOTONE", noiseSize: 2, density: 0.5, color: { r: 0.1, g: 0.1, b: 0.2, a: 1 }, ...more });
    const two = (more) => noise({ noiseType: "DUOTONE", secondaryColor: { r: 1, g: 0.9, b: 0.2, a: 1 }, ...more });
    const many = (more) => noise({ noiseType: "MULTITONE", opacity: 0.6, ...more });
    const on = (effects, make = rect, more = {}, fills = tint) => (x, y, p) => make(p, x + 10, y + 10, 120, 100, fills, { effects: [].concat(effects), ...more });
    await cells({
      "one color": on(noise()),
      "two colors": on(two()),
      "many colors": on(many()),
      "one color, faint": on(noise({ color: { r: 1, g: 1, b: 1, a: 0.3 } })),
      "two, one half there": on(two({ secondaryColor: { r: 1, g: 0.9, b: 0.2, a: 0.4 } })),
      "sparse": on(noise({ density: 0.1 })),
      "dense": on(noise({ density: 1 })),
      "two, sparse": on(two({ density: 0.15 })),
      "two, dense": on(two({ density: 1 })),
      "many, dense": on(many({ density: 1, opacity: 1 })),
      "small": on(noise({ noiseSize: 0.5 })),
      "large": on(noise({ noiseSize: 9 })),
      "two, large": on(two({ noiseSize: 9 })),
      "many, large": on(many({ noiseSize: 9 })),
      "wider than tall": on(two({ noiseSize: 9, noiseSizeVector: { x: 9, y: 2 } })),
      "in a layer that multiplies": (x, y, p) => { rect(p, x, y, 70, 120, solid(0.9, 0.7, 0.2)); on(noise({ color: { r: 0.9, g: 0.4, b: 0.3, a: 1 } }), rect, { blendMode: "MULTIPLY" })(x, y, p); },
      "with a clear color": on(two({ color: { r: 0, g: 0, b: 0, a: 0 } })),
      "taller than wide": on(many({ noiseSize: 1, noiseSizeVector: { x: 1, y: 7 } })),
      "turned": (x, y, p) => { const n = rect(p, x + 35, y + 40, 90, 70, tint, { effects: [two({ noiseSize: 4 })] }); n.rotation = 25; },
      "on text": (x, y, p) => text(p, x, y + 10, "Ag", 90, { style: "Black", fills: tint, effects: [many()] }),
      "on a line": (x, y, p) => oval(p, x + 20, y + 10, 100, 100, [], { strokes: solid(0.9, 0.3, 0.3), strokeWeight: 16, effects: [noise({ color: { r: 1, g: 1, b: 1, a: 0.8 } })] }),
      "on a photo": on(two({ color: { r: 0, g: 0, b: 0, a: 0.5 } }), oval, {}, image(photo)),
      "see-through under it": (x, y, p) => { rect(p, x, y, 140, 50, solid(0)); on(many(), rect, { cornerRadius: 20 }, solid(0.9, 0.5, 0.2, 0.4))(x, y, p); },
      "two of them, and a shadow": on([noise({ noiseSize: 6, color: { r: 1, g: 1, b: 1, a: 0.6 } }), many({ noiseSize: 1 }), shadow(), inner()], rect, { cornerRadius: 24 }),
      "over what's in a frame": (x, y, p) => { const f = frame(p, x + 10, y + 10, 120, 100, solid(1), { clipsContent: true, cornerRadius: 16, effects: [noise(), blur(2)], opacity: 0.8 }); oval(f, 40, 30, 100, 100, solid(0.9, 0.3, 0.5)); },
    });
  },

  // Letters of other fonts, thin and heavy, in the shapes a font has besides
  // its first, and trimmed and hung past their box
  async letters() {
    const load = (family, style, variationSettings) => figma.loadFontAsync({ family, style, ...(variationSettings && { variationSettings }) });
    for (const [family, style] of [["Roboto", "Regular"], ["Playfair Display", "Regular"], ["Playfair Display", "Black Italic"], ["Lobster", "Regular"], ["JetBrains Mono", "Regular"], ["Noto Sans JP", "Regular"], ["Bungee Shade", "Regular"], ["Rubik", "Bold"], ["Rubik", "Regular"], ["EB Garamond", "Regular"]]) await load(family, style);
    const say = (characters, size, family, style = "Regular", more = {}, w = 140) => (x, y, p) => { const n = text(p, x, y, characters, size); n.fontName = { family, style }; Object.assign(n, { textAutoResize: "HEIGHT", ...more }); n.resize(w, n.height); return n; };
    const some = "Hamburg & fjord, 0123456789";
    const trimmed = (family, size, more) => (x, y, p) => { const f = frame(p, x, y + 10, 100, 40, solid(0.9, 0.8, 0.3), { layoutMode: "HORIZONTAL", primaryAxisSizingMode: "AUTO", counterAxisSizingMode: "AUTO" }); const n = text(f, 0, 0, "Agj", size); n.fontName = { family, style: "Regular" }; Object.assign(n, { leadingTrim: "CAP_HEIGHT", ...more }); };
    await cells({
      "a plain one": say(some, 18, "Roboto"),
      "with thin lines": say(some, 18, "Playfair Display"),
      "heavy and leaning": say(some, 20, "Playfair Display", "Black Italic", { fills: gradient("LINEAR", RAINBOW) }),
      "joined up": say(some, 22, "Lobster"),
      "of one width": say("let x = [1, 2];\nx != y => ok", 13, "JetBrains Mono"),
      "in Japanese, small": say("東京は夜の七時、雨が降っている。明日も同じ", 9, "Noto Sans JP"),
      "in Japanese, stroked": say("雨夜", 60, "Noto Sans JP", "Regular", { strokes: solid(0.9, 0.2, 0.2), strokeWeight: 2, strokeAlign: "OUTSIDE", fills: solid(1) }),
      "many corners": say("SHADE", 34, "Bungee Shade"),
      "tiny, thin lines": (x, y, p) => { for (let i = 0; i < 7; i++) say(LOREM, 3 + i * 1.1, "EB Garamond")(x, y + i * 16, p); },
      "small capitals": (x, y, p) => { say("Small Caps of It", 17, "EB Garamond", "Regular", { textCase: "SMALL_CAPS" })(x, y, p); say("ALL Small Caps", 17, "EB Garamond", "Regular", { textCase: "SMALL_CAPS_FORCED" })(x, y + 50, p); },
      "trimmed": trimmed("Playfair Display", 40),
      "trimmed, in two lines": trimmed("Rubik", 24, { characters: "One\nTwo", fontName: { family: "Rubik", style: "Bold" } }),
      "marks hung past its box": (x, y, p) => { rect(p, x + 20, y, 110, 120, solid(1)); say("“Quoted, and quite long” – so it goes", 16, "EB Garamond", "Regular", { hangingPunctuation: true }, 110)(x + 20, y, p); },
      "a list hung past its box": (x, y, p) => { rect(p, x + 30, y, 100, 120, solid(1)); const n = say("One\nTwo of them\nThree", 14, "Rubik", "Bold", { hangingList: true }, 100)(x + 30, y, p); n.setRangeListOptions(0, n.characters.length, { type: "ORDERED" }); },
      "dashed": say("Ag", 90, "Playfair Display", "Black Italic", { fills: [], strokes: solid(0.1, 0.3, 0.8), strokeWeight: 2, dashPattern: [5, 3] }),
      "thick lines round corners": say("SW", 70, "Rubik", "Bold", { fills: solid(1, 0.8, 0.2), strokes: solid(0.1), strokeWeight: 9, strokeAlign: "OUTSIDE", strokeJoin: "ROUND" }),
      "lines meeting to a point": say("AW", 70, "Playfair Display", "Black Italic", { fills: solid(1, 0.8, 0.2), strokes: solid(0.1), strokeWeight: 7, strokeAlign: "CENTER", strokeJoin: "MITER" }),
      "shadows and blur": say("Soft", 60, "Lobster", "Regular", { effects: [shadow({ radius: 3, offset: { x: 3, y: 4 } }), inner({ radius: 2, offset: { x: 0, y: 2 } })] }),
      "glowing": (x, y, p) => { rect(p, x, y, 140, 120, solid(0.05)); say("Neon", 50, "Lobster", "Regular", { fills: solid(1, 0.6, 0.9), effects: [shadow({ offset: { x: 0, y: 0 }, radius: 16, color: { r: 1, g: 0.1, b: 0.7, a: 1 } }), shadow({ offset: { x: 0, y: 0 }, radius: 4, color: { r: 1, g: 0.4, b: 0.8, a: 1 } })] })(x + 8, y + 25, p); },
      "even lines": say(LOREM.slice(0, 90), 12, "Roboto", "Regular", { textWrapStyle: "BALANCE" }),
    });
  },

  // What strokes are painted with, on shapes that aren't boxes, and on which
  // side of them they are
  async outlines() {
    const page = figma.currentPage;
    const photo = await picture(400, 300), small = await picture(24, 18);
    const source = frame(page, 2000, 0, 12, 12, solid(1, 0.9, 0.7));
    oval(source, 2, 2, 6, 6, solid(0.9, 0.3, 0.2));
    rect(source, 7, 7, 4, 4, solid(0.2, 0.4, 0.9));
    group([source]);
    const pattern = [{ type: "PATTERN", sourceNodeId: source.id, tileType: "RECTANGULAR", scalingFactor: 1, spacing: { x: 0, y: 0 }, horizontalAlignment: "START" }];
    const pale = solid(0.85, 0.9, 1), blue = solid(0.15, 0.3, 0.7);
    const curve = (strokes, more) => (x, y, p) => vector(p, x + 15, y + 15, "M 0 85 C 10 -50 60 -20 55 50 C 50 120 105 90 110 5", [], { strokes, strokeWeight: 16, strokeCap: "ROUND", ...more });
    const ring = (strokes, more) => (x, y, p) => oval(p, x + 25, y + 15, 90, 90, pale, { strokes, strokeWeight: 12, ...more });
    const pointed = (strokes, more) => (x, y, p) => star(p, x + 20, y + 10, 100, 100, pale, { strokes, strokeWeight: 8, ...more });
    const letters = (strokes, more) => (x, y, p) => text(p, x + 8, y, "Ag", 90, { style: "Black", fills: pale, strokes, strokeWeight: 6, ...more });
    const holed = (more) => (x, y, p) => vector(p, x + 20, y + 15, "M 0 0 L 100 0 L 100 90 L 0 90 Z M 30 25 L 70 25 L 70 65 L 30 65 Z", pale, { strokes: blue, strokeWeight: 8, ...more }, "EVENODD");
    const patterned = (make) => (x, y, p) => make(x, y, p).setStrokesAsync(pattern);
    const inside = { strokeAlign: "INSIDE" }, outside = { strokeAlign: "OUTSIDE" };
    const both = (how, more) => (x, y, p) => Object.assign(figma[how]([rect(p, x + 15, y + 15, 70, 60), oval(p, x + 50, y + 35, 75, 65)], p), { fills: pale, strokes: solid(0.1, 0.4, 0.9, 0.6), strokeWeight: 10, ...more });
    await cells({
      "a gradient along a curve": curve(gradient("LINEAR", RAINBOW, turned(30))),
      "angular on text": letters(gradient("ANGULAR", RAINBOW), outside),
      "radial round a star": pointed(gradient("RADIAL", RAINBOW), outside),
      "diamond inside a ring": ring(gradient("DIAMOND", RAINBOW), inside),
      "an image along a curve": curve(image(photo)),
      "an image round text": letters(image(photo)),
      "a tiled image outside": ring(image(small, "TILE", { scalingFactor: 0.5 }), outside),
      "a pattern along a curve": patterned(curve([], { strokeWeight: 24 })),
      "a pattern inside": patterned(ring([], { ...inside, strokeWeight: 20 })),
      "a pattern outside, dashed": patterned((x, y, p) => rect(p, x + 25, y + 25, 90, 70, pale, { strokes: blue, strokeWeight: 14, dashPattern: [24, 8], ...outside })),
      "a pattern round text": patterned(letters([], outside)),
      "three over each other": ring([...solid(0.1), ...gradient("LINEAR", [stop(0, 1, 0.2, 0.2), stop(1, 1, 0.2, 0.2, 0)]), ...solid(0.3, 0.9, 0.6, 0.7, { blendMode: "SCREEN" })], { strokeWeight: 20 }),
      "blending with its fill": (x, y, p) => { for (let i = 0; i < 7; i++) rect(p, x + i * 20, y, 10, 120, solid(0.9, 0.7, 0.2)); pointed(solid(0.2, 0.5, 0.9, 1, { blendMode: "MULTIPLY" }), { fills: solid(0.9, 0.4, 0.5), strokeWeight: 14 })(x, y, p); },
      "fading over its fill": ring(gradient("LINEAR", [stop(0, 0.9, 0.1, 0.3), stop(1, 0.9, 0.1, 0.3, 0)]), { fills: solid(0.2, 0.7, 0.5), strokeWeight: 24 }),
      "half there inside a star": pointed(solid(0.1, 0.2, 0.6, 0.5), { ...inside, strokeWeight: 14 }),
      "outside a hole": holed(outside),
      "inside a hole": holed(inside),
      "outside a union": both("union", outside),
      "inside what's left": both("subtract", inside),
      "outside itself crossed": (x, y, p) => vector(p, x + 15, y + 5, "M 55 0 L 88 105 L 0 38 L 110 38 L 22 105 Z", pale, { strokes: solid(0.1, 0.4, 0.9, 0.6), strokeWeight: 8, strokeJoin: "ROUND", ...outside }),
      "wider than its corners": (x, y, p) => rect(p, x + 15, y + 15, 110, 90, pale, { strokes: gradient("LINEAR", TWO, turned(45)), strokeWeight: 22, topLeftRadius: 0, topRightRadius: 12, bottomRightRadius: 30, bottomLeftRadius: 45, ...inside }),
      "sharp, sharper": (x, y, p) => [1.5, 4, 16].forEach((strokeMiterLimit, i) => vector(p, x + 10 + i * 45, y + 45, "M 0 65 L 14 0 L 28 65", [], { strokes: blue, strokeWeight: 8, strokeMiterLimit })),
      "a frame's over what's in it": (x, y, p) => { const f = frame(p, x + 10, y + 10, 120, 100, solid(1), { strokes: gradient("LINEAR", RAINBOW).map((paint) => ({ ...paint, opacity: 0.6 })), strokeWeight: 12, cornerRadius: 20, clipsContent: true, ...inside }); oval(f, -20, -20, 80, 80, solid(0.2, 0.2, 0.3)); rect(f, 60, 55, 60, 45, solid(0.2, 0.2, 0.3)); },
      "on lines": (x, y, p) => [gradient("LINEAR", RAINBOW), gradient("RADIAL", RAINBOW), gradient("ANGULAR", RAINBOW), image(photo)].forEach((strokes, i) => line(p, x + 10, y + 25 + i * 26, 120, 14, { strokes })),
      "wider than long": (x, y, p) => { line(p, x + 20, y + 90, 14, 70, { strokes: gradient("LINEAR", RAINBOW) }); vector(p, x + 90, y + 50, "M 0 0 L 6 10 L 14 6", [], { strokes: gradient("LINEAR", TWO), strokeWeight: 50 }); },
    });
  },

  // Strokes with gaps, ends, sides of their own and widths that change, and
  // paint that's squeezed or placed by what it fills
  async dashes() {
    const photo = await picture(400, 300);
    const source = frame(figma.currentPage, 2000, 0, 17, 17, solid(1, 0.9, 0.7));
    oval(source, 2, 2, 9, 9, solid(0.9, 0.3, 0.2));
    rect(source, 11, 11, 4, 4, solid(0.2, 0.4, 0.9));
    const pattern = (horizontalAlignment) => [{ type: "PATTERN", sourceNodeId: source.id, tileType: "RECTANGULAR", scalingFactor: 1, spacing: { x: 0, y: 0 }, horizontalAlignment }];
    const squeezed = image(photo, "CROP", { imageTransform: [[1, 0, 0], [0, 1, 0]] });
    const ink = solid(0.15, 0.3, 0.7), pale = solid(0.85, 0.9, 1);
    const box = (more) => (x, y, p) => rect(p, x + 20, y + 20, 100, 80, pale, { strokes: ink, strokeWeight: 8, dashPattern: [14, 8], ...more });
    const sides = (weights, more) => (x, y, p) => { const n = box({ dashPattern: [], strokeAlign: "INSIDE", ...more })(x, y, p); ["Top", "Right", "Bottom", "Left"].forEach((side, i) => { n[`stroke${side}Weight`] = weights[i]; }); return n; };
    const wave = (p, x, y, more) => vector(p, x + 15, y, "M 0 20 C 25 -15 45 45 70 20 C 85 5 95 5 108 18", [], { strokes: ink, strokeWeight: 3, ...more });
    const waves = (list) => (x, y, p) => list.forEach((more, i) => wave(p, x, y + 5 + (i * 112) / list.length, more));
    const ends = ["ARROW_LINES", "ARROW_EQUILATERAL", "TRIANGLE_FILLED", "CIRCLE_FILLED", "DIAMOND_FILLED"];
    await cells({
      "square ends": box({ strokeCap: "SQUARE", strokeWeight: 6 }),
      "round ends, rounded": box({ strokeCap: "ROUND", strokeWeight: 6, cornerRadius: 28 }),
      "round smooth corners": box({ cornerRadius: 36, cornerSmoothing: 1, strokeWeight: 5, dashPattern: [6, 4] }),
      "inside": box({ strokeAlign: "INSIDE", cornerRadius: 16 }),
      "outside": box({ strokeAlign: "OUTSIDE", cornerRadius: 16 }),
      "sides, dashed": sides([2, 6, 12, 4], { dashPattern: [10, 5] }),
      "sides, rounded": sides([2, 6, 14, 0], { cornerRadius: 26 }),
      "sides, outside and rounded": sides([12, 3, 6, 9], { cornerRadius: 20, strokeAlign: "OUTSIDE", strokes: solid(0.15, 0.3, 0.7, 0.5) }),
      "sides, smooth": sides([10, 2, 10, 2], { cornerRadius: 34, cornerSmoothing: 1, strokeAlign: "CENTER" }),
      "one side alone": sides([0, 0, 8, 0], { cornerRadius: 20, strokes: gradient("LINEAR", RAINBOW) }),
      "round a star": (x, y, p) => star(p, x + 20, y + 10, 100, 100, pale, { strokes: ink, strokeWeight: 4, dashPattern: [8, 5], strokeCap: "ROUND" }),
      "round part of a donut": (x, y, p) => oval(p, x + 20, y + 10, 100, 100, pale, { arcData: { startingAngle: -2, endingAngle: 2.4, innerRadius: 0.5 }, strokes: ink, strokeWeight: 4, dashPattern: [0.01, 7], strokeCap: "ROUND" }),
      "round text": (x, y, p) => text(p, x + 8, y, "Ag", 90, { style: "Black", fills: pale, strokes: ink, strokeWeight: 3, dashPattern: [5, 3] }),
      "of three lengths, and too long": (x, y, p) => { box({ dashPattern: [20, 4, 2], strokeWeight: 4 })(x, y, p); rect(p, x + 45, y + 40, 50, 40, solid(1), { strokes: ink, strokeWeight: 4, dashPattern: [150, 20] }); },
      "arrows on curves": waves(ends.map((strokeCap) => ({ strokeCap }))),
      "arrows, dashed": waves(ends.map((strokeCap) => ({ strokeCap, dashPattern: [7, 4] }))),
      "arrows, wide and half there": waves(["ARROW_LINES", "TRIANGLE_FILLED", "DIAMOND_FILLED"].map((strokeCap) => ({ strokeCap, strokeWeight: 7, opacity: 0.5, strokes: gradient("LINEAR", RAINBOW) }))),
      "ends unlike each other": async (x, y, p) => {
        const pairs = [["NONE", "ARROW_LINES"], ["CIRCLE_FILLED", "ARROW_EQUILATERAL"], ["ROUND", "TRIANGLE_FILLED"], ["DIAMOND_FILLED", "SQUARE"]];
        for (const [i, [from, to]] of pairs.entries()) {
          const n = put(p, figma.createVector(), x + 15, y + 12 + i * 27);
          await n.setVectorNetworkAsync({ vertices: [{ x: 0, y: 14, strokeCap: from }, { x: 50, y: 0, strokeJoin: "ROUND", cornerRadius: 8 }, { x: 108, y: 10, strokeCap: to }], segments: [{ start: 0, end: 1 }, { start: 1, end: 2 }] });
          Object.assign(n, { fills: [], strokes: ink, strokeWeight: 3 });
        }
      },
      "widths that change": waves(["WEDGE", "TAPER", "QUARTER_TAPER", "EYE", "MIRRORED_TAPER"].map((widthProfile) => ({ strokeWeight: 14, strokeCap: "ROUND", variableWidthStrokeProperties: { widthProfile } }))),
      "widths of their own": waves([{ strokeWeight: 24, strokes: gradient("LINEAR", RAINBOW), variableWidthStrokeProperties: { widthProfile: "CUSTOM", variableWidthPoints: [{ position: 0, width: 0.1 }, { position: 0.3, width: 1 }, { position: 0.6, width: 0.2 }, { position: 1, width: 0.7 }] } }, { strokeWeight: 18, opacity: 0.5, effects: [shadow({ radius: 4 })], variableWidthStrokeProperties: { widthProfile: "EYE" } }]),
      "drawn by hand": (x, y, p) => { box({ dashPattern: [], strokeWeight: 3, complexStrokeProperties: { type: "DYNAMIC", frequency: 4, wiggle: 6, smoothen: 0.5 } })(x, y, p); },
      "photos squeezed across": (x, y, p) => [60, 30, 12, 5].reduce((at, w) => (rect(p, at, y + 5, w, 110, squeezed), at + w + 10), x + 5),
      "photos squeezed down": (x, y, p) => [55, 25, 10, 4].reduce((at, h) => (rect(p, x + 5, at, 130, h, squeezed), at + h + 8), y + 3),
      "patterns in the middle and at the end": async (x, y, p) => {
        await star(p, x + 5, y + 5, 70, 70, []).setFillsAsync(pattern("CENTER"));
        await oval(p, x + 80, y + 5, 50, 70, [], { strokeWeight: 14 }).setStrokesAsync(pattern("END"));
        await text(p, x + 5, y + 75, "Agy", 40, { style: "Black" }).setFillsAsync(pattern("END"));
      },
    });
  },

  // Shapes cut from others, with holes, corners and colors of their own
  async shapes() {
    const blue = solid(0.25, 0.45, 0.95), pale = solid(1, 0.9, 0.5), dark = solid(0.15, 0.15, 0.25);
    const arc = (startingAngle, endingAngle, innerRadius, more) => (x, y, p) => oval(p, x + 15, y + 5, 110, 110, blue, { arcData: { startingAngle, endingAngle, innerRadius }, ...more });
    const net = (network, more) => async (x, y, p) => { const n = put(p, figma.createVector(), x + 15, y + 10); await n.setVectorNetworkAsync(network); Object.assign(n, { x: x + 15, y: y + 10, ...more }); };
    const joined = (how, nodes, more) => (x, y, p) => Object.assign(figma[how](nodes(p, x, y), p), { fills: blue, ...more });
    const two = (p, x, y) => [rect(p, x + 15, y + 10, 75, 65), oval(p, x + 50, y + 40, 75, 70)];
    const squares = (list, windingRule = "NONZERO", more = {}) => (x, y, p) => vector(p, x + 20, y + 10, list.map(([a, w, back]) => (back ? `M ${a} ${a} L ${a} ${a + w} L ${a + w} ${a + w} L ${a + w} ${a} Z` : `M ${a} ${a} L ${a + w} ${a} L ${a + w} ${a + w} L ${a} ${a + w} Z`)).join(" "), blue, more, windingRule);
    const points = (list) => list.map(([x, y, cornerRadius = 0]) => ({ x, y, cornerRadius }));
    const loop = (list) => list.map((start, i) => ({ start, end: list[(i + 1) % list.length] }));
    await cells({
      "a slice, rounded": arc(-0.4, 1.4, 0, { cornerRadius: 12 }),
      "part of a donut, rounded": arc(-1, 3.2, 0.55, { cornerRadius: 14 }),
      "a thin ring, part of it": arc(-1.57, 2.9, 0.92, { cornerRadius: 10, fills: gradient("ANGULAR", RAINBOW) }),
      "stroked outside": arc(0.3, 4.5, 0.5, { cornerRadius: 6, fills: pale, strokes: dark, strokeWeight: 5, strokeAlign: "OUTSIDE" }),
      "all but a sliver": arc(0, 6.2, 0.3),
      "corners of their own": net({ vertices: points([[0, 0, 30], [110, 0], [80, 50, 12], [110, 100, 40], [0, 100, 5]]), segments: loop([0, 1, 2, 3, 4]), regions: [{ windingRule: "NONZERO", loops: [[0, 1, 2, 3, 4]] }] }, { fills: blue, strokes: dark, strokeWeight: 4 }),
      "colors of their own": net({ vertices: points([[0, 0], [110, 0], [110, 100], [0, 100]]), segments: [...loop([0, 1, 2, 3]), { start: 0, end: 2 }], regions: [{ windingRule: "NONZERO", loops: [[0, 1, 4]], fills: gradient("LINEAR", RAINBOW) }, { windingRule: "NONZERO", loops: [[4, 2, 3]], fills: solid(0.2, 0.6, 0.4, 0.5) }] }, { strokes: dark, strokeWeight: 3 }),
      "branches": net({ vertices: points([[55, 50], [0, 0], [110, 5], [20, 100], [90, 95]]), segments: [1, 2, 3, 4].map((end) => ({ start: 0, end })) }, { fills: [], strokes: solid(0.25, 0.45, 0.95, 0.6), strokeWeight: 16, strokeCap: "ROUND", strokeJoin: "ROUND" }),
      "a union, rounded": joined("union", two, { cornerRadius: 14, strokes: dark, strokeWeight: 3 }),
      "one in another": (x, y, p) => { const inner = figma.subtract([oval(p, x + 15, y + 10, 100, 100), oval(p, x + 35, y + 30, 60, 60)], p); Object.assign(figma.union([inner, rect(p, x + 5, y + 50, 130, 20)], p), { fills: gradient("LINEAR", RAINBOW) }); },
      "three that exclude": joined("exclude", (p, x, y) => [oval(p, x + 10, y + 5, 70, 70), oval(p, x + 60, y + 5, 70, 70), oval(p, x + 35, y + 45, 70, 70)]),
      "text cut out": joined("subtract", (p, x, y) => [rect(p, x + 5, y + 20, 130, 80, solid(0.5), { cornerRadius: 16 }), text(p, x + 15, y + 22, "Cut", 60, { style: "Black" })], { effects: [shadow(), inner()] }),
      "strokes joined": joined("union", (p, x, y) => [oval(p, x + 20, y + 20, 60, 60, [], { strokes: dark, strokeWeight: 10 }), oval(p, x + 60, y + 40, 60, 60, [], { strokes: dark, strokeWeight: 10 })], { opacity: 0.6 }),
      "a union that blends": (x, y, p) => { rect(p, x, y, 140, 60, solid(0.9, 0.5, 0.2)); joined("union", two, { blendMode: "MULTIPLY", fills: solid(0.3, 0.7, 0.9) })(x, y, p); },
      "holes in holes": squares([[0, 100], [12, 76], [24, 52], [36, 28]], "EVENODD"),
      "one way round": squares([[0, 100], [25, 50]]),
      "the other way round": squares([[0, 100], [25, 50, true]], "NONZERO", { effects: [shadow({ offset: { x: 6, y: 6 }, radius: 3 })] }),
      "holes inside": squares([[0, 100], [25, 50]], "EVENODD", { fills: pale, effects: [inner({ offset: { x: 5, y: 5 }, radius: 4 })] }),
      "a triangle, all corner": (x, y, p) => { const n = put(p, figma.createPolygon(), x + 15, y + 5, 110, 110); Object.assign(n, { fills: blue, cornerRadius: 24, strokes: dark, strokeWeight: 6, strokeAlign: "INSIDE" }); },
      "sixty points": (x, y, p) => star(p, x + 10, y, 120, 120, blue, { pointCount: 60, innerRadius: 0.8, cornerRadius: 1 }),
      "text made a shape": (x, y, p) => { figma.flatten([text(p, x + 5, y + 10, "Ag8", 70, { style: "Bold" })], p).fills = gradient("RADIAL", RAINBOW); },
      "side by side, turned": (x, y, p) => { for (let i = 0; i < 6; i++) { const a = (i * Math.PI) / 3 + 0.2, b = a + Math.PI / 3; vector(p, x + 70 + 55 * Math.min(0, Math.cos(a), Math.cos(b)), y + 60 + 55 * Math.min(0, Math.sin(a), Math.sin(b)), `M 0 0 L ${55 * Math.cos(a)} ${55 * Math.sin(a)} L ${55 * Math.cos(b)} ${55 * Math.sin(b)} Z`, solid(0.2, 0.3, 0.6)); } },
      "slivers": (x, y, p) => { for (let i = 0; i < 12; i++) vector(p, x + 5 + i * 11, y + 5, `M 0 0 L ${0.2 + i * 0.4} 0 L ${i * 0.8} 110 Z`, solid(0)); },
      "of one line": (x, y, p) => { for (let i = 0; i < 6; i++) vector(p, x + 10, y + 10 + i * 18, `M 0 0 C 40 ${i * 6} 80 ${-i * 6} 120 0`, solid(0.2, 0.5, 0.4), { strokes: dark, strokeWeight: 0.5 }); },
    });
  },

  // Masks of each kind in those of another, with effects of their own, and of
  // what blends and blurs
  async masked() {
    const page = figma.currentPage, photo = await picture(400, 300);
    const source = frame(page, 2000, 0, 14, 14, []);
    oval(source, 2, 2, 10, 10, solid(0));
    group([source]);
    const stripes = (p, x, y) => Array.from({ length: 7 }, (_, i) => rect(p, x + i * 20, y, 20, 120, solid(0.9 - i * 0.12, 0.3 + i * 0.08, 0.3 + i * 0.1)));
    const bars = (p, x, y) => { for (let i = 0; i < 7; i++) rect(p, x + i * 20, y, 10, 120, i % 2 ? solid(0.1, 0.5, 0.2) : solid(0.6, 0.1, 0.5)); };
    const circle = (p, x, y, more) => oval(p, x + 20, y + 10, 100, 100, solid(0), more);
    const fading = (p, x, y) => rect(p, x, y, 140, 120, gradient("LINEAR", [stop(0, 0, 0, 0, 0), stop(1, 0, 0, 0)]));
    const lit = (p, x, y) => rect(p, x, y, 140, 120, gradient("LINEAR", [stop(0, 0, 0, 0), stop(1, 1, 1, 1)], turned(90)));
    const by = (make, type) => (x, y, p) => mask(make(p, x, y), stripes(p, x, y), p, type);
    const within = (outer, outerType, make, type) => (x, y, p) => mask(outer(p, x, y), [by(make, type)(x, y, p)], p, outerType);
    const having = (more, make = circle, type) => (x, y, p) => { bars(p, x, y); return Object.assign(by(make, type)(x, y, p), more); };
    await cells({
      "fading in lit": within(lit, "LUMINANCE", fading, "ALPHA"),
      "lit in an outline": within(circle, "VECTOR", lit, "LUMINANCE"),
      "an outline in fading": within(fading, "ALPHA", circle, "VECTOR"),
      "lit in lit": within(lit, "LUMINANCE", (p, x, y) => rect(p, x, y, 140, 120, gradient("RADIAL", [stop(0, 1, 1, 1), stop(1, 0, 0, 0)])), "LUMINANCE"),
      "by one with a shadow": by((p, x, y) => rect(p, x + 25, y + 15, 80, 70, solid(0), { effects: [shadow({ offset: { x: 12, y: 16 }, radius: 6 })] }), "ALPHA"),
      "lit, with a shadow inside": by((p, x, y) => circle(p, x, y, { fills: solid(1), effects: [inner({ offset: { x: 10, y: 10 }, radius: 14, color: { r: 0, g: 0, b: 0, a: 1 } })] }), "LUMINANCE"),
      "by a stroke": by((p, x, y) => circle(p, x, y, { fills: [], strokes: solid(0, 0, 0, 0.7), strokeWeight: 24, strokeAlign: "INSIDE" }), "ALPHA"),
      "by the outline of a stroke": by((p, x, y) => circle(p, x, y, { fills: [], strokes: solid(0, 0, 0, 0.7), strokeWeight: 24, strokeAlign: "INSIDE" }), "VECTOR"),
      "by one that's half there": by((p, x, y) => circle(p, x, y, { opacity: 0.4 }), "ALPHA"),
      "by the outline of one that's half there": by((p, x, y) => circle(p, x, y, { opacity: 0.4 }), "VECTOR"),
      "by a frame": by((p, x, y) => { const f = frame(p, x + 10, y + 10, 100, 90, solid(0, 0, 0, 0.3), { cornerRadius: 20, clipsContent: true }); oval(f, 40, 30, 80, 80, solid(0)); return f; }, "ALPHA"),
      "by a pattern": async (x, y, p) => { const m = rect(p, x, y, 140, 120); await m.setFillsAsync([{ type: "PATTERN", sourceNodeId: source.id, tileType: "RECTANGULAR", scalingFactor: 1, spacing: { x: 0.2, y: 0.2 }, horizontalAlignment: "START" }]); mask(m, stripes(p, x, y), p, "ALPHA"); },
      "by colors, lit": by((p, x, y) => group([[1, 0, 0], [0, 1, 0], [0, 0, 1], [1, 1, 0]].map((color, i) => rect(p, x + i * 35, y, 35, 120, solid(...color))), p), "LUMINANCE"),
      "lit and see-through": by((p, x, y) => group([rect(p, x, y, 70, 120, solid(1, 1, 1, 0.5)), rect(p, x + 70, y, 70, 120, solid(0.5, 0.5, 0.5, 0.8))], p), "LUMINANCE"),
      "by one that blends": having({}, (p, x, y) => circle(p, x, y, { fills: solid(0.5), blendMode: "MULTIPLY" }), "ALPHA"),
      "a group of it with a shadow": having({ effects: [shadow({ offset: { x: 8, y: 8 }, radius: 4 })] }, fading, "ALPHA"),
      "a group of it, blurred": having({ effects: [blur(6)] }),
      "a group of it, blending": having({ blendMode: "MULTIPLY", opacity: 0.8 }, fading, "ALPHA"),
      "two in a row": (x, y, p) => { const g = group([rect(p, x, y, 140, 80, solid(0)), ...stripes(p, x, y), circle(p, x, y), rect(p, x, y + 30, 140, 90, solid(0.1, 0.1, 0.3))], p); g.children[0].isMask = true; g.children[8].isMask = true; },
      "one that's hidden": by((p, x, y) => circle(p, x, y, { visible: false })),
      "one with nothing in it": by((p, x, y) => circle(p, x, y, { fills: [] })),
      "blurring what's behind": (x, y, p) => { bars(p, x, y); mask(circle(p, x, y), [rect(p, x, y, 140, 120, solid(1, 1, 1, 0.3), { effects: [behind(10, { blurType: "PROGRESSIVE", startRadius: 0, startOffset: { x: 0.5, y: 0 }, endOffset: { x: 0.5, y: 1 } })] })], p); },
      "blended in it, fading": (x, y, p) => { bars(p, x, y); mask(fading(p, x, y), [rect(p, x, y, 140, 120, image(photo), { blendMode: "HARD_LIGHT" })], p, "ALPHA"); },
      "in a frame that's turned": (x, y, p) => { const f = frame(p, x + 20, y + 35, 100, 75, solid(1), { clipsContent: true, cornerRadius: 24, rotation: 15 }); mask(oval(f, 20, -10, 90, 90, solid(0)), [rect(f, 0, 0, 100, 75, image(photo))], f); },
      "text by a gradient, lit": (x, y, p) => mask(lit(p, x, y), [text(p, x + 2, y + 15, "Lit", 80, { style: "Black" })], p, "LUMINANCE"),
    });
  },

  // Effects on what isn't plain, together and in groups that clip and blend
  async mixed() {
    const photo = await picture(400, 300);
    const bars = (p, x, y) => { for (let i = 0; i < 7; i++) rect(p, x + i * 20, y, 10, 120, i % 2 ? solid(0.1, 0.5, 0.2) : solid(0.6, 0.1, 0.5)); };
    const over = (make) => (x, y, p) => { bars(p, x, y); return make(x, y, p); };
    const slow = (radius, startRadius, from, to) => ({ blurType: "PROGRESSIVE", radius, startRadius, startOffset: { x: from[0], y: from[1] }, endOffset: { x: to[0], y: to[1] } });
    const pane = (effects, more) => (x, y, p) => rect(p, x + 20, y + 20, 100, 80, solid(1, 1, 1, 0.4), { cornerRadius: 16, effects, ...more });
    const box = (effects, more) => (x, y, p) => rect(p, x + 25, y + 20, 90, 75, solid(1), { effects, ...more });
    const round = (effects, more) => (x, y, p) => oval(p, x + 30, y + 20, 80, 75, solid(1), { effects, ...more });
    const down = { offset: { x: 5, y: 7 }, radius: 4 }, red = { r: 0.8, g: 0.1, b: 0.2, a: 0.7 }, black = { r: 0, g: 0, b: 0, a: 0.7 };
    const dot = (p, x, y) => oval(p, x + 45, y + 35, 60, 60, solid(0.9, 0.4, 0.2), { effects: [shadow(down)] });
    await cells({
      "blurred, and what's behind": over(pane([blur(4), behind(12)], { fills: solid(0.9, 0.6, 0.2, 0.5) })),
      "both of them fading": over(pane([blur(14, slow(14, 0, [0, 0], [1, 0])), behind(20, slow(20, 0, [0.5, 1], [0.5, 0]))], { fills: solid(0.9, 0.6, 0.2, 0.5) })),
      "all but noise": over(pane([shadow({ ...down, color: black }), inner({ color: { r: 1, g: 1, b: 1, a: 1 } }), behind(8), blur(2)], { strokes: solid(0.1, 0.2, 0.8), strokeWeight: 3 })),
      "one blurring another": over((x, y, p) => { pane([behind(8)])(x - 10, y - 10, p); pane([behind(8)], { fills: solid(0.2, 0.4, 1, 0.3) })(x + 15, y + 15, p); }),
      "blurring behind, half there in all": over((x, y, p) => { group([pane([behind(10)])(x, y, p)], p, { opacity: 0.5 }); }),
      "blurring behind, in one that blends": over((x, y, p) => { group([pane([behind(10)])(x, y, p)], p, { blendMode: "MULTIPLY" }); }),
      "blurring behind, blurred with it": over((x, y, p) => { group([dot(p, x - 20, y), pane([behind(10)])(x + 10, y, p)], p, { effects: [blur(3)] }); }),
      "blurring behind, clipped": (x, y, p) => { const f = frame(p, x + 10, y + 10, 120, 100, solid(1), { clipsContent: true, cornerRadius: 28 }); bars(f, 0, 0); rect(f, 40, -10, 100, 90, solid(1, 1, 1, 0.3), { effects: [behind(14)] }); },
      "a group that blends, clipped": (x, y, p) => { const f = frame(p, x + 10, y + 10, 120, 100, gradient("LINEAR", TWO), { clipsContent: true, cornerRadius: 28 }); group([dot(f, 20, 10), rect(f, -10, 40, 80, 80, solid(0.3, 0.8, 0.5), { effects: [inner(down)] })], f, { blendMode: "OVERLAY", opacity: 0.8 }); },
      "a photo blurred, clipped": (x, y, p) => { const f = frame(p, x + 10, y + 10, 120, 100, solid(1), { clipsContent: true, cornerRadius: 28, effects: [shadow()] }); rect(f, 0, 0, 120, 100, image(photo), { effects: [blur(8)] }); text(f, 14, 40, "Photo", 28, { style: "Bold", fills: solid(1) }); },
      "effects in effects": (x, y, p) => { const f = frame(p, x + 20, y + 15, 100, 80, [], { effects: [shadow({ ...down, color: red }), inner({ ...down, color: { r: 0, g: 0, b: 1, a: 0.8 } })] }); rect(f, 0, 0, 50, 45, solid(1), { effects: [shadow(down)] }); oval(f, 40, 25, 55, 55, solid(1), { effects: [inner(down)] }); },
      "spread round a circle": round([shadow({ ...down, spread: 10 })]),
      "spread into a circle": round([inner({ ...down, spread: 10 }), shadow({ ...down, spread: -12, offset: { x: 0, y: 18 }, color: black })]),
      "spread round corners": box([shadow({ ...down, spread: 9 })], { topLeftRadius: 0, topRightRadius: 6, bottomRightRadius: 20, bottomLeftRadius: 40 }),
      "spread round smooth ones": box([shadow({ offset: { x: 0, y: 0 }, radius: 0, spread: 10 }), inner({ offset: { x: 0, y: 0 }, radius: 0, spread: 8 })], { cornerRadius: 32, cornerSmoothing: 1 }),
      "spread round a frame": (x, y, p) => { const f = frame(p, x + 25, y + 20, 80, 70, solid(1), { clipsContent: false, cornerRadius: 10, strokes: solid(0.2), strokeWeight: 6, strokeAlign: "OUTSIDE", effects: [shadow({ ...down, spread: 8 })] }); oval(f, 55, 45, 40, 40, solid(0.9, 0.4, 0.2)); },
      "inside a stroke": round([inner({ ...down, color: black })], { fills: [], strokes: solid(0.9, 0.7, 0.2), strokeWeight: 18 }),
      "inside a line of text": (x, y, p) => text(p, x + 8, y, "Ag", 90, { style: "Black", fills: [], strokes: solid(0.9, 0.7, 0.2), strokeWeight: 8, effects: [inner({ offset: { x: 2, y: 3 }, radius: 1, color: black }), shadow(down)] }),
      "of dashes and arrows": (x, y, p) => { box([shadow({ ...down, color: black })], { fills: [], strokes: solid(0.2, 0.4, 0.9), strokeWeight: 6, dashPattern: [14, 8] })(x, y - 15, p); line(p, x + 20, y + 105, 100, 4, { strokeCap: "ARROW_LINES", effects: [shadow({ ...down, color: black })] }); },
      "of a stroke that fades": round([shadow({ ...down, color: black, showShadowBehindNode: true })], { fills: [], strokes: gradient("LINEAR", [stop(0, 0.2, 0.4, 0.9), stop(1, 0.2, 0.4, 0.9, 0)]), strokeWeight: 16 }),
      "two inside that blend": box([inner({ offset: { x: 10, y: 10 }, color: { r: 1, g: 0.8, b: 0, a: 0.9 }, blendMode: "OVERLAY" }), inner({ offset: { x: -10, y: -10 }, color: { r: 0, g: 0, b: 0.6, a: 0.9 }, blendMode: "COLOR_BURN" })], { fills: gradient("LINEAR", RAINBOW), cornerRadius: 12 }),
      "behind text you see through": over((x, y, p) => { [true, false].forEach((showShadowBehindNode, i) => text(p, x + 5, y + i * 56, "Glow", 52, { style: "Black", fills: solid(0.2, 0.4, 0.9, 0.3), effects: [shadow({ ...down, color: black, showShadowBehindNode })] })); }),
      "hidden ones, and none": (x, y, p) => { box([shadow({ visible: false, color: red }), blur(10, { visible: false }), inner({ color: { r: 0, g: 0, b: 0, a: 0 } })])(x, y, p); },
      "wide of a small one": (x, y, p) => { rect(p, x + 60, y + 50, 14, 10, solid(0.2, 0.2, 0.9), { effects: [shadow({ radius: 50, spread: 20, offset: { x: 0, y: 0 }, color: { r: 0.2, g: 0.2, b: 0.9, a: 1 } })] }); },
      "blurred nearly away": (x, y, p) => { group([rect(p, x + 60, y + 10, 4, 100, solid(0)), oval(p, x + 20, y + 40, 40, 40, solid(0.8, 0, 0))], p, { effects: [blur(40)] }); },
    });
  },

  // Text of several styles, in lists and paragraphs, filled, stroked and on
  // paths
  async writing() {
    const page = figma.currentPage, photo = await picture(400, 300);
    const source = frame(page, 2000, 0, 8, 8, solid(1, 0.6, 0.2));
    oval(source, 1, 1, 5, 5, solid(0.2, 0.3, 0.8));
    group([source]);
    const inter = (style) => ({ family: "Inter", style }), blue = solid(0.2, 0.35, 0.95);
    const wrapped = (characters, size, more, w = 140) => (x, y, p) => { const n = text(p, x, y, characters, size, { textAutoResize: "HEIGHT", ...more }); n.resize(w, n.height); return n; };
    const big = (more, characters = "Ag") => (x, y, p) => text(p, x + 8, y, characters, 90, { style: "Black", ...more });
    const list = (type, more) => (x, y, p) => { const n = wrapped("First of them\nOne that goes on to a second line\nWithin\nDeeper\nLast", 11, more)(x, y, p); n.setRangeListOptions(0, n.characters.length, { type }); const at = n.characters.indexOf("Within"); n.setRangeIndentation(at, at + 6, 2); n.setRangeIndentation(at + 7, at + 13, 3); return n; };
    const underlined = (more) => ({ style: "Medium", textDecoration: "UNDERLINE", ...more });
    const along = (make, at, more) => (x, y, p) => { const n = figma.createTextPath(make(x, y, p), ...at); n.fontName = inter("Medium"); n.fontSize = 13; n.characters = "Text that goes along with a line as it turns and turns"; Object.assign(n, { fills: solid(0.1), strokes: [], ...more }); };
    await cells({
      "styles in one": (x, y, p) => { const n = wrapped("Thin, bold, small and LARGE, leaning and light", 16)(x, y, p); [[0, 4, "Thin"], [6, 10, "Bold"], [29, 36, "Italic"], [41, 46, "Black"]].forEach(([from, to, style]) => n.setRangeFontName(from, to, inter(style))); n.setRangeFontSize(12, 17, 9); n.setRangeFontSize(22, 27, 34); n.setRangeLetterSpacing(29, 36, { unit: "PIXELS", value: 3 }); },
      "paints in one": (x, y, p) => { const n = text(p, x, y + 5, "Color\nPhoto\nFaint", 32, { style: "Black" }); n.setRangeFills(0, 5, gradient("LINEAR", RAINBOW)); n.setRangeFills(6, 11, image(photo)); n.setRangeFills(12, 17, solid(0.9, 0.1, 0.3, 0.4)); },
      "filled with a pattern": (x, y, p) => big()(x, y, p).setFillsAsync([{ type: "PATTERN", sourceNodeId: source.id, tileType: "RECTANGULAR", scalingFactor: 1, spacing: { x: 0, y: 0 }, horizontalAlignment: "START" }]),
      "three fills and a stroke": big({ fills: [...blue, ...gradient("LINEAR", [stop(0, 1, 0.3, 0.5, 0), stop(1, 1, 0.3, 0.5)], turned(90)), ...image(photo, "FILL", { opacity: 0.4, blendMode: "SCREEN" })], strokes: solid(0.1), strokeWeight: 3, strokeAlign: "OUTSIDE" }),
      "stroked inside, half there": big({ fills: solid(1, 0.8, 0.3), strokes: solid(0.1, 0.2, 0.7, 0.5), strokeWeight: 6, strokeAlign: "INSIDE" }),
      "numbered": list("ORDERED"),
      "bullets, far apart": list("UNORDERED", { listSpacing: 5, lineHeight: { unit: "PIXELS", value: 13 } }),
      "bullets on the right": list("UNORDERED", { textAlignHorizontal: "RIGHT", fills: gradient("LINEAR", RAINBOW) }),
      "cases": (x, y, p) => ["UPPER", "LOWER", "TITLE"].forEach((textCase, i) => text(p, x, y + i * 23, "The First OF Many", 15, { textCase })),
      "paragraphs": wrapped("One paragraph that wraps round.\nAnother of them, set in.\nA third", 11, { paragraphSpacing: 9, paragraphIndent: 14, lineHeight: { unit: "PERCENT", value: 130 } }),
      "lines over each other": wrapped("Lines set close", 38, { style: "Black", lineHeight: { unit: "PERCENT", value: 65 }, fills: solid(0.2, 0.35, 0.95, 0.5) }),
      "underlines": (x, y, p) => [{ textDecorationStyle: "DOTTED" }, { textDecorationThickness: { unit: "PIXELS", value: 4 }, textDecorationColor: { value: solid(1, 0.5, 0.2)[0] } }, { textDecorationOffset: { unit: "PIXELS", value: 6 } }, { textDecorationSkipInk: false, textDecorationThickness: { unit: "PIXELS", value: 2 } }, { textDecorationStyle: "WAVY", textDecorationColor: { value: solid(0.9, 0.1, 0.1)[0] } }].forEach((more, i) => { const n = text(p, x, y + i * 24, "Going by jetty", 16, underlined({})); Object.assign(n, more); }),
      "a line under all of it": (x, y, p) => { const n = text(p, x, y + 20, "Big and small", 14, underlined({ fills: gradient("LINEAR", RAINBOW) })); n.setRangeFontSize(0, 3, 34); n.setRangeTextDecoration(4, 7, "STRIKETHROUGH"); n.setRangeFills(8, 13, solid(0.1, 0.6, 0.3)); },
      "in the middle of its box": (x, y, p) => { const n = text(p, x, y, "Set in the\nmiddle of it", 16, { textAutoResize: "NONE", textAlignVertical: "CENTER", textAlignHorizontal: "CENTER" }); n.resize(140, 120); },
      "more than its box holds": (x, y, p) => { const n = text(p, x, y + 60, LOREM, 12, { textAutoResize: "NONE", textAlignVertical: "BOTTOM" }); n.resize(120, 30); },
      "cut short, in styles": (x, y, p) => { const n = wrapped(LOREM, 15, { textTruncation: "ENDING", maxLines: 3 })(x, y, p); n.setRangeFills(0, 40, blue); n.setRangeFills(40, 80, solid(0.9, 0.1, 0.3)); n.setRangeFontName(30, 70, inter("Bold")); },
      "tiny": (x, y, p) => { for (let i = 0; i < 7; i++) wrapped(LOREM, 1.5 + i * 0.6)(x, y + i * 16, p); },
      "one letter, cut off": (x, y, p) => { const f = frame(p, x, y, 140, 120, solid(1), { clipsContent: true }); text(f, -60, -170, "g", 340, { fills: gradient("LINEAR", TWO, turned(90)) }); },
      "trimmed to its letters": (x, y, p) => { const f = frame(p, x, y + 30, 100, 40, blue, { layoutMode: "HORIZONTAL", primaryAxisSizingMode: "AUTO", counterAxisSizingMode: "AUTO", paddingLeft: 12, paddingRight: 12, paddingTop: 12, paddingBottom: 12, cornerRadius: 8 }); text(f, 0, 0, "Button", 24, { style: "Semi Bold", leadingTrim: "CAP_HEIGHT", fills: solid(1) }); },
      "apart, turned, half there": (x, y, p) => { text(p, x + 5, y + 70, "S P A C E", 20, { style: "Bold", letterSpacing: { unit: "PERCENT", value: -30 }, opacity: 0.5 }).rotation = 33; },
      "along a curve": along((x, y, p) => vector(p, x + 5, y + 30, "M 0 40 C 40 -40 80 100 130 10", []), [0, 0]),
      "round a circle": along((x, y, p) => oval(p, x + 25, y + 15, 90, 90), [0, 0], { fills: gradient("LINEAR", RAINBOW), effects: [shadow({ radius: 2, offset: { x: 2, y: 3 } })] }),
      "stroked on dark": (x, y, p) => { rect(p, x, y, 140, 120, solid(0.08, 0.08, 0.12)); [0.25, 0.5, 1, 2].forEach((strokeWeight, i) => text(p, x + 8, y + 2 + i * 28, "Outlined", 24, { style: "Bold", fills: [], strokes: solid(1), strokeWeight })); },
      "justified": wrapped("Set to both sides, with extraordinarily long words between", 13, { textAlignHorizontal: "JUSTIFIED" }, 120),
      "links and marks": (x, y, p) => { const n = wrapped("A link, ¹²³ ½ ⅓ → ⌘ ™ and “quotes”, — ✓ ● ■", 15)(x, y, p); n.setRangeHyperlink(2, 6, { type: "URL", value: "https://example.com" }); n.setRangeTextDecoration(2, 6, "UNDERLINE"); },
    });
  },

  // Emoji, which are pictures in text, and writing that Inter hasn't, which
  // Figma takes another font for
  async emoji() {
    const photo = await picture(400, 300);
    const many = "🎨🚀😀🌍";
    const one = (more, size = 34, characters = many) => (x, y, p) => { const n = text(p, x, y + 10, characters, size, more); if (size > 20) n.lineHeight = { unit: "PERCENT", value: 110 }; return n; };
    const two = "🎨🚀\n😀🌍";
    const lay = (n, a, b, c, d, x, y) => { n.relativeTransform = [[a, c, x], [b, d, y]]; return n; };
    const words = (characters, size, more, w = 140) => (x, y, p) => { const n = text(p, x, y, characters, size, { textAutoResize: "HEIGHT", ...more }); n.resize(w, n.height); return n; };
    await cells({
      "large": one({}, 48, two),
      "of each size": (x, y, p) => { let at = y; for (const size of [6, 8, 10, 12, 14, 16, 20, 24]) { text(p, x, at, `${many} ${size}`, size); at += size * 1.25; } },
      "in a sentence": words("Ship it 🚀 before the weekend 🎉 if you can 🙏 or after", 15),
      "half there": one({ opacity: 0.4 }, 48, two),
      "in a faint fill": one({ fills: solid(0.1, 0.2, 0.9, 0.4) }, 40, "A🎨B\n🚀😀"),
      "in a gradient": one({ fills: gradient("LINEAR", RAINBOW), style: "Bold" }, 40, "A🎨B\n🚀😀"),
      "stroked": one({ strokes: solid(0.9, 0.1, 0.4), strokeWeight: 2, fills: solid(1, 0.9, 0.4) }, 40, "A🎨B\n🚀😀"),
      "with a shadow": one({ effects: [shadow({ offset: { x: 5, y: 6 }, radius: 3 })] }, 44, two),
      "blurred": one({ effects: [blur(4)] }, 44, two),
      "turned": (x, y, p) => { const n = one({}, 40, two)(x, y, p); n.rotation = 20; n.x = x + 5; n.y = y + 45; },
      "mirrored": (x, y, p) => lay(one({}, 44, two)(x, y, p), -1, 0, 0, 1, x + 125, y + 10),
      "blending": (x, y, p) => { rect(p, x, y, 140, 120, gradient("LINEAR", RAINBOW)); one({ blendMode: "MULTIPLY" }, 44, two)(x + 10, y, p); },
      "masked": (x, y, p) => mask(oval(p, x + 10, y + 10, 100, 100, solid(0)), [one({}, 48, two)(x, y, p)], p),
      "masking": (x, y, p) => mask(one({}, 48, two)(x, y, p), [rect(p, x, y, 140, 120, image(photo))], p, "ALPHA"),
      "of several parts": words("👩‍👩‍👧‍👦 👍🏽 👍🏿 🇵🇱 🇯🇵 1️⃣ ❤️ ❤ ☺️ 🏳️‍🌈 👨🏻‍💻", 26),
      "struck out, in a list": (x, y, p) => { const n = words("Paint 🎨\nShip 🚀\nRest 😀 at last, all of us", 13, { textDecoration: "STRIKETHROUGH" })(x, y, p); n.setRangeListOptions(0, n.characters.length, { type: "ORDERED" }); },
      "cut short": words("🎨🚀😀🌍🎉🙏🎨🚀😀🌍🎉🙏🎨🚀😀🌍🎉🙏", 22, { textTruncation: "ENDING", maxLines: 2 }, 120),
      "right to left": words("שלום עולם, זה טקסט", 20),
      "right to left, joined": words("مرحبا بالعالم، هذا نص", 20, { textDecoration: "UNDERLINE" }),
      "both ways": words("Press שמור to save, or مرحبا 42 to go", 16),
      "in Japanese and Korean": words("東京で会いましょう 안녕하세요", 20, { fills: gradient("LINEAR", TWO) }),
      "in Hindi and Thai": words("नमस्ते दुनिया สวัสดีชาวโลก", 20),
      "in Greek and Cyrillic": words("Καλημέρα κόσμε Привет, мир", 20, { style: "Bold" }),
    });
  },

  // Images with more than one of what they can have
  async pictures() {
    const photo = await picture(800, 600, "jpeg"), wide = await picture(1200, 200), small = await picture(24, 18), clear = await picture(300, 200, "png", 0.6), dots = await picture(3, 2), sliver = await picture(1500, 5);
    const full = (fills, more) => (x, y, p) => rect(p, x, y, 140, 120, fills, more);
    const under = (make) => (x, y, p) => { rect(p, x, y + 45, 140, 30, solid(0.1)); return make(x, y, p); };
    const by = (degrees, zoom) => { const a = (degrees * Math.PI) / 180, c = Math.cos(a) * zoom, s = Math.sin(a) * zoom; return [[c, s, 0.5 - 0.5 * c - 0.5 * s], [-s, c, 0.5 + 0.5 * s - 0.5 * c]]; };
    const all = { exposure: 0.3, contrast: 0.4, saturation: 0.5, temperature: -0.5, tint: 0.4, highlights: -0.5, shadows: 0.6 };
    const lay = (n, a, b, c, d, x, y) => { n.relativeTransform = [[a, c, x], [b, d, y]]; return n; };
    await cells({
      "cropped, turned and tuned": full(image(photo, "CROP", { imageTransform: by(20, 0.5), filters: all, opacity: 0.8 })),
      "cropped past its edges": under(full(image(photo, "CROP", { imageTransform: by(0, 1.6) }))),
      "turned past its edges": under(full(image(photo, "CROP", { imageTransform: by(30, 1.2) }))),
      "cropped to a corner": full(image(photo, "CROP", { imageTransform: [[0.02, 0, 0.55], [0, 0.02, 0.55]] })),
      "all of the filters": full(image(photo, "FILL", { filters: all })),
      "each as far as it goes": (x, y, p) => ["exposure", "contrast", "saturation", "temperature", "tint", "highlights", "shadows"].forEach((name, i) => [-1, 1].forEach((value, j) => rect(p, x + i * 20, y + j * 60, 19, 58, image(photo, "FILL", { filters: { [name]: value } })))),
      "tiled small, turned": full(image(small, "TILE", { scalingFactor: 0.37, rotation: 180 })),
      "tiled, turned and tuned": full(image(small, "TILE", { scalingFactor: 1.3, rotation: 270, filters: { saturation: -0.7, exposure: 0.3 } })),
      "tiled in a ring, see-through": under((x, y, p) => oval(p, x + 10, y, 120, 120, image(clear, "TILE", { scalingFactor: 0.15, opacity: 0.6 }), { arcData: { startingAngle: 0, endingAngle: 5, innerRadius: 0.4 } })),
      "fitted, turned": under(full(image(wide, "FIT", { rotation: 90 }))),
      "fitted, turned the other way": under(full(image(photo, "FIT", { rotation: 270 }), { cornerRadius: 20 })),
      "three over each other": full([...image(photo), ...image(wide, "FIT", { opacity: 0.7 }), ...image(small, "TILE", { scalingFactor: 1, blendMode: "MULTIPLY" })]),
      "blending with a gradient": full([...gradient("LINEAR", RAINBOW), ...image(photo, "FILL", { blendMode: "LUMINOSITY" })]),
      "blending with what's under": (x, y, p) => { rect(p, x, y, 140, 120, gradient("RADIAL", RAINBOW)); rect(p, x + 15, y + 15, 110, 90, image(clear), { blendMode: "DIFFERENCE", opacity: 0.8 }); },
      "see-through and tuned": under(full(image(clear, "FILL", { filters: { exposure: 0.6, saturation: -0.5, contrast: 0.4 } }))),
      "see-through, with a shadow": (x, y, p) => rect(p, x + 15, y + 10, 100, 85, image(clear, "FIT"), { effects: [shadow({ offset: { x: 8, y: 10 }, radius: 4 }), inner({ radius: 6, color: { r: 0, g: 0, b: 0, a: 0.9 } })] }),
      "in a star, stroked": (x, y, p) => star(p, x + 10, y, 120, 120, image(photo), { strokes: image(small, "TILE"), strokeWeight: 8, cornerRadius: 6 }),
      "mirrored and turned": (x, y, p) => lay(rect(p, x, y, 110, 70, image(photo)), -0.94, 0.342, 0.342, 0.94, x + 108, y + 8),
      "leaning": (x, y, p) => lay(rect(p, x, y, 95, 90, image(photo), { cornerRadius: 14 }), 1, 0, 0.5, 0.866, x, y + 15),
      "tiled, leaning": (x, y, p) => lay(rect(p, x, y, 95, 90, image(small, "TILE", { scalingFactor: 1.4 })), 1, 0, -0.5, 0.866, x + 45, y + 15),
      "a few pixels": full(image(dots)),
      "a few pixels, tiled": full(image(dots, "TILE", { scalingFactor: 6 })),
      "a sliver": (x, y, p) => { rect(p, x, y, 140, 20, image(sliver)); rect(p, x, y + 30, 140, 40, image(sliver, "FIT")); rect(p, x, y + 80, 140, 30, image(sliver, "TILE", { scalingFactor: 0.8 })); },
      "at a fraction, turned a little": (x, y, p) => { const n = rect(p, x, y, 120.4, 90.7, image(photo), { rotation: 2 }); n.x = x + 5.3; n.y = y + 10.6; },
      "blurred, in a frame": (x, y, p) => { const f = frame(p, x, y, 140, 120, image(photo, "FILL", { filters: { exposure: -0.4 } }), { cornerRadius: 20, clipsContent: true }); rect(f, 20, 60, 100, 45, solid(1, 1, 1, 0.2), { cornerRadius: 12, effects: [behind(14)], strokes: solid(1, 1, 1, 0.5), strokeWeight: 1, strokeAlign: "INSIDE" }); },
    });
  },

  // What's leaning, mirrored, turned or scaled, with all that has a direction
  // or a size of its own
  async skewed() {
    const photo = await picture(400, 300);
    const lay = (n, [a, b, c, d], x, y) => { n.relativeTransform = [[a, c, x], [b, d, y]]; return n; };
    const spun = (degrees) => { const a = (degrees * Math.PI) / 180; return [Math.cos(a), Math.sin(a), -Math.sin(a), Math.cos(a)]; };
    const leaning = [1, 0, 0.5, 0.866], mirrored = [-1, 0, 0, 1], upside = [1, 0, 0, -1];
    const bars = (p, x, y) => { for (let i = 0; i < 7; i++) rect(p, x + i * 20, y, 10, 120, i % 2 ? solid(0.1, 0.5, 0.2) : solid(0.6, 0.1, 0.5)); };
    const box = (more, w = 80, h = 80) => (p) => rect(p, 0, 0, w, h, solid(0.95, 0.8, 0.3), { topLeftRadius: 24, ...more });
    const lean = (make) => (x, y, p) => lay(make(p), leaning, x + 5, y + 20);
    const flip = (make) => (x, y, p) => lay(make(p), mirrored, x + 105, y + 15);
    const over = (make) => (x, y, p) => { bars(p, x, y); return make(x, y, p); };
    const off = { offset: { x: 10, y: 14 }, radius: 4, color: { r: 0.1, g: 0, b: 0.4, a: 0.7 } };
    const across = { blurType: "PROGRESSIVE", radius: 16, startRadius: 0, startOffset: { x: 0, y: 0.5 }, endOffset: { x: 1, y: 0.5 } };
    const glass = { type: "GLASS", visible: true, lightIntensity: 0.9, lightAngle: 45, refraction: 0.8, depth: 20, dispersion: 0.3, radius: 4, splay: 0 };
    const words = (more) => (p) => text(p, 0, 0, "Lean", 48, { style: "Bold", fills: gradient("LINEAR", RAINBOW), ...more });
    const filled = (f) => { oval(f, -20, -20, 70, 70, solid(0.9, 0.3, 0.3)); rect(f, 40, 45, 60, 50, gradient("LINEAR")); return f; };
    await cells({
      "leaning, with a gradient": lean(box({ fills: gradient("LINEAR", RAINBOW), strokes: solid(0.1), strokeWeight: 10 })),
      "leaning, dashed": lean(box({ strokes: gradient("ANGULAR", RAINBOW), strokeWeight: 6, dashPattern: [10, 6], strokeAlign: "OUTSIDE" })),
      "leaning, with a shadow": lean(box({ effects: [shadow({ ...off, spread: 6 })] })),
      "leaning, with one inside": lean(box({ effects: [inner(off)] })),
      "leaning, blurred": lean(box({ effects: [blur(8)] })),
      "leaning, blurred across": lean(box({ effects: [blur(16, across)] })),
      "leaning, blurring behind": over(lean(box({ fills: solid(1, 1, 1, 0.3), effects: [behind(16, across)] }))),
      "leaning glass": over(lean(box({ fills: solid(1, 1, 1, 0.1), effects: [glass] }))),
      "leaning text": lean(words({ effects: [shadow({ offset: { x: 3, y: 4 }, radius: 1 })] })),
      "leaning, clipping": lean((p) => filled(frame(p, 0, 0, 80, 80, solid(1), { clipsContent: true, cornerRadius: 24, strokes: solid(0.2), strokeWeight: 3 }))),
      "leaning mask": (x, y, p) => mask(lay(rect(p, 0, 0, 80, 80, solid(0), { cornerRadius: 20 }), leaning, x + 5, y + 20), [rect(p, x, y, 140, 120, image(photo))], p),
      "mirrored, with a shadow": flip(box({ effects: [shadow({ ...off, spread: 4 })] })),
      "mirrored, with one inside": flip(box({ effects: [inner(off)] })),
      "mirrored, blurred across": flip(box({ effects: [blur(16, across)] })),
      "mirrored, blurring behind": over(flip(box({ fills: solid(1, 1, 1, 0.3), effects: [behind(16, across)] }))),
      "mirrored glass": over(flip(box({ fills: solid(1, 1, 1, 0.1), effects: [glass] }))),
      "mirrored, dashed": flip(box({ strokes: solid(0.1, 0.3, 0.8), strokeWeight: 5, dashPattern: [18, 5, 3, 5], strokeCap: "ROUND" })),
      "turned, with both shadows": (x, y, p) => lay(box({ effects: [shadow(off), inner(off)] })(p), spun(90), x + 105, y + 15),
      "upside down in a turned one": (x, y, p) => { const f = lay(frame(p, 0, 0, 100, 80, solid(0.85), { clipsContent: true, effects: [shadow(off)] }), spun(20), x + 30, y + 5); lay(words({ fontSize: 30 })(f), upside, 10, 45); lay(box({ effects: [shadow(off)] }, 30, 30)(f), mirrored, 85, 40); },
      "leaning in leaning": (x, y, p) => { const f = lay(frame(p, 0, 0, 80, 90, solid(0.85), { clipsContent: false }), leaning, x, y + 10); lay(box({ effects: [shadow({ ...off, radius: 8 })] }, 50, 50)(f), [0.866, -0.5, 0, 1], 20, 35); },
      "leaning, a group half there": (x, y, p) => { group([lay(box({})(p), leaning, x + 5, y + 20), lay(box({ fills: solid(0.2, 0.4, 0.9) }, 60, 60)(p), mirrored, x + 130, y + 50)], p, { opacity: 0.5, effects: [shadow(off)] }); },
      "made small": (x, y, p) => { for (let i = 0; i < 6; i++) { const c = card(p, x + 5 + (i % 2) * 70, y + 2 + Math.floor(i / 2) * 40, 200, 120, i); c.rescale(0.3 / (1 + i * 0.4)); } },
      "made large": (x, y, p) => { const f = frame(p, x, y, 14, 12, solid(1), { clipsContent: true }); rect(f, 2, 2, 7, 6, gradient("LINEAR", RAINBOW), { cornerRadius: 1.5, strokes: solid(0.1), strokeWeight: 0.4, effects: [shadow({ offset: { x: 1, y: 1 }, radius: 0.8 })] }); text(f, 3, 4.5, "Hi", 3, { style: "Bold", fills: solid(1) }); f.rescale(10); },
      "turned a hair": (x, y, p) => { for (let i = 0; i < 5; i++) lay(rect(p, 0, 0, 120, 14, solid(0.2, 0.3, 0.6), { strokes: solid(1, 0.6, 0.2), strokeWeight: 1, strokeAlign: "INSIDE" }), spun((i - 2) * 0.15), x + 10, y + 5 + i * 23); },
      "all but flat": (x, y, p) => { for (let i = 0; i < 4; i++) { const a = 1.2 + i * 0.1; lay(box({ strokes: solid(0.1), strokeWeight: 4 }, 60, 60)(p), [1, 0, Math.sin(a), Math.cos(a)], x + 5, y + 8 + i * 28); } },
    });
  },

  // What designs are put together from: components and their instances, auto
  // layout, slots, repeats and parts of an app
  async layouts() {
    const page = figma.currentPage;
    const blue = solid(0.2, 0.4, 0.95), white = solid(1), soft = { offset: { x: 0, y: 2 }, radius: 6 };
    const flow = (p, x, y, more = {}) => frame(p, x, y, 140, 50, white, { layoutMode: "HORIZONTAL", primaryAxisSizingMode: "AUTO", counterAxisSizingMode: "AUTO", itemSpacing: 6, paddingLeft: 8, paddingRight: 8, paddingTop: 8, paddingBottom: 8, cornerRadius: 10, ...more });
    const faces = (f, count = 4) => { for (let i = 0; i < count; i++) oval(f, 0, 0, 38, 38, solid(0.95 - i * 0.2, 0.4 + i * 0.1, 0.3 + i * 0.18), { strokes: white, strokeWeight: 3, strokeAlign: "INSIDE", effects: [shadow(soft)] }); return f; };
    const kept = frame(page, 2000, 0, 600, 200, [], { clipsContent: false });
    group([kept]);
    const button = put(kept, figma.createComponent(), 0, 0, 120, 40);
    Object.assign(button, { name: "Button", fills: blue, cornerRadius: 10, layoutMode: "HORIZONTAL", primaryAxisSizingMode: "AUTO", counterAxisSizingMode: "AUTO", itemSpacing: 6, paddingLeft: 12, paddingRight: 12, paddingTop: 9, paddingBottom: 9, effects: [shadow(soft), inner({ offset: { x: 0, y: 1 }, radius: 0, color: { r: 1, g: 1, b: 1, a: 0.4 } })] });
    oval(button, 0, 0, 16, 16, white);
    text(button, 0, 0, "Label", 13, { style: "Medium", fills: white });
    const copy = (p, x, y) => { const n = button.createInstance(); p.appendChild(n); n.x = x; n.y = y; return n; };
    const radial = (count, offset) => ({ type: "REPEAT", repeatType: "RADIAL", count, unitType: "PIXELS", offset });
    const linear = (axis, count, offset) => ({ type: "REPEAT", repeatType: "LINEAR", axis, count, unitType: "PIXELS", offset });
    const repeat = (p, nodes, modifiers) => figma.transformGroup(nodes, p, p.children.length, modifiers);
    await cells({
      "each over the last": (x, y, p) => faces(flow(p, x, y + 30, { itemSpacing: -12 })),
      "the first on top": (x, y, p) => faces(flow(p, x, y + 30, { itemSpacing: -12, itemReverseZIndex: true })),
      "wrapped": (x, y, p) => { const f = flow(p, x, y, { layoutWrap: "WRAP", primaryAxisSizingMode: "FIXED", counterAxisSpacing: 5 }); f.resize(140, 40); f.counterAxisSizingMode = "AUTO"; ["Red", "Orange", "Yellow", "Green", "Blue"].forEach((name, i) => { const tag = flow(f, 0, 0, { fills: solid(0.9 - i * 0.18, 0.5, 0.2 + i * 0.18, 0.3), paddingTop: 3, paddingBottom: 3, cornerRadius: 99 }); text(tag, 0, 0, name, 11); }); },
      "a grid": (x, y, p) => { const f = frame(p, x, y, 140, 120, white, { layoutMode: "GRID", cornerRadius: 10 }); Object.assign(f, { gridRowCount: 3, gridColumnCount: 3, gridRowGap: 5, gridColumnGap: 5 }); for (let i = 0; i < 9; i++) f.appendChildAt(rect(p, 0, 0, 40, 34, solid(0.2 + i * 0.08, 0.4, 0.9 - i * 0.08), { cornerRadius: 5 }), Math.floor(i / 3), i % 3); },
      "one out of the flow": (x, y, p) => { const f = flow(p, x + 10, y + 30, { clipsContent: false, effects: [shadow(soft)] }); text(f, 0, 0, "Messages", 18); const badge = oval(f, 0, 0, 22, 22, solid(0.95, 0.2, 0.25), { strokes: white, strokeWeight: 2, strokeAlign: "OUTSIDE" }); badge.layoutPositioning = "ABSOLUTE"; badge.x = f.width - 14; badge.y = -8; },
      "strokes that take room": (x, y, p) => [true, false].forEach((strokesIncludedInLayout, i) => { const f = flow(p, x, y + i * 60, { strokes: solid(0.2, 0.4, 0.95, 0.5), strokeWeight: 8, strokesIncludedInLayout }); for (let j = 0; j < 3; j++) rect(f, 0, 0, 24, 24, solid(0.3)); }),
      "a component's copies": (x, y, p) => { copy(p, x, y); const other = copy(p, x, y + 45); other.findOne((n) => n.type === "TEXT").characters = "Another one"; other.fills = solid(0.9, 0.3, 0.3); const faint = copy(p, x, y + 88); faint.opacity = 0.4; faint.children[0].visible = false; },
      "copies turned and scaled": (x, y, p) => { const one = copy(p, x + 5, y + 50); one.rescale(1.3); one.rotation = 20; copy(p, x + 70, y + 85).rescale(0.6); },
      "variants": (x, y, p) => { const all = [["On", blue], ["Off", solid(0.6)]].map(([name, fills], i) => { const n = put(p, figma.createComponent(), x + 10, y + 10 + i * 50, 100, 36); Object.assign(n, { name: `State=${name}`, fills, cornerRadius: 18 }); oval(n, i ? 4 : 68, 4, 28, 28, white); return n; }); group([figma.combineAsVariants(all, p)], p); },
      "a slot": (x, y, p) => { const c = put(kept, figma.createComponent(), 200, 0, 130, 100); Object.assign(c, { name: "Card", fills: white, cornerRadius: 14, clipsContent: true, effects: [shadow(soft)] }); text(c, 10, 8, "Title", 12, { style: "Bold" }); const slot = c.createSlot(); slot.resize(110, 60); slot.x = 10; slot.y = 30; rect(slot, 0, 0, 60, 40, blue, { cornerRadius: 6 }); oval(slot, 70, 20, 60, 60, solid(0.9, 0.5, 0.2)); const n = c.createInstance(); p.appendChild(n); n.x = x + 5; n.y = y + 10; },
      "repeated in a row": (x, y, p) => repeat(p, [rect(p, x + 5, y + 10, 16, 30, blue, { cornerRadius: 4, effects: [shadow(soft)] })], [linear("HORIZONTAL", 6, 6), linear("VERTICAL", 3, 8)]),
      "repeated in a ring": (x, y, p) => repeat(p, [rect(p, x + 60, y + 50, 12, 24, gradient("LINEAR", TWO), { cornerRadius: 6 })], [radial(10, 40)]),
      "a ring that's half there": (x, y, p) => { const g = repeat(p, [star(p, x + 60, y + 50, 30, 30, solid(0.95, 0.6, 0.1), { effects: [shadow(soft)] })], [radial(7, 34)]); g.opacity = 0.5; g.effects = [shadow({ radius: 8 })]; },
      "faint in faint in faint": (x, y, p) => { const a = frame(p, x + 5, y + 5, 130, 110, blue, { opacity: 0.7 }), b = frame(a, 15, 15, 100, 80, solid(1, 0.5, 0.2), { opacity: 0.7, clipsContent: false }); rect(b, 20, 20, 90, 70, solid(0.1, 0.8, 0.4), { opacity: 0.7 }); },
      "a frame with all of it": (x, y, p) => { const f = frame(p, x + 10, y + 10, 115, 90, [...blue, ...gradient("LINEAR", [stop(0, 1, 1, 1, 0.5), stop(1, 1, 1, 1, 0)], turned(90)), ...solid(1, 0, 0.5, 0.2)], { cornerRadius: 24, clipsContent: false, strokes: solid(1, 1, 1, 0.6), strokeWeight: 4, strokeAlign: "INSIDE", effects: [shadow(), inner(), behind(8)] }); oval(f, 75, 50, 60, 60, solid(1, 0.9, 0.3, 0.8)); },
      "a button": (x, y, p) => { const f = flow(p, x + 5, y + 35, { fills: gradient("LINEAR", [stop(0, 0.45, 0.35, 1), stop(1, 0.3, 0.2, 0.85)], turned(90)), paddingLeft: 18, paddingRight: 18, strokes: solid(0.2, 0.1, 0.6), strokeWeight: 1, effects: [shadow({ offset: { x: 0, y: 1 }, radius: 2 }), shadow({ offset: { x: 0, y: 8 }, radius: 16, spread: -4, color: { r: 0.3, g: 0.2, b: 0.9, a: 0.5 } }), inner({ offset: { x: 0, y: 1 }, radius: 0, color: { r: 1, g: 1, b: 1, a: 0.35 } }), inner({ offset: { x: 0, y: -2 }, radius: 0, color: { r: 0, g: 0, b: 0, a: 0.2 } })] }); text(f, 0, 0, "Get started", 15, { style: "Semi Bold", fills: white }); },
      "switches": (x, y, p) => [true, false].forEach((on, i) => { const f = frame(p, x + 30, y + 10 + i * 52, 80, 42, on ? solid(0.2, 0.78, 0.35) : solid(0.88), { cornerRadius: 21, clipsContent: false, effects: [inner({ offset: { x: 0, y: 1 }, radius: 3, color: { r: 0, g: 0, b: 0, a: 0.25 } })] }); oval(f, on ? 40 : 2, 2, 38, 38, white, { effects: [shadow({ offset: { x: 0, y: 3 }, radius: 8, color: { r: 0, g: 0, b: 0, a: 0.25 } }), shadow({ offset: { x: 0, y: 1 }, radius: 1, color: { r: 0, g: 0, b: 0, a: 0.15 } })] }); }),
      "how far along": (x, y, p) => { oval(p, x + 20, y + 10, 100, 100, solid(0.85), { arcData: { startingAngle: 0, endingAngle: Math.PI * 2, innerRadius: 0.8 } }); oval(p, x + 20, y + 10, 100, 100, gradient("ANGULAR", TWO, turned(-90)), { arcData: { startingAngle: -Math.PI / 2, endingAngle: 2.6, innerRadius: 0.8 }, cornerRadius: 5 }); text(p, x + 46, y + 47, "68%", 22, { style: "Bold" }); },
      "a chat": (x, y, p) => { [[0, 100, 30], [35, 105, 44], [60, 80, 26]].forEach(([left, w, h], i) => { const mine = i > 0; const f = frame(p, x + left, y + [0, 36, 86][i], w, h, mine ? blue : solid(1), { topLeftRadius: 14, topRightRadius: 14, bottomLeftRadius: mine ? 14 : 3, bottomRightRadius: mine ? 3 : 14, cornerSmoothing: 0.6 }); text(f, 10, 8, ["See you there?", "Yes, by nine\nif I can", "See you"][i], 11, { fills: mine ? white : solid(0.1) }); }); },
      "a stack of cards": (x, y, p) => [10, 4, -5].forEach((degrees, i) => { const f = frame(p, x + 25, y + 15, 90, 80, solid(0.75 + i * 0.12), { cornerRadius: 12, clipsContent: true, effects: [shadow({ radius: 10, color: { r: 0, g: 0, b: 0, a: 0.25 } })] }); rect(f, 0, 0, 90, 40, gradient("LINEAR", TWO)); text(f, 10, 50, "Card", 14, { style: "Bold" }); f.rotation = degrees; }),
      "a bar with a blur": (x, y, p) => { const f = frame(p, x, y, 140, 120, white, { clipsContent: true, cornerRadius: 16 }); for (let i = 0; i < 6; i++) text(f, 10, 6 + i * 19, "Line after line", 13, { fills: solid(0.2 * i, 0.2, 0.9 - 0.15 * i) }); const bar = frame(f, 0, 76, 140, 44, solid(1, 1, 1, 0.6), { effects: [behind(12)], strokes: solid(0, 0, 0, 0.15), strokeAlign: "INSIDE" }); bar.strokeTopWeight = 1; bar.strokeRightWeight = bar.strokeBottomWeight = bar.strokeLeftWeight = 0; for (let i = 0; i < 4; i++) rect(bar, 14 + i * 32, 12, 18, 18, i ? solid(0.5) : blue, { cornerRadius: 5 }); },
      "swatches": (x, y, p) => { for (let i = 0; i < 48; i++) rect(p, x + (i % 8) * 17, y + Math.floor(i / 8) * 20, 17, 20, solid((i % 8) / 7, Math.floor(i / 8) / 5, 0.6)); },
      "a table": (x, y, p) => { const f = frame(p, x, y, 140, 112, white, { layoutMode: "VERTICAL", cornerRadius: 8, clipsContent: true, strokes: solid(0.85), strokeWeight: 1 }); for (let i = 0; i < 4; i++) { const row = frame(f, 0, 0, 140, 28, i ? [] : solid(0.95), { layoutMode: "HORIZONTAL", primaryAxisSizingMode: "FIXED", counterAxisSizingMode: "FIXED", counterAxisAlignItems: "CENTER", primaryAxisAlignItems: "SPACE_BETWEEN", paddingLeft: 10, paddingRight: 10, strokes: solid(0.85), strokeAlign: "INSIDE" }); row.strokeTopWeight = row.strokeLeftWeight = row.strokeRightWeight = 0; row.strokeBottomWeight = 1; text(row, 0, 0, i ? `Item ${i}` : "Name", 11, { style: i ? "Regular" : "Semi Bold" }); text(row, 0, 0, i ? `${i * 12}.00` : "Price", 11, { fills: solid(0.4) }); } },
    });
  },
};
