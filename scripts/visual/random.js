// Designs made up from a number, the same each time, for compare.py to have
// both Figma and Ligma draw. Each cell has some of what layers can have, put
// together in ways scenes.js doesn't think of
const random = (seed) => () => {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};

const PAGES = { light: solid(0.93, 0.93, 0.95), clear: solid(1, 1, 1, 1, { visible: false }), dark: solid(0.1, 0.1, 0.12), color: solid(0.95, 0.75, 0.55) };
const BLENDS = ["MULTIPLY", "SCREEN", "OVERLAY", "DARKEN", "LIGHTEN", "COLOR_BURN", "COLOR_DODGE", "HARD_LIGHT", "SOFT_LIGHT", "DIFFERENCE", "EXCLUSION", "HUE", "SATURATION", "COLOR", "LUMINOSITY", "LINEAR_BURN", "LINEAR_DODGE"];

const invent = async (seed, on) => {
  const r = random(seed * 7919 + 13);
  const chance = (p) => r() < p, pick = (list) => list[Math.floor(r() * list.length)];
  const between = (a, b) => a + r() * (b - a), whole = (a, b) => Math.round(between(a, b));
  const photo = await picture(400, 300), cutout = await picture(200, 200, "png", 0.8);
  let said = [];
  // What a layer can't have, it doesn't get
  const set = (n, key, value, note) => {
    try {
      n[key] = value;
      said.push(note ?? `${key} ${typeof value === "object" ? JSON.stringify(value) : value}`);
      return true;
    } catch {
      return false;
    }
  };
  const tint = () => [between(0, 1), between(0, 1), between(0, 1)].map((v) => Math.round(v * 20) / 20);
  const see = () => (chance(0.5) ? 1 : Math.round(between(0, 1) * 20) / 20);
  const mode = (p) => (chance(p) ? { blendMode: pick(BLENDS) } : {});

  const paint = () => {
    const more = { ...(chance(0.25) ? { opacity: Math.round(between(0.05, 0.95) * 20) / 20 } : {}), ...mode(0.12) };
    const kind = pick(["solid", "solid", "solid", "gradient", "gradient", "image"]);
    if (kind === "solid") return solid(...tint(), see(), mode(0.12))[0];
    if (kind === "image") return image(chance(0.7) ? photo : cutout, pick(["FILL", "FIT", "TILE"]), { ...more, ...(chance(0.2) ? { filters: { exposure: between(-0.5, 0.5), contrast: between(-0.5, 0.5), saturation: between(-1, 1) } } : {}) }).map((p) => (p.scaleMode === "TILE" ? { ...p, scalingFactor: between(0.1, 0.5) } : p))[0];
    const count = whole(2, 4), ends = chance(0.3) ? between(0, 0.3) : 0;
    const stops = Array.from({ length: count }, (_, i) => stop(ends + ((1 - 2 * ends) * i) / (count - 1), ...tint(), chance(0.3) ? 0 : see()));
    return gradient(pick(["LINEAR", "LINEAR", "RADIAL", "ANGULAR", "DIAMOND"]), stops, chance(0.4) ? undefined : turned(whole(0, 360)), more)[0];
  };
  const paints = (most) => Array.from({ length: whole(1, most) }, paint);

  const tone = (a) => ({ ...rgb(...tint()), a: a ?? Math.max(0.1, see()) });
  const at = () => ({ x: whole(-12, 12), y: whole(-12, 12) });
  const slow = () => (chance(0.3) ? { blurType: "PROGRESSIVE", startRadius: whole(0, 10), startOffset: { x: between(0, 1), y: 0 }, endOffset: { x: between(0, 1), y: 1 } } : {});
  const EFFECTS = {
    shadow: () => shadow({ color: tone(), offset: at(), radius: whole(0, 24), spread: chance(0.5) ? whole(-8, 10) : 0, showShadowBehindNode: chance(0.5), blendMode: chance(0.2) ? pick(BLENDS) : "NORMAL" }),
    inner: () => inner({ color: tone(), offset: at(), radius: whole(0, 20), spread: chance(0.4) ? whole(-5, 8) : 0, blendMode: chance(0.2) ? pick(BLENDS) : "NORMAL" }),
    blur: () => blur(whole(1, 14), slow()),
    behind: () => behind(whole(1, 30), slow()),
    glass: () => ({ type: "GLASS", visible: true, lightIntensity: between(0, 1), lightAngle: whole(0, 360), refraction: between(0, 1), depth: whole(1, 60), dispersion: chance(0.5) ? between(0, 1) : 0, radius: whole(0, 20), splay: chance(0.5) ? between(0, 1) : 0 }),
    noise: () => ({ type: "NOISE", visible: true, blendMode: "NORMAL", noiseType: pick(["MONOTONE", "DUOTONE", "MULTITONE"]), color: tone(), secondaryColor: tone(), opacity: between(0.2, 1), noiseSize: between(0.5, 4), density: between(0.1, 1) }),
    texture: () => ({ type: "TEXTURE", visible: true, noiseSize: between(1, 8), radius: between(1, 12), clipToShape: chance(0.5) }),
  };
  const effects = () => {
    const kinds = [];
    for (let i = whole(1, 3); i > 0; i--) kinds.push(pick(["shadow", "shadow", "inner", "inner", "blur", "behind", "glass", "noise", "texture"]));
    return kinds.map((kind) => EFFECTS[kind]());
  };

  // In a see-through layer Figma cuts what's behind a shadow that blends out
  // of the page too, down to nothing, unless it's a group that's see-through
  const sound = (n) => {
    const holes = (e) => e.type === "DROP_SHADOW" && e.blendMode !== "NORMAL" && !e.showShadowBehindNode;
    if (n.opacity < 1 && n.effects.some(holes)) n.effects = n.effects.map((e) => (holes(e) ? { ...e, showShadowBehindNode: true } : e));
  };

  const shape = (p, x, y, w, h, deep) => {
    const kind = pick(["rect", "rect", "frame", "frame", "oval", "text", "star", "vector", "line", ...(deep ? [] : ["boolean"])]);
    let n;
    if (kind === "rect") n = rect(p, x, y, w, h);
    else if (kind === "oval") {
      n = oval(p, x, y, w, h);
      if (chance(0.3)) set(n, "arcData", { startingAngle: between(0, 6), endingAngle: between(0, 6), innerRadius: chance(0.5) ? between(0, 0.9) : 0 });
    } else if (kind === "star") {
      n = star(p, x, y, w, h);
      set(n, "pointCount", whole(3, 9));
      set(n, "innerRadius", between(0.1, 0.9));
    } else if (kind === "vector") {
      const c = () => `${whole(0, w)} ${whole(0, h)}`;
      n = vector(p, x, y, `M ${c()} C ${c()} ${c()} ${c()} L ${c()} C ${c()} ${c()} ${c()} Z`, solid(0.6), {}, pick(["NONZERO", "EVENODD"]));
    } else if (kind === "line") n = line(p, x, y + h / 2, w, whole(1, 12));
    else if (kind === "text") {
      n = text(p, x, y, pick(["Aa", "Design", "Hello there", "8:45"]), whole(12, 60), { style: pick(["Regular", "Bold", "Black", "Thin"]) });
      if (chance(0.3)) set(n, "letterSpacing", { value: whole(-5, 20), unit: "PERCENT" });
      if (chance(0.2)) set(n, "textDecoration", pick(["UNDERLINE", "STRIKETHROUGH"]));
    } else if (kind === "boolean") {
      const a = rect(p, x, y, w * 0.7, h * 0.7, solid(0.5), { cornerRadius: whole(0, 20) }), b = oval(p, x + w * 0.3, y + h * 0.3, w * 0.7, h * 0.7);
      n = figma[pick(["union", "subtract", "intersect", "exclude"])]([a, b], p);
    } else {
      n = frame(p, x, y, w, h);
      set(n, "clipsContent", chance(0.6));
      if (!deep) for (let i = whole(0, 3); i > 0; i--) shape(n, between(-0.1, 0.6) * w, between(-0.1, 0.6) * h, w * between(0.2, 0.7), h * between(0.2, 0.7), true);
    }
    said.push(`<${n.type}${deep ? " in it" : ""}>`);
    if (kind === "line") set(n, "strokes", paints(1));
    else set(n, "fills", chance(0.1) ? [] : paints(chance(0.3) ? 3 : 1));
    if (chance(0.35)) {
      set(n, "strokes", paints(chance(0.2) ? 2 : 1));
      set(n, "strokeWeight", chance(0.5) ? whole(1, 4) : between(0.3, 16));
      set(n, "strokeAlign", pick(["INSIDE", "CENTER", "OUTSIDE"]));
      if (chance(0.3)) set(n, "dashPattern", [whole(1, 12), whole(1, 12)]);
      if (chance(0.3)) set(n, "strokeCap", pick(["ROUND", "SQUARE", "ARROW_LINES", "NONE"]));
      if (chance(0.3)) set(n, "strokeJoin", pick(["ROUND", "BEVEL", "MITER"]));
      if (chance(0.1) && "strokeTopWeight" in n) for (const side of ["Top", "Right", "Bottom", "Left"]) set(n, `stroke${side}Weight`, whole(0, 8));
    }
    if ("cornerRadius" in n && chance(0.5)) {
      if (chance(0.7) || !("topLeftRadius" in n)) set(n, "cornerRadius", whole(0, 60));
      else for (const corner of ["topLeft", "topRight", "bottomRight", "bottomLeft"]) set(n, `${corner}Radius`, whole(0, 50));
      if (chance(0.4)) set(n, "cornerSmoothing", between(0, 1));
    }
    if (chance(deep ? 0.25 : 0.6)) set(n, "effects", effects());
    if (chance(0.25)) set(n, "opacity", Math.round(between(0.1, 0.95) * 20) / 20);
    if (chance(0.15)) set(n, "blendMode", pick([...BLENDS, "NORMAL", "NORMAL"]));
    if (chance(0.15)) set(n, "rotation", whole(-40, 40));
    if (chance(0.06)) set(n, "relativeTransform", [[-1, 0, n.x + n.width], [0, 1, n.y]], "mirrored");
    sound(n);
    return n;
  };

  const under = (p, x, y) => {
    const kind = pick(["none", "none", "bars", "photo", "half"]);
    said.push(`over ${kind}`);
    if (kind === "bars") return group(Array.from({ length: 7 }, (_, i) => rect(p, x + i * 20, y, 10, 120, solid(...tint()))), p);
    if (kind === "photo") return rect(p, x, y, 140, 120, image(photo));
    if (kind === "half") return rect(p, x, y + 60, 140, 60, solid(...tint(), see()), { cornerRadius: 8, effects: chance(0.4) ? [shadow({ radius: 16, color: tone() })] : [] });
  };

  figma.currentPage.backgrounds = PAGES[on];
  const told = [];
  for (let i = 0; i < 25; i++) {
    let x = 10 + (i % ROW) * 160, y = 10 + Math.floor(i / ROW) * 140, p = figma.currentPage;
    said = [];
    const had = new Set(p.children.map((n) => n.id));
    try {
      if (chance(0.35)) {
        p = frame(p, x - 5, y - 5, 150, 130, chance(0.8) ? paints(1) : [], { clipsContent: chance(0.7), cornerRadius: chance(0.4) ? whole(4, 40) : 0, opacity: chance(0.2) ? 0.6 : 1 });
        said.push(`[in a frame] clips ${p.clipsContent}, opacity ${p.opacity}, fills ${JSON.stringify(p.fills)}`);
        if (chance(0.3)) set(p, "effects", effects());
        [x, y] = [5, 5];
      }
      under(p, x, y);
      const a = shape(p, x + 15, y + 15, 110, 90);
      const how = pick(["", "", "", "", "group", "mask", "two"]);
      if (how) said.push(`[${how}]`);
      if (how === "two") shape(p, x + 40, y + 35, 80, 70);
      if (how === "mask") {
        const b = oval(p, x + 25, y + 10, 100, 90, paints(1));
        const g = mask(b, [a], p, pick(["ALPHA", "VECTOR", "LUMINANCE"]));
        said.push(b.maskType);
        if (chance(0.3)) set(g, "opacity", 0.5);
        if (chance(0.3)) set(g, "effects", effects());
      }
      if (how === "group") {
        const g = group([a, shape(p, x + 50, y + 40, 70, 60)], p);
        if (chance(0.6)) set(g, "opacity", Math.round(between(0.1, 0.95) * 20) / 20);
        if (chance(0.4)) set(g, "effects", effects());
        if (chance(0.3)) set(g, "blendMode", pick(BLENDS));
      }
      for (const n of [p, ...p.children]) if (n.type === "GROUP" || n.type === "FRAME") sound(n);
    } catch (error) {
      said.push(`failed: ${error?.message ?? error}`);
    }
    // In a group, as Figma writes the name over a frame that isn't in
    // anything
    const page = figma.currentPage;
    for (const n of [...page.children]) if (!had.has(n.id) && n.type === "FRAME") figma.group([n], page, page.children.indexOf(n));
    told.push(said.join(", "));
  }
  figma.currentPage.selection = [];
  return told;
};
