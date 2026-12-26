// Runs in Figma tabs. Shows on the canvas what AI tools do there, as Figma
// shows other people: each has a cursor with its name, which goes to the
// layers it reads and edits. Those light up as it gets to them, and a glow
// in its color runs along the canvas's edge while it works, strongest
// towards where it is. Following one moves the canvas along with it
//
// window.js tells it of calls with `start` and `end`, and of tasks with
// `tasks`. It's all in one element over the canvas that takes no clicks,
// and is gone, with its drawing loop, once nothing has happened for a while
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

  // Hue, saturation and lightness of the cursor, dark enough for white text.
  // Others get one by their name
  const COLORS = { claude: [16, 54, 46], codex: [160, 84, 28], cursor: [250, 55, 58], gemini: [221, 70, 52], "visual studio code": [205, 100, 38], windsurf: [174, 80, 27], antigravity: [268, 55, 54] };
  const HUES = [330, 205, 262, 28, 145, 190, 300];
  const colorOf = (name) => {
    const key = Object.keys(COLORS).find((one) => name.toLowerCase().startsWith(one));
    if (key) return COLORS[key];
    const sum = [...name].reduce((sum, letter) => sum + letter.codePointAt(0), 0);
    return [HUES[sum % HUES.length], 60, 42];
  };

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
    [data-away] > svg { opacity: 0; }
    [data-away] > .ligma-ai-name { inset: 0 auto auto 0; border-radius: 12px; pointer-events: auto; cursor: pointer; }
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

  const figmaCanvas = () => [...document.querySelectorAll("canvas")].find((one) => !layer?.contains(one));
  const view = () => {
    try {
      const { bounds, zoom } = window.figma.viewport;
      return { x: bounds.x, y: bounds.y, width: bounds.width, height: bounds.height, zoom };
    } catch {
      return null;
    }
  };
  const pageOf = (node) => (node && node.type !== "PAGE" ? pageOf(node.parent) : node);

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

  const POINTER = '<svg width="18" height="20" viewBox="0 0 18 20" aria-hidden="true"><path d="M1.6 1.3 16 8.2c.8.4.7 1.500-.1 1.800l-5.700 1.800a1.500 1.500 0 0 0-.9.8l-2.700 5.400c-.4.8-1.600.7-1.800-.2L.5 2.300c-.1-.7.5-1.300 1.100-1z" fill="var(--ai)" stroke="#fff" stroke-width="1.250" stroke-linejoin="round"/></svg>';
  const agentOf = (name) => {
    let agent = agents.get(name);
    if (agent) return agent;
    const [hue, saturation, lightness] = colorOf(name);
    const cursor = element("div", "ligma-ai-cursor");
    cursor.innerHTML = POINTER;
    const label = element("div", "ligma-ai-name");
    const [title, status] = [document.createElement("b"), document.createElement("span")];
    title.textContent = name;
    label.append(title, status);
    label.addEventListener("click", () => agent.boxes?.length && glide(agent.boxes, true));
    cursor.append(label);
    cursor.style.opacity = 0;
    agent = { name, hue, saturation, lightness, cursor, status, calls: new Map(), ended: 0, phase: null, at: null, way: null, stops: [], turn: 0, boxes: null, page: null };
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
    const current = window.figma.currentPage;
    // Another takes over once the one followed is gone
    if (following && !agents.has(following)) following = agent.name;
    if (following === agent.name && places.length) {
      const { page } = places[0];
      if (page && page !== current) {
        window.figma.setCurrentPageAsync(page).then(() => visit(agent, places, kind, word), () => {});
        return;
      }
      glide(places.map(({ box }) => box));
    }
    agent.page = places[0]?.page ?? current;
    agent.boxes = places.map(({ box }) => box);
    const rows = [...places].sort((a, b) => a.box.y - b.box.y || a.box.x - b.box.x);
    // What it didn't get to yet lights up now
    for (const stop of agent.stops) stop.arrive?.();
    const each = Math.ceil(rows.length / STOPS);
    agent.stops = [];
    for (let at = 0; at < rows.length; at += each) {
      const group = rows.slice(at, at + each);
      agent.stops.push({
        box: group[0].box,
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
  const halt = (agent) => Object.assign(agent, { stops: [], way: null });

  const next = (agent, now) => {
    const stop = agent.stops.shift();
    const at = view();
    if (!stop || !at) return;
    const { x, y, width, height } = seen(stop.box, at);
    const to = { x: x + width * 0.62, y: y + height * 0.6 };
    if (!agent.at || calm.matches) {
      agent.at = to;
      stop.arrive();
      agent.rest = now + 160;
      return;
    }
    const far = Math.hypot(to.x - agent.at.x, to.y - agent.at.y) * at.zoom;
    agent.way = { from: agent.at, to, began: now, takes: between(180 + far * 0.6, 220, agent.stops.length ? 420 : 640), stop };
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
    if (!layer || page !== window.figma.currentPage || marks.size >= MARKS * 2) return;
    const made = element("div", "ligma-ai-mark");
    made.style.setProperty("--ai", tint(agent));
    made.style.setProperty("--ai-soft", `hsl(${agent.hue} ${agent.saturation}% ${agent.lightness}% / .22)`);
    const frame = element("div", "ligma-ai-frame");
    const mark = { box, element: made };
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
    glow.level += (wanted - glow.level) * (1 - Math.exp(-passed / (wanted > glow.level ? 260 : 700)));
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
    const place = of.at && at ? { x: between(((of.at.x - at.x) * at.zoom) / wide, 0, 1), y: between(((of.at.y - at.y) * at.zoom) / high, 0, 1) } : { x: 0.5, y: 0.5 };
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
  const drawCursor = (agent, now, at) => {
    const { cursor } = agent;
    const shown = Boolean(at && agent.at) && !agent.leaving && activeOf(agent, now) && agent.page === window.figma.currentPage;
    cursor.style.opacity = shown ? (agent.phase && !agent.calls.size && now - agent.ended > QUIET ? 0.6 : 1) : 0;
    if (!at || !agent.at) return;
    if (cursor.parentElement !== layer) {
      cursor.style.setProperty("--ai", tint(agent));
      layer.append(cursor);
    }
    const [wide, high] = [layer.clientWidth, layer.clientHeight];
    const [x, y] = [(agent.at.x - at.x) * at.zoom, (agent.at.y - at.y) * at.zoom];
    const away = x < 0 || y < 0 || x > wide || y > high;
    cursor.toggleAttribute("data-away", away && shown);
    cursor.title = away ? `Go to ${agent.name}` : "";
    const label = cursor.lastChild.offsetWidth;
    const side = away ? "" : [x + label + 24 > wide && "left", y + 52 > high && "up"].filter(Boolean).join(" ");
    if (cursor.dataset.side !== side) cursor.dataset.side = side;
    // At the edge, its name alone says which way it is, clear of the others'
    const slot = away ? [...agents.values()].filter((one) => one.cursor.hasAttribute("data-away")).indexOf(agent) * (NAME + 4) : 0;
    const [left, top] = away ? [between(x - label / 2, EDGE, wide - label - EDGE), between(y - NAME / 2, EDGE + slot, high - NAME - EDGE - slot)] : [x, y];
    cursor.style.transform = `translate(${left.toFixed(1)}px, ${top.toFixed(1)}px)`;
  };

  const loop = (now) => {
    looping = false;
    const canvas = figmaCanvas();
    if (!canvas || !on) return clear();
    const passed = Math.min(now - last, 100);
    last = now;
    if (!style.isConnected) (document.head ?? document.documentElement).append(style);
    if (!layer) {
      layer = element("div", "");
      layer.setAttribute("data-ligma-ai-canvas", "");
      layer.setAttribute("aria-hidden", "true");
    }
    if (layer.parentElement !== canvas.parentElement) canvas.after(layer);
    const box = [canvas.offsetLeft, canvas.offsetTop, canvas.offsetWidth, canvas.offsetHeight].map((side) => `${side}px`);
    if (layer.dataset.box !== box.join()) {
      layer.dataset.box = box.join();
      [layer.style.left, layer.style.top, layer.style.width, layer.style.height] = box;
    }
    const at = view();
    const clock = Date.now();
    for (const agent of agents.values()) {
      step(agent, now);
      drawCursor(agent, clock, at);
      if (!activeOf(agent, clock) || (agent.leaving && clock > agent.leaving)) {
        if (!agent.gone) agent.gone = clock;
        if (clock - agent.gone > 600) {
          agent.cursor.remove();
          agents.delete(agent.name);
        }
      } else {
        agent.gone = 0;
      }
    }
    if (at) {
      for (const { box, element: made } of marks) {
        // No larger than the canvas, or so, as a layer zoomed in on is huge
        const [left, right] = [box.x - at.x, box.x + box.width - at.x].map((x) => between(x * at.zoom, -40, layer.clientWidth + 40));
        const [top, bottom] = [box.y - at.y, box.y + box.height - at.y].map((y) => between(y * at.zoom, -40, layer.clientHeight + 40));
        Object.assign(made.style, { transform: `translate(${left.toFixed(1)}px, ${top.toFixed(1)}px)`, width: `${(right - left).toFixed(1)}px`, height: `${(bottom - top).toFixed(1)}px` });
      }
    }
    // Left as it is once nothing has moved for long, such as while it asks
    const still = now - busy > QUIET;
    const level = drawGlow(clock, passed, at, still);
    moveView(now);
    if (!agents.size && !marks.size && level < 0.004) return clear();
    // With only the glow moving, slowly at that, a few frames a second do
    const place = at && [at.x, at.y, at.zoom].join();
    if (place !== lastView || (glow && !glow.steady) || marks.size || moving || [...agents.values()].some((agent) => agent.way || agent.stops.length || agent.calls.size)) busy = now;
    lastView = place;
    wake(now - busy > QUIET ? 500 : now - busy > 1500 ? 80 : 0);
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
    layer = glow = null;
    marks.clear();
    for (const agent of agents.values()) agent.cursor.remove();
    agents.clear();
  };

  // --- Following ---

  // The name of the one followed
  let following = null;
  let moving = null;
  const follow = (to) => {
    const agent = to && [...agents.values()].sort((a, b) => b.calls.size - a.calls.size || b.ended - a.ended)[0];
    following = agent?.name ?? null;
    if (!agent) moving = null;
    else if (agent.boxes) {
      const { name, page, boxes } = agent;
      if (!page || page === window.figma.currentPage) glide(boxes);
      else window.figma.setCurrentPageAsync(page).then(() => following === name && glide(boxes), () => {});
    }
  };
  // Moves the canvas to `boxes`, unless they're in good view already
  const glide = (boxes, anyway = false) => {
    const at = view();
    if (!at || !boxes.length) return;
    const left = Math.min(...boxes.map(({ x }) => x));
    const top = Math.min(...boxes.map(({ y }) => y));
    const width = Math.max(1, ...boxes.map((box) => box.x + box.width - left));
    const height = Math.max(1, ...boxes.map((box) => box.y + box.height - top));
    const inside = left >= at.x && top >= at.y && left + width <= at.x + at.width && top + height <= at.y + at.height;
    if (inside && !anyway && Math.max(width / at.width, height / at.height) > 0.12) return;
    const [wide, high] = [at.width * at.zoom, at.height * at.zoom];
    const zoom = between(Math.min((wide * 0.6) / width, (high * 0.6) / height), 0.02, 1);
    const from = { x: at.x + at.width / 2, y: at.y + at.height / 2, zoom: at.zoom };
    const to = { x: left + width / 2, y: top + height / 2, zoom };
    moving = { from, to, began: null, takes: calm.matches ? 0 : 700 };
    wake();
  };
  const moveView = (now) => {
    if (!moving) return;
    moving.began ??= now;
    const { from, to, began, takes } = moving;
    const part = takes ? between((now - began) / takes, 0, 1) : 1;
    const along = smooth(part);
    const zoom = from.zoom * (to.zoom / from.zoom) ** along;
    // Zooming in or out, the place moves as much on screen all along
    const way = from.zoom === to.zoom ? along : (1 / from.zoom - 1 / zoom) / (1 / from.zoom - 1 / to.zoom);
    try {
      const { viewport } = window.figma;
      viewport.zoom = zoom;
      viewport.center = { x: from.x + (to.x - from.x) * way, y: from.y + (to.y - from.y) * way };
    } catch {
      moving = null;
    }
    if (part === 1) moving = null;
  };
  // The cursors keep up with the canvas as it's moved
  for (const type of ["wheel", "pointermove"]) window.addEventListener(type, () => resting && wake(), { capture: true, passive: true });
  // Moving the canvas oneself ends it, as in Figma
  for (const type of ["wheel", "pointerdown"]) {
    window.addEventListener(
      type,
      (event) => {
        if (!(following || moving) || event.target?.tagName !== "CANVAS") return;
        moving = null;
        if (!following) return;
        following = null;
        api.onfollow?.();
      },
      { capture: true, passive: true },
    );
  }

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
        const places = await find(named(tool, args));
        if (turn !== agent.turn) return;
        if (places.length) {
          // An edit lights up what it did once it's done
          if (tool === "edit") visit(agent, places.slice(0, 1), "read", word);
          else visit(agent, places, "read", word);
          return;
        }
        say(agent, PAGE_WORDS[tool] ?? word);
        agent.page = window.figma.currentPage;
        const at = view();
        // Without a place of its own, it comes in where the user looks
        if (!agent.at && at) agent.at = { x: at.x + at.width / 2, y: at.y + at.height / 2 };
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
    // The file's cards, and whether to show anything at all
    tasks({ cards = [], canvas = true }) {
      on = canvas;
      clearTimeout(loading);
      if (!on) return clear();
      if (cards.length && !figmaCanvas()) {
        loading = setTimeout(() => api.tasks({ cards, canvas }), 1000);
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
      return following !== null;
    },
    // Whether there's anything to follow
    get shows() {
      return on && agents.size > 0;
    },
    follow,
    onfollow: null,
  };
  const ask = async (agent, card) => {
    const turn = ++agent.turn;
    halt(agent);
    const places = await find([...card.ask.areas, ...card.ask.deletes].map(({ id }) => id));
    if (turn !== agent.turn) return;
    if (places.length) visit(agent, places.slice(0, 1), "read");
    else if (!agent.at) agent.at = middle();
    agent.page ??= window.figma.currentPage;
    say(agent, "Waiting for you");
    wake();
  };
  const middle = () => {
    const at = view();
    return at && { x: at.x + at.width / 2, y: at.y + at.height / 2 };
  };
  window.__ligmaMcpCanvas = api;
})();
