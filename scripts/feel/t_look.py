# python t_look.py <label>: the canvas as it rests, at a few zooms of the
# file's own view and of a page of text, shapes and a selection, saved to
# look_<label>/ to set beside another renderer's (see look_diff.py)
import time, json, sys, os, cv2
import base, scene
label = sys.argv[1]
r = base.Rig(); p = r.p
out = f"look_{label}"
os.makedirs(out, exist_ok=True)
cx, cy, cw, ch = r.canvas
X0, Y0 = r.px(cx, cy); X1, Y1 = r.px(cx + cw, cy + ch)

def shot(name, wait=3.0):
    p.eval("figma.currentPage.selection = figma.currentPage.selection; return 1")
    time.sleep(wait); r.quiet(400, timeout=8000); time.sleep(0.5)
    t, img = r.c.grab()
    cv2.imwrite(f"{out}/{name}.png", img[Y0:Y1, X0:X1])

TEXT = r"""
const f = window.__feel.frame;
await figma.loadFontAsync({family: 'Inter', style: 'Regular'});
await figma.loadFontAsync({family: 'Inter', style: 'Bold'});
const add = (n, x, y) => { f.appendChild(n); n.x = x; n.y = y; return n; };
let y = 700;
for (const size of [9, 11, 13, 16, 24]) {
  const t = add(figma.createText(), 900, y); t.fontSize = size; t.characters = `The quick brown fox jumps ${size}px`;
  t.fills = [{type: 'SOLID', color: {r: 0.1, g: 0.1, b: 0.12}}]; y += size + 10;
}
const b = add(figma.createText(), 900, y + 10); b.fontName = {family: 'Inter', style: 'Bold'}; b.fontSize = 14; b.characters = 'Bold label 14';
const e = add(figma.createEllipse(), 1150, 120); e.resize(90, 90); e.fills = [{type: 'GRADIENT_LINEAR', gradientTransform: [[1, 0, 0], [0, 1, 0]], gradientStops: [{position: 0, color: {r: 1, g: 0.4, b: 0.2, a: 1}}, {position: 1, color: {r: 0.2, g: 0.3, b: 1, a: 1}}]}];
const s = add(figma.createRectangle(), 1150, 260); s.resize(140, 90); s.cornerRadius = 16; s.fills = [{type: 'SOLID', color: {r: 1, g: 1, b: 1}}];
s.effects = [{type: 'DROP_SHADOW', color: {r: 0, g: 0, b: 0, a: 0.25}, offset: {x: 0, y: 6}, radius: 18, spread: 0, visible: true, blendMode: 'NORMAL'}];
const l = add(figma.createLine(), 1150, 400); l.resize(160, 0); l.strokes = [{type: 'SOLID', color: {r: 0, g: 0, b: 0}}]; l.strokeWeight = 1;
const v = add(figma.createRectangle(), 1150, 430); v.resize(120, 60); v.fills = []; v.strokes = [{type: 'SOLID', color: {r: 0.2, g: 0.2, b: 0.2}}]; v.strokeWeight = 1;
return 1
"""
view = p.eval("return JSON.stringify([figma.viewport.center, figma.viewport.zoom])")
try:
    c, z = json.loads(view)
    for zoom in (z, z / 2, z * 2, z * 4):
        p.eval(f"figma.viewport.center = {json.dumps(c)}; figma.viewport.zoom = {zoom}; figma.currentPage.selection = []; return 1")
        shot(f"file_{zoom / z:g}x", 6.0)
    p.eval(f"const [c, z] = {view}; figma.viewport.center = c; figma.viewport.zoom = z; return 1")
    p.eval(scene.LIGHT); time.sleep(2.0)
    p.eval(TEXT); time.sleep(1.0)
    for zoom in (1, 2, 0.5):
        p.eval(f"figma.viewport.center = {{x: 1050, y: 520}}; figma.viewport.zoom = {zoom}; figma.currentPage.selection = [window.__feel.track]; return 1")
        shot(f"page_{zoom:g}x")
finally:
    try:
        if p.eval("return figma.currentPage.name") == "__feel": p.eval(scene.LIGHT_DONE)
    except Exception as e: print("teardown", e)
    p.eval(f"const [c, z] = {view}; figma.viewport.center = c; figma.viewport.zoom = z; figma.currentPage.selection = []; return 1")
    r.c.stop()
print("saved", out)
