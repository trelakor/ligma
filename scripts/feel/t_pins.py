# python t_pins.py <label>: whether Figma's comment pins move in step with the
# canvas through a pan. Needs a comment on the page, with its pin in view once
# the comment tool's on. A rect is put on the canvas below the pin, and how far
# apart the two are shown, frame by frame. Figma moves its pins a frame of the
# page's after the view, as its own renderer shows the canvas that much later,
# which a marker moved from figma.viewport, as t_overlay.py has, doesn't show.
# Results go to results/pins_<label>.json
import time, json, sys, numpy as np
import base, cap
label = sys.argv[1]
r = base.Rig(); p = r.p
PIN = r"""
const pin = document.querySelector('clustered-pins')?.shadowRoot?.querySelector('figma-pinnable-comment-pin');
if (!pin) return null;
const b = pin.getBoundingClientRect();
return [b.x + b.width / 2, b.y + b.height / 2, b.width, b.height]
"""
SETUP = r"""
for (const n of figma.currentPage.findChildren(n => n.name.startsWith('__feel'))) n.remove();
const c = %s, at = %s;
window.__feelView = {center: figma.viewport.center, zoom: figma.viewport.zoom};
// the point of the canvas the pin's over, brought to the middle of the canvas, a third down
const b0 = figma.viewport.bounds, z0 = figma.viewport.zoom;
const wx = b0.x + (at[0] - c[0]) / z0, wy = b0.y + (at[1] - c[1]) / z0;
figma.viewport.zoom = 1; const b = figma.viewport.bounds;
figma.viewport.center = {x: Math.round(wx), y: Math.round(wy + b.height / 6)};
const vb = figma.viewport.bounds;
const bg = figma.createRectangle(); bg.name = '__feel_bg'; bg.resize(vb.width * 3, 400);
bg.x = Math.round(vb.x - vb.width); bg.y = Math.round(wy - 120);
bg.fills = [{type: 'SOLID', color: {r: 1, g: 1, b: 1}}];
const rect = figma.createRectangle(); rect.name = '__feel'; rect.resize(40, 40);
rect.x = Math.round(wx); rect.y = Math.round(wy + 150);
rect.fills = [{type: 'SOLID', color: {r: 0, g: 1, b: 0.5}}];
figma.currentPage.selection = [];
return [c[1] + (rect.y - vb.y)]
"""
DONE = r"""
for (const n of figma.currentPage.findChildren(n => n.name.startsWith('__feel'))) n.remove();
if (window.__feelView) { figma.viewport.center = window.__feelView.center; figma.viewport.zoom = window.__feelView.zoom; delete window.__feelView; }
return 1
"""
cx, cy, cw, ch = r.canvas
res = {}
tool = False
try:
    if p.eval(PIN) is None:
        # pins show with the comment tool
        p.key("c", code="KeyC", vk=67, text="c"); tool = True; time.sleep(1.5)
    at = p.eval(PIN)
    if at is None: raise SystemExit("no comment pin in view: pan to a comment first")
    y_rect, = p.eval(SETUP % (json.dumps(r.canvas), json.dumps(at))); time.sleep(3)
    at = p.eval(PIN)
    if at is None: raise SystemExit("the pin's gone from view")
    # From right of where Ligma's stats show, which would count as the pin
    left = cx + min(340, cw * 0.25)
    r.c.set_rois({"rect_c": r.roi(left, y_rect - 10, cx + cw - 20, y_rect + 50, 1), "pin": r.roi(left, at[1] - at[3] / 2 - 8, cx + cw - 20, at[1] + at[3] / 2 + 8, 1)})
    time.sleep(0.5)
    X, Y = cx + cw * 0.5, cy + ch * 0.85
    per_pan, raw, diffs = [], [], []
    off = time.time() * 1000 - cap.now_ms()
    def places(g):
        a, b = g.get("rect_c"), g.get("pin")
        if a is None or b is None: return None
        # the pin's whatever isn't the white behind it
        ma, mb = a > 0, b < 600
        if ma.sum() < 200 or mb.sum() < 100: return None
        return np.nonzero(ma)[1].mean() / r.dpr, np.nonzero(mb)[1].mean() / r.dpr
    for k in range(8):
        r.quiet(200); time.sleep(0.3)
        # how far apart the two are at rest, from the last frame captured
        rest = next((x for x in (places(g) for t, g in reversed(list(r.c.frames))) if x), None)
        if rest is None: raise SystemExit("the pin or the rect isn't where it's looked for")
        gap = rest[1] - rest[0]
        d = 4 if k % 2 == 0 else -4
        t0 = cap.now_ms()
        for s in range(90):
            p.wheel(X, Y, d, 0)
            while cap.now_ms() < t0 + (s + 1) * 8: time.sleep(0.0005)
        t1 = cap.now_ms()
        r.settle("rect_c", t1, still=300)
        rows = []
        for t, g in r.frames_after(t0 - 1):
            at = places(g)
            if at: rows.append((t, at[0], at[1]))
        raw += [(round(t + off, 2), round(float(xa), 2), round(float(xb - gap), 2)) for t, xa, xb in rows]
        moving = [(t, xa, xb - gap) for (t, xa, xb), (_, pa, pb) in zip(rows[1:], rows) if abs(xa - pa) > 0.3 or abs(xb - pb) > 0.3]
        # the pin's place less the rect's, in CSS px, along the pan: over 0 with the pin ahead
        ds = [(xb - xa) * (-1 if d > 0 else 1) for t, xa, xb in moving]
        span = [m for m in moving if t0 + 150 < m[0] < t1]
        speed = abs(span[-1][1] - span[0][1]) / (span[-1][0] - span[0][0]) if len(span) > 2 else 0
        diffs += ds
        per_pan.append({"frames": len(moving), "pin_ahead_px_med": round(float(np.median(ds)), 2) if ds else None, "apart_px_max": round(float(np.max(np.abs(ds))), 2) if ds else None, "px_per_ms": round(speed, 3)})
        print(k, per_pan[-1])
    a = np.array(diffs)
    speed = float(np.median([q["px_per_ms"] for q in per_pan if q["px_per_ms"]]))
    ms = a / speed if speed else a * 0
    hist = {str(lo): int(((ms >= lo) & (ms < lo + 4)).sum()) for lo in range(-80, 80, 4) if ((ms >= lo) & (ms < lo + 4)).sum()}
    res = {"frames": len(a), "pin_ahead_ms_hist": hist, "pin_behind_over_1px": round(float((a < -1).mean()), 3), "pin_ahead_over_1px": round(float((a > 1).mean()), 3), "apart_px": {"med": round(float(np.median(a)), 2), "mean_abs": round(float(np.abs(a).mean()), 2), "p90_abs": round(float(np.percentile(np.abs(a), 90)), 2), "max_abs": round(float(np.abs(a).max()), 2)}, "frames_apart_over_1px": round(float((np.abs(a) > 1).mean()), 3), "pin_ahead_ms_med": round(float(np.median(a)) / speed, 1) if speed else None, "pans": per_pan, "rows": raw, "dpr": r.dpr, "canvas": r.canvas}
finally:
    try:
        p.eval(DONE)
        if tool: p.key("v", code="KeyV", vk=86, text="v")
    except Exception as e: print("teardown", e)
    r.c.stop()
json.dump(res, open(f"results/pins_{label}.json", "w"), indent=1)
print(json.dumps({k: v for k, v in res.items() if k not in ("pans", "rows")}))
