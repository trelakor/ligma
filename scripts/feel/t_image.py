# python t_image.py <label> [WxH,...]: photos pasted onto the canvas, from a
# small one to a camera's, timed from the paste to the first frame that shows any of
# it, to when it stops changing, and how many times it changes between, as
# it's shown soft first. Results go to results/image_<label>.json
import time, json, sys, numpy as np
import base, cap, scene
label = sys.argv[1]
r = base.Rig(); p = r.p
cx, cy, cw, ch = r.canvas

# A photo-like JPEG: smooth light and shade, fine grain and edges, which a
# soft stand-in looks unlike
MAKE_PHOTO = r"""
const [k, w, h] = [%d, %d, %d];
const cv = new OffscreenCanvas(w, h); const g = cv.getContext('2d');
const sky = g.createLinearGradient(0, 0, w * 0.3, h);
sky.addColorStop(0, `hsl(${k * 47 %% 360} 60%% 70%%)`); sky.addColorStop(1, `hsl(${(k * 47 + 120) %% 360} 50%% 25%%)`);
g.fillStyle = sky; g.fillRect(0, 0, w, h);
for (let i = 0; i < 400; i++) {
  g.fillStyle = `hsla(${(i * 13 + k * 31) %% 360} 70%% ${30 + i %% 50}%% / 0.5)`;
  g.beginPath(); g.arc((i * 7919) %% w, (i * 104729) %% h, 4 + (i * 31) %% (w / 12), 0, 7); g.fill();
}
const img = g.getImageData(0, 0, w, h); const d = img.data;
for (let i = 0; i < d.length; i += 4) { const n = (Math.random() - 0.5) * 40; d[i] += n; d[i + 1] += n; d[i + 2] += n; }
g.putImageData(img, 0, 0);
g.fillStyle = '#fff'; g.font = `${Math.round(h / 12)}px sans-serif`; g.fillText('photo ' + k + ' ' + Math.random().toFixed(5), w * 0.05, h * 0.15);
const blob = await cv.convertToBlob({type: 'image/jpeg', quality: 0.9});
window.__feelPng = new File([blob], 'photo' + k + '.jpg', {type: 'image/jpeg'});
return blob.size
"""
PASTE = "const dt = new DataTransfer(); dt.items.add(window.__feelPng); (document.querySelector('.focus-target') || document.body).dispatchEvent(new ClipboardEvent('paste', {clipboardData: dt, bubbles: true, cancelable: true})); return 1"

res = {}
try:
    p.eval(scene.LIGHT); time.sleep(2.5)
    r.c.set_rois({"mid": r.roi(cx + cw * 0.3, ch * 0.3, cx + cw * 0.7, ch * 0.7, 2)})
    sizes = [tuple(map(int, x.split("x"))) for x in sys.argv[2].split(",")] if len(sys.argv) > 2 else [(1600, 1200), (4032, 3024), (6000, 4000)]
    for w, h in sizes:
        rows = []
        for k in range(4):
            size = p.eval(MAKE_PHOTO % (k, w, h))
            p.eval("figma.currentPage.selection = []; figma.viewport.zoom = 0.25; figma.viewport.center = {x: 700 + %d * 9000, y: 9000}; return 1" % k)
            time.sleep(0.6); r.quiet(200, timeout=4000); time.sleep(0.1)
            b = r.latest("mid"); t0 = cap.now_ms()
            p.eval(PASTE, wait=False)
            first = r.first_change("mid", b, t0, timeout=10000, thresh=30, frac=0.2)
            done = r.settle("mid", t0, still=600, timeout=10000, thresh=12, frac=0.01)
            fs = [(t, g["mid"]) for t, g in r.frames_after(t0) if "mid" in g]
            changes = sum(1 for (_, a), (_, c) in zip(fs, fs[1:]) if (np.abs(c - a) > 12).mean() > 0.01)
            rows.append({"first": first, "done": done, "changes": changes, "kb": size // 1024})
            print(w, h, rows[-1])
        ok = [x for x in rows if x["first"] is not None and x["done"] is not None]
        res[f"{w}x{h}"] = {"first": base.stats([x["first"] for x in ok]), "done": base.stats([x["done"] for x in ok]),
                           "changes": float(np.median([x["changes"] for x in ok])) if ok else None}
finally:
    try: p.eval(scene.LIGHT_DONE)
    except Exception as e: print("teardown", e)
    r.c.stop()
json.dump(res, open(f"results/image_{label}.json", "w"), indent=1)
print(json.dumps({k: {"first": v["first"]["med"], "done": v["done"]["med"], "done_max": v["done"]["max"], "changes": v["changes"]} for k, v in res.items()}))
