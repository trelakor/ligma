//! Puts back what Ligma had changed in a file for the time being where its
//! tab was closed, put to sleep or reloaded meanwhile. A new effect's
//! preview is in the file while it's open, its original hidden in a group
//! without settings, which nothing would tell from a lost layer, and a
//! layer's read from a copy of it, far off on the page
//!
//! What to put back is kept in `localStorage`, by file, as long as it's to
//! be, and never in the file. Each page holds a lock while it has any, so
//! what's kept by one that isn't there any more is told from what another
//! tab has open

/// Runs in Figma tabs, before the features' own scripts. Sets
/// `window.__ligmaUnfinished`:
///
/// - `keep(key, what)` keeps `what` to put back until `done(key)`, in place
///   of what `key` had. In it, `temp` are the layers to take out, by id.
///   `holder` is the layer an effect's in, where those with a made layer's
///   role go, but not the `made` that were there before, and `layers` are
///   put back as they were. With `wrapped` it's a group made for the effect,
///   and goes too, what others put in it left in its place. `places` are
///   layers moved into or out of it, `from` the one they're to be found in. `model` is a 3D
///   layer whose image is hidden while its model's drawn over it, and
///   `upscaled` one whose `image` is compared with a `larger` one. `stray`
///   is a layer effects are made again from, `beside` the layer that and
///   what it's in by now goes from
pub const PAGE_JS: &str = r#"(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window || !navigator.locks) return;
  const PREFIX = "ligma-unfinished:";
  const PLUGIN = "ligma";
  const ROLE = "repeater-role";
  const MADE = ["copy", "result", "fill-copy", "made"];
  const session = crypto.randomUUID();
  // The file's key, or its branch's
  const fileKey = () => {
    const match = /^\/(?:design|file)\/(\w+)(?:\/branch\/(\w+))?/.exec(location.pathname);
    return match && (match[2] ?? match[1]);
  };
  const kept = new Map();
  let count = 0;
  const keep = (key, what) => {
    const file = fileKey();
    if (!file) return;
    if (!count) navigator.locks.request(PREFIX + session, () => new Promise(() => {})).catch(() => {});
    if (!kept.has(key)) kept.set(key, `${PREFIX}${file}:${session}:${count++}`);
    try {
      localStorage.setItem(kept.get(key), JSON.stringify(what));
    } catch {}
  };
  const done = (key) => {
    if (kept.has(key)) localStorage.removeItem(kept.get(key));
    kept.delete(key);
  };
  Object.defineProperty(window, "__ligmaUnfinished", { value: { keep, done } });

  const api = () => {
    try {
      const figma = window.__ligmaFigma();
      return figma?.currentPage && figma.editorType === "figma" ? figma : null;
    } catch {
      return null;
    }
  };
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  // What pages that aren't there any more had kept of this file
  const left = async () => {
    const start = `${PREFIX}${fileKey()}:`;
    const keys = Object.keys(localStorage).filter((key) => key.startsWith(start) && !key.startsWith(start + session));
    if (!keys.length) return keys;
    const { held, pending } = await navigator.locks.query();
    const there = new Set([...held, ...pending].map(({ name }) => name));
    return keys.filter((key) => !there.has(PREFIX + key.slice(start.length).split(":")[0]));
  };
  const EFFECT = ["Undid an effect that was open when this file was closed", (count) => `Undid ${count} effects that were open when this file was closed`];
  const UPSCALE = ["Put back an image whose upscale wasn't kept when this file was closed", (count) => `Put back ${count} images whose upscales weren't kept when this file was closed`];
  const AGAIN = ["Effects were being made again when this file was closed, change one of them to finish", () => AGAIN[0]];
  // What to say was put back, if anything
  const putBack = async (figma, { temp = [], model: modelled, upscaled, image, larger, stray, beside, holder: id, wrapped, name, layers, made, effect, saved, places = [] }) => {
    for (const each of temp) (await figma.getNodeByIdAsync(each))?.remove();
    const model = modelled && (await figma.getNodeByIdAsync(modelled));
    const hidden = model && model.getSharedPluginData(PLUGIN, "3d-hidden");
    if (hidden) {
      model.fills = model.fills.map((paint) => (paint.imageHash === hidden ? { ...paint, visible: true } : paint));
      model.setSharedPluginData(PLUGIN, "3d-hidden", "");
    }
    const compared = upscaled && (await figma.getNodeByIdAsync(upscaled));
    if (compared) {
      const at = compared.fills.findIndex((paint) => paint.imageHash === larger);
      if (at < 0) return null;
      compared.fills = compared.fills.map((paint, i) => (i === at - 1 && paint.imageHash === image ? { ...paint, visible: true } : paint)).filter((_, i) => i !== at);
      return UPSCALE;
    }
    let again = stray && (await figma.getNodeByIdAsync(stray));
    if (again) {
      while (again.parent && again.parent.id !== beside) again = again.parent;
      if (!again.parent) return null;
      again.remove();
      return AGAIN;
    }
    const holder = id && (await figma.getNodeByIdAsync(id));
    // Its group taken apart or used since, it's been seen to
    if (!holder || (wrapped && holder.getSharedPluginDataKeys(PLUGIN).length)) return null;
    const children = [...holder.children];
    // As has one that's been applied again since, by someone else or their
    // Ligma, with what it's made of new or its settings others
    if (effect && holder.getSharedPluginData(PLUGIN, effect) !== saved) return null;
    if (made.length && !children.some((child) => made.includes(child.id))) return null;
    for (const { id, visible, fills, width, height, transform } of layers) {
      const node = children.find((child) => child.id === id);
      if (!node) continue;
      if (fills) {
        node.resizeWithoutConstraints(width, height);
        node.relativeTransform = transform;
        node.fills = JSON.parse(fills);
      }
      node.visible = visible;
    }
    for (const child of children) if (!made.includes(child.id) && MADE.includes(child.getSharedPluginData(PLUGIN, ROLE))) child.remove();
    // Swapped, the first of two back in before the other's out, as Figma
    // takes a group out once it's empty
    for (const { id, from, parent, index, transform, visible, role } of places) {
      const node = await figma.getNodeByIdAsync(id);
      const home = await figma.getNodeByIdAsync(parent);
      if (!home || node?.parent?.id !== from) continue;
      home.insertChild(Math.min(index, home.children.length), node);
      node.relativeTransform = transform;
      node.visible = visible;
      node.setSharedPluginData(PLUGIN, ROLE, role);
    }
    if (places.length && !holder.removed) holder.name = name;
    // Figma takes empty groups out itself
    if (wrapped && !holder.removed) figma.ungroup(holder);
    return EFFECT;
  };
  let looking = false;
  const look = async () => {
    if (looking || document.visibilityState !== "visible" || !fileKey()) return;
    looking = true;
    try {
      if (!(await left()).length) return;
      const dom = window.__ligmaDom;
      // Not for good, as the API is only there where the file can be edited
      for (let i = 0; !api() || !dom.find("canvas") || dom.find('[class*="progress_bar--"]'); i++) {
        if (i === 240) return;
        await wait(500);
      }
      // One about to take its lock is there by then
      await wait(1000);
      // One tab at a time, as both halves of a split look at once
      await navigator.locks.request(`${PREFIX}look`, async () => {
        await window.__ligmaFigma.back();
        const figma = api();
        const told = [];
        const keys = figma ? await left() : [];
        if (keys.length) figma.commitUndo();
        for (const key of keys) {
          try {
            told.push(await putBack(figma, JSON.parse(localStorage.getItem(key))));
          } catch {
            continue;
          }
          localStorage.removeItem(key);
        }
        if (keys.length) figma.commitUndo();
        for (const what of [EFFECT, UPSCALE, AGAIN]) {
          const count = told.filter((each) => each === what).length;
          if (count) figma.notify(count === 1 ? what[0] : what[1](count), { timeout: 5000 });
        }
      });
    } catch {
    } finally {
      looking = false;
    }
  };
  look();
  document.addEventListener("visibilitychange", look);
})();"#;
