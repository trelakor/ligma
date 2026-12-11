# python t_suite.py <label>: every interaction timed from input to the
# screen, for one renderer. Results go to results/<label>.json
import time, json, sys, os, numpy as np, base, cap, scene, track
label = sys.argv[1]
only = set(sys.argv[2].split(",")) if len(sys.argv) > 2 else None
r = base.Rig()
res = {}
def want(name): return only is None or name in only
def wait_quiet(): r.quiet(150); time.sleep(0.05)
def first(name, fn, **kw):
    wait_quiet()
    b = r.latest(name)
    t0 = cap.now_ms(); fn()
    return r.first_change(name, b, t0, **kw)
def esc(): r.p.key("Escape", vk=27)
def click(x, y, n=1):
    r.p.mouse("mousePressed", x, y, "left", 1, n); r.p.mouse("mouseReleased", x, y, "left", 0, n)
def drag_lag(name, sx, sy, d, steps=100, roi="wide_c"):
    # drags from (sx, sy) by d a step; lag of the green rect behind the cursor
    r.p.mouse("mouseMoved", sx, sy); time.sleep(0.1)
    r.p.mouse("mousePressed", sx, sy, "left", 1, 1); time.sleep(0.15)
    t_start = cap.now_ms(); inputs = []
    for s in range(steps):
        x = sx + d * (s + 1)
        r.p.mouse("mouseMoved", x, sy, "left", 1)
        inputs.append((cap.now_ms(), d * (s + 1)))
        while cap.now_ms() < t_start + (s + 1) * 8: pass
    r.p.mouse("mouseReleased", x, sy, "left", 0, 1)
    r.settle(roi, inputs[-1][0], still=250)
    shown, x0 = [], None
    for t, got in r.frames_after(t_start - 1):
        a = got.get(roi)
        if a is None: continue
        m = a > 0
        if m.sum() < 50: continue
        xs = np.nonzero(m)[1].mean()
        if x0 is None: x0 = xs
        shown.append((t, (xs - x0) * r.c_step(roi) / r.dpr))
    return track.lag(inputs, shown)
base.Rig.c_step = lambda self, roi: self.c.rois[roi][4]

view = r.p.eval("return JSON.stringify([figma.viewport.center, figma.viewport.zoom])")
cx, cy, cw, ch = r.canvas
try:
    # --- on the file's own content
    r.c.set_rois({"canvas": r.roi(cx + cw * 0.45, ch * 0.3, cx + cw * 0.95, ch * 0.9, 2)})
    X, Y = cx + cw * 0.6, ch * 0.6
    if want("pan"):
        lags, rates, big = [], [], 0
        for k in range(6):
            wait_quiet(); time.sleep(0.1)
            d = 3 if k % 2 == 0 else -3
            inputs, acc, t_start = [], 0, cap.now_ms()
            for s in range(150):
                r.p.wheel(X, Y, d, 0); acc += d
                inputs.append((cap.now_ms(), acc))
                while cap.now_ms() < t_start + (s + 1) * 8: pass
            r.settle("canvas", inputs[-1][0], still=300)
            fs = r.frames_after(t_start - 1)
            lags += track.lag(inputs, [(t, -v[0]) for t, v in track.shifts(fs, "canvas")])
            ts = [t for t, _ in fs if inputs[5][0] < t < inputs[-5][0]]
            big += int((np.diff(ts) > 50).sum())
            rates.append(len(ts) / ((inputs[-5][0] - inputs[5][0]) / 1000))
        res["pan_lag"] = base.stats(lags); res["pan_fps"] = round(float(np.median(rates)), 1); res["pan_gaps_over_50"] = big
        res["pan_first"] = base.stats([first("canvas", lambda d=(60 if k % 2 == 0 else -60): r.p.wheel(X, Y, d, 0)) for k in range(16)])
        res["zoom_first"] = base.stats([first("canvas", lambda d=(-100 if k % 2 == 0 else 100): r.p.wheel(X, Y, 0, d, mods=2)) for k in range(12)])
        r.p.eval(f"const [c, z] = {view}; figma.viewport.center = c; figma.viewport.zoom = z; return 1")
    if want("heavy"):
        r.p.eval(scene.HEAVY); time.sleep(1.5)
        tx, ty, tw, th = scene.node_css(r, "track")
        r.c.set_rois({"track": r.roi(tx - 12, ty - 12, tx + tw + 12, ty + th + 12, 1),
                      "wide": r.roi(tx - 40, ty - 40, tx + tw + 460, ty + th + 40, 2), "wide_c": r.roi(tx - 40, ty - 40, tx + tw + 460, ty + th + 40, 2)})
        time.sleep(0.3)
        res["heavy_nudge_api"] = base.stats([first("track", lambda k=k: r.p.eval(f"window.__feel.track.x += {8 if k % 2 == 0 else -8}; return 1", wait=False)) for k in range(16)])
        sel = []
        for k in range(10):
            r.p.mouse("mouseMoved", tx + tw / 2, ty + th / 2); esc(); time.sleep(0.25)
            sel.append(first("track", lambda: click(tx + tw / 2, ty + th / 2)))
        res["heavy_select"] = base.stats(sel)
        lags = []
        for k in range(4):
            tx, ty, tw, th = scene.node_css(r, "track"); esc(); wait_quiet()
            lags += drag_lag("track", tx + tw / 2, ty + th / 2, 2 if k % 2 == 0 else -2)
        res["heavy_drag_lag"] = base.stats(lags)
        r.p.eval(scene.HEAVY_DONE)
    # --- a light page of its own
    if want("light"):
        r.p.eval(scene.LIGHT); time.sleep(2.5)
        g = {n: scene.node_css(r, n) for n in ("track", "paint", "text", "slot")}
        tx, ty, tw, th = g["track"]; px, py, pw, ph = g["paint"]; ux, uy, uw, uh = g["text"]; sx, sy, sw, sh = g["slot"]
        r.c.set_rois({
            "track": r.roi(tx - 12, ty - 12, tx + tw + 12, ty + th + 12, 1),
            "paint": r.roi(px + 20, py + 20, px + pw - 20, py + ph - 20, 4),
            "text": r.roi(ux - 10, uy - 10, ux + uw + 700, uy + uh + 10, 1),
            "slot": r.roi(sx + 10, sy + 10, sx + sw - 10, sy + sh - 10, 4),
            "wide": r.roi(tx - 40, ty - 40, tx + tw + 300, ty + th + 40, 2), "wide_c": r.roi(tx - 40, ty - 40, tx + tw + 300, ty + th + 40, 2)})
        time.sleep(0.5)
        hov = []
        for k in range(12):
            r.p.mouse("mouseMoved", tx - 60, ty - 60); time.sleep(0.25)
            hov.append(first("track", lambda: r.p.mouse("mouseMoved", tx + tw / 2, ty + th / 2)))
        res["hover"] = base.stats(hov)
        sel = []
        for k in range(12):
            r.p.mouse("mouseMoved", tx + tw / 2, ty + th / 2); esc(); time.sleep(0.25)
            sel.append(first("track", lambda: click(tx + tw / 2, ty + th / 2)))
        res["select"] = base.stats(sel)
        res["fill_api"] = base.stats([first("paint", lambda k=k: r.p.eval("window.__feel.paint.fills = [{type: 'SOLID', color: {r: %.2f, g: 0.3, b: 0.9}}]; return 1" % (0.2 + 0.6 * (k % 2)), wait=False)) for k in range(16)])
        lags = []
        for k in range(4):
            tx, ty, tw, th = scene.node_css(r, "track"); esc(); wait_quiet()
            lags += drag_lag("track", tx + tw / 2, ty + th / 2, 2 if k % 2 == 0 else -2)
        res["drag_lag"] = base.stats(lags)
        res["undo"] = base.stats([first("wide", lambda: r.p.key("z", "KeyZ", 90, mods=2)) for k in range(4)])
        # nudges with the arrow keys, the selection moved by the keyboard
        tx, ty, tw, th = scene.node_css(r, "track"); esc(); time.sleep(0.2); click(tx + tw / 2, ty + th / 2); time.sleep(0.3)
        res["nudge_key"] = base.stats([first("wide", lambda k=k: r.p.key("ArrowRight" if k % 2 == 0 else "ArrowLeft", vk=39 if k % 2 == 0 else 37, mods=8)) for k in range(12)])
        # typing
        ux, uy, uw, uh = scene.node_css(r, "text")
        esc(); time.sleep(0.2); click(ux + uw / 2, uy + uh / 2); time.sleep(0.2); click(ux + uw / 2, uy + uh / 2, 2); time.sleep(0.5)
        r.p.key("End", vk=35); time.sleep(0.3)
        res["type"] = base.stats([first("text", lambda ch=ch: r.p.send("Input.insertText", {"text": ch}, wait=False)) for ch in "abcdefghijkl"])
        esc(); esc(); time.sleep(0.3)
        # a new image as a fill, through the plugin API, then by paste
        im = []
        for k in range(5):
            r.p.eval(scene.MAKE_PNG % (k, 800, 600))
            wait_quiet()
            b = r.latest("slot"); t0 = cap.now_ms()
            r.p.eval("const i = figma.createImage(window.__feelBytes); window.__feel.slot.fills = [{type: 'IMAGE', imageHash: i.hash, scaleMode: 'FILL'}]; return 1", wait=False)
            im.append(r.first_change("slot", b, t0, timeout=8000, thresh=30, frac=0.3))
        res["image_api"] = base.stats(im)
        # paste: the pasted image lands in the view's middle, as a new node
        roi_mid = r.roi(cx + cw * 0.35, ch * 0.35, cx + cw * 0.65, ch * 0.65, 4)
        r.c.set_rois({"mid": roi_mid})
        im = []
        for k in range(4):
            r.p.eval(scene.MAKE_PNG % (10 + k, 1600, 1200))
            r.p.eval("figma.currentPage.selection = []; figma.viewport.center = {x: 700 + %d * 3000, y: 5000}; return 1" % k)
            time.sleep(0.6); wait_quiet()
            b = r.latest("mid"); t0 = cap.now_ms()
            r.p.eval("const dt = new DataTransfer(); dt.items.add(window.__feelPng); document.activeElement && document.activeElement.blur && 0; (document.querySelector('.focus-target') || document.body).dispatchEvent(new ClipboardEvent('paste', {clipboardData: dt, bubbles: true, cancelable: true})); return 1", wait=False)
            im.append(r.first_change("mid", b, t0, timeout=8000, thresh=30, frac=0.2))
        res["image_paste"] = base.stats(im)
        r.p.eval(scene.LIGHT_DONE)
finally:
    try:
        r.p.eval(scene.HEAVY_DONE)
    except Exception: pass
    try:
        if r.p.eval("return figma.currentPage.name") == "__feel": r.p.eval(scene.LIGHT_DONE)
    except Exception as e: print("teardown", e)
    r.p.eval(f"const [c, z] = {view}; figma.viewport.center = c; figma.viewport.zoom = z; figma.currentPage.selection = []; return 1")
    r.c.stop()
os.makedirs("results", exist_ok=True)
json.dump(res, open(f"results/{label}.json", "w"), indent=1)
print(json.dumps(res))
