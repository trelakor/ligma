# python t_drag.py <label>: how steadily a dragged rect keeps up with the
# cursor, frame by frame, on a light page. Lag that comes and goes feels
# worse than lag that stays, so besides how far behind, how much it varies
# and when it spikes, by the clock, to find in the renderer's trace. With 3d
# after the label, the rect and those around it are turned in a frame with a
# perspective. Results go to results/drag_<label>.json
import time, json, sys, numpy as np
import base, cap, scene, track
label = sys.argv[1]
TURNED = r"""
const {frame, track, paint, slot} = window.__feel;
const turn = (n, rotateX, rotateY, translateZ) => { n.transform3d = {type: 'FIXED_ORDER', translateZ, rotateX, rotateY, rotateZ: 0}; };
frame.scene3d = {perspective: 800, preserve3d: true};
turn(track, 25, 0, 0); turn(paint, 0, 35, 40); turn(slot, -30, 20, -40);
return 1
"""
r = base.Rig(); p = r.p
# QPC ms -> epoch ms, as the trace times frames
off = time.time() * 1000 - cap.now_ms()
res = {}
try:
    p.eval(scene.LIGHT); time.sleep(2.5)
    if sys.argv[2:] == ["3d"]:
        p.eval(TURNED); time.sleep(1.5)
    lags, spikes, gaps = [], [], []
    for k in range(8):
        p.eval("figma.currentPage.selection = []; return 1"); time.sleep(0.3)
        x, y, w, h = scene.node_css(r, "track")
        d = 2 if k % 2 == 0 else -2
        lo, hi = (x - 40, x + w + 260) if d > 0 else (x - 260, x + w + 40)
        r.c.set_rois({"wide_c": r.roi(lo, y - 20, hi, y + h + 20, 2)})
        time.sleep(0.2)
        sx, sy = x + w / 2, y + h / 2
        p.mouse("mouseMoved", sx, sy); time.sleep(0.1)
        p.mouse("mousePressed", sx, sy, "left", 1, 1); time.sleep(0.15)
        t0 = cap.now_ms(); inputs = []
        for s in range(100):
            p.mouse("mouseMoved", sx + d * (s + 1), sy, "left", 1)
            inputs.append((cap.now_ms(), d * (s + 1)))
            while cap.now_ms() < t0 + (s + 1) * 8: pass
        p.mouse("mouseReleased", sx + d * 100, sy, "left", 0, 1)
        r.settle("wide_c", inputs[-1][0], still=250)
        shown, x0 = [], None
        for t, g in r.frames_after(t0 - 1):
            a = g.get("wide_c")
            if a is None: continue
            m = a > 0
            if m.sum() < 50: continue
            xs = np.nonzero(m)[1].mean()
            if x0 is None: x0 = xs
            shown.append((t, (xs - x0) * 2 / r.dpr))
        per = track.lag(inputs, shown)
        # each shown frame's lag, with its time
        ts = [t for t, v in shown if 0.1 * abs(inputs[-1][1]) < abs(v * (inputs[-1][1] / shown[-1][1] if shown[-1][1] else 1)) < 0.9 * abs(inputs[-1][1])]
        lags += per
        med = float(np.median(per)) if per else 0
        for t, l in zip(ts, per):
            if l > med + 15: spikes.append({"drag": k, "at_ms": round(t - t0), "epoch": round(t + off), "lag": round(l, 1)})
        moving = [t for t, _ in shown if t0 < t < inputs[-1][0]]
        gaps += list(np.diff(moving))
        print(k, "med", round(med, 1), "max", round(max(per), 1) if per else None, "frames", len(moving))
    res = {"lag": base.stats(lags), "lag_sd": round(float(np.std(lags)), 1), "gap": base.stats(gaps), "gaps_over_25": int(sum(g > 25 for g in gaps)), "spikes": spikes}
finally:
    try: p.eval(scene.LIGHT_DONE)
    except Exception as e: print("teardown", e)
    r.c.stop()
json.dump(res, open(f"results/drag_{label}.json", "w"), indent=1)
print(json.dumps({k: v for k, v in res.items() if k != "spikes"}))
for s in res["spikes"][:20]: print(s)
