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

  const exact = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  // Figma keeps numbers in less detail than JavaScript, so scaling a layer
  // there and back is a hair off
  const same = (a, b) => {
    if (typeof a === "number" && typeof b === "number") return Math.abs(a - b) < 0.001;
    if (typeof a !== "object" || typeof b !== "object" || !a || !b) return a === b;
    const keys = Object.keys(a);
    return Array.isArray(a) === Array.isArray(b) && keys.length === Object.keys(b).length && keys.every((key) => Object.hasOwn(b, key) && same(a[key], b[key]));
  };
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
    // FigJam's, a connector's ends after its line, which decides what they take
    "isWideWidth", "shapeType", "connectorLineType", "connectorStart", "connectorEnd", "connectorStartStrokeCap",
    "connectorEndStrokeCap", "code", "codeLanguage",
    "isSkippedSlide",
  ];
  const ENDS = ["connectorLineType", "connectorStart", "connectorEnd"];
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
  // Of the text in sticky notes, shapes, connectors and table cells
  const LABEL_RUN = RUN.filter(([key]) => ["fontName", "fontSize", "letterSpacing", "textCase", "textDecoration", "hyperlink", "fills"].includes(key));
  // What FigJam writes in, for a text that has no font yet
  const FIGJAM_FONT = { family: "Inter", style: "Medium" };
  const CODE_FONT = { family: "Source Code Pro", style: "Medium" };

  const flows = (node) => node.parent?.layoutMode && node.parent.layoutMode !== "NONE" && node.layoutPositioning !== "ABSOLUTE";

  // Slides and Buzz lay these out themselves, and a connector goes where its
  // ends are
  const placed = (node) => ["SLIDE_ROW", "SLIDE_GRID"].includes(node.parent?.type) || node.type === "CONNECTOR";

  const labelOf = (text) => ({
    characters: text.characters,
    runs: text.characters ? plain(text.getStyledTextSegments(LABEL_RUN.map(([key]) => key))) : [],
  });

  const cellsOf = (table) =>
    Array.from({ length: table.numRows }, (_, row) =>
      Array.from({ length: table.numColumns }, (_, column) => {
        const cell = table.cellAt(row, column);
        return { ...labelOf(cell.text), fills: plain(cell.fills) };
      }),
    );

  const isAsset = (node) => window.figma.editorType === "buzz" && node.parent?.type === "SLIDE_ROW";

  // What an edit may change in a layer. Leaves out what follows from
  // something else, like where auto layout puts it, which comes back on its
  // own
  const snapshot = (node) => {
    const out = {};
    for (const key of LOOKS) {
      // Figma's, the slide's number
      if (key === "name" && node.type === "SLIDE") continue;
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
      out.label = labelOf(node.text);
    }
    if (node.type === "TABLE") out.cells = cellsOf(node);
    if (node.getSlideTransition) {
      const { style, timing, ...rest } = plain(node.getSlideTransition());
      // Without a style, Figma won't take the others back
      out.transition = style === "NONE" ? { style, timing } : { style, timing, ...rest };
    }
    if (isAsset(node)) {
      const asset = window.figma.buzz.getBuzzAssetTypeForNode(node);
      // Figma won't make it custom again
      if (asset && asset !== "CUSTOM") out.asset = asset;
    }
    if (node.type === "INSTANCE") {
      out.properties = Object.fromEntries(Object.entries(node.componentProperties ?? {}).map(([key, { value }]) => [key, value]));
    }
    if ("rotation" in node) out.rotation = node.rotation;
    if ("x" in node && !flows(node) && !placed(node)) Object.assign(out, { x: node.x, y: node.y });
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
    else if (!isMixed(node.fontName)) await loadFonts(figma, [node.fontName.family ? node.fontName : FIGJAM_FONT]);
  };

  const restoreLabel = async (figma, text, before) => {
    await loadOwnFonts(figma, text);
    await loadFonts(figma, before.runs.map((run) => run.fontName));
    text.characters = before.characters;
    for (const run of before.runs) for (const [name, set] of LABEL_RUN) if (run[name] !== undefined) text[set](run.start, run.end, run[name]);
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
          await restoreLabel(figma, node.text, value);
        } else if (key === "cells") {
          // Edits only add rows and columns, at the end
          while (node.numRows > value.length) node.removeRow(node.numRows - 1);
          while (node.numColumns > value[0].length) node.removeColumn(node.numColumns - 1);
          for (const [row, cells] of value.entries()) {
            for (const [column, { fills, ...label }] of cells.entries()) {
              const cell = node.cellAt(row, column);
              if (!same(labelOf(cell.text), label)) await restoreLabel(figma, cell.text, label);
              if (!same(plain(cell.fills), fills)) cell.fills = fills;
            }
          }
        } else if (key === "code") {
          await loadFonts(figma, [CODE_FONT]);
          node.code = value;
        } else if (key === "transition") {
          node.setSlideTransition({ duration: 0.3, curve: "EASE_OUT", ...value });
        } else if (key === "asset") {
          figma.buzz.setBuzzAssetTypeForNode(node, value);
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

  const slidesOf = (node) => (node.type === "SLIDE_ROW" ? node.children : [node]).filter((one) => one.type === "SLIDE");

  const named = (node) => ({ id: node.id, name: node.name, type: node.type });

  // Undoes one entry. `careful` leaves alone what changed since, and
  // `made` has every layer the task made
  const revert = async (figma, entry, careful, made = new Set(entry.made)) => {
    const left = new Map();
    const nodes = new Map();
    // As undoing starts, before putting one layer back moves those in it
    const found = new Map();
    for (const { id } of entry.nodes) {
      const node = await figma.getNodeByIdAsync(id);
      // Someone removed it since, which stands
      if (!node || node.removed) continue;
      await pageOf(node)?.loadAsync?.();
      nodes.set(id, node);
      found.set(id, snapshot(node));
    }
    const failed = [];
    // Puts back those of the changed properties `picked` takes
    const putBack = async (picked) => {
      for (const { id, before, after } of entry.nodes) {
        const node = nodes.get(id);
        if (!node || node.removed) continue;
        const now = snapshot(node);
        const keys = Object.keys(before).filter((key) => {
          if (!picked(key) || exact(before[key], now[key])) return false;
          // A size or place that followed from the edit has no value after it
          const was = found.get(id)[key];
          // Not the edit's, unless undoing it changed it, as moving a slide
          // back takes its transition
          if (exact(before[key], after[key]) && exact(was, now[key])) return false;
          if (careful && after[key] !== undefined && was !== undefined && !same(was, after[key])) {
            left.set(id, named(node));
            return false;
          }
          return true;
        });
        for (const key of await restore(figma, node, before, keys)) failed.push({ id, node, key, value: before[key] });
      }
      await breathe();
    };
    // While what the edit joined them to is still there
    await putBack((key) => ENDS.includes(key));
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
    await putBack((key) => !ENDS.includes(key) && !GEOMETRY.includes(key));
    await putBack((key) => GEOMETRY.includes(key));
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

  const fetchImage = async (figma, link) => {
    let timer;
    const late = new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Refused(`${link} took too long to load`)), 10000);
    });
    try {
      return (await Promise.race([figma.createImageAsync(link), late])).hash;
    } catch (error) {
      throw error instanceof Refused ? error : new Refused(`Figma couldn't load the image ${link}: ${error?.message ?? error}`);
    } finally {
      clearTimeout(timer);
    }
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
        const imageHash = /^https?:/.test(item.image) ? await fetchImage(figma, item.image) : item.image;
        paints.push({ type: "IMAGE", imageHash, scaleMode: oneOf("fit", item.fit ?? "fill", { fill: "FILL", fit: "FIT", crop: "CROP", tile: "TILE" }) });
      } else {
        throw new Refused(`A fill is a color like "#0D99FF", { variable }, { gradient, stops } or { image }, its link, not ${JSON.stringify(item)}`);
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

  // The text in a sticky note, a shape, a connector or a table's cell
  const setLabel = async (figma, label, value, find) => {
    const text = typeof value === "object" ? value : { text: value };
    const known = ["text", "font", "size", "color"];
    const odd = Object.keys(text).find((key) => !known.includes(key));
    if (odd) throw new Refused(`This text has no ${odd}. It takes ${known.join(", ")}`);
    await loadOwnFonts(figma, label);
    if (text.text !== undefined) label.characters = String(text.text);
    if (!label.characters) return;
    if (text.font !== undefined) {
      const font = await find.font(text.font);
      await figma.loadFontAsync(font);
      label.fontName = font;
    }
    if (text.size !== undefined) label.fontSize = number("size", text.size);
    if (text.color !== undefined) label.fills = await toPaints(figma, text.color, find);
  };

  const setText = async (figma, node, value, find) => {
    if (node.type !== "TEXT") {
      if (!node.text) throw new Refused(`${node.type} has no text. Change the text layer in it.`);
      await setLabel(figma, node.text, value, find);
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

  // --- FigJam, Slides and Buzz ---

  const names = (list) => Object.fromEntries(list.map((name) => [name.toLowerCase(), name]));
  const SHAPES = {
    ...names([
      "SQUARE", "ELLIPSE", "DIAMOND", "TRIANGLE_UP", "TRIANGLE_DOWN", "ROUNDED_RECTANGLE", "PARALLELOGRAM_RIGHT", "PARALLELOGRAM_LEFT",
      "TRAPEZOID", "PREDEFINED_PROCESS", "SHIELD", "DOCUMENT_SINGLE", "DOCUMENT_MULTIPLE", "MANUAL_INPUT", "HEXAGON", "CHEVRON",
      "PENTAGON", "OCTAGON", "STAR", "PLUS", "ARROW_LEFT", "ARROW_RIGHT", "SUMMING_JUNCTION", "OR", "SPEECH_BUBBLE", "INTERNAL_STORAGE",
    ]),
    database: "ENG_DATABASE", queue: "ENG_QUEUE", file: "ENG_FILE", folder: "ENG_FOLDER",
  };
  const LINES = names(["ELBOWED", "STRAIGHT", "CURVED"]);
  const CAPS = {
    none: "NONE", arrow: "ARROW_LINES", filled_arrow: "ARROW_EQUILATERAL", triangle: "TRIANGLE_FILLED", diamond: "DIAMOND_FILLED",
    circle: "CIRCLE_FILLED", ...names(["ERD_ZERO_OR_ONE", "ERD_EXACTLY_ONE", "ERD_ZERO_OR_MORE", "ERD_ONE_OR_MORE", "ERD_ONE", "ERD_MANY"]),
  };
  const LANGUAGES = names([
    "TYPESCRIPT", "CPP", "RUBY", "CSS", "JAVASCRIPT", "HTML", "JSON", "GRAPHQL", "PYTHON", "GO", "SQL", "SWIFT", "KOTLIN", "RUST", "BASH",
    "PLAINTEXT", "DART",
  ]);
  const CURVES = names(["EASE_IN", "EASE_OUT", "EASE_IN_AND_OUT", "LINEAR", "GENTLE", "QUICK", "BOUNCY", "SLOW"]);

  const setConnector = async (node, { line, from, to, ends }, find) => {
    if (line !== undefined) node.connectorLineType = oneOf("line", line, LINES);
    // A straight line only goes to the middle, and others to the best side
    const magnet = node.connectorLineType === "STRAIGHT" ? "CENTER" : "AUTO";
    for (const [name, end, key] of [["from", from, "connectorStart"], ["to", to, "connectorEnd"]]) {
      if (typeof end === "string") node[key] = { endpointNodeId: (await find.layer(end, name)).id, magnet };
      else if (end !== undefined) node[key] = { position: { x: number(`${name}'s x`, end?.x), y: number(`${name}'s y`, end?.y) } };
      else if (line !== undefined && node[key].magnet) node[key] = { endpointNodeId: node[key].endpointNodeId, magnet };
    }
    if (ends !== undefined) {
      if (!Array.isArray(ends) || ends.length !== 2) throw new Refused('ends is [start, end], such as ["none", "arrow"]');
      [node.connectorStartStrokeCap, node.connectorEndStrokeCap] = ends.map((cap) => oneOf("ends", cap, CAPS));
    }
  };

  // From the top left, adding the rows and columns it needs. null leaves a
  // cell as it is
  const setCells = async (figma, node, cells, find) => {
    if (!Array.isArray(cells) || !cells.length || !cells.every(Array.isArray)) throw new Refused("cells is a list of rows, each a list of texts");
    while (node.numRows < cells.length) node.insertRow(node.numRows);
    while (node.numColumns < Math.max(...cells.map((row) => row.length))) node.insertColumn(node.numColumns);
    for (const [row, values] of cells.entries()) {
      for (const [column, value] of values.entries()) {
        if (value === null) continue;
        const cell = node.cellAt(row, column);
        const { fills, ...text } = typeof value === "object" ? value : { text: value };
        if (Object.keys(text).length) await setLabel(figma, cell.text, text, find);
        if (fills !== undefined) cell.fills = await toPaints(figma, fills, find);
      }
    }
  };

  const setTransition = (node, value) => {
    const { style = "none", duration = 0.3, curve = "ease_out", delay } = typeof value === "string" ? { style: value } : (value ?? {});
    try {
      node.setSlideTransition({
        style: String(style).toUpperCase(),
        duration: number("duration", duration),
        curve: oneOf("curve", curve, CURVES),
        timing: delay === undefined ? { type: "ON_CLICK" } : { type: "AFTER_DELAY", delay: number("delay", delay) },
      });
    } catch (error) {
      throw error instanceof Refused ? error : new Refused(`transition is { style, duration, curve, delay }: ${error?.message ?? error}`);
    }
  };

  const PROPS = [
    "name", "x", "y", "width", "height", "rotation", "opacity", "hidden", "absolute", "sizing", "layout", "fills", "fillStyle",
    "stroke", "radius", "effects", "clip", "text", "properties", "shape", "wide", "line", "from", "to", "ends", "cells", "code", "language",
    "skipped", "transition", "asset", "fit",
  ];

  const setProps = async (figma, node, props, find) => {
    const odd = Object.keys(props).find((key) => !PROPS.includes(key));
    if (odd) throw new Refused(`Layers have no ${odd}. They take ${PROPS.join(", ")}`);
    const need = (field, what) => {
      if (!(field in node)) throw new Refused(`${node.type} can't have ${what}`);
    };
    if (props.shape !== undefined) {
      need("shapeType", "a shape");
      node.shapeType = oneOf("shape", props.shape, SHAPES);
    }
    if (["line", "from", "to", "ends"].some((key) => props[key] !== undefined)) {
      need("connectorLineType", "line, from, to or ends");
      await setConnector(node, props, find);
    }
    if (props.wide !== undefined) {
      need("isWideWidth", "wide");
      node.isWideWidth = Boolean(props.wide);
    }
    if (props.cells !== undefined) {
      need("numRows", "cells");
      await setCells(figma, node, props.cells, find);
    }
    if (props.code !== undefined) {
      need("code", "code");
      await loadFonts(figma, [CODE_FONT]);
      node.code = String(props.code);
    }
    if (props.language !== undefined) {
      need("codeLanguage", "a language");
      node.codeLanguage = oneOf("language", props.language, LANGUAGES);
    }
    if (props.skipped !== undefined) {
      need("isSkippedSlide", "skipped");
      node.isSkippedSlide = Boolean(props.skipped);
    }
    if (props.transition !== undefined) {
      need("setSlideTransition", "a transition");
      setTransition(node, props.transition);
    }
    if (props.asset !== undefined || props.fit !== undefined) {
      if (!isAsset(node)) throw new Refused("asset and fit are for Buzz's assets, the frames in its rows");
      if (props.asset !== undefined) figma.buzz.setBuzzAssetTypeForNode(node, String(props.asset).toUpperCase());
      if (props.fit !== undefined) {
        if (!Array.isArray(props.fit) || props.fit.length !== 2) throw new Refused("fit is [width, height]");
        figma.buzz.smartResize(node, number("width", props.fit[0]), number("height", props.fit[1]));
      }
    }
    // Figma names a slide by its number
    if (props.name !== undefined && node.type !== "SLIDE") node.name = String(props.name);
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
    COMPONENT: "createComponent", SECTION: "createSection", STAR: "createStar", POLYGON: "createPolygon", STICKY: "createSticky",
    SHAPE: "createShapeWithText", CONNECTOR: "createConnector", TABLE: "createTable", CODE: "createCodeBlock", SLIDE: "createSlide",
  };

  const make = async (figma, op, parent, find) => {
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
    if (type === "COPY") {
      if (op.of === undefined) throw new Refused("A COPY needs of, the id of the layer to copy");
      const node = await find.layer(op.of, "of");
      if (["PAGE", "SLIDE_ROW", "SLIDE_GRID"].includes(node.type)) throw new Refused(`${node.type} can't be copied. Copy what's in it.`);
      return node.clone();
    }
    if (type === "ROW") {
      if (figma.editorType === "slides") return figma.createSlideRow();
      if (figma.editorType === "buzz") return figma.createCanvasRow();
    }
    if (figma.editorType === "buzz" && (type === "ASSET" || (type === "FRAME" && LAID_OUT.includes(parent.type)))) return figma.buzz.createFrame();
    // As many as it needs, rather than Figma's two by two and empty
    if (type === "TABLE" && figma.createTable && Array.isArray(op.cells)) return figma.createTable(op.cells.length || 1, Math.max(1, ...op.cells.map((row) => row?.length || 1)));
    const method = MAKE[type];
    if (!method) throw new Refused(`type can be ${[...Object.keys(MAKE), "ROW", "ASSET", "INSTANCE", "SVG", "COPY"].join(", ")}, not ${JSON.stringify(op.type)}`);
    if (typeof figma[method] !== "function") throw new Refused(`${type} can't be made in this editor`);
    return figma[method]();
  };

  const OP_KEYS = ["op", "as", "type", "parent", "index", "component", "svg", "children", "of", "layers"];
  const LAID_OUT = ["SLIDE_ROW", "SLIDE_GRID"];
  const gridOf = (page) => page.children.find((one) => one.type === "SLIDE_GRID");

  const TAKES_CHILDREN = "children, such as a frame, a section or a page";

  // --- The tools ---

  const edit = async (figma, { changes, scope, created, deletes, deleted, deadline }) => {
    const find = finders(figma);
    const allowed = new Map(scope.map(({ id, kinds }) => [id, new Set(kinds)]));
    const own = new Set(created);
    // Where layers go without a parent, if the user allowed one place
    if (scope.length === 1) changes = changes.map((op) => (op.op === "create" && op.parent === undefined ? { ...op, parent: scope[0].id } : op));
    const refs = new Map();

    const lookUp = async (id, what) => {
      if (typeof id !== "string") throw new Refused(`${what} must be a layer's id, not ${JSON.stringify(id)}`);
      if (!id.startsWith("$")) return (await nodesById(figma, [id]))[0];
      if (!refs.has(id)) throw new Refused(`${id} isn't the \`as\` of an earlier change in this call`);
      return refs.get(id);
    };
    find.layer = lookUp;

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
          if (op.parent !== undefined && !isRef(op.parent)) check(await lookUp(op.parent, "parent"), "add");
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
    // `follows` is for a layer Figma may move along with another
    const touch = (node, moves = false, follows = false) => {
      if (moves) ordered(node.parent);
      if (made.has(node.id)) return;
      const entry = touched.get(node.id) ?? { node, before: snapshot(node) };
      if (moves && !entry.place) entry.place = { parent: node.parent.id, ...(follows ? { follows } : {}) };
      touched.set(node.id, entry);
    };
    const roots = [];
    const made = new Set();
    const copies = new Map();
    const hidden = new Map();
    const gone = [];
    const answer = [];

    // Rows go in the grid of Slides and Buzz, and slides and assets in rows
    const put = (node, parent, index) => {
      const laidOut = node.type === "SLIDE" || (window.figma.editorType === "buzz" && isAsset(node));
      if (node.type === "SLIDE_ROW") {
        if (parent.type === "PAGE") parent = gridOf(parent);
        if (parent?.type !== "SLIDE_GRID") throw new Refused("A row's parent is the page");
        if (index === undefined && node.parent === parent) return;
      } else if (laidOut && parent.type === "PAGE") {
        // At the end, where Figma made it
        if (index === undefined) return;
        parent = node.parent;
      } else if (LAID_OUT.includes(parent.type) && (parent.type === "SLIDE_GRID" || (node.type !== "SLIDE" && window.figma.editorType === "slides"))) {
        throw new Refused(parent.type === "SLIDE_GRID" ? "Put it in a row, or in the page for the end" : `Put ${node.type} in a slide rather than in a row`);
      } else if (node.type === "SLIDE" && parent.type !== "SLIDE_ROW") throw new Refused("A slide's parent is a row, or the page for the end");
      if (parent.type === "SLIDE_ROW" && !["SLIDE", "FRAME", "COMPONENT", "INSTANCE"].includes(node.type)) throw new Refused(`Put ${node.type} in an asset rather than in a row`);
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
      const node = await make(figma, op, parent, find);
      if (op.of !== undefined && parent.type === "PAGE") {
        // A slide's or an asset's copy comes after it and its earlier copies
        const source = await find.layer(op.of, "of");
        if (source.parent.type === "SLIDE_ROW") {
          parent = source.parent;
          const rest = parent.children.filter((one) => one !== node);
          const last = Math.max(rest.indexOf(source), rest.indexOf(copies.get(source.id)));
          copies.set(source.id, node);
          op = { ...op, index: op.index ?? last + 1 };
        }
      }
      // Before anything can fail, so it's taken back with the rest
      if (top) roots.push(node.id);
      const claim = () => {
        for (const one of within(node)) {
          made.add(one.id);
          own.add(one.id);
        }
        // Figma makes a row for the first slide, which goes with it
        if (node.parent?.type === "SLIDE_ROW" && node.parent.children.length === 1) own.add(node.parent.id);
      };
      claim();
      const copy = op.of !== undefined;
      if ((node.type === "FRAME" || node.type === "COMPONENT") && op.svg === undefined && !copy && !isAsset(node)) node.fills = [];
      // Beside what's on the page rather than on top of it
      const beside = parent.type === "PAGE" && node.type !== "CONNECTOR" && !LAID_OUT.includes(node.parent?.type) && node.type !== "SLIDE_ROW" && op.x === undefined && op.y === undefined ? parent.children.filter((one) => one !== node && "width" in one && one.type !== "SLIDE_GRID") : [];
      put(node, parent, op.index);
      if (beside.length) {
        node.x = Math.round(Math.max(...beside.map((one) => one.x + one.width)) + 100);
        node.y = Math.round(Math.min(...beside.map((one) => one.y)));
      }
      const props = Object.fromEntries(Object.entries(op).filter(([key]) => !OP_KEYS.includes(key)));
      const { sizing, ...rest } = props;
      await setProps(figma, node, rest, find);
      for (const [name, own] of Object.entries(copy ? (op.layers ?? {}) : {})) {
        const [layer] = within(node).filter((one) => one !== node && one.name === name);
        if (!layer) throw new Refused(`The copy has no layer named ${name}. It has ${within(node).slice(1, 30).map((one) => one.name).join(", ")}`);
        await setProps(figma, layer, own, find);
      }
      if (op.children?.length) {
        if (!node.appendChild || node.type === "INSTANCE") throw new Refused(`${node.type} can't hold ${TAKES_CHILDREN}`);
        for (const child of op.children) await create({ ...child }, node, false);
      }
      // Once its children are in, as sizes given or left out decide it
      const lays = !copy && !isAsset(node) && node.type !== "SLIDE" && node.layoutMode && node.layoutMode !== "NONE" && node.type !== "INSTANCE";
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
          // Figma puts a connector above what it joins
          const joins = props.from !== undefined || props.to !== undefined;
          touch(node, joins, joins);
          // A new layout or size moves what's in it
          if (props.asset !== undefined || props.fit !== undefined) for (const one of within(node)) touch(one);
          if ((props.layout !== undefined || props.width !== undefined || props.height !== undefined) && node.type !== "INSTANCE") {
            for (const child of node.children ?? []) touch(child);
          }
          await setProps(figma, node, props, find);
        } else if (op.op === "move") {
          const node = await lookUp(op.node, "node");
          const parent = op.parent === undefined ? node.parent : await lookUp(op.parent, "parent");
          if (node.type === "PAGE") throw new Refused("Pages can't be moved here");
          // Figma removes a group with its last layer
          if (["GROUP", "BOOLEAN_OPERATION", "COMPONENT_SET", "SLIDE_ROW"].includes(node.parent.type) && node.parent.children.length === 1 && node.parent !== parent) {
            throw new Refused(`${node.name} is the last layer in ${node.parent.name}, which would go with it. Move ${node.parent.name} instead.`);
          }
          touch(node, true);
          for (const connector of node.attachedConnectors ?? []) touch(connector, true, true);
          ordered(node.type === "SLIDE_ROW" ? node.parent : parent);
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
            // Figma still shows a hidden slide, but not a skipped one
            for (const slide of slidesOf(node)) {
              touch(slide);
              slide.isSkippedSlide = true;
            }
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
    const changed = journal.nodes.filter((one) => !before.has(one.id) && !hidden.has(one.id) && ((one.place && !one.place.follows) || !same(one.before, one.after))).map(({ id }) => named(touched.get(id).node));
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
      if (node.visible || slidesOf(node).some((slide) => !slide.isSkippedSlide)) {
        node.visible = true;
        kept++;
      }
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
