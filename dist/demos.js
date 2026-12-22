// Feature demos for what's new: short looping scenes of a release's main
// features, drawn in HTML rather than recorded, so they follow the theme
// and weigh a few KB. Each is a crop of the real interface at its real
// size: the tab bar (index.html), tab menu (menu.html), emoji picker
// (emoji.html), Settings, Ligma's home page, and Figma's editor with
// Ligma's additions to it, its effects painted as they make them. The
// what's new prompt (prompt.html) shows the demos of every release it
// lists, Settings > What's New each release's own. Small changes and fixes
// get none
//
// A scene is drawn at its `size`, 480 × 267 unless it says, and scaled to
// fit. Its steps play in order and loop: each adds `at-<step>` to the
// scene, so CSS for a step holds from then on, moves the pointer to `at`
// over `move` ms and clicks with `click`. Under it, the feature's name and
// what's happening

(() => {
  const SIZE = [480, 267];
  const EASE = "cubic-bezier(0.45, 0, 0.2, 1)";
  // The 3D demo's mug: frames as it turns, and pixels across each (`MUG`)
  const MUG_TURN = 10;
  const MUG_SWEEP = 8;
  const MUG_SIDE = 228;

  // Demos per release, in the order of its notes
  const RELEASES = {
    "0.50.6": ["toolbar-layout", "toolbar-figma"],
    "0.50.0": ["keyboard", "keyboard-conflict", "figma-flags"],
    "0.49.0": ["adjust", "adjust-order", "adjust-paste"],
    "0.47.0": ["3d-models"],
    "0.45.0": ["fx-library", "fx-repeater", "fx-disintegrate", "fx-bitcrush", "fx-dither", "fx-halftone", "fx-modulate", "fx-chromatic", "fx-fisheye", "fx-liquify", "fx-displace", "fx-motion", "fx-glow", "fx-shadow", "fx-reflection", "fx-rim", "fx-glitter", "fx-sticker", "fx-screen", "fx-shapeFill", "fx-warp", "fx-scatter", "fx-pattern", "fx-extrude", "fx-longShadow", "fx-outline", "fx-blend", "fx-roughen", "fx-pucker", "fx-round", "fx-envelope", "fx-polar", "fx-kaleidoscope", "fx-section"],
    "0.44.0": ["color-frames", "settings-search"],
    "0.43.0": ["heal", "upscale"],
    "0.42.0": ["account-settings"],
    "0.41.0": ["themed-loading"],
    "0.40.0": ["home-page", "tab-emoji"],
    "0.38.0": ["ligma-mcp"],
    "0.37.0": ["lasso-fill"],
    "0.34.0": ["app-icons"],
    "0.30.0": ["split-view"],
    "0.28.0": ["select-object"],
    "0.27.0": ["vectorize"],
    "0.25.0": ["remove-background"],
    "0.22.0": ["tab-previews"],
    "0.19.0": ["plugins-rail"],
    "0.17.0": ["themes"],
    "0.3.0": ["discord"],
  };

  const svg = (body, size = 16, extra = "") =>
    `<svg width="${size}" height="${size}" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"${extra}>${body}</svg>`;
  const glyph = (path) => `<svg width="16" height="16" viewBox="0 0 16 16"><path fill="currentColor" ${path}/></svg>`;

  const ICON = {
    // The tab bar's (index.html)
    home: svg('<path d="M2.5 7 8 2.5 13.5 7v6.5h-4v-4h-3v4h-4z"/>'),
    design: glyph('fill-rule="evenodd" clip-rule="evenodd" d="M4.14 3.207a1 1 0 0 1 .837-.181l3.762.878a4.57 4.57 0 0 1 3.531 4.452l.437.436a1 1 0 0 1 0 1.415l-2.5 2.5a1 1 0 0 1-1.414 0l-.437-.437A4.57 4.57 0 0 1 3.96 8.949l-.054-.21-.879-3.762a1 1 0 0 1 .267-.935l.75-.75zm.59.813 2.623 2.624-.006.006a1.5 1.5 0 1 1-.697.697l-.004.004-2.624-2.624L4 4.749l.879 3.763a3.573 3.573 0 0 0 3.87 2.737l.75.75L12 9.5l-.75-.75a3.57 3.57 0 0 0-2.737-3.872L4.75 4zM8 7.5a.5.5 0 1 0 0 1 .5.5 0 0 0 0-1"'),
    board: glyph('d="M12 3a1 1 0 0 1 1 1v4.586l-.005.099a1 1 0 0 1-.288.608l-3.414 3.414-.073.066a1 1 0 0 1-.634.227H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zm-8 9h4V9a1 1 0 0 1 1-1h3V4H4zm5-.414L11.586 9H9z"'),
    close: svg('<path d="m5 5 6 6M11 5l-6 6"/>', 12),
    plus: svg('<path d="M8 3.5v9M3.5 8h9"/>'),
    // Figma's layers panel
    frame: svg('<path d="M5.5 3v10M10.5 3v10M3 5.5h10M3 10.5h10"/>', 16, ' stroke-width="1"'),
    text: svg('<path d="M4 4h8M8 4v8.5"/>', 16, ' stroke-width="1"'),
    image: svg('<rect x="3" y="3.5" width="10" height="9" rx="1"/><path d="m3.5 11 3-3 2 2 1.5-1.5 2.5 2.5"/>', 16, ' stroke-width="1"'),
    rect: svg('<rect x="3.5" y="3.5" width="9" height="9" rx="1"/>', 16, ' stroke-width="1"'),
    caretDown: svg('<path d="m6 7 2 2 2-2"/>', 16, ' stroke-width="1"'),
    caretRight: svg('<path d="m7 6 2 2-2 2"/>', 16, ' stroke-width="1"'),
    // Settings (settings.html)
    search: svg('<circle cx="7" cy="7" r="4"/><path d="m10 10 3 3"/>'),
    general: svg('<path d="M2.5 5.5h2M7.5 5.5h6M2.5 10.5h6M11.5 10.5h2"/><circle cx="6" cy="5.5" r="1.5"/><circle cx="10" cy="10.5" r="1.5"/>'),
    appearance: svg('<circle cx="8" cy="8" r="5.5"/><path d="M8 2.5a5.5 5.5 0 0 0 0 11z" fill="currentColor" stroke="none"/>'),
    appIcon: svg('<path d="M8 2.5c3.9 0 5.5.6 5.5 5.5S11.9 13.5 8 13.5 2.5 11.9 2.5 8 4.1 2.5 8 2.5z"/><path d="M6.5 5.2v5.3"/><circle cx="9.6" cy="9.6" r="1.1" fill="currentColor" stroke="none"/>'),
    tabs: svg('<path d="M2.5 13V5.5a1 1 0 0 1 1-1h3l1 1.5h5a1 1 0 0 1 1 1V13z"/><path d="M2.5 13h11"/>'),
    editor: svg('<path d="M8 2.5 12 7l-1.5 5h-5L4 7z"/><path d="M8 2.5V7"/><circle cx="8" cy="8" r="1"/><path d="M5.5 13.5h5"/>'),
    images: svg('<rect x="2.5" y="3" width="11" height="10" rx="1.5"/><circle cx="6" cy="6.5" r="1"/><path d="m2.5 11.5 3.5-3 3 2.5 1.5-1.5 3 2.5"/>'),
    plugins: svg('<path d="M3 5.5h2.2a1.3 1.3 0 1 1 2.6 0H10v2.2a1.3 1.3 0 1 1 0 2.6v2.2H7.8a1.3 1.3 0 1 0-2.6 0H3z"/>'),
    ai: svg('<path d="M8 2.5l1.4 3.6 3.6 1.4-3.6 1.4L8 12.5 6.6 8.9 3 7.5l3.6-1.4z"/>'),
    discord: svg('<path d="M2.5 4.5a1.5 1.5 0 0 1 1.5-1.5h8a1.5 1.5 0 0 1 1.5 1.5v5.5a1.5 1.5 0 0 1-1.5 1.5H7.5L4.5 14v-2.5a2 2 0 0 1-2-2z"/>'),
    chevron: svg('<path d="m4 6 4 4 4-4"/>', 12),
    // Ligma's home page (home.html)
    clock: svg('<circle cx="8" cy="8" r="5.5"/><path d="M8 5v3l2 1.5"/>'),
    star: svg('<path d="m8 2.5 1.7 3.5 3.8.5-2.8 2.6.7 3.8L8 11l-3.4 1.9.7-3.8-2.8-2.6 3.8-.5z"/>'),
    people: svg('<circle cx="6" cy="6" r="2.2"/><path d="M2.5 13c.4-2 1.8-3 3.5-3s3.1 1 3.5 3"/><path d="M10.5 4.2a2 2 0 0 1 0 3.6M12 10.3c.9.4 1.4 1.3 1.6 2.7"/>'),
    file: svg('<path d="M4 2.5h5.5L12 5v8.5H4z"/><path d="M9.5 2.5V5H12"/>'),
    bell: svg('<path d="M4.5 11V7.5a3.5 3.5 0 0 1 7 0V11l1 1.5h-9z"/><path d="M6.8 14h2.4"/>'),
    account: svg('<circle cx="6" cy="6" r="2.2"/><path d="M2.5 13c.4-2 1.8-3 3.5-3s3.1 1 3.5 3"/><path d="M10.5 4.2a2 2 0 0 1 0 3.6M12 10.3c.9.4 1.4 1.3 1.6 2.7"/>'),
    community: svg('<path d="m8 2.5 5 2.8v5.4L8 13.5l-5-2.8V5.3z"/><path d="M3 5.3 8 8l5-2.7M8 8v5.5"/>'),
    lock: svg('<rect x="3.5" y="7" width="9" height="6.5" rx="1"/><path d="M5.5 7V5.5a2.5 2.5 0 0 1 5 0V7"/>'),
    external: svg('<path d="M6.5 3.5h-3v9h9v-3M9 3.5h3.5V7M12.5 3.5 7.5 8.5"/>', 12),
    right: svg('<path d="m6 4 4 4-4 4"/>', 12),
    // The image bar
    cube3d: svg('<path d="M8 2.5 13 5.3v5.4L8 13.5 3 10.7V5.3z"/><path d="M3 5.3 8 8l5-2.7M8 8v5.5"/>', 14),
    eye3d: svg('<path d="M2 8s2.2-4 6-4 6 4 6 4-2.2 4-6 4-6-4-6-4z"/><circle cx="8" cy="8" r="1.8"/>', 14),
    sun3d: svg('<circle cx="8" cy="8" r="2.5"/><path d="M8 2v1.5M8 12.5V14M2 8h1.5M12.5 8H14M3.8 3.8l1 1M11.2 11.2l1 1M3.8 12.2l1-1M11.2 4.8l1-1"/>', 14),
    crop: svg('<path d="M5 2.5V11h8.5M2.5 5H11v8.5"/>'),
    heal: svg('<rect x="2" y="5.5" width="12" height="5" rx="2.5" transform="rotate(-45 8 8)"/><path d="M6.6 6.6l2.8 2.8" stroke-width="2.6" stroke-linecap="butt"/>'),
    upscale: svg('<path d="M3 13V9M3 13h4M3 13l4-4M13 3v4M13 3H9M13 3 9 7"/>'),
    cutout: svg('<circle cx="8" cy="6" r="2.2"/><path d="M4.5 13c.5-2.2 1.8-3.3 3.5-3.3s3 1.1 3.5 3.3"/><path d="M2.5 4.5v-2h2M11.5 2.5h2v2M13.5 11.5v2h-2M4.5 13.5h-2v-2"/>'),
    check: svg('<path d="m4 8.5 2.5 2.5L12 5.5"/>'),
    arrows: svg('<path d="m5.5 5-3 3 3 3M10.5 5l3 3-3 3"/>', 16, ' stroke-width="1.5"'),
  };

  // Settings' clear button in its search box
  const CLEAR = svg('<path d="m3.5 3.5 9 9M12.5 3.5l-9 9"/>', 10, ' stroke-width="1.6"');

  // Ligma's logo on Figma's loading screen (loading_logo.rs), in boxes
  const LOGO = '<div class="logo"><div class="top"></div><div class="middle"></div><div class="row"><div class="cap"></div><div class="span"></div><div class="rest"></div><div class="end"></div><div class="divide"><div class="boundary"><div class="line"></div><div class="arc"></div></div></div></div></div>';

  // The files the scenes show, drawn small: the sample files of Ligma's
  // home page. Each is drawn at 400 × 225 and scaled into `w` × `h`
  const art = (kind, w, h) => `<div class="art" style="width:${w}px;height:${h}px"><div class="${kind}" style="transform:scale(${w / 400})">${ART[kind]}</div></div>`;
  const ART = {
    landing: `<i class="lg"></i><b class="brand">Ligma</b><span class="links">Product<span>Pricing</span><span>Docs</span></span><em class="cta">Sign up</em>
      <h4>Ship the<br>next thing</h4><p>A short line on what it does and who for</p><em class="go">Get started</em>
      <i class="c1"></i><i class="c2"></i><i class="c3"></i>`,
    icons: ["home", "search", "clock", "star", "file", "tabs", "bell", "design", "people", "general", "lock", "images", "discord", "appearance", "community", "plugins", "plus", "editor", "check", "upscale", "crop", "right", "external", "ai"]
      .map((name) => `<span>${ICON[name].replace(/width="1[26]" height="1[26]"/, 'width="22" height="22"')}</span>`).join(""),
    bank: ["Mobile", "Activity", "Profile"].map((title, i) => `<div class="phone"><b>${title}</b>${[["Coffee", "−4.20"], ["Salary", "+3,100"], ["Rent", "−1,250"], ["Books", "−18.00"]].map(([what, amount], j) => `<span><i style="--h:${(i * 90 + j * 70) % 360}"></i>${what}<em>${amount}</em></span>`).join("")}<em class="pay">Continue</em></div>`).join(""),
    board: `<i class="sticky" style="--s:#ffe58f;left:40px;top:60px">Faster home</i><i class="sticky" style="--s:#ffc6c6;left:150px;top:44px">Mac sign-in</i><i class="sticky" style="--s:#d9c8ff;left:260px;top:64px">Ship 1.0</i><b class="tag">Q4 roadmap</b>`,
  };

  // A tab bar as index.html draws it: Home as wide as Figma's rail, then
  // each tab's icon, title and close button
  const tabBar = (tabs) =>
    `<div class="tb"><span class="t home${tabs.home ? " on" : ""}">${ICON.home}</span>${tabs.list
      .map((tab) => `<span class="t ${tab.cls ?? ""}" style="--accent:${tab.kind === "board" ? "#9747ff" : "#0d99ff"}">${tab.icon ?? ICON[tab.kind]}<span class="title">${tab.title}</span><span class="x">${ICON.close}</span></span>`)
      .join("")}<span class="t new">${ICON.plus}</span></div>`;

  // Figma's editor: the layers panel beside the canvas, with one frame
  const editor = (rows, canvas) => `
    <div class="ed">
      <div class="lp"><div class="lh">Layers</div>${rows}</div>
      <div class="cv">${canvas}</div>
    </div>`;
  const layer = (icon, name, level = 0, caret = null, cls = "") =>
    `<div class="lr ${cls}" style="--level:${level}"><span class="caret">${caret ? ICON[caret] : ""}</span><span class="li">${ICON[icon]}</span><span class="ln">${name}</span><i class="guide"></i></div>`;

  // Figma's image bar for a selected image: Crop, Ligma's Heal and
  // Upscale, Figma's own Remove background
  const imageBar = `<div class="bar image"><span class="b icon">${ICON.crop}</span><span class="div"></span><span class="b heal-b" style="width:56px">${ICON.heal}Heal</span><span class="b up-b" style="width:74px">${ICON.upscale}Upscale</span><span class="div"></span><span class="b" style="width:134px">${ICON.cutout}Remove background</span></div>`;

  // A selected image on the canvas, with its size under it
  const selected = (inner, size) => `<div class="pic">${inner}<i class="sel"><b></b><b></b><b></b><b></b></i><span class="dims">${size}</span></div>`;

  Object.assign(ICON, {
    // Figma's toolbar
    move: svg('<path d="M4 2.5v10l3-2.8 1.8 4 1.6-.7-1.8-3.9h4z"/>'),
    frameTool: svg('<path d="M5.5 2.5v11M10.5 2.5v11M2.5 5.5h11M2.5 10.5h11"/>'),
    rectTool: svg('<rect x="3" y="3" width="10" height="10" rx="1"/>'),
    pen: svg('<path d="M8 2.5 12 7l-1.5 5h-5L4 7z"/><path d="M8 2.5V7"/><circle cx="8" cy="8" r="1"/>'),
    pencil: svg('<path d="m10.5 2.5 3 3L6 13l-3.5.5L3 10z"/><path d="m9 4 3 3"/>'),
    lasso: svg('<ellipse cx="8.5" cy="6.5" rx="5.5" ry="3.5" stroke-dasharray="2 1.6"/><path d="M5 9.5c-1.2 1-1.4 2.6-.2 3.4"/>'),
    textTool: svg('<path d="M3.5 3.5h9M8 3.5v9"/>'),
    comment: svg('<path d="M3 12.5V8a5 5 0 1 1 5 5z"/>'),
    // Figma's rail and panels
    layers: svg('<path d="m8 2.5 5.5 3L8 8.5l-5.5-3z"/><path d="m2.5 8.5 5.5 3 5.5-3M2.5 11 8 14l5.5-3"/>'),
    assets: svg('<path d="M3 3.5h4v4H3zM9 3.5h4v4H9zM3 9.5h4v4H3zM9 9.5h4v4H9z"/>'),
    find: svg('<circle cx="7" cy="7" r="4"/><path d="m10 10 3 3"/>'),
    gear: svg('<circle cx="8" cy="8" r="2"/><path d="M8 2v1.5M8 12.5V14M2 8h1.5M12.5 8H14M3.8 3.8l1 1M11.2 11.2l1 1M3.8 12.2l1-1M11.2 4.8l1-1"/>'),
    spinner: svg('<circle cx="8" cy="8" r="5" opacity=".3"/><path d="M8 3a5 5 0 0 1 5 5"/>'),
    done: svg('<path d="m4 8.5 2.5 2.5L12 5.5"/>'),
    target: svg('<path d="M2.5 5.5v-3h3M10.5 2.5h3v3M13.5 10.5v3h-3M5.5 13.5h-3v-3"/><circle cx="8" cy="8" r="1.5"/>'),
    // The image bar's other actions
    vectorize: svg('<path d="M3 13 6.5 4 13 8.5 8 13z"/><circle cx="3" cy="13" r="1.2" fill="currentColor"/><circle cx="6.5" cy="4" r="1.2" fill="currentColor"/><circle cx="13" cy="8.5" r="1.2" fill="currentColor"/>'),
    pick: svg('<path d="M2.5 5.5v-3h3M10.5 2.5h3v3M2.5 10.5v3h3" stroke-dasharray="1.6 1.4"/><path d="m8 8 5.5 2-2.3 1 -1 2.5z"/>'),
    isolate: svg('<circle cx="8" cy="8" r="5.5" stroke-dasharray="2 1.6"/><circle cx="8" cy="8" r="2.2" fill="currentColor" stroke="none"/>'),
    erase: svg('<path d="m6 13.5-3.5-3.5 7-7 4 4-6.5 6.5z"/><path d="M6 13.5h7.5M5 7.5l4 4"/>'),
    brush: svg('<path d="M13 3 7.5 9.5M6.5 9a2 2 0 0 0-2 2c0 1.2-.8 2-2 2 2.5 1 5.5 0 5.5-2.5z"/>'),
  });

  // A potted plant against a wall, as a photo of it would be, for the
  // image demos that find what's in an image. The plant is `#subject`, so
  // an outline can be drawn around it
  const PLANT = `<svg class="plant" viewBox="0 0 260 146" width="260" height="146" preserveAspectRatio="xMidYMid slice">
    <defs>
      <linearGradient id="wall" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#efe1cf"/><stop offset="1" stop-color="#dcc6ab"/></linearGradient>
      <radialGradient id="window" cx=".72" cy=".18" r=".7"><stop offset="0" stop-color="#fff8ec" stop-opacity=".95"/><stop offset="1" stop-color="#fff8ec" stop-opacity="0"/></radialGradient>
      <linearGradient id="pot" x1="0" x2="1"><stop offset="0" stop-color="#b9583a"/><stop offset=".5" stop-color="#e3906a"/><stop offset="1" stop-color="#a94d31"/></linearGradient>
      <linearGradient id="leaf" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#7cc47e"/><stop offset="1" stop-color="#2e7346"/></linearGradient>
      <linearGradient id="leaf2" x1="1" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#6ab872"/><stop offset="1" stop-color="#245f3a"/></linearGradient>
    </defs>
    <g class="backdrop">
      <rect width="260" height="146" fill="url(#wall)"/>
      <rect width="260" height="146" fill="url(#window)"/>
      <rect y="116" width="260" height="30" fill="#cfb796"/>
      <rect y="116" width="260" height="1.5" fill="#bba183"/>
      <ellipse cx="134" cy="126" rx="46" ry="5" fill="#3b2a1a" opacity=".22"/>
      <path d="M200 116V60M206 116V70M212 116V64" stroke="#c9b293" stroke-width="2"/>
    </g>
    <g id="subject">
      <path d="M129 72C118 52 98 36 78 32c8 18 26 34 48 42z" fill="url(#leaf)"/>
      <path d="M133 72c8-24 28-42 52-48-8 22-28 40-50 50z" fill="url(#leaf2)"/>
      <path d="M131 72c-6-24-2-48 8-64 6 20 4 46-6 66z" fill="url(#leaf)"/>
      <path d="M127 76c-18-8-40-8-58 2 20 8 40 8 58 0z" fill="#3d8b54"/>
      <path d="M135 76c18-10 40-10 58 0-20 8-40 8-58 2z" fill="#357d4b"/>
      <path d="M106 78h56l-7 44q-21 5-42 0z" fill="url(#pot)"/>
      <rect x="101" y="72" width="66" height="10" rx="2.5" fill="#d27a52"/>
    </g>
  </svg>`;

  // Figma's bottom toolbar: Move, Frame, Rectangle, Pen and Pencil (with
  // its menu), Text and Comment
  const toolbar = (pencil = "pencil") => `<div class="toolbar"><span class="tool on">${ICON.move}</span><span class="tool">${ICON.frameTool}</span><span class="tool">${ICON.rectTool}</span><span class="tool">${ICON.pen}</span><span class="tool pencil"><span class="pi">${ICON[pencil]}</span><span class="li2">${ICON.lasso}</span></span><span class="more">${ICON.chevron}</span><span class="tool">${ICON.textTool}</span><span class="tool">${ICON.comment}</span></div>`;

  // A theme's colors for the editor in a scene (themes.js), as CSS
  const themeVars = (id, mode) => {
    const swatch = typeof ligmaSwatch === "function" ? ligmaSwatch(id, mode) : null;
    if (!swatch) return "";
    return `--t-bg:${swatch.bg};--t-panel:${swatch.panel};--t-line:${swatch.line};--t-accent:${swatch.accent};--t-soft:${swatch.soft};`;
  };
  const meshOf = (id, mode) => (typeof ligmaMesh === "function" ? ligmaMesh(id, mode) : "#888");

  // A theme's card in Settings > Appearance: its light and dark orbs
  const themeCard = (id, name) => `<div class="theme ${id}"><span class="orbs"><i class="orb" data-mesh="${id}:light"></i><i class="orb" data-mesh="${id}:dark"></i></span><span class="tn">${name}</span></div>`;

  // Ligma's logo in color, as Discord shows it
  const LOGO_COLOR = '<svg viewBox="0 0 24 24" width="24" height="24"><path d="M9 3a3 3 0 0 1 3 3v3H9a3 3 0 0 1 0-6z" fill="#00cf66"/><path d="M12 9H9a3 3 0 0 0 0 6h3z" fill="#ff0026"/><path d="M12 15H9a3 3 0 0 0 0 6h3z" fill="#904bff"/><circle cx="15" cy="18" r="3" fill="#00baff"/></svg>';

  const DEMOS = {
    "3d-models": {
      title: "3D models",
      steps: [
        { caption: "Drop a GLB, glTF, OBJ, FBX or STL file", ms: 900, at: [86, 232] },
        { caption: "Drop a GLB, glTF, OBJ, FBX or STL file", ms: 1200, at: [127, 141], move: 900 },
        { caption: "It's placed as a layer, its panel open", ms: 1600 },
        { caption: "Drag the preview to turn it", ms: 750, at: [326, 110], move: 700 },
        { caption: "Drag the preview to turn it", ms: 1300, at: [392, 108], move: 1000 },
        { caption: "Enhanced adds soft shadows and shade", ms: 700, at: [404, 198] },
        { caption: "Enhanced adds soft shadows and shade", ms: 1500, click: true },
        { caption: "Lights mode places each light", ms: 700, at: [290, 74] },
        { caption: "Lights mode places each light", ms: 900, click: true },
        { caption: "Drag a light round the model", ms: 600, at: [302, 98] },
        { caption: "Drag a light round the model", ms: 1500, along: "M302 98 Q355 46 408 98", move: 1200 },
        { caption: "Or set it all up with a preset", ms: 650, at: [420, 171] },
        { caption: "Or set it all up with a preset", ms: 2200, click: true },
      ],
      html: `
        <div class="win fxwin"></div>
        <span class="fl m-name">Mug</span>
        <div class="m-layer"><div class="mug"><canvas class="turn" data-model="turn" data-size="150x150"></canvas><canvas class="still enh" data-model="enhanced" data-size="150x150"></canvas><canvas class="sweep" data-model="sweep" data-size="150x150"></canvas><canvas class="still sun" data-model="sunset" data-size="150x150"></canvas></div><i class="sel"><b></b><b></b><b></b><b></b></i><span class="dims">400 × 400</span></div>
        <span class="m-file">${ICON.file}mug.glb</span>
        <div class="p3d">
          <div class="p3-head"><b>3D</b><span>mug.glb</span>${ICON.close}</div>
          <div class="p3-stage">
            <div class="mug"><canvas class="turn" data-model="turn" data-size="92x92"></canvas><canvas class="still enh" data-model="enhanced" data-size="92x92"></canvas></div>
            <span class="p3-modes"><span class="p3-m cube">${ICON.cube3d}</span><span class="p3-m lamp">${ICON.sun3d}</span></span>
          </div>
          <div class="p3-body obj">
            <div class="p3-row"><span class="lab">Y Rotation</span><span class="track"><i class="fill"></i><i class="thumb"></i></span><span class="val"><em class="a">−100°</em><em class="b">−29°</em></span></div>
            <div class="p3-row"><span class="lab">Renderer</span><span class="seg"><span class="std">Standard</span><span class="enh">Enhanced</span></span></div>
          </div>
          <div class="p3-body lights">
            <div class="thumbs">
              <span class="thumb"><canvas data-model="enhanced" data-size="34x34"></canvas>Default</span>
              <span class="thumb"><canvas data-model="studio" data-size="34x34"></canvas>Studio</span>
              <span class="thumb sunset"><canvas data-model="sunset" data-size="34x34"></canvas>Sunset</span>
            </div>
            <div class="l-head">Lights<span>${ICON.sun3d}${ICON.plus}</span></div>
            <div class="l-row"><span class="kind">${ICON.sun3d}</span><i class="dot"></i>Sun 1<span class="eye">${ICON.eye3d}</span></div>
          </div>
        </div>
        <svg class="l-ring" viewBox="0 0 480 267" width="480" height="267"><path d="M302 98 Q355 46 408 98"/></svg>
        <span class="l-knob drag"></span>
        <span class="l-knob set"></span>`,
      css: `
        .m-name { left: 52px; top: 48px; opacity: 0; transition: opacity 200ms; }
        .m-layer { position: absolute; left: 52px; top: 66px; width: 150px; height: 150px; opacity: 0; transform: scale(.96); transition: opacity 250ms var(--demo-ease), transform 320ms var(--demo-ease); }
        .at-2 .m-name, .at-2 .m-layer { opacity: 1; transform: none; }
        .mug { position: absolute; inset: 0; overflow: hidden; }
        .mug canvas { position: absolute; left: 0; top: 0; height: 100%; }
        .mug .turn { width: ${MUG_TURN * 100}%; }
        .at-4 .mug .turn { transform: translateX(-${((MUG_TURN - 1) * 100) / MUG_TURN}%); transition: transform 1000ms steps(${MUG_TURN}, jump-none); }
        .mug .sweep { width: ${MUG_SWEEP * 100}%; opacity: 0; }
        .at-9 .m-layer .sweep { opacity: 1; }
        .at-10 .m-layer .sweep { transform: translateX(-${((MUG_SWEEP - 1) * 100) / MUG_SWEEP}%); transition: transform 1200ms steps(${MUG_SWEEP}, jump-none); }
        .mug .still { width: 100%; opacity: 0; transition: opacity 500ms var(--demo-ease); }
        .at-6 .mug .enh { opacity: 1; }
        .at-12 .m-layer .sun { opacity: 1; }
        .m-file { position: absolute; left: 80px; top: 238px; display: flex; align-items: center; gap: 4px; height: 22px; padding: 0 8px 0 4px; border-radius: 5px; background: var(--bg); box-shadow: var(--d-shadow), 0 0 0 .5px rgba(127, 127, 127, .3); transition: transform 900ms var(--demo-ease), opacity 160ms; }
        .at-1 .m-file { transform: translate(41px, -91px); }
        .at-2 .m-file { opacity: 0; }
        .p3d { position: absolute; left: 246px; top: 18px; width: 218px; height: 232px; overflow: hidden; border-radius: 13px; background: var(--bg); box-shadow: var(--d-shadow), 0 0 0 .5px rgba(127, 127, 127, .3); opacity: 0; transform: translateY(6px); transition: opacity 200ms var(--demo-ease), transform 320ms var(--demo-ease); }
        .at-2 .p3d { opacity: 1; transform: none; transition-delay: 150ms; }
        .p3-head { display: flex; align-items: center; gap: 8px; height: 32px; padding: 0 8px 0 12px; border-bottom: 1px solid var(--border); }
        .p3-head span { flex: 1; color: var(--text-secondary); }
        .p3-head svg { color: var(--text-secondary); }
        .p3-stage { position: relative; height: 88px; margin: 8px 8px 0; overflow: hidden; border-radius: 5px; background: repeating-conic-gradient(var(--bg-secondary) 0 25%, var(--bg) 0 50%) 0 0 / 12px 12px; }
        .p3-stage .mug { left: 59px; top: 2px; right: auto; bottom: auto; width: 84px; height: 84px; transition: filter 250ms, transform 400ms var(--demo-ease); }
        .at-8 .p3-stage .mug { filter: grayscale(1) opacity(.55); transform: scale(.72); }
        .p3-modes { position: absolute; left: 4px; top: 4px; display: flex; gap: 2px; padding: 2px; border-radius: 7px; background: rgb(0 0 0 / .5); }
        .p3-m { display: grid; place-items: center; width: 20px; height: 20px; border-radius: 5px; color: rgb(255 255 255 / .75); transition: background-color 120ms, color 120ms; }
        .p3-m.cube { background: var(--brand); color: #fff; }
        .at-8 .p3-m.cube { background: none; color: rgb(255 255 255 / .75); }
        .at-8 .p3-m.lamp { background: var(--brand); color: #fff; }
        .p3-body { position: absolute; left: 0; right: 0; top: 134px; padding: 4px 12px; transition: opacity 160ms; }
        .p3-body.lights { top: 133px; padding-top: 0; opacity: 0; }
        .at-8 .p3-body.obj { opacity: 0; }
        .at-8 .p3-body.lights { opacity: 1; }
        .p3-row { display: grid; grid-template-columns: 64px 1fr 34px; column-gap: 6px; align-items: center; height: 28px; }
        .p3-row .lab { color: var(--text-secondary); white-space: nowrap; }
        .p3-row .track { position: relative; height: 12px; background: linear-gradient(var(--border), var(--border)) 0 50% / 100% 2px no-repeat; }
        .p3-row .fill { position: absolute; left: 0; top: 5px; width: 22%; height: 2px; background: var(--brand); }
        .p3-row .thumb { position: absolute; top: 0; left: calc(22% - 6px); width: 12px; height: 12px; border-radius: 50%; background: #fff; box-shadow: 0 0 0 1px rgb(0 0 0 / .2), 0 1px 3px rgb(0 0 0 / .3); }
        .at-4 .p3-row .fill { width: 42%; transition: width 1000ms var(--demo-ease); }
        .at-4 .p3-row .thumb { left: calc(42% - 6px); transition: left 1000ms var(--demo-ease); }
        .p3-row .val { text-align: right; font-variant-numeric: tabular-nums; }
        .p3-row .val em { font-style: normal; }
        .p3-row .val .b { display: none; }
        .at-4 .p3-row .val .a { display: none; }
        .at-4 .p3-row .val .b { display: inline; }
        .p3-row .seg { grid-column: 2 / 4; display: flex; gap: 2px; justify-self: start; padding: 2px; border-radius: 5px; background: var(--bg-secondary); }
        .p3-row .seg span { padding: 0 6px; border-radius: 4px; color: var(--text-secondary); line-height: 20px; }
        .p3-row .seg .std { background: var(--bg); color: var(--text); box-shadow: 0 0 0 1px var(--border); }
        .at-6 .p3-row .seg .std { background: none; color: var(--text-secondary); box-shadow: none; }
        .at-6 .p3-row .seg .enh { background: var(--bg); color: var(--text); box-shadow: 0 0 0 1px var(--border); }
        .thumbs { display: flex; gap: 2px; margin: 0 -4px; }
        .thumbs .thumb { display: flex; flex: 1; flex-direction: column; align-items: center; gap: 1px; padding: 3px 0 0; border-radius: 5px; color: var(--text-secondary); line-height: 14px; }
        .thumbs canvas { width: 34px; height: 34px; border-radius: 4px; background: repeating-conic-gradient(var(--bg-secondary) 0 25%, var(--bg) 0 50%) 0 0 / 8px 8px; }
        .at-12 .thumbs .sunset { color: var(--text); }
        .at-12 .thumbs .sunset canvas { box-shadow: 0 0 0 2px var(--brand); }
        .l-head { display: flex; align-items: center; justify-content: space-between; height: 22px; margin-top: 2px; font-weight: 550; }
        .l-head span { display: flex; gap: 6px; color: var(--text-secondary); }
        .l-row { display: flex; align-items: center; gap: 6px; height: 22px; margin: 0 -6px; padding: 0 6px; border-radius: 5px; background: color-mix(in srgb, var(--brand) 18%, transparent); }
        .l-row .kind { display: grid; color: var(--text-secondary); }
        .l-row .dot { width: 9px; height: 9px; border-radius: 50%; background: #fff; box-shadow: inset 0 0 0 1px rgb(0 0 0 / .25); transition: background-color 300ms; }
        .at-12 .l-row .dot { background: #ff9a52; }
        .l-row .eye { display: grid; margin-left: auto; color: var(--text-secondary); }
        .l-ring { position: absolute; left: 0; top: 0; opacity: 0; transition: opacity 200ms; }
        .l-ring path { fill: none; stroke: rgb(255 255 255 / .35); stroke-dasharray: 3 3; }
        .at-9 .l-ring { opacity: 1; }
        .at-12 .l-ring { opacity: 0; }
        .l-knob { position: absolute; left: 0; top: 0; width: 14px; height: 14px; margin: -7px 0 0 -7px; border: 2px solid #fff; border-radius: 50%; background: var(--brand); box-shadow: 0 0 0 1px rgb(0 0 0 / .35), 0 0 10px 2px rgb(255 220 120 / .55); opacity: 0; transition: opacity 200ms; }
        .l-knob.drag { margin: 0; offset-path: path("M302 98 Q355 46 408 98"); offset-distance: 0%; offset-rotate: 0deg; }
        .at-8 .l-knob.drag { opacity: 1; }
        .at-10 .l-knob.drag { offset-distance: 100%; transition: opacity 200ms, offset-distance 1200ms linear; }
        .at-12 .l-knob.drag { opacity: 0; }
        .l-knob.set { transform: translate(282px, 128px); background: #ff9a52; }
        .at-12 .l-knob.set { opacity: 1; }`,
    },
    "color-frames": {
      title: "Color frames",
      pointer: false,
      steps: [
        { caption: "Frames in the layers panel", ms: 1500 },
        { caption: "Each gets a color, with a guide down what's in it", ms: 2200 },
        { caption: "Tint rows washes each row in it", ms: 2000 },
        { caption: "Or pick a palette, like Sunset", ms: 2200 },
      ],
      html: `<div class="win">${editor(
        [
          layer("frame", "Hero", 0, "caretDown", "g0 own"),
          layer("text", "Headline", 1, null, "g0"),
          layer("image", "Photo", 1, null, "g0"),
          layer("rect", "Get started", 1, null, "g0"),
          layer("frame", "Pricing", 0, "caretDown", "g1 own"),
          layer("text", "Plans", 1, null, "g1"),
          layer("frame", "Footer", 0, "caretRight", "g2"),
        ].join(""),
        `<span class="fl" style="left:24px;top:28px">Hero</span><div class="fr" style="left:24px;top:46px">${art("landing", 232, 130)}</div>
         <span class="fl" style="left:24px;top:190px">Pricing</span><div class="fr pricing" style="left:24px;top:208px;width:232px;height:90px"><b>Simple pricing</b><span><i>Free</i><i>$12</i><i>$40</i></span></div>`,
      )}</div>`,
      css: `
        .win { left: 20px; top: 20px; width: 540px; height: 300px; }
        .lr { transition: background-color 400ms ${EASE}; }
        .lr .li { transition: color 400ms ${EASE}; }
        .guide { transform: scaleY(0); transform-origin: top; transition: transform 300ms ${EASE}, background-color 400ms ${EASE}; }
        .at-1 .lr:is(.g0, .g1, .g2) .li { color: var(--c); }
        .at-1 .guide { transform: none; }
        .at-1 .lr:nth-child(3) .guide { transition-delay: 60ms; }
        .at-1 .lr:nth-child(4) .guide { transition-delay: 120ms; }
        .at-1 .lr:nth-child(5) .guide { transition-delay: 180ms; }
        .at-1 .lr:nth-child(6) .guide { transition-delay: 240ms; }
        .at-1 .lr:nth-child(7) .guide { transition-delay: 300ms; }
        .at-2 .lr:is(.g0, .g1, .g2) { background-image: linear-gradient(90deg, color-mix(in oklab, var(--c) 13%, transparent), color-mix(in oklab, var(--c) 3%, transparent) 70%); }`,
    },

    "settings-search": {
      title: "Settings search",
      steps: [
        { caption: "Settings has a search box", ms: 1300, at: [320, 210] },
        { caption: "Settings has a search box", ms: 700, at: [110, 76] },
        { caption: "Settings has a search box", ms: 500, click: true },
        { caption: "It finds a setting on any page", ms: 1700 },
        { caption: "Turn it on right there", ms: 750, at: [438, 149] },
        { caption: "Turn it on right there", ms: 1800, click: true },
      ],
      html: `
        <div class="win">
          <div class="head">Settings<span class="shut">${ICON.close}</span></div>
          <div class="body">
            <nav>
              <div class="find">${ICON.search}<span class="q"><span class="ph">Search</span><span class="typed">${[..."frame"].map((c) => `<b>${c}</b>`).join("")}</span><i class="caret"></i></span><span class="clear">${CLEAR}</span></div>
              <div class="pages">
                <span class="pg on">${ICON.general}General</span><span class="pg">${ICON.appearance}Appearance</span><span class="pg">${ICON.appIcon}App Icon</span><span class="pg">${ICON.tabs}Tabs &amp; Memory</span>
                <i class="rule"></i>
                <span class="pg hit">${ICON.editor}Editor<em>2</em></span><span class="pg">${ICON.images}Images</span><span class="pg">${ICON.plugins}Plugins</span>
                <i class="rule"></i>
                <span class="pg">${ICON.ai}AI Tools</span><span class="pg">${ICON.discord}Discord</span>
              </div>
            </nav>
            <main class="page">
              <div class="pt">General</div>
              <h5>Home</h5>
              <div class="sr"><span><b>Ligma's home page</b><small>A faster home of Ligma's own, with starred files, Recents and search</small></span><i class="sw on"></i></div>
              <div class="sr"><span><b>Use the classic home page</b><small>Keeps Figma's usual home page on accounts trying its new one</small></span><i class="sw"></i></div>
            </main>
            <main class="results">
              <div class="pt">Editor</div>
              <h5>Layers</h5>
              <div class="sr"><span><b>Color <mark>frame</mark>s</b><small><mark>Frame</mark>s in the layers panel take turns through the rainbow, on their icons, with a guide in their color</small></span><i class="sw pick"></i></div>
              <div class="sr sub off"><span><b>Palette</b></span><span class="pal"><i></i>Rainbow${ICON.chevron}</span></div>
              <div class="sr sub off"><span><b>Tint rows</b><small>Each layer's row also takes a light wash of its <mark>frame</mark>'s color</small></span><i class="sw"></i></div>
            </main>
          </div>
        </div>`,
      css: `
        .win { left: 16px; top: 16px; width: 452px; height: 300px; }
        .head { position: relative; display: flex; align-items: center; height: 38px; padding-left: 16px; border-bottom: 1px solid var(--border); font-weight: 550; }
        .shut { position: absolute; right: 0; top: 0; display: grid; place-items: center; width: 46px; height: 38px; color: var(--text-secondary); }
        .body { display: flex; height: 262px; }
        nav { display: flex; flex: none; flex-direction: column; gap: 8px; width: 184px; padding: 8px; border-right: 1px solid var(--border); }
        .at-2 .find { border-color: var(--brand); }
        .at-2 .find .ph { display: none; }
        .at-2 .find .caret { opacity: 1; animation: demo-blink 1s steps(1) infinite; }
        .at-3 .find .typed b { max-width: 1em; }
        .at-3 .find .typed b:nth-child(2) { transition: max-width 0s 110ms; }
        .at-3 .find .typed b:nth-child(3) { transition: max-width 0s 220ms; }
        .at-3 .find .typed b:nth-child(4) { transition: max-width 0s 330ms; }
        .at-3 .find .typed b:nth-child(5) { transition: max-width 0s 440ms; }
        .at-3 .find .clear { opacity: 1; transition-delay: 500ms; }
        .pages { display: flex; flex-direction: column; gap: 2px; }
        .pg { display: flex; align-items: center; gap: 8px; height: 28px; padding: 0 8px; border-radius: 5px; color: var(--text-secondary); white-space: nowrap; transition: color 200ms, background-color 200ms; }
        .pg svg { flex: none; }
        .pg.on { background: var(--bg-secondary); color: var(--text); font-weight: 550; }
        .pg em { margin-left: auto; color: var(--text-secondary); font-style: normal; font-weight: 450; opacity: 0; }
        .rule { height: 1px; margin: 4px 8px; background: var(--border); }
        .at-3 .pg { color: var(--d-text3); transition-delay: 450ms; }
        .at-3 .pg.on { background: none; font-weight: 450; }
        .at-3 .pg.hit { color: var(--text); }
        .at-3 .pg.hit em { opacity: 1; transition: opacity 200ms 450ms; }
        main { position: absolute; left: 185px; top: 39px; right: 0; transition: opacity 200ms; }
        .pt { padding: 14px 16px 2px; font-size: 13px; font-weight: 600; line-height: 20px; }
        h5 { margin: 0; padding: 8px 16px 4px; font-size: 11px; font-weight: 550; line-height: 16px; }
        .sr { display: flex; align-items: center; gap: 16px; min-height: 32px; padding: 6px 16px; }
        .sr > span:first-child { flex: 1; min-width: 0; }
        .sr b { display: block; font-weight: 450; }
        .sr small { display: -webkit-box; margin-top: 1px; overflow: hidden; color: var(--text-secondary); font-size: 11px; -webkit-box-orient: vertical; -webkit-line-clamp: 2; }
        .sr.sub { padding-left: 32px; }
        .sr.off b, .sr.off small, .sr.off .pal { color: var(--d-text3); transition: color 200ms; }
        .sr.off .sw { opacity: .4; }
        .pal { display: flex; align-items: center; gap: 6px; height: 24px; padding: 0 4px 0 8px; border-radius: 5px; }
        .pal i { width: 22px; height: 8px; border-radius: 4px; background: linear-gradient(90deg, #e5484d, #f5a524, #e8d44d, #3dbf6e, #3e8eff, #a463f2); }
        mark { border-radius: 2px; background: color-mix(in srgb, var(--brand) 35%, transparent); color: inherit; }
        .results { opacity: 0; }
        .at-3 .page { opacity: 0; transition-delay: 450ms; }
        .at-3 .results { opacity: 1; transition-delay: 450ms; }
        .at-5 .sw.pick { background: var(--brand); }
        .at-5 .sw.pick::before { transform: translateX(12px); }
        .at-5 .sr.off :is(b, small, .pal) { color: var(--text); }
        .at-5 .sr.off small { color: var(--text-secondary); }
        .at-5 .sr.off .sw { opacity: 1; }`,
    },

    heal: {
      title: "Heal",
      brush: true,
      steps: [
        { caption: "An image with a date stamp", ms: 1300, at: [270, 120] },
        { caption: "Heal is in the image bar", ms: 700, at: [149, 236] },
        { caption: "Heal is in the image bar", ms: 600, click: true },
        { caption: "Paint over what to remove", ms: 700, at: [296, 182] },
        { caption: "Paint over what to remove", ms: 1150, at: [370, 180], move: 1000 },
        { caption: "Healed, on your computer", ms: 1600 },
        { caption: "Healed, on your computer", ms: 700, at: [418, 236] },
        { caption: "Healed, on your computer", ms: 1300, click: true },
      ],
      html: `
        <div class="win canvas"></div>
        ${selected(`<canvas data-size="260x146" data-sharp="1"></canvas><span class="stamp">08 14 '19</span>`, "260 × 146")}
        <svg class="stroke" viewBox="0 0 480 267" width="480" height="267"><path d="M296 182c18-6 30 4 46-2s20 2 28 0" pathLength="1"/></svg>
        ${imageBar}
        <div class="bar heal"><span class="hint">Paint over what to remove</span><span class="div"></span><span class="seg"><span class="on">Heal</span><span>Scrub</span></span><span class="div"></span><label class="field"><span>Size</span><i>24</i></label><span class="div"></span><span class="b done">Done</span></div>`,
      css: `
        .stamp { position: absolute; right: 8px; bottom: 6px; color: #ff8a1f; font: 700 10px/1 "Roboto Mono", ui-monospace, Consolas, monospace; letter-spacing: .04em; text-shadow: 0 0 3px rgba(255, 120, 20, .6); transition: opacity 700ms ${EASE} 150ms, filter 700ms ${EASE} 150ms; }
        .stroke { position: absolute; left: 0; top: 0; pointer-events: none; }
        .stroke path { fill: none; stroke: color-mix(in srgb, var(--brand) 40%, transparent); stroke-width: 24; stroke-linecap: round; stroke-dasharray: 1; stroke-dashoffset: 1; transition: opacity 400ms; }
        .at-4 .stroke path { stroke-dashoffset: 0; transition: stroke-dashoffset 1000ms ${EASE}; }
        .at-5 .stroke path { opacity: 0; }
        .at-5 .stamp { opacity: 0; filter: blur(3px); }
        .bar.heal { opacity: 0; }
        .at-2 .bar.image { opacity: 0; }
        .at-2 .bar.heal { opacity: 1; }
        .at-3 .demo-pointer svg { opacity: 0; }
        .at-3 .demo-brush { opacity: 1; }
        .at-6 .demo-pointer svg { opacity: 1; }
        .at-6 .demo-brush { opacity: 0; }
        .at-7 .bar.image { opacity: 1; }
        .at-7 .bar.heal { opacity: 0; }`,
    },

    upscale: {
      title: "Upscale",
      steps: [
        { caption: "A small image", ms: 1300, at: [270, 120] },
        { caption: "Upscale is in the image bar", ms: 700, at: [218, 236] },
        { caption: "Upscale is in the image bar", ms: 600, click: true },
        { caption: "Make it 2 or 4 times as large", ms: 650, at: [93, 236] },
        { caption: "Make it 2 or 4 times as large", ms: 600, click: true },
        { caption: "Make it 2 or 4 times as large", ms: 650, at: [342, 236] },
        { caption: "Compare before and after", ms: 1300, click: true },
        { caption: "Compare before and after", ms: 650, at: [240, 119] },
        { caption: "Compare before and after", ms: 1100, at: [175, 119], move: 900 },
        { caption: "Apply keeps it", ms: 700, at: [338, 236] },
        { caption: "Apply keeps it", ms: 1600, click: true },
      ],
      html: `
        <div class="win canvas"></div>
        ${selected(`<canvas class="lo" data-size="40x22"></canvas><canvas class="hi" data-size="260x146" data-sharp="1"></canvas>
          <span class="tag before">Before</span><span class="tag after">After</span><i class="line"></i><i class="knob">${ICON.arrows}</i>`, '<span class="d1">260 × 146</span><span class="d2">1040 × 584</span>')}
        ${imageBar}
        <div class="bar up"><span class="seg x"><span class="x2">2×</span><span class="x4">4×</span></span><span class="div"></span><span class="seg"><span>Fast</span><span class="on">Photo</span><span>Illustration</span></span><span class="div"></span><span class="b go" style="width:72px">${ICON.upscale}Upscale</span><span class="b apply" style="width:62px">${ICON.check}Apply</span><span class="div"></span><span class="b">Cancel</span></div>`,
      css: `
        .lo { image-rendering: pixelated; }
        .hi { clip-path: inset(0 0 0 100%); }
        .at-6 .hi { clip-path: inset(0 0 0 50%); transition: clip-path 700ms ${EASE} 400ms; }
        .at-8 .hi { clip-path: inset(0 0 0 25%); transition: clip-path 900ms ${EASE}; }
        .at-10 .hi { clip-path: inset(0 0 0 0); transition: clip-path 500ms ${EASE}; }
        .tag { position: absolute; top: 8px; padding: 2px 6px; border-radius: 4px; background: rgb(0 0 0 / .55); color: #fff; opacity: 0; transition: opacity 120ms ease-out; }
        .before { left: 8px; } .after { right: 8px; }
        .line { position: absolute; top: 0; bottom: 0; left: 50%; width: 2px; margin-left: -1px; background: #fff; box-shadow: 0 0 0 .5px rgb(0 0 0 / .2), 0 0 8px rgb(0 0 0 / .25); opacity: 0; }
        .knob { position: absolute; top: 50%; left: 50%; display: grid; place-items: center; width: 28px; height: 28px; margin: -14px 0 0 -14px; border-radius: 50%; background: #fff; color: #1e1e1e; box-shadow: 0 1px 4px rgb(0 0 0 / .3), 0 0 0 .5px rgb(0 0 0 / .12); opacity: 0; }
        .line, .knob { transition: opacity 200ms, left 900ms ${EASE}, transform 140ms; }
        .at-6 :is(.tag, .line, .knob) { opacity: 1; transition-delay: 400ms, 0ms, 0ms; }
        .at-8 :is(.line, .knob) { left: 25%; transition-delay: 0ms; }
        .at-8 .knob { transform: scale(1.1); }
        .at-9 .knob { transform: none; }
        .at-10 :is(.tag, .line, .knob) { opacity: 0; transition-delay: 0ms; }
        .d2 { display: none; }
        .at-10 .d1 { display: none; }
        .at-10 .d2 { display: inline; }
        .bar.up { opacity: 0; }
        .at-2 .bar.image { opacity: 0; }
        .at-2 .bar.up { opacity: 1; }
        .x2 { background: var(--bg); color: var(--text); box-shadow: 0 0 0 1px var(--border); }
        .at-4 .x2 { background: none; color: var(--text-secondary); box-shadow: none; }
        .at-4 .x4 { background: var(--bg); color: var(--text); box-shadow: 0 0 0 1px var(--border); }
        .bar .b.apply { display: none; background: var(--brand); color: #fff; }
        .at-6 .bar .b.go { display: none; }
        .at-6 .bar .b.apply { display: flex; }
        .at-10 .bar.up { opacity: 0; }
        .at-10 .bar.image { opacity: 1; }`,
    },

    "account-settings": {
      title: "Account settings",
      size: [560, 311],
      steps: [
        { caption: "Your account, on Ligma's home page", ms: 1200, at: [330, 240] },
        { caption: "Your account, on Ligma's home page", ms: 650, at: [90, 40] },
        { caption: "Its menu, as Figma has it", ms: 1000, click: true },
        { caption: "Settings for your Figma account", ms: 650, at: [90, 248] },
        { caption: "Settings for your Figma account", ms: 1600, click: true },
        { caption: "Emails stay blurred until you click", ms: 800, at: [420, 141] },
        { caption: "Emails stay blurred until you click", ms: 1800, click: true },
      ],
      html: `
        <div class="win home">
          <aside>
            <div class="acct"><i class="av" style="--av:#e8604c">C</i><b>Chris</b>${ICON.chevron}<span class="bell">${ICON.bell}<em>4</em></span></div>
            <div class="tree">
              <span class="nav find">${ICON.search}Search<kbd>Ctrl+K</kbd></span>
              <span class="nav on">${ICON.home}Home</span>
              <span class="nav">${ICON.clock}Recents</span>
              <span class="nav">${ICON.star}Starred<small>5</small></span>
              <span class="nav">${ICON.people}Shared with you</span>
              <span class="nav">${ICON.file}Drafts<small>6</small></span>
            </div>
          </aside>
          <section class="main"><h4>Home</h4><div class="chips"><span class="on">All</span><span>Design</span><span>FigJam</span><span>Slides</span></div><h5>${ICON.chevron}Starred<small>5</small></h5><div class="cards"><div class="thumb">${art("landing", 260, 146)}</div><div class="thumb">${art("icons", 260, 146)}</div></div></section>
          <i class="veil"></i>
        </div>
        <div class="hmenu">
          <div class="acard"><i class="av" style="--av:#e8604c">C</i><b>Chris</b><span class="blur">chris@example.com</span></div>
          <i class="msep"></i>
          <span class="mi"><span class="mic">${ICON.plus}</span>Add account</span>
          <i class="msep"></i>
          <span class="mi">Change theme<span class="arrow">${ICON.right}</span></span>
          <span class="mi hover">Settings</span>
          <i class="msep"></i>
          <span class="mi">Log out</span>
        </div>
        <div class="acs">
          <div class="ah"><b>Settings</b><span class="blur">chris@example.com</span><span class="x">${ICON.close}</span></div>
          <div class="ab">
            <div class="an"><span class="nav on">${ICON.account}Account</span><span class="nav">${ICON.community}Community</span><span class="nav">${ICON.bell}Notifications</span><span class="nav">${ICON.lock}Security</span></div>
            <div class="ac">
              <div class="aprof"><i class="av big" style="--av:#14ae9a">C</i><div class="id"><b>Chris</b><span class="blur email">chris@example.com</span></div><span class="btn">Change photo</span></div>
              <div class="srow"><div class="sl"><small>Name</small><span>Chris</span></div><span class="btn">Change name</span></div>
              <div class="srow"><div class="sl"><small>Email</small><span class="blur">chris@example.com</span></div><span class="btn">Change email${ICON.external}</span></div>
            </div>
          </div>
        </div>`,
      css: `
        .win { left: 16px; top: 16px; width: 700px; height: 360px; }
        .hmenu { position: absolute; left: 24px; top: 68px; width: 200px; padding: 8px; border-radius: 13px; background: var(--d-menu); box-shadow: var(--d-shadow), 0 0 0 1px var(--d-menu-line); opacity: 0; transform: translateY(-2px) scale(.98); transform-origin: top left; transition: opacity 120ms cubic-bezier(.16, 1, .3, 1), transform 120ms cubic-bezier(.16, 1, .3, 1); }
        .at-2 .hmenu { opacity: 1; transform: none; }
        .at-2 .acct { background: var(--hover); }
        .at-3 .mi.hover { background: var(--brand); color: #fff; }
        .at-4 .hmenu { opacity: 0; }
        .at-4 .acct { background: none; }
        .acs { position: absolute; left: 66px; top: 26px; width: 760px; height: 420px; border-radius: 13px; background: var(--bg); box-shadow: var(--d-shadow), 0 0 0 1px var(--border); opacity: 0; transform: translateY(-2px) scale(.98); transition: opacity 140ms cubic-bezier(.16, 1, .3, 1), transform 140ms cubic-bezier(.16, 1, .3, 1); }
        .veil { position: absolute; inset: 0; background: rgb(0 0 0 / .24); opacity: 0; transition: opacity 140ms; }
        .at-4 :is(.acs, .veil) { opacity: 1; transform: none; }
        .at-6 .email { filter: none; }`,
    },

    "themed-loading": {
      title: "Themed loading",
      steps: [
        { caption: "Open a file from Home", ms: 1100, at: [330, 250] },
        { caption: "Open a file from Home", ms: 650, at: [390, 196] },
        { caption: "It opens in your theme, not white", ms: 1500, click: true },
        { caption: "Ligma's logo while it loads", ms: 2600 },
        { caption: "Then your file", ms: 2000, at: [420, 250] },
      ],
      html: `
        <div class="win">
          ${tabBar({ home: true, list: [{ kind: "design", title: "Onboarding flow" }, { kind: "board", title: "Team retro" }, { kind: "design", title: "Ligma site — v3", cls: "opening" }] })}
          <div class="view homeview home">
            <aside><div class="acct"><i class="av" style="--av:#e8604c">C</i><b>Chris</b>${ICON.chevron}</div><div class="tree"><span class="nav find">${ICON.search}Search</span><span class="nav on">${ICON.home}Home</span><span class="nav">${ICON.clock}Recents</span><span class="nav">${ICON.star}Starred<small>5</small></span></div></aside>
            <section class="main"><h5>${ICON.chevron}Starred<small>5</small></h5><div class="cards"><div class="card"><div class="thumb">${art("landing", 232, 130)}</div><div class="cn"><span class="g">${ICON.design}</span>Ligma site — v3</div></div></div></section>
          </div>
          <div class="view load">${LOGO}<div class="progress"><i></i></div></div>
          <div class="view file">${editor(
            [layer("frame", "Desktop", 0, "caretDown", "own"), layer("frame", "Nav", 1, "caretRight"), layer("text", "Ship the next thing", 1), layer("rect", "Get started", 1), layer("frame", "Footer", 1, "caretRight")].join(""),
            `<span class="fl" style="left:24px;top:24px">Desktop</span><div class="fr" style="left:24px;top:42px">${art("landing", 232, 130)}</div>`,
          )}</div>
        </div>`,
      css: `
        .win { left: 16px; top: 16px; width: 540px; height: 300px; }
        .t.opening { max-width: 0; padding: 0; opacity: 0; transition: max-width 200ms ${EASE}, padding 200ms ${EASE}, opacity 150ms; }
        .at-2 .t.opening { max-width: 240px; padding: 0 8px 0 12px; opacity: 1; background: var(--bg); color: var(--text); }
        .at-2 .t.opening > svg { color: var(--accent); }
        .at-2 .t.opening .x { visibility: visible; }
        .at-2 .t.home { background: none; color: var(--d-tab-text); }
        .at-2 .t:nth-child(3)::after { display: none; }
        .view { position: absolute; left: 0; right: 0; top: 38px; bottom: 0; transition: opacity 300ms ${EASE}; }
        .load { display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 18px; padding-bottom: 40px; background: var(--bg); opacity: 0; }
        .file { opacity: 0; }
        .at-2 .homeview { opacity: 0; transition-duration: 0ms; }
        .at-2 .load { opacity: 1; transition-duration: 0ms; }
        .at-4 .load { opacity: 0; }
        .at-4 .file { opacity: 1; }
        .progress { width: 120px; height: 2px; border-radius: 1px; background: var(--border); overflow: hidden; }
        .progress i { display: block; width: 0; height: 100%; background: var(--text); }
        .at-2 .progress i { width: 85%; transition: width 4000ms cubic-bezier(.2, .6, .3, 1); }
        .logo { color: var(--text); }
        .logo :is(.top, .middle, .cap, .span, .rest, .end, .divide, .boundary) { animation-play-state: paused; }
        .at-2 .logo :is(.top, .middle, .cap, .span, .rest, .end, .divide, .boundary) { animation-play-state: running; }`,
    },

    "home-page": {
      title: "Ligma's home page",
      size: [640, 356],
      steps: [
        { caption: "Starred files come first", ms: 1300, at: [420, 330] },
        { caption: "Pick one up", ms: 700, at: [542, 206] },
        { caption: "Pick one up", ms: 500, click: true },
        { caption: "Put it where you want it", ms: 1300, at: [142, 206], move: 1100 },
        { caption: "Put it where you want it", ms: 700 },
        { caption: "See who has a file open", ms: 2000, at: [420, 330] },
      ],
      html: `
        <div class="win home">
          <section class="main">
            <h4>Home</h4>
            <div class="chips"><span class="on">All</span><span>Design</span><span>FigJam</span><span>Slides</span></div>
            <h5>${ICON.chevron}Starred<small>4</small><span class="all">View all${ICON.right}</span></h5>
            <i class="hole"></i>
            <div class="card a"><div class="thumb">${art("landing", 180, 101)}<span class="pin">${ICON.star}</span></div><div class="faces"><i class="face" style="--av:#9747ff">S</i></div><div class="cn"><span class="g">${ICON.design}</span>Ligma site — v3</div><div class="cm">Website · You edited 12 min ago</div></div>
            <div class="card b"><div class="thumb">${art("icons", 180, 101)}<span class="pin">${ICON.star}</span></div><div class="cn"><span class="g">${ICON.design}</span>Icon set 16px</div><div class="cm">App · You edited 5 h ago</div></div>
            <div class="card c"><div class="thumb">${art("bank", 180, 101)}<span class="pin">${ICON.star}</span></div><div class="cn"><span class="g">${ICON.design}</span>Halcyon Bank</div><div class="cm">Client work · 4 h ago</div></div>
            <div class="card d"><div class="thumb">${art("board", 180, 101)}<span class="pin">${ICON.star}</span></div><div class="cn"><span class="g board">${ICON.board}</span>Q4 roadmap</div><div class="cm">Marketing · Yesterday</div></div>
          </section>
        </div>`,
      css: `
        .win { left: 20px; top: 20px; width: 740px; height: 420px; }
        .card { position: absolute; top: 136px; left: calc(32px + var(--slot) * 200px); width: 180px; transition: left 360ms cubic-bezier(.16, 1, .3, 1); }
        .a { --slot: 0; } .b { --slot: 1; } .c { --slot: 2; } .d { --slot: 3; }
        .at-3 .a { --slot: 1; transition-delay: 500ms; } .at-3 .b { --slot: 2; transition-delay: 300ms; }
        .c { z-index: 2; transition: left 1100ms ${EASE}, padding 140ms, margin 140ms, background-color 140ms, box-shadow 140ms; }
        .at-2 .c { margin: -6px 0 0 -6px; padding: 6px; border-radius: 12px; background: var(--bg); box-shadow: 0 18px 44px rgba(0, 0, 0, .28), 0 4px 12px rgba(0, 0, 0, .18), 0 0 0 1px var(--border); }
        .at-3 .c { --slot: 0; }
        .at-4 .c { margin: 0; padding: 0; background: none; box-shadow: none; }
        .hole { position: absolute; top: 136px; left: 432px; width: 180px; height: 101px; border-radius: 6px; background: color-mix(in srgb, var(--brand) 10%, transparent); box-shadow: inset 0 0 0 1.5px color-mix(in srgb, var(--brand) 40%, transparent); opacity: 0; transition: left 360ms cubic-bezier(.16, 1, .3, 1) 300ms, opacity 140ms; }
        .at-2 .hole { opacity: 1; }
        .at-3 .hole { left: 32px; transition-delay: 600ms, 0ms; }
        .at-4 .hole { opacity: 0; }
        .faces .face { transform: scale(0); transition: transform 300ms cubic-bezier(.16, 1, .3, 1); }
        .at-5 .faces .face { transform: none; }`,
    },

    "tab-emoji": {
      title: "Tab emoji",
      steps: [
        { caption: "Your file tabs", ms: 1100, at: [330, 190] },
        { caption: "Right-click one", ms: 650, at: [268, 35] },
        { caption: "Right-click one", ms: 900, click: true },
        { caption: "Add Emoji", ms: 600, at: [306, 82] },
        { caption: "Add Emoji", ms: 700, click: true },
        { caption: "Pick one", ms: 700, at: [402, 146] },
        { caption: "It's the tab's icon now", ms: 1900, click: true },
      ],
      html: `
        <div class="win">
          ${tabBar({ list: [{ kind: "design", title: "Brand kit" }, { kind: "design", title: "Onboarding flow", cls: "on before", icon: `<span class="ico">${ICON.design}<span class="emoji">🚀</span></span>` }, { kind: "board", title: "Team retro" }] })}
          <div class="view">${editor(
            [layer("frame", "Welcome", 0, "caretDown", "own"), layer("text", "Get started", 1), layer("image", "Hero", 1), layer("frame", "Sign up", 0, "caretRight"), layer("frame", "Done", 0, "caretRight")].join(""),
            `<span class="fl" style="left:24px;top:24px">Welcome</span><div class="fr phone" style="left:24px;top:42px"><b>Welcome</b><small>Plan, design and ship together</small><em>Get started</em></div>`,
          )}</div>
        </div>
        <div class="tmenu"><span class="it">Pin Tab</span><span class="it pick">Add Emoji</span><span class="it">Copy Link</span><span class="it">Open in Browser</span><span class="it">Reload</span><span class="it">Move to New Window</span><i class="sep"></i><span class="it">Close</span></div>
        <div class="picker">
          <div class="psearch">${ICON.search}<span>Search emoji</span></div>
          <h6>Suggested</h6>
          <div class="cells">${[..."😀❤👍🔥✨🎨🚀💡✅📌⭐🎯📱🧩🌈🍋"].map((e, i) => `<span${i === 6 ? ' class="pick"' : ""}>${e}</span>`).join("")}</div>
          <h6>Smileys &amp; People</h6>
          <div class="cells">${[..."😃😄😁😆😅🤣😂🙂"].map((e) => `<span>${e}</span>`).join("")}</div>
        </div>`,
      css: `
        .win { left: 16px; top: 16px; width: 540px; height: 300px; }
        .view { position: absolute; left: 0; right: 0; top: 38px; bottom: 0; }
        .ico { position: relative; display: grid; flex: none; place-items: center; width: 16px; height: 16px; color: var(--accent); }
        .ico .emoji { position: absolute; font-size: 14px; line-height: 16px; transform: scale(0); transition: transform 280ms cubic-bezier(.16, 1, .3, 1); }
        .ico svg { transition: opacity 120ms; }
        .at-6 .ico svg { opacity: 0; }
        .at-6 .ico .emoji { transform: none; }
        .tmenu { position: absolute; left: 268px; top: 38px; display: flex; flex-direction: column; min-width: 176px; padding: 8px; border-radius: 8px; background: #1e1e1e; color: #fff; box-shadow: 0 5px 17px rgba(0, 0, 0, .3), 0 2px 7px rgba(0, 0, 0, .2), inset 0 0 0 .5px rgba(255, 255, 255, .12); opacity: 0; transition: opacity 100ms; }
        .it { display: flex; align-items: center; height: 24px; padding: 0 16px 0 8px; border-radius: 5px; white-space: nowrap; }
        .sep { height: 1px; margin: 8px -8px; background: rgba(255, 255, 255, .1); }
        .at-2 .tmenu { opacity: 1; }
        .at-3 .it.pick { background: #0d99ff; }
        .at-4 .tmenu { opacity: 0; }
        .picker { position: absolute; left: 186px; top: 54px; width: 288px; height: 360px; padding: 8px; border-radius: 8px; background: var(--bg); box-shadow: 0 5px 17px rgba(0, 0, 0, .3), 0 2px 7px rgba(0, 0, 0, .2), 0 0 0 .5px var(--border); opacity: 0; transition: opacity 120ms; }
        .psearch { display: flex; align-items: center; gap: 4px; height: 28px; padding: 0 6px; border: 1px solid var(--brand); border-radius: 5px; background: var(--bg-secondary); color: var(--text-secondary); }
        h6 { margin: 0; padding: 10px 4px 4px; font-size: 11px; font-weight: 550; line-height: 16px; }
        .cells { display: grid; grid-template-columns: repeat(8, 32px); grid-auto-rows: 32px; }
        .cells span { display: grid; place-items: center; border-radius: 5px; font-size: 20px; line-height: 1; }
        .at-5 .cells .pick { background: var(--hover); }
        .at-4 .picker { opacity: 1; }
        .at-6 .picker { opacity: 0; }`,
    },

    "ligma-mcp": {
      title: "Ligma MCP",
      steps: [
        { caption: "Ligma MCP, in the right panel", ms: 1500, at: [150, 250] },
        { caption: "What AI tools did in the file, newest first", ms: 1300 },
        { caption: "What AI tools did in the file, newest first", ms: 1200 },
        { caption: "What AI tools did in the file, newest first", ms: 1300 },
        { caption: "What AI tools did in the file, newest first", ms: 900 },
        { caption: "Select what a call made", ms: 800, at: [462, 233] },
        { caption: "Select what a call made", ms: 1900, click: true },
      ],
      html: `
        <div class="win">
          <div class="ed">
            <div class="cv">
              <span class="fl card-l">Pricing card</span>
              <div class="card2"><b>Pro</b><span>$12 a month</span><em>Choose Pro</em></div>
            </div>
            <div class="rp">
              <div class="rh"><b>Design</b><span>Prototype</span><em>100%</em></div>
              <div class="sec"><div class="sh">Page</div><div class="srow2"><i class="swatch"></i>1E1E1E<span>100%</span></div></div>
              <div class="sec mcp">
                <div class="sh">Ligma MCP<span class="chip">Connected</span><span class="cog">${ICON.gear}</span></div>
                <div class="mr r3"><span class="mi2"><span class="spin">${ICON.spinner}</span><span class="ok">${ICON.done}</span></span><span class="mn">create_text</span><span class="mm">now</span></div>
                <div class="mr r2"><span class="mi2"><span class="spin">${ICON.spinner}</span><span class="ok">${ICON.done}</span></span><span class="mn">set_auto_layout</span><span class="mm">now</span></div>
                <div class="mr r1"><span class="mi2"><span class="spin">${ICON.spinner}</span><span class="ok">${ICON.done}</span></span><span class="mn">create_frame</span><span class="mm">now</span><span class="sel2">${ICON.target}</span></div>
              </div>
            </div>
          </div>
        </div>`,
      css: `
        .win { left: -80px; top: 16px; width: 560px; height: 300px; }
        .rp { flex: none; width: 240px; border-left: 1px solid var(--border); background: var(--bg); }
        .rh { display: flex; align-items: center; gap: 12px; height: 40px; padding: 0 16px; border-bottom: 1px solid var(--border); }
        .rh b { font-weight: 550; } .rh span { color: var(--text-secondary); } .rh em { margin-left: auto; color: var(--text-secondary); font-style: normal; }
        .sec { padding-bottom: 8px; border-bottom: 1px solid var(--border); }
        .sh { display: flex; align-items: center; height: 32px; padding: 0 8px 0 16px; font-weight: 550; }
        .chip { display: inline-flex; align-items: center; height: 16px; margin-left: 8px; padding: 0 4px; border-radius: 5px; box-shadow: inset 0 0 0 1px var(--border); font-weight: 450; }
        .cog { display: grid; place-items: center; width: 24px; height: 24px; margin-left: auto; color: var(--text-secondary); }
        .srow2 { display: flex; align-items: center; gap: 8px; height: 32px; padding: 0 16px; }
        .srow2 .swatch { width: 14px; height: 14px; border-radius: 3px; background: var(--d-canvas); box-shadow: inset 0 0 0 1px var(--border); }
        .srow2 span { margin-left: auto; color: var(--text-secondary); }
        .mr { position: relative; display: flex; align-items: center; height: 0; margin: 0 8px; padding-right: 8px; overflow: hidden; border-radius: 5px; opacity: 0; transition: height 220ms ${EASE}, opacity 220ms; }
        .mi2 { position: relative; display: grid; flex: none; place-items: center; width: 24px; height: 24px; color: var(--text-secondary); }
        .mi2 > span { position: absolute; display: grid; place-items: center; }
        .spin svg { animation: demo-spin .8s linear infinite; }
        .ok { opacity: 0; }
        .mn { flex: 1; min-width: 0; padding-left: 4px; white-space: nowrap; }
        .mm { margin-left: 8px; color: var(--text-secondary); }
        .sel2 { position: absolute; right: 2px; top: 1px; display: none; place-items: center; width: 24px; height: 24px; border-radius: 4px; color: var(--text); background: var(--hover); }
        .at-1 .r1, .at-2 .r2, .at-3 .r3 { height: 26px; opacity: 1; }
        .at-2 .r1 .spin, .at-3 .r2 .spin, .at-4 .r3 .spin { opacity: 0; }
        .at-2 .r1 .ok, .at-3 .r2 .ok, .at-4 .r3 .ok { opacity: 1; }
        .at-5 .r1 { background: var(--hover); }
        .at-5 .r1 .sel2 { display: grid; }
        .at-5 .r1 .mm { visibility: hidden; }
        .card-l { left: 120px; top: 50px; opacity: 0; transition: opacity 300ms; }
        .card2 { position: absolute; left: 120px; top: 68px; display: flex; flex-direction: column; gap: 0; width: 150px; height: 110px; padding: 0; overflow: hidden; border-radius: 2px; background: #fff; color: #1e1a3a; opacity: 0; transform: scale(.96); transition: opacity 300ms, transform 300ms ${EASE}, gap 400ms ${EASE}, padding 400ms ${EASE}, box-shadow 200ms; }
        .card2 > * { opacity: 0; transition: opacity 300ms; }
        .card2 b { font-size: 16px; font-weight: 700; line-height: 20px; }
        .card2 span { color: #6b6880; }
        .card2 em { align-self: flex-start; margin-top: auto; padding: 4px 10px; border-radius: 6px; background: #6a5cff; color: #fff; font-style: normal; font-weight: 600; }
        .at-1 :is(.card-l, .card2) { opacity: 1; transform: none; }
        .at-2 .card2 { gap: 4px; padding: 16px; }
        .at-3 .card2 > * { opacity: 1; }
        .at-6 .card2 { box-shadow: 0 0 0 1px var(--brand); }
        .at-6 .card-l { color: var(--brand); }`,
    },

    "lasso-fill": {
      title: "Lasso fill",
      steps: [
        { caption: "Lasso fill, under Pencil", ms: 1100, at: [330, 120] },
        { caption: "Lasso fill, under Pencil", ms: 700, at: [288, 236] },
        { caption: "Lasso fill, under Pencil", ms: 700, click: true },
        { caption: "Lasso fill, under Pencil", ms: 600, at: [300, 192] },
        { caption: "Lasso fill, under Pencil", ms: 500, click: true },
        { caption: "Draw around an area", ms: 700, at: [186, 112] },
        { caption: "Draw around an area", ms: 1650, along: "M186 112C188 76 230 58 262 64C296 70 318 100 312 128C306 154 262 162 226 150C204 143 188 132 190 124", move: 1500 },
        { caption: "It fills with color, smoothed", ms: 2000, at: [380, 190] },
      ],
      html: `
        <div class="win canvas"></div>
        <span class="fl" style="left:110px;top:30px">Sticker</span>
        <div class="sheet"></div>
        <svg class="loop" viewBox="0 0 480 267" width="480" height="267">
          <defs><mask id="reveal"><path class="rv" d="M186 112C188 76 230 58 262 64C296 70 318 100 312 128C306 154 262 162 226 150C204 143 188 132 190 124" pathLength="1"/></mask></defs>
          <path class="filled" d="M186 112C188 76 230 58 262 64C296 70 318 100 312 128C306 154 262 162 226 150C204 143 188 132 186 112Z"/>
          <path class="dash" mask="url(#reveal)" d="M186 112C188 76 230 58 262 64C296 70 318 100 312 128C306 154 262 162 226 150C204 143 188 132 190 124"/>
        </svg>
        ${toolbar()}
        <div class="pmenu"><span class="pit">${ICON.pencil}Pencil<em>Shift+P</em></span><span class="pit las">${ICON.lasso}Lasso fill</span></div>`,
      css: `
        .sheet { position: absolute; left: 110px; top: 48px; width: 260px; height: 150px; background: #fff; }
        .loop { position: absolute; left: 0; top: 0; }
        .rv { fill: none; stroke: #fff; stroke-width: 8; stroke-dasharray: 1; stroke-dashoffset: 1; }
        .at-6 .rv { stroke-dashoffset: 0; transition: stroke-dashoffset 1500ms linear; }
        .dash { fill: color-mix(in srgb, var(--brand) 8%, transparent); stroke: var(--brand); stroke-width: 1; stroke-dasharray: 4 3; fill-opacity: 0; }
        .filled { fill: #ff7262; stroke: var(--brand); stroke-width: 1; opacity: 0; transition: opacity 300ms; }
        .at-7 .filled { opacity: 1; }
        .at-7 .dash { opacity: 0; }
        .pmenu { position: absolute; left: 250px; top: 148px; display: flex; flex-direction: column; width: 170px; padding: 8px; border-radius: 13px; background: #1e1e1e; color: #fff; box-shadow: 0 5px 17px rgba(0, 0, 0, .3), 0 2px 7px rgba(0, 0, 0, .2); opacity: 0; transition: opacity 120ms; }
        .pit { display: flex; align-items: center; gap: 8px; height: 24px; padding: 0 8px; border-radius: 5px; }
        .pit em { margin-left: auto; font-style: normal; opacity: .5; }
        .at-2 .pmenu { opacity: 1; }
        .at-3 .las { background: #0d99ff; }
        .at-4 .pmenu { opacity: 0; }
        .toolbar .tool .li2 { display: none; }
        .at-4 .toolbar .tool .pi { display: none; }
        .at-4 .toolbar .tool .li2 { display: grid; }
        .at-4 .toolbar .tool.on { background: none; color: var(--text); }
        .at-4 .toolbar .tool.pencil { background: var(--brand); color: #fff; }`,
    },

    "app-icons": {
      title: "App icons",
      size: [640, 356],
      steps: [
        { caption: "Settings > App Icon", ms: 1300, at: [300, 230] },
        { caption: "Pick one of dozens", ms: 700, at: [451, 260] },
        { caption: "Pick one of dozens", ms: 1500, click: true },
        { caption: "It's on the taskbar and the Dock", ms: 1700, at: [342, 336] },
        { caption: "Change it any time", ms: 700, at: [354, 260] },
        { caption: "Change it any time", ms: 1800, click: true },
      ],
      html: `
        <div class="win">
          <div class="head">Settings<span class="shut">${ICON.close}</span></div>
          <nav class="snav">
            <div class="find">${ICON.search}<span class="q"><span class="ph">Search</span></span></div>
            <span class="pg">${ICON.general}General</span><span class="pg">${ICON.appearance}Appearance</span><span class="pg on">${ICON.appIcon}App Icon</span><span class="pg">${ICON.tabs}Tabs &amp; Memory</span>
            <i class="rule"></i><span class="pg">${ICON.editor}Editor</span><span class="pg">${ICON.images}Images</span>
          </nav>
          <main class="ai-page">
            <div class="pt">App Icon</div>
            <h5>Current icon</h5>
            <div class="cur"><span class="stack"><img data-icon="ligma" class="c0"><img data-icon="onyx" class="c1"><img data-icon="ligma-dark" class="c2"></span><span class="cn2"><b><span class="c0">Ligma</span><span class="c1">Onyx</span><span class="c2">Ligma Dark</span></b><small>On the taskbar and in the Start menu, and kept after updates</small></span></div>
            <h5>Colorways</h5>
            <div class="iconset">
              <span class="ic i0"><img data-icon="ligma">Ligma</span>
              <span class="ic i2"><img data-icon="ligma-dark">Ligma Dark</span>
              <span class="ic i1"><img data-icon="onyx">Onyx</span>
              <span class="ic"><img data-icon="ink">Ink</span>
            </div>
          </main>
        </div>
        <div class="taskbar"><span class="tbi"><i class="g1"></i></span><span class="tbi"><i class="g2"></i></span><span class="tbi me"><span class="stack"><img data-icon="ligma" class="c0"><img data-icon="onyx" class="c1"><img data-icon="ligma-dark" class="c2"></span></span><span class="tbi"><i class="g3"></i></span></div>`,
      css: `
        .win { left: 16px; top: 8px; width: 660px; height: 400px; }
        .head { position: relative; display: flex; align-items: center; height: 38px; padding-left: 16px; border-bottom: 1px solid var(--border); font-weight: 550; }
        .shut { position: absolute; right: 0; top: 0; display: grid; place-items: center; width: 46px; height: 38px; color: var(--text-secondary); }
        .ai-page { position: absolute; left: 185px; top: 39px; right: 0; }
        .pt { padding: 14px 16px 2px; font-size: 13px; font-weight: 600; line-height: 20px; }
        h5 { margin: 0; padding: 8px 16px 4px; font-size: 11px; font-weight: 550; line-height: 16px; }
        .cur { display: flex; align-items: center; gap: 16px; padding: 6px 16px 10px; }
        .cur .stack { width: 64px; height: 64px; }
        .cn2 b { display: grid; font-size: 13px; font-weight: 550; line-height: 20px; }
        .cn2 b > span { grid-area: 1 / 1; }
        .cn2 small { display: block; color: var(--text-secondary); font-size: 11px; }
        .stack { position: relative; display: grid; flex: none; }
        .stack img { grid-area: 1 / 1; width: 100%; height: 100%; transition: opacity 200ms; }
        .c1, .c2 { opacity: 0; }
        .at-2 .c0 { opacity: 0; } .at-2 .c1 { opacity: 1; } .at-5 .c1 { opacity: 0; } .at-5 .c2 { opacity: 1; }
        .iconset { display: grid; grid-template-columns: repeat(4, 97px); padding: 4px 8px; }
        .ic { display: flex; flex-direction: column; align-items: center; gap: 6px; height: 97px; padding-top: 8px; border-radius: 8px; color: var(--text-secondary); transition: box-shadow 160ms; }
        .ic img { width: 58px; height: 58px; }
        .i0 { box-shadow: inset 0 0 0 2px var(--brand); color: var(--text); font-weight: 550; }
        .at-2 .i0 { box-shadow: none; color: var(--text-secondary); font-weight: 450; }
        .at-2 .i1 { box-shadow: inset 0 0 0 2px var(--brand); color: var(--text); font-weight: 550; }
        .at-5 .i1 { box-shadow: none; color: var(--text-secondary); font-weight: 450; }
        .at-5 .i2 { box-shadow: inset 0 0 0 2px var(--brand); color: var(--text); font-weight: 550; }
        .taskbar { position: absolute; left: 0; right: 0; bottom: 0; display: flex; justify-content: center; gap: 4px; height: 40px; padding-top: 2px; background: rgb(28 28 30 / .88); box-shadow: 0 -1px rgb(255 255 255 / .08); backdrop-filter: blur(20px); }
        .tbi { position: relative; display: grid; place-items: center; width: 40px; height: 36px; border-radius: 5px; }
        .tbi i { width: 24px; height: 24px; border-radius: 6px; }
        .g1 { background: linear-gradient(135deg, #ffd25e, #f2a33a); }
        .g2 { background: linear-gradient(135deg, #5ec8ff, #2a7bf2); border-radius: 50% !important; }
        .g3 { background: linear-gradient(135deg, #9b8cff, #6a5cff); }
        .tbi.me { background: rgb(255 255 255 / .08); }
        .tbi.me::after { content: ""; position: absolute; bottom: 1px; width: 16px; height: 3px; border-radius: 2px; background: #6cb8ff; }
        .tbi .stack { width: 26px; height: 26px; }`,
    },

    "split-view": {
      title: "Split view",
      size: [560, 311],
      steps: [
        { caption: "Drag a file tab onto the canvas", ms: 1100, at: [350, 250] },
        { caption: "Drag a file tab onto the canvas", ms: 700, at: [297, 35] },
        { caption: "Drag a file tab onto the canvas", ms: 400, click: true },
        { caption: "Drop it on either half", ms: 1300, at: [470, 190], move: 900 },
        { caption: "Two files side by side, one set of panels", ms: 2300, click: true },
      ],
      html: `
        <div class="win">
          ${tabBar({ home: false, list: [{ kind: "design", title: "Onboarding flow", cls: "on" }, { kind: "board", title: "Team retro", cls: "two" }] })}
          <div class="view">${editor(
            [layer("frame", "Welcome", 0, "caretDown", "own"), layer("text", "Get started", 1), layer("image", "Hero", 1), layer("frame", "Sign up", 0, "caretRight"), layer("frame", "Done", 0, "caretRight")].join(""),
            `<span class="fl" style="left:24px;top:24px">Welcome</span><div class="fr phone" style="left:24px;top:42px"><b>Welcome</b><small>Plan, design and ship together</small><em>Get started</em></div>
             <div class="half"><span class="fl" style="left:16px;top:24px">Retro board</span><div class="fr" style="left:16px;top:42px">${art("board", 220, 124)}</div></div>
             <i class="hint2"></i>`,
          )}</div>
        </div>
        <div class="ghost">${ICON.board}Team retro</div>`,
      css: `
        .win { left: 16px; top: 16px; width: 528px; height: 330px; }
        .view { position: absolute; left: 0; right: 0; top: 38px; bottom: 0; }
        .half { position: absolute; left: 50%; top: 0; bottom: 0; right: 0; background: var(--d-canvas); box-shadow: -1px 0 var(--border); opacity: 0; transition: opacity 250ms; }
        .hint2 { position: absolute; left: calc(50% + 6px); top: 6px; right: 6px; bottom: 6px; border: 2px solid var(--brand); border-radius: 8px; background: color-mix(in srgb, var(--brand) 16%, transparent); opacity: 0; transition: opacity 160ms; }
        .at-3 .hint2 { opacity: 1; transition-delay: 600ms; }
        .at-4 .hint2 { opacity: 0; transition-delay: 0ms; }
        .at-4 .half { opacity: 1; }
        .at-4 .t.two { background: var(--bg); color: var(--text); }
        .at-4 .t.two > svg { color: var(--accent); }
        .ghost { position: absolute; left: 0; top: 0; display: flex; align-items: center; gap: 8px; height: 38px; padding: 0 12px; border-radius: 6px; background: var(--bg); color: var(--text); box-shadow: 0 8px 24px rgba(0, 0, 0, .35); font: 500 12px/1 -apple-system, BlinkMacSystemFont, "Segoe UI Variable Text", "Segoe UI", "Inter", sans-serif; letter-spacing: 0; transform: translate(232px, 16px); opacity: 0; transition: opacity 120ms, transform 900ms ${EASE}; }
        .ghost svg { color: #9747ff; }
        .at-2 .ghost { opacity: .85; }
        .at-3 .ghost { transform: translate(405px, 171px); }
        .at-4 .ghost { opacity: 0; }`,
    },

    "select-object": {
      title: "Select object",
      steps: [
        { caption: "An image", ms: 1000, at: [330, 120] },
        { caption: "Select object, in the image bar", ms: 700, at: [191, 236] },
        { caption: "Select object, in the image bar", ms: 600, click: true },
        { caption: "Point at what you want", ms: 900, at: [240, 100] },
        { caption: "Click to pick it, on your computer", ms: 1400, click: true },
        { caption: "Isolate cuts it out", ms: 700, at: [257, 236] },
        { caption: "Isolate cuts it out", ms: 1900, click: true },
      ],
      html: `
        <div class="win canvas"></div>
        ${selected(`${PLANT}<svg class="ov" viewBox="0 0 260 146" width="260" height="146" preserveAspectRatio="xMidYMid slice">
          <defs>
            <filter id="hover" x="-5%" y="-5%" width="110%" height="110%"><feMorphology in="SourceAlpha" operator="dilate" radius="1.2" result="d"/><feComposite in="d" in2="SourceAlpha" operator="out" result="edge"/><feFlood class="fb" result="b"/><feComposite in="b" in2="edge" operator="in" result="line"/><feFlood class="fb18" result="f"/><feComposite in="f" in2="SourceAlpha" operator="in" result="fill"/><feMerge><feMergeNode in="fill"/><feMergeNode in="line"/></feMerge></filter>
            <filter id="picked" x="-5%" y="-5%" width="110%" height="110%"><feMorphology in="SourceAlpha" operator="dilate" radius="1.2" result="d"/><feComposite in="d" in2="SourceAlpha" operator="out" result="edge"/><feFlood flood-color="#fff" result="w"/><feComposite in="w" in2="edge" operator="in" result="line"/><feFlood class="fb30" result="f"/><feComposite in="f" in2="SourceAlpha" operator="in" result="fill"/><feMerge><feMergeNode in="fill"/><feMergeNode in="line"/></feMerge></filter>
          </defs>
          <use class="o-hover" href="#subject" filter="url(#hover)"/><use class="o-picked" href="#subject" filter="url(#picked)"/>
        </svg>`, "260 × 146")}
        <div class="bar image"><span class="b icon">${ICON.crop}</span><span class="div"></span><span class="b" style="width:102px">${ICON.pick}Select object</span><span class="b" style="width:134px">${ICON.cutout}Remove background</span></div>
        <div class="bar obj"><span class="seg"><span class="on">New</span><span>Add</span><span>Take away</span></span><span class="div"></span><span class="b" style="width:70px">${ICON.isolate}Isolate</span><span class="b" style="width:62px">${ICON.erase}Erase</span><span class="div"></span><span class="b done">Done</span></div>`,
      css: `
        .fb { flood-color: var(--brand); } .fb18 { flood-color: var(--brand); flood-opacity: .18; } .fb30 { flood-color: var(--brand); flood-opacity: .3; }
        .ov { position: absolute; inset: 0; }
        .ov use { opacity: 0; transition: opacity 120ms; }
        .at-3 .o-hover { opacity: 1; }
        .at-4 .o-hover { opacity: 0; }
        .at-4 .o-picked { opacity: 1; }
        .at-6 .o-picked { opacity: 0; }
        .backdrop { transition: opacity 400ms ${EASE}; }
        .at-6 .backdrop { opacity: 0; }
        .bar.obj { opacity: 0; }
        .at-2 .bar.image { opacity: 0; }
        .at-2 .bar.obj { opacity: 1; }`,
    },

    vectorize: {
      title: "Vectorize",
      steps: [
        { caption: "An image", ms: 1200, at: [300, 120] },
        { caption: "Vectorize, in the image bar", ms: 700, at: [329, 236] },
        { caption: "Traced into flat-colored shapes", ms: 1900, click: true },
        { caption: "Recolor it, like in grayscale", ms: 700, at: [151, 236] },
        { caption: "Recolor it, like in grayscale", ms: 1400, click: true },
        { caption: "or merge it down to fewer colors", ms: 700, at: [281, 236] },
        { caption: "or merge it down to fewer colors", ms: 1900, at: [268, 236], move: 600 },
      ],
      html: `
        <div class="win canvas"></div>
        ${selected(`<canvas class="orig" data-size="260x146" data-sharp="1"></canvas><canvas class="v6" data-size="260x146" data-sharp="1" data-paint="vector:6"></canvas><canvas class="g6" data-size="260x146" data-sharp="1" data-paint="vector:6:gray"></canvas><canvas class="g3" data-size="260x146" data-sharp="1" data-paint="vector:3:gray"></canvas>`, "260 × 146")}
        <div class="bar image"><span class="b icon">${ICON.crop}</span><span class="div"></span><span class="b" style="width:134px">${ICON.cutout}Remove background</span><span class="b" style="width:82px">${ICON.vectorize}Vectorize</span></div>
        <div class="bar rec"><span class="rt">Recolor</span><span class="modes"><span class="mode color on"><i></i></span><span class="mode gray"><i></i></span><span class="mode bw"><i></i></span></span><span class="div"></span><span class="count"><span class="n6">6</span><span class="n3">3</span></span><span class="slider"><i class="fill"></i><i class="thumb"></i></span><span class="div"></span><span class="b done primary">Done</span></div>`,
      css: `
        .v6, .g6, .g3 { opacity: 0; transition: opacity 250ms; }
        .at-2 .v6 { opacity: 1; }
        .at-4 .g6 { opacity: 1; }
        .at-6 .g3 { opacity: 1; transition-delay: 300ms; }
        .bar.rec { opacity: 0; }
        .at-2 .bar.image { opacity: 0; }
        .at-2 .bar.rec { opacity: 1; }
        .rt { padding: 0 4px; }
        .modes { display: flex; gap: 2px; }
        .mode { display: grid; place-items: center; width: 24px; height: 24px; border-radius: 5px; }
        .mode i { width: 14px; height: 14px; border-radius: 3px; box-shadow: inset 0 0 0 1px rgb(255 255 255 / .2); }
        .color i { background: conic-gradient(#ff3b30, #ffcc00, #34c759, #0a84ff, #af52de, #ff3b30); }
        .gray i { background: linear-gradient(135deg, #fff, #000); }
        .bw i { background: linear-gradient(135deg, #fff 50%, #000 50%); }
        .mode.on { background: var(--hover); box-shadow: inset 0 0 0 1px var(--border); }
        .at-4 .mode.color { background: none; box-shadow: none; }
        .at-4 .mode.gray { background: var(--hover); box-shadow: inset 0 0 0 1px var(--border); }
        .count { display: grid; width: 40px; height: 24px; padding: 0 8px; border-radius: 5px; background: var(--bg-secondary); line-height: 24px; }
        .count > span { grid-area: 1 / 1; }
        .n3 { opacity: 0; }
        .at-6 .n6 { opacity: 0; transition-delay: 300ms; } .at-6 .n3 { opacity: 1; transition-delay: 300ms; }
        .slider { position: relative; width: 96px; height: 16px; margin: 0 4px; }
        .slider::before { content: ""; position: absolute; left: 0; right: 0; top: 7px; height: 2px; border-radius: 1px; background: var(--border); }
        .slider .fill { position: absolute; left: 0; top: 7px; width: 27px; height: 2px; border-radius: 1px; background: var(--brand); transition: width 600ms ${EASE}; }
        .slider .thumb { position: absolute; left: 21px; top: 2px; width: 12px; height: 12px; border-radius: 50%; background: #fff; box-shadow: 0 1px 3px rgb(0 0 0 / .35); transition: left 600ms ${EASE}; }
        .at-6 .slider .fill { width: 14px; } .at-6 .slider .thumb { left: 8px; }
        .b.primary { background: var(--brand); color: #fff; }`,
    },

    "remove-background": {
      title: "Remove background",
      steps: [
        { caption: "An image with a background", ms: 1300, at: [320, 120] },
        { caption: "Remove background, in the image bar", ms: 700, at: [260, 236] },
        { caption: "It runs on your computer", ms: 1500, click: true },
        { caption: "The original stays underneath, hidden", ms: 2100 },
      ],
      html: `
        <div class="win canvas"></div>
        ${selected(`${PLANT}<i class="shimmer"></i>`, "260 × 146")}
        <div class="bar image"><span class="b icon">${ICON.crop}</span><span class="div"></span><span class="b" style="width:134px">${ICON.cutout}Remove background</span></div>`,
      css: `
        .backdrop { transition: opacity 450ms ${EASE}; }
        .at-3 .backdrop { opacity: 0; }
        .shimmer { position: absolute; inset: 0; background: linear-gradient(100deg, transparent 35%, rgb(255 255 255 / .55) 50%, transparent 65%) no-repeat; background-size: 250% 100%; background-position: 150% 0; opacity: 0; }
        .at-2 .shimmer { opacity: 1; animation: demo-shimmer 1300ms linear; }
        .at-3 .shimmer { opacity: 0; }`,
    },

    "tab-previews": {
      title: "Tab previews",
      steps: [
        { caption: "Point at a tab", ms: 1000, at: [300, 200] },
        { caption: "Point at a tab", ms: 700, at: [125, 35] },
        { caption: "to see how it last looked", ms: 1800 },
        { caption: "Asleep tabs say so", ms: 700, at: [418, 35] },
        { caption: "Asleep tabs say so", ms: 1800 },
      ],
      html: `
        <div class="win">
          ${tabBar({ list: [{ kind: "design", title: "Brand kit", cls: "a" }, { kind: "design", title: "Onboarding flow", cls: "on" }, { kind: "board", title: "Team retro", cls: "b" }] })}
          <div class="view">${editor(
            [layer("frame", "Welcome", 0, "caretDown", "own"), layer("text", "Get started", 1), layer("image", "Hero", 1), layer("frame", "Sign up", 0, "caretRight")].join(""),
            `<span class="fl" style="left:24px;top:24px">Welcome</span><div class="fr phone" style="left:24px;top:42px"><b>Welcome</b><small>Plan, design and ship together</small><em>Get started</em></div>`,
          )}</div>
        </div>
        <div class="pv p1"><div class="pimg">${art("landing", 248, 140)}</div><div class="ptext"><b>Brand kit</b><span>Figma Design</span></div></div>
        <div class="pv p2"><div class="pimg">${art("board", 248, 140)}</div><div class="ptext"><b>Team retro</b><span>FigJam · Asleep</span></div></div>`,
      css: `
        .win { left: 16px; top: 16px; width: 520px; height: 300px; }
        .view { position: absolute; left: 0; right: 0; top: 38px; bottom: 0; }
        .t.b > *:not(.x) { opacity: .5; }
        .at-1 .t.a, .at-3 .t.b { background: var(--d-tab-hover, rgba(127, 127, 127, .14)); }
        .at-3 .t.a { background: none; }
        .pv { position: absolute; top: 58px; display: flex; flex-direction: column; gap: 8px; width: 264px; padding: 8px 8px 10px; border-radius: 13px; background: var(--bg); box-shadow: 0 0 0 .5px var(--border), 0 2px 5px rgba(0, 0, 0, .15), 0 6px 14px rgba(0, 0, 0, .2); opacity: 0; transform: translateY(-2px); transition: opacity 140ms, transform 140ms; }
        .p1 { left: 65px; } .p2 { left: 208px; }
        .pimg { overflow: hidden; border-radius: 6px; box-shadow: inset 0 0 0 1px var(--border); }
        .ptext { padding: 0 4px; }
        .ptext b { display: block; font-size: 13px; font-weight: 550; line-height: 20px; }
        .ptext span { color: var(--text-secondary); }
        .at-2 .p1 { opacity: 1; transform: none; }
        .at-3 .p1 { opacity: 0; }
        .at-3 .p2 { opacity: 1; transform: none; transition-delay: 600ms; }`,
    },

    "plugins-rail": {
      title: "Plugins in the left rail",
      steps: [
        { caption: "Your plugins, under Figma's own buttons", ms: 1500, at: [260, 200] },
        { caption: "Your plugins, under Figma's own buttons", ms: 1100, at: [40, 196] },
        { caption: "One click opens it", ms: 1800, click: true },
        { caption: "Right-click one for its menu", ms: 700, at: [40, 232] },
        { caption: "Right-click one for its menu", ms: 1700, click: true },
      ],
      html: `
        <div class="win">
          <div class="ed">
            <div class="rail">
              <span class="rb on">${ICON.layers}</span><span class="rb">${ICON.assets}</span><span class="rb">${ICON.find}</span>
              <i class="rsep"></i>
              <span class="rb"><i class="pl" style="--p:linear-gradient(135deg,#ff8a65,#f2416b)">${ICON.appearance}</i></span>
              <span class="rb p2b"><i class="pl" style="--p:linear-gradient(135deg,#8f7bff,#5b3df5)">${ICON.assets}</i></span>
              <span class="rb p3b"><i class="pl" style="--p:linear-gradient(135deg,#3dd68c,#0f9d63)">${ICON.images}</i></span>
              <span class="rb"><i class="pl" style="--p:linear-gradient(135deg,#ffd34d,#f5a524)">${ICON.textTool}</i></span>
            </div>
            <div class="lp"><div class="lh">Layers</div>${[layer("frame", "Home", 0, "caretDown", "own"), layer("text", "Title", 1), layer("rect", "Card", 1), layer("frame", "Profile", 0, "caretRight")].join("")}</div>
            <div class="cv"><span class="fl" style="left:24px;top:24px">Home</span><div class="fr phone" style="left:24px;top:42px"><b>Home</b><small>Today's picks</small><em>Open</em></div></div>
          </div>
        </div>
        <span class="tip">Icon Library</span>
        <div class="pw"><div class="pwh"><i class="pl sm" style="--p:linear-gradient(135deg,#8f7bff,#5b3df5)">${ICON.assets}</i><b>Icon Library</b>${ICON.close}</div><div class="pwb">${["home", "search", "star", "bell", "file", "lock", "plus", "check", "clock", "people", "images", "gear"].map((name) => `<span>${ICON[name]}</span>`).join("")}</div></div>
        <div class="cmenu"><span class="it">View details</span><span class="it">Remove</span></div>`,
      css: `
        .win { left: 16px; top: 16px; width: 560px; height: 300px; }
        .rail { display: flex; flex: none; flex-direction: column; align-items: center; gap: 4px; width: 48px; padding-top: 8px; border-right: 1px solid var(--border); background: var(--bg); }
        .rb { display: grid; place-items: center; width: 32px; height: 32px; border-radius: 5px; color: var(--text-secondary); }
        .rb.on { background: var(--bg-secondary); color: var(--text); }
        .rsep { width: 24px; height: 1px; margin: 4px 0; background: var(--border); }
        .pl { display: grid; place-items: center; width: 24px; height: 24px; border-radius: 6px; background: var(--p); color: #fff; }
        .pl svg { width: 14px; height: 14px; }
        .pl.sm { width: 16px; height: 16px; border-radius: 4px; }
        .pl.sm svg { width: 10px; height: 10px; }
        .at-1 .p2b, .at-4 .p3b { background: var(--hover); }
        .at-2 .p2b { background: var(--bg-secondary); }
        .at-3 .p2b { background: none; }
        .tip { position: absolute; left: 66px; top: 186px; padding: 2px 8px; border-radius: 5px; background: #1e1e1e; color: #fff; white-space: nowrap; opacity: 0; transition: opacity 100ms; }
        .at-1 .tip { opacity: 1; transition-delay: 800ms; }
        .at-2 .tip { opacity: 0; transition-delay: 0ms; }
        .pw { position: absolute; left: 250px; top: 40px; width: 220px; height: 210px; overflow: hidden; border-radius: 13px; background: var(--bg); box-shadow: 0 10px 28px rgba(0, 0, 0, .35), 0 0 0 .5px var(--border); opacity: 0; transform: scale(.97); transition: opacity 160ms, transform 160ms ${EASE}; }
        .pwh { display: flex; align-items: center; gap: 8px; height: 40px; padding: 0 12px; border-bottom: 1px solid var(--border); }
        .pwh b { flex: 1; font-weight: 550; }
        .pwh > svg { color: var(--text-secondary); }
        .pwb { display: grid; grid-template-columns: repeat(4, 1fr); gap: 6px; padding: 12px; background: #fff; color: #1e1e1e; height: 100%; }
        .pwb span { display: grid; place-items: center; height: 36px; border-radius: 6px; background: #f5f5f5; }
        .at-2 .pw { opacity: 1; transform: none; }
        .cmenu { position: absolute; left: 44px; top: 236px; display: flex; flex-direction: column; min-width: 140px; padding: 8px; border-radius: 13px; background: #1e1e1e; color: #fff; box-shadow: 0 5px 17px rgba(0, 0, 0, .3); opacity: 0; transition: opacity 100ms; }
        .cmenu .it { display: flex; align-items: center; height: 24px; padding: 0 8px; border-radius: 5px; }
        .at-4 .cmenu { opacity: 1; }`,
    },

    themes: {
      title: "Color themes",
      size: [640, 356],
      steps: [
        { caption: "Themes, in Settings > Appearance", ms: 1400, at: [520, 300] },
        { caption: "Themes, in Settings > Appearance", ms: 700, at: [319, 228] },
        { caption: "Each colors Figma's interface", ms: 1900, click: true },
        { caption: "Nine, each with a light and a dark", ms: 700, at: [319, 320] },
        { caption: "Nine, each with a light and a dark", ms: 1900, click: true },
      ],
      html: `
        <div class="tw ted">
          <div class="ed">
            <div class="lp"><div class="lh">Layers</div>${[layer("frame", "Desktop", 0, "caretDown", "own picked"), layer("frame", "Nav", 1, "caretRight"), layer("text", "Ship the next thing", 1), layer("rect", "Get started", 1), layer("frame", "Footer", 1, "caretRight")].join("")}</div>
            <div class="cv"><span class="fl">Desktop</span><div class="fr">${art("landing", 232, 130)}</div></div>
          </div>
        </div>
        <div class="win setw">
          <div class="head">Settings<span class="shut">${ICON.close}</span></div>
          <nav class="snav"><div class="find">${ICON.search}<span class="q"><span class="ph">Search</span></span></div><span class="pg">${ICON.general}General</span><span class="pg on">${ICON.appearance}Appearance</span><span class="pg">${ICON.appIcon}App Icon</span><span class="pg">${ICON.tabs}Tabs &amp; Memory</span><i class="rule"></i><span class="pg">${ICON.editor}Editor</span><span class="pg">${ICON.images}Images</span></nav>
          <main class="tpage"><h5>Themes</h5><small class="lede">One for light mode, one for dark. They color Figma's interface, not the canvas</small>
            ${themeCard("figma", "Figma")}${themeCard("grove", "Grove")}${themeCard("lagoon", "Lagoon")}
          </main>
        </div>`,
      css: `
        .tw { position: absolute; left: 420px; top: 40px; width: 420px; height: 340px; overflow: hidden; border-radius: 10px; box-shadow: 0 16px 40px rgba(0, 0, 0, .3), 0 0 0 .5px rgba(127, 127, 127, .35); }
        .ted .lp { background: var(--t-bg); border-color: var(--t-line); transition: background-color 400ms ${EASE}; }
        .ted .cv { background: var(--t-panel); transition: background-color 400ms ${EASE}; }
        .ted .lr.picked { background: var(--t-soft); transition: background-color 400ms ${EASE}; }
        .ted .lr.picked .li { color: var(--text); }
        .ted .fl { left: 24px; top: 24px; color: var(--t-accent); }
        .ted .fr { left: 24px; top: 42px; box-shadow: 0 0 0 1px var(--t-accent); }
        .setw { left: 16px; top: 8px; width: 420px; height: 380px; }
        .head { position: relative; display: flex; align-items: center; height: 38px; padding-left: 16px; border-bottom: 1px solid var(--border); font-weight: 550; }
        .shut { position: absolute; right: 0; top: 0; display: grid; place-items: center; width: 46px; height: 38px; color: var(--text-secondary); }
        .tpage { position: absolute; left: 185px; top: 39px; right: 0; padding: 0 16px; }
        h5 { margin: 0; padding: 8px 0 4px; font-size: 11px; font-weight: 550; line-height: 16px; }
        .lede { display: block; margin-bottom: 8px; color: var(--text-secondary); font-size: 11px; }
        .theme { display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 4px; height: 84px; margin-bottom: 8px; border-radius: 6px; box-shadow: inset 0 0 0 1px var(--border); color: var(--text-secondary); transition: color 160ms; }
        .orbs { display: flex; gap: 12px; }
        .orb { position: relative; width: 44px; height: 44px; overflow: hidden; border-radius: 50%; isolation: isolate; box-shadow: 0 0 0 1px rgba(127, 127, 127, .2); transition: box-shadow 160ms; }
        .orb::before { content: ""; position: absolute; inset: -18%; background: var(--orb); filter: blur(5px) saturate(1.2); }
        .figma { color: var(--text); font-weight: 550; }
        .figma .orb { box-shadow: 0 0 0 2px var(--bg), 0 0 0 4px var(--brand); }
        .at-2 .figma { color: var(--text-secondary); font-weight: 450; }
        .at-2 .figma .orb { box-shadow: 0 0 0 1px rgba(127, 127, 127, .2); }
        .at-2 .grove { color: var(--text); font-weight: 550; }
        .at-2 .grove .orb { box-shadow: 0 0 0 2px var(--bg), 0 0 0 4px var(--brand); }
        .at-4 .grove { color: var(--text-secondary); font-weight: 450; }
        .at-4 .grove .orb { box-shadow: 0 0 0 1px rgba(127, 127, 127, .2); }
        .at-4 .lagoon { color: var(--text); font-weight: 550; }
        .at-4 .lagoon .orb { box-shadow: 0 0 0 2px var(--bg), 0 0 0 4px var(--brand); }`,
    },

    discord: {
      title: "Discord status",
      steps: [
        { caption: "Your status on Discord", ms: 1800, at: [200, 220] },
        { caption: "Your status on Discord", ms: 700, at: [292, 35] },
        { caption: "It follows the file you're in", ms: 2200, click: true },
      ],
      html: `
        <div class="win">
          ${tabBar({ home: false, list: [{ kind: "design", title: "Onboarding flow", cls: "on a" }, { kind: "design", title: "Brand kit", cls: "b" }] })}
          <div class="view">${editor(
            [layer("frame", "Welcome", 0, "caretDown", "own"), layer("text", "Get started", 1), layer("image", "Hero", 1), layer("frame", "Sign up", 0, "caretRight")].join(""),
            "",
          )}</div>
        </div>
        <div class="dc">
          <div class="banner"></div>
          <div class="dav">C<i></i></div>
          <div class="dn"><b>Chris</b><span>chris</span></div>
          <div class="dsec">
            <h6>Playing</h6>
            <div class="act">
              <span class="app">${LOGO_COLOR}<i class="tool">${ICON.move}</i></span>
              <span class="lines"><b>Ligma</b><span class="swap"><span class="f1">Onboarding flow</span><span class="f2">Brand kit</span></span><span class="dim"><span class="f1">Welcome</span><span class="f2">Page 1</span></span><span class="dim">02:14 elapsed</span></span>
            </div>
          </div>
        </div>`,
      css: `
        .win { left: 16px; top: 16px; width: 380px; height: 300px; }
        .view { position: absolute; left: 0; right: 0; top: 38px; bottom: 0; }
        .at-2 .t.a { background: none; color: var(--d-tab-text); }
        .at-2 .t.a > svg { color: inherit; }
        .at-2 .t.a .x { visibility: hidden; }
        .at-2 .t.b { background: var(--bg); color: var(--text); }
        .at-2 .t.b > svg { color: var(--accent); }
        .at-2 .t.b .x { visibility: visible; }
        .dc { position: absolute; left: 292px; top: 64px; width: 176px; overflow: hidden; border-radius: 8px; background: #232428; color: #f2f3f5; box-shadow: 0 8px 24px rgba(0, 0, 0, .45), 0 0 0 1px rgba(255, 255, 255, .06); font-family: "gg sans", "Segoe UI", -apple-system, sans-serif; }
        .banner { height: 48px; background: linear-gradient(120deg, #5865f2, #9b6bff); }
        .dav { position: absolute; left: 12px; top: 20px; display: grid; place-items: center; width: 52px; height: 52px; border: 5px solid #232428; border-radius: 50%; background: #e8604c; color: #fff; font-size: 18px; font-weight: 600; }
        .dav i { position: absolute; right: -4px; bottom: -4px; width: 14px; height: 14px; border: 3px solid #232428; border-radius: 50%; background: #23a55a; }
        .dn { padding: 30px 12px 8px; }
        .dn b { display: block; font-size: 15px; font-weight: 700; line-height: 18px; }
        .dn span { color: #b5bac1; }
        .dsec { margin: 0 8px 8px; padding: 8px; border-radius: 6px; background: #111214; }
        h6 { margin: 0 0 6px; font-size: 11px; font-weight: 700; line-height: 14px; }
        .act { display: flex; gap: 8px; }
        .app { position: relative; display: grid; flex: none; place-items: center; width: 44px; height: 44px; border-radius: 8px; background: #fff; }
        .app > svg { width: 30px; height: 30px; }
        .tool { position: absolute; right: -5px; bottom: -5px; display: grid; place-items: center; width: 18px; height: 18px; border: 2px solid #111214; border-radius: 50%; background: #2c2c2c; color: #fff; }
        .tool svg { width: 10px; height: 10px; }
        .lines { display: flex; flex-direction: column; min-width: 0; font-size: 11px; line-height: 14px; }
        .lines b { font-weight: 600; }
        .lines .dim { color: #b5bac1; }
        .swap, .lines .dim:nth-of-type(2) { display: grid; }
        .swap > span, .dim > span { grid-area: 1 / 1; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; transition: opacity 250ms; }
        .f2 { opacity: 0; }
        .at-2 .f1 { opacity: 0; transition-delay: 500ms; }
        .at-2 .f2 { opacity: 1; transition-delay: 500ms; }`,
    },
  };

  // ---------- Effects (effects.rs) ----------
  // Each effect is shown at work on a layer, painted here the way the
  // effect makes it, small: from a picture in `FX_SOURCES`, or a vector
  // drawn from scratch. A painter takes `v`: 0 as the layer was, 1 as the
  // effect opens, 2 with its slider moved and 3 with a preset. Canvases
  // with `data-fx` are painted when their scene plays: `name:v`, or steps
  // joined by `>` for effects stacked in that order, on `data-src`

  // ---------- 3D models: a mug, ray marched once a page ----------

  // Ligma's own renderer runs in Figma's page, so the demo's model is drawn
  // here by a small ray marcher, lit as Ligma lights it at each step:
  // turning as Standard draws it, then with Enhanced's soft shadows and
  // shade in the creases, then under the Studio and Sunset presets. Drawn a
  // piece at a time, once a page, and copied into each scene that shows it
  const MUG = (() => {
    const length3 = (x, y, z) => Math.sqrt(x * x + y * y + z * z);
    // The mug, glazed, with coffee in it: the distance to it and what's there
    const field = (x, y, z) => {
      const q = Math.hypot(x, z);
      const bx = q - 0.42;
      const by = Math.abs(y + 0.02) - 0.44;
      const body = Math.min(Math.max(bx, by), 0) + Math.hypot(Math.max(bx, 0), Math.max(by, 0)) - 0.07;
      const hx = q - 0.39;
      const hy = Math.max(-0.36 - y, y - 1);
      const hole = Math.min(Math.max(hx, hy), 0) + Math.hypot(Math.max(hx, 0), Math.max(hy, 0)) - 0.02;
      let d = Math.max(body, -hole);
      const ring = Math.hypot(Math.hypot(x - 0.5, y - 0.02) - 0.22, z) - 0.06;
      d = Math.min(d, Math.max(ring, 0.44 - x));
      const coffee = Math.max(Math.abs(y - 0.24) - 0.005, q - 0.395);
      return coffee < d ? [coffee, 1] : [d, 0];
    };
    const LOOKS = [
      { color: [0.1, 0.3, 0.78], power: 70, spec: 0.55 },
      { color: [0.06, 0.025, 0.012], power: 160, spec: 0.8 },
    ];
    const norm = ([x, y, z]) => {
      const l = Math.hypot(x, y, z) || 1;
      return [x / l, y / l, z / l];
    };
    const LIGHTS = {
      default: { lights: [[[-0.7, 0.55, 0.45], [1, 1, 1]]], sky: [0.38, 0.38, 0.38] },
      studio: { lights: [[[-0.6, 0.45, 0.65], [1.05, 1, 0.95]], [[0.8, 0.15, 0.5], [0.3, 0.32, 0.36]], [[0.35, 0.55, -0.75], [1, 1, 1]]], sky: [0.2, 0.2, 0.22] },
      sunset: { lights: [[[-0.95, 0.1, 0.3], [2, 0.95, 0.4]]], sky: [0.16, 0.2, 0.42] },
    };
    // `turn` about the upright, seen from a little above
    const draw = (canvas, at, side, turn, lit, enhanced) => {
      const context = canvas.getContext("2d");
      const image = context.createImageData(side, side);
      const data = image.data;
      const tilt = 0.42;
      const [ct, st, cy, sy] = [Math.cos(tilt), Math.sin(tilt), Math.cos(turn), Math.sin(turn)];
      // From the camera's space into the mug's: undo the tilt, then the turn
      const into = ([x, y, z]) => {
        const [y1, z1] = [y * ct + z * st, -y * st + z * ct];
        return [x * cy - z1 * sy, y1, x * sy + z1 * cy];
      };
      const { lights, sky } = typeof lit === "string" ? LIGHTS[lit] : lit;
      const toLights = lights.map(([d, color]) => [into(norm(d)), color]);
      const up = into([0, 1, 0]);
      const eye = into([0, 0, 4.2]);
      const at3 = (o, d, t) => [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t];
      const normal = (p) => {
        const e = 0.0015;
        const [x, y, z] = p;
        return norm([field(x + e, y, z)[0] - field(x - e, y, z)[0], field(x, y + e, z)[0] - field(x, y - e, z)[0], field(x, y, z + e)[0] - field(x, y, z - e)[0]]);
      };
      const shadow = (o, d) => {
        let lit = 1;
        let t = 0.02;
        for (let i = 0; i < 40 && t < 3; i++) {
          const h = field(...at3(o, d, t))[0];
          lit = Math.min(lit, (7 * h) / t);
          if (lit < 0.002) return 0;
          t += Math.min(Math.max(h, 0.01), 0.2);
        }
        return Math.max(0, Math.min(1, lit));
      };
      const occlusion = (p, n) => {
        let covered = 0;
        let weight = 1;
        for (let i = 1; i <= 5; i++) {
          const h = 0.02 + (0.14 * i) / 5;
          covered += (h - field(...at3(p, n, h))[0]) * weight;
          weight *= 0.8;
        }
        return Math.max(0, Math.min(1, 1 - 3.4 * covered));
      };
      const tone = (v) => {
        const over = Math.max(v - 0.8, 0);
        return Math.round(255 * Math.pow(Math.min(v, 0.8) + 0.2 * (1 - Math.exp(-over / 0.2)), 1 / 2.2));
      };
      const lens = Math.tan(0.24);
      for (let py = 0; py < side; py++) {
        for (let px = 0; px < side; px++) {
          const u = ((px + 0.5) / side) * 2 - 1;
          const v = 1 - ((py + 0.5) / side) * 2;
          const d = into(norm([u * lens, (v - 0.04) * lens, -1]));
          // Only rays that pass near the mug
          const b = eye[0] * d[0] + eye[1] * d[1] + eye[2] * d[2];
          const c = eye[0] ** 2 + eye[1] ** 2 + eye[2] ** 2 - 1.05;
          if (b * b - c < 0) continue;
          let t = -b - Math.sqrt(b * b - c);
          let hit = -1;
          for (let i = 0; i < 90; i++) {
            const [h, which] = field(...at3(eye, d, t));
            if (h < 0.0008) {
              hit = which;
              break;
            }
            t += h;
            if (t > 6) break;
          }
          if (hit < 0) continue;
          const p = at3(eye, d, t);
          const n = normal(p);
          const look = LOOKS[hit];
          const view = [-d[0], -d[1], -d[2]];
          const nv = Math.max(0, n[0] * view[0] + n[1] * view[1] + n[2] * view[2]);
          const ao = enhanced ? occlusion(p, n) : 1;
          const upness = n[0] * up[0] + n[1] * up[1] + n[2] * up[2];
          const ambient = 0.45 + 0.55 * (upness * 0.5 + 0.5);
          const out = [0, 0, 0];
          for (let k = 0; k < 3; k++) out[k] = look.color[k] * sky[k] * ambient * ao;
          for (const [l, color] of toLights) {
            const nl = n[0] * l[0] + n[1] * l[1] + n[2] * l[2];
            if (nl <= 0) continue;
            const lit = enhanced ? shadow(at3(p, n, 0.004), l) : 1;
            const h = norm([l[0] + view[0], l[1] + view[1], l[2] + view[2]]);
            const spec = Math.pow(Math.max(0, n[0] * h[0] + n[1] * h[1] + n[2] * h[2]), look.power) * look.spec * (enhanced ? 0.4 + 0.6 * ao : 1);
            for (let k = 0; k < 3; k++) out[k] += color[k] * lit * (look.color[k] * nl + spec);
          }
          // A faint sheen of the surroundings toward the edges
          const sheen = Math.pow(1 - nv, 4) * 0.25 * ao;
          const i = (py * side + px) * 4;
          for (let k = 0; k < 3; k++) data[i + k] = tone(out[k] + sky[k] * sheen);
          data[i + 3] = 255;
        }
      }
      context.putImageData(image, at, 0);
    };
    const canvas = (frames) => Object.assign(document.createElement("canvas"), { width: MUG_SIDE * frames, height: MUG_SIDE });
    const art = { turn: canvas(MUG_TURN), sweep: canvas(MUG_SWEEP), enhanced: canvas(1), studio: canvas(1), sunset: canvas(1) };
    // The key light dragged over the top of the mug, from its left to its
    // right, as the handle goes in Lights mode
    const swept = (i) => {
      const turn = -1 + (2 * i) / (MUG_SWEEP - 1);
      return { lights: [[[Math.sin(turn) * 0.8, 0.62, 0.5], [1, 1, 1]]], sky: [0.38, 0.38, 0.38] };
    };
    const START = -1.75;
    const END = -0.5;
    const jobs = [
      ...Array.from({ length: MUG_TURN }, (_, i) => () => draw(art.turn, i * MUG_SIDE, MUG_SIDE, START + ((END - START) * i) / (MUG_TURN - 1), "default", false)),
      () => draw(art.enhanced, 0, MUG_SIDE, END, "default", true),
      ...Array.from({ length: MUG_SWEEP }, (_, i) => () => draw(art.sweep, i * MUG_SIDE, MUG_SIDE, END, swept(i), true)),
      () => draw(art.studio, 0, MUG_SIDE, END, "studio", true),
      () => draw(art.sunset, 0, MUG_SIDE, END, "sunset", true),
    ];
    const waiting = new Set();
    let started = false;
    // Each square frame fitted inside its place in `target`, in the
    // middle, so a wide thumbnail shows the mug as it is, not stretched
    const copy = (target) => {
      const source = art[target.dataset.model];
      const frames = source.width / MUG_SIDE;
      const context = target.getContext("2d");
      const [w, h] = [target.width / frames, target.height];
      const fit = Math.min(w, h);
      context.clearRect(0, 0, target.width, target.height);
      for (let i = 0; i < frames; i++) context.drawImage(source, i * MUG_SIDE, 0, MUG_SIDE, MUG_SIDE, i * w + (w - fit) / 2, (h - fit) / 2, fit, fit);
    };
    // A piece at a time, so the page carries on while it's drawn
    const next = () => {
      const job = jobs.shift();
      if (!job) return;
      job();
      for (const target of waiting) target.isConnected ? copy(target) : waiting.delete(target);
      setTimeout(next, 0);
    };
    return (target) => {
      const frames = { turn: MUG_TURN, sweep: MUG_SWEEP }[target.dataset.model] ?? 1;
      const [w, h] = target.dataset.size.split("x").map(Number);
      const sharp = Math.min(2, Math.max(1, devicePixelRatio || 1));
      Object.assign(target, { width: Math.round(w * sharp) * frames, height: Math.round(h * sharp) });
      waiting.add(target);
      copy(target);
      if (!started) {
        started = true;
        setTimeout(next, 0);
      }
    };
  })();

  const fxCanvas = (w, h) => Object.assign(document.createElement("canvas"), { width: w, height: h });
  const fxContext = (canvas) => canvas.getContext("2d", { willReadFrequently: true });
  const fxData = (canvas) => fxContext(canvas).getImageData(0, 0, canvas.width, canvas.height).data;
  const lum = (d, i) => (0.299 * d[i] + 0.587 * d[i + 1] + 0.114 * d[i + 2]) / 255;
  // Lightness of pixel `i`, stretched from the picture's darkest to its lightest
  const tones = (d) => {
    let [lo, hi] = [1, 0];
    for (let i = 0; i < d.length; i += 64) {
      const l = lum(d, i);
      [lo, hi] = [Math.min(lo, l), Math.max(hi, l)];
    }
    return (i) => Math.min(1, Math.max(0, (lum(d, i) - lo) / (hi - lo || 1)));
  };
  // Index of pixel x, y, kept inside the picture
  const fxAt = (w, h, x, y) => (Math.min(h - 1, Math.max(0, Math.round(y))) * w + Math.min(w - 1, Math.max(0, Math.round(x)))) * 4;
  // The same numbers every time
  const seeded = (seed) => () => ((seed = (seed * 16807) % 2147483647) - 1) / 2147483646;
  const mix = (a, b, t) => {
    const rgb = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
    const [x, y] = [rgb(a), rgb(b)];
    return `rgb(${x.map((v, i) => Math.round(v + (y[i] - v) * t)).join(",")})`;
  };
  // A new picture whose pixel x, y is the one `from(x, y)` gives in `src`,
  // or clear where it gives null
  const remap = (src, from) => {
    const { width: w, height: h } = src;
    const input = fxData(src);
    const out = fxCanvas(w, h);
    const c = fxContext(out);
    const image = c.createImageData(w, h);
    const d = image.data;
    for (let y = 0; y < h; y++)
      for (let x = 0; x < w; x++) {
        const at = from(x, y);
        if (!at) continue;
        const i = (y * w + x) * 4;
        const j = fxAt(w, h, at[0], at[1]);
        d[i] = input[j];
        d[i + 1] = input[j + 1];
        d[i + 2] = input[j + 2];
        d[i + 3] = input[j + 3];
      }
    c.putImageData(image, 0, 0);
    return out;
  };
  // `src` with each pixel changed by `change(d, i)`
  const recolor = (src, change) => {
    const out = fxCanvas(src.width, src.height);
    const c = fxContext(out);
    c.drawImage(src, 0, 0);
    const image = c.getImageData(0, 0, out.width, out.height);
    for (let i = 0; i < image.data.length; i += 4) change(image.data, i);
    c.putImageData(image, 0, 0);
    return out;
  };
  // `src`'s shape in `color`
  const silhouette = (src, color) => {
    const out = fxCanvas(src.width, src.height);
    const c = fxContext(out);
    c.drawImage(src, 0, 0);
    c.globalCompositeOperation = "source-in";
    c.fillStyle = color;
    c.fillRect(0, 0, out.width, out.height);
    return out;
  };
  const shape = (c, points) => {
    c.beginPath();
    points.forEach(([x, y], i) => (i ? c.lineTo(x, y) : c.moveTo(x, y)));
    c.closePath();
  };
  const starPoints = (cx, cy, outer, inner, n = 5) =>
    Array.from({ length: n * 2 }, (_, i) => {
      const a = -Math.PI / 2 + (i * Math.PI) / n;
      const r = i % 2 ? inner : outer;
      return [cx + Math.cos(a) * r, cy + Math.sin(a) * r];
    });
  const heartPath = (cx, cy, s) => {
    const path = new Path2D();
    path.moveTo(cx, cy + s * 0.9);
    path.bezierCurveTo(cx - s * 1.5, cy + s * 0.1, cx - s, cy - s, cx, cy - s * 0.4);
    path.bezierCurveTo(cx + s, cy - s, cx + s * 1.5, cy + s * 0.1, cx, cy + s * 0.9);
    return path;
  };
  const pawn = (c, cx, b, height, colors) => {
    const u = height / 10;
    c.beginPath();
    c.moveTo(cx - 3.2 * u, b);
    c.lineTo(cx + 3.2 * u, b);
    c.quadraticCurveTo(cx + 3.2 * u, b - 1.2 * u, cx + 2.2 * u, b - 1.4 * u);
    c.quadraticCurveTo(cx + 1.2 * u, b - 3 * u, cx + 1.1 * u, b - 5.6 * u);
    c.lineTo(cx + 2 * u, b - 6 * u);
    c.quadraticCurveTo(cx + 2 * u, b - 6.6 * u, cx + 1.2 * u, b - 6.8 * u);
    c.arc(cx, b - 8.2 * u, 1.8 * u, Math.PI * 0.3, Math.PI * 0.7, true);
    c.quadraticCurveTo(cx - 2 * u, b - 6.6 * u, cx - 2 * u, b - 6 * u);
    c.lineTo(cx - 1.1 * u, b - 5.6 * u);
    c.quadraticCurveTo(cx - 1.2 * u, b - 3 * u, cx - 2.2 * u, b - 1.4 * u);
    c.quadraticCurveTo(cx - 3.2 * u, b - 1.2 * u, cx - 3.2 * u, b);
    c.closePath();
    const g = c.createLinearGradient(cx - 3.2 * u, 0, cx + 3.2 * u, 0);
    colors.forEach((color, i) => g.addColorStop(i / (colors.length - 1), color));
    c.fillStyle = g;
    c.fill();
  };
  const word = (c, text, x, y, size, fill) => {
    c.font = `800 ${size}px Inter, -apple-system, "Segoe UI", sans-serif`;
    c.textAlign = "center";
    c.textBaseline = "middle";
    if (fill) {
      c.fillStyle = fill;
      c.fillText(text, x, y);
    }
  };
  const PINK = "#ff5fa8";
  const ORANGE = "#ff8a3d";
  const YELLOW = "#ffd23f";
  const BLUE = "#3d7bff";
  const GREEN = "#2fd08a";
  const PURPLE = "#8b5cff";
  const LIGHT_PAWN = ["#e3e9ff", "#8ea2f0", "#3a4796"];

  const FX_SOURCES = {
    photo(w, h) {
      const canvas = fxCanvas(w, h);
      paintLandscape(canvas, w, h, false);
      return canvas;
    },
    orb(w, h) {
      const canvas = fxCanvas(w, h);
      const c = fxContext(canvas);
      const [cx, cy, r] = [w / 2, h / 2, h * 0.36];
      const g = c.createRadialGradient(cx - r * 0.4, cy - r * 0.45, r * 0.05, cx, cy, r * 1.05);
      g.addColorStop(0, "#fff0f7");
      g.addColorStop(0.25, "#ff8cc6");
      g.addColorStop(0.65, "#9b3be6");
      g.addColorStop(1, "#2a0f5c");
      c.fillStyle = g;
      c.beginPath();
      c.arc(cx, cy, r, 0, Math.PI * 2);
      c.fill();
      return canvas;
    },
    ball(w, h) {
      const canvas = fxCanvas(w, h);
      const c = fxContext(canvas);
      const [cx, cy, r] = [w / 2, h / 2, h * 0.3];
      c.beginPath();
      c.arc(cx, cy, r, 0, Math.PI * 2);
      c.clip();
      ["#ff5a4f", "#ffffff", YELLOW, "#ffffff", "#3d9bff", "#ffffff"].forEach((color, i) => {
        c.beginPath();
        c.moveTo(cx, cy);
        c.arc(cx, cy, r * 1.1, (i * Math.PI) / 3 - 0.3, ((i + 1) * Math.PI) / 3 - 0.3);
        c.fillStyle = color;
        c.fill();
      });
      const g = c.createRadialGradient(cx - r * 0.4, cy - r * 0.4, r * 0.1, cx, cy, r);
      g.addColorStop(0, "rgba(255, 255, 255, .35)");
      g.addColorStop(0.6, "rgba(0, 0, 0, 0)");
      g.addColorStop(1, "rgba(0, 0, 0, .35)");
      c.fillStyle = g;
      c.fillRect(0, 0, w, h);
      return canvas;
    },
    heart(w, h) {
      const canvas = fxCanvas(w, h);
      const c = fxContext(canvas);
      const g = c.createLinearGradient(w * 0.3, h * 0.15, w * 0.7, h * 0.9);
      g.addColorStop(0, "#ffb36b");
      g.addColorStop(1, "#ff2f6d");
      c.fillStyle = g;
      c.fill(heartPath(w / 2, h * 0.52, h * 0.4));
      return canvas;
    },
    pawn(w, h) {
      const canvas = fxCanvas(w, h);
      pawn(fxContext(canvas), w * 0.64, h * 0.86, h * 0.66, LIGHT_PAWN);
      return canvas;
    },
    tallPawn(w, h) {
      const canvas = fxCanvas(w, h);
      pawn(fxContext(canvas), w / 2, h * 0.56, h * 0.5, LIGHT_PAWN);
      return canvas;
    },
    darkPawn(w, h) {
      const canvas = fxCanvas(w, h);
      pawn(fxContext(canvas), w / 2, h * 0.88, h * 0.72, ["#454b68", "#262a40", "#15172a"]);
      return canvas;
    },
  };

  // A wavy line across the layer, for the brushes: where it is `t` of the
  // way along, and the way it's heading
  const track = (w, h) => {
    const at = (t) => [w * (0.08 + 0.84 * t), h * (0.55 - Math.sin(t * Math.PI * 2) * 0.2)];
    const points = Array.from({ length: 301 }, (_, i) => at(i / 300));
    const lengths = [0];
    for (let i = 1; i < points.length; i++) lengths.push(lengths[i - 1] + Math.hypot(points[i][0] - points[i - 1][0], points[i][1] - points[i - 1][1]));
    const total = lengths.at(-1);
    const along = (d) => {
      const i = Math.max(1, Math.min(points.length - 1, lengths.findIndex((l) => l >= d)));
      const [a, b] = [points[i - 1], points[i]];
      return { x: b[0], y: b[1], angle: Math.atan2(b[1] - a[1], b[0] - a[0]) };
    };
    return { points, total, along };
  };
  const drawTrack = (c, w, h, k) => {
    c.strokeStyle = "rgba(127, 127, 127, .7)";
    c.lineWidth = 1.5 * k;
    c.beginPath();
    track(w, h).points.forEach(([x, y], i) => (i ? c.lineTo(x, y) : c.moveTo(x, y)));
    c.stroke();
  };

  const BAYER = [0, 32, 8, 40, 2, 34, 10, 42, 48, 16, 56, 24, 50, 18, 58, 26, 12, 44, 4, 36, 14, 46, 6, 38, 60, 28, 52, 20, 62, 30, 54, 22, 3, 35, 11, 43, 1, 33, 9, 41, 51, 19, 59, 27, 49, 17, 57, 25, 15, 47, 7, 39, 13, 45, 5, 37, 63, 31, 55, 23, 61, 29, 53, 21].map((n) => (n + 0.5) / 64);

  // Painters that remake a picture start from it at `v` 0
  const FX = {
    dither(src, v, w) {
      const k = w / 176;
      const p = Math.max(1, Math.round([0, 2, 4, 2.5][v] * k));
      const palette = v === 3 ? ["#0f380f", "#306230", "#8bac0f", "#c4d86a"] : ["#1d1b33", "#f2e6cf"];
      const [W, H, d] = [src.width, src.height, fxData(src)];
      const light = tones(d);
      const out = fxCanvas(W, H);
      const c = fxContext(out);
      const n = palette.length;
      for (let by = 0; by * p < H; by++)
        for (let bx = 0; bx * p < W; bx++) {
          const level = light(fxAt(W, H, bx * p + p / 2, by * p + p / 2)) * (n - 1);
          const f = Math.floor(level);
          c.fillStyle = palette[Math.min(n - 1, f + (level - f > BAYER[(bx & 7) + 8 * (by & 7)] ? 1 : 0))];
          c.fillRect(bx * p, by * p, p, p);
        }
      return out;
    },
    halftone(src, v, w) {
      const k = w / 176;
      const [W, H, d] = [src.width, src.height, fxData(src)];
      const out = fxCanvas(W, H);
      const c = fxContext(out);
      const light = tones(d);
      c.fillStyle = "#f4efe4";
      c.fillRect(0, 0, W, H);
      c.globalCompositeOperation = "multiply";
      const s = [0, 5, 8, 6][v] * k;
      const screens = v === 3 ? [[15, "#00aeef", 0], [75, "#ec008c", 1], [0, "#f5d400", 2]] : [[45, "#1c1c2b", -1]];
      const reach = Math.hypot(W, H) / 2 + s;
      for (const [degrees, color, channel] of screens) {
        const [cos, sin] = [Math.cos((degrees * Math.PI) / 180), Math.sin((degrees * Math.PI) / 180)];
        c.fillStyle = color;
        for (let u = -reach; u < reach; u += s)
          for (let t = -reach; t < reach; t += s) {
            const [x, y] = [W / 2 + u * cos - t * sin, H / 2 + u * sin + t * cos];
            if (x < -s || y < -s || x > W + s || y > H + s) continue;
            const i = fxAt(W, H, x, y);
            const ink = channel < 0 ? 1 - light(i) : 1 - d[i + channel] / 255;
            const r = s * 0.62 * Math.sqrt(ink);
            if (r < 0.3) continue;
            c.beginPath();
            c.arc(x, y, r, 0, Math.PI * 2);
            c.fill();
          }
      }
      return out;
    },
    modulate(src, v, w) {
      const k = w / 176;
      const [W, H, d] = [src.width, src.height, fxData(src)];
      const out = fxCanvas(W, H);
      const c = fxContext(out);
      c.fillStyle = "#efe9de";
      c.fillRect(0, 0, W, H);
      c.fillStyle = "#23233b";
      const s = 5 * k;
      const light = tones(d);
      const dark = (x, y) => 1 - light(fxAt(W, H, x, y));
      if (v === 3) {
        for (let r = s; r < Math.hypot(W, H) / 2; r += s)
          for (let a = 0; a < Math.PI * 2; a += 0.6 / r) {
            const [x, y] = [W / 2 + Math.cos(a) * r, H / 2 + Math.sin(a) * r];
            if (x < 0 || y < 0 || x >= W || y >= H) continue;
            const t = dark(x, y) * s * 0.9;
            c.fillRect(x - t / 2, y - t / 2, t, t);
          }
        return out;
      }
      for (let y0 = s / 2; y0 < H; y0 += s)
        for (let x = 0; x < W; x++) {
          const t = dark(x, y0);
          const y = v === 2 ? y0 + Math.sin(x / (3 * k)) * t * s * 0.8 : y0;
          c.fillRect(x, y - (t * s * 0.9) / 2, 1, t * s * 0.9);
        }
      return out;
    },
    chromatic(src, v, w) {
      const [W, H, d] = [src.width, src.height, fxData(src)];
      const out = fxCanvas(W, H);
      const c = fxContext(out);
      const image = c.createImageData(W, H);
      const o = image.data;
      const m = [0, 0.03, 0.06, 0.012][v];
      const shift = v === 3 ? (6 * w) / 176 : 0;
      const [cx, cy] = [W / 2, H / 2];
      for (let y = 0; y < H; y++)
        for (let x = 0; x < W; x++) {
          const i = (y * W + x) * 4;
          const r = fxAt(W, H, cx + (x - cx) * (1 - m) - shift, cy + (y - cy) * (1 - m));
          const b = fxAt(W, H, cx + (x - cx) * (1 + m) + shift, cy + (y - cy) * (1 + m));
          o[i] = d[r];
          o[i + 1] = d[i + 1];
          o[i + 2] = d[b + 2];
          o[i + 3] = Math.max(d[r + 3], d[i + 3], d[b + 3]);
        }
      c.putImageData(image, 0, 0);
      return out;
    },
    fisheye(src, v) {
      const [W, H] = [src.width, src.height];
      const [cx, cy, R] = [W / 2, H / 2, Math.hypot(W, H) / 2];
      const s = [0, 0.6, 1.1, -0.45][v];
      return remap(src, (x, y) => {
        const [nx, ny] = [(x - cx) / R, (y - cy) / R];
        const r = Math.hypot(nx, ny);
        if (!r || r >= 1) return [x, y];
        const f = r ** s;
        return [cx + nx * f * R, cy + ny * f * R];
      });
    },
    liquify(src, v, w) {
      const k = w / 176;
      const [W, H] = [src.width, src.height];
      const [cx, cy, R] = [W / 2, H / 2, Math.min(W, H) * 0.6];
      return remap(src, (x, y) => {
        const [dx, dy] = [x - cx, y - cy];
        const r = Math.hypot(dx, dy);
        if (!r || r >= R) return [x, y];
        const t = 1 - r / R;
        if (v === 3) {
          const to = r + Math.sin(r / (5 * k)) * 9 * k * t;
          return [cx + (dx / r) * to, cy + (dy / r) * to];
        }
        const a = [0, 2.2, 4.6][v] * t * t;
        return [cx + dx * Math.cos(a) - dy * Math.sin(a), cy + dx * Math.sin(a) + dy * Math.cos(a)];
      });
    },
    displace(src, v, w) {
      const k = w / 176;
      if (v === 3) {
        const cell = 22 * k;
        const hash = (a, b) => {
          const s = Math.sin(a * 127.1 + b * 311.7) * 43758.5453;
          return s - Math.floor(s) - 0.5;
        };
        return remap(src, (x, y) => {
          const [a, b] = [Math.floor(x / cell), Math.floor(y / cell)];
          return [x + hash(a, b) * 18 * k, y + hash(b + 7, a) * 18 * k];
        });
      }
      const amp = [0, 4, 9][v] * k;
      return remap(src, (x, y) => [x + Math.sin(y / (9 * k) + Math.sin(x / (23 * k)) * 2) * amp, y + Math.cos(x / (11 * k) + Math.cos(y / (17 * k)) * 2) * amp]);
    },
    motion(src, v, w) {
      const k = w / 176;
      const [W, H] = [src.width, src.height];
      const out = fxCanvas(W, H);
      const c = fxContext(out);
      const n = 28;
      c.globalCompositeOperation = "lighter";
      c.globalAlpha = 1 / n;
      for (let i = 0; i < n; i++) {
        const t = i / (n - 1) - 0.5;
        if (v === 3) {
          c.setTransform(1, 0, 0, 1, W / 2, H / 2);
          c.rotate(t * 1.1);
          c.drawImage(src, -W / 2, -H / 2);
        } else {
          c.setTransform(1, 0, 0, 1, 0, 0);
          c.drawImage(src, t * [0, 34, 76][v] * k, 0);
        }
      }
      return out;
    },
    glow(src, v, w) {
      const k = w / 176;
      const [threshold, radius, strength] = [[], [0.5, 8, 1.6], [0.42, 16, 2.6], [0.28, 12, 1.8]][v];
      const bright = recolor(src, (d, i) => {
        const m = Math.max(0, (lum(d, i) - threshold) / (1 - threshold));
        d[i] *= m;
        d[i + 1] *= m;
        d[i + 2] *= m;
      });
      const out = fxCanvas(src.width, src.height);
      const c = fxContext(out);
      c.drawImage(src, 0, 0);
      c.globalCompositeOperation = "lighter";
      c.filter = `blur(${radius * k}px)`;
      for (let left = strength; left > 0; left -= 1) {
        c.globalAlpha = Math.min(1, left);
        c.drawImage(bright, 0, 0);
      }
      return out;
    },
    shadow(src, v, w) {
      const k = w / 176;
      const [W, H] = [src.width, src.height];
      const out = fxCanvas(W, H);
      const c = fxContext(out);
      const shade = silhouette(src, "#000");
      const base = H * 0.86;
      c.save();
      if (v === 2) {
        const [lean, flat] = [1.1, 0.42];
        c.globalAlpha = 0.45;
        c.filter = `blur(${3 * k}px)`;
        c.setTransform(1, 0, lean, flat, -lean * base, base * (1 - flat));
        c.drawImage(shade, 0, 0);
      } else {
        c.globalAlpha = v === 3 ? 0.4 : 0.45;
        c.filter = `blur(${(v === 3 ? 12 : 5) * k}px)`;
        c.drawImage(shade, v === 3 ? 0 : 7 * k, (v === 3 ? 10 : 7) * k);
      }
      c.restore();
      c.drawImage(src, 0, 0);
      return out;
    },
    reflection(src, v, w) {
      const k = w / 176;
      const [W, H] = [src.width, src.height];
      const base = H * 0.56;
      let flip = fxCanvas(W, H);
      const f = fxContext(flip);
      f.translate(0, base * 2);
      f.scale(1, -1);
      f.drawImage(src, 0, 0);
      if (v === 3) {
        flip = remap(flip, (x, y) => [x + Math.sin(y / (2.2 * k)) * 2.5 * k * Math.max(0, (y - base) / (H - base)), y]);
        const t = fxContext(flip);
        t.globalCompositeOperation = "source-atop";
        t.fillStyle = "rgba(40, 120, 220, .3)";
        t.fillRect(0, 0, W, H);
      }
      const fade = fxContext(flip);
      fade.setTransform(1, 0, 0, 1, 0, 0);
      fade.globalCompositeOperation = "destination-in";
      const g = fade.createLinearGradient(0, base, 0, base + [0, 0.45, 0.95, 0.8][v] * (H - base));
      g.addColorStop(0, "rgba(0, 0, 0, .55)");
      g.addColorStop(1, "rgba(0, 0, 0, 0)");
      fade.fillStyle = g;
      fade.fillRect(0, 0, W, H);
      const out = fxCanvas(W, H);
      const c = fxContext(out);
      c.drawImage(flip, 0, 0);
      c.drawImage(src, 0, 0);
      return out;
    },
    rim(src, v, w) {
      const k = w / 176;
      const [W, H, d] = [src.width, src.height, fxData(src)];
      const width = [0, 3, 6, 3][v] * k;
      const [lx, ly] = v === 3 ? [0, -1] : [-0.8, -0.6];
      const color = v === 3 ? [255, 79, 216] : [255, 214, 160];
      const rim = fxCanvas(W, H);
      const r = fxContext(rim);
      const image = r.createImageData(W, H);
      const o = image.data;
      for (let y = 0; y < H; y++)
        for (let x = 0; x < W; x++) {
          const i = (y * W + x) * 4;
          if (!d[i + 3]) continue;
          const [sx, sy] = [Math.round(x + lx * width), Math.round(y + ly * width)];
          const behind = sx < 0 || sy < 0 || sx >= W || sy >= H ? 0 : d[(sy * W + sx) * 4 + 3] / 255;
          [o[i], o[i + 1], o[i + 2], o[i + 3]] = [...color, d[i + 3] * (1 - behind)];
        }
      r.putImageData(image, 0, 0);
      const out = fxCanvas(W, H);
      const c = fxContext(out);
      c.drawImage(src, 0, 0);
      c.globalCompositeOperation = "lighter";
      c.drawImage(rim, 0, 0);
      if (v === 3) {
        c.filter = `blur(${5 * k}px)`;
        c.drawImage(rim, 0, 0);
        c.drawImage(rim, 0, 0);
      }
      return out;
    },
    // As the effect makes it: the layer cut into facets around jittered
    // points with no gaps, each tilted its own way and lit as much as it
    // faces the light, darker where flakes meet. Disco's glints go on top
    glitter(src, v, w) {
      const k = w / 176;
      const [W, H, d] = [src.width, src.height, fxData(src)];
      const size = [0, 6, 11, 8][v] * k;
      const random = seeded(11);
      const [cols, rows] = [Math.ceil(W / size) + 1, Math.ceil(H / size) + 1];
      const light = [-0.45, -0.6, 0.66];
      const cells = Array.from({ length: cols * rows }, (_, i) => {
        const [cx, cy] = [i % cols, Math.floor(i / cols)];
        const [tx, ty] = [(random() - 0.5) * 1.6, (random() - 0.5) * 1.6];
        const len = Math.hypot(tx, ty, 1);
        const lit = Math.max(0, (tx * light[0] + ty * light[1] + light[2]) / len);
        return { x: (cx + random()) * size, y: (cy + random()) * size, lit, tint: (random() - 0.5) * 0.16 };
      });
      const out = fxCanvas(W, H);
      const c = fxContext(out);
      const image = c.createImageData(W, H);
      const o = image.data;
      for (let y = 0; y < H; y++)
        for (let x = 0; x < W; x++) {
          const i = (y * W + x) * 4;
          if (!d[i + 3]) continue;
          const [gx, gy] = [Math.floor(x / size), Math.floor(y / size)];
          let [best, first, second] = [null, Infinity, Infinity];
          for (let ny = gy - 1; ny <= gy + 1; ny++)
            for (let nx = gx - 1; nx <= gx + 1; nx++) {
              const cell = nx >= 0 && ny >= 0 && nx < cols && ny < rows ? cells[ny * cols + nx] : null;
              if (!cell) continue;
              const dist = Math.hypot(cell.x - x, cell.y - y);
              if (dist < first) [best, second, first] = [cell, first, dist];
              else if (dist < second) second = dist;
            }
          const edge = second - first < 1.1 * k ? 0.72 : 1;
          const shade = (0.4 + 1.25 * best.lit ** 2) * edge;
          const flash = Math.max(0, (best.lit - 0.9) * 8);
          for (let ch = 0; ch < 3; ch++) {
            const tinted = d[i + ch] * (1 + (ch === 0 ? best.tint : ch === 2 ? -best.tint : 0));
            o[i + ch] = Math.min(255, tinted * shade * (1 - flash) + 255 * flash);
          }
          o[i + 3] = d[i + 3];
        }
      c.putImageData(image, 0, 0);
      if (v === 3) {
        c.globalCompositeOperation = "lighter";
        c.fillStyle = "#fff";
        const bright = cells.filter((cell) => cell.lit > 0.92 && d[fxAt(W, H, cell.x, cell.y) + 3] > 128);
        for (const cell of bright.slice(0, 14)) {
          const r = 7 * k * (0.6 + random() * 0.6);
          c.beginPath();
          c.moveTo(cell.x, cell.y - r);
          c.quadraticCurveTo(cell.x, cell.y, cell.x + r, cell.y);
          c.quadraticCurveTo(cell.x, cell.y, cell.x, cell.y + r);
          c.quadraticCurveTo(cell.x, cell.y, cell.x - r, cell.y);
          c.quadraticCurveTo(cell.x, cell.y, cell.x, cell.y - r);
          c.fill();
        }
      }
      return out;
    },
    sticker(src, v, w) {
      const k = w / 176;
      const [W, H] = [src.width, src.height];
      const white = silhouette(src, "#fff");
      const border = fxCanvas(W, H);
      const b = fxContext(border);
      const size = [0, 5, 9, 6][v] * k;
      for (const r of [size, size / 2])
        for (let a = 0; a < Math.PI * 2; a += Math.PI / 12) b.drawImage(white, Math.cos(a) * r, Math.sin(a) * r);
      const out = fxCanvas(W, H);
      const c = fxContext(out);
      c.save();
      c.shadowColor = "rgba(0, 0, 0, .35)";
      c.shadowBlur = 8 * k;
      c.shadowOffsetY = 3 * k;
      c.drawImage(border, 0, 0);
      c.restore();
      c.drawImage(src, 0, 0);
      if (v === 3) {
        const holo = fxCanvas(W, H);
        const h = fxContext(holo);
        h.drawImage(border, 0, 0);
        h.globalCompositeOperation = "source-in";
        const g = h.createLinearGradient(0, 0, W, H);
        ["#ff7ad9", "#7afcff", "#fff27a", "#9d7aff", "#7affb0"].forEach((color, i) => g.addColorStop(i / 4, color));
        h.fillStyle = g;
        h.fillRect(0, 0, W, H);
        c.globalAlpha = 0.6;
        c.globalCompositeOperation = "overlay";
        c.drawImage(holo, 0, 0);
      }
      return out;
    },
    screen(src, v, w) {
      const k = w / 176;
      const [W, H, d] = [src.width, src.height, fxData(src)];
      const out = fxCanvas(W, H);
      const c = fxContext(out);
      c.fillStyle = "#08080c";
      c.fillRect(0, 0, W, H);
      const p = Math.max(3, Math.round([0, 3, 5, 3.5][v] * k));
      for (let y = 0; y < H; y += p)
        for (let x = 0; x < W; x += p) {
          const i = fxAt(W, H, x + p / 2, y + p / 2);
          const third = p / 3;
          c.fillStyle = `rgb(${d[i]},0,0)`;
          c.fillRect(x, y, third, p - 1);
          c.fillStyle = `rgb(0,${d[i + 1]},0)`;
          c.fillRect(x + third, y, third, p - 1);
          c.fillStyle = `rgb(0,0,${d[i + 2]})`;
          c.fillRect(x + third * 2, y, third, p - 1);
        }
      const lit = fxCanvas(W, H);
      fxContext(lit).drawImage(out, 0, 0);
      c.globalCompositeOperation = "lighter";
      c.filter = `blur(${1.6 * k}px)`;
      c.drawImage(lit, 0, 0);
      c.drawImage(lit, 0, 0);
      c.filter = "none";
      c.globalAlpha = 1;
      c.globalCompositeOperation = "source-over";
      const g = c.createRadialGradient(W / 2, H / 2, Math.min(W, H) * 0.3, W / 2, H / 2, Math.hypot(W, H) / 2);
      g.addColorStop(0, "rgba(0, 0, 0, 0)");
      g.addColorStop(1, "rgba(0, 0, 0, .4)");
      c.fillStyle = g;
      c.fillRect(0, 0, W, H);
      return out;
    },
    bitcrush(src, v, w) {
      const k = w / 176;
      const [W, H, d] = [src.width, src.height, fxData(src)];
      const p = Math.max(1, Math.round([0, 4, 7, 3][v] * k));
      const levels = [0, 6, 4, 5][v];
      const q = (n) => Math.round(((n / 255) * (levels - 1))) / (levels - 1) * 255;
      let out = fxCanvas(W, H);
      const c = fxContext(out);
      for (let y = 0; y < H; y += p)
        for (let x = 0; x < W; x += p) {
          const i = fxAt(W, H, x + p / 2, y + p / 2);
          c.fillStyle = `rgb(${q(d[i])},${q(d[i + 1])},${q(d[i + 2])})`;
          c.fillRect(x, y, p, p);
        }
      if (v === 3) {
        const copy = fxCanvas(W, H);
        fxContext(copy).drawImage(out, 0, 0);
        const random = seeded(3);
        for (let n = 0; n < 10; n++) {
          const [y, band, dx] = [random() * H, (2 + random() * 9) * k, (random() - 0.5) * 44 * k];
          c.drawImage(copy, 0, y, W, band, dx, y, W, band);
          c.globalCompositeOperation = "lighter";
          c.fillStyle = random() < 0.5 ? "rgba(255, 0, 90, .35)" : "rgba(0, 220, 255, .35)";
          c.fillRect(0, y, W, band / 2);
          c.globalCompositeOperation = "source-over";
        }
      }
      return out;
    },
    disintegrate(src, v, w) {
      const k = w / 176;
      const [W, H, d] = [src.width, src.height, fxData(src)];
      const out = fxCanvas(W, H);
      const c = fxContext(out);
      const random = seeded(9);
      const cell = [0, 9, 9, 4][v] * k;
      const t = [0, 0.22, 0.6, 0.5][v];
      const [fx, fy] = [W * 0.42, H * 0.56];
      for (let y = 0; y < H; y += cell)
        for (let x = 0; x < W; x += cell) {
          if (d[fxAt(W, H, x + cell / 2, y + cell / 2) + 3] < 20) continue;
          let [ox, oy, turn, alpha, scale] = [0, 0, 0, 1, 1];
          const r = random();
          if (v === 3) {
            // Snap: a ragged wipe from the left, each piece then drifting
            const go = Math.max(0, t * 1.7 - x / W - r * 0.25);
            [ox, oy, alpha, scale] = [go * 80 * k * (0.5 + r), -go * (14 + 30 * random()) * k, 1 - go * 1.3, 1 - Math.min(0.7, go * 0.6)];
            turn = go * (random() - 0.5) * 4;
          } else {
            const [dx, dy] = [x - fx, y - fy];
            const dist = Math.hypot(dx, dy) || 1;
            const push = Math.max(0, 1 - dist / (W * 0.8)) ** 0.7 * t * 55 * k * (0.7 + r * 0.6);
            [ox, oy] = [(dx / dist) * push, (dy / dist) * push + t * t * 18 * k];
            turn = (random() - 0.5) * push * 0.08;
          }
          if (alpha <= 0) continue;
          c.save();
          c.globalAlpha = alpha;
          c.translate(x + cell / 2 + ox, y + cell / 2 + oy);
          c.rotate(turn);
          c.scale(scale, scale);
          c.drawImage(src, x, y, cell, cell, -cell / 2, -cell / 2, cell, cell);
          c.restore();
        }
      return out;
    },
    polar(src, v) {
      const [W, H] = [src.width, src.height];
      const [cx, cy, R] = [W / 2, H / 2, Math.min(W, H) * 0.48];
      return remap(src, (x, y) => {
        const hole = v === 2 ? 0.4 : 0;
        const r = (Math.hypot(x - cx, y - cy) / R - hole) / (1 - hole);
        if (r > 1 || r < 0) return null;
        const a = Math.atan2(y - cy, x - cx);
        return [((a / (2 * Math.PI) + 1.25) % 1) * (W - 1), (v === 3 ? 1 - r : r) * (H - 1)];
      });
    },
    kaleidoscope(src, v) {
      const [W, H] = [src.width, src.height];
      const n = [0, 6, 12, 8][v];
      const segment = (Math.PI * 2) / n;
      const [zoom, spin] = v === 3 ? [1.25, 0.5] : [0.9, 0];
      return remap(src, (x, y) => {
        const [dx, dy] = [x - W / 2, y - H / 2];
        const r = Math.hypot(dx, dy) * zoom;
        const turned = Math.atan2(dy, dx) + spin + Math.PI * 4;
        let a = turned % segment;
        if (Math.floor(turned / segment) % 2) a = segment - a;
        return [W * 0.62 + Math.cos(a) * r, H * 0.6 + Math.sin(a) * r * 0.8];
      });
    },

    // Painters that draw a vector from scratch draw it as it was at `v` 0
    repeater(_, v, w, h) {
      const k = w / 176;
      const out = fxCanvas(w, h);
      const c = fxContext(out);
      const size = 26 * k;
      const card = (x, y, scale, turn, alpha, color) => {
        c.save();
        c.globalAlpha = alpha;
        c.translate(x, y);
        c.rotate(turn);
        c.fillStyle = color;
        c.beginPath();
        c.roundRect((-size * scale) / 2, (-size * scale) / 2, size * scale, size * scale, 6 * k * scale);
        c.fill();
        c.restore();
      };
      if (v === 0) {
        card(w * 0.24, h * 0.4, 1, 0, 1, PINK);
        return out;
      }
      const copies = [];
      if (v === 3) {
        for (let i = 0; i < 12; i++) {
          const a = -Math.PI / 2 + (i * Math.PI * 2) / 12;
          copies.push([w / 2 + Math.cos(a) * h * 0.34, h / 2 + Math.sin(a) * h * 0.34, 0.75, a, 1, mix(PINK, YELLOW, i / 11)]);
        }
      } else {
        const n = v === 1 ? 8 : 14;
        let [x, y, heading, scale] = [w * 0.24, h * 0.4, 0.35, 1];
        for (let i = 0; i < n; i++) {
          copies.push([x, y, scale, i * 0.14, 1 - (i / n) * 0.75, mix(PINK, YELLOW, i / (n - 1))]);
          x += Math.cos(heading) * 15 * k;
          y += Math.sin(heading) * 15 * k;
          heading -= v === 2 ? 0.32 : 0.06;
          scale *= v === 2 ? 0.95 : 0.97;
        }
      }
      for (const copy of copies.reverse()) card(...copy);
      return out;
    },
    warp(_, v, w, h) {
      const k = w / 176;
      const flat = fxCanvas(w, h);
      const f = fxContext(flat);
      const g = f.createLinearGradient(w * 0.15, 0, w * 0.85, 0);
      g.addColorStop(0, PINK);
      g.addColorStop(1, ORANGE);
      word(f, "Ligma", w / 2, h / 2, 50 * k, g);
      if (v === 0) return flat;
      const out = fxCanvas(w, h);
      const c = fxContext(out);
      for (let x = 0; x < w; x++) {
        const u = (x - w / 2) / (w / 2);
        let [dy, s] = [0, 1];
        if (v === 3) dy = Math.sin(u * Math.PI * 1.5) * 13 * k;
        else dy = -(1 - u * u) * (v === 1 ? 20 : 36) * k + (v === 1 ? 10 : 18) * k;
        c.drawImage(flat, x, 0, 1, h, x, dy + (h - h * s) / 2, 1.5, h * s);
      }
      return out;
    },
    scatter(_, v, w, h) {
      const k = w / 176;
      const out = fxCanvas(w, h);
      const c = fxContext(out);
      if (v === 0) {
        drawTrack(c, w, h, k);
        c.fillStyle = YELLOW;
        shape(c, starPoints(w * 0.88, h * 0.16, 8 * k, 3.6 * k));
        c.fill();
        return out;
      }
      const { total, along } = track(w, h);
      const random = seeded(4);
      const n = [0, 26, 60, 46][v];
      const colors = v === 3 ? [PINK, YELLOW, BLUE, GREEN, PURPLE] : [YELLOW, ORANGE, PINK];
      for (let i = 0; i < n; i++) {
        const { x, y, angle } = along(((i + random() * 0.7) / n) * total);
        const off = (random() - 0.5) * [0, 24, 34, 34][v] * k;
        const [px, py] = [x - Math.sin(angle) * off, y + Math.cos(angle) * off];
        const s = (3 + random() * 6) * k * (v === 2 ? 0.75 : 1);
        c.fillStyle = colors[Math.floor(random() * colors.length)];
        c.save();
        c.translate(px, py);
        c.rotate(random() * Math.PI);
        if (v === 3 && random() < 0.5) c.fillRect(-s / 2, -s / 4, s, s / 2);
        else if (v === 3) {
          c.beginPath();
          c.arc(0, 0, s / 2.4, 0, Math.PI * 2);
        } else shape(c, starPoints(0, 0, s, s * 0.45));
        c.fill();
        c.restore();
      }
      return out;
    },
    pattern(_, v, w, h) {
      const k = w / 176;
      const out = fxCanvas(w, h);
      const c = fxContext(out);
      const leaf = (x, y, angle, size, side) => {
        c.save();
        c.translate(x, y);
        c.rotate(angle + side * 0.7);
        c.beginPath();
        c.ellipse(size * 0.55, 0, size * 0.55, size * 0.22, 0, 0, Math.PI * 2);
        c.fill();
        c.restore();
      };
      if (v === 0) {
        drawTrack(c, w, h, k);
        c.fillStyle = GREEN;
        leaf(w * 0.8, h * 0.16, 0, 14 * k, 0);
        return out;
      }
      const { points, total, along } = track(w, h);
      c.strokeStyle = "#1f9e68";
      c.lineWidth = 1.6 * k;
      c.beginPath();
      points.forEach(([x, y], i) => (i ? c.lineTo(x, y) : c.moveTo(x, y)));
      c.stroke();
      const size = (v === 2 ? 10 : 16) * k;
      c.fillStyle = GREEN;
      for (let d = size / 2, i = 0; d < total; d += size * (v === 3 ? 1.6 : 0.75), i++) {
        const { x, y, angle } = along(d);
        leaf(x, y, angle, size, i % 2 ? 1 : -1);
      }
      return out;
    },
    extrude(_, v, w, h) {
      const k = w / 176;
      const out = fxCanvas(w, h);
      const c = fxContext(out);
      const front = starPoints(w * (v === 3 ? 0.56 : 0.44), h * (v === 3 ? 0.58 : 0.46), h * 0.36, h * 0.16);
      const [n, dx, dy] = [[0, 0, 0], [16, 0.9, 0.9], [32, 0.9, 0.9], [22, -0.9, -0.75]][v];
      const [top, bottom, sideNear, sideFar] = v === 3 ? ["#a9c2ff", "#5f86ff", "#2c4bb3", "#14235e"] : ["#ffd36b", ORANGE, "#b55a12", "#5a2606"];
      for (let i = n; i > 0; i--) {
        c.fillStyle = mix(sideNear, sideFar, i / n);
        shape(c, front.map(([x, y]) => [x + i * dx * k, y + i * dy * k]));
        c.fill();
      }
      const g = c.createLinearGradient(0, h * 0.1, 0, h * 0.82);
      g.addColorStop(0, top);
      g.addColorStop(1, bottom);
      c.fillStyle = g;
      shape(c, front);
      c.fill();
      return out;
    },
    longShadow(_, v, w, h) {
      const k = w / 176;
      const out = fxCanvas(w, h);
      const c = fxContext(out);
      const size = h * 0.84;
      const [x, y] = [(w - size) / 2, (h - size) / 2];
      c.beginPath();
      c.roundRect(x, y, size, size, 18 * k);
      c.fillStyle = BLUE;
      c.fill();
      c.clip();
      const star = starPoints(w / 2, h / 2, size * 0.3, size * 0.13);
      const length = [0, 40, 130, 130][v] * k;
      c.fillStyle = "#2453d6";
      for (let i = length; i > 0; i -= 1) {
        shape(c, star.map(([sx, sy]) => [v === 3 ? sx : sx + i, sy + i]));
        c.fill();
      }
      c.fillStyle = "#fff";
      shape(c, star);
      c.fill();
      return out;
    },
    outline(_, v, w, h) {
      const k = w / 176;
      const out = fxCanvas(w, h);
      const c = fxContext(out);
      word(c, "Ligma", w / 2, h / 2, 42 * k);
      const colors = v === 3 ? ["#ffb3d1", "#ffe39a", "#a9c5ff", "#a8f0cf"] : [PINK, YELLOW, GREEN, ORANGE, PURPLE, "#3ec8ff"];
      const [n, gap] = [[0, 0], [3, 4], [6, 3.4], [4, 4.4]][v];
      c.lineJoin = "round";
      for (let i = n; i > 0; i--) {
        c.lineWidth = i * gap * 2 * k;
        c.strokeStyle = colors[(i - 1) % colors.length];
        c.strokeText("Ligma", w / 2, h / 2);
      }
      c.fillStyle = BLUE;
      c.fillText("Ligma", w / 2, h / 2);
      return out;
    },
    blend(_, v, w, h) {
      const out = fxCanvas(w, h);
      const c = fxContext(out);
      const N = 60;
      const [R, inner] = [h * 0.2, h * 0.085];
      const circle = Array.from({ length: N }, (_, i) => R * 0.85);
      const star = Array.from({ length: N }, (_, i) => {
        const phase = (i / N) * 10 % 2;
        const f = phase < 1 ? phase : 2 - phase;
        return R + (inner - R) * f;
      });
      const n = [2, 5, 10, 44][v];
      for (let s = 0; s < n; s++) {
        const t = s / (n - 1);
        const [cx, cy] = [w * (0.2 + 0.6 * t), h / 2 - Math.sin(t * Math.PI) * (v === 3 ? 0 : h * 0.1)];
        c.fillStyle = mix(PINK, BLUE, t);
        shape(c, circle.map((r0, i) => {
          const a = -Math.PI / 2 + (i * Math.PI * 2) / N;
          const r = r0 + (star[i] - r0) * t;
          return [cx + Math.cos(a) * r, cy + Math.sin(a) * r];
        }));
        c.fill();
      }
      return out;
    },
    roughen(_, v, w, h) {
      const k = w / 176;
      const out = fxCanvas(w, h);
      const c = fxContext(out);
      const corners = starPoints(w / 2, h * 0.52, h * 0.4, h * 0.2);
      const random = seeded(21);
      const [parts, amp] = [[1, 0], [6, 3], [10, 7], [4, 3.5]][v];
      const points = [];
      corners.forEach(([x, y], i) => {
        const [nx, ny] = corners[(i + 1) % corners.length];
        for (let p = 0; p < parts; p++) {
          const t = p / parts;
          const jitter = p ? (random() - 0.5) * 2 * amp * k : 0;
          const [ex, ey] = [nx - x, ny - y];
          const len = Math.hypot(ex, ey);
          points.push([x + ex * t - (ey / len) * jitter, y + ey * t + (ex / len) * jitter]);
        }
      });
      if (v === 3) {
        c.fillStyle = "#ffd9a8";
        c.strokeStyle = "#ff5f7a";
        c.lineWidth = 1.6 * k;
        c.lineJoin = "round";
        for (const pass of [0, 1]) {
          c.beginPath();
          points.forEach(([x, y], i) => {
            const [nx, ny] = points[(i + 1) % points.length];
            const wobble = (random() - 0.5) * 3 * k;
            if (!i) c.moveTo(x, y);
            c.quadraticCurveTo(x + wobble, y - wobble, (x + nx) / 2, (y + ny) / 2);
          });
          c.closePath();
          if (!pass) c.fill();
          c.stroke();
        }
        return out;
      }
      c.fillStyle = YELLOW;
      shape(c, points);
      c.fill();
      return out;
    },
    pucker(_, v, w, h) {
      const out = fxCanvas(w, h);
      const c = fxContext(out);
      const [cx, cy, R, n] = [w / 2, h / 2, h * 0.38, 6];
      const f = [1, 0.35, -0.05, 1.75][v];
      const corner = (i) => {
        const a = -Math.PI / 2 + (i * Math.PI * 2) / n;
        return [cx + Math.cos(a) * R, cy + Math.sin(a) * R];
      };
      c.beginPath();
      c.moveTo(...corner(0));
      for (let i = 0; i < n; i++) {
        const [a, b] = [corner(i), corner(i + 1)];
        const [mx, my] = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
        c.quadraticCurveTo(cx + (mx - cx) * f, cy + (my - cy) * f, ...b);
      }
      c.closePath();
      const g = c.createLinearGradient(0, cy - R, 0, cy + R);
      g.addColorStop(0, "#b49bff");
      g.addColorStop(1, PURPLE);
      c.fillStyle = g;
      c.fill();
      return out;
    },
    round(_, v, w, h) {
      const k = w / 176;
      const out = fxCanvas(w, h);
      const c = fxContext(out);
      const points = starPoints(w / 2, h * 0.53, h * 0.42, h * 0.2);
      const r = [0, 5, 11, 22][v] * k;
      const last = points.at(-1);
      const edge = Math.hypot(points[1][0] - points[0][0], points[1][1] - points[0][1]);
      c.beginPath();
      c.moveTo((last[0] + points[0][0]) / 2, (last[1] + points[0][1]) / 2);
      points.forEach((p, i) => {
        const [prev, next] = [points.at(i - 1), points[(i + 1) % points.length]];
        const a = Math.atan2(prev[1] - p[1], prev[0] - p[0]) - Math.atan2(next[1] - p[1], next[0] - p[0]);
        const half = Math.abs(Math.atan2(Math.sin(a), Math.cos(a))) / 2;
        const most = Math.tan(half) * edge * 0.5;
        if (r) c.arcTo(p[0], p[1], next[0], next[1], Math.min(r, most));
        else c.lineTo(p[0], p[1]);
      });
      c.closePath();
      c.fillStyle = GREEN;
      c.fill();
      return out;
    },
    envelope(_, v, w, h) {
      const k = w / 176;
      const flat = fxCanvas(w, h);
      const f = fxContext(flat);
      word(f, "Ligma", w / 2, h / 2, 44 * k, ORANGE);
      const [left, right, top, bottom] = [w * 0.1, w * 0.9, h * 0.3, h * 0.7];
      f.strokeStyle = "rgba(13, 153, 255, .8)";
      f.lineWidth = 1 * k;
      for (let i = 0; i <= 4; i++) {
        const x = left + ((right - left) * i) / 4;
        f.beginPath();
        f.moveTo(x, top);
        f.lineTo(x, bottom);
        f.stroke();
      }
      for (let i = 0; i <= 2; i++) {
        const y = top + ((bottom - top) * i) / 2;
        f.beginPath();
        f.moveTo(left, y);
        f.lineTo(right, y);
        f.stroke();
      }
      if (v === 0) return flat;
      const [cx, cy] = [w / 2, h / 2];
      return remap(flat, (x, y) => {
        const u = Math.min(1, Math.abs(x - cx) / (w * 0.42));
        if (v === 3) return [x, y + Math.sin(((x - cx) / (w * 0.42)) * Math.PI) * 14 * k];
        const grow = [0, 0.55, 0.95][v] * (1 - u * u);
        return [x, cy + (y - cy) / (1 + grow)];
      });
    },
    shapeFill(_, v, w, h) {
      const k = w / 176;
      const out = fxCanvas(w, h);
      const c = fxContext(out);
      const heart = heartPath(w / 2, h * 0.52, h * 0.4);
      c.fillStyle = "rgba(127, 127, 127, .16)";
      c.fill(heart);
      if (v === 0) {
        c.strokeStyle = "rgba(127, 127, 127, .7)";
        c.lineWidth = 1.2 * k;
        c.stroke(heart);
        c.fillStyle = YELLOW;
        shape(c, starPoints(w * 0.88, h * 0.18, 8 * k, 3.6 * k));
        c.fill();
        return out;
      }
      const random = seeded(5);
      const [small, large, tries] = [[], [3, 9, 1800], [2, 5.5, 3200], [3, 9, 1800]][v];
      const colors = [PINK, ORANGE, YELLOW];
      const placed = [];
      const inside = (x, y) => c.isPointInPath(heart, x, y);
      for (let t = 0; t < tries; t++) {
        const r = (large - (large - small) * (t / tries)) * k;
        const [x, y] = [w * 0.1 + random() * w * 0.8, h * 0.05 + random() * h * 0.9];
        if (!inside(x, y) || (v !== 3 && (!inside(x - r, y) || !inside(x + r, y) || !inside(x, y - r) || !inside(x, y + r)))) continue;
        if (placed.some(([px, py, pr]) => Math.hypot(px - x, py - y) < pr + r + 0.8 * k)) continue;
        placed.push([x, y, r]);
      }
      for (const [x, y, r] of placed) {
        c.fillStyle = colors[Math.floor(random() * colors.length)];
        c.beginPath();
        c.arc(x, y, r, 0, Math.PI * 2);
        c.fill();
      }
      return out;
    },
  };

  // Paints `canvas[data-fx]` at its `data-size`, sharper than the screen
  const paintEffect = (canvas) => {
    const [lw, lh] = canvas.dataset.size.split("x").map(Number);
    const sharp = Math.min(3, Math.max(2, Math.ceil(devicePixelRatio || 1)));
    const [w, h] = [lw * sharp, lh * sharp];
    let picture = canvas.dataset.src ? FX_SOURCES[canvas.dataset.src](w, h) : null;
    for (const step of canvas.dataset.fx.split(">")) {
      const [name, v] = step.split(":");
      if (!(picture && Number(v) === 0)) picture = FX[name](picture, Number(v), w, h);
    }
    canvas.width = w;
    canvas.height = h;
    canvas.getContext("2d").drawImage(picture, 0, 0);
  };

  // Figma Design's toolbar at its real size: Move, Frame, Rectangle, Pen,
  // Text and Code, each with its menu, then Comment, Actions and Ligma's
  // Effects, and the Draw and Design switch. 549 wide, so scenes crop it
  const tool = (body, cls = "") => `<span class="ft${cls}">${svg(body, 24, ' stroke-width="1"')}</span>`;
  const more = `<span class="fm">${svg('<path d="m5.5 7 2.5 2.5L10.5 7"/>', 16, ' stroke-width="1"')}</span>`;
  const FIGMA_TOOLBAR = `<div class="ftb">
    ${tool('<path d="M4 3.2 12.2 6.6 8.6 8 7.1 11.6z"/>', " on")}${more}
    ${tool('<path d="M5.5 3v10M10.5 3v10M3 5.5h10M3 10.5h10"/>')}${more}
    ${tool('<rect x="3.5" y="3.5" width="9" height="9" rx=".5"/>')}${more}
    ${tool('<path d="M4.2 4.6 10 3.2l2.8 5.6-4.4 4.4-5.6-2.8z"/><circle cx="8" cy="8" r="1.2"/><path d="M4.2 4.6 7.2 7.2"/>')}${more}
    ${tool('<path d="M3.5 4h9M8 4v8.5M6.5 12.5h3"/>')}${more}
    ${tool('<path d="M6 3.5c-1.4 0-1.6.8-1.6 2v1.1c0 .9-.6 1.4-1.4 1.4.8 0 1.4.5 1.4 1.4v1.1c0 1.2.2 2 1.6 2M10 3.5c1.4 0 1.6.8 1.6 2v1.1c0 .9.6 1.4 1.4 1.4-.8 0-1.4.5-1.4 1.4v1.1c0 1.2-.2 2-1.6 2"/>')}${more}
    ${tool('<path d="M3 12.8V8a5 5 0 1 1 5 5H3.2z"/>')}
    ${tool('<circle cx="5.2" cy="5.2" r="1.7"/><circle cx="10.8" cy="5.2" r="1.7"/><rect x="3.5" y="9.1" width="3.4" height="3.4" rx=".6"/><path d="M10.8 9v4M8.8 11h4"/>', " gap")}
    <span class="ft fx">${svg('<path d="M6.7 4.3c.37 2.6 1.07 3.3 3.67 3.67-2.6.37-3.3 1.07-3.67 3.67-.37-2.6-1.07-3.3-3.67-3.67 2.6-.37 3.3-1.07 3.67-3.67Z"/><path d="M11.3 3c.16 1.07.6 1.5 1.67 1.67-1.07.16-1.5.6-1.67 1.67-.16-1.07-.6-1.5-1.67-1.67 1.07-.16 1.5-.6 1.67-1.67Z"/>', 24, ' stroke-width="1"')}</span>
    <span class="fdiv"></span>
    <span class="fseg"><span class="fs">${svg('<path d="M3 11.5c1.6-3.4 3.4-5.6 4.4-4.8 1 .8-2.8 4.6-1.4 5 1.4.4 3.6-4.6 4.8-3.8 1 .6-1.6 3.4-.2 3.6.8.1 1.8-.8 2.4-1.6"/>', 24, ' stroke-width="1"')}</span><span class="fs on">${svg('<path d="M3 3h10M3 3v10M6 3v2M9 3v2M3 6h2M3 9h2"/><path d="m8.5 8.5 4.5 1.6-2 .8-.8 2z"/>', 24, ' stroke-width="1"')}</span></span>
  </div>`;
  const TOOLBAR_STYLE = `
    .demo-scene .ftb { display: flex; align-items: center; height: 48px; padding: 0 8px; border-radius: 13px; background: var(--bg); box-shadow: 0 3px 8px rgb(0 0 0 / .35), 0 0 0 .5px rgba(127, 127, 127, .3); }
    .demo-scene .ftb .ft { display: grid; place-items: center; width: 32px; height: 32px; border-radius: 5px; transition: background-color 120ms; }
    .demo-scene .ftb .ft.on { background: var(--brand); color: #fff; }
    .demo-scene .ftb .ft.gap { margin-left: 8px; }
    .demo-scene .ftb .ft.fx { margin-left: 8px; }
    .demo-scene .ftb .fm { display: grid; place-items: center; width: 16px; height: 32px; margin: 0 8px 0 1px; color: var(--text-secondary); }
    .demo-scene .ftb .fdiv { align-self: stretch; width: 1px; margin: 0 8px 0 5px; background: var(--border); }
    .demo-scene .ftb .fseg { display: flex; gap: 2px; padding: 2px; border-radius: 7px; background: var(--bg-secondary); }
    .demo-scene .ftb .fs { display: grid; place-items: center; width: 30px; height: 28px; border-radius: 5px; color: var(--text-secondary); }
    .demo-scene .ftb .fs.on { background: var(--bg); color: var(--brand); box-shadow: 0 0 0 .5px rgba(127, 127, 127, .3); }
    .demo-scene.at-2 .ftb .ft.fx { background: var(--bg-secondary); }`;

  // Two sparkles, as the toolbar's Effects button draws them
  const SPARKLES = svg('<path d="M6.7 4.3c.37 2.6 1.07 3.3 3.67 3.67-2.6.37-3.3 1.07-3.67 3.67-.37-2.6-1.07-3.3-3.67-3.67 2.6-.37 3.3-1.07 3.67-3.67Z"/><path d="M11.3 3c.16 1.07.6 1.5 1.67 1.67-1.07.16-1.5.6-1.67 1.67-.16-1.07-.6-1.5-1.67-1.67 1.07-.16 1.5-.6 1.67-1.67Z"/>');
  const EYE = svg('<path d="M2 8s2.2-4 6-4 6 4 6 4-2.2 4-6 4-6-4-6-4z"/><circle cx="8" cy="8" r="1.8"/>');
  const EYE_SHUT = svg('<path d="M2.5 6.5S4.5 10 8 10s5.5-3.5 5.5-3.5M4.6 8.9l-1 1.4M8 10v1.7M11.4 8.9l1 1.4"/>');
  const MINUS = svg('<path d="M4 8h8"/>');

  // An effect's panel beside the layer it's on, opened: the slider is
  // dragged, then a preset picked. `slider` is its label, where the thumb
  // sits as it opens, after dragging and with the preset, in percent, and
  // the values shown then
  const effectDemo = ({ name, fx, src, layer, says, slider, other, presets, preset, chipsLabel = "Presets", floor }) => {
    const [label, [a, b, c], [ta, tb, tc]] = slider;
    const thumb = (p) => [320 + (90 * p) / 100, 135];
    let x = 252;
    const chips = presets.map((chip) => {
      const width = Math.round(chip.length * 5.8 + 22);
      const html = `<span class="fxchip" style="width:${width}px">${chip}</span>`;
      const center = x + width / 2;
      x += width + 6;
      return { html, center };
    });
    const stage = (v) => `<canvas class="s${v}" data-size="176x132" data-fx="${fx}:${v}"${src ? ` data-src="${src}"` : ""}></canvas>`;
    const row = (cls, text, style, values) =>
      `<div class="fxrow ${cls}" style="${style}"><span class="lab">${text}</span><span class="track"><i class="fill"></i><i class="thumb"></i></span><span class="val">${values}</span></div>`;
    return {
      title: name,
      steps: [
        { caption: says[0], ms: 1000, at: [196, 232] },
        { caption: says[0], ms: 1500 },
        { caption: says[1], ms: 650, at: thumb(a), move: 550 },
        { caption: says[1], ms: 1500, at: thumb(b), move: 1000 },
        { caption: says[2], ms: 650, at: [chips[preset].center, 96], move: 550 },
        { caption: says[2], ms: 2200, click: true },
      ],
      html: `
        <div class="win fxwin"></div>
        <span class="fl fxname">${layer}</span>
        <div class="fxl${floor ? " floor" : ""}">${[0, 1, 2, 3].map(stage).join("")}<i class="sel"><b></b><b></b><b></b><b></b></i></div>
        <div class="fxp">
          <div class="fxt"><span>${name}</span>${ICON.close}</div>
          <div class="fxsec"><div class="fxcap">${chipsLabel}</div><div class="fxchips">${chips.map((chip) => chip.html).join("")}</div></div>
          <div class="fxsec">
            ${row("r1", label, `--a:${a};--b:${b};--c:${c}`, `<em class="va">${ta}</em><em class="vb">${tb}</em><em class="vc">${tc}</em>`)}
            ${row("", other[0], `--a:${other[1]}`, `<em>${other[2]}</em>`)}
          </div>
          <div class="fxfoot"><span class="btn">Cancel</span><span class="btn primary">Apply</span></div>
        </div>`,
      css: `.at-4 .fxchip:nth-child(${preset + 1}) { background: var(--bg-secondary); }`,
    };
  };

  const FX_STYLE = `
    .demo-scene .fxwin { left: 12px; top: 12px; width: 456px; height: 243px; background: var(--d-canvas); }
    .demo-scene .fxname { left: 36px; top: 46px; }
    .demo-scene .fxl { position: absolute; left: 36px; top: 64px; width: 176px; height: 132px; }
    .demo-scene .fxl.floor { background: #ece8f2; }
    .demo-scene .fxl canvas { position: absolute; inset: 0; width: 100%; height: 100%; opacity: 0; transition: opacity 500ms var(--demo-ease); }
    .demo-scene .fxl .s0 { opacity: 1; }
    .demo-scene.at-1 .fxl .s0 { opacity: 0; }
    .demo-scene.at-1 .fxl .s1 { opacity: 1; }
    .demo-scene.at-3 .fxl .s1 { opacity: 0; transition-duration: 900ms; }
    .demo-scene.at-3 .fxl .s2 { opacity: 1; transition-duration: 900ms; }
    .demo-scene.at-5 .fxl .s2 { opacity: 0; }
    .demo-scene.at-5 .fxl .s3 { opacity: 1; }
    .demo-scene .fxp { position: absolute; left: 240px; top: 22px; width: 220px; overflow: hidden; border-radius: 13px; background: var(--bg); box-shadow: var(--d-shadow), 0 0 0 .5px rgba(127, 127, 127, .3); opacity: 0; transform: translateY(6px); transition: opacity 200ms var(--demo-ease), transform 320ms var(--demo-ease); }
    .demo-scene.at-1 .fxp { opacity: 1; transform: none; }
    .demo-scene .fxt { display: flex; align-items: center; justify-content: space-between; height: 36px; padding: 0 10px 0 12px; font-weight: 600; }
    .demo-scene .fxt svg { color: var(--text-secondary); }
    .demo-scene .fxsec { padding: 8px 12px; border-top: 1px solid var(--border); }
    .demo-scene .fxsec:has(.fxrow) { padding: 6px 12px; }
    .demo-scene .fxcap { height: 18px; color: var(--text-secondary); }
    .demo-scene .fxchips { display: flex; gap: 6px; height: 22px; }
    .demo-scene .fxchip { display: grid; flex: none; place-items: center; height: 22px; border: 1px solid var(--border); border-radius: 11px; white-space: nowrap; transition: background-color 120ms; }
    .demo-scene .fxrow { --p: var(--a); display: grid; grid-template-columns: 60px 1fr 30px; column-gap: 8px; align-items: center; height: 26px; }
    .demo-scene .fxrow .lab { overflow: hidden; color: var(--text-secondary); white-space: nowrap; text-overflow: ellipsis; }
    .demo-scene .fxrow .track { position: relative; height: 12px; background: linear-gradient(var(--border), var(--border)) 0 50% / 100% 2px no-repeat; }
    .demo-scene .fxrow .fill { position: absolute; left: 0; top: 5px; width: calc(var(--p) * 1%); height: 2px; background: var(--brand); transition: width 300ms var(--demo-ease); }
    .demo-scene .fxrow .thumb { position: absolute; top: 0; left: calc(var(--p) * 1% - 6px); width: 12px; height: 12px; border-radius: 50%; background: #fff; box-shadow: 0 0 0 1px rgb(0 0 0 / .2), 0 1px 3px rgb(0 0 0 / .3); transition: left 300ms var(--demo-ease); }
    .demo-scene.at-3 .fxrow.r1 { --p: var(--b); }
    .demo-scene.at-3 .fxrow.r1 :is(.fill, .thumb) { transition-duration: 1000ms; }
    .demo-scene.at-5 .fxrow.r1 { --p: var(--c); }
    .demo-scene.at-5 .fxrow.r1 :is(.fill, .thumb) { transition-duration: 300ms; }
    .demo-scene .fxrow .val { text-align: right; font-variant-numeric: tabular-nums; }
    .demo-scene .fxrow .val em { font-style: normal; }
    .demo-scene .fxrow .vb, .demo-scene .fxrow .vc { display: none; }
    .demo-scene.at-3 .fxrow .va { display: none; }
    .demo-scene.at-3 .fxrow .vb { display: inline; }
    .demo-scene.at-5 .fxrow .vb { display: none; }
    .demo-scene.at-5 .fxrow .vc { display: inline; }
    .demo-scene .fxfoot { display: flex; justify-content: flex-end; gap: 6px; padding: 8px 12px; border-top: 1px solid var(--border); }
    .demo-scene .fxfoot .btn { height: 24px; padding: 0 10px; border: 1px solid var(--border); border-radius: 5px; line-height: 22px; }
    .demo-scene .fxfoot .primary { border-color: transparent; background: var(--brand); color: #fff; }`;

  // Each effect's demo: what it says at each stage, its slider, another
  // row left as it is, and its presets (the effect's own), one picked
  const EFFECTS = {
    repeater: { name: "Repeater", fx: "repeater", layer: "Card", says: ["Repeats a layer along a trail", "More copies, turning as they go", "Ring puts them around a circle"], slider: ["Copies", [20, 55, 40], ["8", "14", "12"]], other: ["Size", 60, "97%"], presets: ["Trail", "Spiral", "Ring"], preset: 2 },
    disintegrate: { name: "Disintegrate", fx: "disintegrate", src: "orb", layer: "Orb", says: ["Breaks a layer into pieces and throws them", "Time throws them further", "Snap, the Thanos snap"], slider: ["Time", [22, 60, 50], ["0.22", "0.60", "0.50"]], other: ["Pieces", 45, "320"], presets: ["Dissolve", "Snap", "Explode"], preset: 1 },
    bitcrush: { name: "Bitcrush", fx: "bitcrush", src: "photo", layer: "Photo", says: ["Pixelates and posterizes a layer", "Bigger pixels, fewer colors", "Glitch tears it into bands"], slider: ["Pixel size", [20, 45, 15], ["4", "7", "3"]], other: ["Bit depth", 50, "5"], presets: ["Classic", "Game Boy", "Glitch"], preset: 2 },
    dither: { name: "Dither", fx: "dither", src: "photo", layer: "Photo", says: ["Dithers a picture in a palette", "Larger pixels", "Handheld's four greens"], slider: ["Pixel size", [15, 45, 25], ["2", "4", "3"]], other: ["Contrast", 50, "0"], presets: ["Classic", "Bayer", "Handheld"], preset: 2 },
    halftone: { name: "Halftone", fx: "halftone", src: "photo", layer: "Photo", says: ["Prints a picture as dots", "Larger dots", "Pop prints it in three inks"], slider: ["Dot size", [30, 60, 40], ["5", "8", "6"]], other: ["Angle", 25, "45°"], presets: ["Dots", "Newspaper", "Pop"], preset: 2 },
    modulate: { name: "Modulate", fx: "modulate", src: "photo", layer: "Photo", says: ["Draws a picture in lines, thicker where it's dark", "Waves bend the lines", "Or in rings"], slider: ["Wave", [0, 60, 0], ["0", "60", "0"]], other: ["Spacing", 35, "5"], presets: ["Lines", "Waves", "Rings"], preset: 2 },
    chromatic: { name: "Chromatic Aberration", fx: "chromatic", src: "photo", layer: "Photo", says: ["Splits a picture's colors as a lens does", "Stronger toward the edges", "Shift moves them sideways"], slider: ["Amount", [30, 60, 15], ["3", "6", "1"]], other: ["Falloff", 50, "50%"], presets: ["Lens", "Strong", "Shift"], preset: 2 },
    fisheye: { name: "Fisheye", fx: "fisheye", src: "photo", layer: "Photo", says: ["Bulges a picture as a fisheye lens does", "Bulges further", "Pinch squeezes it in"], slider: ["Strength", [60, 85, 25], ["60%", "110%", "−45%"]], other: ["Radius", 100, "100%"], presets: ["Fisheye", "Bulge", "Pinch"], preset: 2 },
    liquify: { name: "Liquify", fx: "liquify", src: "photo", layer: "Photo", says: ["Twirls, pinches or ripples a picture", "Twirls further", "Pond sends out rings. Or paint it with brushes"], slider: ["Angle", [35, 75, 0], ["120°", "260°", "0°"]], other: ["Radius", 60, "60%"], presets: ["Twirl", "Whirlpool", "Pond"], preset: 2 },
    displace: { name: "Displace", fx: "displace", src: "photo", layer: "Photo", says: ["Pushes a picture's pixels around with noise", "Pushes further", "Glass blocks moves it cell by cell"], slider: ["Strength", [30, 65, 50], ["4", "9", "7"]], other: ["Scale", 40, "40"], presets: ["Wobble", "Glass blocks"], preset: 1 },
    motion: { name: "Motion Blur", fx: "motion", src: "ball", layer: "Ball", says: ["Smears a layer along a line", "Smears it further", "Spin turns it around its middle"], slider: ["Distance", [25, 60, 40], ["30", "70", "45°"]], other: ["Angle", 0, "0°"], presets: ["Pan", "Zoom burst", "Spin"], preset: 2 },
    glow: { name: "Glow", fx: "glow", src: "photo", layer: "Photo", says: ["Makes a picture's bright parts glow", "Glows wider and brighter", "Dreamy glows more of it"], slider: ["Radius", [25, 60, 40], ["6", "14", "10"]], other: ["Threshold", 60, "60%"], presets: ["Bloom", "Neon", "Dreamy"], preset: 2 },
    shadow: { name: "Shadow", fx: "shadow", src: "pawn", floor: true, layer: "Pawn", says: ["Casts a shadow from a cutout's own shape", "A lower light lays it on the floor", "Studio spreads it out softly"], slider: ["Light height", [80, 25, 90], ["70°", "20°", "80°"]], other: ["Opacity", 45, "45%"], presets: ["Drop", "Floor", "Studio"], preset: 2 },
    reflection: { name: "Reflection", fx: "reflection", src: "tallPawn", floor: true, layer: "Pawn", says: ["Reflects a cutout in the floor", "A longer reflection", "Lake ripples it"], slider: ["Length", [45, 95, 80], ["45%", "95%", "80%"]], other: ["Opacity", 55, "55%"], presets: ["Glossy", "Mirror", "Lake"], preset: 2 },
    rim: { name: "Rim Light", fx: "rim", src: "darkPawn", layer: "Pawn", says: ["Lights a cutout's edges from behind", "A wider rim", "Neon, a bright pink rim that glows"], slider: ["Width", [30, 60, 30], ["3", "6", "3"]], other: ["Shade", 30, "30%"], presets: ["Golden hour", "Neon"], preset: 1 },
    glitter: { name: "Glitter", fx: "glitter", src: "heart", layer: "Heart", says: ["Turns a layer into glitter, flake by flake", "Larger flakes", "Disco adds glints on top"], slider: ["Size", [30, 55, 40], ["6", "11", "8"]], other: ["Depth", 55, "55%"], presets: ["Glitter", "Chunky", "Disco"], preset: 2 },
    sticker: { name: "Sticker", fx: "sticker", src: "heart", layer: "Heart", says: ["Makes a layer a die-cut sticker", "A thicker border", "Hologram, as a foil sticker"], slider: ["Border", [35, 65, 45], ["5", "9", "6"]], other: ["Shadow", 40, "40%"], presets: ["Die cut", "Hologram"], preset: 1 },
    screen: { name: "Screen", fx: "screen", src: "photo", layer: "Photo", says: ["Films a picture off a monitor", "Closer, so its pixels show", "Head on films it square"], slider: ["Distance", [70, 35, 60], ["100%", "60%", "85%"]], other: ["Focus", 70, "70%"], presets: ["Angled", "Close up", "Head on"], preset: 2 },
    shapeFill: { name: "Shape Fill", fx: "shapeFill", layer: "Heart", says: ["Packs a shape with copies of other layers", "Smaller copies, packed tighter", "Loose lets them cross the edge"], slider: ["Size", [70, 35, 70], ["100%", "60%", "100%"]], other: ["Spacing", 20, "1"], presets: ["Inside", "Loose"], preset: 1, chipsLabel: "Fit" },
    warp: { name: "Warp", fx: "warp", layer: "Ligma", says: ["Bends text or a shape into an arc", "Bends it further", "Flag waves it"], slider: ["Bend", [35, 70, 40], ["35%", "70%", "40%"]], other: ["Distort", 50, "0"], presets: ["Arc", "Bulge", "Flag"], preset: 2 },
    scatter: { name: "Scatter Brush", fx: "scatter", layer: "Path", says: ["Scatters copies of layers along a path", "Denser, and spread wider", "Confetti mixes shapes and colors"], slider: ["Density", [30, 70, 55], ["26", "60", "46"]], other: ["Size", 50, "100%"], presets: ["Even", "Confetti"], preset: 1 },
    pattern: { name: "Pattern Brush", fx: "pattern", layer: "Path", says: ["Bends layers end to end along a path", "Smaller, so more fit", "Spaced leaves gaps between them"], slider: ["Size", [70, 40, 70], ["100%", "60%", "100%"]], other: ["Turn", 0, "0°"], presets: ["Stretched", "Spaced"], preset: 1 },
    extrude: { name: "Extrude 3D", fx: "extrude", layer: "Star", says: ["Gives a shape shaded depth", "Deeper", "Up left turns it the other way"], slider: ["Depth", [30, 60, 45], ["16", "32", "22"]], other: ["Light", 35, "315°"], presets: ["Down right", "Deep", "Up left"], preset: 2 },
    longShadow: { name: "Long Shadow", fx: "longShadow", layer: "Tile", says: ["Casts a long flat shadow", "Longer, out past the edge", "Down drops it straight down"], slider: ["Length", [25, 80, 80], ["40", "130", "130"]], other: ["Angle", 35, "45°"], presets: ["Classic", "Solid", "Down"], preset: 2 },
    outline: { name: "Outline Stack", fx: "outline", layer: "Ligma", says: ["Stacks rings around a layer", "More rings", "Halo, softer and wider apart"], slider: ["Rings", [30, 60, 40], ["3", "6", "4"]], other: ["Gap", 40, "4"], presets: ["Retro", "Halo", "Lines"], preset: 1 },
    blend: { name: "Blend", fx: "blend", layer: "Shapes", says: ["Morphs one shape into another in steps", "More steps", "Smooth blends them as one shape"], slider: ["Steps", [15, 35, 100], ["5", "10", "Smooth"]], other: ["Spacing", 50, "Even"], presets: ["Smooth", "Steps"], preset: 0 },
    roughen: { name: "Roughen", fx: "roughen", layer: "Star", says: ["Makes edges jagged", "Rougher", "Hand drawn wobbles them"], slider: ["Size", [30, 70, 35], ["3", "7", "3.5"]], other: ["Detail", 55, "10"], presets: ["Jagged", "Hand drawn"], preset: 1 },
    pucker: { name: "Pucker & Bloat", fx: "pucker", layer: "Hexagon", says: ["Pinches a shape's edges into spikes", "Further, to sharp points", "Bloat puffs them into lobes"], slider: ["Amount", [35, 10, 85], ["−65%", "−105%", "75%"]], other: ["Smooth", 50, "50%"], presets: ["Pucker", "Spiky", "Bloat"], preset: 2 },
    round: { name: "Round Corners", fx: "round", layer: "Star", says: ["Rounds every sharp corner", "Rounder", "Pill rounds them all the way"], slider: ["Radius", [20, 45, 90], ["5", "11", "22"]], other: ["Smoothing", 60, "60%"], presets: ["Soft", "Round", "Pill"], preset: 2 },
    envelope: { name: "Envelope", fx: "envelope", layer: "Ligma", says: ["Bends a layer by a grid", "Bulges it further", "Wave, or drag the grid on the preview"], slider: ["Amount", [40, 75, 50], ["55%", "95%", "60%"]], other: ["Grid", 40, "4 × 2"], presets: ["Arch", "Bulge", "Wave"], preset: 2 },
    polar: { name: "Polar Coordinates", fx: "polar", src: "photo", layer: "Photo", says: ["Wraps a layer round a circle", "A hole in the middle makes a ring", "Inside out puts the top outside"], slider: ["Hole", [0, 40, 0], ["0%", "40%", "0%"]], other: ["Turn", 0, "0°"], presets: ["Disc", "Ring", "Inside out"], preset: 2 },
    kaleidoscope: { name: "Kaleidoscope", fx: "kaleidoscope", src: "photo", layer: "Photo", says: ["Mirrors a slice of a layer round a center", "More slices", "Eight, turned and closer"], slider: ["Segments", [30, 70, 45], ["6", "12", "8"]], other: ["Zoom", 45, "90%"], presets: ["Six", "Eight", "Twelve"], preset: 1 },
  };
  for (const [id, spec] of Object.entries(EFFECTS)) DEMOS[`fx-${id}`] = effectDemo(spec);

  // A tile of the library at its real size: its picture, as the app draws
  // it (effect-thumbs.webp, made by the effects themselves: a 4 × 4 grid
  // in the order of `THUMBS`), over its name
  const THUMBS = ["Repeater", "Disintegrate", "Bitcrush", "Dither", "Halftone", "Modulate", "Chromatic Aberration", "Fisheye", "Shape Fill", "Warp", "Scatter Brush", "Pattern Brush", "Extrude 3D", "Long Shadow", "Outline Stack"];
  const STAR = '<svg width="16" height="16" fill="none" viewBox="0 0 16 16"><path stroke="currentColor" stroke-linejoin="round" d="M8 2.85l1.5 3.69 3.97.28-3.04 2.57.95 3.86L8 11.15l-3.38 2.1.95-3.86-3.04-2.57 3.97-.28Z"/></svg>';
  const tile = (name, cls = "") => {
    const i = THUMBS.indexOf(name);
    return `<span class="tile ${cls}"><span class="pic2" style="background-position:${(i % 4) * -75}px ${Math.floor(i / 4) * -75}px"></span><span class="nm">${name}</span><span class="star">${STAR}</span></span>`;
  };

  DEMOS["fx-library"] = {
    title: "Effects",
    // Larger, so the library shows at its real size
    size: [600, 334],
    steps: [
      { caption: "A button after Actions in the toolbar", ms: 1300, at: [380, 180] },
      { caption: "A button after Actions in the toolbar", ms: 700, at: [244, 292], move: 800 },
      { caption: "Every effect, pictured at work", ms: 1800, click: true },
      { caption: "Raster, Vector and Favorites", ms: 650, at: [176, 72], move: 600 },
      { caption: "Raster, Vector and Favorites", ms: 1600, click: true },
      { caption: "Star one to keep it in Favorites", ms: 700, at: [370, 140], move: 500 },
      { caption: "Star one to keep it in Favorites", ms: 500, at: [393, 111], move: 350 },
      { caption: "Star one to keep it in Favorites", ms: 1800, click: true },
    ],
    html: `
      <div class="win fxwin"></div>
      <div class="tbclip"><div class="fxtb">${FIGMA_TOOLBAR}</div></div>
      <div class="fxm">
        <div class="top">
          <div class="search">${ICON.search.replace(/width="16" height="16"/, 'width="24" height="24"')}<span>Search effects</span></div>
          <div class="tabs"><span class="tab all">All</span><span class="tab">Raster</span><span class="tab vec">Vector</span><span class="tab">Favorites</span></div>
        </div>
        <div class="grid gall">${["Repeater", "Disintegrate", "Bitcrush", "Dither", "Halftone", "Modulate", "Chromatic Aberration", "Fisheye"].map((name) => tile(name)).join("")}</div>
        <div class="grid gvec">${["Repeater", "Shape Fill", "Warp", "Scatter Brush", "Pattern Brush", "Extrude 3D", "Long Shadow", "Outline Stack"].map((name) => tile(name, name === "Scatter Brush" ? "t2" : "")).join("")}</div>
      </div>`,
    css: `
      .fxwin { width: 576px; height: 310px; }
      .tbclip { position: absolute; left: 12px; top: 12px; width: 576px; height: 310px; overflow: hidden; border-radius: 10px; }
      .fxtb { position: absolute; left: -214px; top: 256px; }
      .fxm { position: absolute; left: 60px; top: 12px; width: 368px; height: 252px; overflow: hidden; border-radius: 13px; background: var(--bg); box-shadow: var(--d-shadow), 0 0 0 .5px rgba(127, 127, 127, .3); opacity: 0; transform: translateY(6px); transition: opacity 180ms var(--demo-ease), transform 300ms var(--demo-ease); }
      .at-2 .fxm { opacity: 1; transform: none; }
      .top { padding: 8px 8px 4px; }
      .search { display: flex; align-items: center; height: 32px; padding: 0 8px 0 3px; border-radius: 5px; background: var(--bg-secondary); color: var(--text-secondary); }
      .tabs { display: flex; gap: 2px; margin-top: 8px; }
      .tab { height: 24px; padding: 0 8px; border-radius: 5px; color: var(--text-secondary); font-weight: 500; line-height: 24px; transition: background-color 120ms, color 120ms; }
      .tab.all { background: var(--bg-secondary); color: var(--text); }
      .at-4 .tab.all { background: none; color: var(--text-secondary); }
      .at-4 .tab.vec { background: var(--bg-secondary); color: var(--text); }
      .grid { display: grid; grid-template-columns: repeat(4, 83px); gap: 4px; padding: 4px 8px 8px; }
      .gvec { display: none; }
      .at-4 .gall { display: none; }
      .at-4 .gvec { display: grid; }
      .tile { position: relative; display: flex; flex-direction: column; gap: 6px; min-width: 0; padding: 4px 4px 6px; border-radius: 8px; text-align: center; transition: background-color 120ms; }
      .pic2 { width: 75px; height: 75px; border-radius: 6px; background: #383838 url("effect-thumbs.webp") 0 0 / 300px 300px no-repeat; box-shadow: inset 0 0 0 1px rgba(255, 255, 255, .1); }
      .nm { display: -webkit-box; overflow: hidden; -webkit-box-orient: vertical; -webkit-line-clamp: 2; line-height: 14px; }
      .star { position: absolute; top: 8px; right: 8px; display: grid; place-items: center; width: 22px; height: 22px; border-radius: 5px; background: color-mix(in srgb, var(--bg) 85%, transparent); color: var(--text); opacity: 0; transition: opacity 120ms; }
      .at-5 .t2 { background: var(--bg-secondary); }
      .at-5 .t2 .star { opacity: 1; }
      .at-6 .t2 .star { background: var(--bg-secondary); }
      .at-7 .t2 .star path { fill: currentColor; }`,
  };

  DEMOS["fx-section"] = {
    title: "Ligma Effects",
    steps: [
      { caption: "A layer's effects, under Figma's own", ms: 1600, at: [200, 230] },
      { caption: "Hide one to see what's under it", ms: 700, at: [424, 209], move: 700 },
      { caption: "Hide one to see what's under it", ms: 1600, click: true },
      { caption: "Hide one to see what's under it", ms: 1000, click: true },
      { caption: "Drag them to change the order", ms: 600, at: [330, 209], move: 500 },
      { caption: "Drag them to change the order", ms: 2200, at: [330, 237], move: 700 },
    ],
    html: `
      <div class="win fxwin"></div>
      <span class="fl fxname">Photo</span>
      <div class="fxl sx">
        <canvas class="q0" data-size="176x132" data-src="photo" data-fx="fisheye:1>halftone:1"></canvas>
        <canvas class="q1" data-size="176x132" data-src="photo" data-fx="fisheye:1"></canvas>
        <canvas class="q2" data-size="176x132" data-src="photo" data-fx="halftone:1>fisheye:1"></canvas>
        <i class="sel"><b></b><b></b><b></b><b></b></i>
      </div>
      <div class="dp">
        <div class="ps"><div class="ph">Layer</div><div class="pr"><span class="box">Pass through</span><span class="box n">100%</span></div></div>
        <div class="ps"><div class="ph">Fill</div><div class="pr"><span class="box"><i class="sw"></i>Image</span><span class="box n">100%</span></div></div>
        <div class="ps"><div class="ph dim">Effects<span>${ICON.plus}</span></div></div>
        <div class="ps last"><div class="ph">Ligma Effects<span>${ICON.plus}</span></div>
          <div class="er e1"><span class="ei">${SPARKLES}</span><span class="en">Halftone</span><span class="eye o">${EYE}</span><span class="eye c">${EYE_SHUT}</span><span class="rm">${MINUS}</span></div>
          <div class="er e2"><span class="ei">${SPARKLES}</span><span class="en">Fisheye</span><span class="eye o">${EYE}</span><span class="rm">${MINUS}</span></div>
        </div>
      </div>`,
    css: `
      .sx .q0 { opacity: 1; }
      .at-2 .sx .q0 { opacity: 0; }
      .at-2 .sx .q1 { opacity: 1; }
      .at-3 .sx .q1 { opacity: 0; }
      .at-3 .sx .q0 { opacity: 1; }
      .at-5 .sx .q0 { opacity: 0; transition-delay: 300ms; }
      .at-5 .sx .q2 { opacity: 1; transition-delay: 300ms; }
      .dp { position: absolute; left: 262px; top: 12px; width: 206px; height: 243px; border-left: 1px solid var(--border); background: var(--bg); }
      .ps { padding: 0 8px 4px 12px; border-bottom: 1px solid var(--border); }
      .ps.last { border-bottom: 0; }
      .ph { display: flex; align-items: center; justify-content: space-between; height: 28px; font-weight: 550; }
      .ph.dim { color: var(--text-secondary); }
      .ph span { display: grid; place-items: center; width: 24px; height: 24px; color: var(--text); }
      .pr { display: flex; gap: 6px; height: 24px; margin-bottom: 4px; }
      .box { display: flex; flex: 1; align-items: center; gap: 6px; padding: 0 8px; border-radius: 5px; background: var(--bg-secondary); }
      .box.n { flex: none; width: 52px; }
      .sw { width: 12px; height: 12px; border-radius: 2px; background: linear-gradient(135deg, #8a7bb8, #f0a98c); }
      .er { position: relative; display: flex; align-items: center; gap: 6px; height: 28px; margin-left: -4px; padding-left: 4px; border-radius: 5px; transition: transform 700ms var(--demo-ease), opacity 160ms, background-color 120ms; }
      .ei { display: grid; place-items: center; width: 20px; color: var(--text-secondary); }
      .en { flex: 1; }
      .eye, .rm { display: grid; place-items: center; width: 24px; height: 24px; color: var(--text-secondary); }
      .eye.c { display: none; }
      .at-2 .e1 :is(.ei, .en) { opacity: .4; }
      .at-2 .e1 .eye.o { display: none; }
      .at-2 .e1 .eye.c { display: grid; }
      .at-3 .e1 :is(.ei, .en) { opacity: 1; }
      .at-3 .e1 .eye.o { display: grid; }
      .at-3 .e1 .eye.c { display: none; }
      .at-4 .e1 { background: var(--bg-secondary); }
      .at-5 .e1 { transform: translateY(28px); box-shadow: var(--d-shadow); }
      .at-5 .e2 { transform: translateY(-28px); }`,
  };

  // Ligma adjustments (color_adjustments.js): the section it adds under
  // the sliders of Figma's image picker, at its real size and with its own
  // icons, beside the image it changes. Each scene is larger, so the
  // picker fits whole at 240 wide
  const MOD = /Mac/.test(navigator.userAgent) ? "Cmd" : "Ctrl";
  const ADJUST_STROKE = 'stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"';
  const ADJUST_ICON = {
    chevron: `<svg width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M6.5 5L9.5 8L6.5 11" ${ADJUST_STROKE}/></svg>`,
    plus: `<svg width="24" height="24" viewBox="0 0 24 24" fill="none"><path d="M12 7.5V16.5M7.5 12H16.5" ${ADJUST_STROKE}/></svg>`,
    minus: `<svg width="24" height="24" viewBox="0 0 24 24" fill="none"><path d="M7.5 12H16.5" ${ADJUST_STROKE}/></svg>`,
    eye: `<svg width="24" height="24" viewBox="0 0 24 24" fill="none"><path d="M5.5 12C6.6 9.9 9 8.5 12 8.5C15 8.5 17.4 9.9 18.5 12C17.4 14.1 15 15.5 12 15.5C9 15.5 6.6 14.1 5.5 12Z" ${ADJUST_STROKE}/><circle cx="12" cy="12" r="1.75" ${ADJUST_STROKE}/></svg>`,
    hidden: `<svg width="24" height="24" viewBox="0 0 24 24" fill="none"><path d="M7.2 9.6C6.5 10.3 5.9 11.1 5.5 12C6.6 14.1 9 15.5 12 15.5C12.9 15.5 13.8 15.4 14.6 15.1M10 8.7C10.6 8.6 11.3 8.5 12 8.5C15 8.5 17.4 9.9 18.5 12C18.1 12.8 17.6 13.5 17 14.1M6.5 6.5L17.5 17.5" ${ADJUST_STROKE}/></svg>`,
  };

  // Each adjustment as the demos paint it, at `v` 1 or 2: a rough match of
  // what the shader does, enough to see the change
  const clamp255 = (x) => Math.max(0, Math.min(255, x));
  Object.assign(FX, {
    vibrance(src, v) {
      const [vibrance, saturation] = [[0, 0], [0.6, 0], [0.6, 0.25]][v];
      return recolor(src, (d, i) => {
        const [r, g, b] = [d[i], d[i + 1], d[i + 2]];
        const sat = (Math.max(r, g, b) - Math.min(r, g, b)) / 255;
        const mean = (r + g + b) / 3;
        const k = 1 + vibrance * (1 - sat) * 1.4 + saturation;
        for (let j = 0; j < 3; j++) d[i + j] = clamp255(mean + (d[i + j] - mean) * k);
      });
    },
    curves(src) {
      return recolor(src, (d, i) => {
        for (let j = 0; j < 3; j++) {
          const x = d[i + j] / 255;
          d[i + j] = clamp255((x + 0.6 * (x * x * (3 - 2 * x) - x)) * 255);
        }
      });
    },
    look(src) {
      return recolor(src, (d, i) => {
        const l = lum(d, i);
        const shift = [l * 0.1 - (1 - l) * 0.08, l * 0.02 + (1 - l) * 0.04, -l * 0.1 + (1 - l) * 0.12];
        for (let j = 0; j < 3; j++) {
          const x = Math.max(0, Math.min(1, d[i + j] / 255 + shift[j]));
          d[i + j] = clamp255((x + 0.3 * (x * x * (3 - 2 * x) - x)) * 255);
        }
      });
    },
  });

  // Figma's own sliders, the last two of its seven, as the picker's
  // scrolled to show Ligma's section under them
  const figmaSliders = ["Highlights", "Shadows"].map((name) => `<div class="adj-fs"><span>${name}</span><span class="adj-ftk"><i></i></span></div>`).join("");
  // A row of the list: its name, open or not, then its eye and remove
  const adjustRow = (name, cls = "", open = false) =>
    `<div class="adj-ai ${cls}"><span class="adj-an${open ? " open" : ""}">${ADJUST_ICON.chevron}<span>${name}</span></span><span class="adj-ab adj-eye o">${ADJUST_ICON.eye}</span><span class="adj-ab adj-eye c">${ADJUST_ICON.hidden}</span><span class="adj-ab">${ADJUST_ICON.minus}</span></div>`;
  // A slider of an open adjustment, filled from its middle: where the
  // knob is in percent and the value shown, before and after
  const adjustSlider = (cls, name, [a, b], [ta, tb]) =>
    `<div class="adj-ar ${cls}" style="--a:${a};--b:${b}"><span class="adj-al">${name}</span><span class="adj-at"><i class="adj-af"></i><i class="adj-am"></i><i class="adj-ak"></i></span><span class="adj-av"><em class="va">${ta}</em><em class="vb">${tb}</em></span></div>`;
  const adjustPanel = (list) => `
    <div class="adj-ap">
      ${figmaSliders}
      <div class="adj-as">
        <div class="adj-ah"><b>Adjustments</b><span class="adj-tag">Ligma</span><span class="adj-ab adj-add">${ADJUST_ICON.plus}</span></div>
        <div class="adj-list">${list}</div>
        <p class="adj-note">Made by Ligma as a new image, with the original kept hidden below it</p>
      </div>
    </div>`;
  // Its + menu, grouped as the app's, in a window too
  // short for all of it, so it scrolls
  const ADJUST_MENU = `<div class="adj-menu">${[["Levels"], ["Curves"], "-", ["Presence", "Texture, Clarity, Dehaze"], ["Sharpen"], "-", ["Vibrance"], ["Hue/Saturation"], ["Color Balance"]]
    .map((entry) => (entry === "-" ? '<i class="adj-sep"></i>' : `<span class="adj-mi${entry[0] === "Vibrance" ? " adj-vib" : ""}"><span></span><span>${entry[0]}</span>${entry[1] ? `<span class="adj-hint">${entry[1]}</span>` : ""}</span>`))
    .join("")}<i class="adj-bar"></i></div>`;
  // Figma's message at the bottom of the canvas
  const toast = (cls, text) => `<span class="adj-toast ${cls}">${text}</span>`;

  const ADJUST_STYLE = `
    .demo-scene .adj-win { left: 12px; top: 12px; width: 516px; height: 276px; background: var(--d-canvas); }
    .demo-scene .adj-img { position: absolute; }
    .demo-scene .adj-img canvas { position: absolute; inset: 0; width: 100%; height: 100%; opacity: 0; transition: opacity 500ms var(--demo-ease); }
    .demo-scene .adj-img canvas:first-child { opacity: 1; }
    .demo-scene .adj-ap { position: absolute; left: 284px; top: 12px; width: 240px; height: 276px; overflow: hidden; border-radius: 13px; background: var(--bg); box-shadow: var(--d-shadow), 0 0 0 .5px rgba(127, 127, 127, .3); transition: opacity 200ms var(--demo-ease), transform 300ms var(--demo-ease); }
    .demo-scene .adj-fs { display: grid; grid-template-columns: 87px 1fr; align-items: center; height: 32px; padding: 0 18px 0 16px; color: var(--text-secondary); }
    .demo-scene .adj-ftk { position: relative; height: 16px; border-radius: 8px; background: var(--bg-secondary); box-shadow: inset 0 0 0 1px var(--border); }
    .demo-scene .adj-ftk i, .demo-scene .adj-ak { position: absolute; top: 0; width: 16px; height: 16px; margin-left: -8px; border-radius: 8px; background: #fff; box-shadow: 0 0 0 1px rgb(0 0 0 / .2), 0 1px 3px rgb(0 0 0 / .3); }
    .demo-scene .adj-ftk i { left: 50%; }
    .demo-scene .adj-as { margin-top: 8px; border-top: 1px solid var(--border); }
    .demo-scene .adj-ah { display: flex; align-items: center; gap: 4px; height: 40px; padding: 0 12px 0 16px; }
    .demo-scene .adj-ah b { font-weight: 550; }
    .demo-scene .adj-ah .adj-tag { margin-left: 4px; padding: 0 4px; border-radius: 4px; box-shadow: inset 0 0 0 1px var(--border); color: var(--text-secondary); }
    .demo-scene .adj-ab { display: grid; flex: none; place-items: center; width: 24px; height: 24px; border-radius: 5px; color: var(--text-secondary); transition: background-color 120ms; }
    .demo-scene .adj-ab.adj-add { margin-left: auto; color: var(--text); }
    .demo-scene .adj-list { position: relative; }
    .demo-scene .adj-ai { position: relative; display: flex; align-items: center; height: 32px; padding: 0 12px; border-radius: 5px; background: var(--bg); transition: transform 600ms var(--demo-ease), box-shadow 160ms, background-color 120ms; }
    .demo-scene .adj-an { display: flex; flex: 1; align-items: center; gap: 2px; min-width: 0; }
    .demo-scene .adj-an svg { color: var(--text-secondary); }
    .demo-scene .adj-an.open svg { transform: rotate(90deg); }
    .demo-scene .adj-eye.c { display: none; }
    .demo-scene .adj-ae { padding: 0 16px 8px; }
    .demo-scene .adj-ar { --p: var(--a); display: grid; grid-template-columns: 88px 1fr 36px; column-gap: 4px; align-items: center; height: 32px; }
    .demo-scene .adj-al { color: var(--text-secondary); }
    .demo-scene .adj-at { position: relative; height: 16px; border-radius: 8px; background: var(--bg-secondary); box-shadow: inset 0 0 0 1px var(--border); }
    .demo-scene .adj-af { position: absolute; top: 0; bottom: 0; left: min(50%, calc(var(--p) * 1%)); width: calc(max(var(--p) - 50, 50 - var(--p)) * 1%); border-radius: 8px; background: var(--brand); }
    .demo-scene .adj-am { position: absolute; top: 6px; left: 50%; width: 4px; height: 4px; margin-left: -2px; border-radius: 2px; background: var(--d-text3); }
    .demo-scene .adj-ak { left: calc(var(--p) * 1%); }
    .demo-scene .adj-af, .demo-scene .adj-ak { transition: left 300ms var(--demo-ease), width 300ms var(--demo-ease); }
    .demo-scene .adj-av { height: 24px; padding: 0 4px; border-radius: 5px; color: var(--text-secondary); line-height: 24px; text-align: right; font-variant-numeric: tabular-nums; transition: box-shadow 120ms; }
    .demo-scene .adj-av em { font-style: normal; }
    .demo-scene .adj-av .vb { display: none; }
    .demo-scene .adj-note { margin: 4px 0 0; padding: 0 16px 8px; color: var(--text-secondary); }
    .demo-scene .adj-menu { position: absolute; left: 264px; top: 129px; width: 248px; height: 163px; overflow: hidden; padding: 8px; border-radius: 13px; background: #1e1e1e; color: #fff; box-shadow: var(--d-shadow); opacity: 0; transform: translateY(-4px); transition: opacity 120ms, transform 200ms var(--demo-ease); }
    .demo-scene .adj-menu .adj-mi { display: grid; grid-template-columns: 16px auto 1fr; align-items: center; gap: 8px; height: 24px; padding: 0 8px; border-radius: 5px; white-space: nowrap; }
    .demo-scene .adj-menu .adj-hint { color: rgba(255, 255, 255, .7); }
    .demo-scene .adj-menu .adj-sep { display: block; height: 1px; margin: 8px -8px; background: rgba(255, 255, 255, .1); }
    .demo-scene .adj-menu .adj-bar { position: absolute; right: 3px; top: 10px; width: 4px; height: 66px; border-radius: 2px; background: rgba(179, 179, 179, .5); }
    .demo-scene .adj-toast { position: absolute; left: 270px; top: 252px; z-index: 2; height: 32px; padding: 0 12px; border-radius: 6px; background: #1e1e1e; color: #fff; line-height: 32px; white-space: nowrap; box-shadow: var(--d-shadow); opacity: 0; transform: translate(-50%, 6px); transition: opacity 160ms, transform 260ms var(--demo-ease); }
    .demo-scene .adj-keys { position: absolute; left: 28px; top: 24px; display: flex; gap: 4px; opacity: 0; transition: opacity 160ms; }
    .demo-scene .adj-keys kbd { margin: 0; height: 22px; padding: 0 7px; line-height: 22px; font-size: 12px; }`;

  DEMOS.adjust = {
    title: "Adjustments",
    size: [540, 300],
    steps: [
      { caption: "Adjustments for images, under Figma's sliders", ms: 1600, at: [170, 230] },
      { caption: "Add one from the + menu", ms: 750, at: [500, 105], move: 800 },
      { caption: "Add one from the + menu", ms: 900, click: true },
      { caption: "Add one from the + menu", ms: 650, at: [330, 279], move: 600 },
      { caption: "Add one from the + menu", ms: 800, click: true },
      { caption: "It shows on the canvas as you drag", ms: 650, at: [430, 173], move: 600 },
      { caption: "It shows on the canvas as you drag", ms: 1700, at: [453, 173], move: 1000 },
      { caption: "Or drag across its value", ms: 700, at: [494, 205], move: 600 },
      { caption: "Or drag across its value", ms: 2000, at: [519, 205], move: 800 },
    ],
    html: `
      <div class="win adj-win"></div>
      <span class="fl" style="left:36px;top:96px">Photo</span>
      <div class="adj-img" style="left:36px;top:114px;width:220px;height:124px">
        <canvas data-size="220x124" data-src="photo" data-fx="vibrance:0"></canvas>
        <canvas class="i1" data-size="220x124" data-src="photo" data-fx="vibrance:1"></canvas>
        <canvas class="i2" data-size="220x124" data-src="photo" data-fx="vibrance:2"></canvas>
        <i class="sel"><b></b><b></b><b></b><b></b></i>
      </div>
      ${adjustPanel(`<div class="adj-added">${adjustRow("Vibrance", "", true)}<div class="adj-ae">${adjustSlider("s1", "Vibrance", [50, 80], ["0", "60"])}${adjustSlider("s2", "Saturation", [50, 62], ["0", "25"])}</div></div>`)}
      ${ADJUST_MENU}`,
    css: `
      .adj-added { display: none; }
      .at-4 .adj-added { display: block; }
      .at-1 .adj-add { background: var(--bg-secondary); }
      .at-2 .adj-menu { opacity: 1; transform: none; }
      .at-3 .adj-vib { background: var(--brand); }
      .at-4 .adj-menu { opacity: 0; transition: none; }
      .at-4 .adj-add { background: none; }
      .at-6 .s1 { --p: var(--b); }
      .at-6 .s1 :is(.adj-af, .adj-ak) { transition-duration: 1000ms; }
      .at-6 .s1 .va, .at-8 .s2 .va { display: none; }
      .at-6 .s1 .vb, .at-8 .s2 .vb { display: inline; color: var(--text); }
      .at-6 .i1 { opacity: 1; transition-duration: 1000ms; }
      .at-7 .s2 .adj-av { box-shadow: inset 0 0 0 1px var(--border); }
      .at-8 .s2 { --p: var(--b); }
      .at-8 .s2 :is(.adj-af, .adj-ak) { transition-duration: 800ms; }
      .at-8 .i2 { opacity: 1; transition-duration: 800ms; }`,
  };

  // A photo with Vibrance, Curves and Color Lookup, made from the bottom
  // of the list up: each canvas is one way the list can be
  const stacked = (size, fx) => fx.map((chain, i) => `<canvas class="o${i}" data-size="${size}" data-src="photo" data-fx="${chain}"></canvas>`).join("");

  DEMOS["adjust-order"] = {
    title: "Adjustment order",
    size: [540, 300],
    steps: [
      { caption: "The image is made from the bottom up", ms: 1700, at: [170, 230] },
      { caption: "Hide one to see the image without it", ms: 750, at: [476, 141], move: 800 },
      { caption: "Hide one to see the image without it", ms: 1600, click: true },
      { caption: "Hide one to see the image without it", ms: 1000, click: true },
      { caption: "Drag them to change the order", ms: 650, at: [336, 205], move: 600 },
      { caption: "Drag them to change the order", ms: 1000, at: [336, 141], move: 800 },
      { caption: "Drag them to change the order", ms: 2000 },
    ],
    html: `
      <div class="win adj-win"></div>
      <span class="fl" style="left:36px;top:96px">Photo</span>
      <div class="adj-img" style="left:36px;top:114px;width:220px;height:124px">
        ${stacked("220x124", ["vibrance:1>curves:1>look:1", "vibrance:1>curves:1", "curves:1>look:1>vibrance:1"])}
        <i class="sel"><b></b><b></b><b></b><b></b></i>
      </div>
      ${adjustPanel(`${adjustRow("Color Lookup", "r0")}${adjustRow("Curves", "r1")}${adjustRow("Vibrance", "r2")}<i class="adj-drop"></i>`)}`,
    css: `
      .at-2 .o0 { opacity: 0; }
      .at-2 .o1 { opacity: 1; }
      .at-2 .r0 .adj-an span { color: var(--d-text3); }
      .at-2 .r0 .adj-eye.o { display: none; }
      .at-2 .r0 .adj-eye.c { display: grid; }
      .at-3 .o0 { opacity: 1; }
      .at-3 .o1 { opacity: 0; }
      .at-3 .r0 .adj-an span { color: inherit; }
      .at-3 .r0 .adj-eye.o { display: grid; }
      .at-3 .r0 .adj-eye.c { display: none; }
      .at-1 .r0 .adj-eye.o, .at-1 .r0 .adj-eye.c { background: var(--bg-secondary); color: var(--text); }
      .at-4 .r0 .adj-eye.o { background: none; color: var(--text-secondary); }
      .at-4 .r2 { background: var(--bg-secondary); }
      .at-5 .r2 { z-index: 1; transform: translateY(-64px); background: var(--bg); box-shadow: var(--d-shadow); }
      .at-5 :is(.r0, .r1) { transform: translateY(32px); }
      .adj-drop { position: absolute; left: 16px; right: 16px; top: -1px; height: 2px; border-radius: 1px; background: var(--brand); opacity: 0; transition: opacity 120ms; }
      .at-5 .adj-drop { opacity: 1; transition-delay: 500ms; }
      .at-6 .adj-drop { opacity: 0; transition-delay: 0ms; }
      .at-6 .r2 { box-shadow: none; transition: transform 600ms var(--demo-ease), box-shadow 160ms; }
      .at-6 .o0 { opacity: 0; }
      .at-6 .o2 { opacity: 1; }`,
  };

  DEMOS["adjust-paste"] = {
    title: "Copy adjustments",
    size: [540, 300],
    steps: [
      { caption: "Copy them onto other images", ms: 1500, at: [200, 200] },
      { caption: "Shift-click rows to pick them", ms: 750, at: [344, 141], move: 800 },
      { caption: "Shift-click rows to pick them", ms: 650, click: true },
      { caption: "Shift-click rows to pick them", ms: 550, at: [330, 173], move: 450 },
      { caption: "Shift-click rows to pick them", ms: 900, click: true },
      { caption: `${MOD}+C copies them`, ms: 1600 },
      { caption: "Select another image", ms: 750, at: [140, 214], move: 800 },
      { caption: "Select another image", ms: 900, click: true },
      { caption: `${MOD}+V pastes them`, ms: 2400 },
    ],
    html: `
      <div class="win adj-win"></div>
      <span class="fl" style="left:32px;top:52px">Photo</span>
      <div class="adj-img adj-a" style="left:32px;top:70px;width:140px;height:79px">
        ${stacked("140x79", ["vibrance:1>curves:1>look:1"])}
        <i class="sel"><b></b><b></b><b></b><b></b></i>
      </div>
      <span class="fl" style="left:60px;top:150px">Photo 2</span>
      <div class="adj-img adj-b" style="left:60px;top:168px;width:140px;height:79px">
        ${stacked("140x79", ["vibrance:0", "curves:1>look:1"])}
        <i class="sel"><b></b><b></b><b></b><b></b></i>
      </div>
      ${adjustPanel(`${adjustRow("Color Lookup", "r0")}${adjustRow("Curves", "r1")}${adjustRow("Vibrance", "r2")}`)}
      <span class="adj-keys k1"><kbd>${MOD}</kbd><kbd>C</kbd></span>
      <span class="adj-keys k2"><kbd>${MOD}</kbd><kbd>V</kbd></span>
      ${toast("t1", "Copied 2 adjustments")}${toast("t2", "Adjustments pasted to 1 image")}`,
    css: `
      .adj-b .sel { opacity: 0; }
      .at-2 .r0, .at-4 .r1 { background: color-mix(in srgb, var(--brand) 15%, var(--bg)); }
      .at-5 .k1, .at-5 .t1 { opacity: 1; transform: translateX(-50%); }
      .at-5 .k1 { transform: none; }
      .at-6 .k1, .at-6 .t1 { opacity: 0; }
      .at-7 .adj-ap { opacity: 0; transform: translateY(6px); }
      .at-7 .adj-a .sel { opacity: 0; }
      .at-7 .adj-b .sel { opacity: 1; }
      .at-8 .k2 { opacity: 1; }
      .at-8 .t2 { opacity: 1; transform: translateX(-50%); transition-delay: 300ms; }
      .at-8 .adj-b .o1 { opacity: 1; transition-delay: 200ms; }`,
  };

  // Settings' window at its Keyboard (keyboard.js) and Figma Flags pages,
  // cropped to the page
  const PICK = svg('<path d="m5.5 7 2.5 2.5L10.5 7"/>');
  const TICK = svg('<path d="m4.5 8.5 2.5 2.5 4.5-5.5"/>');
  const KEYS = svg('<rect x="2" y="4" width="12" height="8" rx="1.5"/><path d="M4.5 6.5h.01M7 6.5h.01M9.5 6.5h.01M11.5 6.5h.01M4.5 9.5h1M7.5 9.5h3.5"/>');
  const RESET = svg('<path d="M4 7.5A4.5 4.5 0 1 1 5.3 11"/><path d="M3.5 4.5v3h3"/>');
  // Typed into a search box a letter at a time from step `at-<n>`, set in
  // the scene's CSS as `.at-<n> .typed b { max-width: 1em }`
  const typed = (text) => [...text].map((c, i) => `<b style="transition:max-width 0s ${i * 90}ms">${c === " " ? "&nbsp;" : c}</b>`).join("");
  const keycap = (keys, cls = "") => `<span class="kc ${cls}">${keys}</span>`;
  const kbRow = (name, info, keys, cls = "") =>
    `<div class="kr ${cls}"><span class="kn"><b>${name}<i class="kdot"></i></b><small>${info}</small></span><span class="kk">${keys}</span><span class="kt"><i class="kreset">${RESET}</i><i class="kadd">${ICON.plus}</i></span></div>`;
  const kbBar = (q) =>
    `<div class="kbar"><div class="find">${ICON.search}<span class="q"><span class="ph">Filter shortcuts</span><span class="typed">${typed(q)}</span><i class="caret"></i></span><span class="clear">${CLEAR}</span><span class="kbtn">${KEYS}</span></div><span class="spick">Design${PICK}</span><span class="kchk"><i></i>Changed</span></div>`;
  const SELECTION = (frame, group, rest = "") => `
    <h5>Selection</h5>
    ${kbRow("Frame selection", "Also called wrap in frame or group in frame", frame, "kframe")}
    ${kbRow("Group selection", "Also called group layers or group objects", group, "kgroup")}
    ${rest}`;
  const QUESTION = '<svg class="fwhy" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="5.5"/><path d="M6.5 6.6a1.5 1.5 0 1 1 2.3 1.27c-.5.32-.8.63-.8 1.13"/><path d="M8 10.9v.01" stroke-width="1.3"/></svg>';
  const flagRow = (title, about, unsure, name, value, cls = "") =>
    `<div class="frow ${cls}"><span class="ftext"><b>${title}${unsure ? QUESTION : ""}</b><span>${about}</span><code>${name}</code></span><span class="spick fv"><span class="fvl">${value}</span>${PICK}</span></div>`;

  DEMOS.keyboard = {
    title: "Keyboard shortcuts",
    size: [540, 300],
    steps: [
      { caption: "Change any Figma or Ligma shortcut", ms: 1500, at: [420, 262] },
      { caption: "Find an action by any name for it", ms: 700, at: [160, 100] },
      { caption: "Find an action by any name for it", ms: 400, click: true },
      { caption: "Find an action by any name for it", ms: 1500 },
      { caption: "Click a shortcut, then press the keys", ms: 750, at: [452, 200] },
      { caption: "Click a shortcut, then press the keys", ms: 1300, click: true },
      { caption: "It changes at once, in open files too", ms: 2400 },
    ],
    html: `
      <div class="win spage">
        <div class="shead">Settings</div>
        <div class="spt">Keyboard</div>
        ${kbBar("group")}
        <div class="kls">
          <div class="kl kall">
            <h5>Ligma</h5>
            ${kbRow("New tab", "Opens a new tab on Home, or Figma's files", keycap("⌘T"))}
            ${kbRow("Close tab", "Closes the tab you're on, or settings when they have focus", keycap("⌘W"))}
            ${kbRow("Show next tab", "Shows the tab to the right, round to the first after the last", keycap("⌃⇥"))}
            ${kbRow("Show previous tab", "Shows the tab to the left, round to the last before the first", keycap("⌃⇧⇥"))}
          </div>
          <div class="kl kfound">
            ${SELECTION(keycap("⌥⌘G"), `${keycap("⌘G", "kold")}${keycap('<span>Press keys</span><i class="caret"></i>', "krec")}${keycap("⌃G", "knew")}`, kbRow("Ungroup selection", "Also called unwrap", `${keycap("⌘⌫")}${keycap("⇧⌘G")}`))}
          </div>
        </div>
      </div>`,
    css: `
      .at-2 .find { border-color: var(--brand); }
      .at-2 .find .ph { display: none; }
      .at-2 .find .caret { opacity: 1; animation: demo-blink 1s steps(1) infinite; }
      .at-3 .find .typed b { max-width: 1em; }
      .at-3 .find .clear { opacity: 1; transition-delay: 450ms; }
      .kfound { opacity: 0; }
      .at-3 .kall { opacity: 0; transition-delay: 450ms; }
      .at-3 .kfound { opacity: 1; transition-delay: 450ms; }
      .at-4 .find { border-color: transparent; }
      .at-4 .find .caret { opacity: 0; animation: none; }
      .at-4 .kgroup { background: var(--hover, var(--bg-secondary)); }
      .at-4 .kgroup .kadd { opacity: 1; }
      .krec, .knew { display: none; }
      .at-5 .kold { display: none; }
      .at-5 .krec { display: inline-flex; }
      .at-6 .krec { display: none; }
      .at-6 .knew { display: inline-flex; }
      .at-6 .kgroup .kdot { display: block; }
      .at-6 .kgroup .kreset { opacity: 1; }`,
  };

  DEMOS["keyboard-conflict"] = {
    title: "Shortcuts in use",
    size: [540, 300],
    steps: [
      { caption: "Keys another action has ask first", ms: 1200, at: [420, 262] },
      { caption: "Keys another action has ask first", ms: 750, at: [506, 164] },
      { caption: "Keys another action has ask first", ms: 1000, click: true },
      { caption: "Keys another action has ask first", ms: 2000 },
      { caption: "Keep Both runs both, and Replace moves them", ms: 800, at: [475, 242] },
      { caption: "Keep Both runs both, and Replace moves them", ms: 2400, click: true },
    ],
    html: `
      <div class="win spage">
        <div class="shead">Settings</div>
        ${kbBar("group")}
        <div class="kl">
          ${SELECTION(keycap("⌥⌘G", "kgone"), `${keycap("⌘G")}${keycap('<span>Press keys</span><i class="caret"></i>', "krec")}${keycap("⌥⌘G", "knew")}`, `
            <div class="knote"><div class="kni">
              <span><b>⌥⌘G is already Frame selection</b><small>In the Object menu. Also called wrap in frame or group in frame.</small></span>
              <span class="knb"><small>Keep Both runs both on ⌥⌘G. Replace takes ⌥⌘G off Frame selection.</small><span class="sbtn">Cancel</span><span class="sbtn">Keep Both</span><span class="sbtn primary">Replace</span></span>
            </div></div>
            ${kbRow("Select children", "Also called select sublayers or select nested layers", keycap("↩"))}`)}
        </div>
      </div>`,
    css: `
      .find .typed b { max-width: 1em; }
      .find .clear { opacity: 1; }
      .find .ph { display: none; }
      .at-1 .kgroup { background: var(--hover, var(--bg-secondary)); }
      .at-1 .kgroup .kadd { opacity: 1; }
      .krec, .knew { display: none; }
      .at-2 .krec { display: inline-flex; }
      .at-3 .krec { display: none; }
      .knote { display: grid; grid-template-rows: 0fr; opacity: 0; transition: grid-template-rows 260ms var(--demo-ease), opacity 200ms; }
      .at-3 .knote { grid-template-rows: 1fr; opacity: 1; }
      .at-4 .primary { background: color-mix(in srgb, var(--brand) 88%, #000); }
      .at-5 .knote { grid-template-rows: 0fr; opacity: 0; }
      .at-5 .kgone { display: none; }
      .at-5 .knew { display: inline-flex; }
      .at-5 :is(.kgroup, .kframe) .kdot { display: block; }
      .at-5 :is(.kgroup, .kframe) .kreset { opacity: 1; }
      .at-5 .kgroup { background: none; }
      .at-5 .kgroup .kadd { opacity: 0; }`,
  };

  DEMOS["figma-flags"] = {
    title: "Figma flags",
    size: [540, 300],
    steps: [
      { caption: "Every Figma flag, with what it does", ms: 2000, at: [420, 280] },
      { caption: "Find one by what it does", ms: 700, at: [170, 66] },
      { caption: "Find one by what it does", ms: 400, click: true },
      { caption: "Find one by what it does", ms: 1600 },
      { caption: "Default is Figma's value for your account", ms: 750, at: [452, 195] },
      { caption: "Default is Figma's value for your account", ms: 1300, click: true },
      { caption: "Or set it On or Off", ms: 650, at: [428, 221] },
      { caption: "Files take it when they reload", ms: 2600, click: true },
    ],
    html: `
      <div class="win spage fwin">
        <div class="shead">Settings</div>
        <div class="fbar">
          <div class="find">${ICON.search}<span class="q"><span class="ph">Filter 2,082 flags</span><span class="typed">${typed("alt text")}</span><i class="caret"></i></span><span class="clear">${CLEAR}</span></div>
          <div class="fviews"><span class="spick">All areas${PICK}</span><span class="fseg"><span class="on">All<em>2,082</em></span><span>On<em><i class="was">909</i><i class="now">910</i></em></span><span>Off<em><i class="was">1,173</i><i class="now">1,172</i></em></span><span>Changed<em><i class="was">0</i><i class="now">1</i></em></span></span></div>
        </div>
        <div class="fls">
          <div class="flist fall">
            <div class="fg">Canvas &amp; editing<em>160</em></div>
            ${flagRow("Custom shaders", "Lets you write your own shader effects and fills in a code editor", true, "custom_shaders", "Default (Off)")}
            ${flagRow("Vector editing on 3D layers", "Lets layers with 3D transforms be edited in vector edit mode", true, "vec_cartwheel_vector_edit", "Default (On)")}
          </div>
          <div class="flist ffound">
            <div class="fg">Files &amp; sharing<em>1 of 73</em></div>
            ${flagRow("Alt text for comment images", "Lets people add and view alt text on images attached to comments", "", "comments_media_alt_text", '<i class="was">Default (Off)</i><i class="now">On</i>', "falt")}
          </div>
        </div>
        <div class="smenu fmenu"><span class="on">${TICK}Default (Off)</span><span class="fon">${TICK}On</span><span>${TICK}Off</span></div>
        <div class="fapply"><span>Open files take your changes when they reload</span><span class="sbtn primary">Reload Files</span></div>
      </div>`,
    css: `
      .at-2 .find { border-color: var(--brand); }
      .at-2 .find .ph { display: none; }
      .at-2 .find .caret { opacity: 1; animation: demo-blink 1s steps(1) infinite; }
      .at-3 .find .typed b { max-width: 1em; }
      .at-3 .find .clear { opacity: 1; transition-delay: 700ms; }
      .ffound { opacity: 0; }
      .at-3 .fall { opacity: 0; transition-delay: 700ms; }
      .at-3 .ffound { opacity: 1; transition-delay: 700ms; }
      .at-4 .find { border-color: transparent; }
      .at-4 .find .caret { opacity: 0; animation: none; }
      .at-4 .falt { background: var(--hover, var(--bg-secondary)); }
      .at-4 .falt .fv { border-color: var(--border); }
      .at-5 .fmenu { opacity: 1; transform: none; }
      .at-6 .fmenu .on { background: none; color: inherit; }
      .at-6 .fmenu .fon { background: var(--brand); color: #fff; }
      .at-7 .fmenu { opacity: 0; transform: translateY(-4px); transition-duration: 120ms; }
      .now { display: none; }
      .at-7 :is(.fseg, .falt) .was { display: none; }
      .at-7 :is(.fseg, .falt) .now { display: inline; }
      .at-7 .falt::before { opacity: 1; }
      .at-7 .falt b { font-weight: 650; }
      .at-7 .falt .fvl { color: var(--text); }
      .at-7 .falt .fv { border-color: var(--brand); }
      .at-7 .fapply { transform: none; transition-delay: 250ms; }`,
  };

  // Settings' Keyboard and Figma Flags pages (settings.html, keyboard.js)
  const PAGE_STYLE = `
    .demo-scene .spage { left: 16px; top: 12px; width: 508px; height: 300px; }
    .demo-scene .shead { display: grid; place-items: center; height: 30px; border-bottom: 1px solid var(--border); font-weight: 600; }
    .demo-scene .spt { padding: 10px 16px 6px; font-size: 13px; font-weight: 600; line-height: 20px; }
    .demo-scene .spick { display: flex; flex: none; align-items: center; gap: 2px; height: 24px; padding: 0 2px 0 8px; border: 1px solid transparent; border-radius: 5px; background: var(--bg-secondary); white-space: nowrap; transition: border-color 160ms; }
    .demo-scene .spick svg { color: var(--text-secondary); }
    .demo-scene .sbtn { display: inline-flex; flex: none; align-items: center; height: 24px; padding: 0 8px; border: 1px solid var(--border); border-radius: 5px; white-space: nowrap; transition: background-color 160ms; }
    .demo-scene .sbtn.primary { border-color: transparent; background: var(--brand); color: #fff; font-weight: 550; }
    .demo-scene .kdot { display: none; flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--brand); }
    .demo-scene .smenu { position: absolute; z-index: 2; padding: 8px; border-radius: 13px; background: var(--d-menu); box-shadow: var(--d-shadow); opacity: 0; transform: translateY(-4px); transition: opacity 160ms, transform 160ms var(--demo-ease); }
    .demo-scene .smenu > span { display: flex; align-items: center; gap: 4px; height: 24px; padding: 0 16px 0 8px; border-radius: 5px; white-space: nowrap; }
    .demo-scene .smenu > span svg { visibility: hidden; }
    .demo-scene .smenu > .on { background: var(--brand); color: #fff; }
    .demo-scene .smenu > .on svg { visibility: visible; }

    .demo-scene .kbar { display: flex; align-items: center; gap: 8px; margin: 8px 16px 6px; }
    .demo-scene .kbar .find { flex: 1; min-width: 0; }
    .demo-scene .kbtn { display: grid; flex: none; place-items: center; width: 22px; height: 22px; margin-right: 2px; color: var(--text-secondary); }
    .demo-scene .kchk { display: flex; flex: none; align-items: center; gap: 6px; color: var(--text-secondary); white-space: nowrap; }
    .demo-scene .kchk i { width: 12px; height: 12px; border-radius: 3px; box-shadow: inset 0 0 0 1px var(--text-secondary); }
    .demo-scene .kls { position: relative; }
    .demo-scene .kl { transition: opacity 200ms; }
    .demo-scene .kls .kl { position: absolute; left: 0; right: 0; top: 0; }
    .demo-scene .kl h5 { margin: 0; padding: 8px 16px 2px; font-size: 11px; font-weight: 600; line-height: 16px; }
    .demo-scene .kr { display: flex; align-items: center; gap: 8px; min-height: 36px; padding: 2px 8px 2px 16px; transition: background-color 160ms; }
    .demo-scene .kn { display: flex; flex: 1; flex-direction: column; min-width: 0; }
    .demo-scene .kn b { display: flex; align-items: center; gap: 6px; font-weight: 450; }
    .demo-scene .kn small { overflow: hidden; color: var(--text-secondary); font-size: 11px; white-space: nowrap; text-overflow: ellipsis; }
    .demo-scene .kk { display: flex; flex: none; gap: 4px; }
    .demo-scene .kc { display: inline-flex; flex: none; align-items: center; height: 20px; padding: 0 6px; border-radius: 4px; background: var(--bg-secondary); box-shadow: inset 0 0 0 1px var(--border), inset 0 -1px 0 var(--border); letter-spacing: .04em; white-space: nowrap; }
    .demo-scene .kc.krec { padding: 0 8px; background: color-mix(in srgb, var(--brand) 14%, var(--bg)); box-shadow: inset 0 0 0 1px var(--brand); color: var(--text-secondary); }
    .demo-scene .kc.krec .caret { width: 1px; height: 11px; margin-left: 3px; background: var(--brand); animation: demo-blink 1s steps(1) infinite; }
    .demo-scene .kt { display: flex; flex: none; gap: 2px; width: 42px; color: var(--text-secondary); }
    .demo-scene .kt i { display: grid; place-items: center; width: 20px; height: 20px; opacity: 0; transition: opacity 160ms; }
    .demo-scene .kt i svg { width: 14px; height: 14px; }
    .demo-scene .knote { margin: 0 12px 4px 16px; }
    .demo-scene .kni { display: flex; flex-direction: column; gap: 6px; min-height: 0; overflow: hidden; border-radius: 5px; background: var(--bg-secondary); }
    .demo-scene .kni > span:first-child { display: flex; flex-direction: column; padding: 8px 10px 0; }
    .demo-scene .kni b { font-weight: 450; }
    .demo-scene .kni small, .demo-scene .knb small { color: var(--text-secondary); font-size: 11px; }
    .demo-scene .knb { display: flex; align-items: center; gap: 6px; padding: 0 6px 6px 10px; }
    .demo-scene .knb small { flex: 1; min-width: 0; margin-right: 6px; line-height: 14px; }

    .demo-scene .fwin { height: 276px; }
    .demo-scene .fbar { display: flex; flex-direction: column; gap: 8px; padding: 10px 16px 8px; border-bottom: 1px solid var(--border); }
    .demo-scene .fviews { display: flex; align-items: center; gap: 8px; }
    .demo-scene .fseg { display: flex; gap: 2px; padding: 2px; border-radius: 6px; background: var(--bg-secondary); }
    .demo-scene .fseg > span { display: flex; align-items: center; gap: 5px; height: 20px; padding: 0 7px; border-radius: 4px; color: var(--text-secondary); white-space: nowrap; }
    .demo-scene .fseg > .on { background: var(--bg); box-shadow: 0 0 0 1px var(--border); color: var(--text); font-weight: 550; }
    .demo-scene .fseg em { color: var(--d-text3); font-style: normal; font-variant-numeric: tabular-nums; font-weight: 450; }
    .demo-scene .fseg > .on em { color: var(--text-secondary); }
    .demo-scene .fseg i, .demo-scene .fv i { font-style: normal; }
    .demo-scene .fls { position: relative; }
    .demo-scene .flist { position: absolute; left: 0; right: 0; top: 0; transition: opacity 200ms; }
    .demo-scene .fg { display: flex; align-items: center; gap: 6px; height: 32px; padding: 4px 16px 0; font-weight: 600; }
    .demo-scene .fg em { color: var(--text-secondary); font-style: normal; font-weight: 450; }
    .demo-scene .frow { position: relative; display: flex; align-items: center; gap: 12px; padding: 8px 16px; transition: background-color 160ms; }
    .demo-scene .frow::before { content: ""; position: absolute; left: 6px; top: 14px; width: 5px; height: 5px; border-radius: 50%; background: var(--brand); opacity: 0; }
    .demo-scene .ftext { display: flex; flex: 1; flex-direction: column; gap: 2px; min-width: 0; }
    .demo-scene .ftext b { font-weight: 550; }
    .demo-scene .ftext > span { color: var(--text-secondary); }
    .demo-scene .fwhy { margin-left: 2px; color: var(--d-text3); vertical-align: top; }
    .demo-scene .ftext code { color: var(--d-text3); font: 11px/16px "Roboto Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; }
    .demo-scene .fv { justify-content: space-between; width: 112px; }
    .demo-scene .fvl { color: var(--text-secondary); }
    .demo-scene .fmenu { left: 356px; top: 167px; min-width: 156px; }
    .demo-scene .fapply { position: absolute; left: 0; right: 0; bottom: 0; display: flex; align-items: center; justify-content: space-between; gap: 12px; min-height: 44px; padding: 8px 16px; border-top: 1px solid var(--border); background: var(--bg); transform: translateY(100%); transition: transform 300ms var(--demo-ease); }
  `;

  // Shared by every scene and the carousel
  const STYLE = `
    .demos {
      -webkit-user-select: none;
      user-select: none;
      --demo-ease: ${EASE};
      --d-canvas: #1e1e1e; --d-sel: #24425c; --d-menu: #1e1e1e; --d-menu-line: #383838; --d-text3: rgba(255, 255, 255, .4);
      --d-switch: rgba(255, 255, 255, .2); --d-shadow: 0 2px 5px rgba(0, 0, 0, .3), 0 10px 24px rgba(0, 0, 0, .4); --d-tab-text: #b3b3b3; --d-tab-divider: #4d4d4d; --d-tab-hover: #424242;
      position: relative;
    }
    .demos[data-mode="light"] {
      --d-canvas: #f5f5f5; --d-sel: #e5f4ff; --d-menu: #ffffff; --d-menu-line: #e6e6e6; --d-text3: rgba(0, 0, 0, .3);
      --d-switch: rgba(0, 0, 0, .18); --d-shadow: 0 2px 5px rgba(0, 0, 0, .08), 0 10px 24px rgba(0, 0, 0, .12); --d-tab-text: rgba(0, 0, 0, .55); --d-tab-divider: #d9d9d9; --d-tab-hover: #e6e6e6;
    }
    .demo-stage { position: relative; aspect-ratio: 9 / 5; overflow: hidden; border-radius: 8px; isolation: isolate; background: var(--bg-secondary); box-shadow: inset 0 0 0 1px rgba(127, 127, 127, .14); }
    .demo-mesh { position: absolute; inset: -25%; background: var(--demo-mesh, transparent); filter: blur(26px) saturate(1.15); animation: demo-drift 16s ease-in-out infinite alternate; }
    .demo-view { position: absolute; inset: 0; transition: opacity 240ms var(--demo-ease); }
    .demo-view.fading { opacity: 0; }

    .demo-scene { position: absolute; left: 0; top: 0; transform-origin: 0 0; color: var(--text); font: 450 11px/16px "Inter", -apple-system, BlinkMacSystemFont, "Segoe UI Variable Text", "Segoe UI", sans-serif; font-feature-settings: "cv11", "calt"; letter-spacing: .005em; pointer-events: none; -webkit-font-smoothing: antialiased; }
    .demo-scene * { box-sizing: border-box; }
    .demo-scene.reset, .demo-scene.reset * { transition: none !important; }
    .demo-scene .win { position: absolute; overflow: hidden; border-radius: 10px; background: var(--bg); box-shadow: 0 16px 40px rgba(0, 0, 0, .3), 0 2px 8px rgba(0, 0, 0, .14), 0 0 0 .5px rgba(127, 127, 127, .35); }
    .demo-scene .win.canvas { left: 20px; top: 20px; width: 540px; height: 300px; background: var(--d-canvas); }
    .demo-scene svg { display: block; flex: none; }

    /* The tab bar (index.html) */
    .demo-scene .tb { display: flex; height: 38px; background: var(--bg-secondary); color: var(--d-tab-text); font: 500 12px/1 -apple-system, BlinkMacSystemFont, "Segoe UI Variable Text", "Segoe UI", "Inter", sans-serif; letter-spacing: 0; }
    .demo-scene .t { position: relative; display: flex; flex: none; align-items: center; gap: 8px; padding: 0 8px 0 12px; white-space: nowrap; overflow: hidden; }
    .demo-scene .t::after { content: ""; position: absolute; right: 0; top: 11px; bottom: 11px; width: 1px; background: var(--d-tab-divider); }
    .demo-scene .t.home { justify-content: center; width: 49px; padding: 0; }
    .demo-scene .t.home::after { top: 0; bottom: 0; }
    .demo-scene .t.new { justify-content: center; width: 36px; padding: 0; }
    .demo-scene .t.new::after, .demo-scene .t.on::after, .demo-scene .t.before::after { display: none; }
    .demo-scene .t.on, .demo-scene .t.home.on { background: var(--bg); color: var(--text); }
    .demo-scene .t.on > svg, .demo-scene .t.on .ico { color: var(--accent); }
    .demo-scene .t .title { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; }
    .demo-scene .t .x { display: grid; flex: none; place-items: center; width: 20px; height: 20px; margin-left: auto; visibility: hidden; }
    .demo-scene .t.on .x { visibility: visible; }
    .demo-scene .t:has(+ .t.on)::after { display: none; }

    /* Figma's editor */
    .demo-scene .ed { display: flex; height: 100%; }
    .demo-scene .lp { flex: none; width: 240px; border-right: 1px solid var(--border); background: var(--bg); }
    .demo-scene .lh { display: flex; align-items: center; height: 40px; padding: 0 16px; font-weight: 550; }
    .demo-scene .lr { position: relative; display: flex; align-items: center; height: 32px; padding-left: calc(16px + var(--level) * 16px); }
    .demo-scene .lr .caret { display: grid; flex: none; place-items: center; width: 16px; height: 16px; color: var(--text-secondary); }
    .demo-scene .lr .li { display: grid; flex: none; place-items: center; width: 16px; height: 16px; margin-right: 8px; color: var(--text-secondary); }
    .demo-scene .lr .guide { position: absolute; left: 23px; top: 0; bottom: 0; width: 2px; background: var(--c, transparent); }
    .demo-scene .lr[style*="--level:0"] .guide { display: none; }
    .demo-scene .lr.own .guide { display: block; top: 22px; }
    .demo-scene .cv { position: relative; flex: 1; background: var(--d-canvas); }
    .demo-scene .fl { position: absolute; color: var(--text-secondary); white-space: nowrap; }
    .demo-scene .fr { position: absolute; overflow: hidden; background: #fff; }
    .demo-scene .fr.pricing { display: flex; flex-direction: column; gap: 10px; padding: 14px 16px; color: #1e1a3a; }
    .demo-scene .fr.pricing b { font-size: 14px; font-weight: 700; line-height: 18px; }
    .demo-scene .fr.pricing span { display: flex; gap: 8px; }
    .demo-scene .fr.pricing i { flex: 1; padding: 8px; border-radius: 6px; background: #f1eeff; font-style: normal; font-weight: 600; }
    .demo-scene .fr.phone { display: flex; flex-direction: column; justify-content: flex-end; gap: 4px; width: 120px; height: 210px; padding: 14px; color: #1e1a3a; background: linear-gradient(#f1eeff, #fff 55%); }
    .demo-scene .fr.phone b { font-size: 16px; font-weight: 700; line-height: 20px; }
    .demo-scene .fr.phone small { color: #6b6880; font-size: 10px; line-height: 13px; }
    .demo-scene .fr.phone em { margin-top: 6px; padding: 6px 0; border-radius: 6px; background: #6a5cff; color: #fff; font-style: normal; font-weight: 600; text-align: center; }
    .demo-color-frames .g0 { --c: oklch(.8 .15 25); } .demo-color-frames .g1 { --c: oklch(.8 .15 60); } .demo-color-frames .g2 { --c: oklch(.8 .15 95); }
    .demo-color-frames.at-3 .g0 { --c: oklch(.83 .15 345); } .demo-color-frames.at-3 .g1 { --c: oklch(.74 .15 18); } .demo-color-frames.at-3 .g2 { --c: oklch(.83 .15 52); }
    .demo-color-frames[data-mode="light"] .g0 { --c: oklch(.62 .17 25); } .demo-color-frames[data-mode="light"] .g1 { --c: oklch(.62 .17 60); } .demo-color-frames[data-mode="light"] .g2 { --c: oklch(.62 .17 95); }
    .demo-color-frames.at-3[data-mode="light"] .g0 { --c: oklch(.65 .17 345); } .demo-color-frames.at-3[data-mode="light"] .g1 { --c: oklch(.56 .17 18); } .demo-color-frames.at-3[data-mode="light"] .g2 { --c: oklch(.65 .17 52); }

    /* A selected image and the image bar */
    .demo-scene .pic { position: absolute; left: 110px; top: 46px; width: 260px; height: 146px; }
    .demo-scene .pic canvas { position: absolute; inset: 0; display: block; width: 100%; height: 100%; }
    .demo-scene .sel { position: absolute; inset: 0; box-shadow: 0 0 0 1px var(--brand); }
    .demo-scene .sel b { position: absolute; width: 8px; height: 8px; margin: -4px; border: 1px solid var(--brand); border-radius: 2px; background: #fff; }
    .demo-scene .sel b:nth-child(1) { left: 0; top: 0; } .demo-scene .sel b:nth-child(2) { right: 0; top: 0; margin-right: -4px; }
    .demo-scene .sel b:nth-child(3) { left: 0; bottom: 0; margin-bottom: -4px; } .demo-scene .sel b:nth-child(4) { right: 0; bottom: 0; margin: 0 -4px -4px 0; }
    .demo-scene .dims { position: absolute; left: 50%; top: calc(100% + 8px); padding: 0 4px; border-radius: 3px; background: var(--brand); color: #fff; font-variant-numeric: tabular-nums; white-space: nowrap; transform: translateX(-50%); }
    .demo-scene .bar { position: absolute; left: 240px; top: 216px; display: flex; align-items: center; gap: 4px; height: 40px; padding: 8px; border-radius: 13px; background: var(--bg); color: var(--text); box-shadow: 0 3px 8px rgb(0 0 0 / .35), 0 0 0 .5px rgba(127, 127, 127, .3); font-weight: 500; white-space: nowrap; transform: translateX(-50%); transition: opacity 120ms; }
    .demo-scene .bar .b { display: flex; flex: none; align-items: center; height: 24px; padding-right: 8px; border-radius: 5px; }
    .demo-scene .bar .b svg { margin: 4px; }
    .demo-scene .bar .b.icon { justify-content: center; width: 24px; padding: 0; }
    .demo-scene .bar .b.done { padding: 0 8px; }
    .demo-scene .bar .div { align-self: stretch; width: 1px; margin: 0 4px; background: var(--border); }
    .demo-scene .bar .hint { padding: 0 8px 0 4px; color: var(--text-secondary); }
    .demo-scene .bar .seg { display: flex; padding: 2px; border-radius: 6px; background: var(--bg-secondary); }
    .demo-scene .bar .seg span { height: 20px; padding: 0 8px; border-radius: 4px; color: var(--text-secondary); line-height: 20px; font-variant-numeric: tabular-nums; transition: background-color 120ms, color 120ms; }
    .demo-scene .bar .seg .on { background: var(--bg); color: var(--text); box-shadow: 0 0 0 1px var(--border); }
    .demo-scene .bar .field { display: flex; align-items: center; gap: 6px; padding-left: 4px; color: var(--text-secondary); }
    .demo-scene .bar .field i { width: 40px; height: 24px; padding: 0 6px; border-radius: 5px; background: var(--bg-secondary); color: var(--text); font-style: normal; line-height: 24px; }

    /* Ligma's home page (home.html) */
    .demo-scene .home { display: flex; font-size: 13px; line-height: 20px; }
    .demo-scene .home aside { flex: none; width: 240px; border-right: 1px solid var(--border); background: var(--bg); }
    .demo-scene .acct { display: flex; align-items: center; gap: 8px; height: 48px; padding: 0 16px; border-bottom: 1px solid var(--border); font-weight: 550; transition: background-color 120ms; }
    .demo-scene .acct b { flex: 1; font-weight: 550; }
    .demo-scene .acct > svg { color: var(--text-secondary); }
    .demo-scene .bell { position: relative; display: grid; place-items: center; width: 28px; height: 28px; margin-left: 8px; color: var(--text-secondary); }
    .demo-scene .bell em { position: absolute; right: 1px; top: 0; min-width: 14px; height: 14px; padding: 0 3px; border-radius: 7px; background: var(--brand); color: #fff; font: 600 9px/14px "Inter", "Segoe UI", sans-serif; font-style: normal; text-align: center; }
    .demo-scene .av { display: grid; flex: none; place-items: center; width: 24px; height: 24px; border-radius: 50%; background: var(--av); color: #fff; font: 600 11px/1 "Inter", "Segoe UI", sans-serif; font-style: normal; }
    .demo-scene .tree { padding: 8px 0; }
    .demo-scene .nav { display: flex; align-items: center; gap: 8px; height: 32px; margin: 0 8px; padding: 0 8px; border-radius: 5px; white-space: nowrap; }
    .demo-scene .nav svg { color: var(--text-secondary); }
    .demo-scene .nav small { margin-left: auto; color: var(--text-secondary); font-size: 11px; }
    .demo-scene .nav.on { background: var(--d-sel); font-weight: 550; }
    .demo-scene .nav.on svg { color: var(--text); }
    .demo-scene .nav.find { color: var(--text-secondary); }
    .demo-scene kbd { display: inline-flex; align-items: center; height: 16px; margin-left: auto; padding: 0 4px; border-radius: 4px; background: var(--bg); box-shadow: inset 0 0 0 1px var(--border), inset 0 -1px 0 var(--border); color: var(--text-secondary); font: 450 11px/16px "Inter", "Segoe UI", sans-serif; }
    .demo-scene .home .main { position: relative; flex: 1; min-width: 0; padding: 0 0 0 32px; }
    .demo-scene .home h4 { margin: 0; padding: 14px 0; font-size: 13px; font-weight: 550; line-height: 20px; }
    .demo-scene .chips { display: inline-flex; gap: 2px; padding: 2px; border-radius: 6px; background: var(--bg-secondary); font-size: 11px; line-height: 24px; }
    .demo-scene .chips span { padding: 0 8px; border-radius: 4px; color: var(--text-secondary); }
    .demo-scene .chips .on { background: var(--bg); color: var(--text); }
    .demo-scene .home h5 { display: flex; align-items: center; gap: 6px; height: 36px; margin: 12px 0 0 -6px; font-size: 13px; font-weight: 550; line-height: 20px; }
    .demo-scene .home h5 > svg { color: var(--text-secondary); }
    .demo-scene .home h5 small { color: var(--text-secondary); font-size: 11px; font-weight: 450; }
    .demo-scene .home h5 .all { display: flex; align-items: center; gap: 2px; margin: 0 24px 0 auto; color: var(--text-secondary); font-size: 11px; font-weight: 450; }
    .demo-scene .home .cards { display: flex; gap: 20px; margin-top: 8px; }
    .demo-scene .thumb { position: relative; flex: none; overflow: hidden; border-radius: 6px; background: var(--d-canvas); }
    .demo-scene .thumb::after { content: ""; position: absolute; inset: 0; border-radius: inherit; box-shadow: inset 0 0 0 1px var(--border); }
    .demo-scene .pin { position: absolute; right: 6px; top: 6px; z-index: 1; display: grid; place-items: center; width: 22px; height: 22px; border-radius: 5px; background: var(--bg); color: #ffc107; }
    .demo-scene .pin svg { fill: #ffc107; stroke: #e0a400; width: 14px; height: 14px; }
    .demo-scene .cn { display: flex; align-items: center; gap: 8px; margin-top: 8px; font-weight: 550; white-space: nowrap; }
    .demo-scene .cm { padding-left: 24px; color: var(--text-secondary); font-size: 11px; line-height: 16px; white-space: nowrap; }
    .demo-scene .g { display: grid; flex: none; place-items: center; width: 16px; height: 16px; border-radius: 4px; background: #0d99ff; color: #fff; }
    .demo-scene .g.board { background: #9747ff; }
    .demo-scene .g svg { width: 12px; height: 12px; }
    .demo-scene .faces { position: relative; z-index: 1; display: flex; justify-content: flex-end; height: 0; padding: 0 8px; top: -32px; }
    .demo-scene .face { display: grid; place-items: center; width: 24px; height: 24px; border-radius: 50%; background: var(--av); box-shadow: 0 0 0 2px var(--bg); color: #fff; font: 600 10px/1 "Inter", "Segoe UI", sans-serif; font-style: normal; }
    .demo-scene .msep { display: block; height: 1px; margin: 8px -8px; background: var(--d-menu-line); }
    .demo-scene .mi { display: flex; align-items: center; height: 24px; padding: 0 16px 0 8px; border-radius: 5px; font-size: 11px; line-height: 16px; white-space: nowrap; }
    .demo-scene .mic { display: grid; place-items: center; width: 24px; height: 24px; margin: 0 4px 0 -4px; }
    .demo-scene .mi .arrow { margin-left: auto; opacity: .55; }
    .demo-scene .acard { display: flex; flex-direction: column; align-items: center; gap: 2px; padding: 12px 8px 4px; font-size: 11px; line-height: 16px; text-align: center; }
    .demo-scene .acard .av { width: 40px; height: 40px; margin-bottom: 6px; font-size: 16px; }
    .demo-scene .acard b { font-weight: 600; }
    .demo-scene .acard span { color: var(--text-secondary); }
    .demo-scene .blur { filter: blur(4px); transition: filter 160ms cubic-bezier(.16, 1, .3, 1); }
    .demo-scene .ah { display: flex; align-items: center; gap: 8px; height: 48px; padding: 0 8px 0 16px; border-bottom: 1px solid var(--border); font-size: 11px; }
    .demo-scene .ah b { font-size: 13px; font-weight: 550; line-height: 20px; }
    .demo-scene .ah > .blur { color: var(--text-secondary); }
    .demo-scene .ah .x { display: grid; place-items: center; width: 28px; height: 28px; margin-left: auto; color: var(--text-secondary); }
    .demo-scene .ab { display: grid; grid-template-columns: 184px minmax(0, 1fr); height: calc(100% - 48px); }
    .demo-scene .an { display: flex; flex-direction: column; gap: 2px; padding: 8px 0; border-right: 1px solid var(--border); font-size: 13px; line-height: 20px; }
    .demo-scene .an .nav.on { box-shadow: inset 0 0 0 1px var(--brand); }
    .demo-scene .ac { padding: 4px 24px; font-size: 11px; line-height: 16px; }
    .demo-scene .aprof { display: flex; align-items: center; gap: 16px; padding: 20px 0 16px; border-bottom: 1px solid var(--border); }
    .demo-scene .av.big { width: 56px; height: 56px; font-size: 22px; }
    .demo-scene .id { display: flex; flex: 1; flex-direction: column; min-width: 0; }
    .demo-scene .id b { font-size: 13px; font-weight: 600; line-height: 20px; }
    .demo-scene .id span { align-self: flex-start; color: var(--text-secondary); }
    .demo-scene .btn { display: inline-flex; flex: none; align-items: center; gap: 4px; height: 28px; padding: 0 10px; border-radius: 5px; box-shadow: inset 0 0 0 1px var(--border); font-weight: 550; white-space: nowrap; }
    .demo-scene .srow { display: flex; align-items: center; gap: 16px; min-height: 56px; padding: 10px 0; border-bottom: 1px solid var(--border); }
    .demo-scene .sl { display: flex; flex: 1; flex-direction: column; align-items: flex-start; min-width: 0; }
    .demo-scene .sl small { color: var(--text-secondary); font-size: 11px; }
    .demo-scene .sl span { font-size: 13px; line-height: 20px; }

    /* Settings' switch */
    .demo-scene .sw { position: relative; flex: none; width: 28px; height: 16px; border-radius: 8px; background: var(--d-switch); transition: background-color 120ms ease-out, opacity 200ms; }
    .demo-scene .sw::before { content: ""; position: absolute; left: 2px; top: 2px; width: 12px; height: 12px; border-radius: 50%; background: #fff; box-shadow: 0 1px 2px rgba(0, 0, 0, .25); transition: transform 160ms cubic-bezier(.2, .9, .3, 1); }
    .demo-scene .sw.on { background: var(--brand); }
    .demo-scene .sw.on::before { transform: translateX(12px); }

    /* The loading screen's logo (loading_logo.rs) */
    .demo-scene .logo { position: relative; width: 22px; height: 32px; }
    .demo-scene .logo div { position: absolute; }
    .demo-scene .logo :is(.top, .middle, .cap, .span, .rest, .end, .divide, .boundary) { animation: 4s infinite; }
    .demo-scene .logo :is(.cap, .span, .rest, .end, .divide, .boundary) { animation-timing-function: cubic-bezier(.12, 0, .39, 0); }
    .demo-scene .logo :is(.top, .middle) { width: 12px; height: 12px; border: 2px solid currentColor; animation-timing-function: cubic-bezier(.33, 1, .68, 1); }
    .demo-scene .logo .top { left: 0; top: 0; border-radius: 6px 6px 0 6px; transform-origin: right bottom; animation-name: demo-logo-top; }
    .demo-scene .logo .middle { left: 0; top: 10px; border-radius: 6px 0 0 6px; transform-origin: right center; animation-name: demo-logo-middle; }
    .demo-scene .logo .row { left: 0; top: 20px; width: 22px; height: 12px; }
    .demo-scene .logo :is(.cap, .arc) { width: 6px; height: 12px; border: 2px solid currentColor; border-right: 0; border-radius: 6px 0 0 6px; }
    .demo-scene .logo .cap { left: 0; animation-name: demo-logo-cap; }
    .demo-scene .logo :is(.span, .rest) { left: 6px; height: 12px; border-block: 2px solid currentColor; }
    .demo-scene .logo .span { width: 10px; opacity: 0; animation-name: demo-logo-span; }
    .demo-scene .logo .rest { width: 6px; animation-name: demo-logo-rest; }
    .demo-scene .logo .end { left: 16px; width: 6px; height: 12px; border: 2px solid currentColor; border-left: 0; border-radius: 0 6px 6px 0; animation-name: demo-logo-end; }
    .demo-scene .logo .divide { left: 0; width: 22px; height: 12px; border-radius: 6px; overflow: hidden; animation-name: demo-logo-divide; }
    .demo-scene .logo .boundary { left: 0; width: 22px; height: 12px; animation-name: demo-logo-boundary; }
    .demo-scene .logo .line { left: 10px; width: 2px; height: 12px; background: currentColor; }
    .demo-scene .logo .arc { left: 10px; }
    @keyframes demo-logo-cap { 0%, 10%, 20%, 80%, 90%, 100% { transform: translateX(5px); } 5%, 15%, 25%, 75%, 85%, 95% { transform: translateX(0); } }
    @keyframes demo-logo-end { 0%, 10%, 20%, 80%, 90%, 100% { transform: translateX(-5px); } 5%, 15%, 25%, 75%, 85%, 95% { transform: translateX(0); } }
    @keyframes demo-logo-divide { 0%, 10%, 20%, 80%, 90%, 100% { transform: scaleX(.5); } 5%, 15%, 25%, 75%, 85%, 95% { transform: scaleX(1); } }
    @keyframes demo-logo-span { 0%, 10%, 20%, 80%, 90%, 100% { transform: scaleX(.1); } 5%, 15%, 25%, 75%, 85%, 95% { transform: scaleX(1); } 0%, 25%, 75%, 100% { opacity: 1; } 25.1%, 74.9% { opacity: 0; } }
    @keyframes demo-logo-rest { 0%, 25%, 75%, 100% { opacity: 0; } 25.1%, 74.9% { opacity: 1; } }
    @keyframes demo-logo-boundary { 0%, 10.1%, 20.1%, 80.1%, 90.1% { transform: translateX(-9px); } 5%, 15%, 25%, 75%, 85%, 95% { transform: translateX(0); } 10%, 20%, 80%, 90%, 100% { transform: translateX(9px); } }
    @keyframes demo-logo-middle { 0%, 22%, 78%, 100% { transform: scaleX(.01); opacity: 0; } 22.1%, 77.9% { opacity: 1; } 28% { transform: scaleX(1); } 72% { transform: scaleX(1); animation-timing-function: cubic-bezier(.32, 0, .67, 0); } }
    @keyframes demo-logo-top { 0%, 26%, 74%, 100% { transform: scale(.01); opacity: 0; } 26.1%, 73.9% { opacity: 1; } 32% { transform: scale(1); } 68% { transform: scale(1); animation-timing-function: cubic-bezier(.32, 0, .67, 0); } }

    /* The sample files */
    .demo-scene .art { position: relative; overflow: hidden; }
    .demo-scene .art > div { position: absolute; left: 0; top: 0; width: 400px; height: 225px; transform-origin: 0 0; }
    .demo-scene .landing { background: #f4f1ff; color: #1e1a3a; font-family: "Inter", "Segoe UI", sans-serif; }
    .demo-scene .landing .lg { position: absolute; left: 24px; top: 20px; width: 16px; height: 16px; border-radius: 4px; background: #6a5cff; }
    .demo-scene .landing .brand { position: absolute; left: 48px; top: 18px; font-size: 14px; font-weight: 600; line-height: 20px; }
    .demo-scene .landing .links { position: absolute; left: 220px; top: 20px; display: flex; gap: 14px; color: #5b5872; font-size: 10px; }
    .demo-scene .landing .cta { position: absolute; right: 24px; top: 14px; padding: 5px 10px; border-radius: 6px; background: #6a5cff; color: #fff; font-size: 10px; font-style: normal; font-weight: 600; }
    .demo-scene .landing h4 { position: absolute; left: 24px; top: 62px; margin: 0; font-size: 30px; font-weight: 700; letter-spacing: -.02em; line-height: 32px; }
    .demo-scene .landing p { position: absolute; left: 24px; top: 136px; margin: 0; color: #6b6880; font-size: 10px; }
    .demo-scene .landing .go { position: absolute; left: 24px; top: 162px; padding: 7px 14px; border-radius: 6px; background: #6a5cff; color: #fff; font-size: 10px; font-style: normal; font-weight: 600; }
    .demo-scene .landing :is(.c1, .c2, .c3) { position: absolute; width: 120px; height: 120px; border-radius: 50%; mix-blend-mode: multiply; }
    .demo-scene .landing .c1 { left: 214px; top: 64px; background: #8b7dff; }
    .demo-scene .landing .c2 { left: 272px; top: 64px; background: #ffa27f; }
    .demo-scene .landing .c3 { left: 244px; top: 132px; background: #6fd9b0; }
    .demo-scene .icons { display: grid; grid-template-columns: repeat(8, 1fr); align-content: center; gap: 18px 0; padding: 0 28px; background: #fff; color: #1e1e1e; }
    .demo-scene .icons span { display: grid; place-items: center; }
    .demo-scene .bank { display: flex; gap: 14px; padding: 18px 22px; background: #1d1a33; font-family: "Inter", "Segoe UI", sans-serif; }
    .demo-scene .bank .phone { display: flex; flex: 1; flex-direction: column; gap: 8px; padding: 12px; border-radius: 8px; background: #2a2648; color: #fff; font-size: 9px; }
    .demo-scene .bank .phone b { margin: -12px -12px 2px; padding: 10px 12px; border-radius: 8px 8px 0 0; background: #6a5cff; font-size: 11px; }
    .demo-scene .bank .phone span { display: flex; align-items: center; gap: 6px; }
    .demo-scene .bank .phone span i { width: 10px; height: 10px; border-radius: 50%; background: hsl(var(--h) 70% 65%); }
    .demo-scene .bank .phone span em { margin-left: auto; font-style: normal; opacity: .7; }
    .demo-scene .bank .pay { margin-top: auto; padding: 5px; border-radius: 5px; background: #6a5cff; font-style: normal; text-align: center; }
    .demo-scene .board { background: #f7f3ea radial-gradient(#d8d2c4 1px, transparent 1.4px) 0 0 / 16px 16px; }
    .demo-scene .board .sticky { position: absolute; width: 96px; height: 96px; padding: 10px; background: var(--s); box-shadow: 0 2px 4px rgba(0, 0, 0, .1); color: #1e1e1e; font-size: 13px; font-style: normal; font-weight: 500; }
    .demo-scene .board .tag { position: absolute; left: 40px; top: 18px; padding: 3px 8px; border-radius: 5px; background: #9747ff; color: #fff; font-size: 11px; }

    /* Settings' sidebar and search (settings.html) */
    .demo-scene .snav { position: absolute; left: 0; top: 39px; bottom: 0; display: flex; flex-direction: column; gap: 2px; width: 184px; padding: 8px; border-right: 1px solid var(--border); }
    .demo-scene .snav .find { margin-bottom: 6px; }
    .demo-scene .snav .pg { display: flex; flex: none; align-items: center; gap: 8px; height: 28px; padding: 0 8px; border-radius: 5px; color: var(--text-secondary); white-space: nowrap; }
    .demo-scene .snav .pg.on { background: var(--bg-secondary); color: var(--text); font-weight: 550; }
    .demo-scene .snav .rule { flex: none; height: 1px; margin: 4px 8px; background: var(--border); }
    .demo-scene .find { display: flex; flex: none; align-items: center; height: 28px; border: 1px solid transparent; border-radius: 5px; background: var(--bg-secondary); color: var(--text-secondary); transition: border-color 160ms; }
    .demo-scene .find > svg { margin-left: 5px; }
    .demo-scene .find .q { display: flex; flex: 1; align-items: center; min-width: 0; height: 100%; padding: 0 4px; white-space: nowrap; }
    .demo-scene .find .typed { display: flex; color: var(--text); }
    .demo-scene .find .typed b { display: inline-block; max-width: 0; overflow: hidden; font-weight: 450; }
    .demo-scene .find .caret { flex: none; width: 1px; height: 14px; background: var(--brand); opacity: 0; }
    .demo-scene .find .clear { display: grid; flex: none; place-items: center; width: 22px; height: 22px; margin-right: 2px; opacity: 0; transition: opacity 160ms; }

    /* Figma's bottom toolbar */
    .demo-scene .toolbar { position: absolute; left: 240px; top: 216px; display: flex; align-items: center; height: 40px; padding: 4px; border-radius: 13px; background: var(--bg); box-shadow: 0 3px 8px rgb(0 0 0 / .35), 0 0 0 .5px rgba(127, 127, 127, .3); transform: translateX(-50%); }
    .demo-scene .toolbar .tool { display: grid; place-items: center; width: 32px; height: 32px; border-radius: 5px; transition: background-color 120ms, color 120ms; }
    .demo-scene .toolbar .tool.on { background: var(--brand); color: #fff; }
    .demo-scene .toolbar .tool > span { display: grid; place-items: center; }
    .demo-scene .toolbar .more { display: grid; place-items: center; width: 16px; height: 32px; color: var(--text-secondary); }
    @keyframes demo-spin { to { transform: rotate(360deg); } }
    @keyframes demo-shimmer { from { background-position: 150% 0; } to { background-position: -50% 0; } }

    /* The pointer and its click */
    .demo-pointer { position: absolute; left: 0; top: 0; z-index: 10; transition-property: transform; transition-timing-function: var(--demo-ease); }
    .demo-pointer svg { position: relative; filter: drop-shadow(0 1px 1px rgba(0, 0, 0, .3)); transition: opacity 120ms; }
    .demo-brush { position: absolute; left: -12px; top: -12px; width: 24px; height: 24px; border-radius: 50%; box-shadow: 0 0 0 1.5px #fff, 0 0 2px 1.5px rgba(0, 0, 0, .6); opacity: 0; transition: opacity 120ms; }
    .demo-ripple { position: absolute; left: -9px; top: -9px; width: 18px; height: 18px; border-radius: 50%; background: color-mix(in srgb, var(--brand) 45%, transparent); opacity: 0; }
    .demo-scene[data-click] .demo-ripple { animation: demo-ripple 420ms var(--demo-ease); }
    .demo-scene[data-click] .demo-pointer svg { animation: demo-press 260ms var(--demo-ease); }

    /* Under the scene: the feature and what's happening, then the dots */
    .demo-caption { display: flex; gap: 12px; align-items: baseline; justify-content: space-between; min-height: 16px; padding: 8px 2px 0; font-size: 11px; line-height: 16px; }
    .demo-caption .demo-title { flex: none; font-weight: 550; }
    .demo-caption .demo-step { overflow: hidden; color: var(--text-secondary); text-align: right; white-space: nowrap; text-overflow: ellipsis; animation: demo-caption 320ms var(--demo-ease); }
    .demos .demo-arrow { position: absolute; top: calc(50% - 12px); z-index: 3; display: grid; place-items: center; width: 24px; min-width: 0; height: 24px; padding: 0; border: 0; border-radius: 50%; background: rgba(0, 0, 0, .42); color: #fff; opacity: 0; backdrop-filter: blur(8px); -webkit-backdrop-filter: blur(8px); transition: opacity 160ms var(--demo-ease), background-color 120ms; }
    .demos .demo-arrow:hover { background: rgba(0, 0, 0, .6); }
    .demos .demo-arrow:active { background: rgba(0, 0, 0, .7); }
    .demos .demo-prev { left: 8px; }
    .demos .demo-next { right: 8px; }
    .demos:hover .demo-arrow, .demos:focus-within .demo-arrow { opacity: 1; }
    .demo-dots { display: flex; justify-content: center; padding-top: 4px; }
    .demos .demo-dot { display: grid; place-items: center; width: auto; min-width: 0; height: 14px; padding: 0 2px; border: 0; border-radius: 4px; background: none; }
    .demos .demo-dot::before { content: ""; width: 6px; height: 6px; border-radius: 3px; background: var(--text); opacity: .22; transition: width 240ms var(--demo-ease), opacity 160ms; }
    .demos .demo-dot:hover { background: none; }
    .demos .demo-dot:hover::before { opacity: .45; }
    .demos .demo-dot[aria-selected="true"]::before { width: 14px; opacity: .8; }
    .demos .demo-dot:focus-visible { outline: 2px solid var(--brand); outline-offset: -1px; }
    .demos .demo-arrow:focus-visible { outline: 2px solid #fff; outline-offset: 1px; }
    @keyframes demo-drift { from { transform: translate(-4%, -3%) rotate(0deg); } to { transform: translate(4%, 3%) rotate(8deg); } }
    @keyframes demo-ripple { from { opacity: 1; transform: scale(.3); } to { opacity: 0; transform: scale(1.6); } }
    @keyframes demo-press { 50% { transform: scale(.8); } }
    @keyframes demo-caption { from { opacity: 0; transform: translateY(2px); } }
    @keyframes demo-blink { 50% { opacity: 0; } }
    @media (prefers-reduced-motion: reduce) {
      .demo-mesh { animation: none; }
      .demo-scene, .demo-scene * { transition: none !important; animation: none !important; }
      .demo-caption .demo-step { animation: none; }
    }`;

  // Each scene's CSS, scoped to it. `.at-<step>` is on the scene itself
  const scope = (id, selector) => (selector.startsWith(".at-") ? `.demo-${id}${selector}` : `.demo-${id} ${selector}`);
  // Tools and modes (Settings > Editor > Toolbar), drawn with the icons
  // the app shows: Figma's own, as a file reports them (toolbar.rs), Ligma's
  // lasso (lasso.rs), Settings' eye and Draw's pictures of its tools
  // Figma's own toolbar icons, 24px, as a file reports them (toolbar.rs)
  const FIGMA_ICON = {
    move: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" d="M4.586 4.586a2 2 0 0 1 2.005-.497l.14.05 13 5.107a2 2 0 0 1 1.267 1.779v.159a2 2 0 0 1-1.26 1.782l-.15.053-5.024 1.545-1.545 5.024a2 2 0 0 1-1.677 1.398l-.158.012a2 2 0 0 1-1.938-1.267l-5.107-13a2 2 0 0 1 .447-2.145m1.78.484a1 1 0 0 0-1.073.223l-.097.112a1 1 0 0 0-.127.96l5.108 13a1 1 0 0 0 .811.628l.158.006a1 1 0 0 0 .859-.558l.058-.147 1.7-5.53 5.531-1.701a1 1 0 0 0 .687-.76l.018-.157a1 1 0 0 0-.492-.9l-.142-.069z"/></svg>',
    frame: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" fill-rule="evenodd" d="M7.5 4a.5.5 0 0 0-.5.5V7H4.5a.5.5 0 0 0 0 1H7v8H4.5a.5.5 0 0 0 0 1H7v2.5a.5.5 0 0 0 1 0V17h8v2.5a.5.5 0 0 0 1 0V17h2.5a.5.5 0 0 0 0-1H17V8h2.5a.5.5 0 0 0 0-1H17V4.5a.5.5 0 0 0-1 0V7H8V4.5a.5.5 0 0 0-.5-.5M16 8H8v8h8z" clip-rule="evenodd"/></svg>',
    rect: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" fill-rule="evenodd" d="M18 5H6a1 1 0 0 0-1 1v12a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V6a1 1 0 0 0-1-1M6 4a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V6a2 2 0 0 0-2-2z" clip-rule="evenodd"/></svg>',
    pen: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" d="M4.886 3.21a1 1 0 0 1 .812-.19l7.698 1.56.338.076a7.67 7.67 0 0 1 5.806 7.266v.346l-.008.329 1.197 1.197a1 1 0 0 1 0 1.414l-5.523 5.522a1 1 0 0 1-1.413 0l-1.198-1.197-.328.008a7.67 7.67 0 0 1-7.612-5.806l-.077-.338L3.02 5.7a1 1 0 0 1 .274-.906l1.5-1.5zm.674 9.99a6.666 6.666 0 0 0 6.383 5.342h.3l.756-.018 1.5 1.5 5.523-5.522-1.5-1.5.018-.756a6.67 6.67 0 0 0-5.048-6.619l-.295-.066L5.5 4l-.396.397 5.16 5.16A3 3 0 0 1 12 9.001 3.001 3.001 0 0 1 12 15a3 3 0 0 1-2.444-4.737l-5.16-5.16L4 5.5zM12 10.001a2 2 0 0 0-2 2l.01.204a2 2 0 0 0 1.786 1.785L12 14a2 2 0 0 0 1.989-1.795l.01-.204a2 2 0 0 0-1.795-1.99z"/></svg>',
    pencil: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" fill-rule="evenodd" d="M4.008 5.124a1 1 0 0 1 1.116-1.116l3.66.457-.124.992-2.636-.329L5 5l.128 1.024.33 2.636a1 1 0 0 0 .285.583l7.403 7.403 3.5-3.5-7.403-7.403a1 1 0 0 0-.583-.286l.124-.992a2 2 0 0 1 1.166.57l9.55 9.55a2 2 0 0 1 0 2.83L17.414 19.5a2 2 0 0 1-2.828 0l-9.55-9.55a2 2 0 0 1-.57-1.166zm13.346 8.73-3.5 3.5 1.439 1.439a1 1 0 0 0 1.414 0l2.086-2.086a1 1 0 0 0 0-1.414z" clip-rule="evenodd"/></svg>',
    text: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" fill-rule="evenodd" d="M4 5.5a.5.5 0 0 1 .5-.5h14a.5.5 0 0 1 .5.5v3a.5.5 0 0 1-1 0V6h-6v12h2.5a.5.5 0 0 1 0 1h-6a.5.5 0 0 1 0-1H11V6H5v2.5a.5.5 0 0 1-1 0z" clip-rule="evenodd"/></svg>',
    code: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" d="M9.5 4a.5.5 0 0 1 0 1H8a2 2 0 0 0-2 2v3a.5.5 0 0 1-.146.354L4.207 12l1.647 1.646A.5.5 0 0 1 6 14v3a2 2 0 0 0 2 2h1.5a.5.5 0 0 1 0 1H8a3 3 0 0 1-3-3v-2.793l-1.854-1.854a.5.5 0 0 1 0-.707L5 9.794V7a3 3 0 0 1 3-3zM16 4a3 3 0 0 1 3 3v2.793l1.854 1.854a.5.5 0 0 1 0 .707L19 14.207V17a3 3 0 0 1-3 3h-1.5a.5.5 0 0 1 0-1H16a2 2 0 0 0 2-2v-3a.5.5 0 0 1 .146-.354L19.793 12l-1.646-1.646A.5.5 0 0 1 18 10V7a2 2 0 0 0-2-2h-1.5a.5.5 0 0 1 0-1z"/></svg>',
    comment: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" d="M12.5 3a8.5 8.5 0 0 1 0 17H7.09c-.89 0-1.39 0-1.767-.121l-.154-.06a2 2 0 0 1-.906-.828l-.082-.16c-.136-.297-.17-.657-.178-1.248L4 16.909V11.5A8.5 8.5 0 0 1 12.5 3m0 1A7.5 7.5 0 0 0 5 11.5v5.41c0 .523 0 .861.02 1.12.018.247.05.34.07.385a1 1 0 0 0 .495.494c.045.02.138.053.386.072.258.019.596.019 1.12.019H12.5a7.5 7.5 0 0 0 0-15"/></svg>',
    actions: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" d="M9 13a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2zm7.5 0a.5.5 0 0 1 .5.5V16h2.5a.5.5 0 0 1 0 1H17v2.5a.5.5 0 0 1-1 0V17h-2.5a.5.5 0 0 1 0-1H16v-2.5a.5.5 0 0 1 .5-.5M6 14a1 1 0 0 0-1 1v3a1 1 0 0 0 .897.995L6 19h3a1 1 0 0 0 1-1v-3a1 1 0 0 0-1-1zm.87-10.275a1 1 0 0 1 1.337.068l3 3a1 1 0 0 1 0 1.414l-3 3a1 1 0 0 1-1.414 0l-3-3a1 1 0 0 1 0-1.414l3-3zM16.5 4a3.5 3.5 0 1 1 0 7 3.5 3.5 0 0 1 0-7m-12 3.5 3 3 3-3-3-3zm12-2.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5"/></svg>',
    draw: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" fill-rule="evenodd" d="M13.407 5.06c.61-.123 1.227-.079 1.657.343l.135.15c.277.361.316.79.208 1.204-.115.44-.397.887-.734 1.314-.68.86-1.74 1.829-2.748 2.76-1.031.952-2.01 1.867-2.606 2.662-.3.4-.466.724-.517.97-.044.21-.003.34.12.46l.065.052c.072.044.167.062.313.039.217-.034.505-.155.866-.378.72-.445 1.561-1.183 2.445-1.966.862-.763 1.768-1.571 2.57-2.076.4-.252.817-.457 1.221-.527.427-.074.87.002 1.223.346l.102.112c.22.271.296.593.266.918-.032.344-.183.684-.364.993-.363.617-.963 1.296-1.515 1.922-.574.651-1.1 1.251-1.403 1.767-.151.257-.218.449-.23.581-.01.106.012.163.072.22l.054.04c.074.038.214.062.474-.031.356-.128.853-.456 1.465-1.1a.5.5 0 0 1 .725.687c-.666.702-1.291 1.153-1.853 1.354-.535.192-1.08.173-1.485-.163l-.08-.071a1.23 1.23 0 0 1-.369-1.03c.033-.344.183-.684.364-.993.363-.617.964-1.297 1.516-1.923.574-.651 1.1-1.25 1.402-1.766.152-.258.22-.449.232-.581.007-.08-.004-.132-.035-.177l-.038-.045c-.07-.068-.162-.108-.353-.075-.213.037-.5.161-.858.388-.717.451-1.555 1.194-2.44 1.978-.862.764-1.774 1.57-2.584 2.07-.404.249-.826.45-1.237.514-.38.06-.767 0-1.095-.247l-.136-.118c-.402-.394-.502-.887-.399-1.38.097-.46.367-.923.696-1.363.663-.885 1.718-1.865 2.728-2.798 1.033-.954 2.023-1.862 2.642-2.645.31-.393.489-.71.55-.946.04-.152.028-.246-.017-.32l-.057-.069c-.082-.08-.284-.172-.76-.076-.468.094-1.091.352-1.863.803-1.537.898-3.552 2.496-5.893 4.786a.5.5 0 0 1-.699-.715c2.37-2.319 4.45-3.98 6.087-4.935.815-.476 1.55-.794 2.17-.92" clip-rule="evenodd"/></svg>',
    design: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" d="M12.11 13.956c-.44-1.121.618-2.23 1.738-1.885l.108.038 4.15 1.63.115.051c1.136.556 1.027 2.254-.218 2.637l-1.205.372-.37 1.205c-.397 1.29-2.196 1.356-2.689.102zm1.48-.916a.425.425 0 0 0-.55.55l1.63 4.15c.138.35.618.356.775.038l.027-.068.526-1.711 1.711-.527a.425.425 0 0 0 .031-.802zM16.5 6A1.5 1.5 0 0 1 18 7.5v1a1.5 1.5 0 0 1-1.5 1.5H10v6.5A1.5 1.5 0 0 1 8.5 18h-1A1.5 1.5 0 0 1 6 16.5v-9A1.5 1.5 0 0 1 7.5 6zM7 16.5a.5.5 0 0 0 .5.5h1a.5.5 0 0 0 .5-.5V15h-.5a.5.5 0 0 1 0-1H9v-1h-.5a.5.5 0 0 1 0-1H9v-2H7zM7.5 7a.5.5 0 0 0-.5.5V9h2V7zM10 9h2v-.5a.5.5 0 0 1 1 0V9h1v-.5a.5.5 0 0 1 1 0V9h1.5a.5.5 0 0 0 .5-.5v-1a.5.5 0 0 0-.5-.5H10z"/></svg>',
    motion: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" fill-rule="evenodd" d="M10.94 5.44a1.5 1.5 0 0 1 2.12 0l5.502 5.5a1.5 1.5 0 0 1 0 2.121l-5.501 5.502a1.5 1.5 0 0 1-2.121 0l-5.502-5.502a1.5 1.5 0 0 1 0-2.121zm1.414.706a.5.5 0 0 0-.707 0l-5.501 5.501a.5.5 0 0 0 0 .707l5.5 5.502a.5.5 0 0 0 .707 0l5.502-5.502a.5.5 0 0 0 0-.707zm-1.207 2.001a.5.5 0 0 1 .707 0l3.5 3.5a.5.5 0 0 1 0 .707l-3.5 3.5a.5.5 0 1 1-.707-.707l3.146-3.146-3.146-3.147a.5.5 0 0 1 0-.707m-2 2a.5.5 0 0 1 .707 0l1.5 1.5a.5.5 0 0 1 0 .707l-1.5 1.5a.5.5 0 1 1-.707-.707l1.146-1.146-1.146-1.147a.5.5 0 0 1 0-.707" clip-rule="evenodd"/></svg>',
    dev: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" d="M13.631 6.018a.5.5 0 0 1 .367.513l-.016.1-3 11-.036.095a.5.5 0 0 1-.93-.358l3-11 .037-.095a.5.5 0 0 1 .578-.255M8.224 8.582a.501.501 0 0 1 .693.693l-.064.079L6.206 12l2.647 2.646a.5.5 0 1 1-.707.707l-3-3a.5.5 0 0 1 0-.707l3-3zm6.922.064a.5.5 0 0 1 .707 0l3 3a.5.5 0 0 1 0 .707l-3 3-.078.065a.5.5 0 0 1-.694-.693l.065-.079L17.792 12l-2.646-2.646a.5.5 0 0 1 0-.707"/></svg>',
    chevron: '<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" d="M13.647 10.647a.5.5 0 0 1 .707.707l-2.5 2.5a.5.5 0 0 1-.707 0l-2.5-2.5a.5.5 0 0 1 .707-.707l2.146 2.146z"/></svg>',
  };
  FIGMA_ICON.lasso = `<svg width="24" height="24" fill="none" viewBox="0 0 24 24"><path fill="var(--fpl-icon-color, var(--color-icon))" d="m10.197 17.884.33.06q.496.073.98.05a.5.5 0 0 1 .043 1 6 6 0 0 1-1.169-.062l-.393-.07-.097-.031a.501.501 0 0 1 .205-.958zm4.23-.859a.5.5 0 0 1 .534.846q-.667.422-1.377.694a.5.5 0 0 1-.357-.934 7 7 0 0 0 1.2-.606m-7.703-.582a.5.5 0 0 1 .63-.053l.077.065.126.124q.193.18.402.321l.29.186q.146.088.29.168a.5.5 0 0 1-.483.876 8 8 0 0 1-.328-.19l-.326-.21a4 4 0 0 1-.527-.422l-.163-.158-.062-.08a.5.5 0 0 1 .074-.627m10.105-1.63a.5.5 0 0 1 .726.68l-.231.291-.25.287q-.258.282-.526.541a.5.5 0 0 1-.695-.719q.245-.236.481-.496l.221-.254q.107-.127.204-.256zm-11.322-1.85a.5.5 0 0 1 .54.328l.025.098.062.376q.11.557.301 1.06a.5.5 0 0 1-.935.355 7.5 7.5 0 0 1-.347-1.224l-.071-.428-.004-.101a.5.5 0 0 1 .43-.464m13.012-1.264a.5.5 0 0 1 .429.563 6.3 6.3 0 0 1-.393 1.48.5.5 0 0 1-.93-.37 5.3 5.3 0 0 0 .331-1.245.5.5 0 0 1 .563-.428M5.46 9.622a.5.5 0 0 1 .944.332c-.166.47-.279.958-.342 1.448l-.022.099a.501.501 0 0 1-.97-.228l.065-.416a8 8 0 0 1 .325-1.235m12.753-.865c.287.434.5.922.631 1.443a.501.501 0 0 1-.97.244 3.7 3.7 0 0 0-.496-1.136l.418-.275zm-8.182-.42a.5.5 0 0 1 .47.877l-.277.191q-.14.099-.28.205l-.086.053a.5.5 0 0 1-.516-.85l.301-.221q.15-.107.299-.207zm7.49.278a.5.5 0 0 1 .692.142l-.835.551a.5.5 0 0 1 .143-.693m-9.706-2.28a.5.5 0 0 1 .538.838l-.286.242q-.413.376-.738.807a.5.5 0 1 1-.797-.604A7 7 0 0 1 7.73 6.39zm5.392 1.105.109.488a7 7 0 0 0-1.247.414l-.097.03a.501.501 0 0 1-.303-.947l.366-.15a8 8 0 0 1 1.063-.323zm1.943-.59.204.033q.605.112 1.129.363l.172.087.084.056a.5.5 0 0 1-.461.865l-.094-.04-.268-.126a3.6 3.6 0 0 0-.906-.248.5.5 0 0 1 .14-.99m-2.052.102a.5.5 0 0 1 .218.976zM10.62 5.001a.5.5 0 0 1 .25.946l-.094.036q-.374.099-.714.228l-.098.026a.5.5 0 0 1-.255-.962l.397-.137a9 9 0 0 1 .414-.122z"/></svg>`;
  const tlIcon = (name) => FIGMA_ICON[name];
  const tlArrow = `<i class="tc">${FIGMA_ICON.chevron}</i>`;
  const tlEye = '<i class="te"><svg width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="M1 6s1.8-3.5 5-3.5S11 6 11 6 9.2 9.5 6 9.5 1 6 1 6Z" stroke="currentColor"/><circle cx="6" cy="6" r="1.5" fill="currentColor"/></svg></i><i class="te shut"><svg width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="M2.6 3.6C1.6 4.6 1 6 1 6s1.8 3.5 5 3.5c.9 0 1.7-.3 2.4-.7M4.6 2.7c.4-.1.9-.2 1.4-.2C9.2 2.5 11 6 11 6s-.4.8-1.1 1.7M1.5 1.5l9 9" stroke="currentColor" stroke-linecap="round"/></svg></i>';
  // Draw's pen, brush and pencil: Figma's pictures, the tool and over it
  // its color
  const tlDrawn = (kind) => `<span class="drawn"><img src="draw-${kind}.svg" alt=""><img src="draw-${kind}-over.svg" alt=""></span>`;
  // A slot: its tool, its arrow if it's a group, and the eye at its top
  // left. `x` is where Settings puts it, left of the bar
  const tlSlot = (name, x, face, group = true) => `<span class="ts ts-${name}" style="left:${x}px"><i class="tt">${face}</i>${group ? tlArrow : ""}${tlEye}</span>`;
  const tlModes = (current, x) =>
    `<span class="tm" style="left:${x}px">${["draw", "design", "motion", "dev"].map((mode) => `<i class="mo mo-${mode}${mode === current ? " cur" : ""}">${tlIcon(mode)}</i>`).join("")}</span>`;
  const tlPen = `<span class="swap"><span class="was">${tlIcon("pen")}</span><span class="now">${tlIcon("pencil")}</span></span>`;

  DEMOS["toolbar-layout"] = {
    title: "Tools and modes",
    // Settings at the width it opens at, so the toolbar shows at its size
    size: [840, 468],
    steps: [
      { caption: "Your toolbar, in Settings > Editor", ms: 1500, at: [640, 330] },
      { caption: "Drag a tool to move it", ms: 650, at: [366, 222], move: 700 },
      { caption: "Drag a tool to move it", ms: 1000, along: "M366 222L309 222", move: 750 },
      { caption: "Drag a tool to move it", ms: 900 },
      { caption: "Hover one for its eye", ms: 700, at: [596, 224], move: 600 },
      { caption: "Hover one for its eye", ms: 600, at: [581, 209], move: 400 },
      { caption: "Hidden, it stays here greyed", ms: 1500, click: true },
      { caption: "Open a group for its tools", ms: 700, at: [448, 222], move: 700 },
      { caption: "Open a group for its tools", ms: 1000, click: true },
      { caption: "Hide one tool of the group", ms: 700, at: [418, 265], move: 600 },
      { caption: "The group shows the next one", ms: 1800, click: true },
      { caption: "Each mode has a toolbar of its own", ms: 700, at: [683, 222], move: 800 },
      { caption: "Each mode has a toolbar of its own", ms: 2600, click: true },
    ],
    html: `
      <div class="win tlwin">
        <div class="head">Settings<span class="shut">${ICON.close}</span></div>
        <nav class="snav">
          <div class="find">${ICON.search}<span class="q"><span class="ph">Search</span></span></div>
          <span class="pg">${ICON.general}General</span><span class="pg">${ICON.appearance}Appearance</span><span class="pg">${ICON.appIcon}App Icon</span><span class="pg">${ICON.tabs}Tabs &amp; Memory</span>
          <i class="rule"></i>
          <span class="pg on">${ICON.editor}Editor</span><span class="pg">${ICON.images}Images</span><span class="pg">${ICON.plugins}Plugins</span>
          <i class="rule"></i>
          <span class="pg">${ICON.ai}AI Tools</span><span class="pg">${ICON.discord}Discord</span>
        </nav>
        <div class="pt">Editor</div>
        <h5>Toolbar</h5>
        <div class="tlh"><b>Tools and modes</b><small>Click a mode in the switch to edit its toolbar. Drag to move tools and modes, and hover one and click its eye to hide it, or open a group to hide its tools one by one.</small><span class="treset">Reset</span></div>
        <div class="below"><div class="tlr"><span><b>Lasso fill</b><small>Under Pencil: draw around an area to fill it, like Procreate</small></span><i class="sw on"></i></div></div>
      </div>
      <div class="tstage"></div>
      <div class="tbar bd">
        ${tlSlot("move", 8, tlIcon("move"))}${tlSlot("frame", 65, tlIcon("frame"))}${tlSlot("rect", 122, tlIcon("rect"))}${tlSlot("pen", 179, tlPen)}${tlSlot("text", 236, tlIcon("text"))}${tlSlot("code", 293, tlIcon("code"))}${tlSlot("comment", 350, tlIcon("comment"), false)}${tlSlot("actions", 390, tlIcon("actions"), false)}
        <i class="dv" style="left:430px"></i>${tlModes("design", 439)}
      </div>
      <div class="tbar bw">
        ${tlSlot("dmove", 8, tlIcon("move"))}<i class="dv" style="left:65px"></i>
        <span class="dt" style="left:74px">${tlDrawn("pen")}${tlDrawn("brush")}${tlDrawn("pencil")}</span>
        <i class="dv" style="left:226px"></i>${tlSlot("dframe", 235, tlIcon("frame"))}${tlSlot("drect", 292, tlIcon("rect"))}${tlSlot("dtext", 349, tlIcon("text"))}${tlSlot("dcode", 406, tlIcon("code"))}${tlSlot("dcomment", 463, tlIcon("comment"), false)}${tlSlot("dactions", 503, tlIcon("actions"), false)}
        <i class="dv" style="left:543px"></i>${tlModes("draw", 552)}
      </div>
      <div class="ttray">
        <span class="trow r-pen"><i class="tt">${tlIcon("pen")}</i>${tlEye}<span>Pen</span></span>
        <span class="trow"><i class="tt">${tlIcon("pencil")}</i><span>Pencil</span></span>
        <span class="trow"><i class="tt">${tlIcon("lasso")}</i><span>Lasso fill</span><em>Ligma</em></span>
      </div>`,
    css: `
      .tlwin { left: 16px; top: 16px; width: 808px; height: 436px; }
      .tbar, .ttray { --color-icon: currentColor; }
      .head { position: relative; display: flex; align-items: center; height: 38px; padding-left: 16px; border-bottom: 1px solid var(--border); font-weight: 550; }
      .shut { position: absolute; right: 0; top: 0; display: grid; place-items: center; width: 46px; height: 38px; color: var(--text-secondary); }
      .pt { position: absolute; left: 201px; top: 52px; font-size: 13px; font-weight: 600; line-height: 20px; }
      h5 { position: absolute; left: 201px; top: 84px; margin: 0; font-size: 11px; font-weight: 550; line-height: 16px; }
      .tlh { position: absolute; left: 201px; top: 108px; width: 591px; }
      .tlh b, .tlr b { display: block; font-weight: 450; }
      .tlh small, .tlr small { display: block; max-width: 470px; margin-top: 1px; color: var(--text-secondary); font-size: 11px; }
      .treset { position: absolute; right: 0; top: 0; height: 24px; padding: 0 8px; border: 1px solid var(--border); border-radius: 5px; line-height: 22px; opacity: 0; transition: opacity 200ms; }
      .below { position: absolute; left: 185px; right: 0; top: 280px; padding-top: 6px; transition: transform 300ms ${EASE}; }
      .tlr { display: flex; align-items: center; gap: 16px; padding: 6px 16px; }
      .tlr > span { flex: 1; }

      .tstage { position: absolute; left: 217px; top: 178px; width: 591px; height: 88px; border-radius: 7px; background: var(--d-canvas); transition: height 300ms ${EASE}; }
      .tbar { position: absolute; top: 198px; height: 48px; border-radius: 13px; background: var(--bg); box-shadow: 0 3px 8px rgb(0 0 0 / .35), 0 0 0 .5px rgba(127, 127, 127, .3); transition: opacity 300ms ${EASE}; }
      .bd { left: 228px; width: 569px; }
      .bw { left: 171px; width: 682px; opacity: 0; transform: scale(.83); }
      .dv { position: absolute; top: 0; width: 1px; height: 48px; background: var(--border); }
      .ts { position: absolute; top: 8px; display: flex; gap: 1px; height: 32px; transition: transform 220ms ${EASE}; }
      .tt { display: grid; place-items: center; width: 32px; height: 32px; border-radius: 5px; transition: background-color 120ms, opacity 200ms; }
      .tc { display: grid; place-items: center; width: 16px; height: 32px; border-radius: 5px; transition: background-color 120ms, color 120ms; }
      .tc svg { flex: none; margin: 0 -4px; }
      .te { position: absolute; left: -5px; top: -5px; z-index: 1; display: grid; place-items: center; width: 17px; height: 17px; border-radius: 50%; background: var(--bg); box-shadow: 0 1px 3px rgba(0, 0, 0, .3), 0 0 0 1px var(--border); opacity: 0; transition: opacity 100ms; }
      .te.shut { display: none; }
      .swap { position: relative; display: grid; }
      .swap .now { position: absolute; inset: 0; opacity: 0; }
      .swap span { transition: opacity 200ms; }
      .tm { position: absolute; top: 8px; display: flex; gap: 2px; padding: 2px; border-radius: 5px; background: var(--bg-tertiary); }
      .mo { display: grid; place-items: center; width: 28px; height: 28px; border-radius: 3px; color: var(--text-secondary); transition: background-color 120ms, box-shadow 120ms; }
      .mo.cur { color: var(--text); }
      .mo.cur { background: var(--bg); box-shadow: 0 0 .5px rgba(0, 0, 0, .5), 0 1px 3px rgba(0, 0, 0, .4), inset 0 1px 0 rgba(255, 255, 255, .1); }
      .dt { position: absolute; top: 0; display: flex; width: 144px; height: 48px; overflow: hidden; }
      .dt .drawn { position: relative; flex: none; width: 48px; height: 68px; margin-top: 4px; }
      .dt .drawn img { position: absolute; left: 7px; top: 0; width: 34px; height: 68px; }

      .at-1 .ts-rect :is(.tt, .tc), .at-2 .ts-rect :is(.tt, .tc) { background: var(--hover); }
      .at-2 .ts-rect { z-index: 2; transform: translateX(-57px); transition: transform 750ms linear; }
      .at-2 .ts-rect .tt { background: var(--bg-secondary); box-shadow: 0 4px 12px rgba(0, 0, 0, .3), 0 1px 3px rgba(0, 0, 0, .25); }
      .at-2 .ts-frame { transform: translateX(57px); transition-delay: 300ms; }
      .at-3 .ts-rect :is(.tt, .tc) { background: none; box-shadow: none; }
      .at-3 .treset { opacity: 1; }
      .at-4 .ts-comment .tt { background: var(--hover); }
      .at-4 .ts-comment .te { opacity: 1; }
      .at-6 .ts-comment .te { display: none; }
      .at-6 .ts-comment .te.shut { display: grid; opacity: 1; }
      .at-6 .ts-comment .tt svg { opacity: .3; }
      .at-7 .ts-comment .te.shut { opacity: 0; }
      .at-7 .ts-comment .tt { background: none; }
      .at-7 .ts-pen .tc { background: var(--hover); }
      .at-8 .ts-pen :is(.tt, .tc) { background: var(--bg-secondary); }
      .at-8 .ts-pen .tc { color: var(--brand); }
      .at-8 .ts-pen .tc svg { transform: rotate(180deg); }
      .tc svg { transition: transform 150ms ${EASE}; }

      .ttray { position: absolute; left: 407px; top: 254px; display: flex; flex-direction: column; gap: 2px; width: 176px; padding: 8px; border-radius: 13px; background: var(--bg); box-shadow: 0 3px 8px rgb(0 0 0 / .35), 0 0 0 .5px rgba(127, 127, 127, .3); opacity: 0; transform: translateY(-4px); transition: opacity 160ms, transform 160ms ${EASE}; }
      .trow { position: relative; display: flex; align-items: center; gap: 8px; height: 32px; }
      .trow em { padding: 0 5px; border-radius: 4px; background: var(--bg-secondary); color: var(--text-secondary); font-style: normal; }
      .at-8 .tstage { height: 218px; }
      .at-8 .below { transform: translateY(130px); }
      .at-8 .ttray { opacity: 1; transform: none; }
      .at-9 .r-pen .tt { background: var(--hover); }
      .at-9 .r-pen .te { opacity: 1; }
      .at-10 .r-pen .tt { background: none; }
      .at-10 .r-pen .tt svg { opacity: .3; }
      .at-10 .r-pen > span { color: var(--d-text3); }
      .at-10 .r-pen .te { display: none; }
      .at-10 .r-pen .te.shut { display: grid; opacity: 1; }
      .at-10 .swap .was { opacity: 0; }
      .at-10 .swap .now { opacity: 1; }
      .at-11 .ttray { opacity: 0; transform: translateY(-4px); }
      .at-11 .tstage { height: 88px; }
      .at-11 .below { transform: none; }
      .at-11 .ts-pen :is(.tt, .tc) { background: none; }
      .at-11 .ts-pen .tc { color: inherit; }
      .at-11 .ts-pen .tc svg { transform: none; }
      .at-11 .bd .mo-draw { background: color-mix(in srgb, var(--text) 8%, transparent); }
      .at-12 .bd { opacity: 0; }
      .at-12 .bw { opacity: 1; }
      .at-12 .tstage { height: 88px; }`,
  };

  DEMOS["toolbar-figma"] = {
    title: "In Figma",
    pointer: false,
    size: [600, 334],
    steps: [
      { caption: "Figma's toolbar, as Settings has it", ms: 1600 },
      { caption: "A hidden tool leaves it, and it closes up", ms: 1900 },
      { caption: "A group shows the first tool it keeps", ms: 1900 },
      { caption: "With one tool left, its arrow goes", ms: 1900 },
      { caption: "In the order you set", ms: 1900 },
      { caption: "Hidden modes leave the switch", ms: 2400 },
    ],
    html: `
      <div class="win fxwin tlfig"><div class="tcanvas"><span class="fl">Landing</span><div class="page"><i class="h1"></i><i class="h2"></i><i class="tbtn"></i><i class="orb"></i></div></div></div>
      <div class="tbclip">
        <div class="ftb tlbar">
          <span class="fi f-move"><span class="ft on">${tlIcon("move")}</span>${tlArrow}</span>
          <span class="fi f-frame"><span class="ft">${tlIcon("frame")}</span>${tlArrow}</span>
          <span class="fi f-rect"><span class="ft">${tlIcon("rect")}</span>${tlArrow}</span>
          <span class="fi f-pen"><span class="ft">${tlPen}</span>${tlArrow}</span>
          <span class="fi f-text"><span class="ft">${tlIcon("text")}</span><span class="fa">${tlArrow}</span></span>
          <span class="fi f-code"><span class="ft">${tlIcon("code")}</span>${tlArrow}</span>
          <span class="fi f-comment"><span class="ft">${tlIcon("comment")}</span></span>
          <span class="fi f-actions"><span class="ft">${tlIcon("actions")}</span></span>
          <span class="fdiv"></span>
          <span class="fseg">${["draw", "design", "motion", "dev"].map((mode) => `<span class="fs fs-${mode}${mode === "design" ? " on" : ""}">${tlIcon(mode)}</span>`).join("")}</span>
        </div>
      </div>`,
    css: `
      .fxwin { left: 12px; top: 12px; width: 576px; height: 310px; }
      .tbclip { position: absolute; left: 12px; top: 12px; width: 576px; height: 310px; overflow: hidden; border-radius: 10px; --color-icon: currentColor; }
      .tcanvas { position: absolute; inset: 0; background: var(--d-canvas); }
      .fl { position: absolute; left: 150px; top: 30px; color: var(--text-secondary); }
      .page { position: absolute; left: 150px; top: 48px; width: 276px; height: 172px; background: #fff; }
      .page i { position: absolute; display: block; border-radius: 2px; }
      .h1 { left: 20px; top: 34px; width: 120px; height: 14px; background: #1e1a3a; }
      .h2 { left: 20px; top: 56px; width: 92px; height: 14px; background: #1e1a3a; }
      .tbtn { left: 20px; top: 90px; width: 64px; height: 20px; border-radius: 5px !important; background: #6d5cff; }
      .orb { left: 160px; top: 30px; width: 96px; height: 96px; border-radius: 50% !important; background: radial-gradient(circle at 35% 35%, #8f7bff, #5b4bd6); }
      .tlbar { position: absolute; left: 288px; top: 250px; padding: 0 8px; transform: translateX(-50%); gap: 8px; }
      .tlbar .fi { display: flex; flex: none; gap: 1px; max-width: 60px; overflow: hidden; transition: max-width 400ms ${EASE}, margin 400ms ${EASE}, opacity 250ms, transform 400ms ${EASE}; }
      .tlbar .tc { display: grid; place-items: center; width: 16px; height: 32px; }
      .tlbar .tc svg { flex: none; margin: 0 -4px; }
      .tlbar .fa { display: flex; max-width: 16px; overflow: hidden; transition: max-width 400ms ${EASE}, opacity 200ms; }
      .tlbar .fdiv { margin: 0; }
      .tlbar .fseg { gap: 2px; padding: 2px; border-radius: 5px; background: var(--bg-tertiary); }
      .tlbar .fs { width: 28px; height: 28px; border-radius: 3px; color: var(--text-secondary); max-width: 28px; overflow: hidden; transition: max-width 400ms ${EASE}, opacity 250ms, margin 400ms ${EASE}; }
      .tlbar .fs.on { color: var(--text); }
      .swap { position: relative; display: grid; }
      .swap .now { position: absolute; inset: 0; opacity: 0; }
      .swap span { transition: opacity 250ms; }
      .at-1 .f-comment { max-width: 0; margin-left: -8px; opacity: 0; }
      .at-2 .swap .was { opacity: 0; }
      .at-2 .swap .now { opacity: 1; }
      .at-3 .f-text .fa { max-width: 0; opacity: 0; }
      .at-4 .f-rect { transform: translateX(-57px); }
      .at-4 .f-frame { transform: translateX(57px); }
      .at-5 .fs-motion { max-width: 0; margin-left: -2px; opacity: 0; }`,
  };

  const sceneStyle = Object.entries(DEMOS)
    .map(([id, demo]) => demo.css.replace(/(^|\})\s*([^{}@]+)\{/g, (_, close, selectors) =>
      `${close}\n${selectors.split(/,(?![^(]*\))/).map((s) => scope(id, s.trim())).join(", ")} {`))
    .join("\n");
  // In the page for the carousel, and again in each one's shadow root for
  // its scene, so the page's own CSS, like Settings' rows, can't reach it
  const themeStyle = ["dark", "light"].map((mode) => {
    const at = mode === "light" ? '[data-mode="light"]' : "";
    return `.demo-themes${at} .ted { ${themeVars("figma", mode)} } .demo-themes.at-2${at} .ted { ${themeVars("grove", mode)} } .demo-themes.at-4${at} .ted { ${themeVars("lagoon", mode)} }`;
  }).join("\n");
  const CSS = STYLE + FX_STYLE + TOOLBAR_STYLE + ADJUST_STYLE + PAGE_STYLE + sceneStyle + themeStyle;
  const style = document.createElement("style");
  style.textContent = CSS;
  document.head.append(style);

  const reduceMotion = matchMedia("(prefers-reduced-motion: reduce)");

  // A lake at dusk below mountains, for the image demos, at `w` × `h`
  // pixels: ridges fading into haze with distance, the sun's glow, their
  // reflection in the water and a little grain, the same every time
  const paintLandscape = (canvas, w, h, grain = true) => {
    canvas.width = w;
    canvas.height = h;
    const c = canvas.getContext("2d");
    let seed = 7;
    const random = () => ((seed = (seed * 16807) % 2147483647) - 1) / 2147483646;
    const horizon = h * 0.64;
    const sky = c.createLinearGradient(0, 0, 0, horizon);
    sky.addColorStop(0, "#2c3e78");
    sky.addColorStop(0.45, "#8a7bb8");
    sky.addColorStop(0.8, "#f0a98c");
    sky.addColorStop(1, "#ffd3a3");
    c.fillStyle = sky;
    c.fillRect(0, 0, w, horizon);
    const sunX = w * 0.66;
    const sunY = horizon - h * 0.1;
    const glow = c.createRadialGradient(sunX, sunY, 0, sunX, sunY, h * 0.55);
    glow.addColorStop(0, "rgba(255, 236, 200, 0.95)");
    glow.addColorStop(0.08, "rgba(255, 220, 170, 0.8)");
    glow.addColorStop(0.35, "rgba(255, 170, 130, 0.25)");
    glow.addColorStop(1, "rgba(255, 170, 130, 0)");
    c.fillStyle = glow;
    c.fillRect(0, 0, w, horizon);
    // Each ridge peaks where two waves of different lengths meet, roughened
    // by a line split in half again and again, each point moved less
    const ridge = (base, height) => {
      const [f1, f2, p1, p2] = [4 + random() * 4, 9 + random() * 6, random() * 6, random() * 6];
      let rough = [0, 0];
      for (let span = 1; rough.length < 257; span *= 0.6) {
        const next = [];
        for (let i = 0; i < rough.length - 1; i++) next.push(rough[i], (rough[i] + rough[i + 1]) / 2 + (random() - 0.5) * span);
        next.push(rough.at(-1));
        rough = next;
      }
      return rough.map((r, i) => {
        const x = i / (rough.length - 1);
        const peak = (1 - Math.abs(Math.sin(x * f1 + p1))) ** 1.6;
        return base - height * (0.5 * peak + 0.22 * (Math.sin(x * f2 + p2) * 0.5 + 0.5) + 0.5 * r);
      });
    };
    const layers = [
      { base: 0.6, height: 0.42, color: "#9b88c0", haze: 0.3 },
      { base: 0.62, height: 0.3, color: "#6c5c9e", haze: 0.18 },
      { base: 0.645, height: 0.18, color: "#3f3874", haze: 0.06 },
      { base: 0.655, height: 0.06, color: "#221f44", haze: 0 },
    ];
    const ridges = layers.map((layer) => ({ ...layer, points: ridge(h * layer.base, h * layer.height) }));
    const drawRidge = ({ points, color, haze }, flip) => {
      c.beginPath();
      c.moveTo(0, horizon);
      points.forEach((y, i) => c.lineTo((i / (points.length - 1)) * w, flip ? 2 * horizon - y : y));
      c.lineTo(w, horizon);
      c.closePath();
      c.fillStyle = color;
      c.fill();
      if (haze && !flip) {
        const mist = c.createLinearGradient(0, horizon - h * 0.12, 0, horizon);
        mist.addColorStop(0, "rgba(255, 200, 170, 0)");
        mist.addColorStop(1, `rgba(255, 200, 170, ${haze})`);
        c.fillStyle = mist;
        c.fill();
      }
    };
    for (const layer of ridges) drawRidge(layer, false);
    // The water: the sky and ridges upside down, darker and softened
    c.save();
    c.beginPath();
    c.rect(0, horizon, w, h - horizon);
    c.clip();
    const water = c.createLinearGradient(0, horizon, 0, h);
    water.addColorStop(0, "#ffc39a");
    water.addColorStop(0.3, "#8a7bb8");
    water.addColorStop(1, "#1c2350");
    c.fillStyle = water;
    c.fillRect(0, horizon, w, h - horizon);
    c.globalAlpha = 0.55;
    c.filter = `blur(${Math.max(1, w / 260)}px)`;
    for (const layer of ridges) drawRidge(layer, true);
    c.filter = "none";
    c.globalAlpha = 1;
    // The sun's path on the water: a soft glow, broken by ripples
    c.save();
    c.translate(sunX, horizon);
    c.scale(1, 3);
    const path = c.createRadialGradient(0, 0, 0, 0, 0, w * 0.06);
    path.addColorStop(0, "rgba(255, 220, 175, 0.6)");
    path.addColorStop(1, "rgba(255, 220, 175, 0)");
    c.fillStyle = path;
    c.fillRect(-w * 0.06, 0, w * 0.12, (h - horizon) / 3);
    c.restore();
    for (let i = 0; i < 26; i++) {
      const t = random();
      const y = horizon + 2 + t * t * (h - horizon - 4);
      const half = w * (0.006 + t * 0.03) * (0.4 + random());
      c.fillStyle = `rgba(255, 230, 190, ${0.35 * (1 - t)})`;
      c.fillRect(sunX - half + (random() - 0.5) * w * 0.02, y, half * 2, Math.max(1, h / 300));
    }
    c.restore();
    const shade = c.createLinearGradient(0, h * 0.75, 0, h);
    shade.addColorStop(0, "rgba(10, 12, 40, 0)");
    shade.addColorStop(1, "rgba(10, 12, 40, 0.45)");
    c.fillStyle = shade;
    c.fillRect(0, 0, w, h);
    // Grain, as a photo has
    if (grain && w > 100) {
      const image = c.getImageData(0, 0, w, h);
      for (let i = 0; i < image.data.length; i += 4) {
        const n = (random() - 0.5) * 7;
        image.data[i] += n;
        image.data[i + 1] += n;
        image.data[i + 2] += n;
      }
      c.putImageData(image, 0, 0);
    }
  };

  // The landscape as Vectorize leaves it: `count` flat colors, each the
  // middle of the pixels nearest it, in gray if `gray`
  const paintVector = (canvas, w, h, count, gray) => {
    paintLandscape(canvas, w, h, false);
    const c = canvas.getContext("2d");
    const image = c.getImageData(0, 0, w, h);
    const px = image.data;
    const sample = [];
    for (let i = 0; i < px.length; i += 4 * 37) sample.push([px[i], px[i + 1], px[i + 2]]);
    const light = (p) => 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
    sample.sort((a, b) => light(a) - light(b));
    let centers = Array.from({ length: count }, (_, k) => sample[Math.floor(((k + 0.5) / count) * sample.length)].slice());
    const nearest = (r, g, b) => {
      let best = 0;
      let bestD = Infinity;
      centers.forEach(([cr, cg, cb], k) => {
        const d = (r - cr) ** 2 + (g - cg) ** 2 + (b - cb) ** 2;
        if (d < bestD) [best, bestD] = [k, d];
      });
      return best;
    };
    for (let round = 0; round < 6; round++) {
      const sums = centers.map(() => [0, 0, 0, 0]);
      for (const [r, g, b] of sample) {
        const sum = sums[nearest(r, g, b)];
        sum[0] += r;
        sum[1] += g;
        sum[2] += b;
        sum[3]++;
      }
      centers = centers.map((center, k) => (sums[k][3] ? sums[k].slice(0, 3).map((v) => v / sums[k][3]) : center));
    }
    const shown = centers.map((center) => (gray ? Array(3).fill(light(center)) : center));
    for (let i = 0; i < px.length; i += 4) {
      const [r, g, b] = shown[nearest(px[i], px[i + 1], px[i + 2])];
      px[i] = r;
      px[i + 1] = g;
      px[i + 2] = b;
    }
    c.putImageData(image, 0, 0);
  };

  // The active theme's mesh (themes.js), from its brand color: Figma's
  // blue, or the theme whose accent is nearest the brand's hue
  const hue = (hex) => {
    const lin = (x) => (x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4);
    const [r, g, b] = [1, 3, 5].map((i) => lin(parseInt(hex.slice(i, i + 2), 16) / 255));
    const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
    const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
    const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
    const a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
    const bb = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
    return ((Math.atan2(bb, a) * 180) / Math.PI + 360) % 360;
  };
  const modeNow = () => {
    const root = document.documentElement;
    if (root.classList.contains("light")) return "light";
    if (root.classList.contains("dark")) return "dark";
    return matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
  };
  const mesh = (mode) => {
    if (typeof ligmaMesh !== "function") return "none";
    const probe = document.createElement("canvas").getContext("2d");
    probe.fillStyle = getComputedStyle(document.documentElement).getPropertyValue("--brand").trim() || "#0d99ff";
    const brand = probe.fillStyle.toLowerCase();
    let id = "figma";
    if (/^#[0-9a-f]{6}$/.test(brand) && brand !== "#0d99ff") {
      const h = hue(brand);
      const turn = (accent) => Math.abs(((accent - h + 540) % 360) - 180);
      id = LIGMA_THEMES.filter((theme) => theme.accent != null).sort((x, y) => turn(x.accent) - turn(y.accent))[0]?.id ?? id;
    }
    return ligmaMesh(id, mode);
  };
  const carousels = new Set();
  const paint = (carousel) => {
    const mode = modeNow();
    carousel.dataset.mode = mode;
    carousel.querySelector(".demo-view")?.shadowRoot?.querySelector(".demo-scene")?.setAttribute("data-mode", mode);
    carousel.style.setProperty("--demo-mesh", mesh(mode));
  };
  // `applyTheme` sets the brand color and the light or dark class
  new MutationObserver(() => carousels.forEach(paint)).observe(document.documentElement, { attributes: true, attributeFilter: ["class", "style"] });

  const POINTER = '<svg width="13" height="19" viewBox="0 0 13 19"><path d="M1 1v14.6l3.6-3.4 2.4 5.5 2.4-1-2.4-5.4h5.1z" fill="#000" stroke="#fff" stroke-width="1.2" stroke-linejoin="round"/></svg>';

  // Plays demo `id` in `view`, with its captions in `caption`. Returns
  // controls; `onLoop` runs each time it starts over
  const play = (id, view, caption, onLoop) => {
    const demo = DEMOS[id];
    const [w, h] = demo.size ?? SIZE;
    const scene = document.createElement("div");
    scene.className = `demo-scene demo-${id}`;
    scene.style.cssText = `width:${w}px;height:${h}px;transform:scale(calc(var(--sw, ${w}) / ${w}))`;
    scene.setAttribute("aria-hidden", "true");
    scene.innerHTML = demo.html;
    // `data-size` in scene pixels, sharper by `data-sharp`
    for (const canvas of scene.querySelectorAll("canvas[data-size]")) {
      const sharp = canvas.dataset.sharp ? Math.max(2, Math.ceil((devicePixelRatio || 1) * 1.5)) : 1;
      const [cw, ch] = canvas.dataset.size.split("x").map(Number);
      const [kind, colors, gray] = (canvas.dataset.paint ?? "landscape").split(":");
      if (kind === "vector") paintVector(canvas, cw * sharp, ch * sharp, Number(colors), gray === "gray");
      else paintLandscape(canvas, cw * sharp, ch * sharp);
    }
    // Effects at work (`paintEffect`)
    for (const canvas of scene.querySelectorAll("canvas[data-fx]")) paintEffect(canvas);
    // The 3D demo's mug (`MUG`)
    for (const canvas of scene.querySelectorAll("canvas[data-model]")) MUG(canvas);
    // Settings' app icons (app-icons.js) and the themes' orbs (themes.js)
    for (const img of scene.querySelectorAll("img[data-icon]")) {
      img.alt = "";
      if (typeof ligmaAppIconUrl === "function") img.src = ligmaAppIconUrl(img.dataset.icon, true) ?? "";
    }
    const mode = view.closest(".demos")?.dataset.mode ?? modeNow();
    for (const orb of scene.querySelectorAll("[data-mesh]")) {
      const [theme, orbMode] = orb.dataset.mesh.split(":");
      orb.style.setProperty("--orb", meshOf(theme, orbMode));
    }
    let pointer = null;
    if (demo.pointer !== false) {
      pointer = document.createElement("div");
      pointer.className = "demo-pointer";
      pointer.innerHTML = `<span class="demo-ripple"></span>${demo.brush ? '<span class="demo-brush"></span>' : ""}${POINTER}`;
      scene.append(pointer);
    }
    scene.dataset.mode = mode;
    const shadow = view.shadowRoot ?? view.attachShadow({ mode: "open" });
    shadow.replaceChildren(shadow.querySelector("style") ?? Object.assign(document.createElement("style"), { textContent: CSS }), scene);

    const title = Object.assign(document.createElement("span"), { className: "demo-title", textContent: demo.title });
    let shown = null;
    const say = (text) => {
      if (text === shown) return;
      shown = text;
      caption.replaceChildren(title, Object.assign(document.createElement("span"), { className: "demo-step", textContent: text }));
    };

    let step = -1;
    let timer = 0;
    let where = demo.steps[0].at ?? [w + 20, h + 20];
    let motion = null;
    const place = (at, ms) => {
      if (!pointer || !at) return;
      motion?.cancel();
      motion = null;
      pointer.style.transitionDuration = `${ms}ms`;
      pointer.style.transform = `translate(${at[0]}px, ${at[1]}px)`;
      where = at;
    };
    // Along SVG path `d`, at an even speed, as a hand drawing it would
    const trace = (d, ms) => {
      if (!pointer) return;
      const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
      path.setAttribute("d", d);
      const length = path.getTotalLength();
      const frames = Array.from({ length: 49 }, (_, i) => {
        const point = path.getPointAtLength((length * i) / 48);
        return { transform: `translate(${point.x}px, ${point.y}px)` };
      });
      motion?.cancel();
      pointer.style.transitionDuration = "0ms";
      pointer.style.transform = frames.at(-1).transform;
      motion = pointer.animate(frames, { duration: ms, easing: "linear", fill: "forwards" });
      const end = path.getPointAtLength(length);
      where = [end.x, end.y];
    };
    const go = (next) => {
      step = next;
      const current = demo.steps[step];
      if (step === 0) {
        scene.classList.add("reset");
        scene.className = scene.className.replace(/\s*at-\d+/g, "");
        place(current.at ?? where, 0);
        void scene.offsetWidth;
        scene.classList.remove("reset");
      }
      scene.classList.add(`at-${step}`);
      if (step > 0 && current.along) trace(current.along, current.move ?? 600);
      else if (step > 0) place(current.at, current.move ?? 600);
      scene.removeAttribute("data-click");
      if (current.click) {
        void scene.offsetWidth;
        scene.dataset.click = "";
      }
      say(current.caption);
    };
    const tick = () => {
      timer = setTimeout(() => {
        if (step + 1 < demo.steps.length) {
          go(step + 1);
          tick();
          return;
        }
        // Fades out, starts over and fades back in
        view.classList.add("fading");
        timer = setTimeout(() => {
          go(0);
          view.classList.remove("fading");
          if (onLoop?.() !== false) tick();
        }, 260);
      }, demo.steps[step].ms);
    };

    // Without motion: the last step, still
    const still = () => {
      for (let i = 0; i < demo.steps.length; i++) scene.classList.add(`at-${i}`);
      place(demo.steps.findLast((s) => s.at)?.at, 0);
      say(demo.steps.at(-1).caption);
    };

    let running = false;
    go(0);
    return {
      resume() {
        if (running) return;
        running = true;
        if (reduceMotion.matches) return still();
        motion?.play();
        tick();
      },
      pause() {
        running = false;
        clearTimeout(timer);
        motion?.pause();
      },
    };
  };

  const ARROW = (d) => `<svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="${d}"/></svg>`;

  // A carousel of demos `ids`: arrows on its sides while hovered, and a dot
  // for each demo under it when there's more than one
  const carousel = (ids) => {
    const root = document.createElement("div");
    root.className = "demos";
    root.setAttribute("role", "region");
    root.setAttribute("aria-roledescription", "carousel");
    root.setAttribute("aria-label", "Feature demos");
    const stage = Object.assign(document.createElement("div"), { className: "demo-stage" });
    const view = Object.assign(document.createElement("div"), { className: "demo-view" });
    const caption = Object.assign(document.createElement("div"), { className: "demo-caption" });
    stage.append(Object.assign(document.createElement("div"), { className: "demo-mesh" }), view);
    root.append(stage, caption);

    const many = ids.length > 1;
    let index = 0;
    let player = null;
    let visible = false;
    // Moves on by itself after two loops, until you pick one
    let auto = many;
    let loops = 0;
    const dots = [];

    // A pick while the last is fading out replaces it, so only one ever plays
    let starting = 0;
    const show = (next, focus) => {
      index = (next + ids.length) % ids.length;
      player?.pause();
      clearTimeout(starting);
      loops = 0;
      const start = () => {
        player?.pause();
        player = play(ids[index], view, caption, () => {
          loops += 1;
          if (auto && loops >= 2) {
            show(index + 1);
            return false;
          }
        });
        view.classList.remove("fading");
        if (visible) player.resume();
      };
      if (player) {
        view.classList.add("fading");
        starting = setTimeout(start, 200);
      } else {
        start();
      }
      dots.forEach((dot, i) => {
        dot.setAttribute("aria-selected", i === index);
        dot.tabIndex = i === index ? 0 : -1;
      });
      if (focus) dots[index]?.focus();
    };
    const pick = (next, focus) => {
      auto = false;
      show(next, focus);
    };

    if (many) {
      const prev = Object.assign(document.createElement("button"), { className: "demo-arrow demo-prev", tabIndex: -1, innerHTML: ARROW("M7.5 2.5 4 6l3.5 3.5") });
      const next = Object.assign(document.createElement("button"), { className: "demo-arrow demo-next", tabIndex: -1, innerHTML: ARROW("M4.5 2.5 8 6 4.5 9.5") });
      prev.setAttribute("aria-label", "Previous demo");
      next.setAttribute("aria-label", "Next demo");
      // A quick double click would select the text around it
      for (const control of [prev, next]) control.addEventListener("mousedown", (e) => e.preventDefault());
      prev.addEventListener("click", () => pick(index - 1));
      next.addEventListener("click", () => pick(index + 1));
      stage.append(prev, next);
      const list = Object.assign(document.createElement("div"), { className: "demo-dots" });
      list.setAttribute("role", "tablist");
      list.setAttribute("aria-label", "Demos");
      ids.forEach((id, i) => {
        const dot = Object.assign(document.createElement("button"), { className: "demo-dot" });
        dot.setAttribute("role", "tab");
        dot.setAttribute("aria-label", DEMOS[id].title);
        dot.addEventListener("mousedown", (e) => e.preventDefault());
        dot.addEventListener("click", () => pick(i));
        dots.push(dot);
        list.append(dot);
      });
      root.append(list);
      root.addEventListener("keydown", (e) => {
        if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
        e.preventDefault();
        e.stopPropagation();
        pick(index + (e.key === "ArrowLeft" ? -1 : 1), true);
      });
    }

    // Plays only while on screen
    new IntersectionObserver(([entry]) => {
      visible = entry.isIntersecting;
      if (visible) player?.resume();
      else player?.pause();
    }).observe(stage);
    new ResizeObserver(() => {
      if (stage.clientWidth) stage.style.setProperty("--sw", stage.clientWidth);
    }).observe(stage);

    carousels.add(root);
    paint(root);
    show(0);
    return root;
  };

  // The demos of release `version`
  window.ligmaReleaseDemos = (version) => (RELEASES[version] ?? []).filter((id) => DEMOS[id]);
  // A carousel of demos `ids`, or null without any
  window.ligmaDemos = (ids) => (ids.length ? carousel(ids) : null);
})();
