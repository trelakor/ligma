# Shaders on a layer, as picked from Figma's gallery: applied, scrubbed,
# switched by hovering and clicking others. Per phase, how long the layer
# showed nothing (the canvas background where it is) and how long its
# look took to settle
import time, json, sys, os, numpy as np, cv2, base, cap, scene, ui
TRACE = os.environ['TEMP'] + '\\ligma-trace.txt'
label = sys.argv[1]
r = base.Rig(); p = r.p
p.eval(scene.LIGHT); time.sleep(2.5)
px_, py_, pw, ph = scene.node_css(r, "paint")
r.c.set_rois({"node": r.roi(px_ + 4, py_ + 4, px_ + pw - 4, py_ + ph - 4, 2)})
os.makedirs(f"shots_{label}", exist_ok=True)
for f in os.listdir(f"shots_{label}"): os.remove(f"shots_{label}/{f}")
events = []
def mark(what): events.append((cap.now_ms(), what))
def tiles():
    return {l[4]: l for l in ui.labels(p, ui.popups(p)) if l[3] > 100}
def tile(name):
    for k, l in tiles().items():
        if k.endswith(name): return l
def shot(name):
    t, img = r.c.grab(); cv2.imwrite(f"shots_{label}/{name}.png", img)
names = ["Glowing particles", "Dither", "Gooey merge", "Chromatic metal"]
try:
    p.eval("figma.currentPage.selection = [window.__feel.paint]; return 1"); time.sleep(0.6)
    add = [l for l in ui.labels(p, ui.panel(p)) if l[4] == "Add effect"][0]
    ui.click(p, add[0] + add[2] / 2, add[1] + add[3] / 2); time.sleep(0.8)
    shader = [l for l in ui.labels(p, ui.panel(p)) if l[4] == "Shader"]
    ui.click(p, shader[0][0] + 60, shader[0][1] + 12); time.sleep(1.5)
    t_start = cap.now_ms()
    l = tile(names[0]); mark("apply " + names[0]); ui.click(p, l[0] + l[2] / 2, l[1] + 50); time.sleep(2.5); shot("1_applied")
    # scrub Density across and back
    sl = ui.slider(p, "Density")
    x0, y0 = sl[0] + sl[2] * 0.5, sl[1] + sl[3] / 2
    p.mouse("mouseMoved", x0, y0); time.sleep(0.1); mark("scrub density"); os.environ["SCRUB_START"] = str(os.path.getsize(TRACE))
    p.mouse("mousePressed", x0, y0, "left", 1, 1)
    for k in range(90):
        x = x0 + 55 * np.sin(k / 90 * 2 * np.pi)
        p.mouse("mouseMoved", x, y0, "left", 1); time.sleep(0.016)
    p.mouse("mouseReleased", x, y0, "left", 0, 1); mark("scrubbed"); os.environ["SCRUB_END"] = str(os.path.getsize(TRACE)); time.sleep(2.0); shot("2_scrubbed")
    # switch through the header's gallery: hover each, then pick it
    for n in names[1:] + names[:1]:
        hdr = [l for l in ui.labels(p, ui.popups(p)) if l[4] == "Effect settings"]
        if not hdr: print("no header"); break
        ui.click(p, hdr[0][0] + 40, hdr[0][1] + 12); time.sleep(1.0)
        l = tile(n)
        if not l: print("no tile", n, list(tiles())); shot("missing_" + n); p.key("Escape", vk=27); continue
        mark("hover " + n); p.mouse("mouseMoved", l[0] + l[2] / 2, l[1] + 50); time.sleep(1.5)
        mark("pick " + n); ui.click(p, l[0] + l[2] / 2, l[1] + 50); time.sleep(2.5); shot("3_" + n)
    mark("end")
    fs = r.frames_after(t_start - 1)
finally:
    p.key("Escape", vk=27); p.key("Escape", vk=27); time.sleep(0.3)
    p.eval(scene.LIGHT_DONE); r.c.stop()
bg = 242 + 237 + 237
rows = [(t, float((np.abs(got["node"] - bg) < 12).mean()), got["node"]) for t, got in fs if "node" in got]
summary = []
for i, (t0, what) in enumerate(events[:-1]):
    t1 = events[i + 1][0]
    seg = [(t, g, a) for t, g, a in rows if t0 <= t < t1]
    gone = sum(b[0] - a[0] for a, b in zip(seg, seg[1:]) if a[1] > 0.5)
    first_gone = next((round(t - t0) for t, g, a in seg if g > 0.5), None)
    # settle: last frame whose look changed a lot from the one before
    last = None
    for (ta, ga, aa), (tb, gb, ab) in zip(seg, seg[1:]):
        if np.abs(ab - aa).mean() > 4: last = tb
    summary.append({"phase": what, "gone_ms": round(gone), "gone_from": first_gone, "frames": len(seg), "last_big_change": last and round(last - t0)})
for s in summary: print(json.dumps(s))
json.dump(summary, open(f"results/shader_{label}.json", "w"))

if "SCRUB_START" in os.environ:
    with open(TRACE, "rb") as f:
        f.seek(int(os.environ["SCRUB_START"])); txt = f.read(int(os.environ["SCRUB_END"]) - int(os.environ["SCRUB_START"]) + 400000).decode("utf8", "replace")
    open(f"results/scrub_trace_{label}.txt", "w", encoding="utf8").write(txt)
