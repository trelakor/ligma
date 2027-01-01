//! Keyboard shortcuts (Settings > Keyboard): any of Figma's actions on
//! the keys you pick, and Ligma's own actions too
//!
//! Figma's: `PAGE_JS` takes a key press before Figma does. A changed
//! action's shortcut runs it as Figma runs its own shortcuts, and Figma's
//! shortcuts for it no longer do. Actions can share keys, and all of them
//! run. Figma's menus and tooltips show the changed shortcuts. Settings
//! lists each editor's actions as `PAGE_JS` reads them from a file open in
//! it, kept in `shortcuts.json` for when none is (see `get_keyboard`).
//! Changes apply at once, in open files too
//!
//! Ligma's: the menu bar has them on macOS (see `build_menu` in main.rs),
//! and on Windows and Linux every webview that can have focus looks them up
//! with `action_for` before its page sees the key (see webview2.rs and
//! electron.rs). A Figma tab that gets one anyway asks for it through
//! `SIGNAL_HOST`
//!
//! Shortcuts are kept as a `KeyboardEvent.code` after the modifiers held,
//! in the order Control, Alt, Shift, Meta, joined by "+": "Shift+Meta+KeyK".
//! Letters are the ones the layout types, as the menu bar matches them;
//! other keys are where they are on the keyboard

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tauri::{AppHandle, Manager, Url, Webview};

use crate::settings::Settings;

/// Runs in Figma tabs. `__LIGMA_KEYBOARD__` is `{ figma, ligma, boot, rev }`:
/// Figma's changed shortcuts by action, Ligma's actions by shortcut, when
/// Ligma started and how many times they've changed since. A page loaded
/// later in the same tab may find newer ones in `localStorage`; the higher
/// `rev` from the same launch wins
const PAGE_JS: &str = r##"(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window || window.__ligmaKeyboard) return;
  const KEY = "ligma-keyboard";
  let state = __LIGMA_KEYBOARD__;
  try {
    const stored = JSON.parse(localStorage.getItem(KEY));
    if (stored?.boot === state.boot && stored.rev > state.rev) state = stored;
  } catch {}

  const MODIFIERS = [
    ["Control", "ctrlKey", 2048],
    ["Alt", "altKey", 256],
    ["Shift", "shiftKey", 1024],
    ["Meta", "metaKey", 512],
  ];
  const RIGHT_ALT = 4096;
  const MODIFIER_CODES = /^(Control|Alt|Shift|Meta|OS)(Left|Right)?$|^(CapsLock|Fn|FnLock|NumLock|ScrollLock)$/;

  // A key press as Ligma stores shortcuts: its modifiers in this order, then
  // the key, joined by "+", as in "Shift+Meta+KeyK". The key is its `code`,
  // but for a letter the one the layout types, as the menu bar and Windows
  // have it (see keyboard.rs)
  const codeOf = (event) => (/^[a-z]$/i.test(event.key) ? `Key${event.key.toUpperCase()}` : event.code);
  const comboOf = (event) => [...MODIFIERS.filter(([, key]) => event[key]).map(([name]) => name), codeOf(event)].join("+");
  const parseCombo = (combo) => {
    const parts = combo.split("+");
    const code = parts.pop();
    const mods = new Set(parts);
    const event = { code };
    for (const [name, key] of MODIFIERS) event[key] = mods.has(name);
    return event;
  };

  // Figma's own modules, found by what their source contains (as seen on
  // 2026-12-20):
  // - table: the jotai atom of the shortcuts Figma shows in menus and
  //   tooltips, `(0,r.eU)(e=>e(l)??d)`, over the editor's own table
  // - event: what Figma makes of a key press, `{ key, modifierMask,
  //   originalText, displayName }`
  // - text: Figma's parser for its shortcut texts, as "Meta+Shift+K"
  // - runner: what the editor calls as one of its shortcuts is pressed
  // - trigger: runs an action by name, for actions the runner doesn't know
  // - registry: the actions there are, and whether each can run now
  // - labels: the actions' names in Figma's language
  // - store: Figma's jotai store
  // - mode: tells text editing on the canvas apart
  // - menu: makes the editor's menus, with the words Actions search also
  //   finds each item by
  const SIGNS = {
    table: (s) => s.includes("editorState().keyboardShortcuts") && s.includes("resyncAfterSubscribe"),
    event: (s) => s.includes('"MetaRight"===') && s.includes("stringKeyFromWebEventCode"),
    text: (s) => s.includes("getKeyboardShortcutFromText") && s.includes("getCustomDeletedKeyboardShortcuts"),
    runner: (s) => s.includes("triggerKeyboardShortcutAction(") && s.includes("reportUnregisteredTrigger"),
    trigger: (s) => s.includes('source:"cpp"') && s.includes(".reportUnregisteredTrigger(") && s.includes("triggerAction("),
    registry: (s) => s.includes("triggerAction called for unregistered action"),
    labels: (s) => s.includes("Fullscreen_strings missing for key"),
    store: (s) => s.includes("jotaiAtomStore="),
    mode: (s) => /editModeType\(\)===[\w$]+\.[\w$]+\.TEXT\b/.test(s),
    menu: (s) => s.includes("GetFullscreenMenuItems") && s.includes("searchSynonyms"),
  };
  // What changing shortcuts can't do without
  const ESSENTIAL = ["table", "event", "text", "trigger", "registry"];
  const found = {};
  const seen = new Set();
  let figmaRequire = null;
  let scanned = -Infinity;

  const quote = (name) => name.replace(/\$/g, "\\$");
  // What module `source` calls `alias.name`, imported from another
  const importer = (source) => {
    const load = source.match(/^[^(]*\([\w$]+,[\w$]+,([\w$]+)\)/)?.[1];
    return (alias, name) => {
      const id = load && source.match(new RegExp(`[,;\\s]${quote(alias)}=${quote(load)}\\((\\d+)\\)`))?.[1];
      return id ? { exports: figmaRequire(id), name } : null;
    };
  };
  const values = (exports) => Object.keys(exports ?? {}).map((key) => exports[key]);
  const isAtom = (value) => value && typeof value === "object" && typeof value.read === "function";

  const PICK = {
    table: (exports, source) => {
      const atoms = values(exports).filter(isAtom);
      const atom = atoms.find((atom) => String(atom.read).includes("??")) ?? atoms[0];
      const match = source.match(/([\w$]+)\.([\w$]+)\??\.editorState\(\)\.keyboardShortcuts/);
      const api = match && importer(source)(match[1], match[2]);
      return atom && api ? { atom, api } : null;
    },
    event: (exports) =>
      values(exports).find((value) => {
        if (typeof value !== "function") return false;
        try {
          const made = value({ type: "keydown", code: "KeyK", key: "k", keyCode: 75, which: 75, metaKey: true, shiftKey: false, ctrlKey: false, altKey: false });
          return made && typeof made.modifierMask === "number" && made.key === "K";
        } catch {
          return false;
        }
      }),
    text: (exports) => values(exports).find((value) => typeof value?.getKeyboardShortcutFromText === "function"),
    // The runner is made as the editor starts, so it's read when needed
    runner: (exports) => ({ get: () => values(exports).find((value) => typeof value?.triggerKeyboardShortcutAction === "function") }),
    trigger: (exports) =>
      values(exports).find((value) => typeof value === "function" && value.length === 3 && String(value).includes("reportUnregisteredTrigger")),
    registry: (exports) =>
      values(exports).find((value) => {
        if (typeof value !== "function" || value.length !== 0) return false;
        try {
          const made = value();
          return typeof made?.isEnabled === "function" && typeof made.get === "function" && typeof made.getAll === "function";
        } catch {
          return false;
        }
      }),
    labels: (exports, source) => {
      const label = values(exports).find((value) => {
        if (typeof value !== "function") return false;
        try {
          return typeof value("zoom-in") === "string";
        } catch {
          return false;
        }
      });
      return label ? { label } : null;
    },
    store: (exports) => values(exports).find((value) => value?.jotaiAtomStore && typeof value.set === "function"),
    mode: (exports, source) => {
      const match = source.match(/([\w$]+)\.([\w$]+)\??\.editModeType\(\)===([\w$]+)\.([\w$]+)\.TEXT\b/);
      if (!match) return null;
      const imported = importer(source);
      const api = imported(match[1], match[2]);
      const modes = imported(match[3], match[4]);
      const text = modes?.exports[modes.name]?.TEXT;
      return api && text !== undefined ? { api, text } : null;
    },
    menu: (exports) => values(exports).find((value) => typeof value === "function" && value.length === 1 && String(value).includes("GetFullscreenMenuItems")),
  };

  // Looks through a module for what's still missing. `false` where it has
  // one, but not yet as it's needed
  const visit = (source, id) => {
    let whole = true;
    seen.add(id);
    for (const name of Object.keys(SIGNS)) {
      if (found[name] || !SIGNS[name](source)) continue;
      try {
        const picked = PICK[name](figmaRequire(id), source);
        if (picked) found[name] = picked;
        else whole = false;
      } catch {
        whole = false;
      }
    }
    if (!whole) seen.delete(id);
    return whole;
  };
  // Looks through the modules loaded since last time for the ones still
  // missing. True once all are found
  const scan = () => {
    const missing = Object.keys(SIGNS).filter((name) => !found[name]);
    if (!missing.length) return true;
    if (ESSENTIAL.every((name) => found[name]) && performance.now() - scanned < 5000) return true;
    scanned = performance.now();
    if (!figmaRequire) {
      try {
        globalThis.rspackChunk_figma_web_bundler?.push([[Symbol("ligma-keyboard")], {}, (r) => (figmaRequire = r)]);
      } catch {}
    }
    const modules = figmaRequire?.m;
    if (!modules) return false;
    for (const id of Object.keys(modules)) {
      if (seen.has(id)) continue;
      visit(Function.prototype.toString.call(modules[id].__ligmaFactory ?? modules[id]), id);
    }
    return ESSENTIAL.every((name) => found[name]);
  };
  const editor = (holder = found.table?.api) => holder?.exports[holder.name];

  // Figma's key, as its shortcut texts name it, for each `code` on a US
  // layout, with whether Shift makes it (as "+" is Shift and "=")
  const US = {
    Minus: ["-", "_", 189], Equal: ["=", "+", 187], BracketLeft: ["[", "{", 219], BracketRight: ["]", "}", 221],
    Backslash: ["\\", "|", 220], Semicolon: [";", ":", 186], Quote: ["'", '"', 222], Comma: [",", "<", 188],
    Period: [".", ">", 190], Slash: ["/", "?", 191], Backquote: ["`", "~", 192], IntlBackslash: ["\\", "|", 226],
    Digit1: ["1", "!", 49], Digit2: ["2", "@", 50], Digit3: ["3", "#", 51], Digit4: ["4", "$", 52], Digit5: ["5", "%", 53],
    Digit6: ["6", "^", 54], Digit7: ["7", "&", 55], Digit8: ["8", "*", 56], Digit9: ["9", "(", 57], Digit0: ["0", ")", 48],
  };
  const NAMED = {
    Enter: ["Enter", 13], Escape: ["Escape", 27], Tab: ["Tab", 9], Space: [" ", 32], Backspace: ["Backspace", 8],
    Delete: ["Delete", 46], Insert: ["Insert", 45], Home: ["Home", 36], End: ["End", 35], PageUp: ["PageUp", 33],
    PageDown: ["PageDown", 34], ArrowLeft: ["ArrowLeft", 37], ArrowUp: ["ArrowUp", 38], ArrowRight: ["ArrowRight", 39],
    ArrowDown: ["ArrowDown", 40], NumpadEnter: ["Enter", 13], NumpadAdd: ["+", 107], NumpadSubtract: ["-", 109],
    NumpadMultiply: ["*", 106], NumpadDivide: ["/", 111], NumpadDecimal: [".", 110], ContextMenu: ["ContextMenu", 93],
    PrintScreen: ["PrintScreen", 44], Pause: ["Pause", 19],
  };
  // Each code with its key unshifted and shifted, and its `keyCode`
  const CODES = [
    ..."ABCDEFGHIJKLMNOPQRSTUVWXYZ".split("").map((letter) => [`Key${letter}`, letter.toLowerCase(), letter, letter.charCodeAt(0)]),
    ...Object.entries(US).map(([code, [key, shifted, keyCode]]) => [code, key, shifted, keyCode]),
    ...Object.entries(NAMED).map(([code, [key, keyCode]]) => [code, key, key, keyCode]),
    ...Array.from({ length: 10 }, (_, digit) => [`Numpad${digit}`, String(digit), String(digit), 96 + digit]),
    ...Array.from({ length: 24 }, (_, n) => [`F${n + 1}`, `F${n + 1}`, `F${n + 1}`, 112 + n]),
  ];
  // A key press as Figma would see it, for `code` on a US layout
  const fakeEvent = (code, mods = {}) => {
    const [, key, shifted, keyCode] = CODES.find((entry) => entry[0] === code) ?? [code, code, code, 0];
    return { type: "keydown", code, key: mods.shiftKey ? shifted : key, keyCode, which: keyCode, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...mods };
  };
  let keyCodes = null;
  // Figma's key for each code, and the code (with Shift or not) for each of
  // Figma's keys
  const keyMaps = () => {
    if (keyCodes || !found.event) return keyCodes;
    const byCode = {};
    const byKey = {};
    for (const [code] of CODES) {
      for (const shift of [false, true]) {
        try {
          const made = found.event(fakeEvent(code, { shiftKey: shift }));
          if (!made?.key) continue;
          if (!shift) byCode[code] = made.key;
          if (!(made.key in byKey) || (!shift && byKey[made.key].shift)) byKey[made.key] = { code, shift };
        } catch {}
      }
    }
    return (keyCodes = { byCode, byKey });
  };

  // Figma's text for one of its shortcuts, as "Meta+Shift+K", as a combo
  const comboFromText = (text) => {
    const maps = keyMaps();
    let parsed;
    try {
      parsed = found.text.getKeyboardShortcutFromText(text, null);
    } catch {}
    const target = parsed && maps?.byKey[parsed.key];
    if (!target) return null;
    const mask = parsed.modifierMask | (target.shift ? 1024 : 0);
    return [...MODIFIERS.filter(([, , bit]) => mask & bit).map(([name]) => name), target.code].join("+");
  };
  // What Figma would make of `combo`: its key and modifiers, and its texts
  const figmaKey = (combo) => {
    if (!found.event) return null;
    try {
      const { code, ...mods } = parseCombo(combo);
      return found.event(fakeEvent(code, mods));
    } catch {
      return null;
    }
  };
  const texts = (combo) => {
    const made = figmaKey(combo);
    if (!made) return null;
    let text = made.displayName;
    try {
      text = found.text.getTextFromKeyboardShortcut({ key: made.key, modifierMask: made.modifierMask }) || text;
    } catch {}
    return { text: text ?? combo, originalText: made.originalText ?? combo };
  };
  const signature = (made) => made && `${made.modifierMask & ~RIGHT_ALT}:${made.key}`;

  // Figma's clipboard actions, which its table has no shortcut for: the
  // browser's own copy, cut and paste keys run them, as its shortcuts panel
  // shows. Figma's own Copy, Cut and Paste run them as menu items do
  const MOD = navigator.userAgent.includes("Mac") ? "Meta" : "Control";
  const NATIVE = { copy: `${MOD}+KeyC`, cut: `${MOD}+KeyX`, paste: `${MOD}+KeyV` };
  // Keys Figma keeps outside its table, as its shortcuts panel lists them
  // (as seen on 2026-12-20): held while pointing, dragging or resizing, or
  // read by the timeline. They can't be changed, but Settings shows them,
  // so an action with one isn't taken for one without. `when` is what the
  // panel says they're for, `in` the editors it lists them in
  const DRAG = "Drag";
  // Shift with the command key, in the order Ligma keeps modifiers in
  const SHIFT_MOD = MOD === "Meta" ? "Shift+Meta" : "Control+Shift";
  const HELD = {
    "deselect-all": { keys: ["Escape"], in: ["design", "sites", "slides"] },
    "request-edit-mode": { keys: ["Enter"], in: ["design"] },
    "edit-text": { keys: ["Enter"], when: "with text, a shape or a sticky selected", in: ["figjam"] },
    duplicate: { keys: [`Alt+${DRAG}`], when: "while moving", in: ["design"] },
    "swap-instance": { keys: ["Alt"], when: "while placing a component", in: ["design"] },
    "measure-to-selection": { keys: ["Alt"], when: "while pointing", in: ["design"] },
    "deep-select": { keys: [`${MOD}+Click`], in: ["design"] },
    "deep-select-rectangle": { keys: [`${MOD}+${DRAG}`], in: ["design"] },
    "center-resize-drag": { keys: ["Alt"], when: "while resizing", in: ["design"] },
    "resize-proportionally": { keys: ["Shift"], when: "while resizing", in: ["design"] },
    "ignore-constraints": { keys: [MOD], when: "while resizing", in: ["design"] },
    "move-while-resizing": { keys: ["Space"], when: "while resizing", in: ["design"] },
    "crop-image": { keys: ["Alt+DoubleClick"], in: ["design"] },
    pan: { keys: [`Space+${DRAG}`], in: ["design", "figjam", "slides", "sites", "buzz"] },
    "straight-connector": { keys: [`Shift+${DRAG}`], in: ["figjam"] },
    "set-opacity-00": { keys: ["Digit0 Digit0"], in: ["design"] },
    "motion-toggle-playback": { keys: ["Space"], when: "in the timeline", in: ["design"] },
    "motion-zoom-to-selection": { keys: ["KeyZ"], when: "in the timeline", in: ["design"] },
    "motion-snap-scrubbing": { keys: ["Shift"], when: "while scrubbing", in: ["design"] },
    "motion-jump-between-keyframes": { keys: ["KeyJ", "KeyK"], when: "in the timeline", in: ["design"] },
    "motion-move-playhead": { keys: ["Comma", "Period"], when: "in the timeline", in: ["design"] },
    "motion-move-playhead-big": { keys: ["Shift+Comma", "Shift+Period"], when: "in the timeline", in: ["design"] },
    "motion-move-playhead-beginning": { keys: [`${SHIFT_MOD}+Comma`], when: "in the timeline", in: ["design"] },
    "motion-move-playhead-end": { keys: [`${SHIFT_MOD}+Period`], when: "in the timeline", in: ["design"] },
    "motion-set-working-area-start": { keys: ["KeyI"], when: "in the timeline", in: ["design"] },
    "motion-set-working-area-end": { keys: ["KeyO"], when: "in the timeline", in: ["design"] },
    "motion-timeline-bypass-grid-and-snapping": { keys: [`Control+${DRAG}`], when: "in the timeline", in: ["design"] },
    "motion-timeline-nudge": { keys: ["ArrowLeft", "ArrowRight"], when: "in the timeline", in: ["design"] },
    "motion-timeline-nudge-big": { keys: ["Shift+ArrowLeft", "Shift+ArrowRight"], when: "in the timeline", in: ["design"] },
    "motion-timeline-resize": { keys: [`${MOD}+ArrowLeft`, `${MOD}+ArrowRight`], when: "in the timeline", in: ["design"] },
    "motion-timeline-resize-big": { keys: [`${SHIFT_MOD}+ArrowLeft`, `${SHIFT_MOD}+ArrowRight`], when: "in the timeline", in: ["design"] },
  };

  // Whether `combo` is one of `HELD`'s keys in this editor that's a shortcut
  // of its own, not with the pointer, a modifier alone or keys in turn.
  // Figma still gets those after a changed action on them runs, as Settings
  // says, since its own can't be taken off them
  let builtInFor;
  let builtIns = new Set();
  const builtIn = (combo) => {
    const now = editorName();
    if (builtInFor !== now) {
      builtInFor = now;
      builtIns = new Set();
      for (const { keys, in: editors } of Object.values(HELD)) {
        if (!editors.includes(now)) continue;
        for (const key of keys) {
          const code = key.split("+").pop();
          if (key.includes(" ") || [DRAG, "Click", "DoubleClick"].includes(code) || MODIFIERS.some(([name]) => name === code)) continue;
          builtIns.add(key);
        }
      }
    }
    return builtIns.has(combo);
  };

  // Actions by combo, for the changed ones, and by Figma's key, the actions
  // Figma's own shortcuts are for: `changed` ones, which they no longer
  // run, and `kept` ones. Keys can be shared, and every action on one runs
  let bound = new Map();
  let owners = new Map();
  let built = -1;
  let ownersRev = -1;
  const build = () => {
    if (built !== state.rev) {
      bound = new Map();
      for (const [action, combos] of Object.entries(state.figma ?? {})) {
        for (const combo of combos) {
          const actions = bound.get(combo) ?? [];
          if (!actions.includes(action)) bound.set(combo, [...actions, action]);
        }
      }
      built = state.rev;
    }
    if (ownersRev === state.rev) return;
    const table = rawTable();
    if (!table || !found.text) return;
    owners = new Map();
    const own = (key, action) => {
      if (!key) return;
      const entry = owners.get(key) ?? { changed: [], kept: [] };
      const list = action in (state.figma ?? {}) ? entry.changed : entry.kept;
      if (!list.includes(action)) list.push(action);
      owners.set(key, entry);
    };
    for (const [action, entries] of table) {
      for (const entry of entries ?? []) {
        let parsed = null;
        try {
          parsed = found.text.getKeyboardShortcutFromText(entry.originalText, null);
        } catch {}
        if (parsed) own(signature(parsed), action);
      }
    }
    // The browser's too, whose copy, cut and paste don't run once the key's
    // default is prevented
    for (const [action, combo] of Object.entries(NATIVE)) if (!table.has(action)) own(signature(figmaKey(combo)), action);
    ownersRev = state.rev;
  };
  const enabled = (action) => {
    try {
      return found.registry().isEnabled(action) !== false;
    } catch {
      return true;
    }
  };
  const rawTable = () => {
    try {
      const table = editor()?.editorState()?.keyboardShortcuts?.getCopy();
      return table instanceof Map ? table : table ? new Map(Object.entries(table)) : null;
    } catch {
      return null;
    }
  };

  // The shortcuts Figma shows, with the changed ones in
  let viewFrom = null;
  let viewRev = -1;
  let view = null;
  const viewOf = (raw) => {
    const changes = Object.entries(state.figma ?? {});
    if (!raw || typeof raw !== "object" || !changes.length) return raw;
    if (raw === viewFrom && viewRev === state.rev) return view;
    const next = { ...raw };
    for (const [action, combos] of changes) {
      const template = raw[action]?.[0] ?? {};
      next[action] = combos.map((combo) => ({ ...template, ...(texts(combo) ?? { text: combo, originalText: combo }) }));
    }
    viewFrom = raw;
    viewRev = state.rev;
    return (view = next);
  };
  let wrapped = false;
  const wrap = () => {
    const atom = found.table?.atom;
    if (wrapped || !atom) return;
    wrapped = true;
    const read = atom.read;
    atom.read = function (...args) {
      return viewOf(read.apply(this, args));
    };
    // Lets Ligma hand the atom a new value, so what's on screen shows a
    // change at once rather than when Figma's table next changes
    if (!("init" in atom)) atom.init = undefined;
    if (!atom.write) atom.write = (get, set, value) => set(atom, value);
    atom.ligmaRead = read;
  };
  const refresh = () => {
    const atom = found.table?.atom;
    if (!wrapped || !found.store || !atom) return;
    try {
      const table = rawTable();
      const raw = table ? Object.fromEntries(table) : {};
      found.store.set(atom, viewOf(raw));
    } catch {}
  };

  const textEditing = () => {
    try {
      return found.mode && editor(found.mode.api)?.editModeType() === found.mode.text;
    } catch {
      return false;
    }
  };
  // Figma's own focus targets, which take keys for the canvas, aren't text
  // fields (see Figma's `customFocusElementFor`). `aria-hidden` changes
  // with focus, so isn't a sign
  const FOCUS = 'div[contenteditable="true"][role="document"], input[readonly][role="application"]';
  const FIELD = 'input:not([type="checkbox"], [type="radio"], [type="button"], [type="range"], [type="color"]), textarea, select, [contenteditable]:not([contenteditable="false"])';
  const typing = (target) => {
    if (!(target instanceof Element) || target.matches(FOCUS)) return false;
    return target.matches(FIELD) || !!target.closest('[contenteditable]:not([contenteditable="false"]), [role="dialog"], [role="menu"], [role="listbox"], [role="combobox"]');
  };
  // Actions a held key repeats, as their own shortcuts do in Figma
  const REPEATS = /nudge|zoom|increase|decrease|next|previous|resize|scroll|step|opacity|larger|smaller|grow|shrink|bigger|move|indent|dedent|font-size|line-height|letter-spacing|undo|redo/;

  const swallowedUps = new Set();
  const swallow = (event) => {
    event.preventDefault();
    event.stopImmediatePropagation();
    swallowedUps.add(event.code);
  };
  const run = (action, event, combo) => {
    const shown = texts(combo) ?? { text: combo, originalText: combo };
    const runner = found.runner?.get();
    try {
      if (runner && found.registry?.().get(action)) {
        runner.triggerKeyboardShortcutAction(action, shown.text, shown.originalText, event.repeat);
        return;
      }
    } catch (error) {
      console.warn("Ligma couldn't run", action, error);
      return;
    }
    try {
      found.trigger?.(action, { source: "keyboard", keyboardShortcut: shown.text, keyboardShortcutFull: shown.originalText, isKeyboardRepeat: event.repeat });
    } catch (error) {
      console.warn("Ligma couldn't run", action, error);
    }
  };
  const signal = (path, params) => {
    const url = `https://keyboard.ligma.invalid/${path}?${new URLSearchParams(params)}`;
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

  addEventListener(
    "keydown",
    (event) => {
      if (event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
      if (!event.code || MODIFIER_CODES.test(event.code) || event.getModifierState?.("AltGraph")) return;
      const combo = comboOf(event);
      // Ligma's own shortcuts, which the app takes before the page where it
      // can (see keyboard.rs)
      const ligma = state.ligma?.[combo];
      if (ligma) {
        swallow(event);
        if (!event.repeat || /^(next|previous)-tab$/.test(ligma)) signal("run", { action: ligma });
        return;
      }
      const changed = Object.keys(state.figma ?? {}).length;
      if (!changed || typing(event.target) || !scan()) return;
      build();
      wrap();
      const command = event.ctrlKey || event.metaKey;
      if (!command && textEditing()) return;
      const actions = bound.get(combo) ?? [];
      let made = null;
      try {
        made = found.event(event);
      } catch {}
      const figma = owners.get(signature(made));
      if (!actions.length && !figma?.changed.length) return;
      const runs = [...actions];
      if (!figma?.kept.length && !builtIn(combo)) {
        swallow(event);
      } else if (figma?.changed.length) {
        // Figma would pick among all the key's actions, changed ones too, so
        // Ligma runs the one of its own it would: the first it can run now
        swallow(event);
        const kept = figma.kept.find(enabled);
        if (kept && !runs.includes(kept)) runs.push(kept);
      }
      // Otherwise Figma runs its own after, as the key is still only theirs
      for (const action of runs) if (!event.repeat || REPEATS.test(action)) run(action, event, combo);
    },
    true,
  );
  for (const type of ["keyup", "keypress"]) {
    addEventListener(
      type,
      (event) => {
        if (!swallowedUps.has(event.code)) return;
        if (type === "keyup") swallowedUps.delete(event.code);
        event.preventDefault();
        event.stopImmediatePropagation();
      },
      true,
    );
  }

  // Which editor this page is, for Settings to show its shortcuts
  const editorName = () => {
    const kind = location.pathname.split("/")[1];
    if (new URLSearchParams(location.search).get("m") === "dev") return "dev";
    return { file: "design", design: "design", proto: "design", board: "figjam", slides: "slides", deck: "slides", site: "sites", buzz: "buzz", make: "make" }[kind] ?? null;
  };
  const HIDDEN = /^(debug|internal|test|toggle-debug|dev-|qa-|perf-|log-|staging|admin|feature-flag)|-debug|-internal|-for-testing|-test$/;
  const label = (action) => {
    try {
      const text = found.labels?.label(action);
      return typeof text === "string" && text && text !== action && !text.includes("#{") ? text : null;
    } catch {
      return null;
    }
  };

  // What Figma knows of each action, for Settings to say what it is: where
  // it is in Figma's menus (null where it isn't), the words Actions search
  // also finds it by, and whether it needs edit access. The menus are made
  // from the editor's state, which a stand-in answers for every question,
  // so items shown only sometimes are in too
  const STAND_IN = (() => {
    const proxy = new Proxy(function () {}, {
      get: (_, key) => {
        if (key === Symbol.iterator) return function* () {};
        if (key === Symbol.toPrimitive || key === "toString" || key === "valueOf") return () => "";
        if (key === "then") return undefined;
        if (key === "length") return 0;
        return proxy;
      },
      apply: () => proxy,
    });
    return proxy;
  })();
  const MENU_ARGS = ["fileMenuArgs", "pluginAndWidgetMenuArgs", "devHandoffPreferences", "backToFileArgs", "zoomArgs", "publishingModalArgs", "spotlightArgs", "drawArgs", "mcpArgs", "aiBalanceMenuArgs"];
  const describe = (registered) => {
    const info = {};
    const entry = (name) => (info[name] ??= { menu: null, also: [], edit: false });
    let tree = null;
    try {
      const args = { additionalDebugItems: [], theme: "light" };
      for (const name of MENU_ARGS) args[name] = STAND_IN;
      tree = found.menu?.(args);
    } catch {}
    const walk = (items, path, depth) => {
      if (!Array.isArray(items) || depth > 6) return;
      for (const item of items) {
        if (!item || typeof item !== "object" || item.separator) continue;
        const name = item.action ?? item.legacy?.name ?? item.desktopNativeItem ?? item.name;
        if (typeof name !== "string" || name === "debug-menu" || HIDDEN.test(name)) continue;
        const children = item.children ?? item.legacy?.children;
        if (Array.isArray(children) && children.length) {
          const text = label(name);
          walk(children, text ? [...path, text] : path, depth + 1);
          continue;
        }
        const here = entry(name);
        const searchOnly = item.searchOnly ?? item.legacy?.searchOnly;
        if (!here.menu && path.length && !searchOnly) here.menu = path;
        for (const word of item.searchSynonyms ?? item.legacy?.searchSynonyms ?? []) {
          if (typeof word === "string" && !here.also.includes(word)) here.also.push(word);
        }
      }
    };
    walk(tree, [], 0);
    try {
      const all = found.registry().getAll();
      for (const name of registered) if (all.get?.(name)?.isEdit) entry(name).edit = true;
    } catch {}
    return info;
  };

  window.__ligmaKeyboard = {
    // From Ligma, as shortcuts change
    set: (next) => {
      if (next.boot === state.boot && next.rev === state.rev) return;
      state = next;
      try {
        localStorage.setItem(KEY, JSON.stringify(next));
      } catch {}
      if (!Object.keys(state.figma ?? {}).length && !wrapped) return;
      if (!scan()) return;
      build();
      wrap();
      refresh();
    },
    // Figma's shortcuts in this page, for Settings
    catalog: () => {
      if (!editorName() || !scan()) return null;
      const table = rawTable();
      if (!table) return null;
      wrap();
      const actions = [];
      for (const [name, entries] of table) {
        const defaults = [];
        for (const entry of entries ?? []) {
          const combo = comboFromText(entry.originalText);
          if (combo && !defaults.includes(combo)) defaults.push(combo);
        }
        actions.push({ name, label: label(name), defaults, texts: (entries ?? []).map((entry) => entry.text) });
      }
      // Only what Figma has as actions, which runs when triggered: the names
      // of its other strings run nothing
      let registered = new Set();
      try {
        const all = found.registry().getAll();
        registered = new Set(typeof all?.keys === "function" ? all.keys() : Object.keys(all ?? {}));
      } catch {}
      const listed = new Set(table.keys());
      for (const [name, combo] of Object.entries(NATIVE)) {
        if (listed.has(name) || !registered.has(name)) continue;
        listed.add(name);
        actions.push({ name, label: label(name), defaults: [combo], texts: [texts(combo)?.text ?? combo] });
      }
      const editorNow = editorName();
      const held = [];
      for (const [name, { keys, when, in: editors }] of Object.entries(HELD)) {
        const text = label(name);
        if (!editors.includes(editorNow) || listed.has(name) || !text) continue;
        held.push({ name, label: text, keys, when: when ?? null, runnable: registered.has(name) });
      }
      const heldNames = new Set(held.map((action) => action.name));
      const more = [];
      for (const name of registered) {
        // Submenus' names, which run nothing
        if (listed.has(name) || heldNames.has(name) || HIDDEN.test(name) || name.endsWith("-menu")) continue;
        const text = label(name);
        if (text) more.push({ name, label: text });
      }
      const keys = {};
      const maps = keyMaps();
      for (const [code, key] of Object.entries(maps?.byCode ?? {})) {
        try {
          keys[code] = found.text.getDisplayStringFromKey?.(key) || key;
        } catch {
          keys[code] = key;
        }
      }
      const known = new Set([...actions, ...held, ...more].map((action) => action.name));
      const info = Object.fromEntries(Object.entries(describe(registered)).filter(([name]) => known.has(name)));
      return { editor: editorNow, actions, held, more, keys, info };
    },
  };

  // Finds Figma's modules once the editor is up, so the first key press
  // doesn't wait on it, while there are shortcuts to change
  let looking = null;
  const ready = () => {
    if (!Object.keys(state.figma ?? {}).length) return;
    // In the page's idle time, where a key press can't wait for it
    looking ??= window.__ligmaModules?.look((source, id, require) => {
      figmaRequire = require;
      return visit(source, id);
    });
    looking?.soon();
    if (ESSENTIAL.every((name) => found[name]) && rawTable()) {
      build();
      wrap();
      refresh();
      return;
    }
    setTimeout(ready, 1000);
  };
  addEventListener("load", () => setTimeout(ready, 1000), { once: true });
})()"##;

/// The Ligma actions a shortcut can be set for, in the order Settings
/// lists them
pub struct Action {
    pub id: &'static str,
    pub label: &'static str,
    /// Shortcuts by default, on macOS
    mac: &'static [&'static str],
    /// and on Windows and Linux
    other: &'static [&'static str],
}

const fn action(id: &'static str, label: &'static str, mac: &'static [&'static str], other: &'static [&'static str]) -> Action {
    Action { id, label, mac, other }
}

pub const ACTIONS: &[Action] = &[
    action("new-tab", "New tab", &["Meta+KeyT"], &["Control+KeyT"]),
    action("close-tab", "Close tab", &["Meta+KeyW"], &["Control+KeyW"]),
    action("close-other-tabs", "Close other tabs", &[], &[]),
    action("next-tab", "Show next tab", &["Control+Tab"], &["Control+Tab"]),
    action("previous-tab", "Show previous tab", &["Control+Shift+Tab"], &["Control+Shift+Tab"]),
    action("home", "Show Home", &[], &[]),
    action("tab-1", "Show tab 1", &[], &[]),
    action("tab-2", "Show tab 2", &[], &[]),
    action("tab-3", "Show tab 3", &[], &[]),
    action("tab-4", "Show tab 4", &[], &[]),
    action("tab-5", "Show tab 5", &[], &[]),
    action("tab-6", "Show tab 6", &[], &[]),
    action("tab-7", "Show tab 7", &[], &[]),
    action("tab-8", "Show tab 8", &[], &[]),
    action("last-tab", "Show last tab", &[], &[]),
    action("reload-tab", "Reload tab", &[], &[]),
    action("pin-tab", "Pin or unpin tab", &[], &[]),
    action("copy-link", "Copy link to tab", &[], &[]),
    action("open-in-browser", "Open tab in browser", &[], &[]),
    action("move-to-new-window", "Move tab to new window", &[], &[]),
    action("settings", "Open settings", &["Meta+Comma"], &[]),
];

/// What a Ligma action is called in settings, as Figma's are by name
const PREFIX: &str = "ligma:";

const MODIFIERS: [&str; 4] = ["Control", "Alt", "Shift", "Meta"];

impl Action {
    fn defaults(&self) -> &'static [&'static str] {
        if cfg!(target_os = "macos") {
            self.mac
        } else {
            self.other
        }
    }
}

/// `combo` in the order Ligma keeps shortcuts in, or None if it isn't one:
/// modifiers from `MODIFIERS`, each once, then a key's `code`
pub fn normalize(combo: &str) -> Option<String> {
    let mut parts: Vec<&str> = combo.split('+').collect();
    let code = parts.pop()?;
    let valid_code = !code.is_empty()
        && code.len() <= 24
        && code.chars().all(|c| c.is_ascii_alphanumeric())
        && !MODIFIERS.iter().any(|modifier| code.starts_with(modifier))
        && !matches!(code, "OSLeft" | "OSRight" | "CapsLock" | "Fn" | "FnLock" | "NumLock");
    if !valid_code {
        return None;
    }
    let mut out: Vec<&str> = Vec::new();
    for modifier in MODIFIERS {
        match parts.iter().filter(|&&part| part == modifier).count() {
            0 => {}
            1 => out.push(modifier),
            _ => return None,
        }
    }
    if out.len() != parts.len() {
        return None;
    }
    out.push(code);
    Some(out.join("+"))
}

/// Whether `combo` can be one of Ligma's shortcuts: with Control, Alt or
/// Meta, or a function key, so it can't take a key that types
pub fn fits_ligma(combo: &str) -> bool {
    let mut parts: Vec<&str> = combo.split('+').collect();
    let code = parts.pop().unwrap_or_default();
    parts.iter().any(|part| matches!(*part, "Control" | "Alt" | "Meta"))
        || code.strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)))
}

/// Shortcuts in effect: Figma's that were changed, by action name (an
/// empty list for none), and Ligma's by combo
#[derive(Default, Clone, PartialEq)]
struct Shortcuts {
    figma: BTreeMap<String, Vec<String>>,
    ligma: BTreeMap<String, &'static str>,
}

fn shortcuts(settings: &Settings) -> Shortcuts {
    let mut figma = BTreeMap::new();
    for (name, combos) in &settings.keyboard_shortcuts {
        if name.starts_with(PREFIX) || name.is_empty() || name.len() > 200 {
            continue;
        }
        let mut list: Vec<String> = Vec::new();
        for combo in combos.iter().filter_map(|combo| normalize(combo)) {
            if !list.contains(&combo) {
                list.push(combo);
            }
        }
        figma.insert(name.clone(), list);
    }
    let mut ligma = BTreeMap::new();
    for action in ACTIONS {
        let combos: Vec<String> = match settings.keyboard_shortcuts.get(&format!("{PREFIX}{}", action.id)) {
            Some(combos) => combos.iter().filter_map(|combo| normalize(combo)).collect(),
            None => action.defaults().iter().map(|combo| combo.to_string()).collect(),
        };
        for combo in combos.into_iter().filter(|combo| fits_ligma(combo)) {
            ligma.entry(combo).or_insert(action.id);
        }
    }
    Shortcuts { figma, ligma }
}

static SHORTCUTS: Mutex<Option<Shortcuts>> = Mutex::new(None);
/// When Ligma started, and how many times they've changed since, for
/// `PAGE_JS` to tell them from older ones in `localStorage`. Those from an
/// earlier launch never win, whatever the clock did since
static BOOT: AtomicU64 = AtomicU64::new(0);
static REV: AtomicU64 = AtomicU64::new(0);
/// While Settings records a shortcut, Ligma's own don't run, so the keys
/// reach it. Counts each start, so an old timeout doesn't end a newer one
static RECORDING: AtomicU64 = AtomicU64::new(0);
static RECORDING_ON: AtomicBool = AtomicBool::new(false);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}

fn current() -> Shortcuts {
    SHORTCUTS.lock().unwrap().clone().unwrap_or_else(|| shortcuts(&Settings::default()))
}

fn state() -> String {
    let shortcuts = current();
    serde_json::json!({
        "figma": shortcuts.figma,
        "ligma": shortcuts.ligma,
        "boot": BOOT.load(Ordering::Relaxed),
        "rev": REV.load(Ordering::Relaxed),
    })
    .to_string()
}

/// Call at launch, before any tab. The menu bar was made before, on the
/// defaults
pub fn init(app: &AppHandle, settings: &Settings) {
    *SHORTCUTS.lock().unwrap() = Some(shortcuts(settings));
    BOOT.store(now(), Ordering::Relaxed);
    if settings.keyboard_shortcuts.keys().any(|name| name.starts_with(PREFIX)) {
        update_menu(app);
    }
}

/// `PAGE_JS`, for a new Figma tab
pub fn page_js() -> String {
    PAGE_JS.replace("__LIGMA_KEYBOARD__", &state())
}

/// Sends changed shortcuts to every loaded tab, and on macOS to the menu
/// bar
pub fn apply_settings(app: &AppHandle, settings: &Settings) {
    let next = shortcuts(settings);
    if SHORTCUTS.lock().unwrap().replace(next.clone()).as_ref() == Some(&next) {
        return;
    }
    REV.fetch_add(1, Ordering::Relaxed);
    let script = format!("window.__ligmaKeyboard?.set({})", state());
    for webview in crate::tabs::scriptable_tabs(app) {
        let _ = webview.eval(&script);
    }
    update_menu(app);
}

/// Sends the shortcuts to a tab that was suspended, and so missed any
/// change meanwhile. The page ignores ones it has
pub fn on_resumed(webview: &Webview) {
    let _ = webview.eval(format!("window.__ligmaKeyboard?.set({})", state()));
}

/// The Ligma action `combo` runs, unless Settings is recording one
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn action_for(combo: &str) -> Option<&'static str> {
    if RECORDING_ON.load(Ordering::Relaxed) {
        return None;
    }
    SHORTCUTS.lock().unwrap().as_ref()?.ligma.get(combo).copied()
}

/// The shortcut macOS's menu bar shows for Ligma action `id`, the first
/// set, as an accelerator. None while Settings records one, so the keys
/// reach it
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn accelerator(id: &str) -> Option<String> {
    if RECORDING_ON.load(Ordering::Relaxed) {
        return None;
    }
    let shortcuts = current();
    shortcuts.ligma.iter().find(|(_, action)| **action == id).map(|(combo, _)| combo.clone())
}

/// Whether Ligma action `id` has a shortcut, for the menu bar to leave out
/// the ones that don't and aren't always there
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn has_shortcut(id: &str) -> bool {
    current().ligma.values().any(|action| *action == id)
}

/// Builds the menu bar again, for changed shortcuts
fn update_menu(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    match crate::build_menu(app) {
        Ok(menu) => {
            let _ = app.set_menu(menu);
        }
        Err(error) => log::error!("Couldn't build the menu bar: {error}"),
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

/// Whether a held key runs Ligma action `id` again
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn repeats(id: &str) -> bool {
    matches!(id, "next-tab" | "previous-tab")
}

/// Runs Ligma action `id`, off the main thread: opening or waking a tab
/// creates a webview, which would block on itself there
pub fn run(app: &AppHandle, id: &str) {
    let Some(id) = ACTIONS.iter().find(|action| action.id == id).map(|action| action.id) else {
        return;
    };
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(error) = run_now(&app, id) {
            log::error!("Couldn't run {id}: {error}");
        }
    });
}

fn run_now(app: &AppHandle, id: &'static str) -> tauri::Result<()> {
    let tab = crate::tabs::active_tab(app);
    let on_tab = |action: &str| crate::tabs::on_menu(app, &format!("{action}:{tab}"));
    match id {
        "new-tab" => crate::tabs::new_tab(app),
        "close-tab" if crate::settings::close_if_focused(app) => Ok(()),
        "close-tab" => crate::tabs::close_active(app),
        "close-other-tabs" => on_tab("close-others"),
        "next-tab" => crate::tabs::cycle(app, 1),
        "previous-tab" => crate::tabs::cycle(app, -1),
        "home" => crate::tabs::select(app, crate::tabs::HOME_ID),
        "last-tab" => crate::tabs::select_nth(app, usize::MAX),
        "reload-tab" => on_tab("reload"),
        "pin-tab" if crate::tabs::is_pinned(app, tab) => on_tab("unpin"),
        "pin-tab" => on_tab("pin"),
        "copy-link" => on_tab("copy"),
        "open-in-browser" => on_tab("browser"),
        "move-to-new-window" => on_tab("new-window"),
        "settings" => crate::settings::open_window(app),
        id => match id.strip_prefix("tab-").and_then(|n| n.parse::<usize>().ok()) {
            Some(n) if n >= 1 => crate::tabs::select_nth(app, n - 1),
            _ => Ok(()),
        },
    }
}

/// Origin of the links `PAGE_JS` opens to run Ligma's shortcuts that reach
/// the page
pub const SIGNAL_HOST: &str = "keyboard.ligma.invalid";

pub fn on_signal(app: &AppHandle, url: &Url) {
    if url.path() != "/run" {
        return;
    }
    let Some((_, action)) = url.query_pairs().find(|(key, _)| key == "action") else {
        return;
    };
    // Only what the shortcuts in effect run, so a page can't run others
    if current().ligma.values().any(|id| *id == action) && !RECORDING_ON.load(Ordering::Relaxed) {
        run(app, &action);
    }
}

/// The `code` of the key with Windows virtual-key code `vk`, as WebView2
/// and Electron give it: letters by the layout, as the page has them (see
/// `PAGE_JS`), other keys where they are on a US keyboard
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn code_from_vk(vk: u32) -> Option<String> {
    const NAMED: &[(u32, &str)] = &[
        (0x08, "Backspace"),
        (0x09, "Tab"),
        (0x0d, "Enter"),
        (0x13, "Pause"),
        (0x1b, "Escape"),
        (0x20, "Space"),
        (0x21, "PageUp"),
        (0x22, "PageDown"),
        (0x23, "End"),
        (0x24, "Home"),
        (0x25, "ArrowLeft"),
        (0x26, "ArrowUp"),
        (0x27, "ArrowRight"),
        (0x28, "ArrowDown"),
        (0x2c, "PrintScreen"),
        (0x2d, "Insert"),
        (0x2e, "Delete"),
        (0x5d, "ContextMenu"),
        (0x6a, "NumpadMultiply"),
        (0x6b, "NumpadAdd"),
        (0x6d, "NumpadSubtract"),
        (0x6e, "NumpadDecimal"),
        (0x6f, "NumpadDivide"),
        (0xba, "Semicolon"),
        (0xbb, "Equal"),
        (0xbc, "Comma"),
        (0xbd, "Minus"),
        (0xbe, "Period"),
        (0xbf, "Slash"),
        (0xc0, "Backquote"),
        (0xdb, "BracketLeft"),
        (0xdc, "Backslash"),
        (0xdd, "BracketRight"),
        (0xde, "Quote"),
        (0xe2, "IntlBackslash"),
    ];
    match vk {
        0x30..=0x39 => Some(format!("Digit{}", vk - 0x30)),
        0x41..=0x5a => Some(format!("Key{}", char::from(vk as u8))),
        0x60..=0x69 => Some(format!("Numpad{}", vk - 0x60)),
        0x70..=0x87 => Some(format!("F{}", vk - 0x6f)),
        _ => NAMED.iter().find(|(code, _)| *code == vk).map(|(_, name)| name.to_string()),
    }
}

/// A key press as Ligma keeps shortcuts, see `normalize`
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn combo(control: bool, alt: bool, shift: bool, meta: bool, code: &str) -> String {
    let held = [control, alt, shift, meta];
    let mut parts: Vec<&str> = MODIFIERS.iter().zip(held).filter(|(_, held)| *held).map(|(name, _)| *name).collect();
    parts.push(code);
    parts.join("+")
}

/// Settings' Keyboard page starts or stops recording a shortcut. Ligma's
/// own stop while it records, for 30 seconds at most
#[tauri::command]
pub async fn set_keyboard_recording(app: AppHandle, webview: Webview, on: bool) {
    if !crate::settings::from_settings_window(&webview) {
        return;
    }
    let turn = RECORDING.fetch_add(1, Ordering::Relaxed) + 1;
    if RECORDING_ON.swap(on, Ordering::Relaxed) != on {
        update_menu(&app);
    }
    if on {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(30));
            if RECORDING.load(Ordering::Relaxed) == turn && RECORDING_ON.swap(false, Ordering::Relaxed) {
                update_menu(&app);
            }
        });
    }
}

/// Figma's shortcuts by editor, as `PAGE_JS` last read them, kept for when
/// no file is open in one
fn cache_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    Some(app.path().app_config_dir().ok()?.join("shortcuts.json"))
}

/// What Settings' Keyboard page shows: Ligma's actions, and Figma's for
/// each editor, read from the files open now and kept from earlier ones
#[tauri::command]
pub async fn get_keyboard(app: AppHandle, webview: Webview) -> Option<Value> {
    if !crate::settings::from_settings_window(&webview) {
        return None;
    }
    tauri::async_runtime::spawn_blocking(move || catalog(&app)).await.ok()
}

fn catalog(app: &AppHandle) -> Value {
    let path = cache_path(app);
    let mut editors: BTreeMap<String, Value> = path
        .as_ref()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    let mut open = Vec::new();
    let mut changed = false;
    for tab in crate::tabs::scriptable_tabs(app) {
        let (send, receive) = mpsc::channel();
        let script = "window.__ligmaKeyboard?.catalog?.() ?? null";
        if tab.eval_with_callback(script, move |json| drop(send.send(json))).is_err() {
            continue;
        }
        let Ok(json) = receive.recv_timeout(Duration::from_secs(3)) else {
            continue;
        };
        let Ok(found) = serde_json::from_str::<Value>(&json) else {
            continue;
        };
        let Some(editor) = found["editor"].as_str().map(str::to_owned) else {
            continue;
        };
        if !found["actions"].as_array().is_some_and(|actions| !actions.is_empty()) {
            continue;
        }
        if editors.get(&editor) != Some(&found) {
            editors.insert(editor.clone(), found);
            changed = true;
        }
        if !open.contains(&editor) {
            open.push(editor);
        }
    }
    if let (true, Some(path)) = (changed, path) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, serde_json::to_string(&editors).unwrap_or_default());
    }
    let ligma: Vec<Value> = ACTIONS
        .iter()
        .map(|action| serde_json::json!({ "id": action.id, "label": action.label, "defaults": action.defaults() }))
        .collect();
    let platform = if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    };
    serde_json::json!({ "platform": platform, "ligma": ligma, "editors": editors, "open": open })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_orders_modifiers_and_turns_down_others() {
        assert_eq!(normalize("Meta+Shift+KeyK").as_deref(), Some("Shift+Meta+KeyK"));
        assert_eq!(normalize("KeyK").as_deref(), Some("KeyK"));
        assert_eq!(normalize("Control+Alt+Shift+Meta+F5").as_deref(), Some("Control+Alt+Shift+Meta+F5"));
        assert_eq!(normalize("Shift+Shift+KeyK"), None);
        assert_eq!(normalize("Hyper+KeyK"), None);
        assert_eq!(normalize("Shift+"), None);
        assert_eq!(normalize("Meta+ShiftLeft"), None);
        assert_eq!(normalize("Meta+Key K"), None);
    }

    #[test]
    fn ligma_shortcuts_need_a_modifier_or_function_key() {
        assert!(fits_ligma("Meta+KeyT"));
        assert!(fits_ligma("Alt+Digit1"));
        assert!(fits_ligma("F6"));
        assert!(fits_ligma("Shift+F12"));
        assert!(!fits_ligma("KeyT"));
        assert!(!fits_ligma("Shift+KeyT"));
        assert!(!fits_ligma("F25"));
    }

    #[test]
    fn settings_replace_defaults() {
        let mut settings = Settings::default();
        let defaults = shortcuts(&settings);
        let new_tab = if cfg!(target_os = "macos") { "Meta+KeyT" } else { "Control+KeyT" };
        assert_eq!(defaults.ligma.get(new_tab), Some(&"new-tab"));
        settings.keyboard_shortcuts.insert("ligma:new-tab".into(), vec!["Shift+Meta+KeyN".into(), "KeyN".into()]);
        settings.keyboard_shortcuts.insert("ligma:home".into(), vec!["Alt+Meta+KeyH".into()]);
        settings.keyboard_shortcuts.insert("zoom-in".into(), vec!["Meta+Shift+KeyJ".into(), "Bad+Key".into()]);
        settings.keyboard_shortcuts.insert("zoom-out".into(), vec![]);
        let changed = shortcuts(&settings);
        assert_eq!(changed.ligma.get(new_tab), None);
        assert_eq!(changed.ligma.get("Shift+Meta+KeyN"), Some(&"new-tab"));
        assert_eq!(changed.ligma.get("KeyN"), None);
        assert_eq!(changed.ligma.get("Alt+Meta+KeyH"), Some(&"home"));
        assert_eq!(changed.figma["zoom-in"], vec!["Shift+Meta+KeyJ".to_string()]);
        assert!(changed.figma["zoom-out"].is_empty());
        assert!(!changed.figma.contains_key("ligma:new-tab"));
    }

    #[test]
    fn virtual_keys_have_codes() {
        assert_eq!(code_from_vk(0x54).as_deref(), Some("KeyT"));
        assert_eq!(code_from_vk(0x31).as_deref(), Some("Digit1"));
        assert_eq!(code_from_vk(0x70).as_deref(), Some("F1"));
        assert_eq!(code_from_vk(0x87).as_deref(), Some("F24"));
        assert_eq!(code_from_vk(0x09).as_deref(), Some("Tab"));
        assert_eq!(code_from_vk(0xbc).as_deref(), Some("Comma"));
        assert_eq!(code_from_vk(0x10), None);
        assert_eq!(combo(true, false, true, false, "Tab"), "Control+Shift+Tab");
    }
}
