# python t_pop.py <label>: what the view does once a pan or zoom stops. How
# long it keeps changing, how many times, and how much the last of those
# changes it (a pop, as a soft view turns sharp), on the file's own view.
# Results go to results/pop_<label>.json
import time, json, sys, numpy as np
import base, cap
label = sys.argv[1]
r = base.Rig(); p = r.p
cx, cy, cw, ch = r.canvas
r.c.set_rois({"view": r.roi(cx + cw * 0.15, ch * 0.1, cx + cw * 0.95, ch * 0.9, 2),
              "fine": r.roi(cx + cw * 0.4, ch * 0.3, cx + cw * 0.8, ch * 0.7, 1)})
X, Y = cx + cw * 0.6, ch * 0.55
view = p.eval("return JSON.stringify([figma.viewport.center, figma.viewport.zoom])")

def after(t_end, ms=2500):
    time.sleep(ms / 1000)
    fs = [(t, g["view"] / 3.0) for t, g in r.frames_after(t_end) if "view" in g]
    if len(fs) < 2: return None
    final = fs[-1][1]
    changes = [t - t_end for (t, a), (_, b) in zip(fs, fs[1:]) if np.abs(b - a).mean() > 0.3]
    first = fs[0][1]
    # the most any frame after the input ends is off the final one, where
    # what's still drawn shows
    off = max(float(np.abs(a - final).mean()) for _, a in fs)
    big = [t - t_end for t, a in fs if np.abs(a - final).mean() > 1.0]
    # At full size, as a soft view turning sharp hardly changes it at half:
    # how sharp each frame is, its edges' strength, and when that's last off
    # the final one's
    ff = [(t, g["fine"] / 3.0) for t, g in r.frames_after(t_end) if "fine" in g]
    edges = lambda a: float(np.abs(np.diff(a, axis=0)).mean() + np.abs(np.diff(a, axis=1)).mean())
    sharp = edges(ff[-1][1])
    soft = [t - t_end for t, a in ff if abs(edges(a) - sharp) > sharp * 0.02]
    return {"changes": len(changes), "last_change": round(changes[-1]) if changes else 0,
            "off_most": round(off, 2), "off_until": round(big[-1]) if big else 0,
            "soft_until": round(soft[-1]) if soft else 0}

def run(kind, k):
    r.quiet(200, timeout=6000); time.sleep(0.3)
    t0 = cap.now_ms()
    for s in range(60):
        if kind == "pan":
            p.wheel(X, Y, 6 if k % 2 == 0 else -6, 4 if k % 2 == 0 else -4)
        else:
            p.wheel(X, Y, 0, -6 if k % 2 == 0 else 6, mods=2)
        while cap.now_ms() < t0 + (s + 1) * 8: pass
    return after(cap.now_ms())

res = {}
try:
    for kind in ("pan", "zoom"):
        rows = [run(kind, k) for k in range(6)]
        rows = [x for x in rows if x]
        res[kind] = {key: float(np.median([x[key] for x in rows])) for key in rows[0]}
        res[kind]["worst_last_change"] = max(x["last_change"] for x in rows)
        res[kind]["worst_off_until"] = max(x["off_until"] for x in rows)
        res[kind]["worst_soft_until"] = max(x["soft_until"] for x in rows)
finally:
    p.eval(f"const [c, z] = {view}; figma.viewport.center = c; figma.viewport.zoom = z; return 1")
    r.c.stop()
json.dump(res, open(f"results/pop_{label}.json", "w"), indent=1)
print(json.dumps(res))
