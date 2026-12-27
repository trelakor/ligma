// Runs in a Figma tab, put there by page.rs on an agent's first call.
// Answers Ligma MCP's calls against Figma's console plugin API,
// `window.figma`. Reading is here, and changing files in edit.js:
//
// - `start({ id, key, tool, args })` begins a call and returns "ok",
//   "loading" while file `key` isn't drawn, "unavailable" without a plugin
//   API, or "closed" once that API is gone for good
//   A call started twice, as Ligma tries again when it hears nothing, runs
//   once, and not after `until`, when Ligma has given up on starting it
// - `take(id)` returns the answer as JSON text once there is one, else null:
//   `{ result }` or `{ error }`. It stays until `done(id)`, as Ligma may not
//   have got it
// - `busy()` is true while calls run and shortly after, so the tab isn't
//   frozen or put to sleep between them
(() => {
  if (window.__ligmaAgent) return;
  const BUSY_FOR = 60 * 1000;
  // Layers one answer describes. Past it, layers say how many children they
  // have, to be read next
  const MAX_NODES = 250;
  const MAX_TEXT = 2000;
  // Longest side of a screenshot in pixels, as AI models scale larger ones down
  const MAX_SIDE = 1568;
  // Of the files one export saves, in bytes
  const MAX_EXPORT = 40 * 1024 * 1024;

  const answers = new Map();
  const started = new Set();
  let running = 0;
  let lastUsed = 0;

  // A hidden tab holds back timers, but not messages
  const turns = new MessageChannel();
  const waiting = [];
  turns.port1.onmessage = () => waiting.shift()?.();
  const breathe = () =>
    new Promise((resolve) => {
      waiting.push(resolve);
      turns.port2.postMessage(0);
    });

  const alive = (api) => {
    try {
      return api != null && api.currentPage != null;
    } catch {
      return false;
    }
  };
  const host = (window.__ligmaPluginHost ??= (__FIND_HOST__)());
  // A plugin's end closes the API. Figma's own code makes a new one, as in
  // plugins.rs
  const current = () => {
    if (window.figma != null && !alive(window.figma) && host?.isConsole()) {
      host.close();
      host.reset();
    }
    return window.figma;
  };

  class Refused extends Error {}

  const round = (value) => Math.round(value * 100) / 100;
  const isMixed = (value) => typeof value === "symbol";
  const clip = (text) => (text.length > MAX_TEXT ? `${text.slice(0, MAX_TEXT)}… (${text.length} characters)` : text);

  const hex = ({ r, g, b, a = 1 }, opacity = 1) => {
    const byte = (value) => Math.round(value * 255).toString(16).padStart(2, "0");
    const alpha = a * opacity;
    return `#${byte(r)}${byte(g)}${byte(b)}${alpha < 0.999 ? byte(alpha) : ""}`;
  };

  // Names of the variables and styles layers use, looked up once per call
  const lookups = (figma) => {
    const names = new Map();
    const once = (id, find) => {
      if (!names.has(id)) names.set(id, find().then((found) => found?.name ?? null, () => null));
      return names.get(id);
    };
    return {
      variable: (alias) => (alias?.id && figma.variables ? once(alias.id, () => figma.variables.getVariableByIdAsync(alias.id)) : null),
      // The kind of post or ad it is, in Buzz
      asset: (node) => (figma.editorType === "buzz" && node.parent?.type === "SLIDE_ROW" ? figma.buzz.getBuzzAssetTypeForNode(node)?.toLowerCase() : undefined),
      collection: (id) => figma.variables?.getVariableCollectionByIdAsync(id).catch(() => null) ?? null,
      style: (id) => (id && !isMixed(id) && figma.getStyleByIdAsync ? once(id, () => figma.getStyleByIdAsync(id)) : null),
    };
  };

  const paints = async (list, names) => {
    if (isMixed(list)) return "mixed";
    if (!Array.isArray(list)) return undefined;
    const out = [];
    for (const paint of list) {
      if (paint.visible === false) continue;
      if (paint.type === "SOLID") {
        const color = hex(paint.color, paint.opacity);
        const variable = await names.variable(paint.boundVariables?.color);
        out.push(variable ? { color, variable } : color);
      } else if (paint.type.startsWith("GRADIENT_")) {
        const [across, down] = paint.gradientTransform?.[0] ?? [];
        const angle = paint.type === "GRADIENT_LINEAR" && across !== undefined ? (Math.round((Math.atan2(down, across) * 180) / Math.PI) + 450) % 360 : undefined;
        out.push({
          gradient: paint.type.slice(9).toLowerCase(),
          ...(angle === undefined ? {} : { angle }),
          stops: paint.gradientStops.map((stop) => `${hex(stop.color, paint.opacity)} ${round(stop.position * 100)}%`),
        });
      } else if (paint.type === "IMAGE") {
        out.push({ image: paint.imageHash, fit: paint.scaleMode.toLowerCase() });
      } else {
        out.push({ paint: paint.type.toLowerCase() });
      }
    }
    return out.length ? out : undefined;
  };

  const effects = (list) => {
    if (!Array.isArray(list)) return undefined;
    const out = list
      .filter((effect) => effect.visible !== false)
      .map((effect) => {
        const kind = effect.type.toLowerCase();
        if (!kind.endsWith("shadow")) return { kind, radius: effect.radius };
        const { offset, radius, spread, color } = effect;
        return { kind, x: offset.x, y: offset.y, blur: radius, ...(spread ? { spread } : {}), color: hex(color) };
      });
    return out.length ? out : undefined;
  };

  // A number, with the variable it comes from if there's one
  const size = async (node, field, names) => {
    const variable = await names.variable(node.boundVariables?.[field]);
    return variable ? { value: round(node[field]), variable } : node[field];
  };
  const alike = (list) => list.every((one) => JSON.stringify(one) === JSON.stringify(list[0]));

  const layout = async (node, names) => {
    if (!node.layoutMode || node.layoutMode === "NONE") return undefined;
    const of = (field) => size(node, field, names);
    const pad = await Promise.all(["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"].map(of));
    const out = { direction: node.layoutMode.toLowerCase(), padding: alike(pad) ? pad[0] : pad };
    if (node.layoutMode === "GRID") {
      return { ...out, rows: node.gridRowCount, columns: node.gridColumnCount, rowGap: await of("gridRowGap"), columnGap: await of("gridColumnGap") };
    }
    out.gap = node.primaryAxisAlignItems === "SPACE_BETWEEN" ? "space-between" : await of("itemSpacing");
    out.align = [node.primaryAxisAlignItems, node.counterAxisAlignItems].map((side) => side.toLowerCase());
    if (node.layoutWrap === "WRAP") Object.assign(out, { wrap: true, crossGap: node.counterAxisSpacing === null ? node.itemSpacing : await of("counterAxisSpacing") });
    return out;
  };

  // What a click does in a prototype, as edit takes it
  const click = (node) => {
    const action = node.reactions?.find(({ trigger }) => trigger?.type === "ON_CLICK")?.actions?.[0];
    if (action?.type === "BACK") return { back: true };
    if (action?.type === "URL") return { link: action.url };
    if (action?.type !== "NODE" || !action.destinationId) return undefined;
    const { transition, navigation, destinationId } = action;
    return { [navigation === "OVERLAY" ? "overlay" : "to"]: destinationId, ...(transition ? { animation: transition.type.toLowerCase(), duration: round(transition.duration) } : {}) };
  };

  // Animation, as edit takes it (motion.js)
  const easing = (value) => {
    const { type, easingFunctionCubicBezier: curve, easingFunctionSpring: spring } = value ?? {};
    if (type === "CUSTOM_CUBIC_BEZIER" && curve) return [curve.x1, curve.y1, curve.x2, curve.y2].map(round);
    return type === "CUSTOM_SPRING" && spring ? { bounce: round(spring.bounce) } : type?.toLowerCase();
  };
  const motion = (node, out) => {
    const plain = (value) => (typeof value === "number" ? round(value) : value?.type ? easing(value) : value);
    const styles = (node.animationStyles ?? []).map(({ name, type, duration, timelineOffset, props }) =>
      type === "CUSTOM"
        ? { style: name, ...(timelineOffset ? { delay: round(timelineOffset) } : {}) }
        : { style: name.replace("motion.preset_name.", ""), ...Object.fromEntries(Object.entries({ duration, ...props }).map(([key, value]) => [key, plain(value)])) },
    );
    if (styles.length) out.animate = styles;
    const { fills, strokes: _, effects: __, ...tracks } = node.manualKeyframeTracks ?? {};
    if (fills?.[0]?.keyframes) tracks.FILL = fills[0];
    const value = ({ type, value }) => (type === "COLOR" ? hex(value) : type === "VECTOR" ? [round(value.x), round(value.y)] : plain(value));
    const keyframes = Object.entries(tracks).map(([name, track]) => [
      name.toLowerCase(),
      track.keyframes.map((one) => ({ at: round(one.timelinePosition), value: value(one.value), easing: easing(one.easing) })),
    ]);
    if (keyframes.length) out.keyframes = Object.fromEntries(keyframes);
    // Figma gives every frame on the page one, of 2 s
    const timeline = node.parent?.type === "PAGE" ? node.timelines?.[0]?.duration : undefined;
    if (timeline !== undefined && timeline !== 2) out.timeline = round(timeline);
  };

  const FONT_FIELDS = ["fontName", "fontSize", "lineHeight", "letterSpacing", "fills", "textStyleId", "textCase", "textDecoration", "hyperlink"];
  const measure = (value) => (value.unit === "AUTO" ? "auto" : value.unit === "PERCENT" ? `${round(value.value)}%` : round(value.value));
  // The whole text, and each run of it that looks alike
  const text = async (node, names) => {
    const runs = [];
    for (const run of node.getStyledTextSegments(FONT_FIELDS)) {
      const look = {
        font: `${run.fontName.family} ${run.fontName.style}`,
        size: run.fontSize,
        lineHeight: measure(run.lineHeight),
        color: await paints(run.fills, names),
      };
      if (run.letterSpacing.value) look.letterSpacing = measure(run.letterSpacing);
      if (run.textCase !== "ORIGINAL") look.case = run.textCase.toLowerCase();
      if (run.textDecoration !== "NONE") look.decoration = run.textDecoration.toLowerCase();
      if (run.hyperlink?.type === "URL") look.link = run.hyperlink.value;
      const style = await names.style(run.textStyleId);
      if (style) look.style = style;
      runs.push({ text: clip(run.characters), ...look });
    }
    if (runs.length === 1) return { ...runs[0], align: node.textAlignHorizontal.toLowerCase() };
    return { text: clip(node.characters), align: node.textAlignHorizontal.toLowerCase(), runs };
  };

  const properties = (node) => {
    const own = Object.entries(node.componentProperties ?? {});
    // "Label#12:3" as Figma's panel shows it, "Label"
    return own.length ? Object.fromEntries(own.map(([name, { value }]) => [name.replace(/#[\d:]+$/, ""), value])) : undefined;
  };

  // Leaves out what's unset, as Figma's panel would
  const describe = async (node, names) => {
    const out = { id: node.id, type: node.type, name: node.name };
    if (node.type === "PAGE") return out;
    if (node.visible === false) out.hidden = true;
    if ("width" in node) Object.assign(out, { x: round(node.x), y: round(node.y), width: round(node.width), height: round(node.height) });
    if (node.rotation) out.rotation = round(node.rotation);
    if ("opacity" in node && node.opacity < 1) {
      const opacity = await size(node, "opacity", names);
      out.opacity = opacity.variable ? opacity : round(opacity);
    }
    if (node.layoutPositioning === "ABSOLUTE") out.absolute = true;
    const sizing = [node.layoutSizingHorizontal, node.layoutSizingVertical];
    if (sizing.some((side) => side && side !== "FIXED")) out.sizing = sizing.map((side) => side.toLowerCase());
    out.layout = await layout(node, names);
    if (node.parent?.layoutMode === "GRID" && node.layoutPositioning !== "ABSOLUTE") {
      out.cell = [node.gridRowAnchorIndex, node.gridColumnAnchorIndex];
      if (node.gridRowSpan > 1 || node.gridColumnSpan > 1) out.span = [node.gridRowSpan, node.gridColumnSpan];
    }
    for (const side of ["minWidth", "maxWidth", "minHeight", "maxHeight"]) if (node[side] != null) out[side] = await size(node, side, names);
    // Only where they do something, in a frame without auto layout
    if (node.constraints && ["FRAME", "COMPONENT", "INSTANCE"].includes(node.parent?.type) && (node.parent.layoutMode === "NONE" || out.absolute)) {
      const { horizontal, vertical } = node.constraints;
      const pin = (side, least, most) => ({ MIN: least, MAX: most })[side] ?? side.toLowerCase();
      if (horizontal !== "MIN" || vertical !== "MIN") out.constraints = [pin(horizontal, "left", "right"), pin(vertical, "top", "bottom")];
    }
    if (node.blendMode && !["PASS_THROUGH", "NORMAL"].includes(node.blendMode)) out.blend = node.blendMode.toLowerCase();
    if (node.isMask) out.mask = true;
    if (node.locked) out.locked = true;
    out.click = click(node);
    out.ligma = LIGMA.effectOf(node) ?? undefined;
    motion(node, out);
    const modes = Object.entries(node.explicitVariableModes ?? {});
    if (modes.length) {
      out.modes = {};
      for (const [id, mode] of modes) {
        const collection = await names.collection(id);
        const found = collection?.modes.find(({ modeId }) => modeId === mode);
        if (found) out.modes[collection.name] = found.name;
      }
    }
    if (node.type === "TEXT") {
      out.text = await text(node, names);
    } else {
      out.fills = await paints(node.fills, names);
      // Sticky notes, FigJam's shapes and connectors hold their text apart
      if (node.text?.characters) out.text = clip(node.text.characters);
      if (node.type === "CODE_BLOCK") Object.assign(out, { language: node.codeLanguage.toLowerCase(), code: clip(node.code) });
      if (node.type === "TABLE") {
        out.cells = Array.from({ length: node.numRows }, (_, row) =>
          Array.from({ length: node.numColumns }, (_, column) => node.cellAt(row, column).text.characters),
        );
      }
      if (node.type === "CONNECTOR") {
        const end = ({ endpointNodeId, magnet, position }) => (magnet || !position ? endpointNodeId : position);
        const cap = (name) => name.toLowerCase().replace("arrow_lines", "arrow").replace("arrow_equilateral", "filled_arrow").replace("_filled", "");
        Object.assign(out, {
          from: end(node.connectorStart), to: end(node.connectorEnd), line: node.connectorLineType.toLowerCase(),
          ends: [node.connectorStartStrokeCap, node.connectorEndStrokeCap].map(cap),
        });
      }
      if (node.type === "SHAPE_WITH_TEXT") out.shape = node.shapeType.toLowerCase().replace(/^eng_/, "");
      if (node.type === "STICKY" && node.isWideWidth) out.wide = true;
      if (node.type === "SLIDE") {
        if (node.isSkippedSlide) out.skipped = true;
        const { style, duration, curve, timing } = node.getSlideTransition();
        if (style !== "NONE") {
          out.transition = { style: style.toLowerCase(), duration: round(duration), curve: curve.toLowerCase(), ...(timing.type === "AFTER_DELAY" ? { delay: round(timing.delay) } : {}) };
        }
      }
      out.asset = names.asset(node);
    }
    out.fillStyle = (await names.style(node.fillStyleId)) ?? undefined;
    const strokes = await paints(node.strokes, names);
    if (strokes) out.stroke = { paint: strokes, weight: isMixed(node.strokeWeight) ? "mixed" : node.strokeWeight, align: node.strokeAlign?.toLowerCase() };
    if (isMixed(node.cornerRadius)) out.radius = [node.topLeftRadius, node.topRightRadius, node.bottomRightRadius, node.bottomLeftRadius];
    else if (node.cornerRadius) {
      const variable = await names.variable(node.boundVariables?.topLeftRadius);
      out.radius = variable ? { value: node.cornerRadius, variable } : node.cornerRadius;
    }
    out.effects = effects(node.effects);
    if (node.type === "INSTANCE") {
      const main = await node.getMainComponentAsync();
      if (main) {
        const set = main.parent?.type === "COMPONENT_SET" ? main.parent : null;
        out.component = { id: main.id, name: set?.name ?? main.name, ...(main.remote ? { library: true } : {}) };
      }
      out.properties = properties(node);
    }
    if (node.type === "COMPONENT_SET" || (node.type === "COMPONENT" && node.parent?.type !== "COMPONENT_SET")) {
      if (node.description) out.description = clip(node.description);
      const defined = Object.entries(node.componentPropertyDefinitions).map(([name, { type, defaultValue, variantOptions }]) => [name.replace(/#[\d:]+$/, ""), { type: type.toLowerCase(), default: defaultValue, ...(variantOptions ? { options: variantOptions } : {}) }]);
      if (defined.length) out.properties = Object.fromEntries(defined);
    }
    return out;
  };

  // A level at a time, so a large layer's siblings all show before its depths.
  // One layer read on its own shows as many of its children as fit, those after
  // the first `from`, so all of any number can be read
  const tree = async (nodes, depth, names, from = 0) => {
    const roots = [];
    let level = nodes.map((node) => ({ node, into: roots }));
    let count = 0;
    // Those described and those next in line
    let listed = level.length;
    for (let at = 0; level.length; at++) {
      const next = [];
      for (const { node, into } of level) {
        if (++count % 50 === 0) await breathe();
        const out = await describe(node, names);
        into.push(out);
        // A table's are its cells
        const children = node.type === "TABLE" ? [] : (node.children ?? []);
        if (!children.length) continue;
        const alone = at === 0 && nodes.length === 1;
        const shown = alone ? children.slice(from, from + MAX_NODES - listed) : children;
        if (at < depth && listed + shown.length <= MAX_NODES) {
          listed += shown.length;
          out.children = [];
          next.push(...shown.map((child) => ({ node: child, into: out.children })));
          if (shown.length < children.length) out.childCount = children.length;
          if (alone && from + shown.length < children.length) out.more = `Call get_nodes with only this layer and from: ${from + shown.length} for its next children.`;
        } else {
          out.childCount = children.length;
        }
      }
      level = next;
    }
    return roots;
  };

  const pageOf = (node) => {
    while (node && node.type !== "PAGE") node = node.parent;
    return node;
  };

  // Layers by id, also as links have them ("12-34"), with their pages loaded
  const selected = ({ currentPage: page }) => {
    if (!page.selection.length) throw new Refused(`The user has nothing selected. They're on the page ${page.name} (${page.id}). Pass an id, "page" for all of it, or ask them to select something.`);
    return [...page.selection];
  };

  // Layers by id, or "selection" and "page" for the user's own
  const nodesById = async (figma, ids) => {
    const nodes = [];
    for (const id of ids) {
      if (id === "selection") {
        nodes.push(...selected(figma));
        continue;
      }
      if (id === "page") {
        nodes.push(figma.currentPage);
        continue;
      }
      const node = await figma.getNodeByIdAsync(/^\d+-\d+$/.test(id) ? id.replace("-", ":") : id);
      if (!node || node.removed) throw new Refused(`There's no layer ${id} in this file. Use find_nodes or get_file for current ids.`);
      if (node.type === "DOCUMENT") throw new Refused(`${id} is the file itself. Use get_file to list its pages.`);
      await pageOf(node)?.loadAsync?.();
      nodes.push(node);
    }
    return nodes;
  };

  const brief = (node) => {
    const out = { id: node.id, type: node.type, name: node.name };
    if ("width" in node) Object.assign(out, { width: round(node.width), height: round(node.height) });
    return out;
  };

  // The size of all a page shows, as pages have none of their own
  const extent = (page) => {
    // In a tab that isn't on screen, new layers have no render bounds yet
    const boxes = page.children.map((node) => node.absoluteRenderBounds ?? (node.visible === false ? null : node.absoluteBoundingBox)).filter(Boolean);
    if (!boxes.length) return {};
    const reach = (start, size) => {
      let [least, most] = [Infinity, -Infinity];
      for (const box of boxes) [least, most] = [Math.min(least, box[start]), Math.max(most, box[start] + box[size])];
      return most - least;
    };
    return { width: reach("x", "width"), height: reach("y", "height") };
  };

  // What `edit` takes beyond what its description has, for the editor at
  // hand only
  const EDITS = {
    figma:
      'To make variables, styles or pages, propose "design_system" or "pages" as an area. edit then also makes {"type":"VARIABLE","collection":"Colors","name":"brand/500",' +
      '"value":{"Light":"#0D99FF","Dark":{"variable":"blue/300"}}} (a color, number, text or true, one for each mode or one for all; a new collection is made by its name), ' +
      '{"type":"STYLE","name":"Heading/L", then fills, effects, or font, size, lineHeight, letterSpacing} and {"type":"PAGE","name","children"}. set and delete take their ids from ' +
      "get_design_system. create also takes COMPONENT_SET, GROUP, UNION, SUBTRACT, INTERSECT and EXCLUDE with of: [ids], which join layers there already. Name a set's components " +
      '"Size=Small, State=Hover". define on a component adds properties: {"Label":{"text":"Button","layer":id}, "Icon":{"shown":true,"layer":id}}. More props: numbers as {"variable": name} ' +
      'in gap, padding, radius and opacity; layout {direction "grid", rows, columns, rowGap, columnGap} with cell [row, column] and span on its children; modes {"Colors":"Dark"}; ' +
      'constraints ["center","bottom"]; minWidth, maxWidth, minHeight, maxHeight; blend; mask; locked; click {to: frame id, animation "smart_animate", duration} for prototypes; and in ' +
      "text, runs [{text, font, color, ...}] for parts that look different, case, decoration and link. To animate: " +
      'animate [{style "opacity", "position", "scale", "rotation", ' +
      '"size", "path" or "text_stagger", type "fadeIn", duration, delay, easing}] for Figma\'s animation styles, keyframes {"translation_x": [{at: 0, value: 0}, {at: 0.5, value: 80, ' +
      'easing "ease_out"}]} (also opacity, rotation, scale_xy, width, fill, ...), both null to clear, and timeline, the seconds a frame on the page runs. ' +
      'Ligma has over 30 effects of its own, such as Halftone, Glitter, Extrude 3D, Shape Fill and Displace, and image tools that remove a background, upscale, vectorize, isolate, erase, heal and adjust. ' +
      'Prefer them to building the look by hand: {"op":"effect","node":id,"effect":"Halftone","preset","settings"} and {"op":"image","node":id,"do":"remove_background"}. get_design_system lists them with kinds ["effects"].',
    figjam:
      'Besides, edit makes in FigJam: STICKY (text, fills, wide true; 240 px square, or 416 by 240), SHAPE (shape "square", "ellipse", "diamond", ' +
      '"rounded_rectangle", "database", ...; text, fills, width, height), CONNECTOR (from and to: layer ids or "$ref"; line "elbowed", "straight" or ' +
      '"curved"; ends ["none","arrow"]; text), TABLE (cells [["Name", {text, fills}], ...], which set also takes), CODE (code, language) and SECTION ' +
      "(name, width, height, children placed from its top left). text there is a string or {text, font, size, color}. Give x and y, and leave 80 px or " +
      "more between what connectors join. Join things with connectors rather than lines.",
    slides:
      'Slides are 1920 by 1080 and lie in rows, the sections of the deck. Figma names each by its number. edit makes a SLIDE (parent: a row\'s id, or the page\'s for the end; index, ' +
      'fills, children) and a ROW (name), copies one with COPY, reorders with move, and sets skipped and transition {style "dissolve", ' +
      '"push_from_right", "smart_animate", ..., duration, curve, delay} or null. Place what\'s on a slide with x and y from its top left, or in a FRAME ' +
      "with auto layout. Text needs 24 px or more to be read.",
    buzz:
      'Assets are the frames in Buzz\'s rows. edit makes an ASSET (parent: a row\'s id, or the page\'s for the end; asset "insta_post_square", ' +
      '"insta_story", "twitter_post", "linkedin_post", "youtube_thumbnail", ..., which sizes it, or width and height; fills, children) and a ROW (name). ' +
      'For a variant, create type COPY of an asset with layers {"Headline": {text}, "Photo": {fills: [{"image": link}]}}. set takes fit [width, height] ' +
      "to resize an asset with what's in it.",
  };

  const LIGMA = (__LIGMA__)({ Refused });

  const TOOLS = {
    async get_file(figma, { from = 0 }) {
      const page = figma.currentPage;
      from = Math.max(from, 0);
      // More at once for an agent that reads on
      const limit = from ? 300 : 100;
      const out = {
        name: figma.root.name,
        editor: figma.editorType,
        pages: figma.root.children.map(({ id, name }) => ({ id, name })),
        currentPage: { id: page.id, name: page.name },
        selection: page.selection.slice(0, 100).map(brief),
      };
      if (page.selection.length > 100) out.selectionCount = page.selection.length;
      // Words they marked in a text they're editing
      const marked = page.selectedTextRange;
      if (marked?.end > marked?.start) out.selectedText = { id: marked.node.id, text: clip(marked.node.characters.slice(marked.start, marked.end)) };
      const grid = page.children.find((node) => node.type === "SLIDE_GRID");
      if (grid) {
        const { asset } = lookups(figma);
        const item = (node) =>
          node.type === "SLIDE"
            ? { id: node.id, name: node.name, ...(node.isSkippedSlide ? { skipped: true } : {}) }
            : { ...brief(node), asset: asset(node) };
        // Those the user deleted through a task stay until they keep that
        out.rows = grid.children.filter((row) => row.visible).map(({ id, name, children }) => ({ id, name, [figma.editorType === "slides" ? "slides" : "assets"]: children.filter((node) => node.visible).map(item) }));
      } else {
        const layers = page.children;
        out.layers = layers.slice(from, from + limit).map((node) => ({ ...brief(node), ...("x" in node ? { x: round(node.x), y: round(node.y) } : {}) }));
        if (layers.length > out.layers.length) out.layerCount = layers.length;
        if (from + limit < layers.length) out.more = `Call get_file with from: ${from + limit} for the next layers.`;
      }
      // Agents have it from the first part
      if (!from) out.editing = EDITS[figma.editorType];
      return out;
    },

    async get_nodes(figma, { nodes: ids, depth = 3, from = 0 }) {
      from = Math.max(from, 0);
      const own = !ids?.length;
      const { id, name } = figma.currentPage;
      const nodes = own ? selected(figma) : await nodesById(figma, ids);
      if (from && nodes.length > 1) throw new Refused("from goes with one layer at a time.");
      const rest = nodes.splice(MAX_NODES).length;
      return { ...(own ? { page: { id, name } } : {}), nodes: await tree(nodes, depth, lookups(figma), from), ...(rest ? { more: `${rest} more layers aren't shown. Pass fewer at once.` } : {}) };
    },

    async find_nodes(figma, { query, types, page, limit = 50 }) {
      if (!query && !types?.length) throw new Refused("Pass a query, types or both.");
      const pages =
        page === "all" ? figma.root.children : page ? await nodesById(figma, [page]) : [figma.currentPage];
      if (pages.some((found) => found.type !== "PAGE")) throw new Refused(`${page} isn't a page. Use get_file for page ids.`);
      const wanted = types?.length ? new Set(types.map((type) => type.toUpperCase())) : null;
      const needle = query?.toLowerCase();
      const found = [];
      let total = 0;
      let seen = 0;
      for (const place of pages) {
        await place.loadAsync?.();
        const stack = [...place.children].reverse();
        while (stack.length) {
          const node = stack.pop();
          if (++seen % 1000 === 0) await breathe();
          if (node.removed) continue;
          if (node.children) stack.push(...[...node.children].reverse());
          if (wanted && !wanted.has(node.type)) continue;
          const content = needle && (node.type === "TEXT" ? node.characters : node.text?.characters);
          if (needle && !node.name.toLowerCase().includes(needle) && !content?.toLowerCase().includes(needle)) continue;
          total++;
          if (found.length < limit) found.push({ ...brief(node), ...(content ? { text: clip(content).slice(0, 200) } : {}), page: place.name });
        }
      }
      return { total, nodes: found };
    },

    async get_screenshot(figma, { node: id, scale = 1 }) {
      const [node, ...others] = await nodesById(figma, [id ?? "selection"]);
      if (!node.exportAsync) throw new Refused(`${node.type} can't be drawn as an image. Pass a layer in it.`);
      const { width = 0, height = 0 } = node.type === "PAGE" ? extent(node) : (node.absoluteRenderBounds ?? node);
      if (!(width && height)) throw new Refused("There's nothing to show, as it's hidden, empty or has no size.");
      const longest = Math.max(width, height);
      const value = longest ? Math.min(scale, MAX_SIDE / longest) : scale;
      const drawing = node.exportAsync({ format: "PNG", constraint: { type: "SCALE", value } });
      const bytes = await (window.__ligmaFrames?.(drawing) ?? drawing);
      return { image: figma.base64Encode(bytes), node: brief(node), scale: round(value), ...(others.length ? { alsoSelected: others.slice(0, 20).map(brief) } : {}) };
    },

    // `files` are saved by launcher.rs
    async export_nodes(figma, { nodes: ids, format, scale = 1 }) {
      const nodes = await nodesById(figma, ids);
      const files = [];
      const taken = new Set();
      let size = 0;
      const add = (node, name, extension, bytes) => {
        size += bytes.length;
        if (size > MAX_EXPORT) throw new Refused("That's more than 40 MB. Export fewer layers at once, or smaller.");
        const plain = name.toLowerCase().replace(/[^\p{L}\p{N}._@-]+/gu, "-").replace(/^[-.]+|[-.]+$/g, "").slice(0, 80) || "layer";
        let unique = plain;
        for (let next = 2; taken.has(`${unique}.${extension}`); next++) unique = `${plain}-${next}`;
        taken.add(`${unique}.${extension}`);
        files.push({ node: node.id, name: `${unique}.${extension}`, data: figma.base64Encode(bytes) });
      };
      if (format === "original") {
        const seen = new Set();
        const stack = [...nodes].reverse();
        while (stack.length) {
          const node = stack.pop();
          if (node.children) stack.push(...[...node.children].reverse());
          for (const { type, imageHash } of Array.isArray(node.fills) ? node.fills : []) {
            if (type !== "IMAGE" || !imageHash || seen.has(imageHash)) continue;
            seen.add(imageHash);
            const bytes = await figma.getImageByHash(imageHash).getBytesAsync();
            const extension = bytes[0] === 0xff ? "jpg" : bytes[0] === 0x47 ? "gif" : bytes[0] === 0x52 ? "webp" : "png";
            add(node, node.name, extension, bytes);
          }
        }
        if (!files.length) throw new Refused("There are no images in those layers.");
      } else {
        for (const node of nodes) {
          if (!node.exportAsync) throw new Refused(`${node.type} can't be exported. Pass a layer in it.`);
          const drawing = node.exportAsync({ format: format.toUpperCase(), ...(format === "png" || format === "jpg" ? { constraint: { type: "SCALE", value: scale } } : {}) });
          const bytes = await (window.__ligmaFrames?.(drawing) ?? drawing);
          // A variant's own name is only its properties
          const name = node.parent?.type === "COMPONENT_SET" ? `${node.parent.name}-${node.name}` : node.name;
          add(node, `${name}${scale !== 1 && ["png", "jpg"].includes(format) ? `@${scale}x` : ""}`, format, bytes);
        }
      }
      return { files, exported: files.length };
    },

    async get_design_system(figma, { query, kinds }) {
      const wants = (kind) => !kinds?.length || kinds.includes(kind);
      const needle = query?.toLowerCase();
      const matches = ({ name }) => !needle || name.toLowerCase().includes(needle);
      const LISTED = 200;
      const out = {};
      const list = (kind, items) => {
        out[kind] = items.slice(0, LISTED);
        if (items.length > LISTED) out[`${kind}Total`] = items.length;
      };
      const names = lookups(figma);
      if (wants("variables")) {
        if (!figma.variables) out.variables = "This editor has no variables";
        else {
          const collections = new Map((await figma.variables.getLocalVariableCollectionsAsync()).map((one) => [one.id, one]));
          const items = [];
          for (const variable of (await figma.variables.getLocalVariablesAsync()).filter(matches)) {
            const collection = collections.get(variable.variableCollectionId);
            const values = {};
            // Only for those listed, as a large library has thousands
            for (const mode of items.length < LISTED ? (collection?.modes ?? []) : []) {
              const value = variable.valuesByMode[mode.modeId];
              values[mode.name] =
                value?.type === "VARIABLE_ALIAS" ? { variable: await names.variable(value) } : value?.r !== undefined ? hex(value) : value;
            }
            items.push({ id: variable.id, name: variable.name, type: variable.resolvedType.toLowerCase(), collection: collection?.name, values });
          }
          list("variables", items);
          if (!needle) out.collections = [...collections.values()].map(({ id, name, modes }) => ({ id, name, modes: modes.map((mode) => mode.name) }));
        }
      }
      if (wants("styles")) {
        if (!figma.getLocalPaintStylesAsync) out.styles = "This editor has no styles";
        else {
          const styles = [
            ...(await figma.getLocalPaintStylesAsync()),
            ...(await figma.getLocalTextStylesAsync()),
            ...(await figma.getLocalEffectStylesAsync()),
          ].filter(matches);
          const items = [];
          for (const style of styles.slice(0, LISTED)) {
            const item = { id: style.id, name: style.name, type: style.type.toLowerCase() };
            if (style.type === "PAINT") item.paint = await paints(style.paints, names);
            if (style.type === "TEXT") Object.assign(item, { font: `${style.fontName.family} ${style.fontName.style}`, size: style.fontSize, lineHeight: measure(style.lineHeight) });
            if (style.type === "EFFECT") item.effects = effects(style.effects);
            items.push(item);
          }
          list("styles", items);
          if (styles.length > LISTED) out.stylesTotal = styles.length;
        }
      }
      if (wants("components")) {
        const items = [];
        for (const page of figma.root.children) {
          await page.loadAsync?.();
          if (figma.editorType === "figma") {
            for (const node of page.findAllWithCriteria({ types: ["COMPONENT", "COMPONENT_SET"] })) {
              // A set stands for its variants
              if (node.parent?.type === "COMPONENT_SET" || !matches(node)) continue;
              const item = { id: node.id, name: node.name, page: page.name };
              if (node.description) item.description = clip(node.description);
              if (node.type === "COMPONENT_SET") item.variants = node.children.length;
              items.push(item);
            }
          }
          await breathe();
        }
        list("components", items);
      }
      // Ligma's own, only when asked for
      if (kinds?.includes("effects")) Object.assign(out, LIGMA.catalog(query));
      return out;
    },
  };

  // Not tools of their own: Ligma calls them for a task (see tasks.rs)
  const EDITING = (__EDITING__)({ Refused, breathe, nodesById, pageOf, isMixed, ligma: LIGMA });
  // Whether a call needs the effects library, which only loads with its
  // setting on otherwise
  const usesEffects = (tool, args) =>
    window.figma?.editorType === "figma" && ((tool === "edit" && args.changes?.some?.((change) => change?.op === "effect")) || (tool === "get_design_system" && args.kinds?.includes("effects")));

  // The window's list of calls (window.js), which mustn't get in the way of
  // the call itself
  const logged = (what, ...args) => {
    try {
      window.__ligmaMcpLog?.[what](...args);
    } catch (error) {
      console.warn(error);
    }
  };

  // Figma only finishes loading a file in frames, so it can't in a tab that
  // was hidden first
  const load = () => {
    window.__ligmaFrames?.(new Promise((resolve) => setTimeout(resolve, 200)));
  };

  window.__ligmaAgent = {
    start({ id, key, tool, args, canvas, until }) {
      if (started.has(id)) return "ok";
      if (Date.now() > until) return "late";
      // As READY_JS in tabs.rs, and still this file
      const drawn = document.querySelector("canvas") && !document.querySelector('[class*="progress_bar--"]');
      if (location.pathname.split("/")[2] !== key || !drawn) {
        load();
        return "loading";
      }
      const figma = current();
      if (figma == null) {
        load();
        return "unavailable";
      }
      if (!alive(figma)) return "closed";
      if (usesEffects(tool, args) && !window.__ligmaEffects?.tools) return "effects";
      const run = Object.hasOwn(TOOLS, tool) ? TOOLS[tool] : Object.hasOwn(EDITING, tool) ? EDITING[tool] : null;
      const listed = tool === "edit" || run === TOOLS[tool];
      started.add(id);
      running++;
      lastUsed = Date.now();
      if (listed) logged("start", id, tool, args, canvas);
      (async () => {
        try {
          if (!run) throw new Refused(`There's no tool ${tool}`);
          const result = await (window.__ligmaOnTime ?? ((work) => work()))(() => run(figma, args));
          answers.set(id, { result });
          if (listed) logged("end", id, { result });
        } catch (error) {
          const message = error?.message ?? String(error);
          answers.set(id, { error: error instanceof Refused ? message : `Figma refused this: ${message}` });
          if (listed) logged("end", id, { error: message });
        } finally {
          running--;
          lastUsed = Date.now();
        }
      })();
      return "ok";
    },
    take(id) {
      return answers.has(id) ? JSON.stringify(answers.get(id)) : null;
    },
    done(id) {
      answers.delete(id);
    },
    busy: () => running > 0 || Date.now() - lastUsed < BUSY_FOR,
  };
})();
