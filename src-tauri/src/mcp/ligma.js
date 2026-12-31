// Ligma's own features, for the agent page (page.js), which lists them, and
// its edits (edit.js), which use them: the effects library (effects.rs), the
// image tools that run on this computer (ai_actions.rs) and the color
// adjustments (color_adjustments.js). Each of those has the work itself in
// its page script, here it's checked, put in the edit's terms and explained
(({ Refused }) => {
  const FILTERS = ["exposure", "contrast", "saturation", "temperature", "tint", "highlights", "shadows"];
  const IMAGE_TOOLS = {
    remove_background: "cuts the subject out",
    upscale: 'makes the image larger, keeping its texture: scale 2 or 4, quality "photo", "illustration" or "fast" (photo if left out)',
    vectorize: "traces it into a frame of vectors beside it, and hides the layer",
    isolate: "puts what's at points or in boxes in a layer of its own, above",
    erase: "takes what's at points or in boxes out of the image",
    heal: "paints out what's in boxes, from the image around them",
    adjust: `changes its colors: adjust {${FILTERS.join(", ")}} from -1 to 1, and Ligma's own by id, such as {"vibrance": {"vibrance": 40}, "vignette": {"amount": -30}}`,
  };
  const NEEDS = { remove_background: "background", upscale: "models", isolate: "models", erase: "models" };

  const effects = () => {
    if (window.figma.editorType !== "figma") throw new Refused("Ligma's effects only work in design files");
    const { tools } = window.__ligmaEffects ?? {};
    if (!tools) throw new Refused("Ligma's effects didn't load in this file. Try again in a moment.");
    return tools;
  };
  const images = (tool) => {
    if (window.figma.editorType !== "figma") throw new Refused("Ligma's image tools only work in design files");
    const tools = window.__ligmaImages;
    if (!tools) throw new Refused("Ligma's image tools didn't load in this file. The user can reload the tab.");
    if (NEEDS[tool] && !tools.can()?.[NEEDS[tool]]) throw new Refused(`${tool} doesn't work on this computer`);
    return tools;
  };
  // What those say is for the agent to read. They read layers as Figma draws
  // them, which it doesn't in a tab that's not on screen but for this
  const told = async (run) => {
    try {
      const work = run();
      return await (window.__ligmaFrames?.(work) ?? work);
    } catch (error) {
      throw error instanceof Refused ? error : new Refused(error?.message ?? String(error));
    }
  };

  // The settings saved on an effect's group, without loading the library.
  // Each effect keeps its own by its id, with whether it's editable
  const effectOf = (node) => {
    if (!node || !("children" in node) || node.id.startsWith("I")) return null;
    for (const key of node.getSharedPluginDataKeys?.("ligma") ?? []) {
      try {
        const { editable, seeds, ...settings } = JSON.parse(node.getSharedPluginData("ligma", key));
        if (editable === undefined) continue;
        for (const [name, value] of Object.entries(settings)) if (JSON.stringify(value).length > 300) delete settings[name];
        return { effect: key.replace(/(Vector|Picture)$/, "").replace(/^kaleido$/, "kaleidoscope"), settings, ...(seeds?.length ? { with: seeds.map((one) => one.id ?? one) } : {}) };
      } catch {}
    }
    return null;
  };

  // Undone, an effect's layer is no longer marked as what one is made of
  const release = (node) => {
    if (node.getSharedPluginData("ligma", "repeater-role") && !effectOf(node.parent)) node.setSharedPluginData("ligma", "repeater-role", "");
  };

  const plain = (name) => String(name ?? "").toLowerCase().replace(/[^a-z0-9]/g, "");
  // What get_design_system says of them
  const catalog = (query) => {
    const tools = effects();
    const all = tools.list();
    const wanted = plain(query);
    const adjustments = () => window.__ligmaColor?.tools?.list() ?? [];
    if (wanted === "adjust" || wanted === "adjustments") {
      return { adjustments: Object.fromEntries(adjustments().map(({ id, name, settings }) => [id, { name, settings }])), how: "Values are as in Photoshop. Pass only what differs, and null to take one off." };
    }
    const one = wanted && (all.find(({ name }) => plain(name) === wanted) ?? (all.filter(({ name }) => plain(name).includes(wanted)).length === 1 && all.find(({ name }) => plain(name).includes(wanted))));
    if (one) return { effect: tools.describe(one.name) };
    const { can } = window.__ligmaImages ?? {};
    return {
      effects: all.filter(({ name, about }) => !wanted || `${plain(name)} ${about.toLowerCase()}`.includes(query.toLowerCase()) || plain(name).includes(wanted)),
      images: Object.fromEntries(Object.entries(IMAGE_TOOLS).filter(([tool]) => !NEEDS[tool] || can?.()?.[NEEDS[tool]])),
      how:
        'Pass an effect\'s name as query for its presets and settings, or "adjust" for the color adjustments. edit takes {"op":"effect","node":id,"effect":"Halftone","preset":name,"settings":{...},"with":[ids]}, ' +
        "which puts the layer, hidden, in a group with what's made of it. On that group's id, the same changes its settings, another effect stacks on it, and \"effect\": null takes it off. Changing one makes it anew, with a new id. " +
        'And {"op":"image","node":id,"do":"remove_background"}, on a layer with an image fill, with points [[x, y]] or boxes [[x, y, width, height]] from the layer\'s top left where it says so. ' +
        "vectorize and isolate add a layer, so the task needs add where the image is. Look with get_screenshot after.",
    };
  };

  const inInstance = (node) => {
    if (node.id.startsWith("I")) throw new Refused(`${node.name} is in an instance. Change its main component, or detach it first.`);
  };
  // The group whose effect `op` is about to change, and the outermost one of
  // the stack it's in, or null for one that adds an effect
  const changes = (node, op) => {
    const known = effects().read(node);
    if (op.effect === null && !known) throw new Refused(`${node.name} has no effect of Ligma's to take off`);
    if (!known || (op.effect != null && plain(op.effect) !== plain(known.effect))) return null;
    let outer = node;
    while (outer.parent && effects().read(outer.parent)?.original === outer.id) outer = outer.parent;
    return { group: node, outer };
  };
  const checkEffect = (node, op) => {
    effects();
    if (["PAGE", "SECTION", "DOCUMENT", "SLIDE"].includes(node.type)) throw new Refused(`${node.type} can't take effects`);
    inInstance(node);
    if (op.effect === undefined && !effects().read(node)) throw new Refused("effect needs effect, its name. get_design_system has them with kinds [\"effects\"].");
    const parent = node.parent && effects().read(node.parent);
    if (parent) throw new Refused(`${node.name} is part of ${node.parent.name}, made by ${parent.effect}. Use that one's id, ${node.parent.id}.`);
    return changes(node, op);
  };
  const seedsOf = (op) => {
    if (op.with !== undefined && !(Array.isArray(op.with) && op.with.every((id) => typeof id === "string"))) throw new Refused("with must be a list of layer ids");
    return op.with;
  };
  const makeEffect = (figma, node, op) => told(() => effects().make(figma, node, { effect: op.effect, preset: op.preset, settings: op.settings, seeds: seedsOf(op) }));
  const changeEffect = (figma, group, op) => told(() => effects().remake(figma, group, { preset: op.preset, settings: op.settings, seeds: seedsOf(op), remove: op.effect === null }));

  const listOf = (op, key, size) => {
    const value = op[key];
    if (value === undefined) return [];
    if (!Array.isArray(value) || !value.every((one) => Array.isArray(one) && one.length === size && one.every(Number.isFinite))) throw new Refused(`${key} must be a list of [${size === 2 ? "x, y" : "x, y, width, height"}]`);
    return value;
  };
  const checkImage = (node, op) => {
    if (!Object.hasOwn(IMAGE_TOOLS, op.do)) throw new Refused(`do can be ${Object.keys(IMAGE_TOOLS).join(", ")}, not ${JSON.stringify(op.do)}`);
    images(op.do);
    // One in an instance can have its fills changed, but nothing put beside it
    if (["vectorize", "isolate"].includes(op.do)) inInstance(node);
    const fills = Array.isArray(node.fills) ? node.fills : [];
    if (!fills.some((paint) => paint.type === "IMAGE" && paint.visible !== false)) throw new Refused(`${node.name} has no image in its fills. Use the id of the layer that has it.`);
    const [points, boxes] = [listOf(op, "points", 2), listOf(op, "boxes", 4)];
    if (op.do === "heal" && !boxes.length) throw new Refused("heal needs boxes, where what's to go is");
    if (["isolate", "erase"].includes(op.do) && !points.length && !boxes.length) throw new Refused(`${op.do} needs points or boxes, where the object is`);
    if (op.do === "adjust" && (!op.adjust || typeof op.adjust !== "object" || !Object.keys(op.adjust).length)) throw new Refused("adjust needs adjust, what to change");
    if (op.scale !== undefined && ![2, 4].includes(op.scale)) throw new Refused("scale can be 2 or 4");
    if (op.quality !== undefined && !["photo", "illustration", "fast"].includes(op.quality)) throw new Refused("quality can be photo, illustration or fast");
  };

  const adjust = async (node, wanted) => {
    const shown = () => node.fills.findLastIndex((paint) => paint.type === "IMAGE" && paint.visible !== false);
    const [own, theirs] = [{}, {}];
    const known = new Map((window.__ligmaColor?.tools?.list() ?? []).flatMap(({ id, name }) => [plain(id), plain(name)].map((key) => [key, id])));
    for (const [key, value] of Object.entries(wanted)) {
      if (FILTERS.includes(key)) {
        if (!Number.isFinite(value)) throw new Refused(`${key} must be a number from -1 to 1`);
        theirs[key] = Math.min(1, Math.max(-1, value));
      } else if (known.has(plain(key))) {
        if (value !== null && typeof value !== "object") throw new Refused(`${key} must be its settings, such as {"amount": 20}, or null to take it off`);
        own[known.get(plain(key))] = value;
      } else throw new Refused(`There's no adjustment ${key}. There's ${[...FILTERS, ...new Set(known.values())].join(", ")}.`);
    }
    if (Object.keys(own).length && !(await window.__ligmaColor.tools.apply(node, shown(), own))) throw new Refused(`Ligma couldn't adjust ${node.name}`);
    if (Object.keys(theirs).length) {
      const at = shown();
      node.fills = node.fills.map((paint, index) => (index === at ? { ...paint, filters: { ...paint.filters, ...theirs } } : paint));
    }
  };

  // Gives the layer it made, if it's one that makes a layer
  const image = (node, op) =>
    told(async () => {
      const tools = images(op.do);
      const places = { points: listOf(op, "points", 2), boxes: listOf(op, "boxes", 4), exclude: listOf(op, "exclude", 2) };
      if (op.do === "remove_background") await tools.removeBackground(node);
      else if (op.do === "upscale") await tools.upscale(node, { scale: op.scale, quality: op.quality ?? "photo" });
      else if (op.do === "vectorize") return tools.vectorize(node);
      else if (op.do === "isolate") return tools.cut(node, places);
      else if (op.do === "erase") await tools.cut(node, { ...places, erase: true });
      else if (op.do === "heal") await tools.heal(node, { areas: places.boxes });
      else await adjust(node, op.adjust);
      return null;
    });

  return { effectOf, release, catalog, checkEffect, makeEffect, changeEffect, checkImage, image };
})
