# Scrubs a slider of the open shader fill settings over the paint rect and
# times the canvas: how often it changes while dragging, the longest it
# stays still meanwhile, and how long after release it settles
import time, json, sys, numpy as np
import base, scene, cap
label = sys.argv[1]; slider = sys.argv[2] if len(sys.argv) > 2 else "Phase"
r = base.Rig(); p = r.p
if not p.eval("return !!window.__feel"):
    p.eval(scene.REBIND); time.sleep(2.5)
x, y, w, h = scene.node_css(r, "paint")
FIND = f"""for (const el of document.querySelectorAll('[role=slider][aria-label="{slider}"]')) {{ const b = el.getBoundingClientRect(); if (b.width) return [b.x, b.y, b.width, b.height]; }} return null"""
if not p.eval(FIND):
    import ui
    p.eval("figma.currentPage.selection = [window.__feel.paint]; return 1"); time.sleep(0.8)
    sw = [l for l in ui.labels(p, ui.panel(p)) if l[4] == "Color" and l[2] > 80]
    ui.click(p, sw[0][0] + 7, sw[0][1] + 12); time.sleep(1.5)
r.c.set_rois({"p": r.roi(x + 8, y + 8, x + w - 8, y + h - 8, 4)})
box = p.eval(FIND)
sx0, sx1, sy = box[0] + 8, box[0] + box[2] - 8, box[1] + box[3] / 2
res = []
for run in range(3):
    a, b = (sx0, sx1) if run % 2 == 0 else (sx1, sx0)
    p.mouse("mouseMoved", a, sy); time.sleep(0.1)
    r.quiet(100)
    t0 = cap.now_ms()
    p.mouse("mousePressed", a, sy, "left", 1, 1)
    steps = 90
    for i in range(1, steps + 1):
        p.mouse("mouseMoved", a + (b - a) * i / steps, sy, "left", 1)
        time.sleep(1 / 60)
    t_up = cap.now_ms()
    p.mouse("mouseReleased", b, sy, "left", 0, 1)
    time.sleep(2.0)
    fs = [(t - t0, g["p"]) for t, g in r.frames_after(t0) if "p" in g]
    changes, prev = [], None
    for t, a_ in fs:
        if prev is not None and (np.abs(a_ - prev) > 6).mean() > 0.002: changes.append(t)
        prev = a_
    during = [t for t in changes if t <= t_up - t0]
    gaps = np.diff([0] + during + [t_up - t0]) if during else [t_up - t0]
    after = [t for t in changes if t > t_up - t0]
    row = {"drag_ms": round(t_up - t0), "updates": len(during), "per_s": round(len(during) / ((t_up - t0) / 1000), 1),
           "max_gap": round(float(max(gaps))), "first": round(during[0]) if during else None,
           "settle_after_up": round(after[-1] - (t_up - t0)) if after else 0}
    print(json.dumps(row)); res.append(row)
json.dump(res, open(f"results/fillscrub_{label}_{slider}.json", "w"), indent=1)
