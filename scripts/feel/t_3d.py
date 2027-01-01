# python t_3d.py <label> [cells]: layers turned in 3D and frames with a
# perspective, a cell for each case, saved to look_3d_<label>/ to set beside
# another renderer's with `look_diff.py 3d_<a> 3d_<b>`. Cells are by index,
# as in 5,9
import time, json, sys, os, cv2
import base, scene
label = sys.argv[1]
only = [int(i) for i in sys.argv[2].split(",")] if len(sys.argv) > 2 else None
r = base.Rig(); p = r.p
out = f"look_3d_{label}"
os.makedirs(out, exist_ok=True)
cx, cy, cw, ch = r.canvas
CW, CH, GAP, COLS = 360, 260, 40, 4

SETUP = r"""
if (figma.currentPage.name === '__feel') {
  const back = figma.root.children.find(p => p.name !== '__feel');
  const was = window.__feelWas && await figma.getNodeByIdAsync(window.__feelWas);
  await figma.setCurrentPageAsync(was && was.name !== '__feel' ? was : back);
}
window.__feelWas = figma.currentPage.id;
window.__feelView = {center: figma.viewport.center, zoom: figma.viewport.zoom};
for (const p of figma.root.children) if (p.name === '__feel') p.remove();
const page = figma.createPage(); page.name = '__feel';
await figma.setCurrentPageAsync(page);
await figma.loadFontAsync({family: 'Inter', style: 'Regular'});
await figma.loadFontAsync({family: 'Inter', style: 'Bold'});
const [CW, CH, GAP, COLS] = %s;
const solid = (r, g, b) => [{type: 'SOLID', color: {r, g, b}}];
const turn = (n, rotateX, rotateY, rotateZ, translateZ = 0, more = {}) => { n.transform3d = {type: 'FIXED_ORDER', translateZ, rotateX, rotateY, rotateZ, ...more}; return n; };
const scene3d = (n, perspective, preserve3d = true) => { n.scene3d = {perspective, preserve3d}; return n; };
// The ones that come out past the camera cover everything around them, so
// they're far from the rest and from each other
const FAR = ['near', 'behind', 'through', 'perspective 0'];
let count = 0, far = 0;
const at = [];
const cell = (name) => {
  const f = figma.createFrame(); f.name = name; f.resize(CW, CH);
  if (FAR.includes(name)) { f.x = 0; f.y = 30000 * ++far; }
  else { f.x = (count %% COLS) * (CW + GAP); f.y = Math.floor(count / COLS) * (CH + GAP); count++; }
  at.push([f.x + CW / 2, f.y + CH / 2, FAR.includes(name)]);
  f.fills = solid(1, 1, 1); f.clipsContent = false;
  return f;
};
const put = (parent, n, x, y) => { parent.appendChild(n); n.x = x; n.y = y; return n; };
const rect = (parent, x, y, w, h, fills) => { const n = figma.createRectangle(); n.resize(w, h); n.fills = fills; return put(parent, n, x, y); };
// A card with a gradient, a rounded corner, a stroke, text and a dot, so a
// turn shows in each kind of thing drawn
const card = (parent, x = 100, y = 75, w = 160, h = 110, hue = 0) => {
  const f = figma.createFrame(); f.name = 'card'; f.resize(w, h); f.cornerRadius = 14;
  const a = [[0.2, 0.4, 1], [1, 0.35, 0.3], [0.15, 0.7, 0.45]][hue %% 3], b = [[0.7, 0.3, 1], [1, 0.75, 0.2], [0.1, 0.5, 0.8]][hue %% 3];
  f.fills = [{type: 'GRADIENT_LINEAR', gradientTransform: [[1, 0, 0], [0, 1, 0]], gradientStops: [{position: 0, color: {r: a[0], g: a[1], b: a[2], a: 1}}, {position: 1, color: {r: b[0], g: b[1], b: b[2], a: 1}}]}];
  f.strokes = solid(0.05, 0.05, 0.1); f.strokeWeight = 2;
  const t = figma.createText(); t.fontName = {family: 'Inter', style: 'Bold'}; t.fontSize = 22; t.characters = 'Turn 3D'; t.fills = solid(1, 1, 1); put(f, t, 14, 12);
  const s = figma.createText(); s.fontSize = 11; s.characters = 'The quick brown fox jumps'; s.fills = solid(1, 1, 1); put(f, s, 14, 46);
  const e = figma.createEllipse(); e.resize(28, 28); e.fills = solid(1, 0.9, 0.2); put(f, e, w - 44, h - 44);
  return put(parent, f, x, y);
};
const cases = [
  ['flat', (c) => card(c)],
  ['y40', (c) => turn(card(c), 0, 40, 0)],
  ['x50', (c) => turn(card(c), 50, 0, 0)],
  ['xyz30', (c) => turn(card(c), 30, 30, 30)],
  ['z100 alone', (c) => turn(card(c), 0, 0, 0, 100)],
  ['scene800 y40', (c) => { scene3d(c, 800); turn(card(c), 0, 40, 0); }],
  ['scene300 x60', (c) => { scene3d(c, 300); turn(card(c), 60, 0, 0); }],
  ['scene500 flat y50', (c) => { scene3d(c, 500, false); turn(card(c), 0, 50, 0); }],
  ['scene800 z', (c) => { scene3d(c, 800); turn(card(c, 30, 75, 140, 100), 0, 0, 0, 150); turn(card(c, 200, 75, 140, 100, 1), 0, 0, 0, -150); }],
  ['scene600 cross', (c) => { scene3d(c, 600); turn(card(c), 0, 45, 0); turn(card(c, 100, 75, 160, 110, 1), 0, -45, 0); }],
  ['scene600 back', (c) => { scene3d(c, 600); turn(card(c, 20, 75, 150, 110), 0, 180, 0, 0, {backfaceVisible: false}); turn(card(c, 190, 75, 150, 110, 1), 0, 180, 0, 0, {backfaceVisible: true}); }],
  ['alone back', (c) => { turn(card(c, 20, 75, 150, 110), 0, 180, 0, 0, {backfaceVisible: false}); turn(card(c, 190, 75, 150, 110, 1), 0, 150, 0, 0, {backfaceVisible: true}); }],
  ['nested preserve', (c) => { scene3d(c, 600); const inner = figma.createFrame(); inner.resize(240, 180); inner.fills = solid(0.9, 0.9, 0.95); inner.clipsContent = false; put(c, inner, 60, 40); scene3d(inner, 500, true); turn(inner, 0, 30, 0); turn(card(inner, 40, 35), 40, 0, 0, 30); }],
  ['nested flat', (c) => { scene3d(c, 600); const inner = figma.createFrame(); inner.resize(240, 180); inner.fills = solid(0.9, 0.9, 0.95); inner.clipsContent = false; put(c, inner, 60, 40); turn(inner, 0, 30, 0); turn(card(inner, 40, 35), 40, 0, 0, 30); }],
  ['origin corner', (c) => { scene3d(c, 500); const n = card(c); n.transformOrigin = {x: {unit: 'PERCENT', value: 0}, y: {unit: 'PERCENT', value: 0}}; turn(n, 0, 50, 0); }],
  ['effects', (c) => { scene3d(c, 600); const a = card(c, 20, 75, 150, 110); a.effects = [{type: 'DROP_SHADOW', color: {r: 0, g: 0, b: 0, a: 0.4}, offset: {x: 0, y: 10}, radius: 16, spread: 0, visible: true, blendMode: 'NORMAL'}]; turn(a, 0, 40, 0); const b = card(c, 190, 75, 150, 110, 1); b.effects = [{type: 'LAYER_BLUR', radius: 4, visible: true}]; turn(b, 40, 0, 0); }],
  ['blend', (c) => { scene3d(c, 600); c.fills = solid(0.95, 0.8, 0.3); const a = card(c, 20, 75, 150, 110); a.opacity = 0.5; turn(a, 0, 40, 0); const b = card(c, 190, 75, 150, 110, 1); b.blendMode = 'MULTIPLY'; turn(b, 0, -40, 0); }],
  ['clipped', (c) => { scene3d(c, 400); c.clipsContent = true; turn(card(c, 220, 120, 200, 160), 0, -50, 0, 60); }],
  ['text', (c) => { scene3d(c, 400); const t = figma.createText(); t.fontSize = 14; t.characters = 'A long time ago in a file\nfar, far away, layers\nturned in three dimensions\nand text stayed sharp\nall the way to the back'; t.fills = solid(0.1, 0.1, 0.12); t.textAlignHorizontal = 'CENTER'; put(c, t, 90, 70); turn(t, 55, 0, 0); }],
  ['scene turned', (c) => { scene3d(c, 600); turn(c, 0, 20, 0); turn(card(c), 0, 40, 0, 40); }],
  ['group', (c) => { scene3d(c, 600); const a = rect(c, 90, 70, 90, 90, solid(0.9, 0.2, 0.3)); const b = rect(c, 150, 110, 110, 80, solid(0.2, 0.6, 0.9)); const g = figma.group([a, b], c); turn(g, 20, 45, 10); }],
  ['edge on', (c) => { scene3d(c, 600); turn(card(c, 20, 75, 150, 110), 0, 86, 0); turn(card(c, 190, 75, 150, 110, 1), 0, 90, 0); }],
  ['near', (c) => { scene3d(c, 120); turn(card(c, 30, 75, 140, 100), 0, 0, 0, 80); turn(card(c, 200, 75, 140, 100, 1), 0, 60, 0, 60); }],
  ['thin', (c) => { scene3d(c, 300); const e = figma.createEllipse(); e.resize(180, 180); e.fills = []; e.strokes = solid(0.1, 0.1, 0.1); e.strokeWeight = 1; put(c, e, 90, 40); turn(e, 0, 60, 0); const l = figma.createLine(); l.resize(200, 0); l.strokes = solid(0.8, 0.1, 0.1); l.strokeWeight = 1; put(c, l, 80, 230); turn(l, 0, 70, 20); }],
  ['mirror back', (c) => { scene3d(c, 600); const a = card(c, 20, 75, 150, 110); a.relativeTransform = [[-1, 0, 170], [0, 1, 75]]; turn(a, 0, 0, 0, 0, {backfaceVisible: false}); const b = card(c, 190, 75, 150, 110, 1); b.relativeTransform = [[-1, 0, 340], [0, 1, 75]]; }],
  ['nested back', (c) => { scene3d(c, 600); const inner = figma.createFrame(); inner.resize(300, 180); inner.fills = solid(0.9, 0.9, 0.95); inner.clipsContent = false; put(c, inner, 30, 40); scene3d(inner, 600, true); turn(inner, 0, 180, 0); turn(card(inner, 10, 35, 130, 110), 0, 180, 0, -20, {backfaceVisible: false}); turn(card(inner, 160, 35, 130, 110, 1), 0, 0, 0, -20, {backfaceVisible: false}); }],
  ['nested back flat', (c) => { scene3d(c, 600); const inner = figma.createFrame(); inner.resize(300, 180); inner.fills = solid(0.9, 0.9, 0.95); inner.clipsContent = false; put(c, inner, 30, 40); turn(inner, 0, 180, 0); turn(card(inner, 10, 35, 130, 110), 0, 180, 0, 20, {backfaceVisible: false}); turn(card(inner, 160, 35, 130, 110, 1), 0, 0, 0, 20, {backfaceVisible: false}); }],
  ['side back', (c) => { scene3d(c, 200); turn(card(c, 250, 75, 100, 110), 0, 75, 0, 0, {backfaceVisible: false}); turn(card(c, 10, 75, 100, 110, 1), 0, 75, 0, 0, {backfaceVisible: false}); }],
  ['depth order', (c) => { scene3d(c, 600); turn(card(c, 40, 40, 160, 110), 0, 0, 0, 100); turn(card(c, 100, 75, 160, 110, 1), 0, 0, 0, 0); turn(card(c, 160, 110, 160, 110, 2), 0, 0, 0, -100); }],
  ['same depth', (c) => { scene3d(c, 600); turn(card(c, 40, 40, 160, 110), 0, 0, 0, 0); turn(card(c, 100, 75, 160, 110, 1), 0, 0, 0, 0); card(c, 160, 110, 160, 110, 2); }],
  ['behind', (c) => { scene3d(c, 120); turn(card(c, 30, 75, 140, 100), 0, 30, 0, 150); turn(card(c, 200, 75, 140, 100, 1), 0, 0, 0, 119); }],
  ['through', (c) => { scene3d(c, 150); turn(card(c, 20, 75, 320, 110), 0, 85, 0); }],
  ['perspective 0', (c) => { scene3d(c, 0); turn(card(c), 0, 40, 0); }],
  ['lifted', (c) => { scene3d(c, 600); turn(card(c, 20, 75, 150, 110), 0, 40, 0, 80); turn(card(c, 190, 75, 150, 110, 1), 50, 0, 20, 80); }],
  ['lifted cross', (c) => { scene3d(c, 600); turn(card(c), 0, 45, 0, 120); turn(card(c, 100, 75, 160, 110, 1), 0, -45, 0, 120); turn(card(c, 100, 75, 160, 110, 2), 60, 0, 0, 120); }],
  ['scene clip round', (c) => { scene3d(c, 500); c.clipsContent = true; c.cornerRadius = 40; turn(card(c, 200, 130, 200, 160), 20, -40, 0, 90); }],
  ['scene faded', (c) => { scene3d(c, 600); c.opacity = 0.5; c.effects = [{type: 'DROP_SHADOW', color: {r: 0, g: 0, b: 0, a: 0.5}, offset: {x: 0, y: 8}, radius: 12, spread: 0, visible: true, blendMode: 'NORMAL'}]; turn(card(c, 20, 75, 150, 110), 0, 40, 0, 80); turn(card(c, 120, 100, 150, 110, 1), 0, 0, 0, 40); }],
  ['leaf back', (c) => { scene3d(c, 600); const t = figma.createText(); t.fontSize = 28; t.characters = 'Back'; t.fills = solid(0.1, 0.1, 0.12); put(c, t, 40, 60); turn(t, 0, 180, 0, 30, {backfaceVisible: false}); const u = figma.createText(); u.fontSize = 28; u.characters = 'Seen'; u.fills = solid(0.1, 0.1, 0.12); put(c, u, 200, 60); turn(u, 0, 180, 0, 30); turn(rect(c, 40, 150, 100, 70, solid(0.9, 0.2, 0.3)), 180, 0, 0, 30, {backfaceVisible: false}); turn(rect(c, 200, 150, 100, 70, solid(0.2, 0.6, 0.9)), 0, 0, 180, 30, {backfaceVisible: false}); }],
  ['between', (c) => { scene3d(c, 600); rect(c, 30, 30, 200, 120, solid(0.9, 0.2, 0.3)); turn(card(c, 80, 60, 160, 110), 0, 0, 0, 0); rect(c, 140, 100, 180, 120, solid(0.2, 0.6, 0.9)); turn(card(c, 190, 140, 150, 100, 1), 0, 20, 0, 40); rect(c, 300, 200, 50, 50, solid(0.1, 0.1, 0.1)); }],
  ['deep', (c) => { scene3d(c, 600); const a = figma.createFrame(); a.resize(260, 200); a.fills = solid(0.9, 0.9, 0.95); a.clipsContent = false; put(c, a, 50, 30); scene3d(a, 600, true); turn(a, 0, 25, 0, 40); const b = figma.createFrame(); b.resize(180, 140); b.fills = solid(0.8, 0.85, 0.95); b.clipsContent = false; put(a, b, 40, 30); scene3d(b, 600, true); turn(b, 25, 0, 0, 40); turn(card(b, 20, 20, 140, 100), 0, -30, 0, 40); }],
  ['flat scene clip', (c) => { scene3d(c, 500, false); c.clipsContent = true; turn(card(c, 220, 120, 200, 160), 0, -50, 0, 60); }],
  ['inner clip', (c) => { scene3d(c, 600); const a = figma.createFrame(); a.resize(240, 180); a.fills = solid(0.9, 0.9, 0.95); a.clipsContent = true; a.cornerRadius = 24; put(c, a, 60, 40); turn(a, 0, 35, 0, 60); card(a, 120, 90, 160, 110); const g = figma.createEllipse(); g.resize(80, 80); g.fills = solid(0.9, 0.2, 0.3); put(a, g, -30, -30); }],
  ['tie', (c) => { scene3d(c, 600); turn(card(c, 40, 40, 160, 110), 0, 0, 0, 50); turn(card(c, 100, 75, 160, 110, 1), 0, 0, 0, 50); turn(card(c, 160, 110, 160, 110, 2), 0, 0, 10, 50); }],
  ['fold', (c) => { const outer = (x, seen) => { const f = figma.createFrame(); f.resize(150, 180); f.fills = solid(0.9, 0.9, 0.95); f.clipsContent = false; put(c, f, x, 40); turn(f, 0, 70, 0, 0, {backfaceVisible: seen}); turn(card(f, 10, 35, 130, 110), 0, 70, 0, 0, {backfaceVisible: false}); }; outer(20, false); outer(190, true); }],
  ['pass through', (c) => { scene3d(c, 600); c.fills = solid(0.95, 0.8, 0.3); const a = card(c, 100, 75, 160, 110, 1); a.clipsContent = false; const e = figma.createEllipse(); e.resize(90, 90); e.fills = solid(0.2, 0.6, 0.9); e.blendMode = 'MULTIPLY'; put(a, e, -45, -45); turn(a, 0, 30, 0, 60); }],
  ['pass through flat', (c) => { c.fills = solid(0.95, 0.8, 0.3); const a = card(c, 100, 75, 160, 110, 1); a.clipsContent = false; const e = figma.createEllipse(); e.resize(90, 90); e.fills = solid(0.2, 0.6, 0.9); e.blendMode = 'MULTIPLY'; put(a, e, -45, -45); turn(a, 0, 30, 0, 60); }],
  ['blend out scene', (c) => { c.fills = solid(0.95, 0.8, 0.3); const s = figma.createFrame(); s.resize(300, 200); s.fills = []; s.clipsContent = false; put(c, s, 30, 30); scene3d(s, 600); const a = turn(card(s, 70, 45, 160, 110, 1), 0, 30, 0, 40); a.blendMode = 'MULTIPLY'; }],
  ['blend out alone', (c) => { c.fills = solid(0.95, 0.8, 0.3); const a = turn(card(c, 100, 75, 160, 110, 1), 0, 30, 0, 40); a.blendMode = 'MULTIPLY'; }],
  ['blend out flat scene', (c) => { c.fills = solid(0.95, 0.8, 0.3); const s = figma.createFrame(); s.resize(300, 200); s.fills = []; s.clipsContent = false; put(c, s, 30, 30); scene3d(s, 600, false); const a = turn(card(s, 70, 45, 160, 110, 1), 0, 30, 0, 40); a.blendMode = 'MULTIPLY'; }],
];
const errors = [];
for (const [name, make] of cases) { const c = cell(name); try { make(c); } catch (e) { errors.push([name, String(e.message || e).slice(0, 200)]); } }
figma.currentPage.selection = [];
return {cells: count, at, errors};
"""

def shot(name, wait=2.5):
    p.eval("figma.currentPage.selection = []; return 1")
    time.sleep(wait); r.quiet(400, timeout=8000); time.sleep(0.5)
    t, img = r.c.grab()
    X0, Y0 = r.px(cx, cy); X1, Y1 = r.px(cx + cw, cy + ch)
    cv2.imwrite(f"{out}/{name}.png", img[Y0:Y1, X0:X1])

try:
    made = p.eval(SETUP % json.dumps([CW, CH, GAP, COLS])); print(made)
    time.sleep(2.0)
    rows = -(-made["cells"] // COLS)
    # Each cell at 2x, then rows of them at 1x and all of them small
    for i in (only if only is not None else range(len(made["at"]))):
        x, y, far = made["at"][i]
        p.eval(f"figma.viewport.center = {{x: {x}, y: {y}}}; figma.viewport.zoom = 2; return 1")
        shot(f"cell{i:02d}_2x")
        if far:
            p.eval(f"figma.viewport.zoom = 0.1; return 1")
            shot(f"cell{i:02d}_0.1x")
    if only is None:
        width = COLS * (CW + GAP)
        for row in range(0, rows, 2):
            p.eval(f"figma.viewport.center = {{x: {width / 2 - GAP / 2}, y: {row * (CH + GAP) + CH + GAP / 2}}}; figma.viewport.zoom = 1; return 1")
            shot(f"rows{row:02d}_1x")
        p.eval(f"figma.viewport.center = {{x: {width / 2 - GAP / 2}, y: {rows * (CH + GAP) / 2}}}; figma.viewport.zoom = 0.4; return 1")
        shot("all_0.4x")
finally:
    if os.environ.get("FEEL_KEEP"):
        print("left the page as it is")
    else:
        try:
            if p.eval("return figma.currentPage.name") == "__feel": p.eval(scene.LIGHT_DONE)
        except Exception as e: print("teardown", e)
    r.c.stop()
print("saved", out)
