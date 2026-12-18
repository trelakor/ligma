# python t_overlay.py <label>: whether what Figma's page puts over the canvas
# as HTML, as comment pins are, moves in step with the canvas through a pan.
# A marker in the page, moved each frame to where a rect on the canvas is at
# the view Figma's interface was last told of, as Figma moves its own: a
# frame of the page's after the view itself moves, which figma.viewport gives
# at once. How far apart the two are shown, frame by frame, goes to
# results/overlay_<label>.json. t_pins.py does the same with a real pin
import time, json, sys, numpy as np
import base, cap
label = sys.argv[1]
r = base.Rig(); p = r.p
SETUP = r"""
for (const n of figma.currentPage.findChildren(n => n.name.startsWith('__feel'))) n.remove();
document.getElementById('__feelMark')?.remove();
window.__feelView = {center: figma.viewport.center, zoom: figma.viewport.zoom};
figma.viewport.zoom = 1; const b = figma.viewport.bounds;
figma.viewport.center = {x: 427 + b.width / 2, y: 111 + b.height / 2};
const vb = figma.viewport.bounds, c = %s;
const bg = figma.createRectangle(); bg.name = '__feel_bg'; bg.resize(vb.width * 3, 80);
bg.x = Math.round(vb.x - vb.width); bg.y = Math.round(vb.y + vb.height * 0.3);
bg.fills = [{type: 'SOLID', color: {r: 1, g: 1, b: 1}}];
const rect = figma.createRectangle(); rect.name = '__feel'; rect.resize(40, 40);
rect.x = Math.round(vb.x + vb.width * 0.5); rect.y = bg.y + 20;
rect.fills = [{type: 'SOLID', color: {r: 0, g: 1, b: 0.5}}];
figma.currentPage.selection = [];
const mark = document.createElement('div'); mark.id = '__feelMark';
mark.style.cssText = 'position:fixed;left:0;top:0;width:40px;height:40px;background:rgb(0,255,128);pointer-events:none;z-index:99999;will-change:transform';
const plate = document.createElement('div'); plate.id = '__feelPlate';
const top = c[1] + (bg.y - vb.y) + 120;
plate.style.cssText = `position:fixed;left:${c[0]}px;top:${top}px;width:${c[2]}px;height:80px;background:#fff;pointer-events:none;z-index:99998`;
document.body.append(plate, mark);
const world = {x: rect.x, y: rect.y};
// Moved once the page's frame callbacks have run, Figma's among them, which
// move the view, as its own HTML is: resize observers run after them, in the
// same frame, so one watching a box resized each frame does
const tick = document.createElement('div'); tick.id = '__feelTick';
tick.style.cssText = 'position:fixed;left:-10px;top:-10px;width:1px;height:1px;pointer-events:none';
document.body.append(tick);
let flip = 1;
const frame = () => { if (!mark.isConnected) return; flip = 3 - flip; tick.style.width = flip + 'px'; requestAnimationFrame(frame); };
new ResizeObserver(() => {
  const v = window._fullscreen_.getViewportInfo();
  mark.style.transform = `translate(${v.x + v.width / 2 + (world.x - v.offsetX) * v.zoomScale}px, ${top + 20}px)`;
}).observe(tick);
requestAnimationFrame(frame);
return [c[0] + (rect.x - vb.x), c[1] + (bg.y - vb.y), top]
"""
DONE = r"""
for (const n of figma.currentPage.findChildren(n => n.name.startsWith('__feel'))) n.remove();
for (const id of ['__feelMark', '__feelPlate', '__feelTick']) document.getElementById(id)?.remove();
if (window.__feelView) { figma.viewport.center = window.__feelView.center; figma.viewport.zoom = window.__feelView.zoom; delete window.__feelView; }
return 1
"""
cx, cy, cw, ch = r.canvas
res = {}
try:
    x, y_canvas, y_mark = p.eval(SETUP % json.dumps(r.canvas)); time.sleep(3)
    r.c.set_rois({"rect_c": r.roi(cx + 20, y_canvas + 10, cx + cw - 20, y_canvas + 70, 1), "mark_c": r.roi(cx + 20, y_mark + 10, cx + cw - 20, y_mark + 70, 1)})
    time.sleep(0.5)
    X, Y = cx + cw * 0.5, cy + ch * 0.75
    diffs, per_pan, raw = [], [], []
    off = time.time() * 1000 - cap.now_ms()
    for k in range(8):
        r.quiet(200); time.sleep(0.2)
        d = 4 if k % 2 == 0 else -4
        t0 = cap.now_ms()
        for s in range(90):
            p.wheel(X, Y, d, 0)
            # Sleeping, as a loop that only waits keeps the capture's thread from running
            while cap.now_ms() < t0 + (s + 1) * 8: time.sleep(0.0005)
        t1 = cap.now_ms()
        r.settle("rect_c", t1, still=300)
        rows = []
        for t, g in r.frames_after(t0 - 1):
            a, b = g.get("rect_c"), g.get("mark_c")
            if a is None or b is None: continue
            ma, mb = a > 0, b > 0
            if ma.sum() < 200 or mb.sum() < 200: continue
            rows.append((t, np.nonzero(ma)[1].mean() / r.dpr, np.nonzero(mb)[1].mean() / r.dpr))
        raw += [(round(t + off, 2), round(float(xa), 2), round(float(xb), 2)) for t, xa, xb in rows]
        # while it moves: the marker's place less the rect's, in CSS px, along the pan
        moving = [(t, xa, xb) for (t, xa, xb), (_, pa, pb) in zip(rows[1:], rows) if abs(xa - pa) > 0.3 or abs(xb - pb) > 0.3]
        ds = [(xb - xa) * (1 if d > 0 else -1) for t, xa, xb in moving]
        # how fast it moves, to give how far apart as time
        span = [m for m in moving if t0 + 150 < m[0] < t1]
        speed = abs(span[-1][1] - span[0][1]) / (span[-1][0] - span[0][0]) if len(span) > 2 else 0
        diffs += ds
        per_pan.append({"frames": len(moving), "apart_px_med": round(float(np.median(ds)), 2) if ds else None, "apart_px_max": round(float(np.max(np.abs(ds))), 2) if ds else None, "px_per_ms": round(speed, 3)})
        print(k, per_pan[-1])
    a = np.array(diffs)
    speed = float(np.median([q["px_per_ms"] for q in per_pan if q["px_per_ms"]]))
    ms = a / speed if speed else a * 0
    hist = {str(lo): int(((ms >= lo) & (ms < lo + 4)).sum()) for lo in range(-60, 60, 4) if ((ms >= lo) & (ms < lo + 4)).sum()}
    res = {"frames": len(a), "apart_ms_hist": hist, "marker_behind_over_1px": round(float((a > 1).mean()), 3), "canvas_behind_over_1px": round(float((a < -1).mean()), 3), "apart_px": {"med": round(float(np.median(a)), 2), "mean_abs": round(float(np.abs(a).mean()), 2), "p90_abs": round(float(np.percentile(np.abs(a), 90)), 2), "max_abs": round(float(np.abs(a).max()), 2)}, "frames_apart_over_1px": round(float((np.abs(a) > 1).mean()), 3), "apart_ms_med": round(float(np.median(a)) / speed, 1) if speed else None, "pans": per_pan, "rows": raw, "dpr": r.dpr, "canvas": r.canvas}
finally:
    try: p.eval(DONE)
    except Exception as e: print("teardown", e)
    r.c.stop()
json.dump(res, open(f"results/overlay_{label}.json", "w"), indent=1)
print(json.dumps({k: v for k, v in res.items() if k not in ("pans", "rows")}))
