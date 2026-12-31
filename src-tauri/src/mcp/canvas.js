// Runs in Figma tabs. Shows on the canvas what AI tools do there, as Figma
// shows other people: each has a cursor with its name, which goes to the
// layers it reads and edits. Those light up as it gets to them, and a glow
// in its color runs along the canvas's edge while it works, strongest
// towards where it is. As long as it glows, the cursor shows as well: out of
// view, under a panel or on another page, its name stays on the canvas and
// says where it is, as does its page in Figma's list of them. Following one
// keeps the canvas on its cursor, and has the user's own go along, for the
// others in the file to see
//
// window.js tells it of calls with `start` and `end`, and of tasks with
// `tasks`, and edit.js of the layers a long edit gets to with `working`. It's
// all in one element over the canvas that takes no clicks but on names, and
// is gone, with its drawing loop, once nothing has happened for a while
(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window || window.__ligmaMcpCanvas) return;

  // Between calls an agent thinks. After that it's taken to be done, unless
  // it has a task, and with one it's quiet from then on
  const PAUSE = 5000;
  const QUIET = 30000;
  // Layers lit up at once, and places the cursor stops at, per call
  const MARKS = 24;
  const STOPS = 5;
  // The glow is drawn this much smaller, as it's soft anyway
  const COARSE = 4;

  // agents.js
  const { colorOf, cursor: pointer, cursorImage } = window.ligmaAgents;

  const calm = matchMedia("(prefers-reduced-motion: reduce)");
  let on = true;
  let layer = null;
  let glow = null;
  let looping = false;
  let last = 0;
  const agents = new Map();
  const marks = new Set();

  const style = document.createElement("style");
  style.textContent = `
    [data-ligma-ai-canvas] { position: absolute; overflow: hidden; pointer-events: none; contain: strict; user-select: none; -webkit-user-select: none; }
    [data-ligma-ai-canvas] > * { position: absolute; left: 0; top: 0; }
    /* Figma's canvases are black */
    [data-ligma-ai-canvas] > .ligma-ai-glow { width: 100%; height: 100%; background: none; }
    .ligma-ai-mark { border-radius: 3px; }
    .ligma-ai-mark > * { position: absolute; inset: 0; border-radius: inherit; }
    .ligma-ai-mark > .ligma-ai-light { overflow: hidden; }
    .ligma-ai-light > * { position: absolute; inset: 0; background: linear-gradient(to bottom, transparent, var(--ai-soft) 70%, var(--ai) 99%, transparent); opacity: .55; }
    .ligma-ai-cursor { transition: opacity .25s; will-change: transform; }
    .ligma-ai-cursor svg { display: block; filter: drop-shadow(0 1px 2px rgba(0,0,0,.25)); }
    .ligma-ai-name {
      position: absolute; left: 14px; top: 16px; display: flex; gap: 6px; max-width: 280px; height: 24px; padding: 0 8px; border-radius: 3px 12px 12px;
      background: var(--ai); color: #fff; box-shadow: 0 2px 6px rgba(0,0,0,.18);
      font: 450 11px/24px var(--ligma-font, Inter), Inter, system-ui, sans-serif; letter-spacing: .055px; white-space: nowrap;
    }
    .ligma-ai-name > b { flex: none; font-weight: 550; }
    .ligma-ai-name > span { overflow: hidden; text-overflow: ellipsis; }
    .ligma-ai-name > span:empty { display: none; }
    [data-side~="left"] > .ligma-ai-name { left: auto; right: -4px; border-radius: 12px 3px 12px 12px; }
    [data-side~="up"] > .ligma-ai-name { top: auto; bottom: 4px; border-radius: 12px 12px 12px 3px; }
    [data-side~="left"][data-side~="up"] > .ligma-ai-name { border-radius: 12px 12px 3px; }
    .ligma-ai-name > i { display: none; flex: none; align-self: center; width: 8px; height: 8px; }
    .ligma-ai-name > i > svg { filter: none; }
    [data-away] > svg { opacity: 0; }
    [data-away] > .ligma-ai-name { inset: 0 auto auto 0; border-radius: 12px; pointer-events: auto; cursor: pointer; }
    [data-away="near"] > .ligma-ai-name > i { display: block; }
    /* The page's name is what there's to know then */
    [data-away="page"] > .ligma-ai-name { max-width: 420px; }
    [data-away="page"] > .ligma-ai-name > span:last-child { flex: none; max-width: 200px; }
    [data-ligma-ai-canvas] > .ligma-ai-cursor { z-index: 1; }
    /* Around the canvas while it follows one, as Figma's own */
    .ligma-ai-led { border: 2px solid var(--ai); box-sizing: border-box; transition: opacity .2s; }
    [data-ligma-ai-canvas] > .ligma-ai-follow {
      z-index: 2; display: flex; align-items: center; height: 28px; border-radius: 14px; background: var(--ai); color: #fff; pointer-events: auto; white-space: nowrap;
      box-shadow: 0 2px 6px rgba(0,0,0,.18); font: 450 11px/28px var(--ligma-font, Inter), Inter, system-ui, sans-serif; letter-spacing: .055px;
    }
    .ligma-ai-follow > button { all: unset; box-sizing: border-box; height: 28px; cursor: pointer; }
    .ligma-ai-follow > button:first-child { padding: 0 4px 0 12px; border-radius: 14px 0 0 14px; font-weight: 550; }
    .ligma-ai-follow > button:first-child:disabled { cursor: default; }
    .ligma-ai-follow > button:last-child { display: grid; place-items: center; width: 28px; border-radius: 0 14px 14px 0; }
    .ligma-ai-follow > button:not(:disabled):hover { background: rgba(0,0,0,.16); }
    .ligma-ai-follow > button:not(:disabled):active { background: rgba(0,0,0,.28); }
    .ligma-ai-follow > button:focus-visible { box-shadow: inset 0 0 0 2px #fff; }
  `;

  const element = (tag, className) => {
    const made = document.createElement(tag);
    made.className = className;
    return made;
  };
  const between = (value, least, most) => Math.min(Math.max(value, least), most);
  const smooth = (at) => (at < 0.5 ? 4 * at ** 3 : 1 - (-2 * at + 2) ** 3 / 2);
  const settle = "cubic-bezier(.16, 1, .3, 1)";

  // --- Where things are ---

  // The design's, not one of a thumbnail or a panel's preview
  const figmaCanvas = () => {
    const [largest] = [...document.querySelectorAll("canvas")]
      .filter((one) => !layer?.contains(one))
      .map((one) => ({ one, size: one.offsetWidth * one.offsetHeight }))
      .sort((a, b) => b.size - a.size);
    return largest?.size ? largest.one : null;
  };
  const view = () => {
    try {
      const { bounds, zoom } = window.figma.viewport;
      return { x: bounds.x, y: bounds.y, width: bounds.width, height: bounds.height, zoom };
    } catch {
      return null;
    }
  };
  const pageOf = (node) => (node && node.type !== "PAGE" ? pageOf(node.parent) : node);
  const pageNow = () => {
    try {
      return window.figma.currentPage;
    } catch {
      return null;
    }
  };
  const isHere = (agent) => !agent.page || agent.page.removed || agent.page.id === pageNow()?.id;

  // What Figma's panels leave of the canvas, from its top left corner
  let room = null;
  let measured = 0;
  const measure = (now) => {
    if (room && now - measured < 700) return;
    measured = now;
    const edges = api.edges?.();
    const from = layer.getBoundingClientRect();
    const whole = { x: 0, y: 0, width: layer.clientWidth, height: layer.clientHeight };
    const free = edges && { x: edges.left - from.left, y: edges.top - from.top, width: edges.right - edges.left, height: edges.bottom - edges.top };
    room = free && free.width > 200 && free.height > 160 ? free : whole;
  };
  // Whether a panel or toolbar is over a place on the canvas. Comments and
  // the like are too small to hide a cursor
  const isCovered = (x, y) => {
    const from = layer.getBoundingClientRect();
    for (const found of document.elementsFromPoint(from.left + x, from.top + y)) {
      if (layer.contains(found)) continue;
      if (found.tagName === "CANVAS") return false;
      const { width, height } = found.getBoundingClientRect();
      if (Math.min(width, height) < 36) continue;
      return width < innerWidth * 0.6 || height < innerHeight * 0.6;
    }
    return false;
  };
  const middle = (at = view()) => {
    if (!at) return null;
    const { x, y, width, height } = room ?? { x: 0, y: 0, width: at.width * at.zoom, height: at.height * at.zoom };
    return { x: at.x + (x + width / 2) / at.zoom, y: at.y + (y + height / 2) / at.zoom };
  };

  // The layers of `ids` to show, without those in another of them
  const find = async (ids) => {
    const { figma } = window;
    const found = (await Promise.all([...new Set(ids)].slice(0, 200).map((id) => figma.getNodeByIdAsync(id).catch(() => null)))).filter((node) => node && !node.removed && node.type !== "PAGE" && node.type !== "DOCUMENT");
    const has = new Set(found.map(({ id }) => id));
    const inside = (node) => node.parent && (has.has(node.parent.id) || inside(node.parent));
    return found
      .filter((node) => !inside(node) && node.absoluteBoundingBox)
      .map((node) => ({ name: node.type === "SLIDE" && /^\d+$/.test(node.name) ? `Slide ${node.name}` : node.name, page: pageOf(node), box: { ...node.absoluteBoundingBox } }))
      .slice(0, MARKS);
  };
  // The page among `ids`, for a call about that rather than its layers
  const findPage = async (ids) => {
    for (const id of ids.slice(0, 20)) {
      const node = /^\d+:\d+$/.test(id) ? await window.figma.getNodeByIdAsync(id).catch(() => null) : null;
      if (node?.type === "PAGE") return node;
    }
    return null;
  };

  // The part of `box` in view, or all of it if none is
  const seen = (box, at) => {
    if (!at) return box;
    const x = Math.max(box.x, at.x);
    const y = Math.max(box.y, at.y);
    const width = Math.min(box.x + box.width, at.x + at.width) - x;
    const height = Math.min(box.y + box.height, at.y + at.height) - y;
    return width > 0 && height > 0 ? { x, y, width, height } : box;
  };

  // --- Agents ---

  const agentOf = (name) => {
    let agent = agents.get(name);
    if (agent) return agent;
    const [hue, saturation, lightness] = colorOf(name);
    const cursor = element("div", "ligma-ai-cursor");
    cursor.innerHTML = pointer("var(--ai)");
    const label = element("div", "ligma-ai-name");
    const [arrow, title, status, where] = ["i", "b", "span", "span"].map((tag) => document.createElement(tag));
    arrow.innerHTML = '<svg width="8" height="8" viewBox="0 0 8 8" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M1 4h6M4.500 1.500 7 4 4.500 6.500"/></svg>';
    title.textContent = name;
    label.append(arrow, title, status, where);
    label.addEventListener("click", () => follow(true, name));
    cursor.append(label);
    cursor.setAttribute("aria-hidden", "true");
    cursor.style.opacity = 0;
    agent = { name, hue, saturation, lightness, cursor, arrow, status, where, calls: new Map(), ended: 0, phase: null, at: null, way: null, stops: [], turn: 0, boxes: null, page: null };
    // Another takes over once the one followed is gone
    if (following ? !paused && !agents.has(following) : always && !declined) follow(true, agent);
    agents.set(name, agent);
    return agent;
  };
  const tint = (agent, turn = 0, lighter = 0) => `hsl(${agent.hue + turn} ${agent.saturation}% ${agent.lightness + lighter}%)`;

  const activeOf = (agent, now) => agent.calls.size > 0 || agent.stops.length > 0 || agent.phase !== null || now - agent.ended < PAUSE;
  // How strong the glow is for what it does
  const levelOf = (agent, now) => {
    if (agent.leaving || !activeOf(agent, now)) return 0;
    if (agent.calls.size) return [...agent.calls.values()].includes("edit") ? 1 : 0.7;
    if (agent.phase === "asking") return 0.45;
    return now - agent.ended < PAUSE ? 0.55 : now - agent.ended < QUIET ? 0.35 : 0.18;
  };

  const say = (agent, text) => {
    if (agent.status.textContent !== text) agent.status.textContent = text;
  };

  // Sends it to `places`, in reading order, lighting each up as `kind`
  const visit = (agent, places, kind, word) => {
    agent.boxes = places.map(({ box }) => box);
    const rows = [...places].sort((a, b) => a.box.y - b.box.y || a.box.x - b.box.x);
    // What it didn't get to yet lights up now
    for (const stop of agent.stops) stop.arrive?.();
    const each = Math.ceil(rows.length / STOPS);
    // One look at them all, unless they're too far apart to make out
    const together = rows.length > 0 && fits(agent.boxes) >= 0.12;
    agent.stops = [];
    for (let at = 0; at < rows.length; at += each) {
      const group = rows.slice(at, at + each);
      const boxes = group.map(({ box }) => box);
      agent.stops.push({
        box: group[0].box,
        page: group[0].page,
        looks: together ? agent.boxes : fits(boxes) >= 0.12 ? boxes : boxes.slice(0, 1),
        arrive: () => {
          group.forEach(({ box, page }, order) => light(agent, box, page, kind, order * 40));
          if (word) say(agent, `${word} ${group[0].name}`);
        },
      });
    }
    if (rows.length === 0) say(agent, word ?? "");
    wake();
  };

  // Stays where it is, as what it still had to show is over
  const halt = (agent) => Object.assign(agent, { stops: [], way: null, latest: null });

  // Where a long edit has got to, no more often than the eye can follow
  const hop = (agent, now) => {
    const { latest } = agent;
    if (!latest || agent.way || agent.stops.length || now - (agent.hopped ?? 0) < 320) return;
    agent.latest = null;
    let place = null;
    try {
      if (!latest.removed && latest.type !== "PAGE" && latest.absoluteBoundingBox) place = { name: latest.name, page: pageOf(latest), box: { ...latest.absoluteBoundingBox } };
    } catch {}
    if (!place) return;
    agent.hopped = now;
    visit(agent, [place], "edit", WORDS.edit);
  };

  const next = (agent, now) => {
    const [stop] = agent.stops;
    const at = view();
    if (!at) return;
    agent.stops.shift();
    const wasHere = isHere(agent);
    const onSame = !agent.page || !stop.page || agent.page.id === stop.page.id;
    if (stop.page) agent.page = stop.page;
    const { x, y, width, height } = isHere(agent) && !isFollowed(agent) ? seen(stop.box, at) : stop.box;
    const to = { x: x + width * 0.62, y: y + height * 0.6 };
    agent.looks = stop.looks;
    if (isFollowed(agent)) aimAt(stop.looks);
    if (!agent.at || !onSame || !wasHere || calm.matches) {
      agent.at = to;
      stop.arrive();
      agent.rest = now + 160;
      return;
    }
    const far = Math.hypot(to.x - agent.at.x, to.y - agent.at.y) * at.zoom;
    // Slower with the canvas along, to see where it goes
    const longest = isFollowed(agent) && far > 1200 ? 900 : agent.stops.length ? 420 : 640;
    agent.way = { from: agent.at, to, began: now, takes: between(180 + far * 0.6, 220, longest), stop };
  };

  const step = (agent, now) => {
    const { way } = agent;
    if (!way) {
      if (agent.stops.length && now >= (agent.rest ?? 0)) next(agent, now);
      return;
    }
    const part = between((now - way.began) / way.takes, 0, 1);
    const along = smooth(part);
    const [across, down] = [way.to.x - way.from.x, way.to.y - way.from.y];
    // In a slight curve, as a hand moves
    const bend = Math.sin(Math.PI * along) * 0.08;
    agent.at = { x: way.from.x + across * along - down * bend, y: way.from.y + down * along + across * bend };
    if (part < 1) return;
    agent.at = way.to;
    agent.way = null;
    agent.rest = now + 90;
    way.stop.arrive();
  };

  // --- Layers lighting up ---

  const light = (agent, box, page, kind, delay) => {
    if (!layer || (page && page.id !== pageNow()?.id) || marks.size >= MARKS * 2) return;
    const made = element("div", "ligma-ai-mark");
    made.style.setProperty("--ai", tint(agent));
    made.style.setProperty("--ai-soft", `hsl(${agent.hue} ${agent.saturation}% ${agent.lightness}% / .22)`);
    const frame = element("div", "ligma-ai-frame");
    const mark = { box, element: made, page: pageNow()?.id };
    const done = (animation) => animation.finished.catch(() => {}).then(() => (made.remove(), marks.delete(mark)));
    made.append(frame);
    layer.append(made);
    marks.add(mark);
    if (kind === "edit") {
      // Closes in on the layer, and lets go
      Object.assign(frame.style, { boxShadow: `inset 0 0 0 1.5px ${tint(agent)}`, background: `hsl(${agent.hue} ${agent.saturation}% ${agent.lightness}% / .12)` });
      const from = calm.matches ? 0 : -8;
      done(
        frame.animate(
          [
            { inset: `${from}px`, opacity: 0, easing: settle },
            { inset: "-2px", opacity: 1, offset: 0.25 },
            { inset: "-2px", opacity: 1, offset: 0.55, easing: "ease-in" },
            { inset: "-2px", opacity: 0 },
          ],
          { duration: 1300, delay, fill: "both" },
        ),
      );
      return;
    }
    frame.style.boxShadow = `inset 0 0 0 1px ${tint(agent)}`;
    if (!calm.matches) {
      // A light goes down it, as a scanner's does
      const window = element("div", "ligma-ai-light");
      const beam = document.createElement("div");
      window.append(beam);
      made.append(window);
      beam.animate([{ transform: "translateY(-101%)" }, { transform: "translateY(101%)" }], { duration: 900, delay, easing: "cubic-bezier(.4, 0, .4, 1)", fill: "both" });
    }
    done(frame.animate([{ opacity: 0 }, { opacity: 0.55, offset: 0.2 }, { opacity: 0.55, offset: 0.6 }, { opacity: 0 }], { duration: 1000, delay, fill: "both" }));
  };

  // --- The glow ---

  const VERTEX = "attribute vec2 a; void main() { gl_Position = vec4(a, 0., 1.); }";
  const FRAGMENT = `
    precision highp float;
    uniform vec2 size, at;
    uniform float time, level, pulse;
    uniform vec3 one, two, three;
    float hash(vec2 p) { return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453); }
    float noise(vec2 p) {
      vec2 i = floor(p), f = fract(p);
      f = f * f * (3. - 2. * f);
      return mix(mix(hash(i), hash(i + vec2(1., 0.)), f.x), mix(hash(i + vec2(0., 1.)), hash(i + 1.), f.x), f.y);
    }
    void main() {
      vec2 p = vec2(gl_FragCoord.x, size.y - gl_FragCoord.y);
      vec2 around = normalize((p / size - .5) + 1e-4);
      float flow = noise(around * 1.7 + vec2(time * .22, -time * .13)) * .65 + noise(around * 3.3 - vec2(time * .16, time * .2)) * .35;
      float near = exp(-length((p - at) / size) * 2.2);
      // A lit edge, and its light falling off inwards
      float reach = (3. + 7. * flow) * (.7 + 1.1 * near + .5 * pulse);
      vec4 far = vec4(p, size - p);
      vec4 edge = exp(-far / reach) * .55 + exp(-far / (reach * .22)) * .45;
      float glow = 1. - (1. - edge.x) * (1. - edge.y) * (1. - edge.z) * (1. - edge.w);
      vec3 color = mix(mix(one, two, smoothstep(.3, .7, flow)), three, smoothstep(.4, 1., near) * .55);
      // Deeper right at the edge, for light canvases
      color = mix(color, one * .92, smoothstep(.45, 1., glow) * .6);
      float alpha = glow * level * (.74 + .3 * flow + .25 * near + .25 * pulse);
      // None at all over the design, whose colors are to be judged, and in
      // between a little noise that hides the steps of so soft a fade
      alpha = max(0., alpha - .02) * 1.02;
      alpha = clamp(alpha + (hash(p + fract(time)) - .5) / 128. * smoothstep(0., .06, alpha), 0., .94);
      gl_FragColor = vec4(color * alpha, alpha);
    }`;

  const rgb = (hue, saturation, lightness) => {
    const [s, l] = [saturation / 100, lightness / 100];
    const part = (n) => {
      const k = (n + (((hue % 360) + 360) % 360) / 30) % 12;
      return l - s * Math.min(l, 1 - l) * Math.max(-1, Math.min(k - 3, 9 - k, 1));
    };
    return [part(0), part(8), part(4)];
  };

  const makeGlow = () => {
    const canvas = element("canvas", "ligma-ai-glow");
    const made = { canvas, level: 0, pulse: 0, at: null, of: null };
    const gl = canvas.getContext("webgl", { alpha: true, premultipliedAlpha: true, antialias: false, depth: false, powerPreference: "low-power" });
    if (!gl) return made;
    const program = gl.createProgram();
    for (const [type, source] of [[gl.VERTEX_SHADER, VERTEX], [gl.FRAGMENT_SHADER, FRAGMENT]]) {
      const shader = gl.createShader(type);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
    }
    gl.bindAttribLocation(program, 0, "a");
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return made;
    gl.useProgram(program);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    const uniform = Object.fromEntries(["size", "at", "time", "level", "pulse", "one", "two", "three"].map((name) => [name, gl.getUniformLocation(program, name)]));
    // As WebKit's GPU process restarts, say
    canvas.addEventListener("webglcontextlost", () => (made.lost = true));
    return Object.assign(made, { gl, uniform });
  };

  const drawGlow = (now, passed, at, still) => {
    const busiest = [...agents.values()].map((agent) => [levelOf(agent, now), agent]).sort((a, b) => b[0] - a[0] || b[1].ended - a[1].ended)[0];
    const wanted = busiest?.[0] ?? 0;
    if (glow?.lost) {
      const { level, of } = glow;
      glow.canvas.remove();
      glow = Object.assign(makeGlow(), { level, of });
      layer.prepend(glow.canvas);
    }
    if (!glow && wanted) layer.prepend((glow = makeGlow()).canvas);
    if (!glow) return 0;
    if (wanted) glow.of = busiest[1];
    glow.steady = Math.abs(wanted - glow.level) < 0.005;
    if (still && glow.steady && !glow.lost) return glow.level;
    // Comes sooner than it goes
    glow.level += (wanted - glow.level) * (1 - Math.exp(-passed / (wanted > glow.level ? 260 : 380)));
    glow.pulse *= Math.exp(-passed / 500);
    const { gl, uniform, canvas, of } = glow;
    if (!gl) {
      Object.assign(canvas.style, { boxShadow: `inset 0 0 40px ${tint(of, 0, 12)}`, opacity: (glow.level * 0.8).toFixed(3) });
      return glow.level;
    }
    const [wide, high] = [layer.clientWidth, layer.clientHeight];
    const [width, height] = [Math.max(1, Math.round(wide / COARSE)), Math.max(1, Math.round(high / COARSE))];
    if (canvas.width !== width || canvas.height !== height) {
      Object.assign(canvas, { width, height });
      gl.viewport(0, 0, width, height);
    }
    const place = of.at && at && isHere(of) ? { x: between(((of.at.x - at.x) * at.zoom) / wide, 0, 1), y: between(((of.at.y - at.y) * at.zoom) / high, 0, 1) } : { x: 0.5, y: 0.5 };
    glow.at ??= place;
    const drift = 1 - Math.exp(-passed / 350);
    glow.at = { x: glow.at.x + (place.x - glow.at.x) * drift, y: glow.at.y + (place.y - glow.at.y) * drift };
    gl.uniform2f(uniform.size, width, height);
    gl.uniform2f(uniform.at, glow.at.x * width, glow.at.y * height);
    gl.uniform1f(uniform.time, calm.matches ? 4 : (now % 1e6) / 1000);
    gl.uniform1f(uniform.level, glow.level);
    gl.uniform1f(uniform.pulse, calm.matches ? 0 : glow.pulse);
    const { hue, saturation, lightness } = of;
    const vivid = Math.min(100, saturation + 25);
    const colors = [rgb(hue, vivid, lightness + 6), rgb(hue + 22, vivid, lightness + 14), rgb(hue - 34, vivid, lightness + 12)].flat();
    // From one agent's to another's
    glow.colors = (glow.colors ?? colors).map((value, at) => value + (colors[at] - value) * drift);
    for (const [at, name] of ["one", "two", "three"].entries()) gl.uniform3f(uniform[name], ...glow.colors.slice(at * 3, at * 3 + 3));
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    return glow.level;
  };

  // --- Drawing ---

  const EDGE = 12;
  const NAME = 24;
  // Whether the glow is still its
  const glows = (agent) => glow?.of === agent && glow.level >= 0.012;
  const drawCursor = (agent, now, at) => {
    const { cursor, arrow, where } = agent;
    // Nothing it does goes without a place: where the user looks, until it
    // has one of its own
    if (agent.page?.removed) Object.assign(agent, { page: null, at: null, way: null });
    if (!agent.at && at) {
      const { x, y } = middle(at);
      const nth = [...agents.keys()].indexOf(agent.name);
      agent.page ??= pageNow();
      agent.at = { x, y: y + (nth * 40) / at.zoom };
    }
    const shown = Boolean(at) && ((!agent.leaving && activeOf(agent, now)) || glows(agent));
    cursor.style.opacity = shown ? (agent.phase && !agent.calls.size && now - agent.ended > QUIET ? 0.75 : 1) : 0;
    if (!at) return;
    if (cursor.parentElement !== layer) {
      cursor.style.setProperty("--ai", tint(agent));
      layer.append(cursor);
    }
    const here = isHere(agent);
    const [wide, high] = [layer.clientWidth, layer.clientHeight];
    const [x, y] = [(agent.at.x - at.x) * at.zoom, (agent.at.y - at.y) * at.zoom];
    // Its name's place covers what a pointer half under a panel would
    const away = !here ? "page" : x < 0 || y < 0 || x > wide - 6 || y > high - 6 || isCovered(x + 6, y + 8) ? "near" : null;
    if (cursor.dataset.away !== (away ?? undefined)) {
      if (away) cursor.dataset.away = away;
      else delete cursor.dataset.away;
      cursor.lastChild.title = away ? `Follow ${agent.name}` : "";
    }
    const on = here ? "" : `on ${agent.page.name}`;
    if (where.textContent !== on) where.textContent = on;
    const label = cursor.lastChild.offsetWidth;
    const side = away ? "" : [(x + label + 24 > wide || (isCovered(x + label + 12, y + 28) && !isCovered(x - label, y + 28))) && "left", y + 52 > high && "up"].filter(Boolean).join(" ");
    if (cursor.dataset.side !== side) cursor.dataset.side = side;
    let [left, top] = [x, y];
    if (away) {
      // One under the other, below the button to follow
      const slot = [...agents.values()].filter((one) => one.cursor.dataset.away === away).indexOf(agent) * (NAME + 4);
      const [low, high] = [room.y + EDGE, room.y + room.height - NAME - EDGE];
      const across = (x) => between(x, room.x + EDGE, Math.max(room.x + EDGE, room.x + room.width - label - EDGE));
      if (here) [left, top] = [across(x - label / 2), between(y - NAME / 2, low + slot, high - slot)];
      else [left, top] = [across(room.x + (room.width - label) / 2), low + (following ? 36 : 0) + slot];
      // Clear of toolbars and Ligma's window
      const covered = () => [0, 0.5, 1].some((part) => isCovered(left + label * part, top + NAME / 2));
      const [towards, down] = [Math.sign(room.x + room.width / 2 - left - label / 2), top > room.y + room.height / 2 ? -1 : 1];
      for (let tries = 0; tries < 14 && covered(); tries++) {
        if (!here || Math.abs(left + label / 2 - room.x - room.width / 2) < room.width / 4 || tries % 2) top += 12 * down;
        else left += 24 * towards;
      }
      if (here) arrow.style.transform = `rotate(${Math.atan2(y - top - NAME / 2, x - left - label / 2).toFixed(2)}rad)`;
    }
    cursor.style.transform = `translate(${left.toFixed(1)}px, ${top.toFixed(1)}px)`;
  };

  // The button at the top of the canvas while one is followed, or was until
  // the user moved the canvas
  const drawFollow = (now) => {
    const agent = agents.get(following);
    if (!agent) {
      bar?.root.remove();
      led?.remove();
      bar = led = null;
      return;
    }
    if (!bar) {
      const root = element("div", "ligma-ai-follow");
      const [main, stop] = [document.createElement("button"), document.createElement("button")];
      stop.innerHTML = '<svg width="8" height="8" viewBox="0 0 8 8" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" aria-hidden="true"><path d="m1 1 6 6M7 1 1 7"/></svg>';
      stop.title = "Stop following";
      stop.setAttribute("aria-label", "Stop following");
      main.addEventListener("click", () => follow(true, following));
      stop.addEventListener("click", () => follow(false));
      // Figma takes keys as shortcuts otherwise
      for (const type of ["keydown", "keyup"]) root.addEventListener(type, (event) => event.key !== "Escape" && event.stopPropagation());
      root.append(main, stop);
      led = element("div", "ligma-ai-led");
      led.setAttribute("aria-hidden", "true");
      bar = { root, main };
      layer.append(led, root);
    }
    const text = `${paused ? "Keep following" : "Following"} ${agent.name}`;
    if (bar.main.textContent !== text) bar.main.textContent = text;
    if (bar.main.disabled === paused) bar.main.disabled = !paused;
    led.style.opacity = paused ? 0 : 1;
    const color = tint(agent);
    if (bar.color !== color) for (const one of [bar.root, led]) one.style.setProperty("--ai", (bar.color = color));
    const width = bar.root.offsetWidth;
    const [left, top] = [Math.round(room.x + (room.width - width) / 2), room.y + EDGE];
    if (bar.place !== [left, top, room.width, room.height].join() || now - bar.checked > 700) {
      Object.assign(bar, { place: [left, top, room.width, room.height].join(), checked: now });
      let down = 0;
      while (down < 200 && [0, 0.5, 1].some((part) => isCovered(left + width * part, top + down + 14))) down += 12;
      bar.root.style.transform = `translate(${left}px, ${top + down}px)`;
      Object.assign(led.style, { transform: `translate(${room.x}px, ${room.y}px)`, width: `${room.width}px`, height: `${room.height}px` });
    }
  };
  let bar = null;
  let led = null;

  const loop = (now) => {
    looping = false;
    const canvas = figmaCanvas();
    if (!on) return clear();
    // Gone for a moment, as Figma puts up another
    if (!canvas) {
      if (!agents.size) return clear();
      glow?.gl?.getExtension("WEBGL_lose_context")?.loseContext();
      layer?.remove();
      layer = glow = bar = led = room = null;
      marks.clear();
      return wake(500);
    }
    const passed = Math.min(now - last, 100);
    last = now;
    if (!style.isConnected) (document.head ?? document.documentElement).append(style);
    if (!layer) {
      layer = element("div", "");
      layer.setAttribute("data-ligma-ai-canvas", "");
    }
    if (layer.parentElement !== canvas.parentElement) canvas.after(layer);
    const box = [canvas.offsetLeft, canvas.offsetTop, canvas.offsetWidth, canvas.offsetHeight].map((side) => `${side}px`);
    if (layer.dataset.box !== box.join()) {
      layer.dataset.box = box.join();
      [layer.style.left, layer.style.top, layer.style.width, layer.style.height] = box;
    }
    measure(now);
    const clock = Date.now();
    for (const agent of agents.values()) {
      hop(agent, now);
      step(agent, now);
    }
    track(now, passed);
    const at = view();
    lead(canvas, now, at);
    for (const agent of agents.values()) {
      drawCursor(agent, clock, at);
      if (glows(agent) && !agent.calls.size) agent.gone = 0;
      else if (!activeOf(agent, clock) || (agent.leaving && clock > agent.leaving)) {
        if (!agent.gone) agent.gone = clock;
        if (clock - agent.gone > 600) {
          agent.cursor.remove();
          agents.delete(agent.name);
          // Others may still be at work, but the user's cursor went with it
          if (following === agent.name) release();
        }
      } else {
        agent.gone = 0;
      }
    }
    if (!agents.size) unfollow();
    drawFollow(now);
    markRows(clock);
    if (at) {
      const page = pageNow()?.id;
      for (const { box, element: made, page: its } of marks) {
        made.style.visibility = its === page ? "" : "hidden";
        // No larger than the canvas, or so, as a layer zoomed in on is huge
        const [left, right] = [box.x - at.x, box.x + box.width - at.x].map((x) => between(x * at.zoom, -40, layer.clientWidth + 40));
        const [top, bottom] = [box.y - at.y, box.y + box.height - at.y].map((y) => between(y * at.zoom, -40, layer.clientHeight + 40));
        Object.assign(made.style, { transform: `translate(${left.toFixed(1)}px, ${top.toFixed(1)}px)`, width: `${(right - left).toFixed(1)}px`, height: `${(bottom - top).toFixed(1)}px` });
      }
    }
    // Left as it is once nothing has moved for long, such as while it asks
    const still = now - busy > QUIET;
    const level = drawGlow(clock, passed, at, still);
    if (!agents.size && !marks.size && level < 0.012) return clear();
    // With only the glow moving, slowly at that, a few frames a second do
    const place = at && [at.x, at.y, at.zoom].join();
    if (place !== lastView || (glow && !glow.steady) || marks.size || camera.aim || [...agents.values()].some((agent) => agent.way || agent.latest || agent.stops.length || agent.calls.size)) busy = now;
    lastView = place;
    wake(now - busy > QUIET ? 500 : now - busy > 1500 ? 80 : 0);
  };
  // The pages they're on, in Figma's list of them, after the people there
  // (page_avatars.rs). Only by CSS, as the rows are Figma's own
  const rows = document.createElement("style");
  const markRows = (now) => {
    const pages = new Map();
    for (const agent of agents.values()) {
      if (agent.page?.id && !agent.page.removed && (activeOf(agent, now) || glows(agent))) pages.set(agent.page.id, [...(pages.get(agent.page.id) ?? []), agent.name]);
    }
    const css = [...pages].map(
      ([id, names]) => `[data-page-row-id=${JSON.stringify(id)}]::after {
        content: ""; position: absolute; z-index: 1; right: 10px; top: 50%; width: ${names.length * 16 - 2}px; height: 16px; margin-top: -8px; pointer-events: none;
        background: ${names.map((name, at) => `${cursorImage(name)} ${at * 16}px 50% / auto 15px no-repeat`).join(", ")}; animation: ligma-ai-row 1.4s ease-in-out infinite alternate;
      }
      [data-page-row-id=${JSON.stringify(id)}] .ligma-page-people { margin-right: ${names.length * 16 + 2}px; }`,
    );
    const text = css.length ? `${css.join("\n")}\n@keyframes ligma-ai-row { from { transform: translate(1px, 1px); } to { transform: translate(-1px, -1px); } }\n@media (prefers-reduced-motion: reduce) { [data-page-row-id]::after { animation: none !important; } }` : "";
    if (rows.textContent !== text) rows.textContent = text;
    if (!text) rows.remove();
    else if (!rows.isConnected) (document.head ?? document.documentElement).append(rows);
  };
  let lastView = null;
  let busy = 0;
  let resting = 0;
  // In `pause` ms, or at the next frame
  const wake = (pause = 0) => {
    if (!on || (looping && (pause || !resting))) return;
    clearTimeout(resting);
    resting = 0;
    looping = true;
    if (pause) resting = setTimeout(() => ((resting = 0), requestAnimationFrame(loop)), pause);
    else requestAnimationFrame(loop);
  };
  const clear = () => {
    // Figma's page has few contexts to spare
    glow?.gl?.getExtension("WEBGL_lose_context")?.loseContext();
    layer?.remove();
    rows.remove();
    layer = glow = bar = led = room = null;
    marks.clear();
    for (const agent of agents.values()) agent.cursor.remove();
    agents.clear();
    unfollow();
  };

  // --- Following ---

  // The name of the one followed, and whether the user has moved the canvas
  // since, which leaves it to them until they ask for it again
  let following = null;
  let paused = false;
  // Follow each as it starts, by the setting, unless told not to this time
  let always = false;
  let declined = false;
  const isFollowed = (agent) => !paused && following === agent.name;
  // `aim` is where it's going, `speed` how fast, and `left` how Ligma last
  // left the view, to tell when someone moved it
  const camera = { aim: null, speed: { x: 0, y: 0, zoom: 0 }, left: null, moved: 0, page: null, going: false };

  const told = () => api.onfollow?.();
  const follow = (to, which) => {
    const agent = to && ((typeof which === "string" ? agents.get(which) : which) ?? [...agents.values()].sort((a, b) => b.calls.size - a.calls.size || b.ended - a.ended)[0]);
    Object.assign(camera, { aim: null, left: null, page: pageNow()?.id, speed: { x: 0, y: 0, zoom: 0 } });
    paused = false;
    if (agent) {
      following = agent.name;
      aimAt(agent.looks ?? agent.boxes, agent.at);
    } else {
      following = null;
      declined = !to;
      release();
    }
    told();
    wake();
  };
  const pause = () => {
    if (!following || paused) return;
    paused = true;
    camera.aim = null;
    release();
    told();
  };
  // Once none is left. It goes on with the next, unless the user went
  // elsewhere meanwhile
  const unfollow = () => {
    declined = false;
    camera.aim = null;
    release();
    if (!paused) return;
    paused = false;
    following = null;
    told();
  };

  const around = (boxes) => {
    const x = Math.min(...boxes.map((box) => box.x));
    const y = Math.min(...boxes.map((box) => box.y));
    return { x, y, width: Math.max(1, ...boxes.map((box) => box.x + box.width - x)), height: Math.max(1, ...boxes.map((box) => box.y + box.height - y)) };
  };
  const roomNow = () => room ?? { x: 0, y: 0, width: layer?.clientWidth || innerWidth, height: layer?.clientHeight || innerHeight };
  // The zoom at which `boxes` fill much of the canvas
  const fits = (boxes) => {
    const { width, height } = around(boxes);
    const space = roomNow();
    return between(Math.min((space.width * 0.62) / width, (space.height * 0.62) / height), 0.02, 1);
  };
  // Has the canvas go to `boxes`, unless they're in good view already, or to
  // the place `spot`
  const aimAt = (boxes, spot) => {
    const at = view();
    if (!at) return;
    if (!boxes?.length) {
      if (spot) camera.aim = { ...spot, zoom: at.zoom };
      return;
    }
    const box = around(boxes);
    const space = roomNow();
    const [left, top] = [(box.x - at.x) * at.zoom - space.x, (box.y - at.y) * at.zoom - space.y];
    const [width, height] = [box.width * at.zoom, box.height * at.zoom];
    const inside = left >= 0 && top >= 0 && left + width <= space.width && top + height <= space.height;
    if (inside && Math.max(width / space.width, height / space.height) > 0.1) {
      camera.aim = null;
      return;
    }
    // Small layers near each other don't make it zoom in and out
    const best = fits(boxes);
    const zoom = at.zoom < best && at.zoom > best * 0.4 && Math.max(width / space.width, height / space.height) > 0.1 ? at.zoom : best;
    camera.aim = { x: box.x + box.width / 2, y: box.y + box.height / 2, zoom };
  };

  // Eases `value` to `to`, as on a spring that doesn't bounce
  const ease = (value, to, key, passed, takes) => {
    const pull = 2 / takes;
    const part = pull * passed;
    const fade = 1 / (1 + part + 0.48 * part ** 2 + 0.235 * part ** 3);
    const gap = value - to;
    const drift = (camera.speed[key] + pull * gap) * passed;
    camera.speed[key] = (camera.speed[key] - pull * drift) * fade;
    return to + (gap + drift) * fade;
  };

  // Keeps the canvas on the cursor of the one followed, each frame
  const track = (now, passed) => {
    const agent = agents.get(following);
    const at = view();
    if (!agent || paused || !at || !layer) return;
    const page = pageNow();
    if (camera.going) return;
    if (camera.page && page && page.id !== camera.page) return pause();
    camera.page = page?.id;
    if (!isHere(agent)) {
      camera.going = true;
      const done = (there) => {
        camera.going = false;
        if (!there) return pause();
        Object.assign(camera, { page: pageNow()?.id, left: null, jump: true });
        if (following === agent.name) aimAt(agent.looks ?? agent.boxes, agent.at);
        wake();
      };
      window.figma.setCurrentPageAsync(agent.page).then(() => done(true), () => done(false));
      return;
    }
    const { left } = camera;
    const sized = left && (Math.abs(left.width * left.zoom - at.width * at.zoom) > 1 || Math.abs(left.height * left.zoom - at.height * at.zoom) > 1);
    if (sized) camera.left = null;
    // The keyboard moves the canvas as well
    else if (left && !camera.aim && now - camera.moved > 400) {
      const gone = Math.hypot(left.x + left.width / 2 - at.x - at.width / 2, left.y + left.height / 2 - at.y - at.height / 2) * at.zoom;
      if (gone > 3 || Math.abs(Math.log(at.zoom / left.zoom)) > 0.01) return pause();
    }
    const space = roomNow();
    // From the middle of the canvas to that of what panels leave of it
    const [aside, below] = [space.x + space.width / 2 - (at.width * at.zoom) / 2, space.y + space.height / 2 - (at.height * at.zoom) / 2];
    const from = { x: at.x + at.width / 2 + aside / at.zoom, y: at.y + at.height / 2 + below / at.zoom, zoom: at.zoom };
    const to = { ...from };
    const { aim } = camera;
    if (aim) {
      const views = (Math.hypot(aim.x - from.x, aim.y - from.y) * from.zoom) / Math.min(space.width, space.height);
      if (calm.matches || camera.jump) Object.assign(to, aim);
      else {
        const time = passed / 1000;
        // Further out on a long way, so it's seen where it goes
        const height = Math.log(aim.zoom) - (views > 1 ? Math.min(Math.log(views), 2.2) * 0.8 : 0);
        to.zoom = Math.exp(ease(Math.log(from.zoom), Math.max(height, Math.log(0.02)), "zoom", time, 0.3));
        to.x = ease(from.x, aim.x, "x", time, 0.26);
        to.y = ease(from.y, aim.y, "y", time, 0.26);
      }
      camera.jump = false;
      if (Math.hypot(aim.x - to.x, aim.y - to.y) * to.zoom < 0.5 && Math.abs(Math.log(aim.zoom / to.zoom)) < 0.002) {
        Object.assign(to, aim);
        Object.assign(camera, { aim: null, speed: { x: 0, y: 0, zoom: 0 } });
      }
    }
    // Whatever the way, the cursor stays in view with its name
    if (agent.at) {
      const [across, down] = [Math.max(40, space.width / 2 - 120), Math.max(40, space.height / 2 - 72)].map((most) => most / to.zoom);
      to.x = between(to.x, agent.at.x - across, agent.at.x + across);
      to.y = between(to.y, agent.at.y - down, agent.at.y + down);
    }
    if (Math.hypot(to.x - from.x, to.y - from.y) * to.zoom < 0.05 && Math.abs(to.zoom / from.zoom - 1) < 1e-4) {
      camera.left ??= at;
      return;
    }
    try {
      const { viewport } = window.figma;
      viewport.zoom = to.zoom;
      viewport.center = { x: to.x - aside / to.zoom, y: to.y - below / to.zoom };
      camera.moved = now;
      camera.left = view();
    } catch {
      pause();
    }
  };
  // The others in the file see the user's cursor where Figma last had the
  // pointer over the canvas. While they follow one, that's at its cursor,
  // unless they move the pointer there themselves. Figma looks only at
  // pointermove for it, and as it doesn't bubble, panels don't notice
  const pointed = { by: null, sent: 0, real: null, moved: -Infinity, held: false };
  const pointTo = (canvas, x, y) => canvas.dispatchEvent(new PointerEvent("pointermove", { clientX: x, clientY: y, pointerId: 1, pointerType: "mouse", isPrimary: true, button: -1 }));
  const lead = (canvas, now, at) => {
    const agent = agents.get(following);
    if (!agent?.at || paused || !at || !isHere(agent) || pointed.held || now - pointed.moved < 1000 || now - pointed.sent < 30) return;
    const [x, y] = [(agent.at.x - at.x) * at.zoom, (agent.at.y - at.y) * at.zoom];
    if (x < 0 || y < 0 || x > canvas.offsetWidth || y > canvas.offsetHeight) return;
    // The canvas moving under it moves it too
    const by = [agent.at.x, agent.at.y, at.x, at.y, at.zoom].join();
    if (pointed.by === by) return;
    const from = canvas.getBoundingClientRect();
    Object.assign(pointed, { by, sent: now });
    pointTo(canvas, from.left + x, from.top + y);
  };
  // Back to where the user's is
  const release = () => {
    if (!pointed.by) return;
    pointed.by = null;
    const canvas = figmaCanvas();
    if (canvas && pointed.real && !pointed.held) pointTo(canvas, ...pointed.real);
  };
  window.addEventListener(
    "pointermove",
    (event) => {
      if (!event.isTrusted) return;
      pointed.held = event.buttons !== 0;
      const place = [event.clientX, event.clientY];
      // WebKit sends one as well when something moves under the pointer
      if (event.target?.tagName !== "CANVAS" || place.join() === pointed.real?.join()) return;
      Object.assign(pointed, { real: place, moved: performance.now(), by: pointed.by && "user" });
    },
    { capture: true, passive: true },
  );
  for (const type of ["pointerdown", "pointerup", "pointercancel"]) window.addEventListener(type, (event) => event.isTrusted && (pointed.held = event.buttons !== 0), { capture: true, passive: true });

  // The cursors keep up with the canvas as it's moved
  for (const type of ["wheel", "pointermove"]) window.addEventListener(type, () => resting && wake(), { capture: true, passive: true });
  // Moving the canvas oneself leaves it to them
  for (const type of ["wheel", "pointerdown"]) window.addEventListener(type, (event) => event.target?.tagName === "CANVAS" && pause(), { capture: true, passive: true });

  // --- What happens ---

  const WORDS = { get_file: "Reading the page", find_nodes: "Searching", get_design_system: "Reading the design system", get_nodes: "Reading", get_screenshot: "Looking at", export_nodes: "Exporting", edit: "Editing" };
  const PAGE_WORDS = { get_nodes: "Reading the page", get_screenshot: "Looking at the page", export_nodes: "Exporting the page" };
  // Layers a call names before it runs
  const named = (tool, { nodes, node, changes }) => {
    if (tool === "edit") return (changes ?? []).flatMap((change) => [change?.node, change?.parent, ...(Array.isArray(change?.nodes) ? change.nodes : [])]).filter((id) => /^[\dI]/.test(id ?? ""));
    const ids = [...(nodes ?? []), ...(node ? [node] : [])];
    if (ids.length && !ids.includes("selection")) return ids;
    return ["get_nodes", "get_screenshot", "export_nodes"].includes(tool) ? window.figma.currentPage.selection.map(({ id }) => id) : [];
  };
  const quietly = (run) => {
    try {
      Promise.resolve(run()).catch((error) => console.warn("Ligma: couldn't show it on the canvas", error));
    } catch (error) {
      console.warn("Ligma: couldn't show it on the canvas", error);
    }
  };

  // Until Figma has drawn the file
  let loading = 0;
  const api = {
    start(id, client, tool, args) {
      if (!on || !figmaCanvas()) return;
      quietly(async () => {
        const agent = agentOf(client);
        agent.leaving = 0;
        agent.calls.set(id, tool);
        const turn = ++agent.turn;
        wake();
        const word = WORDS[tool] ?? "";
        const ids = named(tool, args);
        const places = await find(ids);
        const page = places.length ? null : await findPage([...ids, ...(args.page ? [args.page] : [])]);
        if (turn !== agent.turn) return;
        if (places.length) {
          // An edit lights up what it did once it's done
          if (tool === "edit") visit(agent, places.slice(0, 1), "read", word);
          else visit(agent, places, "read", word);
          return;
        }
        say(agent, PAGE_WORDS[tool] ?? word);
        // On the page it's about, or where it was. Until it has a place, it
        // comes in where the user looks
        if (page && page.id !== agent.page?.id) {
          const [first] = page.children ?? [];
          Object.assign(agent, { page, way: null, at: first?.absoluteBoundingBox ? { x: first.absoluteBoundingBox.x, y: first.absoluteBoundingBox.y } : { x: 0, y: 0 }, looks: null, boxes: null });
        }
      });
    },
    end(id, result) {
      const agent = [...agents.values()].find((one) => one.calls.has(id));
      if (!agent) return;
      const tool = agent.calls.get(id);
      agent.calls.delete(id);
      agent.ended = Date.now();
      quietly(async () => {
        const ids = tool === "edit" && result ? [...(result.added ?? []), ...(result.changed ?? [])].map((one) => one.id) : [];
        if (ids.length) {
          const turn = ++agent.turn;
          const places = await find(ids);
          if (turn === agent.turn && places.length) {
            if (glow) glow.pulse = 1;
            visit(agent, places, "edit", WORDS.edit);
          }
        }
        // Long enough to read, or to get there first
        const { turn } = agent;
        setTimeout(() => turn === agent.turn && !agent.calls.size && !agent.stops.length && agent.phase !== "asking" && say(agent, ""), 2200);
      });
    },
    // The layer an edit is at, which may take a while to get through them all
    working(client, node) {
      const agent = agents.get(client);
      if (agent) agent.latest = node;
    },
    // The file's cards, whether to show anything at all, and whether to
    // follow them without being asked
    tasks({ cards = [], canvas = true, follow: follows = false }) {
      on = canvas;
      always = follows;
      clearTimeout(loading);
      if (!on) {
        clear();
        if (following === null) return;
        following = null;
        return told();
      }
      if (cards.length && !figmaCanvas()) {
        loading = setTimeout(() => api.tasks({ cards, canvas, follow: follows }), 1000);
        return;
      }
      quietly(() => {
        const phases = new Map();
        for (const card of cards) if (card.phase !== "review" && phases.get(card.client)?.phase !== "asking") phases.set(card.client, card);
        for (const [client, card] of phases) {
          const agent = agentOf(client);
          const asked = card.phase === "asking" && agent.phase !== "asking";
          if (!agent.phase && !agent.ended) agent.ended = Date.now();
          agent.phase = card.phase;
          agent.leaving = 0;
          // On its own, so the other agents are as in these cards by the time
          // newer ones come
          if (asked) quietly(() => ask(agent, card));
          else if (card.phase === "working" && agent.status.textContent === "Waiting for you") {
            say(agent, "");
          }
          wake();
        }
        for (const [client, agent] of agents) {
          if (!agent.phase || phases.has(client)) continue;
          agent.phase = null;
          // Its task is over
          agent.turn++;
          halt(agent);
          const done = cards.some((card) => card.client === client && card.phase === "review" && !card.stopped);
          say(agent, done ? "Done" : "");
          if (done && glow) glow.pulse = 1;
          agent.leaving = 0;
          setTimeout(() => !agent.phase && !agent.calls.size && (agent.leaving = Date.now()), done ? 1600 : 0);
        }
      });
    },
    get following() {
      return following !== null && !paused;
    },
    // Whether there's anything to follow
    get shows() {
      return on && agents.size > 0;
    },
    follow,
    onfollow: null,
    // What Figma's panels leave of the canvas, which window.js knows
    edges: null,
  };
  const ask = async (agent, card) => {
    const turn = ++agent.turn;
    halt(agent);
    const places = await find([...card.ask.areas, ...card.ask.deletes].map(({ id }) => id));
    if (turn !== agent.turn) return;
    if (places.length) visit(agent, places.slice(0, 1), "read");
    say(agent, "Waiting for you");
    wake();
  };
  window.__ligmaMcpCanvas = api;
})();
