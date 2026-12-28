// The layers panel's rows. Chrome sorts the page's compositor layers out
// again each frame Figma moves its HTML, as it does through a pan, at a
// cost that grows with the layers. Each row's icon and actions stick to
// the panel's right edge, and Chrome can't merge what's painted after
// something sticky with what's under it, so an expanded group's rows made
// 231 layers and 6 to 18 ms of each frame of a pan, which the 31 left take
// 0.5 ms of. They're placed where sticking puts them instead: the actions,
// which all stick as far as the rows overflow the panel, moved by that, and
// the icons, which stick only in rows nested past the panel's edge, left
// where they are while none is. Figma's newer panel, in Design mode, is left
// alone: it moves each row with a 3D transform, which gives it a layer sticky or
// not, but only has the rows in view, whose 42 layers cost a pan nothing that
// could be measured
(() => {
  if (!/(^|\.)figma\.com$/.test(location.hostname) || window.top !== window || document.getElementById("ligma-native-rows")) return;
  const ROWS = '[class*="objects_panel--rowContainer"]';
  const style = document.createElement("style");
  style.id = "ligma-native-rows";
  style.textContent = `
[data-ligma-rows] [class*="object_row--rowActionsSticky"] { position: relative !important; right: auto !important; left: var(--ligma-row-actions, 0px) !important; }
[data-ligma-rows="flat"] [class*="object_row--layerIcon"] { position: relative !important; right: auto !important; }`;
  const add = () => (document.head ?? document.documentElement).append(style);
  if (document.documentElement) add();
  else addEventListener("DOMContentLoaded", add, { once: true });
  let scroller = null;
  let rows = null;
  // How far from the edge the icons stick, read while they do
  let iconRight = 16;
  const place = () => {
    if (!rows?.isConnected) return;
    const edge = scroller.getBoundingClientRect().left + scroller.clientLeft + scroller.clientWidth;
    const actions = `${Math.min(0, edge - rows.getBoundingClientRect().right)}px`;
    if (scroller.style.getPropertyValue("--ligma-row-actions") !== actions) scroller.style.setProperty("--ligma-row-actions", actions);
    const icons = rows.querySelectorAll('[class*="object_row--layerIcon"]');
    if (scroller.dataset.ligmaRows !== "flat" && icons.length) iconRight = parseFloat(getComputedStyle(icons[0]).right) || iconRight;
    // Sticking, an icon past where it sticks is shown where it sticks
    let flat = true;
    for (const icon of icons) if (icon.getBoundingClientRect().right >= edge - iconRight - 0.5) flat = false;
    const how = flat ? "flat" : "actions";
    if (scroller.dataset.ligmaRows !== how) scroller.dataset.ligmaRows = how;
  };
  const sizes = new ResizeObserver(place);
  // The panel's scroller, found again should the panel be made anew
  let later = 0;
  const find = () => {
    if (document.hidden || later || (rows?.isConnected && scroller?.contains(rows))) return;
    // Ligma's other scripts, dom.js among them, may come after this one
    rows = (window.__ligmaDom ?? { find: (selector) => document.querySelector(selector) }).find(ROWS);
    let found = rows?.parentElement;
    while (found && !/auto|scroll/.test(getComputedStyle(found).overflowX)) found = found.parentElement;
    sizes.disconnect();
    scroller = found ?? null;
    if (!scroller) {
      // Its styles may be yet to come, which nothing tells of, and looking
      // each time the page changes would have it styled each time
      if (rows) later = setTimeout(() => ((later = 0), find()), 1000);
      return;
    }
    sizes.observe(scroller);
    sizes.observe(rows);
    place();
  };
  // Told as the page changes, by dom.js once it's there, and nothing's done
  // while it doesn't
  const watch = () => !!window.__ligmaDom?.changed(find);
  if (!watch()) {
    const timer = setInterval(() => {
      if (watch()) clearInterval(timer);
      find();
    }, 1000);
  }
  document.addEventListener("visibilitychange", find);
  // And again once the rows the scroll brings into view are made
  let again = 0;
  addEventListener(
    "scroll",
    (event) => {
      if (event.target !== scroller) return;
      place();
      again ||= requestAnimationFrame(() => {
        again = 0;
        place();
      });
    },
    { capture: true, passive: true },
  );
})();
