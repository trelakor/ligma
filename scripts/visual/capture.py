# Records what the visual tests draw (see docs/DEVELOPMENT.md): the scenes of
# scenes.js and the edits of edits.js, as Figma sends them to Ligma, with the
# images in them. Draws them in Figma's tab on a page of its own, __visual,
# which it removes
#
#   python capture.py <what> [name...]
#
# scenes, edits, drags or overlays, with Ligma's renderer on, or figma for
# how Figma's own renderer draws the scenes, with Ligma's off (restart.ps1
# -Figma), after the scenes: the seeded scene's noise is made as its scene's
# recorded, on a page of its own, __seeds, kept till Figma's pictures of it
# are taken.
# LIGMA_FILE has to be the key of the file to draw in, from its URL: this
# edits it
import base64, hashlib, json, os, re, struct, sys, time, zipfile
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "feel"))
import cdp, charts  # noqa: E402

DATA = os.path.normpath(os.path.join(HERE, "..", "..", "src-tauri", "tests", "visual"))

# Where each scene is looked at: what corner of the page is at the corner of
# the picture, device pixels a unit and the picture's size in device pixels
VIEWS = json.load(open(os.path.join(DATA, "views.json")))
EDITED = (0, 0, 1, 780, 680)

# Copies each frame as it's sent to Ligma, and the header Ligma's script
# writes for it, which it makes while it's sent
TAP = r"""
if (window.__tap) return 1;
const post = MessagePort.prototype.postMessage, stringify = JSON.stringify;
const tap = (window.__tap = { post, stringify, frames: [], header: null });
JSON.stringify = function (value) { const out = stringify.apply(this, arguments); if (value && value.session && "released" in value) tap.header = out; return out; };
MessagePort.prototype.postMessage = function (message) {
  const f = message?.method === "sendCanvasFrameToRenderWorker" ? message.params.frame : null;
  if (!f) return post.apply(this, arguments);
  const parts = [].concat(f.renderTreeForest), forest = new Uint8Array(parts.reduce((n, part) => n + part.length, 0));
  let at = 0;
  for (const part of parts) { forest.set(part, at); at += part.length; }
  const ui = f.uiCommands instanceof Uint8Array ? f.uiCommands.slice() : new Uint8Array(0);
  const to = { scale: f.canvasToPixels?.scale, x: f.canvasToPixels?.offset?.x, y: f.canvasToPixels?.offset?.y, dpr: f.devicePixelRatio };
  tap.header = null;
  try { return post.apply(this, arguments); } finally { tap.frames.push({ header: tap.header, forest, ui, to }); }
};
return 1
"""
UNTAP = "if (window.__tap) { MessagePort.prototype.postMessage = __tap.post; JSON.stringify = __tap.stringify; delete window.__tap; } return 1"
TAKE = r"""
const b64 = (u) => { let s = ""; for (let i = 0; i < u.length; i += 8192) s += String.fromCharCode(...u.subarray(i, i + 8192)); return btoa(s); };
const frames = __tap.frames; __tap.frames = [];
return frames.map((f) => [f.header, b64(f.forest), b64(f.ui), f.to])
"""
IMAGES = r"""
const hashes = new Set();
for (const n of figma.currentPage.findAll(() => true)) for (const key of ["fills", "strokes"]) for (const paint of Array.isArray(n[key]) ? n[key] : []) if (paint.imageHash) hashes.add(paint.imageHash);
// Of a GIF that moves Figma draws a picture it makes of it, which isn't told
if (hashes.has("fbdd6659d6eb516660f8f10d8cd20a67e6480fd8")) hashes.add("eee18635b3a3e0970b1a891132c277af7bb65d1a");
const out = {};
for (const hash of hashes) {
  const u = await figma.getImageByHash(hash).getBytesAsync();
  let s = ""; for (let i = 0; i < u.length; i += 8192) s += String.fromCharCode(...u.subarray(i, i + 8192));
  out[hash] = btoa(s);
}
return out
"""

SCHEMA = r"""
const find = %s;
const bytes = find(new Uint8Array(await (await fetch(Fig.fullscreenURLs["compiled_wasm.wasm"], { credentials: "omit" })).arrayBuffer()));
let s = ""; for (let i = 0; i < bytes.length; i += 8192) s += String.fromCharCode(...bytes.subarray(i, i + 8192));
return btoa(s)
"""

# What Figma's canvas has in a rectangle of it once it's drawn all it's going
# to, taken as it draws, as the canvas holds it only till it's on screen.
# Not from the screen, where it's put between pixels. The page is under a sheet
# meanwhile, as Figma draws an outline round the layer the pointer's over, on
# the canvas or in the layers panel, and round those selected: false if any was
DRAWN = r"""
const [x, y, w, h] = [%d, %d, %d, %d], canvas = document.querySelector(".gpu-view-content canvas");
const copy = new OffscreenCanvas(w, h), ctx = copy.getContext("2d", { willReadFrequently: true });
const sheet = document.body.appendChild(document.createElement("div"));
sheet.style.cssText = "position: fixed; inset: 0; z-index: 2147483647";
await new Promise((done) => setTimeout(done, 300));
const alone = () => !figma.currentPage.selection.length && [...document.querySelectorAll(":hover")].every((over) => over.contains(sheet));
const before = alone();
const box = document.body.appendChild(document.createElement("div"));
box.style.cssText = "position: fixed; width: 1px; height: 1px; visibility: hidden";
const c = figma.viewport.center;
let last = null, quiet = performance.now();
await new Promise((done) => {
  // Told of after every animation frame's callback, before it's shown
  const after = new ResizeObserver(() => {
    ctx.clearRect(0, 0, w, h);
    ctx.drawImage(canvas, -x, -y);
    const now = ctx.getImageData(0, 0, w, h);
    const words = new Uint32Array(now.data.buffer);
    if (words.some((word) => word) && !(last && words.every((word, i) => word === last[i]))) [last, quiet] = [words, performance.now()];
    if (performance.now() - quiet > 1500) { after.disconnect(); done(); }
  });
  after.observe(box);
  let n = 0;
  const step = () => { if (!box.isConnected) return; box.style.width = `${1 + (n++ %% 2)}px`; requestAnimationFrame(step); };
  requestAnimationFrame(step);
  figma.viewport.center = { x: c.x + 20 / figma.viewport.zoom, y: c.y };
  setTimeout(() => { figma.viewport.center = c; }, 100);
});
const clean = before && alone();
box.remove();
sheet.remove();
if (!last) return null;
if (!clean) return false;
ctx.putImageData(new ImageData(new Uint8ClampedArray(last.buffer), w, h), 0, 0);
const bytes = new Uint8Array(await (await copy.convertToBlob({ type: "image/png" })).arrayBuffer());
let s = ""; for (let i = 0; i < bytes.length; i += 8192) s += String.fromCharCode(...bytes.subarray(i, i + 8192));
return btoa(s)
"""

def js(*names):
    text = "".join(open(os.path.join(HERE, name), encoding="utf-8").read() for name in names)
    return f"const CHARTS = {json.dumps(charts.made())};\n{text}" if "CHARTS" in text else text

class Frame:
    def __init__(self, header, forest, ui, to):
        self.header = json.loads(header) if header else None
        self.forest, self.ui, self.to = base64.b64decode(forest), base64.b64decode(ui), to

    # As Ligma gets it, where only `crop` of the canvas is there, with
    # nothing about the page or the computer it came from
    def body(self, seq, crop, ui=False):
        h = dict(self.header)
        x, y, w, height = crop
        h.update(session="visual", seq=seq, at=0, cx=0, cy=0, cw=w / h["dpr"], ch=height / h["dpr"], ox=h["ox"] - x, oy=h["oy"] - y, ui=len(self.ui) if ui else 0, visible=True)
        h.pop("page", None)
        if not ui: h.pop("guides", None)
        head = json.dumps(h, separators=(",", ":")).encode()
        return struct.pack("<I", len(head)) + head + self.forest + (self.ui if ui else b"")

class Tab:
    def __init__(self):
        self.p = cdp.Page(os.environ["LIGMA_FILE"])
        self.was = self.p.eval("const left = figma.currentPage.name.startsWith('__'); return [left ? figma.root.children.find((c) => !c.name.startsWith('__')).id : figma.currentPage.id, figma.viewport.center, figma.viewport.zoom]")
        self.dpr, self.canvas = self.p.eval("const r = document.querySelector('.gpu-view-content canvas').getBoundingClientRect(); return [devicePixelRatio, [r.x, r.y, r.width, r.height]]")
        # What the frames are written in, as Figma adds to it over time
        schema = base64.b64decode(self.p.eval(SCHEMA % open(os.path.join(DATA, "..", "..", "src", "native_renderer", "rt_schema.js"), encoding="utf-8").read().strip().rstrip(";")))
        self.schema = hashlib.sha256(schema).hexdigest()[:8]
        os.makedirs(os.path.join(DATA, "schemas"), exist_ok=True)
        with open(os.path.join(DATA, "schemas", self.schema + ".bkiwi"), "wb") as f: f.write(schema)
        self.p.eval(TAP)

    def done(self):
        self.p.eval(UNTAP)
        self.p.eval(js("lib.js") + """await tidy(); const [id, c, z] = %s; const page = figma.root.children.find((c) => c.name === '__visual');
await figma.setCurrentPageAsync(await figma.getNodeByIdAsync(id)); page?.remove(); figma.viewport.center = c; figma.viewport.zoom = z; figma.currentPage.selection = []; return 1""" % json.dumps(self.was))

    def take(self):
        return [Frame(*frame) for frame in self.p.eval(TAKE)]

    # What's sent till nothing has been for `still` seconds
    def settled(self, still=0.35, most=8):
        frames, quiet, end = [], time.time(), time.time() + most
        while time.time() < end and time.time() - quiet < still:
            time.sleep(0.08)
            came = self.take()
            # Frames with nothing new in them come as the page likes
            if any(len(f.forest) > 16 or (f.header or {}).get("mode") == 0 for f in came): quiet = time.time()
            frames += came
        return frames

    # The view put so (x, y) is at the corner of a picture in the middle of
    # the canvas, away from what Figma puts over its edges
    def look(self, x, y, scale, w, h):
        self.p.eval(f"figma.viewport.zoom = {scale / self.dpr}; figma.viewport.center = {{x: {x + w / 2 / scale}, y: {y + h / 2 / scale}}}; return 1")

    # The whole scene, asked for again. Figma sends it with its next frame,
    # which takes the view moving, there and back
    def whole(self):
        self.take()
        for _ in range(10):
            self.p.eval("""window.__ligmaHook.resync(); const c = figma.viewport.center;
figma.viewport.center = { x: c.x + 20, y: c.y }; await new Promise((done) => setTimeout(done, 60)); figma.viewport.center = c; return 1""")
            came = self.settled()
            at = next((i for i in reversed(range(len(came))) if came[i].header and came[i].header["mode"] == 0), None)
            if at is not None: return came[at:]
        raise SystemExit("Figma didn't send the whole scene: is Ligma's renderer on?")

def crop(frame, x, y, w, h):
    scale, ox, oy = (frame.header["scale"], frame.header["ox"], frame.header["oy"]) if frame.header else (frame.to["scale"], frame.to["x"], frame.to["y"])
    # From the nearest pixel, so the view's part of one stays
    return [round(ox + x * scale), round(oy + y * scale), w, h]

# The shaders a scene has, with code of our own, as Figma's is theirs
def code(bodies):
    with open(os.path.join(HERE, "shader.js"), "rb") as f: ours = f.read()
    return {id.decode(): ours for body in bodies for id in re.findall(rb"CodeComponentId:([0-9a-f]+/[0-9]+)", body)}

def save(path, bodies, meta, images):
    path = os.path.join(DATA, path)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    def add(z, name, data):
        # The same each time it's the same, so git sees no change
        z.writestr(zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0)), data, zipfile.ZIP_DEFLATED, 9)
    with zipfile.ZipFile(path, "w") as z:
        add(z, "meta.json", json.dumps(meta, indent=1))
        add(z, "frames", b"".join(struct.pack("<I", len(body)) + body for body in bodies))
        for hash, data in sorted(images.items()): add(z, f"images/{hash}", base64.b64decode(data))
        for id, data in sorted(code(bodies).items()): add(z, f"code/{id}", data)
    print(f"  {os.path.relpath(path, DATA)}: {len(bodies)} frames, {sum(map(len, bodies)) // 1024} KB, {len(images)} images, {os.path.getsize(path) // 1024} KB saved")

# Scenes of noise and texture with seeds of their own, which only Figma's own
# effects panel gives, so they're added there, by clicks sent to the tab
# alone, on a page of their own the scenes copy them from. It's kept from
# recording the scenes, with Ligma's renderer on, till Figma's pictures of
# them are taken, with it off, then removed
SEEDED = ["seeded"]
SEEDS = [("noise", "Noise"), ("other noise", "Noise"), ("texture", "Texture")]

def click(tab, at):
    x, y = at
    tab.p.mouse("mouseMoved", x, y, wait=True)
    time.sleep(0.1)
    tab.p.mouse("mousePressed", x, y, "left", 1, 1, wait=True)
    tab.p.mouse("mouseReleased", x, y, "left", 0, 1, wait=True)

def seeds(tab):
    p = tab.p
    p.eval("figma.root.children.find((page) => page.name === '__seeds')?.remove(); return 1")
    ids = p.eval("const page = figma.createPage(); page.name = '__seeds'; await figma.setCurrentPageAsync(page); return %s.map(([name], i) => { const n = figma.createRectangle(); page.appendChild(n); n.resize(20, 20); n.x = i * 40; n.name = name; return n.id })" % json.dumps(SEEDS))
    for id, (_, kind) in zip(ids, SEEDS):
        p.key("Escape", "Escape", 27)
        p.eval(f"figma.currentPage.selection = [await figma.getNodeByIdAsync({json.dumps(id)})]; return 1")
        time.sleep(0.8)
        add = p.eval("const b = document.querySelector('[data-testid=\"effectsPanel.effectsList.addButton\"]'); if (!b) return null; const r = b.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]")
        if not add: raise SystemExit("Figma's panel has no Add effect")
        click(tab, add)
        time.sleep(0.6)
        item = p.eval("const item = [...document.querySelectorAll('[data-fpl-floating-overlay] [role=menuitem]')].find((i) => i.innerText.trim().split('\\n')[0] === %s); if (!item) return null; const r = item.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]" % json.dumps(kind))
        if not item: raise SystemExit(f"Figma's effects have no {kind}")
        click(tab, item)
        time.sleep(0.8)
        if p.eval(f"return (await figma.getNodeByIdAsync({json.dumps(id)})).effects.length") != 1: raise SystemExit(f"{kind} wasn't added in Figma's panel")
    p.eval("figma.currentPage.selection = []; return 1")

# The octaves Figma's GPU gave the seeds Ligma's asked for since `before`,
# for the tests, which haven't Figma's GPU to ask. The first take a while,
# as the page starts on its GPU
def seeded(tab, before):
    path = os.path.join(DATA, "seeded.json")
    end = time.time() + 30
    while True:
        known = {seed: octaves for seed, octaves in json.loads(tab.p.eval(KNOWN)).items() if seed not in before}
        if len(known) == len(SEEDS) or time.time() > end: break
        time.sleep(0.2)
    if len(known) != len(SEEDS): raise SystemExit(f"Ligma asked for {len(known)} of the {len(SEEDS)} seeds' octaves")
    with open(path, "w", newline="\n") as f: f.write("{\n" + ",\n".join(f" {json.dumps(str(seed))}: {json.dumps(octaves)}" for seed, octaves in sorted(known.items(), key=lambda item: int(item[0]))) + "\n}\n")

# The octaves the page's worked out for each seed, as a JSON object
KNOWN = "return JSON.stringify(Object.fromEntries([...(window.__ligmaHook.seeded ?? [])].filter(([, octaves]) => octaves)))"

# Frames renumbered in a row, as those that went before aren't there
def bodies(frames, view):
    return [f.body(i + 1, crop(f, *view), ui=False) for i, f in enumerate(frames)]

# Only the whole scene, as what Figma sends is the same wherever it's looked
# at, so the tests look at it from anywhere
def scenes(tab, names):
    for name in names or VIEWS:
        # Ligma asks for the seeds' octaves as soon as it draws them, there
        before = set(json.loads(tab.p.eval(KNOWN)))
        if name in SEEDED: seeds(tab)
        errors = tab.p.eval(js("lib.js", "scenes.js", "random.js") + f"await start(); await SCENES[{json.dumps(name)}](); return errors")
        print(name, errors or "")
        x, y, scale, w, h = next(iter(VIEWS[name].values()))
        tab.look(x, y, scale, w, h)
        time.sleep(1.2)
        frame = tab.whole()[0]
        # Sent again as it was once all of it's loaded
        while True:
            again = tab.whole()[0]
            if len(again.forest) == len(frame.forest): break
            frame = again
        save(f"scenes/{name}.zip", [frame.body(1, crop(frame, x, y, w, h))], {"schema": tab.schema}, tab.p.eval(IMAGES))
        if name in SEEDED: seeded(tab, before)

def edited(tab, path, frames, steps, after, images, meta={}):
    view = [EDITED[0], EDITED[1], *EDITED[3:]]
    out = bodies(frames, view)
    last = after[0].body(1, crop(after[0], *view))
    save(path, out + [last], {"schema": tab.schema, "steps": steps, "size": list(EDITED[3:]), **meta}, images)

def edits(tab, names):
    for name in names or tab.p.eval(js("lib.js", "edits.js") + "return Object.keys(EDITS)"):
        count = tab.p.eval(js("lib.js", "edits.js") + f"await start(); const steps = EDITS[{json.dumps(name)}]; window.__edit = {{ steps, state: await steps[0](figma.currentPage) }}; return steps.length")
        tab.look(*EDITED)
        time.sleep(1.0)
        print(name)
        frames, images = tab.whole(), tab.p.eval(IMAGES)
        steps = [len(frames)]
        for i in range(1, count):
            tab.p.eval(f"await __edit.steps[{i}](__edit.state, figma.currentPage); figma.currentPage.selection = []; return 1")
            frames += tab.settled()
            steps.append(len(frames))
            images |= tab.p.eval(IMAGES)
        edited(tab, f"edits/{name.replace(' ', '-').lower()}.zip", frames, steps, tab.whole(), images)
        tab.p.eval("delete window.__edit; return 1")

def drags(tab, names):
    p = tab.p
    for name in names or p.eval(js("lib.js", "edits.js") + "return Object.keys(DRAGS)"):
        a, b = p.eval(js("lib.js", "edits.js") + f"await start(); const [make, from, to] = DRAGS[{json.dumps(name)}]; figma.currentPage.selection = await make(figma.currentPage); return [from, to]")
        tab.look(*EDITED)
        time.sleep(1.0)
        print(name)
        frames = tab.whole()
        steps = [len(frames)]
        last = frames[-1].header
        css = lambda at: [tab.canvas[i] + (at[i] * last["scale"] + last["ox" if i == 0 else "oy"]) / tab.dpr for i in (0, 1)]
        a, b = css(a), css(b)
        p.mouse("mouseMoved", *a, wait=True); time.sleep(0.2)
        p.mouse("mousePressed", *a, "left", 1, 1, wait=True)
        try:
            for i in range(1, 9):
                p.mouse("mouseMoved", a[0] + (b[0] - a[0]) * i / 8, a[1] + (b[1] - a[1]) * i / 8, "left", 1, wait=True)
                time.sleep(0.12)
                frames += tab.take()
                steps.append(len(frames))
            frames += tab.settled()
            steps.append(len(frames))
        finally:
            p.mouse("mouseReleased", *b, "left", 0, 1, wait=True)
        frames += tab.settled()
        steps.append(len(frames))
        edited(tab, f"edits/{name.replace(' ', '-').lower()}.zip", frames, steps, tab.whole(), tab.p.eval(IMAGES), {"drag": True})

# States Figma draws nothing else for than for one of the others
SAME = {"frame_tool", "section_tool", "scale_tool", "measure_tool", "pencil", "hover_section", "hover_vector", "radius_drag", "row_drag", "noodle", "vector_bucket", "status_hover", "text_select_all", "vector_edit_hover", "vector_edit_vertex"}

# What Figma draws over the canvas, its commands alone: those named, or those
# that aren't recorded yet. One recording has many, as Figma has each go on
# from the last, and keeps those it got to where it's stopped
def overlays(tab, names):
    import states
    folder = os.path.join(DATA, "overlays")
    had = [name for part in (os.listdir(folder) if os.path.isdir(folder) else []) for name, _ in json.loads(zipfile.ZipFile(os.path.join(folder, part)).read("meta.json"))["steps"]]
    names = names or [name for name in states.STATES if name not in had and name not in SAME]
    if not names: return
    states.use(tab.p, "__visual")
    out, steps, last = [], [], None
    def keep(frames):
        nonlocal last
        for f in frames:
            if not f.header: continue
            f.header["released"], f.forest = [], b""
            seen = [f.ui, f.header.get("guides"), *(f.header[k] for k in ("scale", "ox", "oy"))]
            if seen[1] is None and last and [seen[0], *seen[2:]] == [last[0], *last[2:]]: continue
            last = seen
            size = [round(f.header["cw"] * f.header["dpr"]), round(f.header["ch"] * f.header["dpr"])]
            out.append(f.body(len(out) + 1, [0, 0, *size], ui=True))
    try:
        states.draw()
        time.sleep(2)
        keep(tab.whole())
        for name in names:
            states.STATES[name]()
            # Figma shows the selection again once a drag's held still a while
            keep(tab.settled(0.6, 2.5))
            steps.append([name, len(out)])
            states.undo(name)
            keep(tab.take())
            print(" ", name, len(out), flush=True)
    finally:
        if steps: save(f"overlays/{steps[0][0]}.zip", out, {"schema": tab.schema, "steps": steps}, {})

# What Figma draws of a view, with Ligma's renderer off, and where that is to
# a part of a pixel. None where Figma won't go there
def drawn(tab, x, y, scale, w, h):
    import cv2, numpy as np
    # Figma keeps where in a pixel its view is while it's only moved, as from
    # one view to the next of the same scale, so it's zoomed elsewhere first,
    # for what it draws to be where its view says
    tab.look(x, y, scale * 0.8, w, h)
    time.sleep(0.15)
    tab.look(x, y, scale, w, h)
    time.sleep(0.2)
    # Figma draws by itself here, so there's no frame to tell where from: the
    # middle of where it shows its canvas, to a part of a pixel
    cx, cy, zoom, cw, ch = tab.p.eval("const c = document.querySelector('.gpu-view-content canvas'), v = figma.viewport; const r = c.getBoundingClientRect(); return [v.center.x, v.center.y, v.zoom, r.width * devicePixelRatio, r.height * devicePixelRatio]")
    if cw < w or ch < h: raise SystemExit(f"Figma's canvas is {cw:.0f} by {ch:.0f}, too small for a picture of {w} by {h}: make Ligma's window larger")
    to = {"scale": zoom * tab.dpr, "x": cw / 2 - cx * zoom * tab.dpr, "y": ch / 2 - cy * zoom * tab.dpr}
    x0, y0 = round(to["x"] + x * to["scale"]), round(to["y"] + y * to["scale"])
    # As far out as it goes from there
    if abs(cx - x - w / 2 / scale) > 4 / scale or abs(cy - y - h / 2 / scale) > 4 / scale: return None
    for _ in range(5):
        png = tab.p.eval(DRAWN % (x0, y0, w, h))
        if png is not False: break
        print("  a layer was hovered or selected, taken again")
        tab.p.eval("figma.currentPage.selection = []; return 1")
    if png is False: raise SystemExit("A layer stays hovered or selected, whose outline would be in Figma's picture")
    if not png: raise SystemExit("Figma drew nothing: is Ligma's renderer on?")
    picture = cv2.imdecode(np.frombuffer(base64.b64decode(png), np.uint8), cv2.IMREAD_COLOR)
    return picture, [round((x0 - to["x"]) / to["scale"], 6), round((y0 - to["y"]) / to["scale"], 6), round(to["scale"], 7), w, h]

def figma(tab, names):
    import cv2
    # With Ligma's renderer on, Figma draws with its threaded renderer, which
    # Ligma turns on to be sent the scene, and that draws some things unlike
    # the one Figma draws with otherwise, as glass where nothing's under it
    if tab.p.eval("return !!window.__ligmaHook"): raise SystemExit("Ligma's renderer is on: restart.ps1 -NoBuild -Figma first, Figma's pictures are of how it draws without Ligma")
    # However small Ligma's window is, till this is done
    tab.p.send("Emulation.setDeviceMetricsOverride", {"width": 1600, "height": 1000, "deviceScaleFactor": 0, "mobile": False})
    time.sleep(1)
    looks = os.path.join(DATA, "figma", "looks.json")
    at = json.load(open(looks)) if os.path.exists(looks) else {}
    os.makedirs(os.path.dirname(looks), exist_ok=True)
    for name in names or VIEWS:
        if name in SEEDED and not tab.p.eval("return !!figma.root.children.find((page) => page.name === '__seeds')"):
            print(f"{name}: not without the seeds its scene was recorded with, record it with scenes first")
            continue
        tab.p.eval(js("lib.js", "scenes.js", "random.js") + f"await start(); await SCENES[{json.dumps(name)}](); return errors")
        time.sleep(1.5)
        print(name)
        for view, look in VIEWS[name].items():
            got = drawn(tab, *look)
            if not got:
                print(f"  not {view}, which Figma won't go to")
                continue
            picture, at[f"{name}-{view}"] = got
            cv2.imwrite(os.path.join(DATA, "figma", f"{name}-{view}.png"), picture, [cv2.IMWRITE_PNG_COMPRESSION, 9])
            with open(looks, "w", newline="\n") as f: f.write("{\n" + ",\n".join(f" {json.dumps(key)}: {json.dumps(look)}" for key, look in at.items()) + "\n}\n")
    if any(name in SEEDED for name in names or VIEWS): tab.p.eval("figma.root.children.find((page) => page.name === '__seeds')?.remove(); return 1")

if __name__ == "__main__":
    what, names = sys.argv[1], sys.argv[2:]
    if not os.environ.get("LIGMA_FILE"): raise SystemExit("set LIGMA_FILE to the key of the file to draw in, as this edits it")
    tab = Tab()
    try:
        {"scenes": scenes, "edits": edits, "drags": drags, "overlays": overlays, "figma": figma}[what](tab, names)
    finally:
        tab.done()
