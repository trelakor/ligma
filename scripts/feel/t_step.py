# python t_step.py <label> [pans] [drag|wheel]: whether what Figma's page puts
# over the canvas as HTML moves in step with the canvas through pans of the
# page as it is, adding nothing to the file. A marker in the page is moved to
# where Figma's interface has the view, as comment pins are, and the canvas is
# followed by what's drawn on it, so it needs something drawn across the lower
# part of the view. Ligma mustn't be in front. Each pan's lined up as it comes
# to rest, as the first frame captured may be moving. How many frames show the
# HTML behind, in step and ahead goes to results/step_<label>.json
import json, sys, time, numpy as np
import base, cap
label = sys.argv[1]
pans = int(sys.argv[2]) if len(sys.argv) > 2 else 5
drag = (sys.argv[3] if len(sys.argv) > 3 else "drag") == "drag"
STEPS, STEP_PX, STEP_MS = 90, 4, 6
r = base.Rig(); p = r.p; cx, cy, cw, ch = r.canvas
SETUP = r"""
for (const id of ['__feelMark', '__feelPlate', '__feelTick']) document.getElementById(id)?.remove();
window.__feelView = {center: figma.viewport.center, zoom: figma.viewport.zoom};
const c = %s, top = c[1] + c[3] * 0.12, at = window._fullscreen_.getViewportInfo().offsetX;
const add = (id, css) => { const e = document.createElement('div'); e.id = id; e.style.cssText = 'position:fixed;pointer-events:none;' + css; document.body.append(e); return e; };
add('__feelPlate', `left:${c[0]}px;top:${top}px;width:${c[2]}px;height:24px;background:#fff;z-index:99998`);
const mark = add('__feelMark', 'left:0;top:0;width:24px;height:16px;background:rgb(0,255,128);z-index:99999;will-change:transform');
const tick = add('__feelTick', 'left:-10px;top:-10px;width:1px;height:1px');
// After the page's frame callbacks, in the same frame, see t_overlay.py
let flip = 1;
const frame = () => { if (!mark.isConnected) return; flip = 3 - flip; tick.style.width = flip + 'px'; requestAnimationFrame(frame); };
new ResizeObserver(() => {
  const v = window._fullscreen_.getViewportInfo();
  mark.style.transform = `translate(${v.x + v.width / 2 + (at - v.offsetX) * v.zoomScale}px, ${top + 4}px)`;
}).observe(tick);
requestAnimationFrame(frame);
return top
"""
DONE = r"""
for (const id of ['__feelMark', '__feelPlate', '__feelTick']) document.getElementById(id)?.remove();
if (window.__feelView) { figma.viewport.center = window.__feelView.center; figma.viewport.zoom = window.__feelView.zoom; delete window.__feelView; }
return 1
"""

# How far the canvas has moved in `frames`, by how far each has to be moved to match the first
def follow(frames):
    ref = frames[0]; w = ref.shape[1]; q0, q1 = w // 2 - w // 5, w // 2 + w // 5; last, out = 0, []
    for f in frames:
        tries = [x for x in range(last - 40, last + 41) if q0 + x >= 0 and q1 + x <= w]
        off = [np.abs(ref[:, q0 + x:q1 + x] - f[:, q0:q1]).mean() for x in tries]
        i = int(np.argmin(off)); last = tries[i]; part = 0
        if 0 < i < len(off) - 1 and (bend := off[i - 1] + off[i + 1] - 2 * off[i]) > 1e-6: part = 0.5 * (off[i - 1] - off[i + 1]) / bend
        out.append(-(last + part) * 2)
    return out

gaps, res = [], {}
try:
    top = p.eval(SETUP % json.dumps(r.canvas)); time.sleep(1.2)
    p.wheel(cx + cw * 0.5, cy + ch * 0.8, 0.5, 0)
    grabbed = r.c.grab()
    if not grabbed: raise SystemExit("nothing captured")
    # The strip of canvas with the most to go by
    def detail(f):
        x0, y0, x1, y1, _ = r.roi(cx + 40, cy + ch * f, cx + cw - 40, cy + ch * f + 24)
        steps = np.minimum(np.abs(np.diff(grabbed[1][y0:y1, x0:x1].astype(int).sum(2).mean(0))), 40)
        return np.percentile(steps[:len(steps) // 20 * 20].reshape(-1, 20).sum(1), 20)
    strip = cy + ch * max(np.arange(0.22, 0.85, 0.04), key=detail)
    r.c.set_rois({"mark_c": r.roi(cx, top + 6, cx + cw, top + 18), "strip": r.roi(cx + 40, strip, cx + cw - 40, strip + 24)})
    time.sleep(0.3); X, Y = cx + cw * 0.5, cy + ch * 0.85
    for k in range(pans):
        r.quiet(200); time.sleep(0.2)
        d = STEP_PX if k % 2 == 0 else -STEP_PX
        if drag:
            p.mouse("mouseMoved", X, Y); p.mouse("mousePressed", X, Y, "middle", 4, 1); time.sleep(0.05)
        t0 = cap.now_ms()
        for s in range(STEPS):
            if drag: p.mouse("mouseMoved", X - d * (s + 1), Y, "middle", 4)
            else: p.wheel(X, Y, d, 0)
            while cap.now_ms() < t0 + (s + 1) * STEP_MS: time.sleep(0.0005)
        if drag: p.mouse("mouseReleased", X - d * STEPS, Y, "middle", 0, 1)
        time.sleep(0.5)
        got = [g for t, g in r.frames_after(t0 - 30) if "strip" in g and (g["mark_c"] > 0).sum() > 20]
        if len(got) < 5: raise SystemExit("the marker isn't seen, is Ligma minimized?")
        canvas = follow([g["strip"].astype(np.float32) for g in got])
        html = [np.nonzero(g["mark_c"])[1].mean() * 2 for g in got]
        way = np.sign(canvas[-1] - canvas[0]); rest = html[-1] - canvas[-1]
        for i in range(1, len(got) - 1):
            if abs(canvas[i] - canvas[i - 1]) > 0.6 or abs(html[i] - html[i - 1]) > 0.6: gaps.append(float((html[i] - canvas[i] - rest) * way))
    a = np.array(gaps)
    res = {"frames": len(a), "behind": round(float((a < -3).mean()), 4), "in_step": round(float((np.abs(a) <= 3).mean()), 4), "ahead": round(float((a > 3).mean()), 4), "px": {q: round(float(np.percentile(a, q)), 1) for q in (1, 50, 99)}}
finally:
    try: p.eval(DONE)
    except Exception as e: print("teardown", e)
    r.c.stop()
json.dump({**res, "gaps": gaps}, open(f"results/step_{label}.json", "w"), indent=1)
print(json.dumps(res))
