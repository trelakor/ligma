// The part of edit.js that makes and changes what isn't on a page: the
// file's variables, their collections, and styles. A task may once the user
// allowed it "design_system" as one of its places
//
// None of it can be hidden as a layer can, so what a task deletes stays as
// it is until the user keeps the changes
({ Refused, exact, same, plain, color, number, toMeasure, toPaints, toEffects, loadFonts }) => {
  const AREA = { id: "design_system", name: "Variables and styles", type: "DESIGN_SYSTEM" };

  const isOne = (id) => typeof id === "string" && /^(VariableID:|VariableCollectionId:|S:)/.test(id);

  const get = async (figma, id) => {
    if (id.startsWith("S:")) return figma.getStyleByIdAsync?.(id) ?? null;
    if (!figma.variables) return null;
    return id.startsWith("VariableID:") ? figma.variables.getVariableByIdAsync(id) : figma.variables.getVariableCollectionByIdAsync(id);
  };

  const typeOf = (one) => (one.id.startsWith("S:") ? `${one.type}_STYLE` : one.id.startsWith("VariableID:") ? "VARIABLE" : "COLLECTION");
  const named = (one) => ({ id: one.id, name: one.name, type: typeOf(one) });

  const TEXT = ["fontName", "fontSize", "lineHeight", "letterSpacing", "textCase", "textDecoration", "paragraphSpacing", "paragraphIndent"];
  const fieldsOf = (one) => {
    const type = typeOf(one);
    if (type === "COLLECTION") return ["name"];
    return ["name", "description", ...{ VARIABLE: [], PAINT_STYLE: ["paints"], EFFECT_STYLE: ["effects"], TEXT_STYLE: TEXT, GRID_STYLE: ["layoutGrids"] }[type]];
  };
  const snapshot = (one) => {
    const out = Object.fromEntries(fieldsOf(one).map((field) => [field, plain(one[field])]));
    if (typeOf(one) === "VARIABLE") out.values = plain(one.valuesByMode);
    if (typeOf(one) === "COLLECTION") out.modes = plain(one.modes);
    return out;
  };

  // --- What the agent wrote ---

  const typeFor = (value) => {
    if (typeof value === "number") return "FLOAT";
    if (typeof value === "boolean") return "BOOLEAN";
    return typeof value === "string" && /^#[\da-f]{3,8}$/i.test(value) ? "COLOR" : "STRING";
  };

  const toValue = async (variable, value, find) => {
    if (value?.variable) {
      const other = await find.variable(value.variable);
      if (other.resolvedType !== variable.resolvedType) throw new Refused(`${other.name} is a ${other.resolvedType.toLowerCase()}, not a ${variable.resolvedType.toLowerCase()} as ${variable.name}`);
      return { type: "VARIABLE_ALIAS", id: other.id };
    }
    if (variable.resolvedType === "COLOR") return color(value);
    if (variable.resolvedType === "FLOAT") return number("value", value);
    return variable.resolvedType === "BOOLEAN" ? Boolean(value) : String(value);
  };

  const collections = (figma) => figma.variables.getLocalVariableCollectionsAsync();
  const byMode = (value) => value !== null && typeof value === "object" && value.variable === undefined;

  const setValue = async (figma, variable, value, find, touch) => {
    const collection = await figma.variables.getVariableCollectionByIdAsync(variable.variableCollectionId);
    const wanted = byMode(value) ? Object.entries(value) : collection.modes.map(({ name }) => [name, value]);
    for (const [name, one] of wanted) {
      let mode = collection.modes.find((mode) => mode.name === name)?.modeId;
      if (!mode) {
        touch(collection);
        try {
          mode = collection.addMode(name);
        } catch (error) {
          throw new Refused(`${collection.name} can't have a mode ${name}, as it has ${collection.modes.map((mode) => mode.name).join(", ")}: ${error?.message ?? error}`);
        }
      }
      variable.setValueForMode(mode, await toValue(variable, one, find));
    }
  };

  const TEXT_FIELDS = ["font", "size", "lineHeight", "letterSpacing"];
  const setStyle = async (figma, style, props, find) => {
    const type = typeOf(style);
    const takes = { PAINT_STYLE: ["fills"], EFFECT_STYLE: ["effects"], TEXT_STYLE: TEXT_FIELDS }[type] ?? [];
    const odd = Object.keys(props).find((key) => !["name", "description", ...takes].includes(key));
    if (odd) throw new Refused(`This style has no ${odd}. It takes ${["name", "description", ...takes].join(", ")}`);
    if (props.name !== undefined) {
      style.name = String(props.name);
      find.forget();
    }
    if (props.description !== undefined) style.description = String(props.description);
    if (props.fills !== undefined) style.paints = await toPaints(figma, props.fills, find);
    if (props.effects !== undefined) style.effects = toEffects(props.effects);
    if (type !== "TEXT_STYLE") return;
    await loadFonts(figma, [style.fontName]);
    if (props.font !== undefined) {
      const font = await find.font(props.font);
      await loadFonts(figma, [font]);
      style.fontName = font;
    }
    if (props.size !== undefined) style.fontSize = number("size", props.size);
    if (props.lineHeight !== undefined) style.lineHeight = toMeasure("lineHeight", props.lineHeight);
    if (props.letterSpacing !== undefined) style.letterSpacing = toMeasure("letterSpacing", props.letterSpacing);
  };

  // `claim` is told of each thing made, before anything can fail
  const create = async (figma, { op: _, as: __, type, ...props }, find, claim, touch) => {
    if (!props.name) throw new Refused(`A ${type} needs a name`);
    const name = String(props.name);
    if (type === "STYLE") {
      if (!figma.createPaintStyle) throw new Refused("This editor has no styles");
      const method = props.fills !== undefined ? "createPaintStyle" : props.effects !== undefined ? "createEffectStyle" : TEXT_FIELDS.some((key) => props[key] !== undefined) ? "createTextStyle" : null;
      if (!method) throw new Refused("A STYLE needs fills, effects, or font and size");
      const style = figma[method]();
      claim(style);
      await setStyle(figma, style, props, find);
      return style;
    }
    if (!figma.variables) throw new Refused("This editor has no variables");
    const { collection: wanted, value, description } = props;
    const odd = Object.keys(props).find((key) => !["name", "collection", "value", "description"].includes(key));
    if (odd) throw new Refused(`A VARIABLE has no ${odd}. It takes name, collection, value and description`);
    if (value === undefined || !wanted) throw new Refused('A VARIABLE needs value and collection, a collection\'s name, such as {"type":"VARIABLE","collection":"Colors","name":"brand/500","value":{"Light":"#0D99FF","Dark":"#7CC4F8"}}');
    let collection = (await collections(figma)).find((one) => one.id === wanted || one.name === wanted);
    const first = byMode(value) ? Object.values(value)[0] : value;
    const resolved = first?.variable ? (await find.variable(first.variable)).resolvedType : typeFor(first);
    if (!collection) {
      collection = figma.variables.createVariableCollection(String(wanted));
      claim(collection);
      if (byMode(value)) collection.renameMode(collection.modes[0].modeId, Object.keys(value)[0]);
    }
    const others = await Promise.all(collection.variableIds.map((id) => figma.variables.getVariableByIdAsync(id)));
    if (others.some((one) => one?.name === name)) throw new Refused(`${collection.name} has a variable ${name} already. Change it with set and its id from get_design_system.`);
    const variable = figma.variables.createVariable(name, collection, resolved);
    claim(variable);
    await setValue(figma, variable, value, find, touch);
    if (description !== undefined) variable.description = String(description);
    find.forget();
    return variable;
  };

  const set = async (figma, one, props, find, touch) => {
    const type = typeOf(one);
    if (type.endsWith("STYLE")) return setStyle(figma, one, props, find);
    const takes = type === "VARIABLE" ? ["name", "value", "description"] : ["name"];
    const odd = Object.keys(props).find((key) => !takes.includes(key));
    if (odd) throw new Refused(`A ${type} has no ${odd}. It takes ${takes.join(", ")}`);
    if (props.name !== undefined) one.name = String(props.name);
    if (props.value !== undefined) await setValue(figma, one, props.value, find, touch);
    if (props.description !== undefined) one.description = String(props.description);
    find.forget();
  };

  // --- Undoing ---

  // A snapshot by its parts, each of which is put back, or not, on its own
  const partsOf = ({ values, ...rest }) => new Map([...Object.entries(rest), ...Object.entries(values ?? {}).map(([mode, value]) => [`values ${mode}`, value])]);

  // Returns the parts Figma wouldn't take
  const restore = async (figma, one, before, now) => {
    const failed = [];
    const put = (part, change) => {
      try {
        change();
      } catch {
        failed.push(part);
      }
    };
    // Those set below throw without them
    if (before.fontName) await loadFonts(figma, [before.fontName, one.fontName]).catch(() => {});
    for (const field of fieldsOf(one)) if (!exact(before[field], now[field])) put(field, () => (one[field] = before[field]));
    for (const [mode, value] of Object.entries(before.values ?? {})) if (!exact(value, now.values[mode])) put(`values ${mode}`, () => one.setValueForMode(mode, value));
    for (const { modeId, name } of before.modes ? now.modes : []) {
      const was = before.modes.find((mode) => mode.modeId === modeId);
      if (!was) put("modes", () => one.removeMode(modeId));
      else if (was.name !== name) put("modes", () => one.renameMode(modeId, was.name));
    }
    return failed;
  };

  // What each variable of `collection` has in `modes`, by mode and variable
  const valuesIn = async (figma, collection, modes) => {
    const out = {};
    const variables = modes.length ? await Promise.all(collection.variableIds.map((id) => figma.variables.getVariableByIdAsync(id))) : [];
    for (const mode of modes) out[mode] = Object.fromEntries(variables.filter(Boolean).map((one) => [one.id, plain(one.valuesByMode[mode])]));
    return out;
  };

  // An edit's journal entry of what it changed here (`things`) and made, with
  // how it left those that are the task's `own`
  const entry = async (figma, things, madeThings, own) => {
    const out = { madeThings, things: [], thingMarks: {} };
    for (const [id, { before }] of things) {
      const one = await get(figma, id);
      const after = one ? snapshot(one) : {};
      const news = (after.modes ?? []).map(({ modeId }) => modeId).filter((mode) => !before.modes.some((was) => was.modeId === mode));
      out.things.push({ id, before, after, ...(news.length ? { values: await valuesIn(figma, one, news) } : {}) });
    }
    for (const id of [...madeThings, ...[...things.keys()].filter((id) => own.has(id))]) {
      const one = await get(figma, id);
      if (one) out.thingMarks[id] = snapshot(one);
    }
    return out;
  };

  // What of an entry is left to undo once Figma didn't undo all, as `rest`
  // in edit.js, which has `seen`
  const rest = async (figma, { things = [] }, kept, seen) => {
    const out = [];
    for (const thing of things) {
      const { id, before } = thing;
      if (kept.has(id)) out.push(thing);
      if (kept.has(id) || seen.has(id)) continue;
      seen.add(id);
      const one = await get(figma, id);
      if (!one) continue;
      const after = snapshot(one);
      const news = (after.modes ?? []).map(({ modeId }) => modeId).filter((mode) => !before.modes.some((was) => was.modeId === mode));
      out.push({ id, before, after, ...(news.length ? { values: await valuesIn(figma, one, news) } : {}) });
    }
    return { things: out };
  };

  // Puts back what an entry changed and removes what it made, once no layer
  // needs it. Returns what it left alone as someone changed it since, which
  // earlier entries leave too (`kept`), and what Figma wouldn't put back,
  // which they try again (`failing`, as `id part`)
  const revert = async (figma, { things = [], madeThings = [], thingMarks = {} }, careful, kept, failing) => {
    const left = [];
    const stuck = [];
    // Before any of it is put back, as variables hold the values of modes
    const changed = new Set();
    for (const id of careful ? madeThings : []) {
      const one = await get(figma, id);
      if (one && thingMarks[id] && !same(snapshot(one), thingMarks[id])) changed.add(id);
    }
    for (const { id, values } of careful ? things : []) {
      const one = values && (await get(figma, id));
      if (!one) continue;
      const now = await valuesIn(figma, one, Object.keys(values));
      // Variables made since have values of their own there
      const edited = Object.entries(now).some(([mode, variables]) => Object.entries(variables).some(([variable, value]) => !same(value, values[mode][variable])));
      if (edited) changed.add(id);
    }
    for (const { id, before, after } of things) {
      const one = await get(figma, id);
      if (!one || kept.has(id)) continue;
      const now = snapshot(one);
      const [there, was] = [partsOf(now), partsOf(after)];
      const differs = [...new Set([...there.keys(), ...was.keys()])].some((part) => !same(there.get(part), was.get(part)) && !failing.has(`${id} ${part}`));
      if (careful && ((changed.has(id) && !failing.has(`${id} modes`)) || (differs && !exact(before, after)))) {
        kept.add(id);
        left.push(named(one));
      } else if (!exact(now, before)) {
        const failed = await restore(figma, one, before, now);
        if (failed.length) stuck.push(named(one));
        for (const part of failed) failing.add(`${id} ${part}`);
      }
    }
    // The last made first, as a collection comes before what's in it
    for (const id of [...madeThings].reverse()) {
      const one = await get(figma, id);
      if (!one) continue;
      if (careful && (changed.has(id) || kept.has(id) || one.variableIds?.length)) left.push(named(one));
      else one.remove();
    }
    return { left, stuck };
  };

  return { AREA, isOne, get, named, snapshot, create, set, entry, rest, revert };
}
