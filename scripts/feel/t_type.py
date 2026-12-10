# python t_type.py <label> [light]: text typed fast into a text layer over
# the file's own page, or on a light page, with key events at a set rate
# whether or not the page keeps up, as fingers do. Per rate: how far behind
# the keys each letter showed, how long the page's main thread took per key,
# and its long frames. Results go to results/type_<label>.json
import time, json, sys, os, numpy as np
import base, cap, scene
label = sys.argv[1]
light = len(sys.argv) > 2 and sys.argv[2] == "light"
r = base.Rig(); p = r.p
TRACE = os.environ["TEMP"] + "\\ligma-trace.txt"
off = time.time() * 1000 - cap.now_ms()

SETUP = r"""
for (const n of figma.currentPage.findChildren(n => n.name.startsWith('__feel'))) n.remove();
if (!%s) {
  window.__feelView = {center: figma.viewport.center, zoom: figma.viewport.zoom};
  figma.viewport.zoom = 1; const b = figma.viewport.bounds;
  figma.viewport.center = {x: 427 + b.width / 2, y: 111 + b.height / 2};
}
const vb = figma.viewport.bounds;
const bg = figma.createRectangle(); bg.name = '__feel_bg'; bg.resize(Math.min(1300, vb.width - 80), 120);
bg.x = Math.round(vb.x + 40); bg.y = Math.round(vb.y + vb.height * 0.45);
bg.fills = [{type: 'SOLID', color: {r: 1, g: 1, b: 1}}];
await figma.loadFontAsync({family: 'Inter', style: 'Regular'});
const t = figma.createText(); t.name = '__feel'; t.fontSize = 32; t.characters = 'H';
t.x = bg.x + 20; t.y = bg.y + 40; t.fills = [{type: 'SOLID', color: {r: 0, g: 0, b: 0}}];
window.__feelType = {text: t, bg};
figma.currentPage.selection = [];
const z = figma.viewport.zoom, c = %s;
return [c[0] + (bg.x - vb.x) * z, c[1] + (bg.y - vb.y) * z, bg.width * z, bg.height * z, c[0] + (t.x - vb.x) * z, c[1] + (t.y - vb.y) * z]
"""
DONE = r"""
for (const n of figma.currentPage.findChildren(n => n.name.startsWith('__feel'))) n.remove();
if (window.__feelView) { figma.viewport.center = window.__feelView.center; figma.viewport.zoom = window.__feelView.zoom; delete window.__feelView; }
if (window.__feelPerf) { for (const o of window.__feelPerf.obs) o.disconnect(); delete window.__feelPerf; }
delete window.__feelType;
return 1
"""
WATCH = r"""
if (window.__feelPerf) for (const o of window.__feelPerf.obs) o.disconnect();
const perf = window.__feelPerf = {ev: [], loaf: [], obs: []};
const a = new PerformanceObserver(l => { for (const e of l.getEntries()) if (e.name === 'keydown') perf.ev.push([e.startTime, e.processingStart - e.startTime, e.processingEnd - e.processingStart, e.duration]); });
a.observe({type: 'event', durationThreshold: 16});
const b = new PerformanceObserver(l => { for (const e of l.getEntries()) perf.loaf.push([e.startTime, e.duration, e.blockingDuration, e.scripts.map(s => [s.invoker.slice(0, 40), Math.round(s.duration)])]); });
b.observe({type: 'long-animation-frame'});
perf.obs = [a, b];
return 1
"""

res = {}
try:
    if light:
        p.eval(scene.LIGHT); time.sleep(2.5)
    bx, by, bw, bh, tx, ty = p.eval(SETUP % ("true" if light else "false", json.dumps(r.canvas))); time.sleep(1.5)
    step = 2
    r.c.set_rois({"ink": r.roi(bx + 4, by + 30, bx + bw - 4, by + bh - 30, step)})
    for cps, n in ((8, 30), (16, 40), (33, 40)):
        # the text back to one letter, all of it selected in edit mode
        p.key("Escape", vk=27); p.key("Escape", vk=27); time.sleep(0.2)
        p.eval("window.__feelType.text.characters = 'H'; figma.currentPage.selection = [window.__feelType.text]; return 1"); time.sleep(0.5)
        p.key("Enter", vk=13); time.sleep(0.6)
        p.key("End", vk=35); time.sleep(0.4)
        p.eval(WATCH); time.sleep(0.3)
        r.quiet(200)
        start_size = os.path.getsize(TRACE) if os.path.exists(TRACE) else 0
        t0 = cap.now_ms(); keys = []
        for k in range(n):
            while cap.now_ms() < t0 + k * 1000 / cps: pass
            keys.append(cap.now_ms())
            p.send("Input.dispatchKeyEvent", {"type": "keyDown", "key": "H", "code": "KeyH", "windowsVirtualKeyCode": 72, "text": "H"}, wait=False)
            p.send("Input.dispatchKeyEvent", {"type": "keyUp", "key": "H", "code": "KeyH", "windowsVirtualKeyCode": 72}, wait=False)
        r.settle("ink", keys[-1], still=400, timeout=8000)
        time.sleep(0.3)
        perf = p.eval("return window.__feelPerf")
        # how many letters each captured frame shows, from how far right the ink goes
        rows = []
        for t, got in r.frames_after(t0 - 300):
            a = got.get("ink")
            if a is None: continue
            cols = np.nonzero((a < 300).sum(axis=0) >= 3)[0]
            rows.append((t, int(cols[-1]) if len(cols) else 0))
        before = [x for t, x in rows if t < t0]
        x1 = float(np.median(before)) if before else 0.0
        xn = float(np.median([x for t, x in rows[-5:]]))
        adv = (xn - x1) / n
        if adv <= 0.5:
            print(cps, "no letters shown", x1, xn); continue
        lags, shown_at = [], []
        for i, tk in enumerate(keys):
            need = x1 + adv * (i + 1) - adv * 0.4
            ts = next((t for t, x in rows if t >= tk and x >= need), None)
            if ts is not None: lags.append(ts - tk); shown_at.append(ts)
        # frames that showed more letters, and the longest wait between two
        grow = [t for (t, x), (_, xp) in zip(rows[1:], rows) if x > xp + adv * 0.4 and t > t0]
        gaps = list(np.diff(grow))
        ev = perf["ev"]; loaf = perf["loaf"]
        key_ms = [e[2] for e in ev]
        res[f"{cps}cps"] = {
            "lag": base.stats(lags), "shown_updates": len(grow), "longest_gap": round(max(gaps), 1) if gaps else None,
            "caught_up_ms_after_last_key": round(shown_at[-1] - keys[-1], 1) if shown_at else None,
            "key_handler_ms": base.stats(key_ms), "key_input_delay_ms": base.stats([e[1] for e in ev]), "slow_keys": len(ev),
            "long_frames": len(loaf), "long_frames_ms": base.stats([l[1] for l in loaf]), "blocked_ms": round(sum(l[2] for l in loaf)),
            "epoch": [round(keys[0] + off), round(keys[-1] + off)], "trace": [start_size, os.path.getsize(TRACE) if os.path.exists(TRACE) else 0],
            "worst_frames": sorted(loaf, key=lambda l: -l[1])[:3],
        }
        print(cps, "cps:", json.dumps({k: v for k, v in res[f"{cps}cps"].items() if k not in ("worst_frames", "epoch", "trace")}))
finally:
    try:
        p.key("Escape", vk=27); p.key("Escape", vk=27); time.sleep(0.3)
        p.eval(DONE)
        if light: p.eval(scene.LIGHT_DONE)
    except Exception as e: print("teardown", e)
    r.c.stop()
json.dump(res, open(f"results/type_{label}.json", "w"), indent=1)
