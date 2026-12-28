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
///   and goes too, what others put in it left in its place. `image` is a 3D
///   layer whose image is hidden while its model's drawn over it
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
      return window.figma?.currentPage && window.figma.editorType === "figma" ? window.figma : null;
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
  // Whether it was an effect that's put back
  const putBack = async (figma, { temp = [], image, holder: id, wrapped, layers, made }) => {
    for (const each of temp) (await figma.getNodeByIdAsync(each))?.remove();
    const model = image && (await figma.getNodeByIdAsync(image));
    const hidden = model && model.getSharedPluginData(PLUGIN, "3d-hidden");
    if (hidden) {
      model.fills = model.fills.map((paint) => (paint.imageHash === hidden ? { ...paint, visible: true } : paint));
      model.setSharedPluginData(PLUGIN, "3d-hidden", "");
    }
    const holder = id && (await figma.getNodeByIdAsync(id));
    // Its group taken apart or used since, it's been seen to
    if (!holder || (wrapped && holder.getSharedPluginDataKeys(PLUGIN).length)) return false;
    const children = [...holder.children];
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
    // Figma takes empty groups out itself
    if (wrapped && !holder.removed) figma.ungroup(holder);
    return true;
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
        const figma = api();
        let effects = 0;
        const keys = figma ? await left() : [];
        if (keys.length) figma.commitUndo();
        for (const key of keys) {
          try {
            if (await putBack(figma, JSON.parse(localStorage.getItem(key)))) effects++;
          } catch {
            continue;
          }
          localStorage.removeItem(key);
        }
        if (keys.length) figma.commitUndo();
        if (effects) figma.notify(effects === 1 ? "Undid an effect that was open when this file was closed" : `Undid ${effects} effects that were open when this file was closed`, { timeout: 5000 });
      });
    } catch {
    } finally {
      looking = false;
    }
  };
  look();
  document.addEventListener("visibilitychange", look);
})();"#;
