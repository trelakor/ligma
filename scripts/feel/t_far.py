# python t_far.py <label> [zoom]: a rect dragged over the file's own page
# zoomed far out, all of it in view, where every change is over the whole
# scene. How far behind the cursor it's shown, and how often it's shown
# anew. Results go to results/far_<label>.json
import time, json, sys, numpy as np
import base, cap, track
label = sys.argv[1]
zoom = float(sys.argv[2]) if len(sys.argv) > 2 else 0.03
r = base.Rig(); p = r.p
off = time.time() * 1000 - cap.now_ms()
SETUP = r"""
for (const n of figma.currentPage.findChildren(n => n.name.startsWith('__feel'))) n.remove();
window.__feelView = {center: figma.viewport.center, zoom: figma.viewport.zoom};
const all = figma.currentPage.children;
let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
for (const n of all) { const b = n.absoluteBoundingBox; if (!b) continue; x0 = Math.min(x0, b.x); y0 = Math.min(y0, b.y); x1 = Math.max(x1, b.x + b.width); y1 = Math.max(y1, b.y + b.height); }
figma.viewport.zoom = %f;
figma.viewport.center = {x: (x0 + x1) / 2, y: (y0 + y1) / 2};
const z = figma.viewport.zoom, vb = figma.viewport.bounds;
const rect = figma.createRectangle(); rect.name = '__feel';
rect.resize(160 / z, 120 / z); rect.x = vb.x + vb.width * 0.5 - 80 / z; rect.y = vb.y + vb.height * 0.5 - 60 / z;
rect.fills = [{type: 'SOLID', color: {r: 0, g: 1, b: 0.5}}];
figma.currentPage.selection = [];
window.__feelFar = rect;
const c = %s;
return [c[0] + (rect.x - vb.x) * z, c[1] + (rect.y - vb.y) * z, 160, 120, z]
"""
DONE = r"""
for (const n of figma.currentPage.findChildren(n => n.name.startsWith('__feel'))) n.remove();
if (window.__feelView) { figma.viewport.center = window.__feelView.center; figma.viewport.zoom = window.__feelView.zoom; delete window.__feelView; }
delete window.__feelFar;
return 1
"""
WHERE = r"""
const n = window.__feelFar, z = figma.viewport.zoom, vb = figma.viewport.bounds, c = %s;
return [c[0] + (n.x - vb.x) * z, c[1] + (n.y - vb.y) * z]
"""
res = {}
try:
    x, y, w, h, z = p.eval(SETUP % (zoom, json.dumps(r.canvas))); time.sleep(4)
    lags, gaps, per_drag = [], [], []
    for k in range(6):
        p.eval("figma.currentPage.selection = []; return 1"); time.sleep(0.4)
        x, y = p.eval(WHERE % json.dumps(r.canvas))
        d = 2 if k % 2 == 0 else -2
        lo, hi = (x - 40, x + w + 260) if d > 0 else (x - 260, x + w + 40)
        r.c.set_rois({"wide_c": r.roi(lo, y - 20, hi, y + h + 20, 2)})
        time.sleep(0.3)
        sx, sy = x + w / 2, y + h / 2
        p.mouse("mouseMoved", sx, sy); time.sleep(0.1)
        p.mouse("mousePressed", sx, sy, "left", 1, 1); time.sleep(0.15)
        t0 = cap.now_ms(); inputs = []
        for s in range(100):
            p.mouse("mouseMoved", sx + d * (s + 1), sy, "left", 1)
            inputs.append((cap.now_ms(), d * (s + 1)))
            while cap.now_ms() < t0 + (s + 1) * 8: pass
        p.mouse("mouseReleased", sx + d * 100, sy, "left", 0, 1)
        r.settle("wide_c", inputs[-1][0], still=300)
        shown, first = [], None
        for t, g in r.frames_after(t0 - 1):
            a = g.get("wide_c")
            if a is None: continue
            m = a > 0
            if m.sum() < 50: continue
            xs = np.nonzero(m)[1].mean()
            if first is None: first = xs
            shown.append((t, (xs - first) * 2 / r.dpr))
        per = track.lag(inputs, shown)
        # frames that showed it somewhere new while the cursor moved
        moved = [t for (t, v), (_, vp) in zip(shown[1:], shown) if abs(v - vp) > 0.5 and t0 < t < inputs[-1][0] + 400]
        g = list(np.diff(moved))
        lags += per; gaps += g
        end = next((t for t, v in shown if abs(v - shown[-1][1]) < 1), None)
        per_drag.append({"lag_med": round(float(np.median(per)), 1) if per else None, "updates": len(moved), "longest_gap": round(max(g), 1) if g else None, "settled_after_release": round(end - inputs[-1][0], 1) if end else None, "epoch": round(t0 + off)})
        print(k, per_drag[-1])
    res = {"zoom": z, "lag": base.stats(lags), "gap": base.stats(gaps), "gaps_over_50": int(sum(x > 50 for x in gaps)), "updates_per_drag": float(np.mean([d["updates"] for d in per_drag])), "drags": per_drag}
finally:
    try: p.eval(DONE)
    except Exception as e: print("teardown", e)
    r.c.stop()
json.dump(res, open(f"results/far_{label}.json", "w"), indent=1)
print(json.dumps({k: v for k, v in res.items() if k != "drags"}))
