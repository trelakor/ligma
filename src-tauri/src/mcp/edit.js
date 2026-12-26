// The part of page.js that changes files. Ligma only calls it for a task
// the user allowed (see tasks.rs), with the `scope` they allowed:
//
// - `edit({ changes, scope, created, deletes, deleted, deadline })` makes all
//   the changes or none. Changes beyond the scope aren't made: it returns
//   `{ needs }`, for Ligma to ask the user. Otherwise it returns what it did
//   and a journal entry to undo it with, as plain JSON, so undoing works
//   after the tab reloads or sleeps
// - `undo({ journal })` puts back what still is as the edits left it, and
//   says what it left alone because someone changed it since
// - `keep({ ids })` removes the layers the task deleted. Until then they're
//   only hidden, as the plugin API can't bring a removed layer back
//
// Properties are written the way `get_nodes` shows them
({ Refused, breathe, nodesById, pageOf, isMixed }) => {
  // Layers, those inside them included, a task may delete before it has to
  // ask about that alone. `deleted` counts those of its earlier edits
  const MANY = 20;

  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  // Undefined too for what a layer doesn't have, or won't say
  const read = (node, key) => {
    try {
      return key in node ? plain(node[key]) : undefined;
    } catch {
      return undefined;
    }
  };
  const plain = (value) => (value === undefined || isMixed(value) ? undefined : JSON.parse(JSON.stringify(value)));

  // --- Before and after ---

  const LOOKS = [
    "name", "visible", "opacity", "layoutMode", "layoutWrap", "primaryAxisAlignItems", "counterAxisAlignItems",
    "paddingTop", "paddingRight", "paddingBottom", "paddingLeft", "itemSpacing", "counterAxisSpacing", "clipsContent",
    "layoutPositioning", "layoutSizingHorizontal", "layoutSizingVertical", "strokeWeight", "strokeTopWeight",
    "strokeRightWeight", "strokeBottomWeight", "strokeLeftWeight", "strokeAlign", "cornerRadius", "topLeftRadius", "topRightRadius",
    "bottomRightRadius", "bottomLeftRadius",
  ];
  const STYLED = [
    ["fills", "fillStyleId", "setFillStyleIdAsync"],
    ["strokes", "strokeStyleId", "setStrokeStyleIdAsync"],
    ["effects", "effectStyleId", "setEffectStyleIdAsync"],
  ];
  const RUN = [
    ["fontName", "setRangeFontName"], ["fontSize", "setRangeFontSize"], ["lineHeight", "setRangeLineHeight"],
    ["letterSpacing", "setRangeLetterSpacing"], ["textCase", "setRangeTextCase"], ["textDecoration", "setRangeTextDecoration"],
    ["hyperlink", "setRangeHyperlink"], ["listOptions", "setRangeListOptions"], ["indentation", "setRangeIndentation"],
    ["fills", "setRangeFills"],
  ];

  const flows = (node) => node.parent?.layoutMode && node.parent.layoutMode !== "NONE" && node.layoutPositioning !== "ABSOLUTE";

  // What an edit may change in a layer. Leaves out what follows from
  // something else, like where auto layout puts it, which comes back on its
  // own
  const snapshot = (node) => {
    const out = {};
    for (const key of LOOKS) {
      const value = read(node, key);
      if (value !== undefined) out[key] = value;
    }
    for (const [key, style] of STYLED) {
      // A text's own runs have its fills
      if (!(key in node) || (key === "fills" && node.type === "TEXT")) continue;
      const value = read(node, key);
      if (value !== undefined) out[key] = { value, style: read(node, style) ?? "" };
    }
    const bound = {};
    for (const [key, alias] of Object.entries(node.boundVariables ?? {})) if (alias?.id) bound[key] = alias.id;
    out.bound = bound;
    if (node.type === "TEXT") {
      out.text = {
        characters: node.characters,
        autoResize: node.textAutoResize,
        align: node.textAlignHorizontal,
        runs: node.characters ? plain(node.getStyledTextSegments([...RUN.map(([key]) => key), "textStyleId", "fillStyleId"])) : [],
      };
    } else if (node.text?.characters !== undefined) {
      out.label = node.text.characters;
    }
    if (node.type === "INSTANCE") {
      out.properties = Object.fromEntries(Object.entries(node.componentProperties ?? {}).map(([key, { value }]) => [key, value]));
    }
    if ("rotation" in node) out.rotation = node.rotation;
    if ("x" in node && !flows(node)) Object.assign(out, { x: node.x, y: node.y });
    const auto = node.type === "TEXT" ? node.textAutoResize : "NONE";
    if (node.resize && node.type !== "GROUP") {
      if ((node.layoutSizingHorizontal ?? "FIXED") === "FIXED" && auto !== "WIDTH_AND_HEIGHT") out.width = node.width;
      if ((node.layoutSizingVertical ?? "FIXED") === "FIXED" && auto === "NONE") out.height = node.height;
    }
    return out;
  };

  const loadFonts = async (figma, fonts) => {
    const wanted = new Map(fonts.map((font) => [JSON.stringify(font), font]));
    await Promise.all([...wanted.values()].map((font) => figma.loadFontAsync(font)));
  };

  const loadOwnFonts = async (figma, node) => {
    if (node.characters?.length) await loadFonts(figma, node.getRangeAllFontNames(0, node.characters.length));
    else if (!isMixed(node.fontName)) await loadFonts(figma, [node.fontName]);
  };

  const GEOMETRY = ["rotation", "width", "height", "x", "y"];

  // Puts `keys` of a layer back as `before` has them. Returns those Figma
  // wouldn't take
  const restore = async (figma, node, before, keys) => {
    const failed = [];
    for (const key of keys) {
      const value = before[key];
      try {
        const styled = STYLED.find(([name]) => name === key);
        if (value === undefined) continue;
        if (styled) {
          node[key] = value.value;
          if (value.style) await node[styled[2]](value.style);
        } else if (key === "bound") {
          for (const name of new Set([...Object.keys(value), ...Object.keys(node.boundVariables ?? {})])) {
            const now = node.boundVariables?.[name];
            if (Array.isArray(now) || now?.id === value[name]) continue;
            node.setBoundVariable(name, value[name] ? await figma.variables.getVariableByIdAsync(value[name]) : null);
          }
        } else if (key === "text") {
          await loadOwnFonts(figma, node);
          await loadFonts(figma, value.runs.map((run) => run.fontName));
          node.characters = value.characters;
          node.textAlignHorizontal = value.align;
          node.textAutoResize = value.autoResize;
          for (const run of value.runs) {
            for (const [name, set] of RUN) if (run[name] !== undefined) node[set](run.start, run.end, run[name]);
            if (run.fillStyleId) await node.setRangeFillStyleIdAsync(run.start, run.end, run.fillStyleId);
            if (run.textStyleId) await node.setRangeTextStyleIdAsync(run.start, run.end, run.textStyleId);
          }
        } else if (key === "label") {
          await loadOwnFonts(figma, node.text);
          node.text.characters = value;
        } else if (key === "properties") {
          node.setProperties(value);
        } else if (key === "width") {
          node.resize(value, node.height);
        } else if (key === "height") {
          node.resize(node.width, value);
        } else {
          node[key] = value;
        }
      } catch (error) {
        console.warn("Ligma: couldn't put back", key, error);
        failed.push(key);
      }
    }
    return failed;
  };

  // Layers in `node`, itself included. An instance's own aren't listed, as
  // nobody can add to them
  const within = (node) => {
    const out = [];
    const stack = [node];
    while (stack.length) {
      const next = stack.pop();
      out.push(next);
      if (next.type !== "INSTANCE" && next.children) stack.push(...next.children);
    }
    return out;
  };

  const named = (node) => ({ id: node.id, name: node.name, type: node.type });

  // Undoes one entry. `careful` leaves alone what changed since, and
  // `made` has every layer the task made
  const revert = async (figma, entry, careful, made = new Set(entry.made)) => {
    const left = new Map();
    const nodes = new Map();
    for (const { id } of entry.nodes) {
      const node = await figma.getNodeByIdAsync(id);
      // Someone removed it since, which stands
      if (!node || node.removed) continue;
      await pageOf(node)?.loadAsync?.();
      nodes.set(id, node);
    }
    // First out of what the edit made, which goes next
    const moved = [];
    for (const { id, place } of entry.nodes) {
      const node = nodes.get(id);
      if (!node || !place) continue;
      const parent = await figma.getNodeByIdAsync(place.parent);
      if (!parent || parent.removed || (careful && node.parent?.id !== place.now && node.parent !== parent)) {
        left.set(id, named(node));
        continue;
      }
      await pageOf(parent)?.loadAsync?.();
      parent.appendChild(node);
      moved.push({ node, parent, order: entry.orders[place.parent] });
    }
    for (const id of entry.made) {
      const node = await figma.getNodeByIdAsync(id);
      // Goes with the layer it's in
      if (!node || node.removed || made.has(node.parent?.id)) continue;
      if (careful && within(node).some((one) => !made.has(one.id))) left.set(id, named(node));
      else node.remove();
    }
    // Each after the layer it came after, so in the order they were in.
    // Others may have come or gone since
    const at = ({ node, order }) => order.indexOf(node.id);
    for (const { node, parent, order } of moved.sort((a, b) => at(a) - at(b))) {
      const earlier = new Set(order.slice(0, order.indexOf(node.id)));
      const others = parent.children.filter((one) => one !== node);
      parent.insertChild(others.findLastIndex((one) => earlier.has(one.id)) + 1, node);
    }
    // Sizes and places last, as layouts decide them
    const failed = [];
    for (const geometry of [false, true]) {
      for (const { id, before, after } of entry.nodes) {
        const node = nodes.get(id);
        if (!node || node.removed) continue;
        const now = snapshot(node);
        const keys = Object.keys(before).filter((key) => {
          if (GEOMETRY.includes(key) !== geometry || same(before[key], after[key]) || same(before[key], now[key])) return false;
          // A size or place that followed from the edit has no value after it
          if (careful && after[key] !== undefined && now[key] !== undefined && !same(now[key], after[key])) {
            left.set(id, named(node));
            return false;
          }
          return true;
        });
        for (const key of await restore(figma, node, before, keys)) failed.push({ id, node, key, value: before[key] });
      }
      await breathe();
    }
    // What Figma wouldn't take may have followed from the rest
    for (const { id, node, key, value } of failed) if (!node.removed && !same(snapshot(node)[key], value)) left.set(id, named(node));
    return [...left.values()];
  };

  // --- Reading what the agent wrote ---

  const oneOf = (name, value, options) => {
    const key = String(value).toLowerCase();
    const found = Object.hasOwn(options, key) && options[key];
    if (!found) throw new Refused(`${name} can be ${Object.keys(options).join(", ")}, not ${JSON.stringify(value)}`);
    return found;
  };
  const number = (name, value) => {
    if (typeof value !== "number" || !Number.isFinite(value)) throw new Refused(`${name} must be a number, not ${JSON.stringify(value)}`);
    return value;
  };
  const color = (value) => {
    const digits = /^#([\da-f]{3}|[\da-f]{6}|[\da-f]{8})$/i.exec(value)?.[1];
    if (!digits) throw new Refused(`Colors are written as #RRGGBB or #RRGGBBAA, not ${JSON.stringify(value)}`);
    const full = digits.length === 3 ? [...digits].map((digit) => digit + digit).join("") : digits;
    const [r, g, b, a = 1] = full.match(/../g).map((byte) => parseInt(byte, 16) / 255);
    return { r, g, b, a };
  };

  const finders = (figma) => {
    let variables = null;
    let fonts = null;
    const styles = new Map();
    return {
      async variable(name) {
        if (!figma.variables) throw new Refused("This editor has no variables");
        if (/^VariableID:/.test(name)) {
          const found = await figma.variables.getVariableByIdAsync(name);
          if (found) return found;
        }
        variables ??= await figma.variables.getLocalVariablesAsync();
        const found = variables.filter((one) => one.name === name);
        if (found.length === 1) return found[0];
        throw new Refused(found.length ? `More than one variable is named ${name}. Pass its id from get_design_system.` : `There's no variable ${name} in this file`);
      },
      async style(name, kind) {
        if (!styles.has(kind)) styles.set(kind, (await figma[`getLocal${kind}StylesAsync`]?.()) ?? []);
        const found = styles.get(kind).filter((one) => one.name === name || one.id === name);
        if (found.length === 1) return found[0];
        throw new Refused(found.length ? `More than one style is named ${name}. Pass its id from get_design_system.` : `There's no ${kind.toLowerCase()} style ${name} in this file`);
      },
      async font(name) {
        fonts ??= (await figma.listAvailableFontsAsync()).map(({ fontName }) => fontName);
        const wanted = name.toLowerCase();
        const full = ({ family, style }) => `${family} ${style}`.toLowerCase();
        const found = fonts.find((font) => full(font) === wanted) ?? fonts.find((font) => full(font) === `${wanted} regular`);
        if (found) return found;
        const family = fonts.filter((font) => wanted.startsWith(font.family.toLowerCase()));
        const longest = Math.max(0, ...family.map((font) => font.family.length));
        const close = family.filter((font) => font.family.length === longest).map((font) => `${font.family} ${font.style}`);
        throw new Refused(`The user has no font ${name}.${close.length ? ` There's ${close.slice(0, 12).join(", ")}.` : ""}`);
      },
    };
  };

  const toPaints = async (figma, value, find) => {
    if (value === null) return [];
    const paints = [];
    for (const item of Array.isArray(value) ? value : [value]) {
      if (typeof item === "string") {
        const { a, ...rgb } = color(item);
        paints.push({ type: "SOLID", color: rgb, opacity: a });
      } else if (item?.variable) {
        const { a, ...rgb } = color(item.color ?? "#000000");
        const variable = await find.variable(item.variable);
        paints.push(figma.variables.setBoundVariableForPaint({ type: "SOLID", color: rgb, opacity: a }, "color", variable));
      } else if (item?.color) {
        const { a, ...rgb } = color(item.color);
        paints.push({ type: "SOLID", color: rgb, opacity: a });
      } else if (item?.gradient) {
        const type = `GRADIENT_${oneOf("gradient", item.gradient, { linear: "LINEAR", radial: "RADIAL", angular: "ANGULAR", diamond: "DIAMOND" })}`;
        const stops = (item.stops ?? []).map((stop) => {
          const [, tint, at] = /^(#\w+)\s+([\d.]+)%$/.exec(stop) ?? [];
          if (!tint) throw new Refused(`Gradient stops are written as "#RRGGBB 50%", not ${JSON.stringify(stop)}`);
          return { color: color(tint), position: Number(at) / 100 };
        });
        if (stops.length < 2) throw new Refused("A gradient needs two stops or more");
        // Top to bottom, or as a linear gradient's `angle` in CSS degrees
        const turn = ((number("angle", item.angle ?? 180) - 90) * Math.PI) / 180;
        const [cos, sin] = [Math.cos(turn), Math.sin(turn)];
        const gradientTransform = [[cos, sin, 0.5 - cos / 2 - sin / 2], [-sin, cos, 0.5 + sin / 2 - cos / 2]];
        paints.push({ type, gradientStops: stops, gradientTransform: type === "GRADIENT_LINEAR" ? gradientTransform : [[1, 0, 0], [0, 1, 0]] });
      } else if (item?.image) {
        paints.push({ type: "IMAGE", imageHash: item.image, scaleMode: oneOf("fit", item.fit ?? "fill", { fill: "FILL", fit: "FIT", crop: "CROP", tile: "TILE" }) });
      } else {
        throw new Refused(`A fill is a color like "#0D99FF", { variable }, { gradient, stops } or { image }, not ${JSON.stringify(item)}`);
      }
    }
    return paints;
  };

  const toEffects = (list) =>
    (list ?? []).map((effect) => {
      const type = oneOf("An effect's kind", effect.kind, {
        drop_shadow: "DROP_SHADOW", inner_shadow: "INNER_SHADOW", layer_blur: "LAYER_BLUR", background_blur: "BACKGROUND_BLUR",
      });
      if (type.endsWith("BLUR")) return { type, blurType: "NORMAL", radius: number("radius", effect.radius), visible: true };
      return {
        type, visible: true, blendMode: "NORMAL", color: color(effect.color ?? "#00000040"), spread: effect.spread ?? 0,
        offset: { x: effect.x ?? 0, y: effect.y ?? 0 }, radius: number("blur", effect.blur ?? 0),
      };
    });

  const MAIN = { min: "MIN", start: "MIN", center: "CENTER", max: "MAX", end: "MAX", space_between: "SPACE_BETWEEN", "space-between": "SPACE_BETWEEN" };
  const CROSS = { min: "MIN", start: "MIN", center: "CENTER", max: "MAX", end: "MAX", baseline: "BASELINE" };
  const SIZING = { fixed: "FIXED", hug: "HUG", fill: "FILL" };

  const setLayout = (node, layout) => {
    if (!("layoutMode" in node)) throw new Refused(`${node.type} can't have auto layout`);
    if (layout === null) {
      node.layoutMode = "NONE";
      return;
    }
    const known = ["direction", "gap", "padding", "align", "wrap", "crossGap"];
    const odd = Object.keys(layout).find((key) => !known.includes(key));
    if (odd) throw new Refused(`layout has no ${odd}. It takes ${known.join(", ")}`);
    if (layout.direction !== undefined || node.layoutMode === "NONE") {
      node.layoutMode = oneOf("direction", layout.direction ?? "vertical", { horizontal: "HORIZONTAL", vertical: "VERTICAL", none: "NONE" });
    }
    if (layout.padding !== undefined) {
      const sides = Array.isArray(layout.padding) ? layout.padding : Array(4).fill(layout.padding);
      if (sides.length !== 4) throw new Refused("padding is a number, or [top, right, bottom, left]");
      ["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"].forEach((side, i) => { node[side] = number("padding", sides[i]); });
    }
    if (layout.align !== undefined) {
      const [main, cross] = Array.isArray(layout.align) ? layout.align : [layout.align, layout.align];
      node.primaryAxisAlignItems = oneOf("align", main, MAIN);
      if (cross !== undefined) node.counterAxisAlignItems = oneOf("align", cross, CROSS);
    }
    if (layout.gap === "space-between") node.primaryAxisAlignItems = "SPACE_BETWEEN";
    else if (layout.gap !== undefined) node.itemSpacing = number("gap", layout.gap);
    if (layout.wrap !== undefined) node.layoutWrap = layout.wrap ? "WRAP" : "NO_WRAP";
    if (layout.crossGap !== undefined) node.counterAxisSpacing = number("crossGap", layout.crossGap);
  };

  const toMeasure = (name, value) => {
    if (value === "auto") return { unit: "AUTO" };
    const percent = /^([\d.-]+)%$/.exec(value)?.[1];
    return percent ? { unit: "PERCENT", value: Number(percent) } : { unit: "PIXELS", value: number(name, value) };
  };

  const setText = async (figma, node, value, find) => {
    if (node.type !== "TEXT") {
      if (!node.text) throw new Refused(`${node.type} has no text. Change the text layer in it.`);
      await loadOwnFonts(figma, node.text);
      node.text.characters = String(value?.text ?? value);
      return;
    }
    const text = typeof value === "string" ? { text: value } : value;
    const known = ["text", "font", "size", "lineHeight", "letterSpacing", "color", "align", "style"];
    const odd = Object.keys(text).find((key) => !known.includes(key));
    if (odd) throw new Refused(`text has no ${odd}. It takes ${known.join(", ")}`);
    await loadOwnFonts(figma, node);
    if (text.font !== undefined) {
      const font = await find.font(text.font);
      await figma.loadFontAsync(font);
      node.fontName = font;
    }
    if (text.text !== undefined) node.characters = String(text.text);
    if (text.style !== undefined) {
      const style = await find.style(text.style, "Text");
      await figma.loadFontAsync(style.fontName);
      await node.setTextStyleIdAsync(style.id);
    }
    if (text.size !== undefined) node.fontSize = number("size", text.size);
    if (text.lineHeight !== undefined) node.lineHeight = toMeasure("lineHeight", text.lineHeight);
    if (text.letterSpacing !== undefined) node.letterSpacing = toMeasure("letterSpacing", text.letterSpacing);
    if (text.color !== undefined) node.fills = await toPaints(figma, text.color, find);
    if (text.align !== undefined) node.textAlignHorizontal = oneOf("align", text.align, { left: "LEFT", center: "CENTER", right: "RIGHT", justified: "JUSTIFIED" });
  };

  const setProperties = (node, values) => {
    if (node.type !== "INSTANCE") throw new Refused(`${node.type} has no component properties`);
    const own = Object.keys(node.componentProperties);
    const next = {};
    for (const [name, value] of Object.entries(values)) {
      const key = own.find((one) => one === name) ?? own.find((one) => one.replace(/#[\d:]+$/, "") === name);
      if (!key) throw new Refused(`${node.name} has no property ${name}. It has ${own.map((one) => one.replace(/#[\d:]+$/, "")).join(", ") || "none"}`);
      next[key] = value;
    }
    node.setProperties(next);
  };

  const PROPS = [
    "name", "x", "y", "width", "height", "rotation", "opacity", "hidden", "absolute", "sizing", "layout", "fills", "fillStyle",
    "stroke", "radius", "effects", "clip", "text", "properties",
  ];

  const setProps = async (figma, node, props, find) => {
    const odd = Object.keys(props).find((key) => !PROPS.includes(key));
    if (odd) throw new Refused(`Layers have no ${odd}. They take ${PROPS.join(", ")}`);
    const need = (field, what) => {
      if (!(field in node)) throw new Refused(`${node.type} can't have ${what}`);
    };
    if (props.name !== undefined) node.name = String(props.name);
    if (props.text !== undefined) await setText(figma, node, props.text, find);
    if (props.properties !== undefined) setProperties(node, props.properties);
    if (props.layout !== undefined) setLayout(node, props.layout);
    if (props.fills !== undefined) {
      need("fills", "fills");
      node.fills = await toPaints(figma, props.fills, find);
    }
    if (props.fillStyle !== undefined) {
      need("fillStyleId", "a fill style");
      await node.setFillStyleIdAsync((await find.style(props.fillStyle, "Paint")).id);
    }
    if (props.stroke !== undefined) {
      need("strokes", "a stroke");
      const stroke = props.stroke;
      if (stroke === null) node.strokes = [];
      else {
        const paint = typeof stroke === "string" ? stroke : stroke.paint;
        if (paint !== undefined) node.strokes = await toPaints(figma, paint, find);
        if (stroke.weight !== undefined) node.strokeWeight = number("weight", stroke.weight);
        if (stroke.align !== undefined) node.strokeAlign = oneOf("align", stroke.align, { inside: "INSIDE", center: "CENTER", outside: "OUTSIDE" });
      }
    }
    if (props.radius !== undefined) {
      if (Array.isArray(props.radius)) {
        need("topLeftRadius", "a radius for each corner");
        if (props.radius.length !== 4) throw new Refused("radius is a number, or [top left, top right, bottom right, bottom left]");
        ["topLeftRadius", "topRightRadius", "bottomRightRadius", "bottomLeftRadius"].forEach((corner, i) => { node[corner] = number("radius", props.radius[i]); });
      } else {
        need("cornerRadius", "a radius");
        node.cornerRadius = number("radius", props.radius);
      }
    }
    if (props.effects !== undefined) {
      need("effects", "effects");
      node.effects = toEffects(props.effects);
    }
    if (props.opacity !== undefined) node.opacity = number("opacity", props.opacity);
    if (props.clip !== undefined) {
      need("clipsContent", "clipping");
      node.clipsContent = Boolean(props.clip);
    }
    if (props.hidden !== undefined) node.visible = !props.hidden;
    if (props.absolute !== undefined) node.layoutPositioning = props.absolute ? "ABSOLUTE" : "AUTO";
    if (props.width !== undefined || props.height !== undefined) {
      if (!node.resize) throw new Refused(`${node.type} can't be resized`);
      // A text keeps growing on the side that isn't given
      if (node.type === "TEXT") {
        await loadOwnFonts(figma, node);
        node.textAutoResize = props.height === undefined ? "HEIGHT" : "NONE";
      }
      node.resize(number("width", props.width ?? node.width), number("height", props.height ?? node.height));
    }
    if (props.sizing !== undefined) {
      if (!Array.isArray(props.sizing) || props.sizing.length !== 2) throw new Refused('sizing is [horizontal, vertical], such as ["fill", "hug"]');
      const [across, down] = props.sizing.map((side) => oneOf("sizing", side, SIZING));
      node.layoutSizingHorizontal = across;
      node.layoutSizingVertical = down;
    }
    if (props.rotation !== undefined) node.rotation = number("rotation", props.rotation);
    if (props.x !== undefined) node.x = number("x", props.x);
    if (props.y !== undefined) node.y = number("y", props.y);
  };

  // --- Making layers ---

  const MAKE = {
    FRAME: "createFrame", RECTANGLE: "createRectangle", ELLIPSE: "createEllipse", LINE: "createLine", TEXT: "createText",
    COMPONENT: "createComponent", SECTION: "createSection", STICKY: "createSticky",
  };

  const make = async (figma, op) => {
    const type = String(op.type ?? (op.children ? "FRAME" : "")).toUpperCase();
    if (type === "INSTANCE") {
      if (!op.component) throw new Refused("An INSTANCE needs component, the id of a component from get_design_system");
      let [main] = await nodesById(figma, [op.component?.id ?? op.component]);
      if (main.type === "COMPONENT_SET") main = main.defaultVariant;
      if (main.type !== "COMPONENT") throw new Refused(`${main.name} isn't a component`);
      return main.createInstance();
    }
    if (type === "SVG") {
      if (typeof op.svg !== "string") throw new Refused("An SVG needs svg, its source");
      return figma.createNodeFromSvg(op.svg);
    }
    const method = MAKE[type];
    if (!method) throw new Refused(`type can be ${[...Object.keys(MAKE), "INSTANCE", "SVG"].join(", ")}, not ${JSON.stringify(op.type)}`);
    if (typeof figma[method] !== "function") throw new Refused(`${type} can't be made in this editor`);
    return figma[method]();
  };

  const OP_KEYS = ["op", "as", "type", "parent", "index", "component", "svg", "children"];

  const TAKES_CHILDREN = "children, such as a frame, a section or a page";

  // --- The tools ---

  const edit = async (figma, { changes, scope, created, deletes, deleted, deadline }) => {
    const find = finders(figma);
    const allowed = new Map(scope.map(({ id, kinds }) => [id, new Set(kinds)]));
    const own = new Set(created);
    const refs = new Map();

    const lookUp = async (id, what) => {
      if (typeof id !== "string") throw new Refused(`${what} must be a layer's id, not ${JSON.stringify(id)}`);
      if (!id.startsWith("$")) return (await nodesById(figma, [id]))[0];
      if (!refs.has(id)) throw new Refused(`${id} isn't the \`as\` of an earlier change in this call`);
      return refs.get(id);
    };

    // First, whether the user allowed all of it, with nothing changed yet
    const outside = new Map();
    const check = (node, kind) => {
      // A layer someone else made isn't the task's to delete for being
      // inside one it made
      if (own.has(node.id)) return;
      for (let at = node; at; at = at.parent) if ((kind !== "delete" && own.has(at.id)) || allowed.get(at.id)?.has(kind)) return;
      const entry = outside.get(node.id) ?? { ...named(node), kinds: [] };
      if (!entry.kinds.includes(kind)) entry.kinds.push(kind);
      outside.set(node.id, entry);
    };
    const doomed = [];
    // What a task's own layer would take with it that isn't its own
    const others = (node) => within(node).filter((one) => !own.has(one.id));
    const isRef = (id) => typeof id === "string" && id.startsWith("$");
    for (const [i, op] of changes.entries()) {
      try {
        if (op.op === "create") {
          if (op.parent === undefined) throw new Refused("create needs parent, the id of the layer or page to put it in");
          if (!isRef(op.parent)) check(await lookUp(op.parent, "parent"), "add");
        } else if (op.op === "set") {
          if (!isRef(op.node)) check(await lookUp(op.node, "node"), "change");
        } else if (op.op === "move") {
          if (!isRef(op.node)) check(await lookUp(op.node, "node"), "change");
          if (!isRef(op.parent)) check(await lookUp(op.parent, "parent"), "add");
        } else if (op.op === "delete") {
          for (const id of op.nodes ?? [op.node]) {
            if (isRef(id)) continue;
            const node = await lookUp(id, "node");
            if (node.type === "PAGE") throw new Refused("Pages can't be deleted here. Ask the user to do it.");
            for (const one of own.has(node.id) ? others(node) : [node]) {
              check(one, "delete");
              doomed.push(one);
            }
          }
        } else {
          throw new Refused(`op can be create, set, move or delete, not ${JSON.stringify(op.op)}`);
        }
      } catch (error) {
        throw error instanceof Refused ? new Refused(`Nothing was changed. Change ${i + 1}: ${error.message}`) : error;
      }
    }
    const count = doomed.reduce((sum, node) => sum + within(node).length, 0);
    const agreed = new Set(deletes);
    const many = count + deleted > MANY && doomed.some((node) => !agreed.has(node.id));
    if (outside.size || many) {
      return { needs: { outside: [...outside.values()], deletes: many ? doomed.map(named) : [], count: many ? count : 0 } };
    }

    const before = new Set(own);
    const going = new Set(doomed.map((node) => node.id));
    const touched = new Map();
    // Layers in the parents that moves take from or put into, as they were
    const orders = {};
    const ordered = (parent) => (orders[parent.id] ??= (parent.children ?? []).filter((one) => !made.has(one.id)).map((one) => one.id));
    const touch = (node, moves = false) => {
      if (moves) ordered(node.parent);
      if (made.has(node.id)) return;
      const entry = touched.get(node.id) ?? { node, before: snapshot(node) };
      if (moves && !entry.place) entry.place = { parent: node.parent.id };
      touched.set(node.id, entry);
    };
    const roots = [];
    const made = new Set();
    const hidden = new Map();
    const gone = [];
    const answer = [];

    const put = (node, parent, index) => {
      if (!parent.appendChild) throw new Refused(`${parent.name} can't hold ${TAKES_CHILDREN}`);
      if (index === undefined) parent.appendChild(node);
      else {
        // Figma counts the layer itself where it was
        const from = node.parent === parent ? parent.children.indexOf(node) : Infinity;
        const to = Math.max(0, number("index", index));
        parent.insertChild(Math.min(from < to ? to + 1 : to, parent.children.length), node);
      }
    };

    const create = async (op, parent, top) => {
      const node = await make(figma, op);
      // Before anything can fail, so it's taken back with the rest
      if (top) roots.push(node.id);
      const claim = () => {
        for (const one of within(node)) {
          made.add(one.id);
          own.add(one.id);
        }
      };
      claim();
      if (node.type === "FRAME" || node.type === "COMPONENT") {
        if (op.svg === undefined) node.fills = [];
      }
      // Beside what's on the page rather than on top of it
      const beside = parent.type === "PAGE" && op.x === undefined && op.y === undefined ? parent.children.filter((one) => one !== node && "width" in one) : [];
      put(node, parent, op.index);
      if (beside.length) {
        node.x = Math.round(Math.max(...beside.map((one) => one.x + one.width)) + 100);
        node.y = Math.round(Math.min(...beside.map((one) => one.y)));
      }
      const props = Object.fromEntries(Object.entries(op).filter(([key]) => !OP_KEYS.includes(key)));
      const { sizing, ...rest } = props;
      await setProps(figma, node, rest, find);
      if (op.children?.length) {
        if (!node.appendChild || node.type === "INSTANCE") throw new Refused(`${node.type} can't hold ${TAKES_CHILDREN}`);
        for (const child of op.children) await create({ ...child }, node, false);
      }
      // Once its children are in, as sizes given or left out decide it
      const lays = node.layoutMode && node.layoutMode !== "NONE" && node.type !== "INSTANCE";
      if (sizing !== undefined) await setProps(figma, node, { sizing }, find);
      else if (lays) {
        node.layoutSizingHorizontal = op.width === undefined ? "HUG" : "FIXED";
        node.layoutSizingVertical = op.height === undefined ? "HUG" : "FIXED";
      }
      claim();
      if (op.as !== undefined) refs.set(`$${String(op.as).replace(/^\$/, "")}`, node);
      if (top || op.as !== undefined) answer.push({ ...(op.as !== undefined ? { as: op.as } : {}), ...named(node) });
      if (made.size % 25 === 0) await breathe();
      return node;
    };

    const inTime = () => {
      if (Date.now() > deadline) throw new Refused("That took too long. Send fewer changes at once.");
    };

    const entry = () => ({
      orders,
      made: [...made],
      nodes: [...touched.values()].map(({ node, before, place }) => ({
        id: node.id,
        before,
        after: node.removed ? {} : snapshot(node),
        ...(place ? { place: { ...place, now: node.parent?.id } } : {}),
      })),
    });

    let at = 0;
    try {
      for (const op of changes) {
        at++;
        inTime();
        if (op.op === "create") {
          await create(op, await lookUp(op.parent, "parent"), true);
        } else if (op.op === "set") {
          const node = await lookUp(op.node, "node");
          const { op: _, node: __, ...props } = op;
          touch(node);
          // A new layout or size moves what's in it
          if ((props.layout !== undefined || props.width !== undefined || props.height !== undefined) && node.type !== "INSTANCE") {
            for (const child of node.children ?? []) touch(child);
          }
          await setProps(figma, node, props, find);
        } else if (op.op === "move") {
          const node = await lookUp(op.node, "node");
          const parent = await lookUp(op.parent, "parent");
          if (node.type === "PAGE") throw new Refused("Pages can't be moved here");
          // Figma removes a group with its last layer
          if (["GROUP", "BOOLEAN_OPERATION", "COMPONENT_SET"].includes(node.parent.type) && node.parent.children.length === 1 && node.parent !== parent) {
            throw new Refused(`${node.name} is the last layer in ${node.parent.name}, which would go with it. Move ${node.parent.name} instead.`);
          }
          touch(node, true);
          ordered(parent);
          put(node, parent, op.index);
          const { op: _, node: __, parent: ___, index: ____, ...props } = op;
          await setProps(figma, node, props, find);
        } else {
          for (const id of op.nodes ?? [op.node]) {
            const node = await lookUp(id, "node");
            if (own.has(node.id) && others(node).some((one) => !going.has(one.id))) {
              throw new Refused(`${node.name} has layers in it that this task didn't make. Move them out first.`);
            }
            touch(node);
            node.visible = false;
            hidden.set(node.id, node);
          }
        }
      }
      inTime();
    } catch (error) {
      await revert(figma, entry(), false);
      throw new Refused(`Nothing was changed. Change ${at}: ${error?.message ?? error}`);
    }

    const journal = entry();
    const removed = [];
    for (const node of hidden.values()) {
      if (node.removed) continue;
      // The task's own layers were never the user's to lose
      if (own.has(node.id) && !others(node).length) {
        gone.push(...within(node).map((one) => one.id));
        node.remove();
      } else removed.push(named(node));
    }
    try {
      figma.commitUndo();
    } catch {}
    const changed = journal.nodes.filter((one) => !before.has(one.id) && !hidden.has(one.id) && (one.place || !same(one.before, one.after))).map(({ id }) => named(touched.get(id).node));
    return {
      journal,
      added: roots.filter((id) => !gone.includes(id)).map((id) => answer.find((one) => one.id === id)).map(({ id, name, type }) => ({ id, name, type })),
      changed,
      removed,
      removedCount: many ? 0 : count,
      gone,
      made: [...made],
      created: answer.filter(({ id }) => !gone.includes(id)),
      nodeIds: [...roots, ...changed.map(({ id }) => id)].filter((id) => !gone.includes(id)),
    };
  };

  const undo = async (figma, { journal, client }) => {
    const left = new Map();
    const made = new Set(journal.flatMap((entry) => entry.made));
    for (const entry of [...journal].reverse()) {
      for (const node of await revert(figma, entry, true, made)) left.set(node.id, node);
    }
    // One edit may not find what the next one left, and the rest still put
    // the layer back as it was
    const first = new Map();
    for (const one of journal.flatMap((entry) => entry.nodes)) if (!first.has(one.id)) first.set(one.id, one);
    for (const id of left.keys()) {
      const node = await figma.getNodeByIdAsync(id);
      const was = first.get(id);
      const back = node && was && same(snapshot(node), was.before) && (!was.place || was.place.parent === node.parent?.id);
      if (!node || (back && !made.has(id))) left.delete(id);
    }
    try {
      figma.commitUndo();
    } catch {}
    const count = left.size;
    figma.notify(count ? `Undid ${client}'s changes, except to ${count} ${count === 1 ? "layer" : "layers"} edited since` : `Undid ${client}'s changes`);
    return { left: [...left.values()] };
  };

  const keep = async (figma, { ids }) => {
    let kept = 0;
    for (const id of ids) {
      const node = await figma.getNodeByIdAsync(id);
      if (!node || node.removed) continue;
      // Someone showed it again since, so they want it
      if (node.visible) kept++;
      else node.remove();
    }
    if (ids.length) {
      try {
        figma.commitUndo();
      } catch {}
    }
    return { kept };
  };

  // The layers an agent wants to work in, for the card to name
  const areas = async (figma, { ids }) => ({ areas: (await nodesById(figma, ids)).map(named) });

  return { edit, undo, keep, areas };
}
