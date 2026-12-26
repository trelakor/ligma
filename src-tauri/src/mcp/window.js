// Runs in Figma tabs. A small window over the canvas, the same in every
// editor, for what AI tools do in the file: what they ask, what they're
// doing, and what they did, to keep or undo. tasks.rs sends it all with
// `window.__ligmaMcpTasks` every couple of seconds, and page.js tells
// `window.__ligmaMcpLog` of each call. While a card asks, the layers it's
// about are outlined on the canvas. The file's guide is here too, with what
// AI tools suggest for it (guides.rs)
//
// It's a bar most of the time, and opens for a question. The user drags it
// to a corner of the canvas, which holds in every file
//
// Text from AI tools and files is only ever set as text
(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window || window.__ligmaMcpTasks) return;
  const LISTED = 4;
  const WIDTH = 288;
  // The bar's, with its buttons
  const WIDEST = 360;
  // From the canvas's edges, and what's over it
  const GAP = 12;
  // Calls kept per file, and how long the bar stays after the last one
  const KEPT = 50;
  const STAYS = 10 * 60 * 1000;
  // Between calls an agent thinks, and is still reading to the user
  const PAUSE = 5000;

  const NOTHING = { cards: [], others: [], trusted: false, guide: null };
  let state = NOTHING;
  let shown = "";
  // What's typed and ticked, by task, as cards are drawn again
  const notes = new Map();
  const ticked = new Set();
  // Cards with an answer on its way to Ligma
  const sent = new Set();

  // To Ligma: through `window.open` on Windows and Linux, and on macOS as an
  // iframe's load, which WKWebView reports to `on_navigation`
  const signal = (params = {}, path = "task") => {
    const url = `https://mcp.ligma.invalid/${path}?${new URLSearchParams(params)}`;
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
    signal({ task: card.task, nonce: card.nonce, action, ask: card.ask?.id ?? "", note: notes.get(card.task) ?? "" });
    if (action !== "stop") notes.delete(card.task);
    ticked.delete(card.task);
    render();
    // In case it got lost
    setTimeout(() => sent.delete(key) && render(), 5000);
  };

  const style = document.createElement("style");
  style.textContent = `
    [data-ligma-tasks] {
      position: fixed; z-index: 10; display: flex; flex-direction: column; box-sizing: border-box; width: max-content; max-width: ${WIDEST}px;
      border-radius: 13px; background: var(--color-bg, #fff); color: var(--color-text, #1e1e1e); overflow: hidden;
      box-shadow: var(--elevation-500-modal-window, 0 0 .5px rgba(0,0,0,.3), 0 2px 5px rgba(0,0,0,.15), 0 10px 24px rgba(0,0,0,.12));
      font: 450 11px/16px var(--ligma-font, Inter), Inter, system-ui, sans-serif; letter-spacing: .055px; text-align: left; user-select: none; -webkit-user-select: none;
    }
    [data-ligma-tasks][data-open] { width: ${WIDTH}px; }
    [data-ligma-tasks][data-dragging] { cursor: grabbing; }
    .ligma-ai-bar { display: flex; flex: none; align-items: center; gap: 4px; height: 40px; padding: 0 8px; touch-action: none; }
    [data-open] > .ligma-ai-bar { padding-left: 16px; border-bottom: 1px solid var(--color-border, #e6e6e6); }
    [data-ligma-tasks] .ligma-ai-main { display: flex; flex: 1; align-items: center; gap: 4px; min-width: 0; height: 24px; border-radius: 5px; }
    .ligma-ai-main > span { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
    .ligma-ai-main .ligma-task-quiet { flex: none; padding: 0 4px; font-variant-numeric: tabular-nums; }
    [data-ligma-tasks] .ligma-ai-bar .ligma-task-button { flex: none; margin-left: 4px; }
    .ligma-ai-icon { flex: none; display: grid; place-items: center; width: 24px; height: 24px; color: var(--color-icon-secondary, rgba(0,0,0,.6)); }
    [data-asks] > .ligma-ai-bar .ligma-ai-icon { color: var(--color-icon-brand, #007be5); }
    [data-ligma-tasks] .ligma-ai-tool { flex: none; display: grid; place-items: center; width: 24px; height: 24px; border-radius: 5px; color: var(--color-icon, rgba(0,0,0,.9)); }
    [data-ligma-tasks] .ligma-ai-tool:hover { background: var(--color-bg-hover, #f5f5f5); }
    [data-ligma-tasks] .ligma-task-button[aria-pressed="true"] { background: var(--color-bg-selected, #e5f4ff); color: var(--color-icon-brand, #007be5); }
    .ligma-ai-spin svg { animation: ligma-ai-spin .8s linear infinite; }
    .ligma-ai-body {
      display: flex; flex-direction: column; min-height: 0; overflow-y: auto; overscroll-behavior: contain;
      scrollbar-width: thin; scrollbar-color: var(--color-border, #e6e6e6) transparent;
    }
    .ligma-ai-group { padding: 12px 8px; }
    .ligma-ai-group > h3 { margin: 0 8px 4px; font: inherit; font-weight: 550; }
    .ligma-ai-body > * + .ligma-ai-group { border-top: 1px solid var(--color-border, #e6e6e6); }
    .ligma-ai-empty { margin: 0; padding: 16px; }
    [data-ligma-tasks] .ligma-ai-row { display: flex; align-items: center; gap: 4px; width: 100%; min-height: 24px; padding: 0 8px 0 4px; border-radius: 5px; }
    [data-ligma-tasks] button.ligma-ai-row:hover { background: var(--color-bg-hover, #f5f5f5); }
    .ligma-ai-row > :nth-child(2) { flex: 1; min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
    .ligma-ai-row > :nth-child(3) { flex: none; margin-left: 4px; color: var(--color-text-secondary, rgba(0,0,0,.6)); font-variant-numeric: tabular-nums; }
    .ligma-ai-why { margin: 0 8px 4px 32px; color: var(--color-text-secondary, rgba(0,0,0,.6)); overflow-wrap: anywhere; user-select: text; -webkit-user-select: text; }
    .ligma-ai-said { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
    @keyframes ligma-ai-spin { to { transform: rotate(360deg); } }
    @media (prefers-reduced-motion: reduce) { .ligma-ai-spin svg { animation: none; } }
    [data-ligma-tasks] * { box-sizing: border-box; }
    .ligma-task { display: flex; flex-direction: column; gap: 8px; padding: 16px; }
    .ligma-task + .ligma-task { border-top: 1px solid var(--color-border, #e6e6e6); }
    .ligma-task p { margin: 0; overflow-wrap: anywhere; }
    .ligma-task-title { font-weight: 550; }
    .ligma-task-quiet { color: var(--color-text-secondary, rgba(0,0,0,.6)); }
    .ligma-task-error { color: var(--color-text-danger, #dc3412); }
    .ligma-task-rows { display: flex; flex-direction: column; margin: 0 -8px; }
    .ligma-task-rows > * { display: flex; align-items: center; gap: 8px; height: 24px; padding: 0 8px; border-radius: 5px; }
    .ligma-task-rows span { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
    .ligma-task-rows span + span { flex: none; margin-left: auto; font-variant-numeric: tabular-nums; color: var(--color-text-secondary, rgba(0,0,0,.6)); }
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
    .ligma-task-foot { display: flex; flex-direction: column; flex: none; gap: 8px; padding: 12px 16px; border-top: 1px solid var(--color-border, #e6e6e6); }
    .ligma-task-foot > div { display: flex; justify-content: space-between; gap: 8px; }
    .ligma-task-rules { display: flex; flex-direction: column; gap: 8px; }
    .ligma-task .ligma-task-rules label { align-items: flex-start; }
    .ligma-task-rules span { min-width: 0; overflow-wrap: anywhere; }
    .ligma-task-rules input[type="checkbox"] { margin: 1px 0; }
    [data-ligma-tasks] textarea {
      all: unset; box-sizing: border-box; width: 100%; height: 160px; padding: 6px 8px; border-radius: 5px; cursor: text;
      overflow-y: auto; white-space: pre-wrap; overflow-wrap: anywhere; overscroll-behavior: contain;
      background: var(--color-bg-secondary, #f5f5f5); color: var(--color-text, #1e1e1e);
    }
    [data-ligma-tasks] textarea::placeholder { color: var(--color-text-secondary, rgba(0,0,0,.6)); }
    [data-ligma-tasks] textarea:focus-visible { outline: 1px solid var(--color-border-selected, #0d99ff); outline-offset: -1px; }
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

  // Figma names slides by number alone
  const nameOf = ({ type, name }) => (type === "SLIDE" && /^\d+$/.test(name) ? `Slide ${name}` : name);
  const layers = (count) => (count === 1 ? "1 layer" : `${count} layers`);
  // What isn't a layer, so can't be selected
  const sortOf = ({ type }) => (/_STYLE$/.test(type) ? "style" : ({ VARIABLE: "variable", COLLECTION: "variable", PAGE: "page", PAGES: "page", DESIGN_SYSTEM: "variable" })[type] ?? "layer");
  const tally = (items, into = {}) => {
    for (const item of items) into[sortOf(item)] = (into[sortOf(item)] ?? 0) + 1;
    return into;
  };
  // "3 layers and 1 style"
  const amount = (tallied) => listed(Object.entries(tallied).map(([sort, count]) => `${count} ${sort}${count === 1 ? "" : "s"}`));
  const listed = (words) => (words.length < 2 ? words.join("") : `${words.slice(0, -1).join(", ")} and ${words.at(-1)}`);
  const ORDER = ["add", "change", "delete"];
  const kindsOf = (kinds) => ORDER.filter((kind) => kinds.includes(kind));
  const sentence = (text) => text[0].toUpperCase() + text.slice(1);

  // The layers asked about, each selected by a click
  const areaRows = (card, areas, detail) => {
    const rows = element("div", "ligma-task-rows");
    for (const area of areas.slice(0, LISTED)) {
      const there = sortOf(area) === "layer" || area.type === "PAGE";
      const row = there ? button(`area ${area.id}`, "", undefined, () => reveal([area.id])) : element("div");
      const name = nameOf(area);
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
        out.push(element("p", "ligma-task-quiet", `Delete ${ask.deletes.every((one) => sortOf(one) === "layer") ? layers(ask.count) : `${ask.count} items`}, counting those inside:`));
        out.push(areaRows(card, ask.deletes, () => ""));
      }
    } else {
      out.push(element("p", "ligma-task-title", `${card.client} wants to edit this file`));
      out.push(element("p", "", card.goal));
      out.push(element("p", "ligma-task-quiet", `${sentence(listed(kindsOf(ask.kinds)))} in:`));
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
      const there = items.filter((item) => sortOf(item) === "layer" || item.type === "PAGE");
      const row = there.length ? button(`show ${word}`, "", undefined, () => reveal(there.map(({ id }) => id))) : element("div");
      if (there.length) row.title = "Select on the canvas";
      row.append(element("span", "", word), element("span", "", amount(tally(items))));
      rows.append(row);
    }
    if (card.removed.length) {
      const row = element("div");
      row.title = "Gone for good once you keep the changes";
      row.append(element("span", "", "Deleted"), element("span", "", amount(tally(card.removed))));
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

  // --- The guide ---

  // The editor while it's open, and its card. They stay in the page as the
  // cards around them are drawn again, which would lose what Cmd+Z undoes
  let editor = null;
  let editorCard = null;
  // The guide's answer on its way to Ligma, until the page has the result
  let answering = 0;
  // Rules suggested that the user unticked, by suggestion
  let unticked = { id: null, rules: new Set() };

  const answerGuide = (params) => {
    if (answering) return;
    signal({ file: state.key, nonce: state.guide.nonce, ...params }, "guide");
    // In case it got lost
    answering = setTimeout(() => ((answering = 0), render()), 5000);
    render();
  };

  const edit = () => {
    if (!editor) {
      editor = element("textarea");
      editor.value = state.guide.rules.join("\n");
      editor.maxLength = state.guide.longest;
      editor.placeholder = "Use the color variables, not hex";
      editor.setAttribute("aria-label", "Rules, one per line");
      editor.dataset.focus = "guide";
      editor.addEventListener("keydown", (event) => {
        if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
          event.preventDefault();
          saveGuide();
        }
      });
    }
    // Now rather than as the click's press is over, to put the caret there
    pressed = false;
    render();
    editor.focus();
  };
  const saveGuide = () => answerGuide({ action: "write", text: editor.value });
  const closeEditor = () => {
    editor = null;
    render();
  };

  const editing = () => {
    const buttons = element("div", "ligma-task-buttons");
    const save = button("guide save", "ligma-task-button", "Save", saveGuide);
    save.dataset.main = "";
    buttons.append(button("guide cancel", "ligma-task-button", "Cancel", closeEditor), save);
    return [element("p", "ligma-task-title", "Guide for AI tools"), element("p", "ligma-task-quiet", "Rules for this file, one per line"), editor, buttons];
  };

  const suggested = ({ id, client, add, remove }) => {
    if (unticked.id !== id) unticked = { id, rules: new Set() };
    const names = { add: [], remove: [] };
    const list = (kind, rules) => {
      const rows = element("div", "ligma-task-rules");
      rules.forEach((rule, at) => {
        const name = `${kind}${at}`;
        names[kind].push(name);
        const label = element("label");
        const box = element("input");
        box.type = "checkbox";
        box.dataset.focus = name;
        box.checked = !unticked.rules.has(name);
        box.addEventListener("change", () => {
          if (box.checked) unticked.rules.delete(name);
          else unticked.rules.add(name);
          render();
        });
        label.append(box, element("span", "", rule));
        rows.append(label);
      });
      return rows;
    };
    const out = [element("p", "ligma-task-title", `${client} suggests ${add.length ? "rules" : "removing rules"}`)];
    if (add.length) out.push(element("p", "ligma-task-quiet", "For AI tools to follow in this file:"), list("add", add));
    if (remove.length) out.push(element("p", "ligma-task-quiet", "Remove from the guide:"), list("remove", remove));
    const picked = [...names.add, ...names.remove].filter((name) => !unticked.rules.has(name));
    const choose = (picked) => answerGuide({ action: "choose", suggestion: id, picked: picked.join() });
    const buttons = element("div", "ligma-task-buttons");
    const save = button("guide save", "ligma-task-button", "Save", () => choose(picked));
    save.dataset.main = "";
    save.disabled = !picked.length;
    buttons.append(button("guide dismiss", "ligma-task-button", "Dismiss", () => choose([])), save);
    if (state.guide.error) out.push(element("p", "ligma-task-error", state.guide.error));
    out.push(buttons);
    return out;
  };

  const guideCard = () => {
    if (!editor) editorCard = null;
    if (!state.guide || !(editor || state.guide.suggestion)) return null;
    let made = editorCard;
    if (!made) {
      made = element("div", "ligma-task");
      made.dataset.task = "guide";
      made.append(...(editor ? editing() : suggested(state.guide.suggestion)));
      if (editor) editorCard = made;
    }
    if (editor) for (const control of made.querySelectorAll("button")) control.disabled = Boolean(answering);
    else if (answering) for (const control of made.querySelectorAll("button, input")) control.disabled = true;
    return made;
  };

  // Lines at the end of the open window
  const foot = () => {
    const made = element("div", "ligma-task-foot");
    const line = (text, link) => {
      made.append(element("div"));
      made.lastChild.append(element("span", "ligma-task-quiet", text), link);
    };
    if (state.trusted) {
      const again = button("again", "ligma-task-link", "Ask again", () => signal({ action: "ask-again", task: state.key }));
      again.title = "Ask before AI tools edit this file";
      line("AI tools edit without asking", again);
    }
    if (state.guide && !editor) {
      const count = state.guide.rules.length;
      const link = button("guide edit", "ligma-task-link", count ? "Edit" : "Add", edit);
      link.setAttribute("aria-label", count ? "Edit the guide for AI tools" : "Add a guide for AI tools");
      line(count ? `Guide with ${count === 1 ? "1 rule" : `${count} rules`}` : "No guide for AI tools", link);
    }
    return made.childElementCount ? made : null;
  };

  // --- What AI tools did ---

  // The file's calls, newest first, in the tab's sessionStorage so a reload
  // doesn't lose them
  const fileKey = () => location.pathname.split("/")[2] ?? "";
  let calls = [];
  let callsOf = null;
  const load = () => {
    if (callsOf === fileKey()) return;
    callsOf = fileKey();
    try {
      calls = JSON.parse(sessionStorage.getItem(`ligma-ai-calls:${callsOf}`)) ?? [];
    } catch {
      calls = [];
    }
    // The page reloaded under them
    calls = calls.filter((call) => call.ended);
  };
  let saving = 0;
  const save = () => {
    clearTimeout(saving);
    saving = setTimeout(() => {
      try {
        sessionStorage.setItem(`ligma-ai-calls:${callsOf}`, JSON.stringify(calls));
      } catch {}
    }, 300);
  };

  // Of a call's answer, what its row says and selects
  const DID = {
    get_nodes: ({ nodes }) => ({ ids: nodes.map(({ id }) => id), name: nodes[0] && nameOf(nodes[0]) }),
    get_screenshot: ({ node }) => ({ ids: [node.id], name: nameOf(node) }),
    export_nodes: ({ files }) => ({ ids: files.map(({ node }) => node) }),
    edit: ({ added = [], changed = [], removed = [] }) => ({
      ids: [...added, ...changed].filter((one) => sortOf(one) === "layer").map(({ id }) => id),
      added: tally(added),
      changed: tally(changed),
      removed: tally(removed),
    }),
  };
  // Shows them on the canvas (canvas.js)
  const canvas = () => window.__ligmaMcpCanvas;
  window.__ligmaMcpLog = {
    start(id, tool, args, shown = true) {
      load();
      const query = args.query ?? (args.types ?? []).map((type) => type.toLowerCase().replaceAll("_", " ")).join(", ");
      calls.unshift({ id, tool, client: args.client, query: clipped(query), started: Date.now() });
      calls.length = Math.min(calls.length, KEPT);
      if (shown) canvas()?.start(id, args.client ?? "An AI tool", tool, args);
      render();
    },
    // `answer` is `{ result }` or `{ error }`
    end(id, { result, error }) {
      canvas()?.end(id, error || result?.needs ? null : result);
      const call = calls.find((call) => call.id === id);
      if (!call || call.ended) return;
      // It goes beyond what's allowed, so a card asks and it comes again
      if (result?.needs) calls.splice(calls.indexOf(call), 1);
      Object.assign(call, { ended: Date.now(), error }, result && !result.needs ? DID[call.tool]?.(result) : {});
      save();
      render();
      setTimeout(render, PAUSE + 100);
    },
  };
  const clipped = (text) => (text.length > 60 ? `${text.slice(0, 60)}…` : text);

  // Calls of a kind that follow each other share a row
  const groups = () => {
    const out = [];
    for (const call of calls) {
      const last = out.at(-1);
      if (last && last[0].tool === call.tool && last[0].ended && !last[0].error && !call.error && (last[0].query ?? "") === (call.query ?? "")) last.push(call);
      else out.push([call]);
    }
    return out;
  };

  const TRYING = { get_nodes: "read layers", find_nodes: "search", get_screenshot: "take a screenshot", export_nodes: "export layers", get_design_system: "read the design system", edit: "edit" };
  const DOING = { get_nodes: "Reading layers", find_nodes: "Searching", get_screenshot: "Taking a screenshot", export_nodes: "Exporting layers", get_design_system: "Reading the design system", edit: "Editing" };
  const describe = (group) => {
    const [call] = group;
    if (!call.ended) return DOING[call.tool] ?? "Looking at the file";
    if (call.error) return `Couldn't ${TRYING[call.tool] ?? "look at the file"}`;
    const ids = new Set(group.flatMap((one) => one.ids ?? []));
    const what = ids.size === 1 && call.name ? call.name : layers(ids.size);
    if (call.tool === "get_nodes") return `Read ${what}`;
    if (call.tool === "find_nodes") return `Searched for ${call.query}`;
    if (call.tool === "get_screenshot") return ids.size === 1 ? `Took a screenshot of ${what}` : `Took ${ids.size} screenshots`;
    if (call.tool === "export_nodes") return `Exported ${what}`;
    if (call.tool === "get_design_system") return "Read the design system";
    if (call.tool !== "edit") return "Looked at the file";
    const total = (field) => {
      const all = {};
      for (const one of group) for (const [sort, count] of Object.entries(one[field] ?? {})) all[sort] = (all[sort] ?? 0) + count;
      return all;
    };
    const parts = [["added", total("added")], ["changed", total("changed")], ["deleted", total("removed")]].filter(([, tallied]) => Object.keys(tallied).length);
    if (!parts.length) return "Edited the file";
    return sentence(parts.length > 1 ? parts.map(([word, tallied]) => `${word} ${Object.values(tallied).reduce((sum, count) => sum + count)}`).join(", ") : `${parts[0][0]} ${amount(parts[0][1])}`);
  };

  const since = (time) => {
    const seconds = Math.max(0, Math.round((Date.now() - time) / 1000));
    if (seconds < 10) return "now";
    if (seconds < 60) return `${Math.floor(seconds / 10) * 10}s`;
    if (seconds < 3600) return `${Math.floor(seconds / 60)}m`;
    return `${Math.floor(seconds / 3600)}h`;
  };

  // In Figma's own icons' manner: 24 by 24, in thin strokes
  const drawn = (paths) => {
    const made = element("span", "ligma-ai-icon");
    made.innerHTML = `<svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${paths}</svg>`;
    return made;
  };
  const ICONS = {
    read: '<path d="M5.5 12s2.4-4.5 6.5-4.5 6.5 4.5 6.5 4.5-2.4 4.5-6.5 4.500S5.5 12 5.5 12z"/><circle cx="12" cy="12" r="2"/>',
    find_nodes: '<circle cx="11" cy="11" r="4.5"/><path d="m14.5 14.5 3.5 3.5"/>',
    get_screenshot: '<rect x="6.5" y="7.5" width="11" height="9" rx="1.5"/><path d="m7 15 3-3 2.5 2.5 1.5-1.5 3 3"/>',
    export_nodes: '<path d="M12 6.500v7M9 10.500l3 3 3-3M6.500 14.500v2a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-2"/>',
    edit: '<path d="m14.5 7 2.5 2.5-8 8H6.500V15z"/>',
    error: '<circle cx="12" cy="12" r="5.5"/><path d="M12 9.200v3.3"/><circle cx="12" cy="14.8" r=".4" fill="currentColor"/>',
    asks: '<circle cx="12" cy="12" r="5.5"/><path d="M10.6 10.600a1.4 1.4 0 1 1 2 1.300c-.4.2-.6.5-.6.9"/><circle cx="12" cy="14.6" r=".4" fill="currentColor"/>',
    working: '<circle cx="12" cy="12" r="5.5" stroke-opacity=".3"/><path d="M12 6.500a5.5 5.5 0 0 1 5.5 5.5"/>',
    activity: '<path d="M9.5 8h8M9.5 12h8M9.5 16h8M6.5 8h.01M6.5 12h.01M6.5 16h.01"/>',
    settings: '<path d="M6 9h6.500M16.5 9H18M6 15h1.500M11.5 15H18"/><circle cx="14.5" cy="9" r="2"/><circle cx="9.5" cy="15" r="2"/>',
    collapse: '<path d="M7.5 12h9"/>',
    expand: '<path d="m8.5 10.5 3.5 3.5 3.5-3.5"/>',
  };
  const icon = (name) => {
    const made = drawn(ICONS[name] ?? ICONS.read);
    if (name === "working") made.classList.add("ligma-ai-spin");
    return made;
  };

  // Errors the user opened, as most are the agent's to mind
  const opened = new Set();
  const activity = () => {
    if (!calls.length) return null;
    const made = element("section", "ligma-ai-group");
    made.append(element("h3", "", "Activity"));
    for (const group of groups()) {
      const [call] = group;
      const ids = [...new Set(group.flatMap((one) => one.ids ?? []))];
      const does = call.error ? () => (opened.delete(call.id) || opened.add(call.id), render()) : ids.length ? () => reveal(ids) : null;
      const row = does ? button(`call ${call.id}`, "ligma-ai-row", undefined, does) : element("div", "ligma-ai-row");
      const text = describe(group);
      row.title = does && !call.error ? `${text}. Click to select` : text;
      const known = call.tool === "edit" || call.tool in ICONS ? call.tool : "read";
      row.append(icon(!call.ended ? "working" : call.error ? "error" : known), element("span", "", text), element("span", "", call.ended ? since(call.ended) : ""));
      made.append(row);
      if (!call.error) continue;
      row.setAttribute("aria-expanded", opened.has(call.id));
      if (opened.has(call.id)) made.append(element("p", "ligma-ai-why", call.error));
    }
    return made;
  };

  // Other open files with a card, each a click away
  const PHASES = { asking: "Asks", working: "Editing", review: "To review" };
  const elsewhere = () => {
    if (!state.others?.length) return null;
    const made = element("section", "ligma-ai-group");
    made.append(element("h3", "", "Other files"));
    for (const { key, name, phase } of state.others) {
      const row = button(`file ${key}`, "ligma-ai-row", undefined, () => signal({ action: "show", task: key }));
      row.title = `Go to ${name}`;
      row.append(icon(phase === "asking" ? "asks" : phase === "working" ? "working" : "edit"), element("span", "", name), element("span", "", PHASES[phase]));
      made.append(row);
    }
    return made;
  };

  // --- The window ---

  const root = element("div");
  root.setAttribute("data-ligma-tasks", "");
  root.setAttribute("role", "region");
  root.setAttribute("aria-label", "AI tools in this file");
  const bar = element("div", "ligma-ai-bar");
  const body = element("div", "ligma-ai-body");
  // Read out as it changes, apart from the bar with its times and counts
  const said = element("div", "ligma-ai-said");
  said.setAttribute("role", "status");
  root.append(bar, body, said);

  // Where the user keeps it, in every file, and whether open
  const STORED = "ligma-ai-window";
  let kept = { corner: "top right", open: false };
  const recall = (json) => {
    try {
      const { corner, open } = JSON.parse(json ?? "{}");
      if (/^(top|bottom) (left|right)$/.test(corner)) kept.corner = corner;
      kept.open = open === true;
    } catch {}
  };
  try {
    recall(localStorage.getItem(STORED));
  } catch {}
  const keep = (next) => {
    kept = { ...kept, ...next };
    try {
      localStorage.setItem(STORED, JSON.stringify(kept));
    } catch {}
  };
  // From another tab
  window.addEventListener("storage", (event) => {
    if (event.key !== STORED) return;
    recall(event.newValue);
    settle();
    render();
  });

  // Opened from the tab's menu, until it's collapsed
  let called = false;
  // A question opens it once, and the user may collapse it all the same
  let dismissed = null;
  const question = () => {
    const asks = state.cards.filter((card) => card.phase === "asking").map(keyOf);
    if (state.guide?.suggestion) asks.push(state.guide.suggestion.id);
    if (editor) asks.push("editor");
    return asks.length ? asks.join() : null;
  };
  const isOpen = () => {
    const asked = question();
    return kept.open || called || (asked !== null && asked !== dismissed);
  };
  // Open for the question alone, it shows only that, to cover less
  const isBrief = () => !kept.open && !called;
  const openUp = () => {
    keep({ open: true });
    render();
    bar.querySelector('[data-focus="collapse"]')?.focus({ focusVisible: false });
  };
  const collapse = () => {
    called = false;
    dismissed = question();
    keep({ open: false });
    render();
    bar.querySelector('[data-focus="main"]')?.focus({ focusVisible: false });
  };

  const pending = () => calls.some((call) => !call.ended);
  const recent = (within) => pending() || (calls[0]?.ended ?? 0) > Date.now() - within;
  const shows = () => state.key === fileKey() && Boolean(state.on) && (state.cards.length > 0 || question() !== null || elsewhereAsks() || called || recent(STAYS));
  // Another file's question comes to where the user is
  const elsewhereAsks = () => state.others?.find(({ phase }) => phase === "asking");

  // What the bar says: `{ icon, title, detail, buttons }`
  const summary = () => {
    const client = calls[0]?.client ?? "An AI tool";
    const act = (card, name, label, main) => {
      const made = button(name, "ligma-task-button", label, () => answer(card, name));
      if (main) made.dataset.main = "";
      made.disabled = card.settling || sent.has(keyOf(card));
      return made;
    };
    const asking = state.cards.find((card) => card.phase === "asking");
    if (asking) return { icon: "asks", title: `${asking.client} asks to ${asking.ask.more ? "do more" : "edit"}` };
    if (state.guide?.suggestion) return { icon: "asks", title: `${state.guide.suggestion.client} suggests ${state.guide.suggestion.add.length ? "rules" : "removing rules"}` };
    const away = elsewhereAsks();
    if (away) {
      const go = button("go", "ligma-task-button", "Go", () => signal({ action: "show", task: away.key }));
      go.dataset.main = "";
      return { icon: "asks", title: `${away.client} asks in ${away.name}`, buttons: [go] };
    }
    const working = state.cards.find((card) => card.phase === "working");
    if (working) {
      const count = short(working);
      return { icon: "working", title: `${working.client} is editing`, detail: count, buttons: [act(working, "stop", "Stop")] };
    }
    const reviews = state.cards.filter((card) => card.phase === "review");
    if (reviews.length > 1) return { icon: "edit", title: `${reviews.length} edits to review` };
    if (reviews.length) {
      const [card] = reviews;
      return {
        icon: card.error ? "error" : "edit",
        title: card.error ?? (/changes$/.test(short(card)) ? `${card.client} made ${short(card)}` : `${card.client} edited ${short(card) || "this file"}`),
        buttons: [act(card, "undo", "Undo"), act(card, "keep", "Keep", true)],
      };
    }
    if (recent(PAUSE)) return { icon: "working", title: `${client} is reading` };
    return { icon: "activity", title: calls.length ? client : "AI tools", detail: calls.length ? since(calls[0].ended) : "" };
  };

  const short = (card) => {
    const items = [...card.added, ...card.changed, ...card.removed];
    const tallied = tally(items);
    return Object.keys(tallied).length > 1 ? `${items.length} changes` : amount(tallied);
  };

  const tool = (name, glyph, label, onClick) => {
    const made = button(name, "ligma-ai-tool", undefined, onClick);
    made.append(...icon(glyph).childNodes);
    made.title = label;
    made.setAttribute("aria-label", label);
    return made;
  };

  // Keeps the canvas on their cursor, until the user moves it
  const followTool = () => {
    const { following, shows } = canvas() ?? {};
    if (!shows && !following) return [];
    const made = button("follow", "ligma-task-button", following ? "Following" : "Follow", () => canvas().follow(!following));
    made.title = following ? "Stop following on the canvas" : "Keep the canvas on their cursor";
    made.setAttribute("aria-pressed", following);
    return [made];
  };

  const drawBar = (open) => {
    const { icon: glyph, title, detail, buttons = [] } = summary();
    root.toggleAttribute("data-asks", glyph === "asks");
    // A card says the same in the open window
    if (said.textContent !== title) said.textContent = title;
    if (open) {
      const main = element("div", "ligma-ai-main");
      main.append(element("span", "ligma-task-title", "AI tools"));
      if (isBrief()) return [main, tool("more", "activity", "Show what AI tools did", openUp), tool("collapse", "collapse", "Collapse", collapse)];
      return [main, ...followTool(), tool("settings", "settings", "AI tool settings", () => signal({}, "settings")), tool("collapse", "collapse", "Collapse", collapse)];
    }
    const main = button("main", "ligma-ai-main", undefined, openUp);
    main.setAttribute("aria-expanded", false);
    main.title = title;
    main.append(icon(glyph), element("span", "ligma-task-title", title));
    if (detail) main.append(element("span", "ligma-task-quiet", detail));
    return [main, ...buttons, ...followTool(), tool("expand", "expand", "Show what AI tools did", openUp)];
  };

  // Undoes typing on macOS, as `TEXT_UNDO_JS` in tabs.rs would if the keys
  // got to it
  root.addEventListener("keydown", (event) => {
    if (event.key.toLowerCase() !== "z" || !event.metaKey || event.ctrlKey || event.altKey || !navigator.userAgent.includes("Mac")) return;
    if (!event.target.matches('textarea, input[type="text"]')) return;
    event.preventDefault();
    document.execCommand(event.shiftKey ? "redo" : "undo");
  });
  // Arrow keys move it, as dragging does
  bar.addEventListener("keydown", (event) => {
    const side = { ArrowLeft: "left", ArrowRight: "right", ArrowUp: "top", ArrowDown: "bottom" }[event.key];
    if (!side || event.metaKey || event.ctrlKey || event.altKey) return;
    event.preventDefault();
    const [row, column] = kept.corner.split(" ");
    move(side === "left" || side === "right" ? `${row} ${side}` : `${side} ${column}`);
  });
  // Figma takes keys as shortcuts otherwise
  for (const type of ["keydown", "keyup", "keypress", "paste", "copy", "cut"]) root.addEventListener(type, (event) => event.stopPropagation());

  // A button drawn again between press and release would miss its click, and
  // the counts change often while an AI tool edits
  let pressed = false;
  const released = () => {
    if (!pressed || drag) return;
    pressed = false;
    render();
  };
  root.addEventListener("pointerdown", (event) => {
    if (event.target.matches('textarea, input[type="text"]')) return;
    pressed = true;
    // In case it's let go of outside the page
    setTimeout(released, 2000);
  });
  for (const type of ["pointerup", "pointercancel"]) window.addEventListener(type, () => setTimeout(released), true);

  const calm = matchMedia("(prefers-reduced-motion: reduce)");
  const animate = (frames, duration) => {
    if (!calm.matches && !document.hidden) root.animate(frames, { duration, easing: "cubic-bezier(.2, 0, 0, 1)" });
  };

  // Dragged by its bar, to the corner nearest where it's let go
  let drag = null;
  bar.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || event.target.closest(".ligma-task-button, .ligma-ai-tool")) return;
    drag = { id: event.pointerId, x: event.clientX, y: event.clientY, moved: false };
  });
  window.addEventListener(
    "pointermove",
    (event) => {
      if (event.pointerId !== drag?.id) return;
      const [x, y] = [event.clientX - drag.x, event.clientY - drag.y];
      if (!drag.moved && Math.hypot(x, y) < 4) return;
      if (!drag.moved) bar.setPointerCapture?.(drag.id);
      drag.moved = true;
      root.setAttribute("data-dragging", "");
      root.style.transform = `translate(${x}px, ${y}px)`;
      event.stopPropagation();
    },
    true,
  );
  const drop = (event) => {
    if (event.pointerId !== drag?.id) return;
    const { moved } = drag;
    drag = null;
    if (!moved) return;
    const box = root.getBoundingClientRect();
    root.style.transform = "";
    root.removeAttribute("data-dragging");
    const edges = canvasEdges();
    if (!edges) return;
    const row = box.top + 20 < (edges.top + edges.bottom) / 2 || (root.hasAttribute("data-open") && box.top + box.height / 2 < (edges.top + edges.bottom) / 2) ? "top" : "bottom";
    const column = box.left + box.width / 2 < (edges.left + edges.right) / 2 ? "left" : "right";
    move(`${row} ${column}`, box);
    // Not a click on what was dragged
    const swallow = (click) => root.contains(click.target) && (click.stopPropagation(), click.preventDefault());
    window.addEventListener("click", swallow, true);
    setTimeout(() => window.removeEventListener("click", swallow, true));
  };
  for (const type of ["pointerup", "pointercancel"]) window.addEventListener(type, drop, true);

  const move = (corner, from = root.getBoundingClientRect()) => {
    keep({ corner });
    settle();
    const to = root.getBoundingClientRect();
    animate([{ transform: `translate(${from.left - to.left}px, ${from.top - to.top}px)` }, { transform: "none" }], 220);
  };

  // What's of the canvas between Figma's panels and toolbars, which differ
  // by editor and as the user hides them, so by looking at what's on top
  // rather than by their names. Anything smaller than most of the window is
  // over the canvas
  const free = (x, y) => {
    for (const found of document.elementsFromPoint(x, y)) {
      if (root.contains(found) || found.closest("[data-ligma-ai-canvas]")) continue;
      if (found.tagName === "CANVAS") return true;
      const { width, height } = found.getBoundingClientRect();
      // The edges panels are resized by
      if (Math.min(width, height) < GAP) continue;
      return width > innerWidth * 0.6 && height > innerHeight * 0.6;
    }
    return false;
  };
  const STEP = 8;
  // The first free place from `from` to `to`, to the pixel
  const walk = (from, to, isFree) => {
    const way = Math.sign(to - from);
    const pixel = (gone) => (way > 0 ? from + gone : from - gone - 1);
    for (let gone = 0; gone < Math.abs(to - from); gone += STEP) {
      if (!isFree(pixel(gone))) continue;
      while (gone > 0 && isFree(pixel(gone - 1))) gone--;
      return from + way * gone;
    }
    return from;
  };
  const canvasEdges = () => {
    if (!document.querySelector("canvas")) return null;
    const parts = [0.3, 0.4, 0.5, 0.6, 0.7];
    const middle = innerWidth / 2;
    const left = walk(0, middle, (x) => parts.some((part) => free(x, innerHeight * part)));
    const right = walk(innerWidth, middle, (x) => parts.some((part) => free(x, innerHeight * part)));
    const inside = [0.05, 0.25, 0.5, 0.75, 0.95].map((part) => left + (right - left) * part);
    const half = innerHeight / 2;
    return { left, right, top: walk(0, half, (y) => inside.some((x) => free(x, y))), bottom: walk(innerHeight, half, (y) => inside.some((x) => free(x, y))) };
  };

  // Puts it in its corner, past what's there. Only as the canvas's edges
  // move, so it doesn't make way for each comment that passes under it
  let settledFor = "";
  const settle = () => {
    settledFor = "";
    place();
  };
  const place = () => {
    if (!root.isConnected || drag?.moved) return;
    const edges = canvasEdges();
    if (!edges) return;
    const at = JSON.stringify([edges, kept.corner, innerWidth, innerHeight]);
    if (at === settledFor) return;
    settledFor = at;
    const [row, column] = kept.corner.split(" ");
    const width = Math.min(WIDEST, edges.right - edges.left - 2 * GAP);
    const start = column === "left" ? edges.left + GAP : edges.right - GAP - width;
    const across = Array.from({ length: 13 }, (_, n) => start + (width * n) / 12);
    const half = (edges.top + edges.bottom) / 2;
    const top = row === "top";
    // The whole bar has to fit there, not one line of it
    const deep = [0, 0.25, 0.5, 0.75, 1].map((part) => part * (40 + GAP - 1) * (top ? 1 : -1));
    const y = walk(top ? edges.top : edges.bottom, half, (y) => deep.every((more) => across.every((x) => free(x, y + more))));
    Object.assign(root.style, {
      left: column === "left" ? `${edges.left + GAP}px` : "",
      right: column === "right" ? `${innerWidth - edges.right + GAP}px` : "",
      top: top ? `${y + GAP}px` : "",
      bottom: top ? "" : `${innerHeight - y + GAP}px`,
      maxHeight: `${Math.max(160, Math.min(520, top ? edges.bottom - y - 2 * GAP : y - edges.top - 2 * GAP))}px`,
      transformOrigin: kept.corner,
    });
  };
  window.addEventListener("resize", () => place());
  if (canvas()) Object.assign(canvas(), { onfollow: () => render(), edges: canvasEdges });

  const render = () => {
    if (pressed) return;
    load();
    if (!shows()) {
      root.remove();
      return;
    }
    if (!style.isConnected) (document.head ?? document.documentElement).append(style);
    const focused = root.contains(document.activeElement) ? document.activeElement : null;
    const card = focused?.closest("[data-task]")?.dataset.task;
    const { selectionStart, selectionEnd } = focused?.matches('textarea, input[type="text"]') ? focused : {};
    const open = isOpen();
    const was = root.isConnected ? root.hasAttribute("data-open") : null;
    root.toggleAttribute("data-open", open);
    bar.replaceChildren(...drawBar(open));
    const scrolled = body.scrollTop;
    root.querySelector(".ligma-task-foot")?.remove();
    if (open) {
      const cards = state.cards.map((one) => {
        const made = element("div", "ligma-task");
        made.dataset.task = one.task;
        made.append(...VIEWS[one.phase](one));
        if (one.settling || sent.has(keyOf(one))) for (const control of made.querySelectorAll(".ligma-task-button, input")) control.disabled = true;
        return made;
      });
      const guide = guideCard();
      const rest = isBrief() ? [] : [elsewhere(), activity()].filter(Boolean);
      if (!cards.length && !guide && !rest.length) rest.push(element("p", "ligma-ai-empty ligma-task-quiet", "What AI tools do in this file shows here"));
      if (guide?.parentElement === body) {
        for (const child of [...body.children]) if (child !== guide) child.remove();
        guide.before(...cards);
        guide.after(...rest);
      } else {
        body.replaceChildren(...cards, ...[guide].filter(Boolean), ...rest);
      }
      body.scrollTop = scrolled;
      const end = isBrief() ? null : foot();
      if (end) body.after(end);
    } else {
      body.replaceChildren();
    }
    if (focused && !focused.isConnected) {
      const place = card ? [...body.children].find((one) => one.dataset.task === card) : root;
      const same = [...(place?.querySelectorAll("[data-focus]") ?? [])].find((one) => one.dataset.focus === focused.dataset.focus);
      same?.focus();
      if (selectionStart !== undefined) same?.setSelectionRange?.(selectionStart, selectionEnd);
    }
    if (!root.isConnected) {
      document.body.append(root);
      settle();
    }
    if (was !== open) animate([{ opacity: 0, transform: open ? "scale(.97)" : "none" }, { opacity: 1, transform: "none" }], 160);
  };
  // Times like "2m" move on, and it goes a while after the last call
  setInterval(() => root.isConnected && !document.hidden && render(), 10000);

  // --- The outlines ---

  let svg = null;
  let nodes = [];
  let looking = 0;
  const asked = () => [...new Set(state.cards.filter((card) => card.phase === "asking").flatMap((card) => [...card.ask.areas, ...card.ask.deletes]).filter((area) => !["PAGE", "PAGES", "DESIGN_SYSTEM"].includes(area.type)).map((area) => area.id))].slice(0, 50);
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

  let shownFor = null;
  window.__ligmaMcpTasks = (next) => {
    // The tab may have gone to another file since
    if (fileKey() !== next.key) next = { ...NOTHING, key: next.key };
    const json = JSON.stringify(next);
    if (json === shown) {
      // Figma's page may have dropped it, and its panels may have moved
      if (!root.isConnected) render();
      else place();
      return;
    }
    shown = json;
    // Another file in this tab, or the user's answer is in
    if (next.key !== state.key || !next.guide) editor = null;
    if (next.key !== state.key) called = false;
    const saved = next.guide?.saves !== state.guide?.saves;
    if (answering && (saved || (next.guide?.error ?? null) !== (state.guide?.error ?? null))) {
      clearTimeout(answering);
      answering = 0;
      if (saved) editor = null;
    }
    state = next;
    const live = new Set(next.cards.map(keyOf));
    for (const key of sent) if (!live.has(key)) sent.delete(key);
    // From the tab's menu, once for each time
    if (next.open && next.open !== shownFor) {
      shownFor = next.open;
      called = true;
    }
    canvas()?.tasks({ cards: next.cards, canvas: Boolean(next.on && next.canvas), follow: next.follow === true });
    render();
    place();
    outline();
  };
})();
