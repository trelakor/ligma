# Shader fills picked from Figma's fill picker, one after another, on the
# light page's paint rect: how soon each shows on hover and on click, and
# whether the rect ever shows blank on the way
import time, json, sys, numpy as np, cv2
import base, scene, ui, cap
label = sys.argv[1]
names = sys.argv[2].split(",") if len(sys.argv) > 2 else ["Mesh gradient", "Nebula", "Water caustic", "Moving gradient"]
r = base.Rig(); p = r.p
if not p.eval("return !!window.__feel"):
    if not p.eval(scene.REBIND): p.eval(scene.LIGHT)
    time.sleep(2.5)
x, y, w, h = scene.node_css(r, "paint")
r.c.set_rois({"p": r.roi(x + 8, y + 8, x + w - 8, y + h - 8, 4)})
BG, BLUE = 237 + 237 + 242, 51 + 77 + 230

def kind(a):
    m, s = a.mean(), a.std()
    if abs(m - BG) < 10 and s < 8: return "blank"
    if abs(m - BLUE) < 12 and s < 8: return "solid"
    return "shader"

def open_gallery(tries=3):
    p.key("Escape"); time.sleep(0.2)
    p.eval("window.__feel.paint.fills = [{type: 'SOLID', color: {r: 0.2, g: 0.3, b: 0.9}}]; figma.currentPage.selection = [window.__feel.paint]; return 1")
    time.sleep(0.8)
    sw = [l for l in ui.labels(p, ui.panel(p)) if l[4].startswith("Solid color hex")]
    ui.click(p, sw[0][0] + 7, sw[0][1] + 7); time.sleep(1.0)
    tab = p.eval("""for (const el of document.querySelectorAll('input[data-tooltip="Shader"]')) { const b = el.getBoundingClientRect(); if (b.width) return [b.x + b.width / 2, b.y + b.height / 2]; } return null""")
    if not tab:
        return open_gallery(tries - 1) if tries else []
    ui.click(p, tab[0], tab[1])
    for _ in range(60):
        time.sleep(0.25)
        tiles = [l for l in ui.labels(p, ui.popups(p)) if l[3] > 60]
        shown = " ".join(t[4] for t in tiles)
        if all(n in shown for n in names): return tiles
    return tiles

def watch(t0, ms):
    time.sleep(ms / 1000)
    fs = [(t - t0, kind(g["p"])) for t, g in r.frames_after(t0) if "p" in g]
    return fs

out = []
for name in names:
    tiles = open_gallery()
    tile = [t for t in tiles if name in t[4]]
    if not tile:
        print(name, "not in gallery", [t[4] for t in tiles]); p.key("Escape"); continue
    tx, ty = tile[0][0] + tile[0][2] / 2, tile[0][1] + 50
    r.quiet(100)
    t0 = cap.now_ms(); p.mouse("mouseMoved", tx, ty)
    hover = watch(t0, 1500)
    t1 = cap.now_ms(); p.mouse("mousePressed", tx, ty, "left", 1, 1); p.mouse("mouseReleased", tx, ty, "left", 0, 1)
    click = watch(t1, 3000)
    t, img = r.c.grab(); X, Y = r.px(x, y)
    cv2.imwrite(f"shots_{label}_{name.replace(' ', '_')}.png", img[Y - 30:Y + int(h * r.dpr) + 30, X - 30:X + int(w * r.dpr) + 30])
    def first(fs, k): return next((round(t) for t, v in fs if v == k), None)
    row = {"name": name, "hover_shader": first(hover, "shader"), "hover_blank": sum(v == "blank" for _, v in hover),
           "click_shader": first(click, "shader"), "click_blank": sum(v == "blank" for _, v in click),
           "end": click[-1][1] if click else None, "frames": len(click),
           "hseq": [(round(t), {"blank": "b", "solid": "o", "shader": "h"}[v]) for t, v in hover][:12], "cseq": [(round(t), {"blank": "b", "solid": "o", "shader": "h"}[v]) for t, v in click][:12]}
    print(json.dumps(row)); out.append(row)
    p.key("Escape"); time.sleep(0.3); p.key("Escape"); time.sleep(0.5)
json.dump(out, open(f"results/fill_{label}.json", "w"), indent=1)
