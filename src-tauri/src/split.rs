//! Split view: two file tabs of a window share its canvas, each in its own
//! half, under one set of Figma's panels and one toolbar, the focused tab's
//!
//! Both tabs' webviews fill the window below the tab bar, as any tab's
//! does, and are clipped to their parts of it: the other tab to its half of
//! the focused tab's canvas, less the focused tab's toolbar and the menus
//! and tooltips it has open, and the focused tab to everything else. So
//! there's one set of panels and one toolbar, the focused tab's, where they
//! always are, and the other tab's toolbar is hidden in its page. A click
//! in the other half reaches that tab's page, which tells Ligma
//! (`PAGE_JS`), and the two swap. The halves sit side by side, or stacked
//! when the canvas is no wider than 10:9. `layout` runs every
//! `LAYOUT_EVERY` while a window is split, to follow the toolbar, image bar,
//! menus and tooltips as they come and go. Those are cut out to their own
//! rounded shapes, so nothing of the page around them shows
//!
//! A gap between the halves shows the tab bar's page, which fills the
//! window behind the tabs while it's split, and draws the divider there
//! (`showDivider` in index.html). Dragging it sets how the canvas is shared
//! (`set_split_ratio` in tabs.rs)
//!
//! Clipping takes a window region on Windows, which clips clicks too. On
//! macOS it takes a layer mask, with `hitTest:` patched to match (see
//! wkwebview.rs). On Linux the page is masked, and passes the pointer
//! outside its region on to the page beneath (see `clip` in
//! runtime-electron)
//!
//! Which tabs are split lives with the tabs (see tabs.rs). A tab dragged
//! over either half of a window's canvas splits it with the tab there;
//! `show_hint` marks where it would go
//!
//! Objects dragged from one half into the other move files (`CARRY_JS`):
//! as the drag crosses over, the page they're in copies them, through
//! Figma's own copy, to a clipboard of its own rather than the system's,
//! and asks Ligma (see `watch`) to `carry` them. The other page pastes them, by the same
//! means, focused, as Figma only pastes then. Until the button's let go,
//! both pages keep their copy under the pointer, Ligma telling them where
//! it is, so it shows on whichever side of the split it's over, and the
//! half the pointer's in is focused. Let go, the page whose half it's in
//! keeps it and the other deletes its own
//!
//! With `uniformSplit` off, neither webview is clipped: each is placed in
//! its half of where tabs go, with its own panels and toolbar, and nothing
//! is carried between them. With `splitView` off, no window is split

use std::collections::HashMap;
use std::sync::{Condvar, Mutex};

use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, PhysicalPosition, PhysicalSize, Webview, WebviewUrl, WebviewWindowBuilder,
    Window,
};

/// In every tab. Ligma marks the tab in the half that isn't focused
/// (`__ligmaSplit`), which hides its toolbar and image bar; pressing in it
/// asks Ligma to focus it. Asking is leaving a request for `watch` to take:
/// a page can only open windows, Ligma's usual way in, so many times per
/// click, and a drag may come long after it
pub const PAGE_JS: &str = r#"(() => {
  if (window.top !== window) return;
  const style = document.createElement("style");
  style.textContent = `
    .ligma-split-other [data-testid="design-toolbelt-wrapper"],
    .ligma-split-other [data-secondary-toolbelt],
    .ligma-split-other [data-ligma-recolor],
    .ligma-split-other [data-ligma-objects=""] { visibility: hidden !important; }
  `;
  const mount = () => (document.head ? (document.head.append(style), true) : false);
  if (!mount()) document.addEventListener("DOMContentLoaded", mount, { once: true });
  let other = false;
  // This page's half and the other's, `[left, top, right, bottom]` in CSS
  // pixels, while split
  let halves = null;
  Object.defineProperty(window, "__ligmaSplit", {
    value: (value, shared = null, uniform = true) => {
      other = value;
      halves = shared;
      document.documentElement.classList.toggle("ligma-split-other", value && uniform);
    },
  });
  Object.defineProperty(window, "__ligmaSplitHalves", { get: () => halves });
  // What the page asks of Ligma, which `watch` takes while a button's
  // held: "focus", or "carry", which focuses too
  let request = null;
  Object.defineProperty(window, "__ligmaSplitAsk", {
    value: (asked) => {
      if (request !== "carry") request = asked;
    },
  });
  Object.defineProperty(window, "__ligmaSplitTake", {
    value: () => {
      const asked = request;
      request = null;
      return asked;
    },
  });
  addEventListener(
    "pointerdown",
    () => {
      if (!other) return;
      other = false;
      window.__ligmaSplitAsk("focus");
    },
    true,
  );
})();"#;

/// In every tab, after `PAGE_JS`: objects dragged across a split (see the
/// module's doc). Uses the Plugin API Figma exposes on the page, and its
/// `focus-target` input, which its copy and paste listen on
pub const CARRY_JS: &str = r#"(() => {
  if (window.top !== window) return;
  const api = () => window.__ligmaFigma?.design() ?? null;
  const inside = (r, x, y) => r && x >= r[0] && x < r[2] && y >= r[1] && y < r[3];
  const canvasMiddle = () => {
    let best = null;
    for (const c of document.querySelectorAll("canvas")) {
      const r = c.getBoundingClientRect();
      if (!best || r.width * r.height > best.width * best.height) best = r;
    }
    return best && [best.left + best.width / 2, best.top + best.height / 2];
  };
  // The point of the canvas at `x`, `y` in CSS pixels
  const world = (figma, x, y) => {
    const middle = canvasMiddle();
    const { center, zoom } = figma.viewport;
    return middle && { x: center.x + (x - middle[0]) / zoom, y: center.y + (y - middle[1]) / zoom };
  };
  const spot = (n) => n.absoluteBoundingBox ?? { x: n.x, y: n.y };
  const box = (nodes) => {
    const spots = nodes.map(spot);
    return { x: Math.min(...spots.map((b) => b.x)), y: Math.min(...spots.map((b) => b.y)) };
  };
  // Where each of `nodes` is from the corner of them all
  const spread = (nodes) => {
    const corner = box(nodes);
    return new Map(nodes.map((n) => [n, { x: spot(n).x - corner.x, y: spot(n).y - corner.y }]));
  };
  // The main components in `nodes`, which Figma may paste instances of
  const mains = (nodes) => nodes.map((n) => window.__ligmaFigma.of(n)).flatMap((n) => [n, ...(n.findAll?.(() => true) ?? [])]).filter((n) => n.type === "COMPONENT").length;
  const clipboard = (type, data) => {
    const target = document.querySelector("input.focus-target");
    if (!target) return false;
    target.focus();
    return !target.dispatchEvent(new ClipboardEvent(type, { clipboardData: data, bubbles: true, cancelable: true }));
  };
  // Out: a press on the canvas that Figma makes a drag of the selection:
  // pressed on it, or moving it, not a selection box or a pan. Crossing
  // into the other half carries it over. The selection is read as the
  // pointer first moves, once Figma has selected what was pressed on and
  // before it moves it
  let press = null;
  // What's in a layer that someone else may change while it's carried, but
  // for where it is, which the drag does, and what color a variable has
  // there. Only the first of it for one with very many layers
  const contents = (layer) => {
    const nodes = [window.__ligmaFigma.of(layer)].flatMap((node) => [node, ...(node.findAll?.(() => true) ?? [])]);
    const looks = (n) => (nodes.length > 1000 ? [] : [n.name, n.visible, n.opacity, n.fills, n.strokes, n.effects]);
    return JSON.stringify(nodes.map((n) => [n.id, n.characters, n.width, n.height, ...looks(n)]), (_, value) => (Object.keys(value?.boundVariables ?? {}).length ? value.boundVariables : value));
  };
  let out = null;
  let held = false;
  addEventListener("pointerdown", (e) => {
    press = null;
    held = e.button === 0;
    const figma = held && inside(window.__ligmaSplitHalves?.mine, e.clientX, e.clientY) && api();
    if (!figma) return;
    const pointer = world(figma, e.clientX, e.clientY);
    if (pointer) press = { pointer, nodes: null };
  }, true);
  // A frame at the top level is dragged by its name too, above it
  const under = (figma, nodes, point) => {
    const label = 24 / figma.viewport.zoom;
    return nodes.some((n) => {
      const b = n.absoluteBoundingBox;
      const above = n.parent?.type === "PAGE" && ["FRAME", "SECTION", "COMPONENT", "COMPONENT_SET"].includes(n.type) ? label : 0;
      return b && point.x >= b.x && point.x <= b.x + b.width && point.y >= b.y - above && point.y <= b.y + b.height;
    });
  };
  addEventListener("pointermove", (e) => {
    if (!press || !(e.buttons & 1)) return;
    const figma = api();
    const halves = window.__ligmaSplitHalves;
    if (!figma || !halves) return;
    if (!press.nodes) {
      const selection = figma.currentPage.selection;
      if (!selection.length) return (press = null);
      press.nodes = selection;
      press.at = box(selection);
      press.spread = spread(selection);
      press.from = selection.map((node) => ({ node, parent: node.parent, index: node.parent?.children?.indexOf(node), at: node.relativeTransform }));
      press.on = under(figma, selection, press.pointer);
    }
    if (!inside(halves.theirs, e.clientX, e.clientY)) return;
    const nodes = press.nodes.filter((n) => !n.removed);
    const now = nodes.length && box(nodes);
    const moving = now && (Math.abs(now.x - press.at.x) > 0.01 || Math.abs(now.y - press.at.y) > 0.01);
    if (!press.on && !moving) return;
    const data = new DataTransfer();
    if (!clipboard("copy", data) || !data.getData("text/html")) return;
    // Where it was grabbed, from where it was when pressed
    out = { nodes, spread: press.spread, from: press.from, was: nodes.map(contents), mains: mains(nodes), html: data.getData("text/html"), offset: { x: press.at.x - press.pointer.x, y: press.at.y - press.pointer.y }, at: [e.clientX, e.clientY] };
    press = null;
    window.__ligmaSplitAsk?.("carry");
  }, true);
  addEventListener("pointerup", () => {
    press = null;
    held = false;
  }, true);
  Object.defineProperty(window, "__ligmaCarryOut", {
    value: () => out && { html: out.html, offset: out.offset, count: out.nodes.length, at: out.at, mains: out.mains, file: location.pathname },
  });
  // Puts `nodes` with `offset` from the point of the canvas at `x`, `y`, as
  // they were `spread`. Each goes to its own place, not as far as the rest,
  // so one Figma moves itself or won't have moved, as a connector may be,
  // doesn't take the others along. True if they're all there
  const follow = (figma, { nodes, spread, offset }, x, y) => {
    const pointer = world(figma, x, y);
    if (!pointer) return true;
    const away = (node) => {
      const [at, from] = [spot(node), spread.get(node)];
      return { x: pointer.x + offset.x + from.x - at.x, y: pointer.y + offset.y + from.y - at.y };
    };
    const there = nodes.filter((n) => !n.removed);
    for (const node of there) {
      try {
        const by = away(node);
        if (Math.abs(by.x) > 1e-6) node.x += by.x;
        if (Math.abs(by.y) > 1e-6) node.y += by.y;
      } catch {}
    }
    return there.every((node) => {
      const by = away(node);
      return Math.abs(by.x) < 1 && Math.abs(by.y) < 1;
    });
  };
  // Keeps what's carried out under the pointer too, for it coming back
  Object.defineProperty(window, "__ligmaCarryFollow", {
    value: (x, y) => {
      const figma = api();
      if (figma && out) follow(figma, out, x, y);
    },
  });
  // Once they're in the other file, after Figma has finished the drag here:
  // it won't take them away mid-drag. Where only a copy came in, they go
  // back where they were instead
  Object.defineProperty(window, "__ligmaCarryDone", {
    value: (moved) => {
      const { nodes = [], was = [], from = [] } = out ?? {};
      out = null;
      if (!moved) {
        // On the page they're on, as another may be shown since
        const kept = nodes.filter((n) => !n.removed);
        let page = kept[0];
        while (page && page.type !== "PAGE") page = page.parent;
        if (page) page.selection = kept;
        return;
      }
      // Tried until they're gone: once the drag here has ended, or after a
      // while if this page never hears of the button going up
      const started = performance.now();
      const remove = () => {
        const waiting = held && performance.now() - started < 1500;
        if (!waiting && moved === "copied") {
          for (const { node, parent, index, at } of from.sort((a, b) => a.index - b.index)) {
            try {
              if (node.parent.id !== parent.id) parent.insertChild(Math.min(index, parent.children.length), node);
              node.relativeTransform = at;
            } catch {}
          }
          return;
        }
        if (!waiting) {
          nodes.forEach((node, i) => {
            try {
              // One changed since it was copied stays, as that's only here
              if (!node.removed && contents(node) === was[i]) node.remove();
            } catch {}
          });
        }
        if (nodes.some((n) => !n.removed) && performance.now() - started < 5000) setTimeout(remove, 100);
      };
      setTimeout(remove, 50);
    },
  });

  // In: pasted, then kept under the pointer at the top level. What came in
  // is as many as were carried that are selected, as Figma selects what it
  // pastes, and weren't there before. Others may add layers meanwhile, so
  // with any doubt nothing on the page is touched. Figma pastes into the
  // page that's shown by then, so each one shown meanwhile is looked at
  let carried = null;
  // The ids in the page and in each layer Figma may paste into, those at
  // one of `points`
  const within = (page, points) => {
    const known = new Map();
    const look = (parent) => {
      known.set(parent.id, new Set(parent.children.map((n) => n.id)));
      for (const n of parent.children) {
        if (!("children" in n) || n.type === "INSTANCE") continue;
        const b = n.absoluteBoundingBox;
        if (!b || points.some((p) => p && p.x >= b.x && p.x <= b.x + b.width && p.y >= b.y && p.y <= b.y + b.height)) look(n);
      }
    };
    look(window.__ligmaFigma.of(page));
    return known;
  };
  Object.defineProperty(window, "__ligmaCarryIn", {
    value: ({ html, offset, count, at, mains, file }) => {
      const figma = api();
      carried = null;
      if (!figma) return;
      figma.currentPage.selection = [];
      const data = new DataTransfer();
      data.setData("text/html", html);
      data.setData("text/plain", "");
      const page = figma.currentPage;
      const pages = new Map([[page, within(page, [figma.viewport.center, world(figma, ...at)])]]);
      // Figma doesn't always mark the paste as handled: what lands tells
      clipboard("paste", data);
      const now = (carried = { offset, page, pages, count, mains, file, nodes: null, at: null, started: performance.now() });
      const look = () => {
        if (carried !== now || now.nodes) return;
        if (api()) landed();
        requestAnimationFrame(look);
      };
      look();
    },
  });
  // Pasting can take a moment, and another page can be shown meanwhile
  const landed = () => {
    if (!carried.nodes) {
      const { pages, count } = carried;
      const { currentPage: shown, viewport } = api();
      if (![...pages.keys()].some(({ id }) => id === shown.id)) pages.set(shown, within(shown, [viewport.center]));
      let fresh = [];
      let page;
      for (const [each, before] of pages) {
        page = each;
        fresh = page.selection.filter((n) => before.has(n.parent?.id) && !before.get(n.parent.id).has(n.id));
        if (fresh.length === count) break;
      }
      if (fresh.length !== count) return null;
      Object.assign(carried, { page, nodes: fresh });
      for (const node of fresh) {
        if (node.parent.id === page.id) continue;
        try {
          page.appendChild(node);
        } catch {}
      }
      carried.spread = spread(fresh);
    }
    return carried.nodes;
  };
  Object.defineProperty(window, "__ligmaCarryMove", {
    value: (x, y) => {
      const figma = api();
      if (!figma || !carried) return;
      carried.at = [x, y];
      if (landed()) carried.there = follow(figma, carried, x, y);
    },
  });
  // With `keep`, true if what was carried came in, false if not, and
  // "copied" if the main components in it are still only where they were,
  // as deleting them there would leave their instances without, or if some
  // of it couldn't be put where it was dropped; without,
  // it's deleted again, not undone, as the last to undo may be the user's.
  // Null while the paste is still landing, for a while
  Object.defineProperty(window, "__ligmaCarryEnd", {
    value: (keep) => {
      const figma = api();
      if (!carried) return false;
      // Its layers may be selected a moment after they're there, and
      // Figma's API can be out of reach for a moment while it pastes
      carried.ended ??= performance.now();
      const waiting = performance.now() - carried.started < 3000 || performance.now() - carried.ended < 500;
      if (!figma) return waiting ? null : ((carried = null), false);
      if (!landed()) {
        if (waiting) return null;
      } else if (carried.at) {
        window.__ligmaCarryMove(...carried.at);
      }
      const { page, file, there = true } = carried;
      const had = carried.mains;
      const nodes = carried.nodes?.filter((n) => !n.removed) ?? [];
      carried = null;
      if (!keep) {
        for (const node of nodes) {
          try {
            node.remove();
          } catch {}
        }
        return false;
      }
      if (nodes.length) page.selection = nodes;
      if (nodes.length && !there) return "copied";
      if (nodes.length && had && (file === location.pathname || mains(nodes) < had)) return "copied";
      return nodes.length > 0;
    },
  });
})();"#;

/// Where Figma's canvas is, as `{ canvas, floating }` in CSS pixels, or
/// null outside an editor. The canvas is the largest `<canvas>`, as in
/// `CROP_JS` (tabs.rs), as `[left, top, right, bottom]`. What floats over it
/// is the toolbar, the bars above it, like the image bar, and open menus
/// and tooltips, each as `[left, top, right, bottom, corner radius]`
const GEOMETRY_JS: &str = r#"(() => {
  const area = (r) => r.width * r.height;
  let canvas = null, r = null;
  for (const c of document.querySelectorAll("canvas")) {
    const b = c.getBoundingClientRect();
    if (!r || area(b) > area(r)) [canvas, r] = [c, b];
  }
  if (!canvas || area(r) < innerWidth * innerHeight * 0.2) return null;
  const left = Math.max(0, r.left), top = Math.max(0, r.top);
  const right = Math.min(innerWidth, r.right), bottom = Math.min(innerHeight, r.bottom);
  const floating = [];
  const add = (el) => {
    const style = getComputedStyle(el);
    const e = el.getBoundingClientRect();
    if (style.display === "none" || style.visibility === "hidden" || !area(e)) return;
    if (area(e) > innerWidth * innerHeight * 0.4) return;
    floating.push([e.left, e.top, e.right, e.bottom, parseFloat(style.borderTopLeftRadius) || 0]);
  };
  const SHAPES = [
    '[data-testid="design-toolbelt-wrapper"] [role="toolbar"]',
    '[data-secondary-toolbelt="true"] > div',
    // Ligma's own bars in its place, while recoloring or picking objects
    "[data-ligma-recolor] > div",
    '[data-ligma-objects=""] > div',
    "[data-is-the-tooltip]",
    '[role="menu"]',
    '[role="listbox"]',
  ];
  const selector = SHAPES.join(", ");
  const holds = (el) => !!el.querySelector(selector);
  // A shape holding another, like the toolbar's once the image bar is in
  // it, would cover the space between them: it's taken by its parts
  const addParts = (el) => {
    for (const child of el.children) {
      if (child.matches(selector)) continue;
      if (holds(child)) addParts(child);
      else add(child);
    }
  };
  for (const el of document.querySelectorAll(selector)) {
    if (holds(el)) addParts(el);
    else add(el);
  }
  return { canvas: [left, top, right, bottom], floating };
})()"#;

/// The gap between the halves, where the divider shows, in CSS pixels
const GAP: f64 = 6.0;

/// How far either half may be dragged to: its share of the canvas
const RATIO: (f64, f64) = (0.15, 0.85);

/// `[left, top, right, bottom]`
pub type Rect = [f64; 4];

/// A rect with rounded corners: `[left, top, right, bottom, radius]`
pub type Shape = [f64; 5];

#[derive(serde::Deserialize)]
struct Geometry {
    canvas: Rect,
    floating: Vec<Shape>,
}

/// What of a tab's webview shows: the union of `add` less `cut`, in its
/// logical pixels from its top left
#[derive(Clone, PartialEq)]
pub struct Region {
    pub add: Vec<Shape>,
    pub cut: Vec<Shape>,
}

impl Region {
    /// As rects alone, corners square
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn rects(&self) -> Vec<Rect> {
        let rect = |s: &Shape| [s[0], s[1], s[2], s[3]];
        let cut: Vec<Rect> = self.cut.iter().map(rect).collect();
        subtract_all(self.add.iter().map(rect).collect(), &cut)
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn scaled(&self, by: f64) -> Region {
        let scale = |shapes: &[Shape]| shapes.iter().map(|s| s.map(|v| v * by)).collect();
        Region { add: scale(&self.add), cut: scale(&self.cut) }
    }
}

fn square(r: Rect) -> Shape {
    [r[0], r[1], r[2], r[3], 0.0]
}

/// How often a split window's layout is checked
pub const LAYOUT_EVERY: std::time::Duration = std::time::Duration::from_millis(100);

fn is_empty(r: &Rect) -> bool {
    r[2] <= r[0] || r[3] <= r[1]
}

/// What's left of `a` without `b`, as up to four rects
fn subtract(a: Rect, b: Rect) -> Vec<Rect> {
    let overlap = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    if is_empty(&overlap) {
        return vec![a];
    }
    let parts = [
        [a[0], a[1], a[2], overlap[1]],
        [a[0], overlap[3], a[2], a[3]],
        [a[0], overlap[1], overlap[0], overlap[3]],
        [overlap[2], overlap[1], a[2], overlap[3]],
    ];
    parts.into_iter().filter(|part| !is_empty(part)).collect()
}

fn subtract_all(rects: Vec<Rect>, cut: &[Rect]) -> Vec<Rect> {
    cut.iter().fold(rects, |rects, &b| rects.into_iter().flat_map(|a| subtract(a, b)).collect())
}

/// Whether `canvas` splits side by side: unless it's no wider than 10:9
fn side_by_side(canvas: Rect) -> bool {
    (canvas[2] - canvas[0]) * 9.0 > (canvas[3] - canvas[1]) * 10.0
}

/// The two halves of `canvas`, first then second, the first taking `ratio`
/// of it, side by side or stacked, and the `gap` between them
pub fn halves(canvas: Rect, ratio: f64, gap: f64) -> ([Rect; 2], Rect) {
    let [l, t, r, b] = canvas;
    let ratio = ratio.clamp(RATIO.0, RATIO.1);
    if side_by_side(canvas) {
        let mid = l + (r - l) * ratio;
        let (a, z) = ((mid - gap / 2.0).max(l), (mid + gap / 2.0).min(r));
        ([[l, t, a, b], [z, t, r, b]], [a, t, z, b])
    } else {
        let mid = t + (b - t) * ratio;
        let (a, z) = ((mid - gap / 2.0).max(t), (mid + gap / 2.0).min(b));
        ([[l, t, r, a], [l, z, r, b]], [l, a, r, z])
    }
}

/// What each of a split's tabs shows, in logical pixels from its top left,
/// the focused one's then the other's, and the gap: the other gets its half
/// of the canvas, less what of the focused tab's floats over it, and the
/// focused one the rest but the gap
fn regions(size: (f64, f64), geometry: Option<Geometry>, zoom: f64, ratio: f64, other_half: usize) -> (Region, Region, Rect, Rect) {
    let full = [0.0, 0.0, size.0, size.1];
    let canvas = geometry.as_ref().map_or(full, |g| g.canvas.map(|v| v * zoom));
    let floating: Vec<Shape> = geometry.iter().flat_map(|g| g.floating.iter().map(|s| s.map(|v| v * zoom))).collect();
    let (halves, gap) = halves(canvas, ratio, GAP * zoom);
    let half = halves[other_half];
    let theirs = Region { add: vec![square(half)], cut: floating.clone() };
    let around = subtract_all(vec![full], &[half, gap]);
    let mine = Region { add: around.into_iter().map(square).chain(floating).collect(), cut: Vec::new() };
    (mine, theirs, gap, canvas)
}

/// Regions last applied, by tab, so an unchanged one isn't set again: that
/// repaints the page
static APPLIED: Mutex<Option<HashMap<u32, Region>>> = Mutex::new(None);

/// Clips tab `id`'s `webview` to `region`, or unclips it. On Windows and
/// Linux with its rounded corners; on macOS square. Only if it's `still` to
/// be, asked with the regions held, as the split may be ended meanwhile,
/// which unclips it
fn clip(id: u32, webview: &Webview, region: Option<Region>, still: impl Fn() -> bool) {
    // In pixels, for one that's the same on a screen of another scale to be
    // set again
    #[cfg(windows)]
    let region = {
        let factor = if region.is_some() { webview.window().scale_factor().unwrap_or(1.0) } else { 1.0 };
        region.map(|region| region.scaled(factor))
    };
    // Held till it's asked for, so two threads' come in the order they're kept
    let mut applied = APPLIED.lock().unwrap();
    let applied = applied.get_or_insert_with(HashMap::new);
    if applied.get(&id) == region.as_ref() || !still() {
        return;
    }
    match &region {
        Some(region) => applied.insert(id, region.clone()),
        None => applied.remove(&id),
    };
    #[cfg(windows)]
    crate::webview2::clip(webview, region);
    #[cfg(target_os = "macos")]
    crate::wkwebview::clip(webview, region.map(|region| region.rects()));
    #[cfg(target_os = "linux")]
    crate::electron::clip(webview, region);
}

/// Halves tab webviews were last placed in, by tab, without uniform
/// layout, in logical pixels from the top left of where tabs go
static PLACED: Mutex<Option<HashMap<u32, Rect>>> = Mutex::new(None);

/// Places tab `id`'s webview in `half` of where tabs go, or back over all
/// of it, if it's `still` to be (see `clip`)
fn place(id: u32, webview: &Webview, half: Option<Rect>, still: impl Fn() -> bool) {
    {
        let mut placed = PLACED.lock().unwrap();
        let placed = placed.get_or_insert_with(HashMap::new);
        if placed.get(&id) == half.as_ref() || !still() {
            return;
        }
        match half {
            Some(half) => placed.insert(id, half),
            None => placed.remove(&id),
        };
        let app = webview.app_handle();
        let _ = match half {
            Some([l, t, r, b]) => webview.set_bounds(tauri::Rect {
                position: LogicalPosition::new(l, crate::tabs::bar_height(app) + t).into(),
                size: LogicalSize::new(r - l, b - t).into(),
            }),
            // As large as the window is by then, see `tabs::layout`
            None => {
                let webview = webview.clone();
                app.run_on_main_thread(move || {
                    let _ = crate::tabs::tab_bounds(webview.app_handle(), &webview.window()).and_then(|bounds| webview.set_bounds(bounds));
                })
            }
        };
    }
    crate::native_renderer::tabs_placed();
}

/// Forgets where tab webviews were placed, once they've all been fit to
/// their windows again
pub fn forget_placed() {
    PLACED.lock().unwrap().take();
}

/// Forgets what tab `id`'s webview was clipped to and where it was placed, as
/// it has another, which fills where tabs go
pub fn made_again(id: u32) {
    if let Some(applied) = APPLIED.lock().unwrap().as_mut() {
        applied.remove(&id);
    }
    if let Some(placed) = PLACED.lock().unwrap().as_mut() {
        placed.remove(&id);
    }
}

/// Unclips tab `id`, which left a split, and stops treating its page as
/// the other half
pub fn unclip(id: u32, webview: &Webview) {
    clip(id, webview, None, || true);
    place(id, webview, None, || true);
    let _ = webview.eval("window.__ligmaSplit?.(false)");
}

/// Lays out a split: `focused` and `other` are the tabs' ids, the other's
/// in the first half if `other_first`, and the first half takes `ratio` of
/// the canvas. Measures the focused tab's page first, then has the tab bar
/// draw the divider. Without `uniform`, each tab's webview takes its half
/// of where tabs go instead, whole
pub fn layout(app: &AppHandle, focused: u32, other: u32, other_first: bool, ratio: f64, uniform: bool) {
    let (Some(focused_view), Some(other_view)) =
        (crate::tabs::scriptable(app, focused), crate::tabs::scriptable(app, other))
    else {
        return;
    };
    if !uniform {
        layout_whole(app, (focused, &focused_view), (other, &other_view), other_first, ratio);
        return;
    }
    let handle = app.clone();
    let still = move || crate::tabs::is_split(&handle, focused, other, uniform);
    place(focused, &focused_view, None, &still);
    place(other, &other_view, None, &still);
    let zoom = crate::tabs::scale(app);
    let _ = focused_view.clone().eval_with_callback(GEOMETRY_JS, move |json| {
        let geometry = serde_json::from_str::<Option<Geometry>>(&json).ok().flatten();
        let Ok(size) = focused_view.size() else {
            return;
        };
        let factor = focused_view.window().scale_factor().unwrap_or(1.0);
        let size = size.to_logical::<f64>(factor);
        // Ended, or its other half focused, while the page was asked
        if !still() {
            return;
        }
        let other_half = if other_first { 0 } else { 1 };
        let (mine, theirs, gap, canvas) = regions((size.width, size.height), geometry, zoom, ratio, other_half);
        clip(focused, &focused_view, Some(mine), &still);
        clip(other, &other_view, Some(theirs), &still);
        // Each page's half and the other's, in its CSS pixels: the same for
        // both, as both fill where tabs go
        let (both, _) = halves(canvas, ratio, GAP * zoom);
        {
            let mut placed = HALVES.lock().unwrap();
            let placed = placed.get_or_insert_with(HashMap::new);
            placed.insert(other, both[other_half]);
            placed.insert(focused, both[1 - other_half]);
        }
        let both = both.map(|half| half.map(|v| v / zoom));
        let shared = |mine: usize| serde_json::json!({ "mine": both[mine], "theirs": both[1 - mine] });
        let _ = focused_view.eval(format!("window.__ligmaSplit?.(false, {})", shared(1 - other_half)));
        let _ = other_view.eval(format!("window.__ligmaSplit?.(true, {})", shared(other_half)));
        // In the tab bar's CSS pixels: it's at the window's top, at the same
        // zoom, and the tabs are below it
        let bar = |r: Rect| [r[0] / zoom, r[1] / zoom + crate::tabs::TAB_BAR_HEIGHT, r[2] / zoom, r[3] / zoom + crate::tabs::TAB_BAR_HEIGHT];
        show_divider(&focused_view, bar(gap), bar(canvas), side_by_side(canvas));
    });
}

/// `layout` without uniform layout: the webviews are placed in their halves
/// of where tabs go, unclipped, with their own panels and toolbars. Nothing
/// is carried between them
fn layout_whole(app: &AppHandle, focused: (u32, &Webview), other: (u32, &Webview), other_first: bool, ratio: f64) {
    let Ok(size) = crate::tabs::content_size(app, &focused.1.window()) else {
        return;
    };
    let area = [0.0, 0.0, size.width, size.height];
    let (both, gap) = halves(area, ratio, GAP * crate::tabs::scale(app));
    let other_half = if other_first { 0 } else { 1 };
    let still = || crate::tabs::is_split(app, focused.0, other.0, false);
    for ((id, webview), half, is_other) in [(focused, both[1 - other_half], false), (other, both[other_half], true)] {
        clip(id, webview, None, &still);
        place(id, webview, Some(half), &still);
        if let Some(halves) = HALVES.lock().unwrap().as_mut() {
            halves.remove(&id);
        }
        let _ = webview.eval(format!("window.__ligmaSplit?.({is_other}, null, false)"));
    }
    // In the tab bar's CSS pixels, from logical ones
    let top = crate::tabs::TAB_BAR_HEIGHT;
    let zoom = crate::tabs::scale(app);
    let bar = |r: Rect| [r[0] / zoom, r[1] / zoom + top, r[2] / zoom, r[3] / zoom + top];
    show_divider(focused.1, bar(gap), bar(area), side_by_side(area));
}

/// Has the tab bar of `webview`'s window draw the divider in `gap` across
/// `canvas`, in its CSS pixels
fn show_divider(webview: &Webview, gap: Rect, canvas: Rect, side_by_side: bool) {
    let divider = serde_json::json!({ "gap": gap, "canvas": canvas, "sideBySide": side_by_side });
    if let Some(bar) = webview.app_handle().get_webview(webview.window().label()) {
        let _ = bar.eval(format!("window.showDivider?.({divider})"));
    }
}

/// Takes the divider away from window `window`'s tab bar, once it's not
/// split
pub fn hide_divider(app: &AppHandle, window: &str) {
    if let Some(bar) = app.get_webview(window) {
        let _ = bar.eval("window.hideDivider?.()");
    }
}

/// The canvas of the active tab of `window`, in screen pixels, for a tab
/// dragged over it. Waits for the page, briefly
pub fn canvas_on_screen(app: &AppHandle, window: &Window, active: u32) -> Option<Rect> {
    let webview = crate::tabs::scriptable(app, active)?;
    let (tx, rx) = std::sync::mpsc::channel();
    webview
        .eval_with_callback(GEOMETRY_JS, move |json| {
            let _ = tx.send(serde_json::from_str::<Option<Geometry>>(&json).ok().flatten());
        })
        .ok()?;
    let geometry = rx.recv_timeout(std::time::Duration::from_millis(400)).ok()??;
    let origin = window.inner_position().ok()?;
    let factor = window.scale_factor().ok()?;
    let px = factor * crate::tabs::scale(app);
    let top = origin.y as f64 + crate::tabs::bar_height(app) * factor;
    let [l, t, r, b] = geometry.canvas;
    Some([origin.x as f64 + l * px, top + t * px, origin.x as f64 + r * px, top + b * px])
}

/// The window marking where a dragged tab would go in a split
pub const HINT: &str = "split-hint";

/// Marks `rect`, in screen pixels, over `owner`, as where a dragged tab
/// would go
pub fn show_hint(app: &AppHandle, owner: &Window, rect: Rect) {
    let window = match app.get_webview_window(HINT) {
        Some(window) => window,
        None => {
            let mut builder = WebviewWindowBuilder::new(app, HINT, WebviewUrl::App("split-hint.html".into()))
                .title("Split View")
                .visible(false)
                .focused(false)
                .focusable(false)
                .decorations(false)
                .resizable(false)
                .skip_taskbar(true)
                .shadow(false);
            // See-through on Windows and Linux; macOS needs private API for
            // that, so there the window is faded instead
            #[cfg(not(target_os = "macos"))]
            {
                builder = builder.transparent(true);
            }
            // Over the page it marks, it takes the dragged tab from it
            #[cfg(target_os = "linux")]
            crate::electron::add_tab_drops(builder.runtime_specific_attributes_mut(), app, HINT);
            #[cfg(target_os = "macos")]
            {
                let brand = crate::tabs::theme(app).and_then(|theme| crate::settings::theme_color(&theme, "brand"));
                builder = builder.background_color(brand.unwrap_or(tauri::window::Color(13, 153, 255, 255)));
            }
            let Ok(window) = crate::tabs::make_webview(app, || builder.build()) else {
                return;
            };
            let _ = window.set_ignore_cursor_events(true);
            #[cfg(windows)]
            crate::frame::refresh(&window);
            #[cfg(target_os = "macos")]
            {
                let faded = window.clone();
                let _ = window.run_on_main_thread(move || {
                    if let Ok(ns_window) = faded.ns_window() {
                        unsafe {
                            let _: () = objc2::msg_send![ns_window as *mut objc2::runtime::AnyObject, setAlphaValue: 0.3f64];
                        }
                    }
                });
            }
            window
        }
    };
    // In the theme's accent, as the divider
    if let Some(brand) = crate::tabs::theme(app).and_then(|theme| theme.get("brand")?.as_str().map(str::to_owned)) {
        let brand = serde_json::to_string(&brand).unwrap();
        let _ = window.eval(format!("document.documentElement.style.setProperty('--brand', {brand})"));
    }
    let [l, t, r, b] = rect;
    let _ = window.set_position(PhysicalPosition::new(l.round() as i32, t.round() as i32));
    let _ = window.set_size(PhysicalSize::new((r - l).round().max(1.0) as u32, (b - t).round().max(1.0) as u32));
    crate::tab_menu::set_owner(&window, owner);
    #[cfg(windows)]
    crate::frame::show_inactive(&window, true);
    #[cfg(not(windows))]
    let _ = window.show();
}

pub fn hide_hint(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(HINT) {
        crate::tab_menu::release(&window);
        #[cfg(windows)]
        crate::frame::show_inactive(&window, false);
        #[cfg(not(windows))]
        let _ = window.hide();
    }
}

/// Closes the hint's window, for when the main window goes
pub fn close(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(HINT) {
        let _ = window.destroy();
    }
}

/// Splits begun so far, which what follows them waits on while no window is
/// split, rather than ask over and over
struct Begun {
    count: Mutex<u64>,
    changed: Condvar,
}

static BEGUN: Begun = Begun::new();

impl Begun {
    const fn new() -> Self {
        Begun { count: Mutex::new(0), changed: Condvar::new() }
    }

    fn tell(&self) {
        *self.count.lock().unwrap() += 1;
        self.changed.notify_all();
    }

    /// Waits till `split`, asked again each time one's begun. Counted before
    /// it's asked, so one begun meanwhile isn't missed
    fn wait(&self, mut split: impl FnMut() -> bool) {
        let mut seen = *self.count.lock().unwrap();
        while !split() {
            seen = *self.changed.wait_while(self.count.lock().unwrap(), |count| *count == seen).unwrap();
        }
    }
}

/// A window was split
pub fn begun() {
    BEGUN.tell();
}

/// Lays out every split view again each `LAYOUT_EVERY`. Runs for good
pub fn follow(app: AppHandle) {
    loop {
        BEGUN.wait(|| !crate::tabs::split_tabs(&app).is_empty());
        std::thread::sleep(LAYOUT_EVERY);
        crate::tabs::refresh_splits(&app);
    }
}

/// Takes what split tabs' pages ask (see `PAGE_JS`): focusing a half, or
/// carrying what was dragged out of it. Every 16ms while a mouse button is
/// held and once more as it's let go, and every 96ms otherwise, in case
/// one was missed. Runs for good
pub fn watch(app: AppHandle) {
    let mut was_down = false;
    for tick in 0u64.. {
        BEGUN.wait(|| !crate::tabs::split_tabs(&app).is_empty());
        std::thread::sleep(std::time::Duration::from_millis(16));
        let down = crate::tabs::mouse_down(&app);
        if !down && !was_down && tick % 6 != 0 {
            continue;
        }
        was_down = down;
        for tab in crate::tabs::split_tabs(&app) {
            let Some(webview) = crate::tabs::scriptable(&app, tab) else {
                continue;
            };
            let app = app.clone();
            let _ = webview.eval_with_callback("window.__ligmaSplitTake?.() ?? null", move |json| {
                // Not from inside the webview's own callback
                let app = app.clone();
                match json.as_str() {
                    "\"focus\"" => {
                        std::thread::spawn(move || {
                            let _ = crate::tabs::select(&app, tab);
                        });
                    }
                    "\"carry\"" => {
                        std::thread::spawn(move || carry(&app, tab));
                    }
                    _ => {}
                }
            });
        }
    }
}

/// Carries what's being dragged in tab `from` into the other tab of its
/// split, which keeps it under the pointer until the button's let go (see
/// `CARRY_JS`)
fn carry(app: &AppHandle, from: u32) {
    let Some(to) = crate::tabs::split_partner(app, from) else {
        return;
    };
    let (Some(source), Some(target)) = (crate::tabs::scriptable(app, from), crate::tabs::scriptable(app, to)) else {
        return;
    };
    // Through a channel: the page's answer comes on the main thread
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = source.eval_with_callback("window.__ligmaCarryOut?.() ?? null", move |json| {
        let _ = tx.send(json);
    });
    let Ok(json) = rx.recv_timeout(std::time::Duration::from_secs(2)) else {
        return;
    };
    if json == "null" || json.is_empty() {
        return;
    }
    // Figma only takes a paste with the page focused: the other half is
    // focused as the drag crosses into it
    let _ = crate::tabs::select(app, to);
    let _ = target.eval(format!("window.__ligmaCarryIn?.({json})"));
    let window = target.window();
    let zoom = crate::tabs::scale(app);
    let top = crate::tabs::bar_height(app);
    let (from_half, to_half) = (half_of(from), half_of(to));
    let mut last = None;
    // In the target's half, or else the source's
    let mut there = true;
    while crate::tabs::mouse_down(app) {
        let (Ok(at), Ok(origin), Ok(factor)) = (app.cursor_position(), window.inner_position(), window.scale_factor()) else {
            break;
        };
        if last != Some(at) {
            last = Some(at);
            // Where tabs go, in logical pixels, then in the pages' CSS pixels
            let (lx, ly) = ((at.x - origin.x as f64) / factor, (at.y - origin.y as f64) / factor - top);
            let (x, y) = (lx / zoom, ly / zoom);
            let inside = |half: Option<Rect>| half.is_some_and(|r| lx >= r[0] && lx < r[2] && ly >= r[1] && ly < r[3]);
            let now = if inside(to_half) {
                true
            } else if inside(from_half) {
                false
            } else {
                there
            };
            if now != there {
                there = now;
                let _ = crate::tabs::select(app, if there { to } else { from });
            }
            let _ = target.eval(format!("window.__ligmaCarryMove?.({x}, {y})"));
            let _ = source.eval(format!("window.__ligmaCarryFollow?.({x}, {y})"));
        }
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
    // Asked again while the paste is still landing
    let moved = loop {
        let (tx, rx) = std::sync::mpsc::channel();
        // Not `?? false`: null is the page's "not yet"
        let script = format!("window.__ligmaCarryEnd ? window.__ligmaCarryEnd({there}) : false");
        let _ = target.eval_with_callback(script, move |json| {
            let _ = tx.send(json);
        });
        match rx.recv_timeout(std::time::Duration::from_secs(2)).as_deref() {
            Ok("null") => std::thread::sleep(std::time::Duration::from_millis(50)),
            Ok(answer @ ("true" | "\"copied\"")) => break answer.to_owned(),
            _ => break "false".to_owned(),
        }
    };
    let _ = source.eval(format!("window.__ligmaCarryDone?.({moved})"));
    let _ = crate::tabs::select(app, if moved == "false" { from } else { to });
}

/// Where tab `id`'s half of its split was last laid out, in logical pixels
/// from the top left of where tabs go
fn half_of(id: u32) -> Option<Rect> {
    HALVES.lock().unwrap().as_ref()?.get(&id).copied()
}

/// Each split tab's half, as `layout` last placed it
static HALVES: Mutex<Option<HashMap<u32, Rect>>> = Mutex::new(None);

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::Duration;

    use super::Begun;

    /// With no window split, whether one is isn't asked again till one's
    /// begun, and then at once
    #[test]
    fn nothing_split_is_waited_out() {
        let shared = Arc::new((Begun::new(), AtomicBool::new(false), AtomicUsize::new(0)));
        let (done, split) = mpsc::channel();
        let theirs = shared.clone();
        std::thread::spawn(move || {
            let (begun, split, asked) = &*theirs;
            begun.wait(|| {
                asked.fetch_add(1, Ordering::SeqCst);
                split.load(Ordering::SeqCst)
            });
            done.send(()).unwrap();
        });
        let since = std::time::Instant::now();
        while shared.2.load(Ordering::SeqCst) == 0 && since.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(300));
        let asked = shared.2.load(Ordering::SeqCst);
        assert_eq!(asked, 1, "asked {asked} times in 300 ms with nothing split");
        // One that's ended again by the time it's looked at
        shared.0.tell();
        assert!(split.recv_timeout(Duration::from_millis(100)).is_err());
        shared.1.store(true, Ordering::SeqCst);
        shared.0.tell();
        split.recv_timeout(Duration::from_secs(5)).expect("a split begun is seen");
        assert_eq!(shared.2.load(Ordering::SeqCst), 3);
    }

    /// One begun as it's asked whether any window is split isn't missed
    #[test]
    fn a_split_begun_meanwhile_is_seen() {
        let begun = Arc::new(Begun::new());
        let (done, seen) = mpsc::channel();
        std::thread::spawn(move || {
            let mut asked = 0;
            begun.wait(|| {
                asked += 1;
                if asked == 1 {
                    begun.tell();
                }
                asked > 1
            });
            done.send(()).unwrap();
        });
        seen.recv_timeout(Duration::from_secs(5)).expect("the split begun is seen");
    }
}
