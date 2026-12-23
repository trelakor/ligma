//! Toolbar layout (Settings > Editor > Toolbar): the order of the tools in
//! each mode's toolbar (Draw, Design, Motion and Dev Mode) and of the modes
//! in the switch on its right, and which of them show. A slot's tools can
//! be hidden one by one, so a group can lose its first tool and keep the
//! rest, and a slot with all its tools hidden goes, the toolbar closing up
//! around it. Draw's pen, brush and pencil are one slot, hidden one by one
//! with a stylesheet. Modes are hidden from the switch and from the
//! picker Figma's mode quick toggle shows. With one left, the toolbar shows
//! no switch. The mode you're in always shows, so there's a way back from
//! it
//!
//! Each of Figma's toolbars (Design, Draw and Dev Mode each have one, and
//! Motion shows Design's, so it's told apart by the mode the switch is in)
//! is a row of elements handed to one component, the tools of a group to
//! another, and the switch is a third, handed the modes it shows. The
//! picker lists the modes a jotai atom holds. `PAGE_JS` wraps all four as
//! their modules load (see `modules.rs`) to leave out what's hidden and
//! put the rest in order, so only in pages loaded with the layout changed
//! from Figma's. Changes apply right away in pages it wrapped. Changing it
//! in a file already open otherwise reloads it, when its tab is shown and
//! its edits have been saved. A group left with one tool loses its arrow
//!
//! Settings shows the toolbars as they are, from what a file's page
//! reports: the slots of each mode's toolbar, their tools and the modes,
//! with their names and icons, read from Figma's React elements as Figma hands
//! them over. Pages report when what they see differs from what Ligma
//! has, through `SIGNAL_HOST`, and `on_signal` keeps it in `toolbar.json`
//! in the app config folder
//!
//! Accounts without Draw get Figma's older switch instead, a single Dev
//! Mode toggle. A stylesheet hides it, with no reload, when the mode it
//! goes to is hidden
//!
//! Accounts in Figma's agent toolbar test get the switch as a menu, an
//! Agent button, and Actions opened in the toolbar itself. Ligma draws the
//! switch side by side or as a menu as set, applies hidden modes and their
//! order in the menu, and leaves the Agent button out if it's turned off,
//! through the module that draws all three, rewritten as it loads (see
//! `TOOLBELT`), with the other modules
//!
//! Hiding the mode a file is in switches it to the first one shown, in the
//! switch's order, or the next if Figma doesn't take it. Only then: Figma
//! puts some accounts in a mode on its own, and would put them back
//!
//! Right-clicking the switch opens a menu of the four modes (see
//! tab_menu.rs), checked when shown. `PAGE_JS` asks for it by loading
//! `SIGNAL_HOST`, which `on_signal` handles, and picking one turns it on
//! or off as in Settings
//!
//! Figma's shortcuts and the Actions menu still reach hidden tools and
//! modes: they're handled where Ligma can't reach
//!
//! Where the toolbars sit over the canvas and whether they're compact are
//! all stylesheet, applied right away with no reload: on top, in a corner
//! or on end at a side, turned whole with its icons turned back upright,
//! its menus moved beside it and its tooltips told which way to open (see
//! `PLACE_CSS` in `PAGE_JS`)

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Url, Webview};

use std::collections::BTreeMap;

use crate::settings::{Settings, ToolbarLayout};

/// Runs in Figma tabs. `__LIGMA_TOOLBAR_MODES__` is `{ hidden, modeOrder,
/// layouts, position, compact, rev, known }`: the modes hidden and their
/// order, by Figma's names for them, each mode's `{ order, hidden }`, the
/// order of its slots and the tools hidden, where the toolbars sit (see
/// `POSITIONS`) and whether they're compact, when the tab was made, and
/// the signatures of the toolbars Ligma has. A
/// page loaded later in the same tab may find a newer one in
/// `localStorage`; the higher `rev` wins
const PAGE_JS: &str = r##"(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window || !window.__ligmaModules) return;
  const KEY = "ligma-toolbar-modes";
  // Proves to Ligma that a request is this script's, not a plugin's frame's
  const TOKEN = "__LIGMA_TOOLBAR_TOKEN__";
  const normal = (next) => ({ hidden: [], modeOrder: [], layouts: {}, position: "bottom", compact: false, modeSwitch: "figma", agent: true, ...next });
  let state = normal(__LIGMA_TOOLBAR_MODES__);
  // What Ligma has said since the tab was made, kept for when it reloads
  const KNOWN_KEY = "ligma-toolbar-known";
  let known = { tools: {}, ...state.known };
  const learn = (next) => {
    known = { tools: {}, ...next };
    try {
      sessionStorage.setItem(KNOWN_KEY, JSON.stringify(known));
    } catch {}
  };
  try {
    known = JSON.parse(sessionStorage.getItem(KNOWN_KEY)) ?? known;
  } catch {}
  try {
    const stored = JSON.parse(localStorage.getItem(KEY));
    if (stored?.rev > state.rev) state = normal(stored);
  } catch {}
  // Slides, Buzz and the like may draw their toolbars with the same parts
  const inDesign = () => /^\/(design|file)\//.test(location.pathname);
  const orderOf = (mode) => (inDesign() && state.layouts[mode]?.order) || [];
  const hiddenOf = (mode) => (inDesign() && state.layouts[mode]?.hidden) || [];
  const arranged = () => Object.values(state.layouts).some((layout) => layout?.order?.length || layout?.hidden?.length);
  const custom = () =>
    !!(state.hidden.length || state.modeOrder.length || state.modeSwitch !== "figma" || !state.agent || arranged());
  const listeners = new Set();
  const subscribe = (listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  };
  // Bumped on each change, so the wrapped components draw again
  let version = 0;
  const getVersion = () => version;
  const redraw = () => {
    version++;
    for (const listener of listeners) listener();
  };
  let React = null;
  // The mode the file is in, as the switch has it, and the mode of the
  // toolbar each row draws, handed down to its groups
  let activeMode = null;
  let Mode = null;

  // `ids` in `order`, those it leaves out after the one before them in
  // Figma's order, or first
  const arrange = (ids, order) => {
    const placed = order.filter((id, i) => ids.includes(id) && order.indexOf(id) === i);
    ids.forEach((id, i) => {
      if (placed.includes(id)) return;
      let at = 0;
      for (let j = i - 1; j >= 0; j--) {
        const k = placed.indexOf(ids[j]);
        if (k >= 0) {
          at = k + 1;
          break;
        }
      }
      placed.splice(at, 0, id);
    });
    return placed;
  };

  // The switch on screen: its modes, the one the file is in and how it
  // switches, for leaving a mode as it's hidden
  let shown = null;
  // Modes hidden while this page couldn't leave them, for the page it
  // reloads into to leave
  const LEAVE_KEY = "ligma-toolbar-leave";
  let leaving = [];
  try {
    leaving = JSON.parse(sessionStorage.getItem(LEAVE_KEY)) ?? [];
    sessionStorage.removeItem(LEAVE_KEY);
  } catch {}
  // Accounts with the older switch draw none for `drawSwitch` to leave it
  // by: once the file's drawn, the toggle does
  let leaver = 0;
  const leaveByToggle = (tries = 0) => {
    clearTimeout(leaver);
    if (!leaving.length || !inDesign() || tries > 60) return;
    if (!shown && document.querySelector(TOGGLE) && fileDrawn()) {
      const left = leaving;
      leaving = [];
      leave(left);
    } else leaver = setTimeout(() => leaveByToggle(fileDrawn() ? tries + 1 : 0), 500);
  };
  const fileDrawn = () => !!document.querySelector("canvas") && !document.querySelector('[class*="progress_bar--"]');
  // The switch's module, as seen on 2026-10-29: `function f(e){let{modes:
  // t,activeMode:n,onModeSwitch:l,...}=e;...}`, its only export. Each mode
  // is `{ mode, icon, label }`, `mode` one of "illustration" (Draw),
  // "design", "metronome" (Motion) and "handoff" (Dev Mode)
  const MODULE = (source) => source.includes('"toolbelt-mode-segmented-control"');
  // Figma's toolbar, as seen on 2026-12-20, where it draws the mode
  // switch, `(0,_.jsx)(sI,{showModePicker:eo,...})`, side by side or, on
  // accounts trying Figma's agent toolbar, as a menu, the menu itself,
  // `(0,_.jsx)(sA,{modes:S,activeMode:C,isLoadingMode:...})`, which
  // isn't a module of its own, and that toolbar's Agent button, `(0,_.jsx)
  // (oK,{showDisabledTools:B,modeWhileSwitching:...})`. Each is drawn
  // through `__ligmaToolbarWrap` instead
  const TOOLBELT = (source) => source.includes('"design-toolbelt-mode-picker"');
  // The quick toggle's module: atoms, among them the modes the picker
  // lists, most recently used first (so the one you're in first), derived
  // from the others: `(0,r.eU)(e=>{...return e(a).filter(e=>"metronome"===
  // e?t:...)})`
  const QUICK_TOGGLE = (source) => source.includes('"design","illustration","handoff"') && source.includes("visibleModeCount");
  // A toolbar's row, as seen on 2026-11-17: `function b({children:e,
  // editorTheme:t}){return(0,n.jsx)("div",{className:"toolbelt_left_side--
  // leftSideRow--xLXIr",...})}`, handed a div of the toolbar's elements.
  // Since 2026-12-20 its class is atomic and it's told by its test id,
  // `"data-testid":"toolbelt-left-side-row"`
  const ROW_MARKS = ["toolbelt_left_side--leftSideRow", '"toolbelt-left-side-row"'];
  const ROW = (source) => ROW_MARKS.some((mark) => source.includes(mark)) && source.includes("editorTheme");
  const ROWS = '[data-testid="toolbelt-left-side-row"], [class*="toolbelt_left_side--leftSideRow"]';
  // A group's button and its menu, its only export: `function E(e){let{
  // items:t}=e,n=t.filter(e=>!e.hidden);...}`, which draws `function I(e){
  // let{items:t,toolGroupId:u,activeToolId:p,initialToolId:h,...}=e;...}`.
  // It shows the tool in use if it's one of `items`, or else the one last
  // used, or the first
  // Since 2026-12-20 it has no class of its own, and is told by the key
  // it records with, `tool-group-${toolGroupId}`
  const GROUP = (source) => (source.includes("tool_group--toolGroup--") || source.includes("`tool-group-${")) && source.includes("initialToolId");

  // The toolbar's elements: `{ id, tools }`, the slot they fill and the
  // keys Figma records their tools by, or null for dividers and the like.
  // The Move tools come as one element of their own, which draws Figma's
  // group, the rest as a group (`toolGroupId`, `tools`), a single tool
  // (`config`) or a button (Comment, Actions)
  const MOVE = ["toolDefault", "toolHand", "toolScale"];
  // Draw's pen, brush and pencil, between two dividers, by their tooltips
  const DRAWING = ["set-tool-pen", "set-tool-brush", "set-tool-pencil"];
  const drawing = (element) => {
    const children = element?.props?.children;
    return typeof element?.type === "symbol" && Array.isArray(children) && children.length === 3 && !!children[0]?.props?.extended && !!children[2]?.props?.extended;
  };
  const SINGLE = { toolFrame: "FrameTools", toolType: "TypeTools", toolCodeComponentToolbeltEntry: "CodeTools", toolSpec: "CodeTools", toolComment: "CommentTools" };
  const slotOf = (element) => {
    const props = element?.props;
    if (!props || typeof props !== "object") return null;
    if (props.toolGroupId && Array.isArray(props.tools)) {
      const tools = props.tools.filter((tool) => !tool.hidden).map((tool) => tool.recordingKey);
      return tools.length ? { id: props.toolGroupId, tools } : null;
    }
    if (props.toolbeltMode !== undefined && props.activateTool) return { id: "SelectTools", tools: props.toolbeltMode === "handoff" ? ["toolDefault"] : MOVE };
    if (drawing(element)) return { id: "DrawingTools", tools: DRAWING };
    const key = props.config?.recordingKey;
    if (key) return { id: SINGLE[key] ?? key, tools: [key] };
    if (props.toolId === "QUICK_ACTIONS") return { id: "Actions", tools: ["actions"] };
    // Comment's key is only on the toolbar on screen: its tool id, learned
    // there, finds it in the others
    if (typeof props.recordingKey === "string" && props.recordingKey.endsWith("toolComment")) commentTool = props.toolId;
    if ((commentTool !== undefined && props.toolId === commentTool && props.icon) || props.recordingKey?.endsWith?.("toolComment")) return { id: "CommentTools", tools: ["toolComment"] };
    return null;
  };
  let commentTool;
  // The mode of the toolbar a row's elements draw, Figma's name for it,
  // `toolbeltMode`, on its Move. Since 2026-12-20 Move has a row of its
  // own, and each mode's row is told by its theme, which is Dev Mode's or
  // Design's, and by Draw's drawing tools
  const figmaModeOf = (elements, theme) =>
    elements.find((element) => element?.props?.toolbeltMode !== undefined)?.props.toolbeltMode ?? (theme === "dev-handoff" ? "handoff" : elements.some(drawing) ? "illustration" : "design");
  // Motion draws Design's toolbar. Until the switch is wrapped, its mode is
  // read from the page
  const ownMode = (mode) => (mode === "design" && (activeMode ?? switchProps()?.activeMode) === "metronome" ? "metronome" : mode);
  const modeOf = (elements, theme) => ownMode(figmaModeOf(elements, theme));
  // Around Actions while it's hidden, kept in the page for plugins.rs,
  // which opens and closes its panel with it
  const HIDDEN_ACTIONS = "data-ligma-hidden-actions";
  // The row's elements in order, leaving out slots with all their tools
  // hidden. Dividers and the like keep their places
  const arrangeSlots = (elements, mode) => {
    const hidden = hiddenOf(mode);
    const slots = elements.map(slotOf);
    const at = [];
    const ids = [];
    slots.forEach((slot, i) => {
      if (!slot) return;
      let id = slot.id;
      while (ids.includes(id)) id += "+";
      at.push(i);
      ids.push(id);
    });
    const out = [...elements];
    arrange(ids, orderOf(mode)).forEach((id, n) => {
      const from = at[ids.indexOf(id)];
      const element = elements[from];
      const off = slots[from].tools.every((tool) => hidden.includes(tool));
      if (off && slots[from].id === "Actions") out[at[n]] = React.createElement("span", { key: id, [HIDDEN_ACTIONS]: "", style: { display: "none" } }, element);
      else out[at[n]] = off ? false : React.cloneElement(element, { key: id });
    });
    return out;
  };
  // The div of the toolbar's elements, among Figma's children for a row
  const toolbarOf = (children) => [children].flat().find((child) => child?.type === "div" && Array.isArray(child.props?.children) && child.props.children.some(slotOf));
  const arrangeRow = (children, mode) => {
    if (!orderOf(mode).length && !hiddenOf(mode).length) return children;
    const toolbar = toolbarOf(children);
    if (!toolbar) return children;
    const swap = (child) => (child === toolbar ? React.cloneElement(child, undefined, ...arrangeSlots(child.props.children, mode)) : child);
    return Array.isArray(children) ? children.map(swap) : swap(children);
  };
  // Ligma's Effects button (see effects.rs): its slot and its tool's key
  const EFFECTS = "LigmaEffects";
  const EFFECTS_KEY = "ligmaEffects";
  // Marks a group left with one tool, which loses its arrow (see `restyle`)
  const SINGLE_ATTRIBUTE = "data-ligma-single-tool";

  // The mode the switch was last drawn in
  let drawnMode = null;
  // What the switch, side by side or a menu, does as it draws: keeps its
  // props for `leave` and the mode for the rows, and hands back its modes
  // without those hidden (but the one the file is in) and in their order
  const drawSwitch = (react, props) => {
    react.useSyncExternalStore(subscribe, getVersion);
    shown = props;
    // Motion draws Design's toolbar: the rows draw again for its own
    activeMode = props.activeMode;
    react.useEffect(() => {
      if (props.activeMode === "metronome" || drawnMode === "metronome") redraw();
      drawnMode = props.activeMode;
    }, [props.activeMode]);
    // Set again, as drawing again with the same props clears it first
    react.useEffect(() => {
      shown = props;
      return () => {
        if (shown === props) shown = null;
      };
    });
    // Gone with its file, unless another switch took its place: the next
    // file's rows aren't in its mode
    react.useEffect(
      () => () => {
        if (shown) return;
        activeMode = drawnMode = null;
        redraw();
      },
      [],
    );
    // Once, when the page reloaded for a hidden mode has drawn the file:
    // Figma doesn't take a switch before
    react.useEffect(() => {
      const left = leaving;
      leaving = [];
      if (!left.length) return;
      const wait = () => (fileDrawn() ? leave(left) : setTimeout(wait, 500));
      wait();
    }, []);
    if (!Array.isArray(props.modes)) return null;
    const kept = props.modes.filter((item) => item.mode === props.activeMode || !state.hidden.includes(item.mode));
    return arrange(
      kept.map((item) => item.mode),
      state.modeOrder,
    ).map((mode) => kept.find((item) => item.mode === mode));
  };
  // Figma's toolbar draws its mode switch, the switch's menu and the Agent
  // button through this (see `TOOLBELT`): the switch side by side or as a
  // menu, as set, the menu's modes as the switch's, and the Agent button
  // only if it's shown
  const wraps = new Map();
  window.__ligmaToolbarWrap = (Component, kind) => {
    // A function, or memo's object, as the switch is
    if (!Component || (typeof Component !== "function" && typeof Component !== "object")) return Component;
    if (wraps.has(Component)) return wraps.get(Component);
    // Figma may draw this before Ligma's handed React. Without it Figma's
    // own shows
    const react = findReact();
    if (!react) return Component;
    const Wrapped = (props) => {
      if (kind === "menu") {
        const modes = drawSwitch(react, props);
        if (!modes) return react.createElement(Component, props);
        return modes.length < 2 ? null : react.createElement(Component, { ...props, modes });
      }
      react.useSyncExternalStore(subscribe, getVersion);
      if (kind === "agent") return state.agent ? react.createElement(Component, props) : null;
      return react.createElement(Component, state.modeSwitch === "figma" || !("showModePicker" in props) ? props : { ...props, showModePicker: state.modeSwitch === "menu" });
    };
    Wrapped.displayName = `LigmaToolbar-${kind}`;
    wraps.set(Component, Wrapped);
    return Wrapped;
  };
  let patched = false;
  const install = () => {
    patched = true;
    window.__ligmaModules.patch([
      {
        match: TOOLBELT,
        source: (source) =>
          source
            .replace(/\(([\w$]+)(,\{showModePicker:)/, '(window.__ligmaToolbarWrap($1,"control")$2')
            .replace(/\(([\w$]+)(,\{modes:[\w$]+,activeMode:[\w$]+,isLoadingMode:)/, '(window.__ligmaToolbarWrap($1,"menu")$2')
            .replace(/\(([\w$]+)(,\{showDisabledTools:[\w$]+,modeWhileSwitching:)/, '(window.__ligmaToolbarWrap($1,"agent")$2'),
      },
      {
        match: MODULE,
        getter: (Switch, react) => {
          if (typeof Switch !== "function" || !react || !String(Switch).includes("activeMode")) return Switch;
          React ??= react;
          const Modes = (props) => {
            const modes = drawSwitch(react, props);
            if (!modes || (modes.every((item, i) => item === props.modes[i]) && modes.length === props.modes.length)) return react.createElement(Switch, props);
            if (modes.length < 2) return null;
            return react.createElement(Switch, { ...props, modes });
          };
          Modes.displayName = "LigmaToolbarModes";
          return Modes;
        },
      },
      {
        match: QUICK_TOGGLE,
        loaded: (exports) => {
          const atoms = Object.keys(exports).map((key) => exports[key]);
          const modes = atoms.find((atom) => typeof atom?.read === "function" && String(atom.read).includes('"metronome"==='));
          if (!modes) return;
          // Its flags, the picker's open one among them, so it's worked out
          // again with the hidden modes as they are when it opens
          const flags = atoms.filter((atom) => atom !== modes && atom?.init === false);
          const read = modes.read;
          modes.read = function (get, options) {
            for (const flag of flags) get(flag);
            const figma = read.call(this, get, options);
            return Array.isArray(figma) ? figma.filter((mode, i) => i === 0 || !state.hidden.includes(mode)) : figma;
          };
        },
      },
      {
        match: ROW,
        getter: (Row, react) => {
          if (typeof Row !== "function" || !react || !ROW_MARKS.some((mark) => String(Row).includes(mark.replaceAll('"', ""))) || !String(Row).includes("editorTheme")) return Row;
          React ??= react;
          Mode ??= react.createContext(null);
          const Arranged = (props) => {
            react.useSyncExternalStore(subscribe, getVersion);
            const toolbar = toolbarOf(props.children);
            const mode = toolbar ? modeOf(toolbar.props.children, props.editorTheme) : null;
            return react.createElement(Mode.Provider, { value: mode }, react.createElement(Row, { ...props, children: arrangeRow(props.children, mode) }));
          };
          Arranged.displayName = "LigmaToolbarRow";
          return Arranged;
        },
      },
      {
        match: GROUP,
        getter: (Group, react) => {
          if (typeof Group !== "function" || !react || !String(Group).includes("items")) return Group;
          React ??= react;
          Mode ??= react.createContext(null);
          const Tools = (props) => {
            react.useSyncExternalStore(subscribe, getVersion);
            const mode = react.useContext(Mode);
            const all = Array.isArray(props.items) ? props.items : null;
            // Move in a place of its own isn't in Settings to show again
            const apart = mode === null && all?.every((item) => MOVE.includes(item.recordingKey));
            const hidden = apart ? [] : hiddenOf(mode ?? "design");
            const items = all?.filter((item) => !hidden.includes(item.recordingKey));
            if (!items || items.length === all.length) return react.createElement(Group, props);
            // Those Figma shows of them
            const left = items.filter((item) => !item.hidden);
            if (!left.length) return null;
            const group = react.createElement(Group, { ...props, items, key: "group" });
            // Pencil keeps its arrow for the lasso (see lasso.rs)
            if (left.length > 1 || (left[0].recordingKey === "toolPencil" && window.__ligmaLassoOn?.())) return group;
            return [react.createElement("span", { key: "single", hidden: true, [SINGLE_ATTRIBUTE]: "" }), group];
          };
          Tools.displayName = "LigmaToolbarGroup";
          return Tools;
        },
      },
    ]);
  };

  // Figma's older switch, by the shortcut its tooltip names: to Design
  // when in Dev Mode, to Dev Mode otherwise. The divider before it goes
  // with it
  const TOGGLE = '[class*="mode_switcher_toggle--toggleWrapper"]';
  const TO_DESIGN = '[data-tooltip-shortcut-key="enter-design-mode"]';

  // Switches out of the mode the file is in if it's one of `hidden`, to
  // the first one shown. Figma doesn't always take a switch (Motion from
  // Design wants something to animate), so if the file is still in a
  // hidden mode a while later, to the one after it, and so on
  const leave = (hidden, tried = 0) => {
    if (shown) {
      const { modes, activeMode, onModeSwitch } = shown;
      if (!hidden.includes(activeMode) || !state.hidden.includes(activeMode) || !Array.isArray(modes) || typeof onModeSwitch !== "function") return;
      const kept = modes.filter((item) => !item.disabled && !state.hidden.includes(item.mode));
      const order = arrange(
        kept.map((item) => item.mode),
        state.modeOrder,
      );
      const next = order[tried];
      if (!next) return;
      onModeSwitch(next);
      setTimeout(() => leave(hidden, tried + 1), 3000);
      return;
    }
    if (tried) return;
    // The older switch has only the other mode to go to
    const toggle = document.querySelector(TOGGLE);
    if (!toggle) return;
    const inDev = toggle.matches(TO_DESIGN);
    const [from, to] = inDev ? ["handoff", "design"] : ["design", "handoff"];
    if (hidden.includes(from) && !state.hidden.includes(to)) toggle.querySelector('button, [role="switch"], input')?.click();
  };

  // Asks Ligma for something (see `on_signal`): through `window.open` on
  // Windows and Linux, and on macOS as an iframe load, which WKWebView reports to
  // `on_navigation`. Neither WebView2 nor Electron blocks popups, so a
  // report needs no click
  const signal = (path, data = "") => {
    const url = `https://toolbar.ligma.invalid${path}?token=${TOKEN}&data=${encodeURIComponent(data)}`;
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

  // Right-clicking the switch asks Ligma for its menu
  const SWITCH = `[class*="toolbelt_mode_segmented_control--container"], [data-testid="toolbelt-mode-segmented-control"], [data-testid="design-toolbelt-mode-picker"], ${TOGGLE}`;
  addEventListener(
    "contextmenu",
    (event) => {
      if (!event.target.closest?.(SWITCH)) return;
      event.preventDefault();
      event.stopPropagation();
      signal("/menu");
    },
    true,
  );
  // Moving and slimming the toolbars (`position` and `compact`), by
  // attributes on the root: where they sit, when not at Figma's place, and
  // whether they're compact. Compact zooms them out and closes up their
  // tools. Positions starting "left" or "right" stand the bar on end at
  // that side, in its middle or a corner, its icons kept upright and its
  // chevrons pointing to where their menus open, and put the bars Figma
  // and Ligma show over it (for a selected image, say) at the canvas's
  // bottom beside it. The canvas's edges come from `place`
  const PLACED = "data-ligma-toolbar";
  const COMPACT = "data-ligma-toolbar-compact";
  // Set while the bars are zoomed, by `--ligma-toolbar-zoom`
  const ZOOMED = "data-ligma-toolbar-zoomed";
  // A menu opened from a bar on end, moved beside it (see `aside`)
  const ASIDE = "data-ligma-toolbar-menu";
  // Figma's Actions panel, moved to the bar: "side" along it only
  const FOLLOWS = "data-ligma-toolbar-actions";
  // The tooltip side a tool had before the bar moved, to put back
  const TIP = "data-ligma-toolbar-tip";
  const BELT = '[data-testid="positioned-design-toolbelt"]';
  const WRAPPER = '[data-testid="design-toolbelt-wrapper"]';
  const HAS_TOOLS = `:has([data-testid="toolbelt-tracked-group"], [data-testid="toolbelt-pinned-selection-tools"], ${ROWS})`;
  const MAIN = `${WRAPPER} > ${HAS_TOOLS}`;
  const OVER = `${WRAPPER} > :not(${HAS_TOOLS})`;
  // The mode switch as a menu, its chevron its last part
  const PICKER = '[data-testid="design-toolbelt-mode-picker"]';
  const ZOOM = 0.84;
  const ON_END = `:is([${PLACED}^="left"], [${PLACED}^="right"])`;
  // Where the bars are now, which isn't `position` while Actions is open
  // in the toolbar (see `mark`)
  const placed = () => document.documentElement.getAttribute(PLACED) ?? "bottom";
  const onEnd = () => /^(left|right)/.test(placed());
  // Where a node of the bars is. Older WebKits divide the boxes of what's
  // zoomed, as compact bars are, by its zoom
  let divides = null;
  // The bars' zoom now: compact's, or less for a bar on end to fit
  let scale = 1;
  const zoomOf = (node) => (scale !== 1 && node.closest(`:is(${MAIN}, ${OVER})`) ? scale : 1);
  const boxOf = (node) => {
    const box = node.getBoundingClientRect();
    if (zoomOf(node) === 1) return box;
    if (divides === null) {
      const probe = document.createElement("div");
      probe.style.cssText = "position: fixed; width: 100px; height: 1px; zoom: 0.5; visibility: hidden";
      document.documentElement.append(probe);
      divides = probe.getBoundingClientRect().width > 75;
      probe.remove();
    }
    return divides ? new DOMRect(box.x * scale, box.y * scale, box.width * scale, box.height * scale) : box;
  };
  // For Effects' library, which opens beside its button (see effects.rs),
  // and the split view's cutouts (see split.rs)
  window.__ligmaToolbarBox = boxOf;
  window.__ligmaToolbarZoom = zoomOf;
  const edge = (side) => `var(--ligma-canvas-${side}, 0px)`;
  const zoom = "var(--ligma-toolbar-zoom, 1)";
  // A bar on end in a corner turns about a corner of its own, then moves
  // back into its place: by its height, which is Figma's 48px, and its
  // length, the 100% of a translation along it
  const CORNERS = {
    "left-top": ["0 0", "48px 0"],
    "left-bottom": ["100% 0", "calc(48px - 100%) 48px"],
    "right-top": ["0 0", "100% 0"],
    "right-bottom": ["100% 0", "0 48px"],
  };
  const PLACE_CSS = `
    html[${ZOOMED}] :is(${MAIN}, ${OVER}) { zoom: ${zoom}; }
    html[${COMPACT}] ${WRAPPER} :is(${ROWS}) { padding-inline: 4px !important; gap: 4px !important; }
    html[${PLACED}^="top"] ${BELT} { top: calc(${edge("top")} + 12px) !important; bottom: auto !important; }
    html[${PLACED}^="top"] ${OVER} { top: calc(100% + 8px) !important; bottom: auto !important; height: auto !important; }
    html[${PLACED}$="-left"] ${BELT} { left: calc(${edge("left")} + 12px) !important; right: auto !important; justify-content: flex-start !important; }
    html[${PLACED}$="-right"] ${BELT} { right: calc(${edge("right")} + 12px) !important; left: auto !important; margin-right: 0 !important; justify-content: flex-end !important; }
    html[${PLACED}$="-left"] ${OVER} { left: 0 !important; right: auto !important; }
    html[${PLACED}$="-right"] ${OVER} { right: 0 !important; left: auto !important; }
    html${ON_END} ${BELT} { top: calc(${edge("top")} + 12px) !important; bottom: calc(${edge("bottom")} + 12px) !important; margin: 0 !important; }
    html[${PLACED}^="left"] ${BELT} { left: calc(${edge("left")} + 12px) !important; right: auto !important; justify-content: flex-start !important; }
    html[${PLACED}^="right"] ${BELT} { right: calc(${edge("right")} + 12px) !important; left: auto !important; justify-content: flex-end !important; }
    html[${PLACED}$="-top"] ${BELT} { align-items: flex-start !important; }
    html[${PLACED}$="-bottom"] ${BELT} { align-items: flex-end !important; }
    html:is([${PLACED}="left"], [${PLACED}="right"]) ${BELT} { width: 0 !important; align-items: center !important; justify-content: center !important; }
    html[${PLACED}="left"] ${BELT} { left: calc(${edge("left")} + 12px + 24px * ${zoom}) !important; }
    html[${PLACED}="right"] ${BELT} { right: calc(${edge("right")} + 12px + 24px * ${zoom}) !important; }
    html${ON_END} ${WRAPPER} { flex: none !important; pointer-events: none !important; }
    html${ON_END} :is(${MAIN}, ${OVER}) { pointer-events: all; }
    html${ON_END} ${MAIN} { rotate: 90deg; }
    ${Object.entries(CORNERS).map(([position, [origin, by]]) => `html[${PLACED}="${position}"] ${MAIN} { transform-origin: ${origin}; translate: ${by}; }`).join("\n")}
    html${ON_END} ${MAIN} :is(button:not([data-tooltip^="set-tool-"]), fieldset) svg { rotate: -90deg; }
    /* Turned, the switch's icons would be over the inputs that take its clicks */
    html${ON_END} ${MAIN} fieldset svg { pointer-events: none; }
    html${ON_END} ${MAIN} [data-testid="Pencil-tool"]::before { rotate: -90deg; }
    html[${PLACED}^="left"] ${MAIN} :is(button[data-testid$="-chevron"], ${PICKER} > span:last-child) svg { rotate: -180deg; }
    html[${PLACED}^="right"] ${MAIN} :is(button[data-testid$="-chevron"], ${PICKER} > span:last-child) svg { rotate: 0deg; }
    html${ON_END} ${OVER} { position: fixed !important; inset: auto !important; height: auto !important; bottom: calc((${edge("bottom")} + 12px) / ${zoom}) !important; }
    html[${PLACED}^="left"] ${OVER} { left: calc((${edge("left")} + 20px + 48px * ${zoom}) / ${zoom}) !important; }
    html[${PLACED}^="right"] ${OVER} { right: calc((${edge("right")} + 20px + 48px * ${zoom}) / ${zoom}) !important; }
    [${ASIDE}] { left: var(--ligma-menu-left) !important; top: var(--ligma-menu-top) !important; }
    html[${PLACED}] [${FOLLOWS}] { left: var(--ligma-actions-left) !important; right: auto !important; margin-inline: 0 !important; }
    html[${PLACED}] [${FOLLOWS}="beside"] { top: var(--ligma-actions-top) !important; bottom: auto !important; }
  `;
  // Tooltips open away from the edge the bar is on, so they don't cover it
  const tipSide = () => (placed().startsWith("top") ? "below" : placed().startsWith("left") ? "right" : placed().startsWith("right") ? "left" : null);
  const TIP_ATTRIBUTES = ["above", "below", "left", "right"].map((side) => `data-tooltip-show-${side}`);
  const retip = (event) => {
    const tool = event.target.closest?.(`${WRAPPER} [data-tooltip], [${TIP}]`);
    if (!tool) return;
    // The bar over it stays level while it's on end
    const side = onEnd() && !tool.closest(MAIN) ? null : tipSide();
    if (!tool.hasAttribute(TIP)) {
      if (!side) return;
      tool.setAttribute(TIP, TIP_ATTRIBUTES.find((name) => tool.getAttribute(name) === "true") ?? "");
    }
    for (const name of TIP_ATTRIBUTES) tool.removeAttribute(name);
    const was = tool.getAttribute(TIP);
    if (side) tool.setAttribute(`data-tooltip-show-${side}`, "true");
    else {
      if (was) tool.setAttribute(was, "true");
      tool.removeAttribute(TIP);
    }
  };
  addEventListener("pointerover", retip, true);
  addEventListener("focusin", retip, true);
  // A menu a bar on end opens, which Figma puts above or below the tool,
  // over the bar: beside the bar instead, level with the tool's group
  const aside = () => {
    const open = document.querySelector(`${MAIN} [aria-expanded="true"][aria-controls]`);
    const popup = open && document.getElementById(open.getAttribute("aria-controls"));
    // Placed by its own style, or, as the mode switch's menu, by a class
    const menu = popup && (popup.closest('[style*="position: absolute"], [style*="position: fixed"]') ?? (/^(absolute|fixed)$/.test(getComputedStyle(popup).position) ? popup : null));
    const main = document.querySelector(MAIN);
    // Figma can use a closed menu's container for another
    unaside(menu);
    if (!menu || !main) return;
    const bar = boxOf(main);
    const { width, height } = menu.getBoundingClientRect();
    const tool = boxOf(open.parentElement ?? open);
    const left = placed().startsWith("left") ? bar.right + 8 : bar.left - 8 - width;
    menu.setAttribute(ASIDE, "");
    menu.style.setProperty("--ligma-menu-left", `${Math.max(8, Math.min(innerWidth - width - 8, left))}px`);
    menu.style.setProperty("--ligma-menu-top", `${Math.max(8, Math.min(innerHeight - height - 8, tool.top))}px`);
  };
  // The panel Actions opens, which Figma puts at the bottom middle: below a
  // bar at the top, beside one on end, level with Actions, or above one in
  // a bottom corner. In the agent toolbar the bar is the panel (see `mark`)
  const follow = () => {
    const panel = document.querySelector('[data-testid="quick-actions-v2"]');
    const main = document.querySelector(MAIN);
    const at = placed();
    if (!panel || !main || at === "bottom" || panel.closest(WRAPPER)) return;
    const bar = boxOf(main);
    const { width, height } = panel.getBoundingClientRect();
    const canvas = watch.canvas?.getBoundingClientRect();
    let left = at.endsWith("-left") ? bar.left : at.endsWith("-right") ? bar.right - width : (bar.left + bar.right - width) / 2;
    let top = bar.bottom + 8;
    if (onEnd()) {
      // Hidden, or in a mode's row not shown, it has no box
      const button = [...main.querySelectorAll('[aria-label="Actions"]')].find((button) => button.offsetParent && getComputedStyle(button).visibility !== "hidden");
      left = at.startsWith("left") ? bar.right + 8 : bar.left - 8 - width;
      top = Math.max((canvas?.top ?? 0) + watch.ruler + 12, Math.min((canvas?.bottom ?? innerHeight) - 12 - height, (button ? boxOf(button) : bar).top));
    }
    panel.setAttribute(FOLLOWS, at.startsWith("bottom") ? "side" : "beside");
    panel.style.setProperty("--ligma-actions-left", `${Math.max(8, Math.min(innerWidth - width - 8, left))}px`);
    panel.style.setProperty("--ligma-actions-top", `${Math.max(8, top)}px`);
  };
  const unaside = (but = null) => {
    for (const menu of document.querySelectorAll(`[${ASIDE}]`)) if (menu !== but) menu.removeAttribute(ASIDE);
  };
  // Figma's own module loader
  const requireFigma = () => {
    let require = null;
    try {
      window.rspackChunk_figma_web_bundler.push([[Symbol("ligma")], {}, (r) => (require = r)]);
    } catch {}
    return require;
  };
  // Whether Figma's rulers show, which it draws in the canvas, along its
  // top and left. Its preferences are looked for a few times at most, as
  // that can read every module
  const RULER = 20;
  const PREFERENCES = /Error\("AppStateTsApi is null"\);return [\w$]+\.[\w$]+\.editorPreferences\(\)/;
  let preferences = null;
  let lookups = 0;
  let lookedUp = -Infinity;
  const rulersShow = () => {
    if (!preferences && lookups < 3 && performance.now() - lookedUp > 2000) {
      lookups++;
      lookedUp = performance.now();
      const require = requireFigma();
      const text = (value) => Function.prototype.toString.call(value);
      const id = Object.keys(require?.m ?? {}).find((id) => PREFERENCES.test(text(require.m[id])));
      try {
        if (id) preferences = Object.values(require(id)).find((value) => typeof value === "function" && PREFERENCES.test(text(value))) ?? null;
      } catch {}
    }
    try {
      return !!preferences?.().renderRulers.getCopy();
    } catch {
      return false;
    }
  };
  // Figma hides the rulers while a panel is dragged wider, so they're read
  // again once the pointer is let go
  let pressed = false;
  addEventListener("pointerdown", () => (pressed = true), { capture: true, passive: true });
  for (const type of ["pointerup", "pointercancel", "blur"]) {
    addEventListener(
      type,
      (event) => {
        // The window's own only: focus also moves as a drag starts
        if (type === "blur" && event.target !== window) return;
        pressed = false;
        if (watch) tick();
      },
      { capture: true, passive: true },
    );
  }
  // The canvas's edges, inside its rulers, for the stylesheet, kept as
  // panels open, close and change size, while the bars are off Figma's
  // place
  let watch = null;
  const edges = () => {
    // The file's, the largest: panels have others. Ligma's own over it can
    // be larger still
    const size = (canvas) => (canvas ? canvas.offsetWidth * canvas.offsetHeight : 0);
    const canvas = [...document.querySelectorAll("canvas")]
      .filter((canvas) => !canvas.closest("[data-ligma-color], [data-ligma-3d], [data-ligma-effects-ui], [data-ligma-heal]"))
      .reduce((best, canvas) => (size(canvas) > size(best) ? canvas : best), null);
    if (canvas !== watch.canvas) {
      watch.resize.disconnect();
      if (canvas) watch.resize.observe(canvas);
      watch.canvas = canvas;
    }
    const box = canvas?.getBoundingClientRect();
    if (!box?.width) return;
    if (!pressed || watch.ruler === null) watch.ruler = rulersShow() ? RULER : 0;
    const root = document.documentElement.style;
    root.setProperty("--ligma-canvas-top", `${box.top + watch.ruler}px`);
    root.setProperty("--ligma-canvas-left", `${box.left + watch.ruler}px`);
    root.setProperty("--ligma-canvas-right", `${innerWidth - box.right}px`);
    root.setProperty("--ligma-canvas-bottom", `${innerHeight - box.bottom}px`);
  };
  // Zooms the bars as compact does, or further for a bar on end longer than
  // the canvas, 12px off its edges
  const fit = () => {
    const usual = state.compact && inDesign() ? ZOOM : 1;
    const main = onEnd() && watch?.canvas && document.querySelector(MAIN);
    const length = main ? boxOf(main).height / scale : 0;
    const room = main ? watch.canvas.getBoundingClientRect().height - watch.ruler - 24 : 0;
    const to = length > 0 && room > 0 ? Math.max(0.5, Math.min(usual, Math.floor((room / length) * 100) / 100)) : usual;
    if (to === scale) return;
    scale = to;
    const root = document.documentElement;
    root.toggleAttribute(ZOOMED, scale !== 1);
    root.style.setProperty("--ligma-toolbar-zoom", scale);
  };
  let frame = 0;
  const tick = () => {
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      if (!watch) return;
      edges();
      mark();
      fit();
      if (onEnd()) aside();
      else unaside();
      follow();
    });
  };
  // Figma's agent toolbar opens Actions in the toolbar itself, a panel
  // that can't stand on end and keeps its list at the bottom middle: it
  // opens in Figma's place
  const PANEL = `${WRAPPER} [data-testid="quick-actions-v2"]`;
  const mark = () => {
    const root = document.documentElement;
    const at = state.position === "bottom" || !inDesign() || document.querySelector(PANEL) ? null : state.position;
    if (root.getAttribute(PLACED) === at) return;
    if (at) root.setAttribute(PLACED, at);
    else root.removeAttribute(PLACED);
  };
  const place = () => {
    const root = document.documentElement;
    root.toggleAttribute(COMPACT, !!state.compact && inDesign());
    const moved = state.position !== "bottom" && inDesign();
    mark();
    if (moved && !watch) {
      watch = { canvas: null, ruler: null, resize: new ResizeObserver(tick), mutations: new MutationObserver(tick) };
      watch.mutations.observe(document, { childList: true, subtree: true });
      addEventListener("resize", tick);
      tick();
    }
    if (!onEnd()) unaside();
    if (!moved && watch) {
      watch.resize.disconnect();
      watch.mutations.disconnect();
      removeEventListener("resize", tick);
      watch = null;
    }
    fit();
  };
  // On Windows and Linux this runs before the page has its root element
  const mount = () => {
    if (style.isConnected) return true;
    const parent = document.head ?? document.documentElement;
    parent?.append(style);
    return !!parent;
  };

  const style = document.createElement("style");
  const restyle = () => {
    const toggles = [];
    if (state.hidden.includes("handoff")) toggles.push(`${TOGGLE}:not(${TO_DESIGN})`);
    if (state.hidden.includes("design")) toggles.push(`${TOGGLE}${TO_DESIGN}`);
    const hidden = toggles.join(", ");
    const drawn = hiddenOf("illustration")
      .filter((key) => DRAWING.includes(key))
      .map((key) => `[class*="drawing_tools--toolWrapper"]:has([data-tooltip="${CSS.escape(key)}"]), :has(> [data-tooltip="${CSS.escape(key)}"])`);
    style.textContent = [
      hidden ? `:is(${hidden}), [class*="mode_toggle_switch_divider--hideIfLast"]:has(+ :is(${hidden})) { display: none !important; }` : "",
      `[${SINGLE_ATTRIBUTE}] + * [data-testid$="-chevron"] { display: none !important; }`,
      // Draw's row only: others have a Pen of the same name
      drawn.length ? `:is(${ROWS}):has([data-tooltip="set-tool-brush"]) :is(${drawn.join(", ")}) { display: none !important; }` : "",
      PLACE_CSS,
    ].join("\n");
    if (mount()) place();
  };
  restyle();
  if (!style.isConnected) {
    new MutationObserver((_, observer) => {
      if (!mount()) return;
      observer.disconnect();
      place();
    }).observe(document, { childList: true });
  }

  // The layout as Figma has it, for Settings to show: read from the props
  // Figma hands its components, above Ligma's wrappers, so with nothing
  // left out or moved
  // The fibers from `node`'s up to the root, those on screen: React keeps
  // two of each, a node's and their parents' can be either, and only those
  // reached from the root down are sure to be the last drawn
  const fibersOf = (node) => {
    const key = node && Object.keys(node).find((name) => name.startsWith("__reactFiber$"));
    const path = [];
    for (let fiber = key ? node[key] : null; fiber; fiber = fiber.return) path.push(fiber);
    let at = path.at(-1)?.stateNode?.current;
    if (!at) return path;
    const drawn = [at];
    for (const fiber of path.slice(0, -1).reverse()) {
      at = at.child;
      while (at && at !== fiber && at !== fiber.alternate) at = at.sibling;
      if (!at) return path;
      drawn.push(at);
    }
    return drawn.reverse();
  };
  // The outermost of the first run of components whose props `has`. The
  // row's mode (`Mode`) sits between Figma's row and Ligma's, whose props
  // keep the slots left out
  const outermost = (fibers, has) => {
    let found = null;
    for (const fiber of fibers) {
      const props = fiber.memoizedProps;
      if (props && typeof props === "object" && has(props)) found = props;
      else if (found && !(Mode && (fiber.type === Mode || fiber.type === Mode.Provider))) break;
    }
    return found;
  };
  const text = (get) => {
    try {
      return String(get() ?? "");
    } catch {
      return "";
    }
  };
  const fromConfig = (config) => ({
    key: config.recordingKey,
    name: typeof config.text === "string" ? config.text : text(() => config.getText?.(false)),
    icon: config.icon ?? (() => config.getIcon?.({ numUnreadComments: 0, isActive: false })),
  });
  // The tools of a slot whose names and pictures come from the page, while
  // it's hidden. Ligma keeps the pictures it has
  const HIDDEN_NAMES = { toolDefault: "Move", toolHand: "Hand tool", toolScale: "Scale", "set-tool-pen": "Pen", "set-tool-brush": "Brush", "set-tool-pencil": "Pencil" };
  const hiddenTools = (keys, mode) => {
    const hidden = hiddenOf(ownMode(mode));
    return keys.every((key) => hidden.includes(key)) ? keys.map((key) => ({ key, name: HIDDEN_NAMES[key] })) : null;
  };
  // The tools of the row's element `element`, in `mode`'s toolbar, or null
  // if they can't be read
  const toolsOf = (element, row, mode) => {
    const props = element.props;
    if (Array.isArray(props.tools)) return props.tools.filter((tool) => !tool.hidden).map(fromConfig);
    if (props.config) return [fromConfig(props.config)];
    if (props.toolbeltMode !== undefined) {
      const chevron = row.querySelector('[data-testid="SelectTools-chevron"]');
      const group = outermost(fibersOf(chevron), (p) => Array.isArray(p.items) && "toolGroupId" in p);
      if (group) return group.items.filter((tool) => !tool.hidden).map(fromConfig);
      // Dev Mode's Move is a tool of its own
      const single = [...row.querySelectorAll("button")].map((button) => outermost(fibersOf(button), (p) => p.config)).find((props) => props?.config.recordingKey === "toolDefault");
      return single ? [fromConfig(single.config)] : hiddenTools(slotOf(element).tools, mode);
    }
    // Draw's drawing tools are pictures: a tool, and over it its color
    if (drawing(element)) {
      const tools = DRAWING.map((key) => {
        // Since 2026-12-20 its wrapper has no class of its own
        const wrapper = row.querySelector(`[class*="drawing_tools--toolWrapper"]:has([data-tooltip="${key}"])`) ?? row.querySelector(`[data-tooltip="${key}"]`)?.parentElement;
        const images = [...(wrapper?.querySelectorAll("img") ?? [])].map((img) => img.src).filter((src) => src.startsWith("https://static.figma.com/"));
        return wrapper && { key, name: key.replace("set-tool-", "").replace(/^./, (c) => c.toUpperCase()), images };
      });
      return tools.every(Boolean) ? tools : hiddenTools(DRAWING, mode);
    }
    // Since 2026-12-21 its icon can animate, which can't be drawn, around
    // the plain one, `idleIcon`
    if (props.toolId === "QUICK_ACTIONS") return [{ key: "actions", name: String(props.tooltipText ?? "Actions"), icon: props.icon?.props?.idleIcon ?? props.icon }];
    // Comment's tooltip counts unread comments
    const name = String(props.tooltipText ?? "");
    return [{ key: "toolComment", name: /\d/.test(name) ? "Comment" : name, icon: props.icon }];
  };
  // Each toolbar's slots, by the mode it's for: Design's (which Motion
  // shows too), Draw's and Dev Mode's, those that can be read
  const readToolbars = () => {
    const toolbars = {};
    const rows = [...document.querySelectorAll(ROWS)].map((row) => {
      const fibers = fibersOf(row);
      const props = outermost(fibers, (p) => "editorTheme" in p && "children" in p);
      // The mode its parent draws it for, where Figma hands it one
      const mode = fibers.slice(0, 8).find((fiber) => typeof fiber.memoizedProps?.toolbeltMode === "string")?.memoizedProps.toolbeltMode;
      const elements = toolbarOf(props?.children)?.props.children ?? [];
      return [row, elements, mode ?? figmaModeOf(elements, props?.editorTheme)];
    });
    // The toolbar on screen first, for Comment's tool id
    for (const [, elements] of rows) elements.forEach(slotOf);
    rows: for (const [row, elements, mode] of rows) {
      if (!elements.some(slotOf) || toolbars[mode]) continue;
      const slots = [];
      for (const element of elements) {
        const slot = slotOf(element);
        if (!slot) continue;
        const tools = toolsOf(element, row, mode)?.filter((tool) => typeof tool.key === "string");
        if (!tools?.length) continue rows;
        let id = slot.id;
        while (slots.some((other) => other.id === id)) id += "+";
        slots.push({ id, tools });
      }
      if (slots.length) toolbars[mode] = slots;
    }
    return toolbars;
  };
  const SWITCHES = '[data-testid="toolbelt-mode-segmented-control"], [class*="toolbelt_mode_segmented_control--container"], [data-testid="design-toolbelt-mode-picker"]';
  const switchProps = () => outermost(fibersOf(document.querySelector(SWITCHES)), (p) => Array.isArray(p.modes) && "activeMode" in p);
  const readModes = () => switchProps()?.modes.map((item) => ({ mode: item.mode, name: String(item.label ?? item.mode), icon: item.icon })) ?? null;

  // React, for drawing icons, from Figma's own modules if no wrapper has
  // been handed it. Looked for a few times at most, as it reads them all
  let searches = 0;
  const findReact = () => {
    if (React || searches >= 3) return React;
    searches++;
    const require = requireFigma();
    for (const id in require?.m ?? {}) {
      const source = Function.prototype.toString.call(require.m[id]);
      if (source.length > 40000 || !source.includes("useSyncExternalStore") || !source.includes("forwardRef") || !source.includes("createElement")) continue;
      try {
        const exports = require(id);
        if (exports?.useSyncExternalStore && exports.createElement) return (React = exports);
      } catch {}
    }
    return null;
  };
  // An icon's markup: its components called with hooks that hand back
  // their first values, as icons only read context and memoize
  const KEEP_CASE = new Set(["viewBox", "preserveAspectRatio", "gradientUnits", "gradientTransform", "patternUnits", "maskUnits", "clipPathUnits", "stdDeviation"]);
  const escape = (value) => String(value).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/"/g, "&quot;");
  const markup = (react) => {
    const internals = react.__SECRET_INTERNALS_DO_NOT_USE_OR_YOU_WILL_BE_FIRED?.ReactCurrentDispatcher;
    const client = react.__CLIENT_INTERNALS_DO_NOT_USE_OR_WARN_USERS_THEY_CANNOT_UPGRADE;
    const hooks = {
      readContext: (context) => context._currentValue,
      use: (value) => value?._currentValue ?? value,
      useContext: (context) => context._currentValue,
      useState: (initial) => [typeof initial === "function" ? initial() : initial, () => {}],
      useReducer: (reducer, initial, init) => [init ? init(initial) : initial, () => {}],
      useMemo: (make) => make(),
      useCallback: (callback) => callback,
      useRef: (current) => ({ current }),
      useEffect() {},
      useLayoutEffect() {},
      useInsertionEffect() {},
      useImperativeHandle() {},
      useDebugValue() {},
      useId: () => "ligma",
      useSyncExternalStore: (_, get) => get(),
      useTransition: () => [false, (run) => run()],
      useDeferredValue: (value) => value,
    };
    const draw = (node, depth) => {
      if (node == null || typeof node === "boolean") return "";
      if (typeof node === "string" || typeof node === "number") return escape(node);
      if (Array.isArray(node)) return node.map((child) => draw(child, depth)).join("");
      let type = node.type;
      while (type && typeof type === "object" && (type.type || type.render)) type = type.type ?? type.render;
      const props = node.props ?? {};
      if (typeof type === "function") {
        if (depth > 8) return "";
        if (internals) {
          const before = internals.current;
          internals.current = hooks;
          try {
            return draw(type(props, null), depth + 1);
          } finally {
            internals.current = before;
          }
        }
        if (client) {
          const before = client.H;
          client.H = hooks;
          try {
            return draw(type(props, null), depth + 1);
          } finally {
            client.H = before;
          }
        }
        return "";
      }
      if (typeof type !== "string") return draw(props.children, depth);
      const attributes = Object.entries(props)
        .filter(([name, value]) => name !== "children" && (typeof value === "string" || typeof value === "number"))
        .map(([name, value]) => ` ${name === "className" ? "class" : KEEP_CASE.has(name) ? name : name.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)}="${escape(value)}"`)
        .join("");
      return `<${type}${attributes}>${draw(props.children, depth)}</${type}>`;
    };
    return (icon) => {
      try {
        return draw(typeof icon === "function" ? icon() : icon, 0);
      } catch {
        return "";
      }
    };
  };

  // A short stand-in for `value`, to tell it from others
  const signature = (value) => {
    let [a, b] = [0xdeadbeef, 0x41c6ce57];
    for (const c of JSON.stringify(value)) {
      a = Math.imul(a ^ c.codePointAt(0), 2654435761);
      b = Math.imul(b ^ c.codePointAt(0), 1597334677);
    }
    return `${(a >>> 0).toString(36)}-${(b >>> 0).toString(36)}`;
  };
  // An icon as its component's source and props, to tell a changed one
  // without drawing it, which takes React
  const outline = (node) => {
    if (!node || typeof node !== "object") return node ?? null;
    if (Array.isArray(node)) return node.map(outline);
    let type = node.type;
    while (type && typeof type === "object" && (type.type || type.render)) type = type.type ?? type.render;
    const { children, ...props } = node.props ?? {};
    return [String(type), Object.entries(props).filter(([, value]) => typeof value === "string" || typeof value === "number"), outline(children)];
  };
  const outlined = (icon) => {
    try {
      return outline(typeof icon === "function" ? icon() : icon);
    } catch {
      return null;
    }
  };
  // Tells Ligma the toolbars that differ from what Ligma has, and the modes
  // when the switch is on screen to read them from. Again until Ligma says
  // it has them (`__ligmaToolbarKnown`), a few times at most
  let sends = 0;
  let resend = 0;
  // What this page last sent, and what of it Ligma didn't keep: a file
  // that can only be viewed isn't reported again
  let sent = {};
  const declined = new Set();
  // What it sent with icons it couldn't draw, tried once a page
  const blanks = new Set();
  const report = () => {
    if (!inDesign()) return true;
    const toolbars = readToolbars();
    if (!toolbars.design) return false;
    const sketch = (tools) => tools.map((tool) => [tool.key ?? tool.mode, tool.name, tool.images ?? outlined(tool.icon)]);
    const changed = Object.entries(toolbars)
      .map(([mode, slots]) => [mode, slots, signature(slots.map((slot) => [slot.id, sketch(slot.tools)]))])
      .filter(([mode, , sig]) => sig !== known.tools[mode] && !blanks.has(sig));
    if (changed.some(([mode, , sig]) => mode === "design" && declined.has(sig))) return true;
    let modes = readModes();
    const modesSig = modes && signature(sketch(modes));
    if (modesSig === known.modes || blanks.has(modesSig)) modes = null;
    if (!modes && !changed.length) return true;
    // Reads all of Figma's modules, so only with something to draw
    const react = findReact();
    if (!react || sends >= 5) return true;
    const draw = markup(react);
    // One that can't be drawn yet is tried again the next time
    let blank = "";
    const icon = (from) => {
      const drawn = draw(from);
      if (from && !drawn) blank = "?";
      return drawn;
    };
    const layout = { sigs: {}, toolbars: {} };
    for (const [mode, slots, sig] of changed) {
      blank = "";
      layout.toolbars[mode] = slots.map((slot) => ({
        id: slot.id,
        tools: slot.tools.map((tool) => (tool.images ? { key: tool.key, name: tool.name, images: tool.images } : { key: tool.key, name: tool.name, icon: icon(tool.icon) })),
      }));
      layout.sigs[mode] = sig + blank;
    }
    if (modes) {
      blank = "";
      layout.modes = modes.map((item) => ({ mode: item.mode, name: item.name, icon: icon(item.icon) }));
      layout.modesSig = modesSig + blank;
    }
    sends++;
    sent = layout.sigs;
    signal("/layout", JSON.stringify(layout));
    clearTimeout(resend);
    resend = setTimeout(report, 3000);
    return true;
  };
  // From Ligma, once it has saved a report, `mine` if this page's
  window.__ligmaToolbarKnown = (next, mine) => {
    learn(next);
    if (!mine) return;
    if (known.modes?.endsWith("?")) blanks.add(known.modes.slice(0, -1));
    for (const [mode, sig] of Object.entries(sent)) {
      const plain = sig.replace("?", "");
      if (known.tools[mode] !== sig) declined.add(plain);
      else if (sig !== plain) blanks.add(plain);
    }
    sent = {};
    sends = 0;
    clearTimeout(resend);
  };
  // Once the toolbar's drawn, and each time the tab's shown again
  let tries = 0;
  let soon = setTimeout(() => reportSoon(), 2000);
  const reportSoon = () => {
    if (report() || ++tries > 30) return;
    soon = setTimeout(reportSoon, 2000);
  };

  // What a reload would lose: an effect open or about to be made again, an
  // AI action, a 3D model or an image's colors being changed, an AI tool's
  // answer, a comment or a field being written in, and a plugin's window,
  // whose frame is there without a size while none is open
  let entered = null;
  addEventListener("focusin", ({ target }) => (entered = target.matches?.("input:not(.focus-target)") ? [target, target.value] : null), true);
  const writing = () => {
    const field = document.activeElement;
    if (field && field === entered?.[0]) return field.value !== entered[1];
    return !!field?.matches('textarea, [contenteditable]:not([contenteditable="false"], .focus-target)') && !!(field.value ?? field.textContent).trim();
  };
  const working = () => writing() || document.getElementById("plugin-iframe-in-modal")?.offsetWidth > 0 || ["__ligmaEffectsBusy", "__ligmaAiBusy", "__ligma3dBusy", "__ligmaColorBusy"].some((busy) => window[busy]?.()) || !!window.__ligmaMcp?.owes();
  // Changed the layout after the toolbar loaded: reload, once the tab is
  // shown, Figma has no edits still saving and nothing's being worked on.
  // `calm` the second time in a row, as effects take a moment to notice
  // their original changed
  let reloading = false;
  let waiting = 0;
  const reloadWhenReady = (calm = false) => {
    clearTimeout(waiting);
    if (reloading || !custom() || !inDesign() || document.visibilityState !== "visible") return;
    if (!fileDrawn() || (window.__ligmaCanRest && !window.__ligmaCanRest()) || working()) {
      waiting = setTimeout(reloadWhenReady, 1000);
      return;
    }
    if (needless()) {
      const left = leaving;
      leaving = [];
      leave(left);
      return;
    }
    if (!calm) {
      waiting = setTimeout(() => reloadWhenReady(true), 400);
      return;
    }
    reloading = true;
    try {
      sessionStorage.setItem(LEAVE_KEY, JSON.stringify(leaving));
    } catch {}
    location.reload();
  };
  // Too late for a module, once it has loaded without being wrapped
  let arrived = false;
  const late = () => (arrived ||= [TOOLBELT, MODULE, ROW, GROUP].some((match) => window.__ligmaModules.arrived(match)));
  // Whether the tools are other than Figma has them. Ligma's Effects
  // button is placed with nothing wrapped
  const toolsChanged = () => {
    const toolbars = readToolbars();
    return Object.entries(state.layouts).some(([mode, layout]) => {
      if (layout?.hidden?.some((key) => key !== EFFECTS_KEY)) return true;
      const order = (layout?.order ?? []).filter((id) => id !== EFFECTS);
      const ids = toolbars[mode === "metronome" ? "design" : mode]?.map((slot) => slot.id);
      return order.length > 0 && (!ids || arrange(ids, order).join() !== ids.join());
    });
  };
  // Wrapping would change nothing here: the older switch needs it only for
  // tools, and other editors not at all
  const needless = () => {
    if (!inDesign()) return true;
    const drawn = document.querySelector(SWITCHES);
    const olderSwitch = !!document.querySelector(TOGGLE) && !drawn;
    // Its button in the toolbar's bar, outside the rows, Move's place of its
    // own and the switch
    const agent = () => !drawn || [...document.querySelectorAll(`${MAIN} button`)].some((button) => !button.closest(`:is(${ROWS}, ${SWITCHES}, [data-testid="toolbelt-pinned-selection-tools"])`));
    const switchChanged = state.hidden.length || state.modeOrder.length || (state.modeSwitch !== "figma" && (!drawn || (state.modeSwitch === "menu") !== drawn.matches(PICKER))) || (!state.agent && agent());
    return (olderSwitch || !switchChanged) && !toolsChanged();
  };

  const apply = (next) => {
    next = normal(next);
    const was = state;
    const changed = ["hidden", "modeOrder", "layouts", "modeSwitch", "agent"].some((key) => JSON.stringify(next[key]) !== JSON.stringify(was[key]));
    const newly = next.hidden.filter((mode) => !was.hidden.includes(mode));
    state = next;
    // Shown again before the page reloaded, a mode isn't left after
    leaving = leaving.filter((mode) => state.hidden.includes(mode));
    // Where the bars sit and how big is all stylesheet, with nothing to
    // wrap or reload for
    if (next.position !== was.position || next.compact !== was.compact) restyle();
    if (!changed) return;
    restyle();
    redraw();
    if (newly.length) {
      // Left now, unless there's no switch yet, or the page reloads first to
      // wrap the toolbar: then as it's drawn
      if ((shown || document.querySelector(TOGGLE)) && (patched || !late() || needless())) leave(newly);
      else if (inDesign()) {
        leaving = [...new Set([...leaving, ...newly])];
        leaveByToggle();
      }
    }
    if (!custom() || patched) return;
    if (late()) reloadWhenReady();
    else install();
  };
  // Draws the toolbar again, for the lasso's setting (see lasso.rs)
  window.__ligmaToolbarRedraw = redraw;
  // Where Ligma's Effects button goes (see effects.rs), a slot of Design's
  // toolbar (and Motion's) of its own, after Actions unless moved: `{
  // hidden }`, or `{ parent, after }`, the element it follows, null to go
  // first. Read whether or not the layout is Figma's: Figma's agent
  // toolbar draws Dev Mode's Actions first. Undefined if the toolbar can't
  // be read, for it to go after Actions
  window.__ligmaToolbarEffects = () => {
    for (const row of document.querySelectorAll(ROWS)) {
      const props = outermost(fibersOf(row), (p) => "editorTheme" in p && "children" in p);
      const toolbar = toolbarOf(props?.children);
      const elements = toolbar?.props.children;
      if (!elements || figmaModeOf(elements, props.editorTheme) !== "design") continue;
      const mode = modeOf(elements, props.editorTheme);
      const hidden = hiddenOf(mode);
      if (hidden.includes(EFFECTS_KEY)) return { hidden: true };
      const slots = new Map();
      for (const element of elements) {
        const slot = slotOf(element);
        let id = slot?.id;
        while (id && slots.has(id)) id += "+";
        if (id) slots.set(id, slot);
      }
      const ids = [...slots.keys()];
      ids.splice(ids.includes("Actions") ? ids.indexOf("Actions") + 1 : ids.length, 0, EFFECTS);
      const order = arrange(ids, orderOf(mode));
      const parent = row.querySelector(`div.${String(toolbar.props.className).trim().split(/\s+/).map((name) => CSS.escape(name)).join(".")}`);
      const [fiber] = fibersOf(parent);
      if (!parent || !fiber) return undefined;
      // The last element drawn for the slot shown before it
      const nodes = (child) => {
        const found = [];
        for (let next = child; next; next = next.sibling) {
          if (next.stateNode instanceof Element) found.push(next.stateNode);
          else found.push(...nodes(next.child));
        }
        return found;
      };
      const drawn = new Map();
      const seen = new Set();
      for (let child = fiber.child; child; child = child.sibling) {
        // In the row itself, not a menu drawn elsewhere
        const last = nodes(child.child ?? null)
          .concat(child.stateNode instanceof Element ? [child.stateNode] : [])
          .filter((node) => node.parentElement === parent)
          .at(-1);
        // Slots are keyed by their ids once moved, and told by their props
        // while in Figma's order
        let id = child.key ?? slotOf({ type: child.elementType, props: child.memoizedProps })?.id;
        while (id && seen.has(id)) id += "+";
        seen.add(id);
        if (id && last) drawn.set(id, last);
      }
      for (let i = order.indexOf(EFFECTS) - 1; i >= 0; i--) {
        const slot = slots.get(order[i]);
        if (!slot || slot.tools.every((tool) => hidden.includes(tool))) continue;
        const after = drawn.get(order[i]);
        // A slot that can't be found: after Actions, as without a layout
        return after ? { parent, after } : undefined;
      }
      return { parent, after: null };
    }
    return undefined;
  };
  // From Ligma, when the setting changes
  window.__ligmaToolbarModes = (next) => {
    if (next.known) learn(next.known);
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
  // Figma can open a design file, or leave one, without loading the page
  // again, and only Design files are changed
  const fileOf = () => (inDesign() ? location.pathname.split("/")[2] : null);
  let file = fileOf();
  const moved = () => {
    const next = fileOf();
    if (next === file) return;
    const other = (next === null) !== (file === null);
    file = next;
    if (other) {
      restyle();
      redraw();
    }
    // Hidden before this file opened, a mode isn't left
    leaving = [];
    if (next === null) return;
    declined.clear();
    sends = 0;
    tries = 0;
    clearTimeout(soon);
    // The file before can still be drawn
    soon = setTimeout(() => {
      if (custom() && !patched && late()) reloadWhenReady();
      reportSoon();
    }, 2000);
  };
  for (const name of ["pushState", "replaceState"]) {
    const own = history[name];
    history[name] = function (...args) {
      const result = own.apply(this, args);
      moved();
      return result;
    };
  }
  addEventListener("popstate", moved);
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState !== "visible") return;
    sync();
    if (custom() && !patched && late()) reloadWhenReady();
    sends = 0;
    report();
  });
  if (custom()) install();
  leaveByToggle();
})()"##;

/// The layout set in Settings, as `PAGE_JS` takes it: the modes hidden and
/// their order, by Figma's names for them, and each mode's toolbar
#[derive(Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Layout {
    hidden: Vec<&'static str>,
    mode_order: Vec<String>,
    layouts: BTreeMap<String, ToolbarLayout>,
    /// Where the toolbars sit, one of `POSITIONS`, and whether they're
    /// compact
    position: &'static str,
    compact: bool,
    /// The mode switch, one of `MODE_SWITCHES`, and whether the Agent
    /// button shows
    mode_switch: &'static str,
    agent: bool,
}

/// The mode switch as Figma draws it for the account, side by side, or as
/// a menu
const MODE_SWITCHES: [&str; 3] = ["figma", "switch", "menu"];

/// The places the toolbars can sit, the first Figma's own. Those starting
/// "left" or "right" stand them on end at that side, in its middle or at
/// one end
const POSITIONS: [&str; 12] = ["bottom", "top", "left", "right", "bottom-left", "bottom-right", "top-left", "top-right", "left-top", "left-bottom", "right-top", "right-bottom"];

static LAYOUT: Mutex<Option<Layout>> = Mutex::new(None);
/// and when it last changed, for `PAGE_JS` to tell it from older ones in
/// `localStorage`. Launch counts as a change
static REV: AtomicU64 = AtomicU64::new(0);

/// The toolbars as files' pages last reported them (see `report` in
/// `PAGE_JS`), kept in `toolbar.json`: each mode's slots, and the modes,
/// with the signatures pages tell them apart by
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Reported {
    sigs: BTreeMap<String, String>,
    toolbars: BTreeMap<String, Vec<Slot>>,
    modes_sig: Option<String>,
    modes: Option<Vec<Mode>>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Slot {
    id: String,
    tools: Vec<Tool>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Tool {
    key: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    /// In place of an icon, Draw's pictures of it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    images: Option<Vec<String>>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Mode {
    mode: String,
    name: String,
    #[serde(default)]
    icon: String,
}

impl Tool {
    fn drawn(&self) -> bool {
        self.icon.as_ref().is_some_and(|icon| !icon.is_empty()) || self.images.as_ref().is_some_and(|images| !images.is_empty())
    }
}

impl Reported {
    /// `text` as a report, only of Figma's own modes, so what's kept can't
    /// grow past one toolbar for each
    fn parse(text: &str) -> Option<Self> {
        let mut reported: Self = serde_json::from_str(text).ok()?;
        let is_mode = |name: &str| MODES.iter().any(|&(_, _, mode)| mode == name);
        reported.sigs.retain(|mode, _| is_mode(mode));
        reported.toolbars.retain(|mode, _| is_mode(mode));
        if let Some(modes) = &mut reported.modes {
            modes.retain(|item| is_mode(&item.mode));
        }
        Some(reported)
    }

    /// Takes `report`: pages report the toolbars that changed, and the
    /// modes only with the switch on screen. A tool or mode reported without
    /// a picture keeps the one it had. A file that can only be viewed has few
    /// tools, and maybe modes, which don't take the place of an editable one's
    fn merge(&mut self, mut report: Self) {
        let edits = |slots: &Vec<Slot>| slots.iter().any(|slot| matches!(slot.id.as_str(), "FrameTools" | "ShapeTools" | "PenTools"));
        if report.toolbars.get("design").is_some_and(|slots| !edits(slots)) && self.toolbars.get("design").is_some_and(edits) {
            return;
        }
        for (mode, slots) in &mut report.toolbars {
            let had: Vec<&Tool> = self.toolbars.get(mode).into_iter().flatten().flat_map(|slot| &slot.tools).collect();
            for tool in slots.iter_mut().flat_map(|slot| &mut slot.tools).filter(|tool| !tool.drawn()) {
                if let Some(had) = had.iter().find(|had| had.key == tool.key) {
                    *tool = (*had).clone();
                }
            }
        }
        self.sigs.extend(report.sigs);
        self.toolbars.extend(report.toolbars);
        if report.modes_sig.is_some() {
            let had = self.modes.iter().flatten();
            for item in report.modes.iter_mut().flatten().filter(|item| item.icon.is_empty()) {
                if let Some(had) = had.clone().find(|had| had.mode == item.mode) {
                    item.icon.clone_from(&had.icon);
                }
            }
            self.modes_sig = report.modes_sig;
            self.modes = report.modes;
        }
    }

    /// The signatures, for pages to tell what Ligma has
    fn known(&self) -> serde_json::Value {
        serde_json::json!({ "tools": self.sigs, "modes": self.modes_sig })
    }
}

static REPORTED: Mutex<Option<Reported>> = Mutex::new(None);
/// Set while `REPORTED` couldn't be saved, so pages report it again
static UNSAVED: AtomicBool = AtomicBool::new(false);

/// What `PAGE_JS` puts in its requests, new each launch. A plugin's frame
/// can load `SIGNAL_HOST` too, but can't read this
static TOKEN: LazyLock<String> = LazyLock::new(crate::mcp_bridge::new_id);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}

fn layout(settings: &Settings) -> Layout {
    Layout {
        hidden: [
            (settings.show_draw_mode, "illustration"),
            (settings.show_design_mode, "design"),
            (settings.show_motion_mode, "metronome"),
            (settings.show_dev_mode, "handoff"),
        ]
        .into_iter()
        .filter_map(|(shown, mode)| (!shown).then_some(mode))
        .collect(),
        mode_order: settings.mode_order.clone(),
        layouts: settings.toolbar_layouts.clone(),
        position: POSITIONS.into_iter().find(|&position| position == settings.toolbar_position).unwrap_or(POSITIONS[0]),
        compact: settings.toolbar_compact,
        mode_switch: MODE_SWITCHES.into_iter().find(|&switch| switch == settings.toolbar_mode_switch).unwrap_or(MODE_SWITCHES[0]),
        agent: settings.toolbar_agent,
    }
}

fn state() -> String {
    let mut state = serde_json::to_value(LAYOUT.lock().unwrap().clone().unwrap_or_default()).unwrap();
    state["rev"] = REV.load(Ordering::Relaxed).into();
    let saved = REPORTED.lock().unwrap().clone().filter(|_| !UNSAVED.load(Ordering::Relaxed));
    state["known"] = saved.unwrap_or_default().known();
    state.to_string()
}

fn reported_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path().app_config_dir().ok().map(|dir| dir.join("toolbar.json"))
}

/// Call at launch, before any tab
pub fn init(app: &AppHandle, settings: &Settings) {
    *LAYOUT.lock().unwrap() = Some(layout(settings));
    REV.store(now(), Ordering::Relaxed);
    let reported = reported_path(app)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| Reported::parse(&text));
    *REPORTED.lock().unwrap() = reported;
}

/// `PAGE_JS`, for a new Figma tab
pub fn page_js() -> String {
    PAGE_JS.replace("__LIGMA_TOOLBAR_TOKEN__", &TOKEN).replace("__LIGMA_TOOLBAR_MODES__", &state())
}

/// Origin of the links `PAGE_JS` opens to ask for the menu and to report
/// the layout
pub const SIGNAL_HOST: &str = "toolbar.ligma.invalid";

/// The menu's items, in Figma's order: their actions, text and Figma's
/// names for them
const MODES: [(&str, &str, &str); 4] = [
    ("draw", "Draw", "illustration"),
    ("design", "Design", "design"),
    ("motion", "Motion", "metronome"),
    ("dev", "Dev Mode", "handoff"),
];

/// `MODES` in `order`, those it leaves out after the one before them in
/// Figma's order, or first, as `arrange` in `PAGE_JS` puts them
fn arranged_modes(order: &[String]) -> Vec<(&'static str, &'static str, &'static str)> {
    let mut placed: Vec<_> = Vec::new();
    for mode in order.iter().filter_map(|name| MODES.iter().find(|mode| mode.2 == name)) {
        if !placed.contains(mode) {
            placed.push(*mode);
        }
    }
    for (i, mode) in MODES.iter().enumerate() {
        if !placed.contains(mode) {
            let after = MODES[..i].iter().rev().find_map(|before| placed.iter().position(|mode| mode == before));
            placed.insert(after.map_or(0, |at| at + 1), *mode);
        }
    }
    placed
}

/// The setting that shows mode `action` (see `MODES`)
fn shows<'a>(settings: &'a mut Settings, action: &str) -> Option<&'a mut bool> {
    match action {
        "draw" => Some(&mut settings.show_draw_mode),
        "design" => Some(&mut settings.show_design_mode),
        "motion" => Some(&mut settings.show_motion_mode),
        "dev" => Some(&mut settings.show_dev_mode),
        _ => None,
    }
}

/// A right-click on the switch in tab `tab`: opens the menu of modes, in
/// the switch's order. Or a page's report of the layout. Not from within
/// the webview's own callback, which is still deciding on the page
pub fn on_signal(app: &AppHandle, tab: u32, url: &Url) {
    let value = |key: &str| url.query_pairs().find(|(name, _)| name == key).map(|(_, value)| value.into_owned());
    if value("token").as_deref() != Some(TOKEN.as_str()) {
        return;
    }
    match url.path() {
        "/menu" => {
            let app = app.clone();
            std::thread::spawn(move || {
                let mut settings = crate::settings::current(&app);
                let modes = arranged_modes(&settings.mode_order);
                let items = modes.iter().map(|&(action, text, _)| Some((action, text))).collect();
                let checked = modes
                    .iter()
                    .map(|&(action, _, _)| action)
                    .filter(|action| shows(&mut settings, action).is_some_and(|shown| *shown))
                    .collect();
                let _ = crate::tab_menu::show(&app, tab, items, crate::tab_menu::Extras { checked: Some(checked), ..Default::default() }, on_pick);
            });
        }
        "/layout" => {
            let Some(report) = value("data").filter(|data| data.len() <= 1 << 20).and_then(|data| Reported::parse(&data)) else {
                log::warn!("A page's report of the toolbar couldn't be read");
                return;
            };
            let app = app.clone();
            std::thread::spawn(move || take_report(&app, tab, report));
        }
        _ => {}
    }
}

/// Keeps `report`, shows it in Settings and, once it's saved, tells the
/// tabs. `tab`, which sent it, otherwise sends it again
fn take_report(app: &AppHandle, tab: u32, report: Reported) {
    // Until it's sent on, so an older one isn't shown over a newer one
    static SENDING: Mutex<()> = Mutex::new(());
    let _sending = SENDING.lock().unwrap();
    // Locked while saving, so an older report isn't saved over a newer one
    let mut reported = REPORTED.lock().unwrap();
    let merged = reported.get_or_insert_default();
    merged.merge(report);
    let merged = merged.clone();
    let text = serde_json::to_string(&merged).unwrap();
    let saved = reported_path(app).ok_or_else(|| "no config folder".to_string()).and_then(|path| std::fs::write(path, &text).map_err(|error| error.to_string()));
    UNSAVED.store(saved.is_err(), Ordering::Relaxed);
    drop(reported);
    if let Some(window) = app.get_webview_window(crate::settings::WINDOW) {
        let _ = window.eval(format!("window.applyToolbarLayout?.({text})"));
    }
    match saved {
        Ok(()) => {
            // The others too, to report theirs again when it differs
            for (id, webview) in crate::tabs::scriptable_tabs_with_ids(app) {
                let _ = webview.eval(format!("window.__ligmaToolbarKnown?.({}, {})", merged.known(), id == tab));
            }
        }
        Err(error) => log::error!("Couldn't save the toolbar's layout: {error}"),
    }
}

/// Turns the mode picked in the menu on or off. On a thread, as the
/// settings may be changing
fn on_pick(app: &AppHandle, _tab: u32, action: &str) {
    let (app, action) = (app.clone(), action.to_owned());
    std::thread::spawn(move || {
        let changed = crate::settings::update_blocking(&app, |settings| {
            let shown = shows(settings, &action);
            let found = shown.is_some();
            if let Some(shown) = shown {
                *shown = !*shown;
            }
            found
        });
        match changed {
            Ok(Some(settings)) => crate::settings::show_in_window(&app, &settings),
            Ok(None) => {}
            Err(error) => log::error!("Couldn't save settings: {error}"),
        }
    });
}

/// The toolbar as last reported, for the settings window to draw
#[tauri::command]
pub async fn get_toolbar_layout(webview: Webview) -> Option<serde_json::Value> {
    if !crate::settings::from_settings_window(&webview) {
        return None;
    }
    REPORTED.lock().unwrap().as_ref().and_then(|reported| serde_json::to_value(reported).ok())
}

/// Sends changed settings to every loaded tab
pub fn apply_settings(app: &AppHandle, settings: &Settings) {
    let layout = layout(settings);
    if std::mem::replace(&mut *LAYOUT.lock().unwrap(), Some(layout.clone())) == Some(layout) {
        return;
    }
    REV.store(now(), Ordering::Relaxed);
    let script = format!("window.__ligmaToolbarModes?.({})", state());
    for webview in crate::tabs::scriptable_tabs(app) {
        let _ = webview.eval(&script);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(mode: &str, name: &str) -> String {
        serde_json::json!({
            "sigs": { mode: name },
            "toolbars": { mode: [{ "id": "FrameTools", "tools": [{ "key": "toolFrame", "name": name, "icon": "<svg/>" }] }] },
        })
        .to_string()
    }

    #[test]
    fn a_report_keeps_only_figmas_modes() {
        assert_eq!(Reported::parse(&report("design", "Frame")).unwrap().toolbars.len(), 1);
        let other = Reported::parse(&report("made-up", "Frame")).unwrap();
        assert!(other.toolbars.is_empty() && other.sigs.is_empty());
    }

    #[test]
    fn a_report_of_another_shape_is_turned_down() {
        for toolbars in [r#"{"design":{}}"#, r#"{"design":[{"id":"a","tools":[{"key":null,"name":"A"}]}]}"#, r#"{"design":[{"id":1,"tools":[]}]}"#] {
            assert!(Reported::parse(&format!(r#"{{"toolbars":{toolbars}}}"#)).is_none(), "{toolbars}");
        }
    }

    #[test]
    fn a_report_replaces_only_what_it_names() {
        let mut kept = Reported::parse(&report("design", "Frame")).unwrap();
        kept.modes_sig = Some("modes".into());
        kept.merge(Reported::parse(&report("handoff", "Spec")).unwrap());
        assert_eq!(kept.toolbars.len(), 2);
        assert_eq!(kept.modes_sig.as_deref(), Some("modes"));
        assert_eq!(kept.known()["tools"]["design"], "Frame");
    }

    #[test]
    fn a_file_only_viewed_leaves_an_editable_ones_tools() {
        let slots = |ids: &[&str]| {
            let slots: Vec<_> = ids.iter().map(|id| serde_json::json!({ "id": id, "tools": [{ "key": id, "name": id }] })).collect();
            Reported::parse(&serde_json::json!({ "sigs": { "design": ids.join(",") }, "toolbars": { "design": slots } }).to_string()).unwrap()
        };
        let mut kept = slots(&["SelectTools"]);
        kept.merge(slots(&["SelectTools", "CommentTools"]));
        assert_eq!(kept.sigs["design"], "SelectTools,CommentTools");
        kept.merge(slots(&["SelectTools", "FrameTools"]));
        kept.merge(slots(&["SelectTools", "CommentTools"]));
        assert_eq!(kept.sigs["design"], "SelectTools,FrameTools");
        assert_eq!(kept.toolbars["design"][1].id, "FrameTools");
    }

    #[test]
    fn a_tool_without_a_picture_keeps_the_one_it_had() {
        let mut kept = Reported::parse(&report("design", "Frame")).unwrap();
        kept.merge(Reported::parse(&report("design", "Frames").replace("<svg/>", "")).unwrap());
        assert_eq!(kept.toolbars["design"][0].tools[0].icon.as_deref(), Some("<svg/>"));
        kept.merge(Reported::parse(&report("design", "Frames").replace("<svg/>", "<svg></svg>")).unwrap());
        assert_eq!(kept.toolbars["design"][0].tools[0].name, "Frames");
    }

    #[test]
    fn a_mode_without_a_picture_keeps_the_one_it_had() {
        let modes = |sig: &str, icon: &str| Reported::parse(&serde_json::json!({ "modesSig": sig, "modes": [{ "mode": "design", "name": sig, "icon": icon }] }).to_string()).unwrap();
        let mut kept = modes("a", "<svg/>");
        kept.merge(modes("b", ""));
        let mode = &kept.modes.unwrap()[0];
        assert_eq!((mode.name.as_str(), mode.icon.as_str()), ("b", "<svg/>"));
    }

    #[test]
    fn modes_left_out_follow_figmas_order() {
        let order = |names: &[&str]| arranged_modes(&names.iter().map(|name| name.to_string()).collect::<Vec<_>>()).iter().map(|mode| mode.0).collect::<Vec<_>>();
        assert_eq!(order(&[]), ["draw", "design", "motion", "dev"]);
        assert_eq!(order(&["design", "handoff", "illustration"]), ["design", "motion", "dev", "draw"]);
        assert_eq!(order(&["handoff", "handoff", "made-up"]), ["draw", "design", "motion", "dev"]);
    }

    #[test]
    fn the_page_gets_its_token() {
        assert!(!page_js().contains("__LIGMA_TOOLBAR_"));
    }
}
