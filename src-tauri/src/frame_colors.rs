//! Frame colors (Settings > Editor > Layers): frames in the layers panel
//! get a color each, down the list, from a palette: the rainbow over again,
//! red, orange, yellow, green, blue and purple, or a colorway, Sunset, Ocean,
//! Forest, Aurora, Candy or Ember, stepping from one hue to another and
//! back, neighbors lighter and darker by turns. Each shows on the frame's
//! icon, and a guide in that color runs down the indent of everything in them, as a code editor's
//! indent guides do, so it's clear where each frame starts and ends. The
//! frames inside a frame are a step darker. Off by default
//!
//! A design's colors start at the list that holds the most frames side by
//! side, as a board of designs does, so the designs on a board each get
//! their own color rather than the board's. Sections and groups hold frames
//! without being one. The panel draws only the rows in view, each with its
//! layer's ID, so `PAGE_JS` colors those as they're drawn, reading the
//! frames each layer is in from Figma's plugin API. Without Tint rows only
//! the icons and the indents are drawn on, so hover and selection stay
//! Figma's, and the icons
//! of what's in a frame, like images and vectors, take its color too
//!
//! Tint rows, off by default, also washes each row with its frame's color,
//! lightly, from the guides' side, fading toward its name

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::AppHandle;

use crate::settings::Settings;

/// Runs in Figma tabs. `__LIGMA_FRAME_COLORS__` is `{ on, tint, palette, rev }`:
/// the settings when the tab was made. A page loaded later in the same tab may
/// find a newer one in `localStorage`; the higher `rev` wins
const PAGE_JS: &str = r##"(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window) return;
  const KEY = "ligma-frame-colors";
  let state = __LIGMA_FRAME_COLORS__;
  try {
    const stored = JSON.parse(localStorage.getItem(KEY));
    if (stored?.rev > state.rev) state = stored;
  } catch {}

  // The rainbow, in OKLCH hues: red, orange, yellow, green, blue, purple
  const HUES = [25, 60, 95, 150, 240, 305];
  // The other palettes step from one hue to another over 4 frames, and
  // back, each step a third of the way, and frames beside each other
  // lighter and darker by turns, so they stay apart
  const SWEEPS = {
    sunset: [345, 445],
    ocean: [170, 280],
    forest: [95, 185],
    aurora: [150, 310],
    candy: [280, 380],
    ember: [15, 100],
  };
  const STEPS = 4;
  const SHIFT = 0.06;
  // The hue for the frame `index` frames down, and how much lighter or
  // darker it is than the frames around it
  const hueAt = (index) => {
    const sweep = SWEEPS[state.palette];
    if (!sweep) return { hue: HUES[index % HUES.length], shift: 0 };
    const cycle = 2 * (STEPS - 1);
    const step = index % cycle;
    const t = (step < STEPS ? step : cycle - step) / (STEPS - 1);
    return { hue: (sweep[0] + (sweep[1] - sweep[0]) * t) % 360, shift: index % 2 ? -SHIFT : SHIFT / 2 };
  };
  // What counts as a frame. Sections and groups hold frames without being
  // one
  const FRAMES = new Set(["FRAME", "COMPONENT", "COMPONENT_SET", "INSTANCE"]);
  // Rows of Figma's newer layers panel, in Design mode, then of the older
  // one, with layer previews (see layers.rs)
  const NEWER_ROW = '[data-testid="layer-row"], [data-testid="layer-row-with-children"]';
  const OLDER_ROW = '[class*="object_row--row--"]';
  const ROW = `${NEWER_ROW}, ${OLDER_ROW}`;
  const ID = '[data-testid$="-layers-panel-row"]';
  const INDENT = '[class*="object_row--indent--"]';
  // The strip of indents at the start of each row, full height, under the
  // row's name and over Figma's hover and selection, where guides go. In
  // the newer panel, the row's content, `ID`, over the box behind it that
  // Figma draws hover and selection in
  const INDENTS = '[class*="object_row--indents--"]';
  const STRIP = `${INDENTS}, ${ID}`;
  const ICON = '[class*="object_row--layerIcon--"]';
  const CARET = '[data-testid="layers-panel-expand-caret"]';
  const MARKED = "data-ligma-frame-color";
  // A row's type icon: in the newer panel, its first `role="img"`, before
  // its name
  const iconOf = (row) => row.querySelector(ICON) ?? row.querySelector('[role="img"]');

  // Shapes' icons are outlines Figma colors through `stroke`, the rest
  // through `--fpl-icon-color`
  const style = document.createElement("style");
  // With Tint rows, Figma's boxes behind the row's name take the row's
  // color in place of grey and blue: hover paler and whiter, the selected
  // row brighter still, and the band down what's in a selection softly. The
  // newer panel's rows have the wash under their guides instead, over the
  // box Figma draws hover and selection in
  style.textContent = `
    ${ICON}[${MARKED}] .svg-container svg { stroke: var(--fpl-icon-color); }
    ${OLDER_ROW}[${MARKED}][class*="object_row--hovered--"][style*="--ligma-hover"]::after {
      background-color: var(--ligma-hover) !important;
    }
    ${OLDER_ROW}[${MARKED}][class*="object_row--selected--"][style*="--ligma-hover"]::after {
      background-color: var(--ligma-selected) !important;
    }
    ${OLDER_ROW}[${MARKED}][style*="--ligma-hover"]::before {
      background-color: var(--ligma-band) !important;
    }`;

  // A frame's expand arrow is centered this far past where its row's last
  // indent starts, in the older panel, and its guide drawn there, this wide
  const ARROW = 16;
  const GUIDE = 2;
  // In the newer panel, a row's arrow is centered this far before its
  // icon, leaves' too where they'd have one, and each level is this wide
  const NEWER_ARROW = 8;
  const LEVEL = 24;

  // How many frames are directly in `node`, read again at most once a
  // second. Cleared when the file or page changes, as IDs repeat across
  // files
  const counts = new Map();
  let shown = "";
  const framesIn = (node) => {
    const known = counts.get(node.id);
    if (known && performance.now() - known.at < 1000) return known;
    const index = new Map();
    let at = 0;
    const children = "children" in node ? [...node.children] : [];
    // Top to bottom as the panel lists them: last first, but in auto
    // layout in order
    if (!node.layoutMode || node.layoutMode === "NONE") children.reverse();
    for (const child of children) if (FRAMES.has(child.type)) index.set(child.id, at++);
    const order = { at: performance.now(), count: at, index };
    counts.set(node.id, order);
    return order;
  };

  // A frame's color. The frames a design is made of start their colors at
  // the list that holds the most frames side by side, as a board of
  // designs does, each taking the next color of the rainbow, and the frames
  // in each a step darker. A frame holding that list, like the board
  // itself, takes its color from its own list
  let dark = true;
  const shades = new Map();
  const colorOf = (frame) => {
    if (shades.has(frame.id)) return shades.get(frame.id);
    const frames = [];
    for (let at = frame; at && at.type !== "PAGE" && at.type !== "DOCUMENT"; at = at.parent) if (FRAMES.has(at.type)) frames.push(at);
    let start = 0;
    let most = -1;
    // Outermost first, so the outer one wins a tie
    for (let i = frames.length - 1; i >= 0; i--) {
      const count = frames[i].parent ? framesIn(frames[i].parent).count : 0;
      if (count > most) [most, start] = [count, i];
    }
    const first = frames[start];
    const { hue, shift } = hueAt(first.parent ? framesIn(first.parent).index.get(first.id) ?? 0 : 0);
    // Each step darker, from light enough to read on the panel
    const lightness = shift + (dark ? Math.max(0.48, 0.8 - start * 0.11) : Math.max(0.34, 0.62 - start * 0.09));
    const color = `oklch(${lightness.toFixed(3)} ${dark ? 0.15 : 0.17} ${Math.round(hue)})`;
    shades.set(frame.id, color);
    return color;
  };

  // The async lookup, as the sync one throws with dynamic page loading.
  // The rows are on the current page, which is loaded, so it's quick
  const nodeOf = (figma, row) => {
    const id = row.querySelector(ID)?.dataset.testid?.slice(0, -"-layers-panel-row".length);
    try {
      return id ? figma.getNodeByIdAsync(id).catch(() => null) : null;
    } catch {
      return null;
    }
  };

  const LOOKS = ["--ligma-hover", "--ligma-selected", "--ligma-band"];
  const GUIDES = ["background-image", "background-position", "background-size", "background-repeat"];
  const clear = (row) => {
    row.removeAttribute(MARKED);
    row.style.removeProperty("background-image");
    for (const property of LOOKS) row.style.removeProperty(property);
    const strip = row.querySelector(`:is(${STRIP})[${MARKED}]`);
    if (strip) {
      for (const property of GUIDES) strip.style.removeProperty(property);
      strip.removeAttribute(MARKED);
    }
    const icon = iconOf(row);
    if (icon?.hasAttribute(MARKED)) {
      icon.style.removeProperty("--fpl-icon-color");
      icon.removeAttribute(MARKED);
    }
  };

  // For each layer `node` is in, its color, or null if it isn't a frame, from
  // the nearest out. Rows next to each other are mostly in the same one
  const around = new Map();
  const framesAround = (node) => {
    const parent = node.parent;
    if (!parent || parent.type === "PAGE" || parent.type === "DOCUMENT") return [];
    const { id } = parent;
    if (!around.has(id)) around.set(id, [FRAMES.has(parent.type) ? colorOf(parent) : null, ...framesAround(parent)]);
    return around.get(id);
  };

  const isOpen = (node) => {
    try {
      return !!node.expanded;
    } catch {
      return false;
    }
  };

  // What each row was last drawn for: `{ node, caret, key }`, `key` all
  // that how it looks comes from but for where its parts are
  const drawn = new WeakMap();
  // The rows changed since the last paint, whether rows came, went or are
  // another layer's now, and whether all of them are to be done over
  let changed = new Set();
  let moved = false;
  let all = true;
  // When all rows were last looked at. A second on, any change has them all
  // looked at again, as `counts` are read again
  let looked = -Infinity;

  // Each row: its icon in its frame's color, or the color of the frame
  // it's in, a guide down the column of each frame it's in, in that frame's
  // color, and below an open frame's arrow, the start of its own. Those that
  // haven't changed and would look the same are left as they are, as the
  // panel changes with each layer pointed at, letter typed and row scrolled to
  const paintRows = async () => {
    const dirty = changed;
    let everything = all;
    let some = !moved && performance.now() - looked < 1000;
    changed = new Set();
    moved = all = false;
    const figma = window.figma;
    if (!state.on || !figma || !panel) {
      for (const row of document.querySelectorAll(`:is(${ROW})[${MARKED}]`)) clear(row);
      all = true;
      return;
    }
    let nodes;
    try {
      const where = `${location.pathname} ${figma.currentPage.id}`;
      if (where !== shown) {
        shown = where;
        counts.clear();
        everything = true;
      }
      some &&= !everything;
      if (!some) looked = performance.now();
      nodes = await Promise.all(
        (some ? [...dirty] : [...panel.querySelectorAll(ROW)]).map(async (row) => {
          const known = !everything && !dirty.has(row) && drawn.get(row);
          return known?.node ? [row, known.node, known] : [row, await nodeOf(figma, row)];
        }),
      );
    } catch {
      all = true;
      return;
    }
    if (!state.on) return;
    shades.clear();
    around.clear();
    // Everything is measured before anything is written, so the rows lay
    // out once rather than once each
    const rows = nodes.filter(([row]) => row.isConnected);
    // Light text on the panel means a dark theme
    const text = !some && rows[0] && getComputedStyle(rows[0][0]).color.match(/[\d.]+/g)?.map(Number);
    if (text) dark = 0.299 * text[0] + 0.587 * text[1] + 0.114 * text[2] > 128;
    const measured = [];
    const measure = (row, node, around, expanded, caret) => {
      const newer = node && row.matches(NEWER_ROW);
      const strip = node && row.querySelector(newer ? ID : INDENTS);
      if (!strip) return { row, node };
      const box = strip.getBoundingClientRect();
      // In a hidden panel, so where its parts are is still to be seen
      if (!box.width && !box.height) all = true;
      const arrowBox = (caret?.querySelector("svg") ?? caret)?.getBoundingClientRect();
      const top = arrowBox && Math.round(arrowBox.bottom - box.top - 2);
      if (!newer) {
        const indents = [...strip.querySelectorAll(INDENT)].map((indent) => indent.getBoundingClientRect().left - box.left);
        return { row, node, strip, indents, top, arrow: ARROW, around, expanded };
      }
      // A level for each layer it's in, the last its own arrow, told from
      // its icon, as the row says neither its level nor whether it's open
      const icon = iconOf(row)?.getBoundingClientRect();
      if (!icon) return { row, node };
      const depth = around.length;
      const own = icon.left - box.left - NEWER_ARROW;
      const indents = Array.from({ length: depth + 1 }, (_, i) => own - (depth - i) * LEVEL);
      return { row, node, strip, indents, top, arrow: 0, around, expanded, newer };
    };
    for (const [row, found, known] of rows) {
      let node = found;
      let [frames, own, expanded] = [[], null, false];
      const caret = known ? known.caret : row.querySelector(CARET);
      try {
        if (node) {
          frames = framesAround(node);
          own = FRAMES.has(node.type) ? colorOf(node) : null;
          expanded = row.matches(NEWER_ROW) ? !!caret && isOpen(node) : /object_row--expanded--/.test(row.className);
        }
      } catch {
        // Deleted since
        node = null;
      }
      const key = node && [dark, state.tint, expanded, own, ...frames].join();
      if (known && known.key === key) continue;
      drawn.set(row, { node, caret, key });
      measured.push({ own, ...measure(row, node, frames, expanded, caret) });
    }
    for (const { row, node, strip, indents, top, arrow, around, own, expanded, newer } of measured) {
      if (!node) {
        if (row.hasAttribute(MARKED)) clear(row);
        continue;
      }
      if (!strip) continue;
      const layers = [];
      // The nearest frame it's in, for its icon
      let within = null;
      for (const [i, color] of around.entries()) {
        const column = indents.length - i - 2;
        if (column < 0) break;
        if (!color) continue;
        const x = Math.round(indents[column] + arrow - GUIDE / 2);
        within ??= color;
        layers.push({ color, position: `${x}px 0`, size: `${GUIDE}px 100%` });
      }
      const tint = own ?? within;
      if (own && top != null && expanded && indents.length) {
        const x = Math.round(indents.at(-1) + arrow - GUIDE / 2);
        layers.push({ color: own, position: `${x}px ${top}px`, size: `${GUIDE}px calc(100% - ${top}px)` });
      }
      // With Tint rows, a wash of the frame's color from the guides' side,
      // fading toward the name. In the older panel it's the row's own
      // background, under Figma's hover and selection, which cover it as
      // they would the row. In the newer one it's drawn over the row, and
      // its hover and selection show through it tinted
      const wash = state.tint && tint ? `linear-gradient(90deg, ${tint.replace(")", " / 0.13)")}, ${tint.replace(")", " / 0.03)")} 70%)` : "";
      const set = (property, value) => {
        if (strip.style.getPropertyValue(property) !== value) strip.style.setProperty(property, value);
      };
      // In the newer panel, the wash is the strip's last layer, under the
      // guides
      const over = newer ? wash : "";
      if (over) layers.push({ image: over, position: "0 0", size: "100% 100%" });
      if (layers.length) {
        set(GUIDES[0], layers.map(({ color, image }) => image ?? `linear-gradient(${color}, ${color})`).join(", "));
        set(GUIDES[1], layers.map(({ position }) => position).join(", "));
        set(GUIDES[2], layers.map(({ size }) => size).join(", "));
        set(GUIDES[3], "no-repeat");
      } else {
        for (const property of GUIDES) strip.style.removeProperty(property);
      }
      if (layers.length) strip.setAttribute(MARKED, "");
      else strip.removeAttribute(MARKED);
      const icon = iconOf(row);
      if (icon) {
        if (tint) {
          if (icon.style.getPropertyValue("--fpl-icon-color") !== tint) icon.style.setProperty("--fpl-icon-color", tint);
          icon.setAttribute(MARKED, "");
        } else if (icon.hasAttribute(MARKED)) {
          icon.style.removeProperty("--fpl-icon-color");
          icon.removeAttribute(MARKED);
        }
      }
      const backdrop = newer ? "" : wash;
      if (row.style.getPropertyValue("background-image") !== backdrop) {
        if (backdrop) row.style.setProperty("background-image", backdrop);
        else row.style.removeProperty("background-image");
      }
      // The older panel's hover and selection take the row's color
      const hue = backdrop && tint.match(/([\d.]+)\)$/)?.[1];
      const looks = hue
        ? dark
          ? { "--ligma-hover": `oklch(0.93 0.07 ${hue} / 0.16)`, "--ligma-selected": `oklch(0.86 0.13 ${hue} / 0.36)`, "--ligma-band": `oklch(0.86 0.12 ${hue} / 0.14)` }
          : { "--ligma-hover": `oklch(0.95 0.05 ${hue})`, "--ligma-selected": `oklch(0.87 0.1 ${hue})`, "--ligma-band": `oklch(0.95 0.045 ${hue})` }
        : {};
      for (const property of LOOKS) {
        const value = looks[property] ?? "";
        if (row.style.getPropertyValue(property) === value) continue;
        if (value) row.style.setProperty(property, value);
        else row.style.removeProperty(property);
      }
      if (layers.length || tint) row.setAttribute(MARKED, "");
      else row.removeAttribute(MARKED);
    }
  };

  // One paint at a time, and one more a little after, once `counts` can be
  // read again, for frames added, moved or reordered since. `late` is -1
  // while that one is on its way, so it doesn't queue another
  let painting = false;
  let again = false;
  let late = 0;
  const paint = async () => {
    if (painting) {
      again = true;
      return;
    }
    painting = true;
    try {
      await paintRows();
    } finally {
      painting = false;
      if (again) {
        again = false;
        queue();
      } else if (late === -1) {
        late = 0;
      } else if (state.on && !late) {
        late = setTimeout(() => {
          late = -1;
          all = true;
          queue();
        }, 1100);
      }
    }
  };

  // Colors the rows as the panel draws them, scrolls or changes, once a
  // frame
  let panel = null;
  let queued = false;
  const queue = () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      paint();
    });
  };
  const observer = new MutationObserver((records) => {
    for (const { type, target, attributeName } of records) {
      const row = target.closest(ROW);
      if (row && !all) changed.add(row);
      if (!row || (type === "attributes" && attributeName !== "class")) moved = true;
    }
    // A hidden tab isn't painted, and holds on to none that go meanwhile
    if (changed.size > 500) all = true;
    if (all) changed.clear();
    queue();
  });
  const watch = () => {
    const found = state.on ? window.__ligmaDom.find('[data-testid="objects-panel"]') : null;
    if (found === panel) return;
    observer.disconnect();
    panel = found;
    if (panel) {
      observer.observe(panel, { childList: true, subtree: true, attributes: true, attributeFilter: ["data-testid", "class", "aria-level", "aria-expanded"] });
      all = true;
      queue();
    }
  };
  // The panel comes and goes with the file, the page and the left sidebar
  let watching = 0;

  const apply = (next) => {
    state = next;
    if (state.on && !style.isConnected) document.head.append(style);
    if (state.on && !watching) watching = setInterval(watch, 1000);
    else if (!state.on && watching) {
      clearInterval(watching);
      watching = 0;
    }
    watch();
    all = true;
    paint();
    if (!state.on) style.remove();
  };
  // From Ligma, when the setting changes
  window.__ligmaFrameColors = (next) => {
    try {
      localStorage.setItem(KEY, JSON.stringify(next));
    } catch {}
    apply(next);
  };
  // From another tab, or while this one was frozen and missed it
  const sync = () => {
    try {
      const stored = JSON.parse(localStorage.getItem(KEY));
      if (stored?.rev > state.rev) apply(stored);
    } catch {}
  };
  addEventListener("storage", (event) => event.key === KEY && sync());
  document.addEventListener("visibilitychange", () => document.visibilityState === "visible" && sync());
  const start = () => apply(state);
  if (document.head) start();
  else document.addEventListener("DOMContentLoaded", start, { once: true });
})()"##;

/// The setting, whether rows are tinted too, and the palette, by its place
/// in `PALETTES`
static ON: AtomicBool = AtomicBool::new(false);
static TINT: AtomicBool = AtomicBool::new(false);
static PALETTE: AtomicUsize = AtomicUsize::new(0);

/// The palettes `PAGE_JS` knows, Rainbow first and the default
const PALETTES: [&str; 7] = ["rainbow", "sunset", "ocean", "forest", "aurora", "candy", "ember"];

/// When the settings last changed, for `PAGE_JS` to tell them from older
/// ones in `localStorage`. Launch counts as a change
static REV: AtomicU64 = AtomicU64::new(0);

fn palette(settings: &Settings) -> usize {
    PALETTES.iter().position(|&name| name == settings.frame_palette).unwrap_or(0)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}

fn state() -> String {
    let (on, rev) = (ON.load(Ordering::Relaxed), REV.load(Ordering::Relaxed));
    let palette = PALETTES[PALETTE.load(Ordering::Relaxed).min(PALETTES.len() - 1)];
    let tint = TINT.load(Ordering::Relaxed);
    format!(r#"{{"on":{on},"tint":{tint},"palette":"{palette}","rev":{rev}}}"#)
}

/// Call at launch, before any tab
pub fn init(settings: &Settings) {
    ON.store(settings.frame_colors, Ordering::Relaxed);
    TINT.store(settings.frame_tint, Ordering::Relaxed);
    PALETTE.store(palette(settings), Ordering::Relaxed);
    REV.store(now(), Ordering::Relaxed);
}

/// `PAGE_JS`, for a new Figma tab
pub fn page_js() -> String {
    PAGE_JS.replace("__LIGMA_FRAME_COLORS__", &state())
}

/// Sends a changed setting to every loaded tab
pub fn apply_settings(app: &AppHandle, settings: &Settings) {
    let on = ON.swap(settings.frame_colors, Ordering::Relaxed) != settings.frame_colors;
    let palette = PALETTE.swap(palette(settings), Ordering::Relaxed) != palette(settings);
    let tint = TINT.swap(settings.frame_tint, Ordering::Relaxed) != settings.frame_tint;
    if !on && !palette && !tint {
        return;
    }
    REV.store(now(), Ordering::Relaxed);
    let script = format!("window.__ligmaFrameColors?.({})", state());
    for webview in crate::tabs::scriptable_tabs(app) {
        let _ = webview.eval(&script);
    }
}
