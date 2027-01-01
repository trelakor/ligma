# python t_page.py <label>: pages switched by clicking them in Figma's pages
# list, between the file's own and a light one, timed from the click to the
# first frame of the other page, to when it stops changing, and how many
# times it changes between. Results go to results/page_<label>.json
import time, json, sys, numpy as np
import base, cap, scene
label = sys.argv[1]
r = base.Rig(); p = r.p
cx, cy, cw, ch = r.canvas

# Where a page's row is in the pages list, in CSS px
ROW = r"""
const name = %s;
const rows = [...document.querySelectorAll('[data-testid="page-row"], [role="treeitem"], [class*="pages_panel"] *')];
const hit = rows.find(e => e.children.length <= 3 && e.textContent.trim() === name && e.getBoundingClientRect().width > 40)
  || [...document.querySelectorAll('div, span')].find(e => e.childElementCount === 0 && e.textContent.trim() === name && e.getBoundingClientRect().x < 300 && e.getBoundingClientRect().y < 400);
if (!hit) return null;
const b = hit.getBoundingClientRect();
return [b.x + Math.min(b.width / 2, 60), b.y + b.height / 2];
"""

res = {}
try:
    home = p.eval("return figma.currentPage.name")
    p.eval(scene.LIGHT); time.sleep(2.5)
    r.c.set_rois({"view": r.roi(cx + cw * 0.1, ch * 0.1, cx + cw * 0.9, ch * 0.9, 4)})
    rows = {"heavy": [], "light": []}
    for k in range(10):
        to = home if k % 2 == 0 else "__feel"
        at = p.eval(ROW % json.dumps(to))
        if not at: print("no row for", to); break
        time.sleep(0.8); r.quiet(300, timeout=8000); time.sleep(0.2)
        b = r.latest("view"); t0 = cap.now_ms()
        p.mouse("mousePressed", at[0], at[1], "left", 1, 1); p.mouse("mouseReleased", at[0], at[1], "left", 0, 1)
        first = r.first_change("view", b, t0, timeout=10000, thresh=20, frac=0.05)
        done = r.settle("view", t0, still=800, timeout=15000, thresh=12, frac=0.01)
        fs = [(t, g["view"]) for t, g in r.frames_after(t0) if "view" in g]
        changes = sum(1 for (_, a), (_, c) in zip(fs, fs[1:]) if (np.abs(c - a) > 12).mean() > 0.01)
        now = p.eval("return figma.currentPage.name")
        row = {"first": first, "done": done, "changes": changes, "on": now}
        print(to, row)
        rows["heavy" if to == home else "light"].append(row)
    for kind, xs in rows.items():
        ok = [x for x in xs if x["first"] is not None]
        res[kind] = {"first": base.stats([x["first"] for x in ok]), "done": base.stats([x["done"] for x in ok]), "changes": float(np.median([x["changes"] for x in ok])) if ok else None}
finally:
    try: p.eval(scene.LIGHT_DONE)
    except Exception as e: print("teardown", e)
    r.c.stop()
json.dump(res, open(f"results/page_{label}.json", "w"), indent=1)
print(json.dumps({k: {"first": v["first"].get("med"), "done": v["done"].get("med"), "done_max": v["done"].get("max"), "changes": v["changes"]} for k, v in res.items()}))
