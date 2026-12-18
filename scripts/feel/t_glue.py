# python t_glue.py <label>: whether Figma's selection outline stays on what's
# dragged. Per captured frame while the track rect is dragged, the outline's
# left edge against the rect's, which differ by a constant where they move
# together. Results go to results/glue_<label>.json
import time, json, sys, numpy as np
import base, cap, scene
label = sys.argv[1]
r = base.Rig(); p = r.p
res = {}
try:
    p.eval(scene.LIGHT); time.sleep(2.5)
    offs, moving = [], []
    for k in range(6):
        p.eval("figma.currentPage.selection = []; return 1"); time.sleep(0.3)
        x, y, w, h = scene.node_css(r, "track")
        d = 3 if k % 2 == 0 else -3
        lo, hi = (x - 40, x + w + 340) if d > 0 else (x - 340, x + w + 40)
        r.c.set_rois({"row_raw": r.roi(lo, y + h / 2, hi, y + h / 2 + 1, 1)})
        sx, sy = x + w / 2, y + h / 2
        p.mouse("mouseMoved", sx, sy); time.sleep(0.15)
        p.mouse("mousePressed", sx, sy, "left", 1, 1); time.sleep(0.3)
        t0 = cap.now_ms()
        for s in range(100):
            p.mouse("mouseMoved", sx + d * (s + 1), sy, "left", 1)
            while cap.now_ms() < t0 + (s + 1) * 8: pass
        t1 = cap.now_ms()
        p.mouse("mouseReleased", sx + d * 100, sy, "left", 0, 1); time.sleep(0.6)
        last_g = None
        for t, g in r.frames_after(t0):
            a = g.get("row_raw")
            if a is None or t > t1 + 150: continue
            a = a[0].astype(int)  # BGR
            green = np.nonzero((a[:, 1] > 200) & (a[:, 2] < 60) & (a[:, 0] > 90))[0]
            pink = np.nonzero((a[:, 2] > 180) & (a[:, 1] < 130) & (a[:, 0] > 100) & (a[:, 0] < 170))[0]
            if not len(green) or not len(pink): continue
            gl = green.min()
            # the outline's edge on the rect's left, nearest it
            left = pink[pink <= gl + 2]
            if not len(left): offs.append(None); continue
            off = int(gl - left.max())
            offs.append(off)
            if last_g is not None and gl != last_g: moving.append(off)
            last_g = gl
    vals = [o for o in moving if o is not None]
    hist = {int(v): int(c) for v, c in zip(*np.unique(vals, return_counts=True))}
    mode = max(hist, key=hist.get) if hist else None
    res = {"frames": len(moving), "missing_outline": sum(o is None for o in offs), "offsets_px": hist,
           "off_mode_share": round(hist.get(mode, 0) / max(1, len(vals)), 2), "far_off": sum(abs(v - mode) > 2 for v in vals) if hist else None}
finally:
    try: p.eval(scene.LIGHT_DONE)
    except Exception as e: print("teardown", e)
    r.c.stop()
json.dump(res, open(f"results/glue_{label}.json", "w"), indent=1)
print(json.dumps(res))
