// Settings > Keyboard: Figma's shortcuts for the editor picked, as Ligma
// read them from a file open in it, and Ligma's own (`get_keyboard` in
// src-tauri/src/keyboard.rs). A change goes in `keyboardShortcuts`, the
// shortcuts that run an action in place of its own, and applies at once.
// Loaded after settings.html's own script, whose `settings`, `save`,
// `invoke`, `node`, `$` and `macos` it uses
(() => {
  const panel = $("keyboard-panel");
  const list = $("kb-list");
  const filter = $("kb-filter");
  const editorButton = $("kb-editor");
  const windows = navigator.userAgent.includes("Windows");

  // Figma's own grouping, from its shortcuts panel. Actions it doesn't
  // group go under Other
  const CATEGORIES = [["Essential",["toggle-ui","create-slide","component-insert","toggle-dropper","toggle-grid-focus-view","toggle-menu"]],["Tools",["set-tool-default","set-tool-sites-responsive-set","set-tool-default-figjam","set-tool-frame","set-tool-pen","set-tool-sticky","set-tool-connector-straight","set-tool-connector-elbowed","set-tool-brush","set-tool-pencil","set-tool-hand","set-tool-scale","set-tool-type","set-tool-table","set-tool-section","set-tool-rectangle","set-tool-shape-whiteboard-square","set-tool-ellipse","set-tool-shape-whiteboard-ellipse","set-tool-line","toggle-publish","place","set-tool-arrow","set-tool-comments","set-tool-annotate","set-tool-measure","start-chat","stamp-or-reaction-wheel","set-tool-code-block","browse-all-resources-modal","set-tool-slice"]],["View",["enter-slides-design-mode","enter-slides-mode","toggle-buzz-tool-mode","toggle-animate-info","toggle-multiplayer-cursors","pan","zoom-in","zoom-out","zoom-reset","toggle-rulers","toggle-outlines","toggle-pixel-preview","toggle-shown-layout-grids","toggle-grid","zoom-to-fit","zoom-to-selection","toggle-layers","toggle-library","show-design-panel","show-prototype-panel"]],["Zoom",["next-artboard","previous-artboard","page-previous","page-next","previous-artboard-same-zoom","next-artboard-same-zoom"]],["Selection",["select-all","select-inverse","deselect-all","deep-select","select-child","select-parent","select-next-sibling","select-previous-sibling","select-matching","group-selection","ungroup-selection","frame-selection","toggle-shown-for-selected-nodes","toggle-locked-for-selected-nodes"]],["Edit",["copy","cut","paste","paste-to-replace","paste-over-selection","export-selection-or-current-page","bring-forward","send-backward","bring-to-front","send-to-back","undo","redo","duplicate","duplicate-in-place","rename-selection","export-selected-exportables","canvas-search","copy-as-png","copy-properties","paste-properties"]],["Text",["bold-and-italic","text-toggle-underline","text-edit-hyperlink","text-toggle-strikethrough","bulleted-and-numbered-list","text-align-left","text-align-center","text-align-right","text-align-justified","text-style-normal","text-style-h3","text-style-h2","text-style-h1","text-style-title","figspec-reference-heading-1","figspec-reference-heading-2","figspec-reference-heading-3","figspec-reference-heading-4","figspec-reference-heading-5","figspec-reference-heading-6","figspec-reference-paragraph","text-font-size-adjust","text-bold-adjust","text-letter-spacing-adjust","text-line-height-adjust","text-indent-and-dedent-list","figspec-reference-inline-code","figspec-reference-code-block","figspec-reference-blockquote","figspec-reference-todo","figspec-reference-divider","figspec-reference-indent","figspec-reference-outdent","figspec-reference-move-up","figspec-reference-move-down","figspec-reference-comment"]],["Shape",["set-tool-paint-bucket","bend-tool","remove-fill","remove-stroke","swap-fill-and-stroke","outline-stroke","flatten-selection","join-selection","smooth-join-selection","delete-and-heal-selection"]],["Transform",["flip-horizontal","flip-vertical","mask-selection","request-edit-mode","set-opacity-00","set-opacity-1","set-opacity-5","set-opacity-0"]],["Arrange",["align-left-right","align-top-bottom","align-centers","distribute-spacing","tidy-up","stack-selection","unstack-selection","run-multi-stack-auto-layout"]],["Components",["create-symbol","detach-instance","convert-to-slot","swap-instance"]],["Timeline",["motion-toggle-playback","motion-toggle-auto-keyframe","motion-zoom-to-selection","motion-snap-scrubbing","motion-jump-between-keyframes","motion-move-playhead","motion-move-playhead-big","motion-move-playhead-beginning","motion-move-playhead-end","motion-set-working-area-start","motion-set-working-area-end","motion-timeline-bypass-grid-and-snapping","motion-timeline-nudge","motion-timeline-nudge-big","motion-timeline-resize","motion-timeline-resize-big"]],["Accessibility",["select-next-node","select-previous-node"]],["Advanced",["quick-create-immutable-frame","edit-text","stamp-on-node","straight-connector"]],["Cursor",["measure-to-selection","deep-select-rectangle","center-resize-drag","resize-proportionally","ignore-constraints"]]];
  const CATEGORY = new Map();
  for (const [name, actions] of CATEGORIES) for (const action of actions) if (!CATEGORY.has(action)) CATEGORY.set(action, name);
  // Where the actions the panel leaves out go, by their names, so kin like
  // the opacity ones keep together
  const FAMILIES = [
    [/^set-opacity-/, "Transform"], [/^set-tool-/, "Tools"], [/^(text-|toggle-bold|move-text-|extend-text-)/, "Text"],
    [/^(align-|distribute-|tidy-)/, "Arrange"], [/^live-boolean-/, "Shape"], [/^zoom-/, "View"], [/^(select-|deselect-)/, "Selection"],
    [/^motion-/, "Timeline"], [/-while-resizing$/, "Cursor"], [/^(delete-selection|canvas-search-)/, "Edit"], [/^crop-image$/, "Transform"], [/^(next|previous)-artboard|^page-(next|previous)/, "Zoom"],
  ];
  const sectionOf = (name) => CATEGORY.get(name) ?? FAMILIES.find(([pattern]) => pattern.test(name))?.[1] ?? "Other";
  const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
  const EDITORS = [["design", "Design"], ["figjam", "FigJam"], ["slides", "Slides"], ["sites", "Sites"], ["buzz", "Buzz"], ["make", "Make"], ["dev", "Dev Mode"]];
  // Figma's actions for its own debugging, which it lists with the rest
  const INTERNAL = /debug|perf-hud|fake-mp|time-sliced|^toggle-recording-interactions$/;
  const LIGMA = "ligma:";
  const MODIFIERS = [["Control", "ctrlKey"], ["Alt", "altKey"], ["Shift", "shiftKey"], ["Meta", "metaKey"]];
  const MODIFIER_CODE = /^(Control|Alt|Shift|Meta|OS)(Left|Right)?$|^(CapsLock|Fn|FnLock|NumLock|ScrollLock|ContextMenu)$/;

  // Keys the system keeps, so a shortcut on them would never run
  const RESERVED = macos
    ? {
        "Meta+KeyQ": "quits Ligma", "Meta+KeyH": "hides Ligma", "Alt+Meta+KeyH": "hides other apps", "Meta+KeyM": "minimizes the window",
        "Meta+KeyX": "is Cut in the Edit menu", "Meta+KeyC": "is Copy in the Edit menu", "Meta+KeyV": "is Paste in the Edit menu",
        "Control+Meta+KeyF": "makes the window full screen", "Meta+Tab": "switches apps", "Meta+Space": "opens Spotlight",
        "Shift+Meta+Digit3": "takes a screenshot", "Shift+Meta+Digit4": "takes a screenshot", "Shift+Meta+Digit5": "takes a screenshot",
        "Control+Meta+KeyQ": "locks the screen", "Meta+Backquote": "switches windows",
      }
    : { "Alt+F4": "closes the window", "Alt+Tab": "switches windows", "Control+Alt+Delete": "belongs to the system" };

  // A key press as Ligma keeps shortcuts (see keyboard.rs): modifiers, then
  // the key. Letters are the ones the layout types, as on the menu bar
  const codeOf = (event) => (/^[a-z]$/i.test(event.key) ? `Key${event.key.toUpperCase()}` : event.code);
  const comboOf = (event) => [...MODIFIERS.filter(([, key]) => event[key]).map(([name]) => name), codeOf(event)].join("+");
  const split = (combo) => {
    const parts = combo.split("+");
    const code = parts.pop();
    return { mods: parts, code };
  };

  const KEY_NAMES = {
    Minus: "-", Equal: "=", BracketLeft: "[", BracketRight: "]", Backslash: "\\", Semicolon: ";", Quote: "'", Comma: ",",
    Period: ".", Slash: "/", Backquote: "`", IntlBackslash: "§", Space: "Space", Tab: macos ? "⇥" : "Tab",
    Enter: macos ? "↩" : "Enter", NumpadEnter: macos ? "⌤" : "Enter", Escape: macos ? "⎋" : "Esc", Backspace: macos ? "⌫" : "Backspace",
    Delete: macos ? "⌦" : "Delete", ArrowLeft: "←", ArrowRight: "→", ArrowUp: "↑", ArrowDown: "↓", PageUp: "Page Up",
    PageDown: "Page Down", Home: "Home", End: "End", Insert: "Insert", NumpadAdd: "Num +", NumpadSubtract: "Num -",
    NumpadMultiply: "Num *", NumpadDivide: "Num /", NumpadDecimal: "Num .", PrintScreen: "Print Screen", Pause: "Pause",
  };
  // What a key is called: as Figma shows it where it said, else its letter
  // or symbol on a US keyboard, or where the browser knows, the layout's
  let layout = null;
  navigator.keyboard?.getLayoutMap?.().then((map) => (layout = map)).catch(() => {});
  const keyName = (code) => {
    if (/^Key[A-Z]$/.test(code)) return code.slice(3);
    const figma = catalog()?.keys?.[code];
    if (/^(Minus|Equal|Bracket|Backslash|Semicolon|Quote|Comma|Period|Slash|Backquote|IntlBackslash|Digit)/.test(code)) {
      const typed = layout?.get(code);
      if (typed) return typed.toUpperCase();
    }
    if (/^Digit\d$/.test(code)) return code.slice(5);
    if (/^Numpad\d$/.test(code)) return `Num ${code.slice(6)}`;
    if (figma && figma !== "None" && !macos) return figma;
    return KEY_NAMES[code] ?? figma ?? code;
  };
  const MOD_SYMBOLS = { Control: "⌃", Alt: "⌥", Shift: "⇧", Meta: "⌘" };
  const MOD_NAMES = { Control: "Ctrl", Alt: "Alt", Shift: "Shift", Meta: windows ? "Win" : "Super" };
  // A shortcut as the platform writes one: ⇧⌘K, or Ctrl+Shift+K
  const format = (combo) => {
    const { mods, code } = split(combo);
    if (macos) return mods.map((mod) => MOD_SYMBOLS[mod]).join("") + keyName(code);
    return [...mods.map((mod) => MOD_NAMES[mod]), keyName(code)].join("+");
  };
  // One of the keys Figma keeps for itself (`HELD` in keyboard.rs): a
  // shortcut, a modifier alone, one with the pointer, or keys in turn
  const POINTER = { Drag: "Drag", Click: "Click", DoubleClick: "Double-click" };
  const formatHeld = (keys) =>
    keys
      .split(" ")
      .map((combo) => {
        const { mods, code } = split(combo);
        if (code in POINTER) return macos ? `${mods.map((mod) => MOD_SYMBOLS[mod]).join("")} ${POINTER[code]}`.trim() : [...mods.map((mod) => MOD_NAMES[mod]), POINTER[code]].join("+");
        if (code in MOD_SYMBOLS && !mods.length) return macos ? MOD_SYMBOLS[code] : MOD_NAMES[code];
        return format(combo);
      })
      .join(" ");
  // A held action's keys that are shortcuts of their own, not with the
  // pointer, a modifier alone or keys in turn. Figma still runs its own on
  // them whatever else does (`builtIn` in keyboard.rs)
  const builtInKeys = (action) =>
    (action.held ?? []).filter((keys) => {
      const { code } = split(keys);
      return !keys.includes(" ") && !(code in POINTER) && !(code in MOD_SYMBOLS);
    });
  const heldText = (event) => {
    const held = MODIFIERS.filter(([, key]) => event[key]).map(([name]) => name);
    if (macos) return held.map((mod) => MOD_SYMBOLS[mod]).join("");
    return held.map((mod) => `${MOD_NAMES[mod]}+`).join("");
  };

  // From `get_keyboard`: { platform, ligma, editors, open }
  let data = null;
  let editor = null;
  try {
    editor = localStorage.getItem("keyboardEditor");
  } catch {}
  let changedOnly = false;
  let byKeys = null;
  let moreOpen = false;
  // The row taking keys now: { key, index } (index null to add one)
  let recording = null;
  // What's waiting on an answer under a row: { key, kind, text, combo, index, others }
  let note = null;

  const catalog = () => data?.editors?.[editor] ?? null;
  const overrides = () => settings?.keyboardShortcuts ?? {};
  const ligmaAction = (key) => data?.ligma.find((action) => LIGMA + action.id === key);
  // An action from any editor's list, for one changed in an editor not
  // picked now
  const figmaAction = (key) => {
    const own = catalog()?.actions.find((action) => action.name === key);
    if (own) return own;
    for (const each of Object.values(data?.editors ?? {})) {
      const found = each.actions.find((action) => action.name === key);
      if (found) return found;
    }
    return null;
  };
  const defaults = (key) => (key.startsWith(LIGMA) ? ligmaAction(key)?.defaults : figmaAction(key)?.defaults) ?? [];
  const bindings = (key) => overrides()[key] ?? defaults(key);
  const changed = (key) => key in overrides() && JSON.stringify(overrides()[key]) !== JSON.stringify(defaults(key));
  const humanize = (name) => name.replace(/^set-tool-/, "").replace(/-/g, " ").replace(/^./, (c) => c.toUpperCase());
  const moreLabel = (key) => catalog()?.more.find((action) => action.name === key)?.label ?? catalog()?.held?.find((action) => action.name === key)?.label;
  const labelOf = (key) => ligmaAction(key)?.label ?? figmaAction(key)?.label ?? moreLabel(key) ?? humanize(key);

  // What Ligma's own do
  const LIGMA_INFO = {
    "new-tab": "Opens a new tab on Home, or Figma's files",
    "close-tab": "Closes the tab you're on, or settings when they have focus",
    "close-other-tabs": "Closes every tab in the window but the one you're on",
    "next-tab": "Shows the tab to the right, round to the first after the last",
    "previous-tab": "Shows the tab to the left, round to the last before the first",
    home: "Shows the Home tab",
    "last-tab": "Shows the window's last tab",
    "reload-tab": "Loads the tab you're on again",
    "pin-tab": "Pins the tab you're on to the left, or unpins it",
    "copy-link": "Copies the link to the tab's file",
    "open-in-browser": "Opens the tab's file in your web browser",
    "move-to-new-window": "Moves the tab you're on to a window of its own",
    settings: "Opens Ligma's settings",
  };
  // What Figma knows of an action (`describe` in keyboard.rs): where it is
  // in its menus, what else Actions search finds it by, and whether it
  // needs edit access
  const infoOf = (key) => {
    const own = catalog()?.info?.[key];
    if (own) return own;
    for (const each of Object.values(data?.editors ?? {})) if (each.info?.[key]) return each.info[key];
    return null;
  };
  // As "In the Object menu, under Boolean groups"
  const whereIs = (menu) => {
    if (!menu?.length) return null;
    const [top, ...under] = menu;
    return under.length ? `In the ${top} menu, under ${under.join(", then ")}` : `In the ${top} menu`;
  };
  // As "Also called keep overlap or pathfinder intersect"
  const calledAlso = (words) => {
    if (!words?.length) return null;
    const list = words.length > 1 ? `${words.slice(0, -1).join(", ")} or ${words.at(-1)}` : words[0];
    return `Also called ${list}`;
  };
  // What `key` is, or null where neither Ligma nor Figma says: for its row,
  // one plain sentence, what else Figma calls it where it does, as that
  // says what it does, else where it is. `full` has everything, for the
  // tooltip and a clash
  const detail = (key, { full = false } = {}) => {
    if (key.startsWith(LIGMA)) {
      const id = key.slice(LIGMA.length);
      return LIGMA_INFO[id] ?? (/^tab-\d$/.test(id) ? `Shows the window's tab ${id.slice(4)}, if it has one` : null);
    }
    const info = infoOf(key);
    if (!full) return calledAlso(info?.also?.slice(0, 2)) ?? whereIs(info?.menu);
    const sentences = [whereIs(info?.menu), calledAlso(info?.also), info?.edit ? "Only in files you can edit" : null].filter(Boolean);
    return sentences.length > 1 ? `${sentences.join(". ")}.` : sentences[0] ?? null;
  };

  // Every action in play, Ligma's first, each with its section
  const actions = () => {
    const out = (data?.ligma ?? []).map((action) => ({ key: LIGMA + action.id, label: action.label, section: "Ligma" }));
    const current = catalog();
    if (!current) return out;
    const listed = new Set();
    for (const action of current.actions) {
      if (INTERNAL.test(action.name)) continue;
      listed.add(action.name);
      out.push({ key: action.name, label: action.label ?? humanize(action.name), section: sectionOf(action.name), fixed: !action.defaults.length && action.texts.length ? action.texts : null });
    }
    // On keys Figma keeps for itself, shown as they are. Those it can run
    // as actions take shortcuts too
    for (const action of current.held ?? []) {
      if (listed.has(action.name)) continue;
      listed.add(action.name);
      out.push({ key: action.name, label: action.label, section: sectionOf(action.name), held: action.keys, when: action.when, runnable: action.runnable });
    }
    for (const action of current.more) {
      if (listed.has(action.name)) continue;
      listed.add(action.name);
      // Changed ones show with their category, the rest under More actions
      const section = action.name in overrides() ? sectionOf(action.name) : "More actions";
      out.push({ key: action.name, label: action.label, section });
    }
    return out;
  };

  // Who else has `combo` now: actions in this editor and Ligma's. While the
  // list is drawn, from every action's keys read once
  let users = null;
  const usersIndex = (all) => {
    const index = new Map();
    for (const action of all) {
      for (const combo of new Set([...bindings(action.key), ...builtInKeys(action)])) index.set(combo, [...(index.get(combo) ?? []), action]);
    }
    return index;
  };
  const usersOf = (combo, except) => ((users ?? usersIndex(actions())).get(combo) ?? []).filter((action) => action.key !== except);

  function setBindings(key, next) {
    const all = { ...overrides() };
    if (JSON.stringify(next) === JSON.stringify(defaults(key))) delete all[key];
    else all[key] = next;
    save(undefined, { keyboardShortcuts: all });
  }

  // Puts `combo` on `key`, in place of its shortcut at `index` or after the
  // others, and takes it off `others`
  function apply(key, index, combo, others = []) {
    const all = { ...overrides() };
    const put = (k, list) => {
      if (JSON.stringify(list) === JSON.stringify(defaults(k))) delete all[k];
      else all[k] = list;
    };
    for (const other of others) put(other.key, bindings(other.key).filter((each) => each !== combo));
    const list = [...bindings(key)];
    if (index == null) {
      if (!list.includes(combo)) list.push(combo);
    } else {
      list.splice(index, 1, combo);
    }
    put(key, list.filter((each, at) => list.indexOf(each) === at));
    save(undefined, { keyboardShortcuts: all });
  }

  // Recording: keys go here first, past Settings' own shortcuts, and
  // Ligma's own stop until it ends (`set_keyboard_recording`)
  let held = "";
  // The modifiers held so far, in the key being recorded
  const showHeld = (event) => {
    held = heldText(event);
    for (const live of panel.querySelectorAll(".kb-recorder .kb-held, #kb-keys-chip.listening")) live.textContent = held || "Press keys";
  };
  function startRecording(key, index = null) {
    if (!recording) invoke("set_keyboard_recording", { on: true });
    recording = { key, index };
    held = "";
    note = null;
    render({ focus: "recorder" });
  }
  function stopRecording(redraw = true) {
    if (!recording) return;
    recording = null;
    invoke("set_keyboard_recording", { on: false });
    if (redraw) render({ focus: "row" });
  }
  const ligmaNeeds = macos ? "⌃, ⌥ or ⌘, or a function key" : "Ctrl, Alt or a function key";
  function recorded(event) {
    const combo = comboOf(event);
    const { key, index } = recording;
    stopRecording(false);
    const reserved = RESERVED[combo] ?? (windows && event.metaKey ? "belongs to Windows" : null);
    if (reserved) {
      note = { key, kind: "error", text: `${format(combo)} ${reserved}, so it can't run anything else` };
      return render({ focus: "row" });
    }
    if (key.startsWith(LIGMA) && !/(^|\+)(Control|Alt|Meta)\+/.test(combo) && !/^(Shift\+)?F\d+$/.test(combo)) {
      note = { key, kind: "error", text: `Ligma's shortcuts need ${ligmaNeeds}, so they don't take keys that type` };
      return render({ focus: "row" });
    }
    if (index != null && bindings(key)[index] === combo) return render({ focus: "row" });
    const others = usersOf(combo, key);
    if (others.length) {
      note = { key, kind: "conflict", combo, index, others };
      return render({ focus: "replace" });
    }
    apply(key, index, combo);
    render({ focus: "row" });
  }
  addEventListener(
    "keydown",
    (event) => {
      if (!recording && !byKeys?.listening) {
        if (note && event.key === "Escape" && panel.contains(document.activeElement)) {
          event.preventDefault();
          event.stopImmediatePropagation();
          note = null;
          render({ focus: "row" });
        }
        return;
      }
      event.preventDefault();
      event.stopImmediatePropagation();
      if (event.repeat || event.isComposing || event.getModifierState?.("AltGraph")) return;
      const plain = !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey;
      if (MODIFIER_CODE.test(event.code) || !event.code) return showHeld(event);
      if (byKeys?.listening) {
        invoke("set_keyboard_recording", { on: false });
        byKeys = event.key === "Escape" && plain ? null : { combo: comboOf(event) };
        return render({ focus: "keys" });
      }
      if (event.key === "Escape" && plain) return stopRecording();
      recorded(event);
    },
    true,
  );
  addEventListener(
    "keyup",
    (event) => {
      if (recording || byKeys?.listening) showHeld(event);
    },
    true,
  );
  // Clicking elsewhere, or leaving the window, ends recording. A click on
  // another shortcut starts recording that one instead
  const stopListening = () => {
    if (!byKeys?.listening) return false;
    byKeys = null;
    invoke("set_keyboard_recording", { on: false });
    return true;
  };
  addEventListener(
    "click",
    (event) => {
      let stopped = false;
      if (recording && !event.target.closest(".kb-recorder")) {
        stopRecording(false);
        stopped = true;
      }
      if (!event.target.closest("#kb-by-keys") && stopListening()) stopped = true;
      if (stopped) setTimeout(() => !recording && render(), 0);
    },
    true,
  );
  addEventListener("blur", () => {
    const listened = stopListening();
    if (recording) stopRecording();
    else if (listened) render();
  });

  const ICONS = {
    plus: '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"><path d="M8 4v8M4 8h8"/></svg>',
    reset: '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7.5A4.5 4.5 0 1 1 5.3 11"/><path d="M3.5 4.5v3h3"/></svg>',
    remove: '<svg width="8" height="8" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="m4 4 8 8M12 4l-8 8"/></svg>',
    chevron: '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"><path d="m6.5 4.5 3.5 3.5-3.5 3.5"/></svg>',
  };
  const button = (className, label, html, onClick) => {
    const el = node("button", { className, type: "button" }, html);
    el.setAttribute("aria-label", label);
    el.title = label;
    el.addEventListener("click", (event) => {
      event.stopPropagation();
      onClick(event);
    });
    return el;
  };

  // One action: its name, its shortcuts as keys to click and change, and
  // buttons to add one or go back to Figma's
  function row(action) {
    const { key } = action;
    const el = node("div", { className: "kb-row" });
    el.dataset.key = key;
    el.dataset.unit = "";
    const isChanged = changed(key);
    el.classList.toggle("changed", isChanged);
    const name = node("div", { className: "kb-name" });
    const title = node("div", { className: "kb-title" });
    title.append(node("span", { textContent: action.label }));
    if (isChanged) {
      const dot = node("span", { className: "kb-dot" });
      dot.title = "Changed";
      dot.setAttribute("aria-label", "Changed");
      title.append(dot);
    }
    name.append(title);
    const about = detail(key);
    if (about) {
      const line = node("div", { className: "kb-info hint", textContent: about });
      line.title = detail(key, { full: true });
      name.append(line);
    }
    const keys = node("div", { className: "kb-keys" });
    if (action.when) keys.append(node("span", { className: "kb-when", textContent: action.when }));
    for (const text of action.fixed ?? action.held?.map(formatHeld) ?? []) {
      const cap = node("span", { className: "keycap fixed", textContent: text });
      cap.title = "Figma's own, which can't be changed";
      keys.append(cap);
    }
    const editable = !action.fixed && action.runnable !== false;
    const list = editable ? bindings(key) : [];
    list.forEach((combo, index) => {
      if (recording?.key === key && recording.index === index) return keys.append(recorder());
      const cap = node("span", { className: "keycap" });
      const text = format(combo);
      const change = node("button", { className: "keycap-key", type: "button", textContent: text });
      const sharing = usersOf(combo, key).map((other) => other.label);
      cap.classList.toggle("shared", sharing.length > 0);
      change.title = sharing.length ? `Change. Also runs ${sharing.join(", ")}` : "Change";
      change.setAttribute("aria-label", sharing.length ? `${text}, also runs ${sharing.join(", ")}, change` : `${text}, change`);
      change.addEventListener("click", () => startRecording(key, index));
      cap.append(change, button("keycap-remove", `Remove ${text}`, ICONS.remove, () => {
        note = null;
        setBindings(key, list.filter((_, at) => at !== index));
      }));
      keys.append(cap);
    });
    if (recording?.key === key && recording.index == null) keys.append(recorder());
    // Adding and going back to Figma's, each in its own place on every row
    const tools = node("div", { className: "kb-tools" });
    tools.append(editable ? button("icon-button kb-add", "Add shortcut", ICONS.plus, () => startRecording(key)) : node("span"));
    if (isChanged) {
      const was = defaults(key).length ? defaults(key).map(format).join(", ") : "no shortcut";
      tools.append(button("icon-button kb-reset", `Reset to ${was}`, ICONS.reset, () => {
        note = null;
        setBindings(key, defaults(key));
      }));
    }
    el.append(name, keys, tools);
    const out = [el];
    if (note?.key === key) out.push(noteRow(note));
    return out;
  }

  function recorder() {
    const el = node("span", { className: "keycap kb-recorder", tabIndex: 0 });
    el.setAttribute("role", "status");
    el.setAttribute("aria-label", "Press the keys for the shortcut, or Esc to cancel");
    el.append(node("span", { className: "kb-held", textContent: held || "Press keys" }));
    return el;
  }

  function noteRow(note) {
    const el = node("div", { className: `kb-note ${note.kind}` });
    el.dataset.key = note.key;
    el.setAttribute("role", "alert");
    if (note.kind === "error") {
      el.append(node("span", { className: "kb-note-text", textContent: note.text }));
      el.append(button("button", "Dismiss", "OK", () => dismiss()));
      return el;
    }
    const names = note.others.map((other) => other.label);
    const list = names.length > 2 ? `${names.slice(0, -1).join(", ")} and ${names.at(-1)}` : names.join(" and ");
    const keys = format(note.combo);
    el.append(node("span", { className: "kb-note-text", textContent: `${keys} is already ${list}` }));
    // What each of them is, so it's clear what giving the keys up loses
    const clash = node("ul", { className: "kb-clash" });
    for (const other of note.others) {
      const item = node("li");
      const about = detail(other.key, { full: true });
      // The line above names one already
      if (note.others.length > 1) item.append(node("span", { className: "kb-clash-name", textContent: other.label }));
      else if (!about) continue;
      if (about) item.append(node("span", { className: "kb-info hint", textContent: about }));
      clash.append(item);
    }
    if (clash.children.length) el.append(clash);
    // Ligma's run before Figma sees the keys (see keyboard.rs), so the keys
    // can only be theirs. Figma's built-in keys can't be taken off what
    // they do, so those keep running
    const shareable = !note.key.startsWith(LIGMA) && note.others.every((other) => !other.key.startsWith(LIGMA));
    const fixed = note.others.filter((other) => builtInKeys(other).includes(note.combo));
    const movable = note.others.filter((other) => !fixed.includes(other));
    const join = (items) => (items.length > 2 ? `${items.slice(0, -1).join(", ")} and ${items.at(-1)}` : items.join(" and "));
    const movableList = join(movable.map((other) => other.label));
    const fixedText = fixed.length
      ? `Figma keeps ${keys} for ${join(fixed.map((other) => (other.when ? `${other.label} ${other.when}` : other.label)))}`
      : null;
    const count = note.others.length + 1;
    const replaceText = movable.length ? `Replace takes ${keys} off ${movableList}.` : null;
    const hint = shareable
      ? [fixedText ? `${fixedText}, which still runs too.` : null, `Keep Both runs ${count === 2 ? "both" : `all ${count}`} on ${keys}.`, replaceText]
      : [
          "Ligma's shortcuts take keys before Figma sees them, so they can't share them.",
          fixedText ? `${fixedText}, which stops while ${keys} is Ligma's.` : null,
          replaceText,
        ];
    el.append(node("span", { className: "hint", textContent: hint.filter(Boolean).join(" ") }));
    const buttons = node("span", { className: "buttons" });
    buttons.append(button("button", "Cancel", "Cancel", () => dismiss()));
    if (shareable) {
      buttons.append(button("button kb-keep", `Keep ${keys} on ${list} too`, "Keep Both", () => {
        const { key, index, combo } = note;
        dismiss(false);
        apply(key, index, combo);
      }));
    }
    // Nothing to take the keys off when only Figma's built-in ones have them
    if (!shareable || movable.length) {
      const replace = node("button", { className: "button primary kb-replace", type: "button", textContent: movable.length ? "Replace" : "Use Anyway" });
      replace.title = movable.length ? `Take ${keys} off ${movableList}` : `Put ${keys} on ${labelOf(note.key)}`;
      replace.addEventListener("click", () => {
        const { key, index, combo } = note;
        dismiss(false);
        apply(key, index, combo, movable);
      });
      buttons.append(replace);
    }
    el.append(buttons);
    return el;
  }
  function dismiss(redraw = true) {
    note = null;
    if (redraw) render({ focus: "row" });
  }

  const SECTION_ORDER = ["Ligma", ...CATEGORIES.map(([name]) => name), "Other", "More actions"];

  // The filter: words in the name, or with "by keys", a shortcut pressed
  const fold = (text) => text.toLowerCase().normalize("NFD").replace(/[̀-ͯ]/g, "");
  const matches = (action) => {
    if (byKeys?.combo) return bindings(action.key).includes(byKeys.combo) || !!action.held?.includes(byKeys.combo);
    const terms = fold(filter.value).split(/\s+/).filter(Boolean);
    if (!terms.length) return true;
    const own = (action.fixed ?? action.held?.map(formatHeld) ?? []).join(" ");
    const text = fold(`${action.label} ${action.key} ${action.section} ${bindings(action.key).map(format).join(" ")} ${own} ${action.when ?? ""} ${detail(action.key, { full: true }) ?? ""}`);
    return terms.every((term) => text.includes(term));
  };

  // The row to focus once the list is drawn again: the one being changed
  let lastKey = null;
  function render({ focus } = {}) {
    if (!data || !settings) return;
    // The editor picked last, else one open now, else any Ligma has read
    if (!editor || !data.editors[editor]) editor = data.open.find((id) => data.editors[id]) ?? EDITORS.find(([id]) => data.editors[id])?.[0] ?? editor;
    const active = document.activeElement;
    const activeKey = active?.closest?.("[data-key]")?.dataset.key;
    const focusKey = recording?.key ?? note?.key ?? activeKey ?? lastKey;
    if (recording || note) lastKey = recording?.key ?? note?.key;
    const filtering = !!filter.value.trim() || !!byKeys?.combo;
    const all = actions();
    users = usersIndex(all);
    const shown = all.filter((action) => matches(action) && (!changedOnly || changed(action.key)));
    const groups = new Map(SECTION_ORDER.map((name) => [name, []]));
    for (const action of shown) groups.get(action.section)?.push(action);
    // Figma's by name, numbers in order, as "10%" before "100%". Ligma's
    // keep their own order
    for (const [name, items] of groups) if (name !== "Ligma") items.sort((a, b) => collator.compare(a.label, b.label));
    const sections = [];
    for (const [name, items] of groups) {
      if (!items.length) continue;
      const section = node("section", { className: "kb-section" });
      if (name === "More actions") {
        const open = moreOpen || filtering || changedOnly;
        const head = node("button", { className: "kb-more", type: "button" }, ICONS.chevron);
        head.setAttribute("aria-expanded", open);
        head.append(node("span", { textContent: "More actions" }), node("span", { className: "count", textContent: items.length }));
        head.addEventListener("click", () => {
          moreOpen = !moreOpen;
          render();
        });
        section.append(head);
        if (!filtering && !changedOnly) section.append(node("div", { className: "section-hint hint", textContent: "Figma's actions with no shortcut of their own" }));
        if (open) for (const action of items) section.append(...row(action));
      } else {
        section.append(node("h2", { textContent: name === "Ligma" ? "Ligma" : name }));
        if (name === "Ligma") section.append(node("div", { className: "section-hint hint", textContent: "Ligma's own, for tabs and windows, wherever you are in it" }));
        for (const action of items) section.append(...row(action));
      }
      sections.push(section);
    }
    if (!sections.length) {
      const empty = node("div", { className: "kb-empty" });
      empty.append(node("div", { className: "title", textContent: byKeys?.combo ? `Nothing runs on ${format(byKeys.combo)}` : changedOnly && !filtering ? "No shortcuts changed yet" : `No shortcuts match “${filter.value.trim()}”` }));
      sections.push(empty);
    }
    if (!catalog()) sections.unshift(missing());
    list.replaceChildren(...sections);
    users = null;
    showBar();
    refreshSearch?.();
    // Focus follows what changed, so the keyboard can carry on from there
    if (focus === "keys") return $("kb-by-keys").focus();
    const at = focusKey && list.querySelector(`.kb-row[data-key="${CSS.escape(focusKey)}"]`);
    if (!focus || !at) return;
    const target = {
      recorder: () => at.querySelector(".kb-recorder"),
      replace: () => at.nextElementSibling?.querySelector(".kb-replace") ?? at.nextElementSibling?.querySelector(".kb-keep"),
      row: () => at.nextElementSibling?.matches(".kb-note") ? at.nextElementSibling.querySelector("button") : at.querySelector(".kb-add, .keycap-key"),
    }[focus]?.();
    target?.focus({ preventScroll: true });
    target?.scrollIntoView({ block: "nearest" });
  }

  // In place of Figma's actions, until a file has been open in the editor
  function missing() {
    const el = node("div", { className: "kb-missing" });
    const name = EDITORS.find(([id]) => id === editor)?.[1];
    el.append(
      node("div", { className: "title", textContent: name ? `Open a ${name} file to change its shortcuts` : "Open a Figma file to change its shortcuts" }),
      node("div", { className: "hint", textContent: "Ligma reads Figma's shortcuts from the file and keeps them here. Design, FigJam and Slides each have their own." }),
    );
    const again = node("button", { className: "button", type: "button", textContent: "Check Again" });
    again.addEventListener("click", load);
    el.append(again);
    return el;
  }

  // The bar above the list: the editor, the filter, how many are changed
  function showBar() {
    const known = EDITORS.filter(([id]) => data.editors[id]);
    const options = known.length ? known : [["", "No file yet"]];
    editorButton.dataset.options = JSON.stringify(options);
    editorButton.disabled = !known.length;
    editorButton.querySelector(".picker-label").textContent = options.find(([id]) => id === (editor ?? ""))?.[1] ?? options[0][1];
    const count = Object.keys(overrides()).filter((key) => changed(key)).length;
    $("kb-changed").checked = changedOnly;
    $("kb-changed-count").textContent = count || "";
    $("kb-reset-all").hidden = !count;
    const byKeysButton = $("kb-by-keys");
    byKeysButton.setAttribute("aria-pressed", !!byKeys);
    byKeysButton.classList.toggle("listening", !!byKeys?.listening);
    filter.parentElement.classList.toggle("keys", !!byKeys);
    $("kb-keys-chip").hidden = !byKeys;
    $("kb-keys-chip").classList.toggle("listening", !!byKeys?.listening);
    $("kb-keys-chip").textContent = byKeys?.listening ? held || "Press keys" : byKeys ? format(byKeys.combo) : "";
    filter.hidden = !!byKeys;
    $("kb-filter-clear").hidden = !filter.value && !byKeys;
    const current = catalog();
    const status = $("kb-status");
    if (!current) status.textContent = "";
    else {
      const editorName = EDITORS.find(([id]) => id === editor)?.[1] ?? "Figma";
      const live = data.open.includes(editor);
      status.textContent = live
        ? `${editorName}'s shortcuts, read from a file open now. A change applies in every editor with the action.`
        : `${editorName}'s shortcuts, read from the last ${editorName} file opened. A change applies in every editor with the action.`;
    }
  }

  // Picks another editor's list, from those Ligma has read
  editorButton.addEventListener("click", (event) => {
    event.stopPropagation();
    const options = JSON.parse(editorButton.dataset.options || "[]");
    if (options.length < 2) return;
    openMenu(editorButton, options, editor, (id) => {
      editor = id;
      try {
        localStorage.setItem("keyboardEditor", id);
      } catch {}
      note = null;
      render();
    });
  });
  // The settings page's dropdown menu, for a list it doesn't know until now
  function openMenu(anchor, options, value, pick) {
    document.querySelector(".kb-menu")?.remove();
    const menu = node("div", { className: "menu kb-menu", tabIndex: -1 });
    menu.setAttribute("role", "listbox");
    const check = '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true"><path d="m4.5 8.5 2.5 2.5 4.5-5.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/></svg>';
    const items = options.map(([id, text]) => {
      const option = node("div", {}, check);
      option.setAttribute("role", "option");
      option.setAttribute("aria-selected", id === value);
      option.append(text);
      option.addEventListener("click", () => {
        close();
        pick(id);
      });
      option.addEventListener("pointerenter", () => mark(option));
      return option;
    });
    menu.append(...items);
    const mark = (option) => items.forEach((each) => each.classList.toggle("on", each === option));
    const close = () => {
      menu.remove();
      anchor.setAttribute("aria-expanded", "false");
      removeEventListener("pointerdown", outside, true);
      anchor.focus();
    };
    const outside = (event) => !menu.contains(event.target) && close();
    menu.addEventListener("keydown", (event) => {
      const at = items.findIndex((item) => item.classList.contains("on"));
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        close();
      } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        mark(items[(at + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length]);
      } else if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        items[at]?.click();
      }
    });
    document.body.append(menu);
    const box = anchor.getBoundingClientRect();
    const selected = Math.max(0, options.findIndex(([id]) => id === value));
    menu.style.left = `${Math.max(8, box.left - 8)}px`;
    menu.style.top = `${Math.max(8, box.top - 8 - selected * 24)}px`;
    mark(items[selected]);
    anchor.setAttribute("aria-expanded", "true");
    addEventListener("pointerdown", outside, true);
    menu.focus();
  }

  filter.addEventListener("input", () => {
    note = null;
    render();
  });
  filter.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && filter.value) {
      event.preventDefault();
      event.stopPropagation();
      filter.value = "";
      render();
    }
  });
  $("kb-filter-clear").addEventListener("click", () => {
    filter.value = "";
    byKeys = null;
    render();
    filter.focus();
  });
  $("kb-by-keys").addEventListener("click", (event) => {
    event.stopPropagation();
    if (recording) stopRecording(false);
    held = "";
    const listen = !byKeys?.listening;
    byKeys = listen ? { listening: true } : null;
    invoke("set_keyboard_recording", { on: listen });
    render({ focus: "keys" });
  });
  $("kb-changed").addEventListener("change", (event) => {
    changedOnly = event.target.checked;
    render();
  });
  // Asks first, in place, as it takes back every change
  const resetAll = $("kb-reset-all");
  let confirmTimer = 0;
  resetAll.addEventListener("click", () => {
    if (!resetAll.classList.contains("confirm")) {
      resetAll.classList.add("confirm");
      resetAll.textContent = "Reset All Shortcuts?";
      clearTimeout(confirmTimer);
      confirmTimer = setTimeout(() => {
        resetAll.classList.remove("confirm");
        resetAll.textContent = "Reset All";
      }, 4000);
      return;
    }
    clearTimeout(confirmTimer);
    resetAll.classList.remove("confirm");
    resetAll.textContent = "Reset All";
    note = null;
    changedOnly = false;
    save(undefined, { keyboardShortcuts: {} });
  });

  // Figma's lists, read again as the page opens and the window comes back,
  // for files opened since
  let loading = null;
  async function load() {
    if (loading) return loading;
    loading = invoke("get_keyboard")
      .then((next) => {
        if (!next) return;
        data = next;
        render();
      })
      .catch((error) => console.warn("Couldn't read shortcuts:", error))
      .finally(() => (loading = null));
    return loading;
  }
  $("tab-keyboard").addEventListener("click", load);
  addEventListener("focus", () => {
    if (!panel.hidden) load();
  });
  load();

  // From settings.html's `show`, as settings change
  window.showKeyboard = () => {
    if (!recording) render();
  };
})();
