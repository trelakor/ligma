# python t_more.py <label>: interactions the suite doesn't cover, on the light
# page: a color dragged in the picker, a resize by its handle, a rect drawn,
# and a zoom that goes on. Results go to results/more_<label>.json
import time, json, sys, colorsys, numpy as np
import base, cap, scene, track, ui
label = sys.argv[1]
r = base.Rig(); p = r.p
res = {}
def esc(): p.key("Escape", vk=27)
def wait_quiet(): r.quiet(150); time.sleep(0.05)
def drag(points, every=8, held=True):
    # presses at the first point, moves through the rest, releases; inputs as (t, i)
    x, y = points[0]
    p.mouse("mouseMoved", x, y); time.sleep(0.1)
    p.mouse("mousePressed", x, y, "left", 1, 1); time.sleep(0.12)
    t0 = cap.now_ms(); ts = []
    for i, (x, y) in enumerate(points[1:]):
        p.mouse("mouseMoved", x, y, "left", 1); ts.append(cap.now_ms())
        while cap.now_ms() < t0 + (i + 1) * every: pass
    p.mouse("mouseReleased", x, y, "left", 0, 1)
    return t0, ts
def rate(name, t0, t1):
    fs = [t for t, g in r.frames_after(t0) if name in g and t <= t1]
    ch, prev = [], None
    for t, g in r.frames_after(t0):
        if t > t1 or name not in g: continue
        a = g[name]
        if prev is not None and np.abs(a - prev).max() > 3: ch.append(t)
        prev = a
    gaps = np.diff([t0] + ch + [t1]) if ch else [t1 - t0]
    return round(len(ch) / ((t1 - t0) / 1000), 1), round(float(max(gaps)))

was = p.eval("return figma.currentPage.id")
try:
    p.eval(scene.LIGHT); time.sleep(2.5)
    g = {n: scene.node_css(r, n) for n in ("track", "paint", "slot")}
    # --- hue dragged in the color picker, the paint rect following
    px_, py_, pw, ph = g["paint"]
    r.c.set_rois({"paint_rgb": r.roi(px_ + 30, py_ + 30, px_ + pw - 30, py_ + ph - 30, 6)})
    lags, rates, gaps = [], [], []
    for k in range(3):
        esc(); time.sleep(0.2)
        p.eval("window.__feel.paint.fills = [{type: 'SOLID', color: {r: 1, g: 0, b: 0}}]; figma.currentPage.selection = [window.__feel.paint]; return 1"); time.sleep(0.8)
        sw = [l for l in ui.labels(p, ui.panel(p)) if l[4].startswith("Solid color hex")]
        ui.click(p, sw[0][0] + 7, sw[0][1] + 7); time.sleep(1.0)
        hx, hy, hw, hh = p.eval("""const el = document.querySelector('[role=slider][aria-label="Hue"]'); const b = el.getBoundingClientRect(); return [b.x, b.y, b.width, b.height]""")
        x0, x1, y = hx + 7, hx + hw - 7, hy + hh / 2
        wait_quiet()
        pts = [(x0 + (x1 - x0) * i / 120, y) for i in range(121)]
        t0, ts = drag(pts)
        time.sleep(1.0)
        inputs = [(t, (x - x0) / (x1 - x0) * 360) for t, (x, _) in zip(ts, pts[1:])]
        shown, last = [], 0
        for t, gg in r.frames_after(t0 - 1):
            c = gg.get("paint_rgb")
            if c is None: continue
            h = colorsys.rgb_to_hsv(*(c / 255))[0] * 360
            if h < last - 180: h += 360
            last = h; shown.append((t, h))
        lags += track.lag(inputs, shown)
        a, b = rate("paint_rgb", ts[5], ts[-5]); rates.append(a); gaps.append(b)
        esc(); time.sleep(0.3)
    res["hue_lag"] = base.stats(lags); res["hue_fps"] = float(np.median(rates)); res["hue_max_gap"] = max(gaps)
    # --- the track rect resized by its right edge
    tx, ty, tw, th = g["track"]
    r.c.set_rois({"wide_c": r.roi(tx - 20, ty + 20, tx + tw + 320, ty + th - 20, 2)})
    lags, rates = [], []
    for k in range(4):
        p.eval("window.__feel.track.resize(160, 120); figma.currentPage.selection = [window.__feel.track]; return 1"); time.sleep(0.6); wait_quiet()
        ex, ey = tx + tw, ty + th / 2
        pts = [(ex + 2 * i, ey) for i in range(121)]
        t0, ts = drag(pts)
        r.settle("wide_c", ts[-1], still=250)
        inputs = [(t, 2 * (i + 1)) for i, t in enumerate(ts)]
        shown, e0 = [], None
        for t, gg in r.frames_after(t0 - 1):
            m = gg.get("wide_c")
            if m is None: continue
            cols = np.nonzero((m > 0).any(axis=0))[0]
            if not len(cols): continue
            e = cols.max() * 2 / r.dpr
            if e0 is None: e0 = e
            shown.append((t, e - e0))
        lags += track.lag(inputs, shown)
        a, b = rate("wide_c", ts[5], ts[-5]); rates.append(a)
    res["resize_lag"] = base.stats(lags); res["resize_fps"] = float(np.median(rates))
    p.eval("window.__feel.track.resize(160, 120); figma.currentPage.selection = []; return 1")
    # --- a rect drawn with the rectangle tool: time till it first shows
    sx, sy, sw_, sh = g["slot"]
    ax, ay = sx + sw_ + 80, sy
    r.c.set_rois({"draw": r.roi(ax - 10, ay - 10, ax + 200, ay + 160, 2)})
    firsts = []
    for k in range(6):
        esc(); time.sleep(0.2); wait_quiet()
        p.key("r", "KeyR", 82); time.sleep(0.3)
        b0 = r.latest("draw")
        p.mouse("mouseMoved", ax, ay); time.sleep(0.1)
        p.mouse("mousePressed", ax, ay, "left", 1, 1)
        t0 = cap.now_ms(); p.mouse("mouseMoved", ax + 60, ay + 40, "left", 1)
        firsts.append(r.first_change("draw", b0, t0))
        for i in range(1, 20):
            p.mouse("mouseMoved", ax + 60 + 6 * i, ay + 40 + 4 * i, "left", 1); time.sleep(0.008)
        p.mouse("mouseReleased", ax + 174, ay + 116, "left", 0, 1); time.sleep(0.4)
        p.eval("for (const n of window.__feel.frame.children) if (!Object.values(window.__feel).includes(n)) n.remove(); for (const n of figma.currentPage.children) if (n !== window.__feel.frame) n.remove(); figma.currentPage.selection = []; return 1"); time.sleep(0.4)
    res["draw_first"] = base.stats(firsts)
    # --- a zoom that goes on, the wheel held with Ctrl
    cx, cy, cw, ch = r.canvas
    r.c.set_rois({"canvas": r.roi(cx + cw * 0.3, ch * 0.2, cx + cw * 0.9, ch * 0.9, 3)})
    rates, gaps = [], []
    for k in range(4):
        esc(); wait_quiet()
        t0 = cap.now_ms(); ts = []
        for s in range(120):
            p.wheel(cx + cw * 0.6, ch * 0.55, 0, -8 if k % 2 == 0 else 8, mods=2); ts.append(cap.now_ms())
            while cap.now_ms() < t0 + (s + 1) * 8: pass
        time.sleep(0.8)
        a, b = rate("canvas", ts[5], ts[-5]); rates.append(a); gaps.append(b)
    res["zoom_fps"] = float(np.median(rates)); res["zoom_max_gap"] = max(gaps)
finally:
    esc()
    try:
        if p.eval("return figma.currentPage.name") == "__feel": p.eval(scene.LIGHT_DONE)
    except Exception as e: print("teardown", e)
    r.c.stop()
json.dump(res, open(f"results/more_{label}.json", "w"), indent=1)
print(json.dumps(res))
