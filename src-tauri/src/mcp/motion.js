// The part of edit.js that animates layers, through Figma's Motion API:
// `animate` for Figma's animation styles, `keyframes` for a property over
// time, and `timeline` for how long a frame's runs
({ Refused, oneOf, number, color, names }) => {
  const EASINGS = names(["EASE_IN", "EASE_OUT", "EASE_IN_AND_OUT", "LINEAR", "EASE_IN_BACK", "EASE_OUT_BACK", "EASE_IN_AND_OUT_BACK", "GENTLE", "QUICK", "BOUNCY", "SLOW", "HOLD"]);
  const FIELDS = names([
    "OPACITY", "TRANSLATION_X", "TRANSLATION_Y", "TRANSLATION_XY", "ROTATION", "SCALE_X", "SCALE_Y", "SCALE_XY", "WIDTH", "HEIGHT", "CORNER_RADIUS",
    "STROKE_WEIGHT", "STACK_SPACING", "PATH_TRIM_START", "PATH_TRIM_END",
  ]);
  const PRESET = "motion.preset_name.";
  const PAIRS = ["TRANSLATION_XY", "SCALE_XY"];

  const toEasing = (value) => {
    if (Array.isArray(value)) {
      if (value.length !== 4) throw new Refused("An easing curve is [x1, y1, x2, y2]");
      const [x1, y1, x2, y2] = value.map((one) => number("easing", one));
      return { type: "CUSTOM_CUBIC_BEZIER", easingFunctionCubicBezier: { x1, y1, x2, y2 } };
    }
    // As get_nodes shows a spring
    if (value?.bounce !== undefined) return { type: "CUSTOM_SPRING", easingFunctionSpring: { bounce: number("bounce", value.bounce) } };
    return { type: oneOf("easing", value, EASINGS) };
  };

  const without = ({ id: _, ...rest }) => rest;
  // Applied styles and keyframes without their own ids, which are new each
  // time. Only a frame on the page has a timeline of its own
  const snapshot = (node) => {
    if (!node.applyAnimationStyle) return undefined;
    const track = ({ baseValue, keyframes }) => ({ baseValue, keyframes: keyframes.map(without) });
    const { fills = {}, strokes: _, effects: __, ...rest } = node.manualKeyframeTracks;
    const tracks = Object.fromEntries(Object.entries(rest).map(([field, one]) => [field, track(one)]));
    if (fills[0]?.keyframes) tracks.FILL = track(fills[0]);
    const top = ["PAGE", "SECTION"].includes(node.parent?.type) ? node.timelines[0]?.duration : undefined;
    return JSON.parse(
      JSON.stringify({ styles: node.animationStyles.map(({ id: _, styleId, ...style }) => (style.type === "CUSTOM" ? { ...style, styleId } : style)), tracks, timeline: top }),
    );
  };

  const field = (name) => (name === "FILL" ? { type: "INDEXED_ITEM", collection: "fills", index: 0 } : { type: "PROPERTY", name });

  const clear = (node) => {
    for (const { id } of [...node.animationStyles]) node.removeAnimationStyle(id);
  };

  const restore = (figma, node, before) => {
    const now = snapshot(node);
    const differs = (a, b) => JSON.stringify(a) !== JSON.stringify(b);
    if (differs(before.styles, now.styles)) {
      clear(node);
      const presets = figma.motion.figmaAnimationStyles();
      for (const { name, styleId, ...style } of before.styles) {
        const id = styleId ?? presets.find((one) => one.name === name)?.styleId;
        node.applyAnimationStyle(id, style.type === "CUSTOM" ? style : { type: "FIGMA", duration: style.duration, timelineOffset: style.timelineOffset, props: style.props });
      }
    }
    for (const name of new Set([...Object.keys(before.tracks), ...Object.keys(now.tracks)])) {
      if (!differs(before.tracks[name], now.tracks[name])) continue;
      if (before.tracks[name]) node.applyManualKeyframeTrack(field(name), before.tracks[name]);
      else node.removeManualKeyframeTrack(field(name));
    }
    if (before.timeline !== undefined && before.timeline !== now.timeline) node.setTimelineDuration(node.timelines[0].id, before.timeline);
  };

  const animate = async (figma, node, wanted) => {
    clear(node);
    if (wanted === null) return;
    const presets = figma.motion.figmaAnimationStyles();
    const own = (await figma.getLocalCustomAnimationStylesAsync?.()) ?? [];
    for (const one of [wanted].flat()) {
      const { style, duration, delay, easing, ...rest } = typeof one === "string" ? { style: one } : one;
      const custom = own.find((found) => found.name === style);
      if (custom) {
        node.applyAnimationStyle(custom.id, { type: "CUSTOM", ...(delay === undefined ? {} : { timelineOffset: number("delay", delay) }) });
        continue;
      }
      const wantedName = String(style).toLowerCase().replaceAll(" ", "_");
      const preset = presets.find(({ name }) => name.replace(PRESET, "") === wantedName);
      if (!preset) throw new Refused(`There's no animation style ${style}. There's ${[...presets.map(({ name }) => name.replace(PRESET, "")), ...own.map(({ name }) => name)].join(", ")}`);
      const odd = Object.keys(rest).find((key) => !Object.hasOwn(preset.props ?? {}, key));
      if (odd) throw new Refused(`${wantedName} takes ${Object.entries(preset.props ?? {}).map(([key, about]) => `${key}: ${about}`).join("; ")}, not ${odd}`);
      const props = { ...rest };
      if (duration !== undefined) props.duration = number("duration", duration);
      if (delay !== undefined) props.delay = number("delay", delay);
      if (easing !== undefined) props.easing = toEasing(easing);
      node.applyAnimationStyle(preset.styleId, { type: "FIGMA", props });
    }
  };

  const toValue = (name, value) => {
    if (name === "FILL") return { type: "COLOR", value: color(value) };
    if (!PAIRS.includes(name)) return { type: "FLOAT", value: number(name.toLowerCase(), value) };
    const [x, y] = Array.isArray(value) ? value : [value, value];
    return { type: "VECTOR", value: { x: number("x", x), y: number("y", y) } };
  };

  const setKeyframes = (node, wanted) => {
    // Including those Figma has beyond `FIELDS`
    if (wanted === null) {
      for (const name of Object.keys(snapshot(node).tracks)) node.removeManualKeyframeTrack(field(name));
      return;
    }
    for (const [key, list] of Object.entries(wanted)) {
      const name = key.toLowerCase() === "fill" ? "FILL" : oneOf("keyframes", key, FIELDS);
      if (list === null) {
        node.removeManualKeyframeTrack(field(name));
        continue;
      }
      if (!Array.isArray(list) || !list.length) throw new Refused('keyframes are { "opacity": [{ "at": 0, "value": 0 }, { "at": 0.5, "value": 1, "easing": "ease_out" }] }, with at in seconds');
      node.applyManualKeyframeTrack(field(name), {
        keyframes: list.map(({ at, value, easing }) => ({ timelinePosition: number("at", at), value: toValue(name, value), ...(easing === undefined ? {} : { easing: toEasing(easing) }) })),
      });
    }
  };

  const set = async (figma, node, props) => {
    if (!figma.motion || !node.applyAnimationStyle) throw new Refused(`${node.type} can't be animated here`);
    if (props.animate !== undefined) await animate(figma, node, props.animate);
    if (props.keyframes !== undefined) setKeyframes(node, props.keyframes);
    if (props.timeline !== undefined) {
      if (!["PAGE", "SECTION"].includes(node.parent?.type)) throw new Refused("timeline is for a frame on the page, which runs all it holds");
      node.setTimelineDuration(node.timelines[0].id, number("timeline", props.timeline));
    }
  };

  return { snapshot, restore, set };
}
