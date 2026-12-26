// Runs in Figma tabs. Shows the user what AI tools ask to do in the file,
// what they're doing, and what they did, with `window.__ligmaMcpTasks`,
// which tasks.rs calls every couple of seconds. The cards go in Ligma's MCP
// section of the right panel (`PANEL_JS` in mcp_bridge.rs), or over the
// canvas where that isn't, as in FigJam. While a card asks, the layers it's
// about are outlined on the canvas
//
// Text from AI tools and files is only ever set as text
(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window || window.__ligmaMcpTasks) return;
  const LISTED = 4;

  let state = { cards: [], trusted: false };
  let shown = "";
  // What's typed and ticked, by task, as cards are drawn again
  const notes = new Map();
  const ticked = new Set();
  // Cards with an answer on its way to Ligma
  const sent = new Set();

  // As `openSettings` in `PANEL_JS`
  const signal = (params) => {
    const url = `https://mcp.ligma.invalid/task?${new URLSearchParams(params)}`;
    if (navigator.userAgent.includes("Mac")) {
      const frame = document.createElement("iframe");
      frame.style.display = "none";
      frame.src = url;
      document.documentElement.appendChild(frame);
      setTimeout(() => frame.remove(), 1000);
    } else {
      window.open(url, "_blank");
    }
  };

  // What a card asks too, as one ask may follow another
  const keyOf = (card) => JSON.stringify([card.task, card.phase, card.ask]);
  const answer = (card, action) => {
    const key = keyOf(card);
    if (sent.has(key)) return;
    sent.add(key);
    signal({ task: card.task, nonce: card.nonce, action, note: notes.get(card.task) ?? "" });
    if (action !== "stop") notes.delete(card.task);
    ticked.delete(card.task);
    render();
    // In case it got lost
    setTimeout(() => sent.delete(key) && render(), 5000);
  };

  const style = document.createElement("style");
  style.textContent = `
    [data-ligma-tasks] {
      display: flex; flex-direction: column; box-sizing: border-box; color: var(--color-text, #1e1e1e);
      font: 450 11px/16px var(--ligma-font, Inter), Inter, system-ui, sans-serif; letter-spacing: .055px; text-align: left;
    }
    [data-ligma-tasks][data-over] {
      position: fixed; z-index: 10; top: 12px; left: 50%; width: 288px; max-height: calc(100vh - 120px); overflow-y: auto;
      transform: translateX(-50%); border-radius: 13px; background: var(--color-bg, #fff);
      box-shadow: var(--elevation-500-modal-window, 0 0 .5px rgba(0,0,0,.3), 0 2px 5px rgba(0,0,0,.15), 0 10px 24px rgba(0,0,0,.12));
    }
    [data-ligma-tasks] * { box-sizing: border-box; }
    .ligma-task { display: flex; flex-direction: column; gap: 8px; padding: 8px 16px 16px; }
    [data-over] .ligma-task { padding: 16px; }
    .ligma-task + .ligma-task { border-top: 1px solid var(--color-border, #e6e6e6); padding-top: 12px; }
    .ligma-task p { margin: 0; overflow-wrap: anywhere; }
    .ligma-task-title { font-weight: 550; }
    .ligma-task-quiet { color: var(--color-text-secondary, rgba(0,0,0,.6)); }
    .ligma-task-error { color: var(--color-text-danger, #dc3412); }
    .ligma-task-rows { display: flex; flex-direction: column; margin: 0 -8px; }
    .ligma-task-rows > * { display: flex; align-items: center; gap: 8px; height: 24px; padding: 0 8px; border-radius: 5px; }
    .ligma-task-rows span { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
    .ligma-task-rows span + span { flex: none; margin-left: auto; color: var(--color-text-secondary, rgba(0,0,0,.6)); }
    [data-ligma-tasks] button { all: unset; box-sizing: border-box; cursor: default; }
    [data-ligma-tasks] .ligma-task-rows button { display: flex; align-items: center; gap: 8px; height: 24px; padding: 0 8px; border-radius: 5px; }
    [data-ligma-tasks] .ligma-task-rows button:hover { background: var(--color-bg-hover, #f5f5f5); }
    .ligma-task-buttons { display: flex; gap: 8px; }
    [data-ligma-tasks] .ligma-task-button {
      display: flex; flex: 1; align-items: center; justify-content: center; height: 24px; padding: 0 8px; border-radius: 5px;
      font-weight: 450; white-space: nowrap; box-shadow: inset 0 0 0 1px var(--color-border, #e6e6e6);
    }
    [data-ligma-tasks] .ligma-task-button:hover { background: var(--color-bg-hover, #f5f5f5); }
    [data-ligma-tasks] .ligma-task-button:active { background: var(--color-bg-pressed, #e6e6e6); }
    [data-ligma-tasks] .ligma-task-button[data-main] { font-weight: 550; box-shadow: none; background: var(--color-bg-brand, #0d99ff); color: var(--color-text-onbrand, #fff); }
    [data-ligma-tasks] .ligma-task-button[data-main]:is(:hover, :active) { background: var(--color-bg-brand-hover, #007be5); }
    [data-ligma-tasks] .ligma-task-button:disabled { background: var(--color-bg-disabled, #d9d9d9); color: var(--color-text-ondisabled, #fff); box-shadow: none; }
    [data-ligma-tasks] .ligma-task-link { color: var(--color-text-brand, #007be5); border-radius: 2px; }
    [data-ligma-tasks] .ligma-task-link:hover { text-decoration: underline; }
    [data-ligma-tasks] :is(button, input):focus-visible { outline: 1px solid var(--color-border-selected, #0d99ff); outline-offset: 1px; }
    [data-ligma-tasks] input[type="text"] {
      all: unset; box-sizing: border-box; width: 100%; height: 24px; padding: 0 8px; border-radius: 5px; cursor: text;
      background: var(--color-bg-secondary, #f5f5f5); color: var(--color-text, #1e1e1e);
    }
    [data-ligma-tasks] input[type="text"]:focus-visible { outline: 1px solid var(--color-border-selected, #0d99ff); outline-offset: -1px; }
    [data-ligma-tasks] input::placeholder { color: var(--color-text-secondary, rgba(0,0,0,.6)); }
    .ligma-task label { display: flex; align-items: center; gap: 8px; }
    .ligma-task input[type="checkbox"] { flex: none; width: 14px; height: 14px; margin: 0; accent-color: var(--color-bg-brand, #0d99ff); }
    .ligma-task-line { display: flex; align-items: center; gap: 8px; }
    .ligma-task-line > :first-child { flex: 1; min-width: 0; }
    .ligma-task-line .ligma-task-button { flex: none; }
    .ligma-task-trust { display: flex; justify-content: space-between; gap: 8px; padding: 0 16px 12px; }
    svg[data-ligma-task-areas] { position: absolute; pointer-events: none; overflow: hidden; }
    svg[data-ligma-task-areas] rect { fill: none; stroke: var(--color-border-selected, #0d99ff); stroke-width: 1.5; stroke-dasharray: 5 4; }
  `;

  const element = (tag, className, text) => {
    const made = document.createElement(tag);
    if (className) made.className = className;
    if (text !== undefined) made.textContent = text;
    return made;
  };
  const button = (name, className, text, onClick) => {
    const made = element("button", className, text);
    made.type = "button";
    made.dataset.focus = name;
    made.addEventListener("click", onClick);
    return made;
  };

  // Selects layers and zooms to them, going to their page if need be
  const reveal = async (ids) => {
    try {
      const { figma } = window;
      const pageOf = (node) => (node && node.type !== "PAGE" ? pageOf(node.parent) : node);
      const found = (await Promise.all(ids.map((id) => figma.getNodeByIdAsync(id).catch(() => null)))).filter((node) => node && !node.removed);
      const page = pageOf(found[0]);
      if (!page) return figma.notify("Those layers aren't in this file anymore");
      if (page !== figma.currentPage) await figma.setCurrentPageAsync(page);
      const nodes = found.filter((node) => node.type !== "PAGE" && pageOf(node) === page);
      if (!nodes.length) return;
      figma.currentPage.selection = nodes;
      figma.viewport.scrollAndZoomIntoView(nodes);
      if (figma.viewport.zoom > 4) figma.viewport.zoom = 4;
    } catch (error) {
      console.warn("Ligma: couldn't select the layers", error);
    }
  };

  const layers = (count) => (count === 1 ? "1 layer" : `${count} layers`);
  const listed = (words) => (words.length < 2 ? words.join("") : `${words.slice(0, -1).join(", ")} and ${words.at(-1)}`);
  const ORDER = ["add", "change", "delete"];
  const kindsOf = (kinds) => ORDER.filter((kind) => kinds.includes(kind));
  const sentence = (text) => text[0].toUpperCase() + text.slice(1);

  // The layers asked about, each selected by a click
  const areaRows = (card, areas, detail) => {
    const rows = element("div", "ligma-task-rows");
    for (const area of areas.slice(0, LISTED)) {
      const row = button(`area ${area.id}`, "", undefined, () => reveal([area.id]));
      // Figma names slides by number alone
      const name = area.type === "SLIDE" && /^\d+$/.test(area.name) ? `Slide ${area.name}` : area.name;
      row.title = name;
      row.append(element("span", "", name), element("span", "", detail(area)));
      rows.append(row);
    }
    if (areas.length > LISTED) {
      const rest = areas.slice(LISTED);
      rows.append(button("area rest", "", undefined, () => reveal(areas.map(({ id }) => id))));
      rows.lastChild.append(element("span", "ligma-task-quiet", `and ${rest.length} more`));
    }
    return rows;
  };

  const asking = (card) => {
    const { ask } = card;
    const out = [];
    if (ask.more) {
      out.push(element("p", "ligma-task-title", `${card.client} asks to do more`));
      out.push(element("p", "", card.goal));
      if (ask.areas.length) {
        out.push(element("p", "ligma-task-quiet", "Beyond what you allowed:"));
        out.push(areaRows(card, ask.areas, (area) => sentence(listed(kindsOf(area.kinds)))));
      }
      if (ask.deletes.length) {
        out.push(element("p", "ligma-task-quiet", `Delete ${layers(ask.count)}, counting those inside:`));
        out.push(areaRows(card, ask.deletes, () => ""));
      }
    } else {
      out.push(element("p", "ligma-task-title", `${card.client} wants to edit this file`));
      out.push(element("p", "", card.goal));
      out.push(element("p", "ligma-task-quiet", `${sentence(listed(kindsOf(ask.kinds)))} layers in:`));
      out.push(areaRows(card, ask.areas, (area) => (area.type === "PAGE" ? "Whole page" : "")));
      if (ask.others.length) out.push(element("p", "ligma-task-quiet", `Also in ${listed(ask.others)}. Your answer goes for ${ask.others.length > 1 ? "all of them" : "both"}.`));
    }

    const note = element("input");
    note.type = "text";
    note.maxLength = 500;
    note.placeholder = "Add a note";
    note.setAttribute("aria-label", `Note for ${card.client}`);
    note.dataset.focus = "note";
    note.value = notes.get(card.task) ?? "";
    note.addEventListener("input", () => notes.set(card.task, note.value));
    out.push(note);

    // Deleting asks whatever is ticked, so it isn't offered for that alone
    const kinds = ask.more ? ask.areas.flatMap((area) => area.kinds) : ask.kinds;
    if (kinds.some((kind) => kind !== "delete") && !state.trusted) {
      const label = element("label");
      const box = element("input");
      box.type = "checkbox";
      box.dataset.focus = "always";
      box.checked = ticked.has(card.task);
      box.addEventListener("change", () => (box.checked ? ticked.add(card.task) : ticked.delete(card.task)));
      label.append(box, element("span", "", "Don't ask again in this file"));
      label.title = "AI tools can then add and change layers here without asking. Deleting still asks.";
      out.push(label);
    }

    const buttons = element("div", "ligma-task-buttons");
    const allow = button("allow", "ligma-task-button", "Allow", () => answer(card, ticked.has(card.task) ? "always" : "allow"));
    allow.dataset.main = "";
    buttons.append(button("decline", "ligma-task-button", "Decline", () => answer(card, "decline")), allow);
    if (ask.more) buttons.prepend(button("stop", "ligma-task-button", "Stop", () => answer(card, "stop")));
    out.push(buttons);
    return out;
  };

  const counts = (card) => listed([["added", card.added], ["changed", card.changed], ["deleted", card.removed]].filter(([, items]) => items.length).map(([word, items]) => `${items.length} ${word}`));

  const working = (card) => {
    const line = element("div", "ligma-task-line");
    line.append(element("p", "ligma-task-title", `${card.client} is editing`), button("stop", "ligma-task-button", "Stop", () => answer(card, "stop")));
    return [line, element("p", "", card.goal), element("p", "ligma-task-quiet", sentence(counts(card) || "nothing changed yet"))];
  };

  const review = (card) => {
    const out = [
      element("p", "ligma-task-title", card.stopped ? `You stopped ${card.client}` : `${card.client} edited this file`),
      element("p", "", card.summary || card.goal),
    ];
    const rows = element("div", "ligma-task-rows");
    for (const [word, items] of [["Added", card.added], ["Changed", card.changed]]) {
      if (!items.length) continue;
      const row = button(`show ${word}`, "", undefined, () => reveal(items.map(({ id }) => id)));
      row.title = "Select on the canvas";
      row.append(element("span", "", word), element("span", "", layers(items.length)));
      rows.append(row);
    }
    if (card.removed.length) {
      const row = element("div");
      row.title = "Hidden until you keep the changes";
      row.append(element("span", "", "Deleted"), element("span", "", layers(card.removed.length)));
      rows.append(row);
    }
    out.push(rows);
    if (card.error) out.push(element("p", "ligma-task-error", card.error));
    const buttons = element("div", "ligma-task-buttons");
    const keep = button("keep", "ligma-task-button", "Keep", () => answer(card, "keep"));
    keep.dataset.main = "";
    buttons.append(button("undo", "ligma-task-button", "Undo", () => answer(card, "undo")), keep);
    out.push(buttons);
    return out;
  };

  const VIEWS = { asking, working, review };
  const root = element("div");
  root.setAttribute("data-ligma-tasks", "");
  root.setAttribute("role", "region");
  root.setAttribute("aria-label", "AI tools in this file");
  root.setAttribute("aria-live", "polite");
  // Figma takes keys as shortcuts otherwise
  for (const type of ["keydown", "keyup", "keypress", "paste", "copy", "cut"]) root.addEventListener(type, (event) => event.stopPropagation());

  // A button drawn again between press and release would miss its click, and
  // the counts change often while an AI tool edits
  let pressed = false;
  const released = () => {
    if (!pressed) return;
    pressed = false;
    render();
  };
  root.addEventListener("pointerdown", () => {
    pressed = true;
    // In case it's let go of outside the page
    setTimeout(released, 2000);
  });
  for (const type of ["pointerup", "pointercancel"]) window.addEventListener(type, () => setTimeout(released), true);

  const render = () => {
    if (pressed) return;
    const focused = root.contains(document.activeElement) ? document.activeElement : null;
    const card = focused?.closest("[data-task]")?.dataset.task;
    const { selectionStart, selectionEnd } = focused?.type === "text" ? focused : {};
    root.replaceChildren(
      ...state.cards.map((one) => {
        const made = element("div", "ligma-task");
        made.dataset.task = one.task;
        made.append(...VIEWS[one.phase](one));
        if (one.settling || sent.has(keyOf(one))) for (const control of made.querySelectorAll(".ligma-task-button, input")) control.disabled = true;
        return made;
      }),
    );
    if (state.trusted) {
      const trust = element("div", "ligma-task-trust");
      const again = button("again", "ligma-task-link", "Ask again", () => signal({ action: "ask-again", task: state.key }));
      again.title = "Ask before AI tools edit this file";
      trust.append(element("span", "ligma-task-quiet", "AI tools edit without asking"), again);
      root.append(trust);
    }
    if (focused) {
      const place = card ? [...root.children].find((one) => one.dataset.task === card) : root;
      const same = [...(place?.querySelectorAll("[data-focus]") ?? [])].find((one) => one.dataset.focus === focused.dataset.focus);
      same?.focus();
      if (selectionStart !== undefined) same?.setSelectionRange?.(selectionStart, selectionEnd);
    }
    place();
  };

  let waited = false;
  let waiting = 0;
  // In Ligma's section, under its heading. Over the canvas otherwise, but
  // not only to say the file is trusted
  const place = () => {
    const panel = document.querySelector("[data-ligma-mcp]");
    const inPanel = panel?.isConnected && panel.offsetWidth > 0;
    if (!state.cards.length && !(state.trusted && inPanel)) {
      root.remove();
      return;
    }
    // A design file's panel comes a moment after the file, and a card that
    // moved there from the canvas would do so under the pointer
    if (inPanel || !location.pathname.startsWith("/design/")) waited = true;
    if (!waited) {
      waiting ||= setTimeout(() => ((waited = true), place()), 3000);
      return;
    }
    if (!style.isConnected) (document.head ?? document.documentElement).append(style);
    root.toggleAttribute("data-over", !inPanel);
    if (inPanel) {
      const list = panel.querySelector(".ligma-mcp-list");
      if (root.parentElement !== panel) panel.insertBefore(root, list);
    } else if (root.parentElement !== document.body) {
      document.body.append(root);
    }
  };

  // Another panel tab may hide Ligma's section, which would otherwise take
  // until the next call to notice
  document.addEventListener("click", () => state.cards.length && setTimeout(place, 100), true);

  // --- The outlines ---

  let svg = null;
  let nodes = [];
  let looking = 0;
  const asked = () => [...new Set(state.cards.filter((card) => card.phase === "asking").flatMap((card) => [...card.ask.areas, ...card.ask.deletes]).filter((area) => area.type !== "PAGE").map((area) => area.id))].slice(0, 50);
  const outline = async () => {
    const turn = ++looking;
    const ids = asked();
    let found = [];
    try {
      found = (await Promise.all(ids.map((id) => window.figma.getNodeByIdAsync(id).catch(() => null)))).filter(Boolean);
    } catch {}
    if (turn !== looking) return;
    nodes = found;
    if (!nodes.length) {
      svg?.remove();
      svg = null;
    } else if (!svg) {
      svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
      svg.setAttribute("data-ligma-task-areas", "");
      requestAnimationFrame(draw);
    }
  };
  const draw = () => {
    if (!svg) return;
    requestAnimationFrame(draw);
    const canvas = document.querySelector("canvas");
    if (!canvas) return;
    if (canvas.nextElementSibling !== svg) canvas.after(svg);
    let boxes = [];
    try {
      const { bounds, zoom } = window.figma.viewport;
      const page = window.figma.currentPage;
      const pageOf = (node) => (node && node.type !== "PAGE" ? pageOf(node.parent) : node);
      boxes = nodes
        .filter((node) => !node.removed && node.absoluteBoundingBox && pageOf(node)?.id === page.id)
        .map(({ absoluteBoundingBox: box }) => [(box.x - bounds.x) * zoom, (box.y - bounds.y) * zoom, box.width * zoom, box.height * zoom]);
    } catch {}
    const at = JSON.stringify([boxes, canvas.offsetLeft, canvas.offsetTop, canvas.offsetWidth, canvas.offsetHeight]);
    if (svg.dataset.at === at) return;
    svg.dataset.at = at;
    Object.assign(svg.style, { left: `${canvas.offsetLeft}px`, top: `${canvas.offsetTop}px`, width: `${canvas.offsetWidth}px`, height: `${canvas.offsetHeight}px` });
    svg.replaceChildren(
      ...boxes.map(([x, y, width, height]) => {
        const rect = document.createElementNS("http://www.w3.org/2000/svg", "rect");
        // Just outside the layer, where Figma's own selection isn't
        for (const [name, value] of Object.entries({ x: x - 3, y: y - 3, width: width + 6, height: height + 6, rx: 3 })) rect.setAttribute(name, value.toFixed(1));
        return rect;
      }),
    );
  };

  window.__ligmaMcpTasks = (next) => {
    // The tab may have gone to another file since
    if (location.pathname.split("/")[2] !== next.key) next = { key: next.key, cards: [], trusted: false };
    const json = JSON.stringify(next);
    if (json === shown) {
      // Figma's page may have dropped it
      place();
      return;
    }
    shown = json;
    state = next;
    const live = new Set(next.cards.map(keyOf));
    for (const key of sent) if (!live.has(key)) sent.delete(key);
    render();
    outline();
  };
})();
