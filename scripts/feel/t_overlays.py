# python t_overlays.py <label> [name...]: everything Figma draws over its
# canvas that can be brought up with the mouse and keys, one shot of each
# state, or only of those named, saved to look_<label>/ to set beside another
# renderer's (see look_diff.py). Run with each renderer (restart.ps1 and
# restart.ps1 -Figma), as Figma changes how it sends these without notice
# Works on a page of its own, __feel, which it removes
import time, json, sys, os, cv2
import base, ui
label, only = sys.argv[1], sys.argv[2:]
r = base.Rig(); p = r.p
out = f"look_{label}"
os.makedirs(out, exist_ok=True)
cx, cy, cw, ch = r.canvas
# Right of the stats panel and above the toolbar
X0, Y0 = r.px(cx + min(340, cw * 0.25), cy + 8); X1, Y1 = r.px(cx + cw - 12, cy + ch - 90)
CTRL, SHIFT, ALT = 2, 8, 1

SCENE = r"""
await figma.loadAllPagesAsync?.();
let pg = figma.root.children.find((c) => c.name === '__feel');
if (!pg) { pg = figma.createPage(); pg.name = '__feel'; }
await figma.setCurrentPageAsync(pg);
for (const c of [...pg.children]) c.remove();
pg.backgrounds = [{type: 'SOLID', color: {r: 0.9, g: 0.9, b: 0.9}}];
const gray = (v) => [{type: 'SOLID', color: {r: v, g: v, b: v}}];
const at = (n, x, y, w, h, name) => { n.x = x; n.y = y; if (w) n.resize(w, h); n.name = name; return n; };
const rect = at(figma.createRectangle(), 0, 0, 160, 120, 'rect'); rect.fills = gray(0.8);
const grad = at(figma.createRectangle(), 220, 0, 160, 120, 'grad');
grad.fills = [{type: 'GRADIENT_LINEAR', gradientTransform: [[1, 0, 0], [0, 1, 0]], gradientStops: [{position: 0, color: {r: 1, g: 0, b: 0, a: 1}}, {position: 0.5, color: {r: 0, g: 1, b: 0, a: 1}}, {position: 1, color: {r: 0, g: 0, b: 1, a: 1}}]}];
const arc = at(figma.createEllipse(), 440, 0, 120, 120, 'arc'); arc.arcData = {startingAngle: 0, endingAngle: 4, innerRadius: 0.4}; arc.fills = gray(0.7);
const star = at(figma.createStar(), 620, 0, 120, 120, 'star'); star.fills = gray(0.7);
const vec = figma.createVector(); vec.strokes = gray(0);
await vec.setVectorNetworkAsync({vertices: [{x: 0, y: 0}, {x: 100, y: 0}, {x: 100, y: 100}, {x: 0, y: 100}, {x: 150, y: 50}], segments: [{start: 0, end: 1, tangentStart: {x: 30, y: -40}, tangentEnd: {x: -30, y: -40}}, {start: 1, end: 2}, {start: 2, end: 3, tangentStart: {x: -20, y: 40}, tangentEnd: {x: 20, y: 40}}, {start: 3, end: 0}, {start: 1, end: 4, tangentStart: {x: 30, y: 0}, tangentEnd: {x: 0, y: -30}}], regions: [{windingRule: 'NONZERO', loops: [[0, 1, 2, 3]]}]});
vec.name = 'vec'; vec.x = 800; vec.y = 0;
await figma.loadFontAsync({family: 'Inter', style: 'Regular'});
const text = figma.createText(); text.characters = 'Overlay text hre\nsecnod line'; text.fontSize = 24; text.name = 'text'; text.x = 0; text.y = 200;
const row = at(figma.createFrame(), 240, 200, 240, 160, 'Row'); row.layoutMode = 'HORIZONTAL'; row.itemSpacing = 16; row.paddingLeft = row.paddingTop = row.paddingRight = row.paddingBottom = 12;
for (let i = 0; i < 3; i++) { const c = figma.createRectangle(); c.resize(50, 60); c.fills = gray(0.4 + i * 0.15); c.name = 'cell' + i; row.appendChild(c); }
const grid = at(figma.createFrame(), 560, 200, 240, 160, 'Grid'); grid.layoutMode = 'GRID'; grid.gridRowCount = 2; grid.gridColumnCount = 3; grid.gridRowGap = 8; grid.gridColumnGap = 8;
for (let i = 0; i < 2; i++) { const c = figma.createRectangle(); c.resize(50, 50); c.fills = gray(0.5 + i * 0.2); c.name = 'item' + i; grid.appendChild(c); }
const guides = at(figma.createFrame(), 880, 200, 200, 160, 'Guides');
guides.layoutGrids = [{pattern: 'COLUMNS', alignment: 'STRETCH', gutterSize: 10, count: 5, offset: 10, visible: true, color: {r: 1, g: 0, b: 0, a: 0.1}}, {pattern: 'GRID', sectionSize: 20, visible: true, color: {r: 0, g: 0, b: 1, a: 0.1}}];
guides.guides = [{axis: 'X', offset: 50}, {axis: 'Y', offset: 70}];
const a = at(figma.createComponent(), 0, 440, 120, 60, 'State=A'), b = at(figma.createComponent(), 0, 520, 120, 60, 'State=B'); a.fills = b.fills = gray(0.85);
const set = figma.combineAsVariants([a, b], pg); set.name = 'Set'; set.x = 0; set.y = 440;
const copy = a.createInstance(); copy.name = 'copy'; copy.x = 200; copy.y = 440;
const section = figma.createSection(); section.name = 'A section'; section.resizeWithoutConstraints(260, 160); section.x = 400; section.y = 440;
const turned = at(figma.createRectangle(), 760, 470, 140, 90, 'turned'); turned.rotation = 27; turned.cornerRadius = 12; turned.fills = gray(0.6);
for (let i = 0; i < 3; i++) { const c = at(figma.createRectangle(), 960 + i * 60, 460, 40, 40, 'even' + i); c.fills = gray(0.5); }
const bytes = figma.base64Decode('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');
const image = at(figma.createRectangle(), 960, 540, 140, 80, 'image'); image.fills = [{type: 'IMAGE', imageHash: figma.createImage(bytes).hash, scaleMode: 'CROP', imageTransform: [[0.5, 0, 0.25], [0, 0.5, 0.25]]}];
const mask = at(figma.createEllipse(), 0, 620, 80, 80, 'mask'); const under = at(figma.createRectangle(), 20, 640, 120, 50, 'under'); under.fills = gray(0.5); mask.isMask = true; figma.group([mask, under], pg).name = 'masked';
// Off the right of what's in view, for layout guides of every kind
const red = {r: 1, g: 0, b: 0, a: 0.2}, blue = {r: 0, g: 0, b: 1, a: 0.2};
const more = (x, y, w, h, name, guides) => { const f = at(figma.createFrame(), x, y, w, h, name); f.layoutGrids = guides.map((g) => ({visible: true, color: red, ...g})); return f; };
more(1400, 200, 390, 160, 'Stretch', [{pattern: 'COLUMNS', alignment: 'STRETCH', gutterSize: 16, count: 4, offset: 16}]);
more(1820, 200, 200, 160, 'Rows', [{pattern: 'ROWS', alignment: 'STRETCH', gutterSize: 7, count: 3, offset: 5}]);
more(1400, 400, 200, 160, 'Center', [{pattern: 'COLUMNS', alignment: 'CENTER', gutterSize: 10, count: 3, sectionSize: 40}]);
more(1640, 400, 200, 160, 'Ends', [{pattern: 'COLUMNS', alignment: 'MIN', gutterSize: 8, count: 3, sectionSize: 30, offset: 12}, {pattern: 'ROWS', alignment: 'MAX', gutterSize: 4, count: 2, sectionSize: 20, offset: 6, color: blue}]);
more(1880, 420, 200, 160, 'Turned', [{pattern: 'GRID', sectionSize: 10, color: blue}, {pattern: 'COLUMNS', alignment: 'MIN', gutterSize: 10, count: Infinity, sectionSize: 30, offset: 0}]).rotation = 15;
more(1400, 600, 123.4, 100, 'Fraction', [{pattern: 'GRID', sectionSize: 8.5, color: blue}]);
const outer = more(1560, 600, 160, 100, 'Outer', []); const inner = more(0, 0, 100, 100, 'Inner', [{pattern: 'GRID', sectionSize: 25}]); outer.appendChild(inner); inner.x = 100; inner.y = 20;
await row.setReactionsAsync([{trigger: {type: 'ON_CLICK'}, actions: [{type: 'NODE', destinationId: guides.id, navigation: 'NAVIGATE', transition: null, preserveScrollPosition: false}]}]);
// And far off it, what's seldom there
const FAR = 30000;
const far = (n, x, y, w, h, name) => at(n, FAR + x, y, w, h, name);
const ready = far(figma.createFrame(), 0, 0, 200, 120, 'Ready'), done = far(figma.createFrame(), 260, 0, 200, 120, 'Done');
const readySection = figma.createSection(), doneSection = figma.createSection();
for (const [i, s] of [readySection, doneSection].entries()) { s.name = ['Section to do', 'Section done'][i]; s.resizeWithoutConstraints(220, 120); s.x = FAR + i * 300; s.y = 200; }
for (const [n, type] of [[ready, 'READY_FOR_DEV'], [done, 'COMPLETED'], [readySection, 'READY_FOR_DEV'], [doneSection, 'COMPLETED']]) try { n.devStatus = {type}; } catch {}
const locked = far(figma.createRectangle(), 540, 0, 120, 120, 'locked'); locked.fills = gray(0.7); locked.locked = true;
const stops = [{position: 0, color: {r: 1, g: 0.6, b: 0, a: 1}}, {position: 1, color: {r: 0, g: 0.3, b: 0.8, a: 1}}];
['RADIAL', 'ANGULAR', 'DIAMOND'].forEach((type, i) => { const n = far(figma.createRectangle(), i * 220, 400, 160, 120, type.toLowerCase()); n.fills = [{type: `GRADIENT_${type}`, gradientTransform: [[1, 0, 0], [0, 1, 0]], gradientStops: stops}]; });
const wrap = far(figma.createFrame(), 720, 0, 240, 200, 'Wrap'); wrap.layoutMode = 'HORIZONTAL'; wrap.layoutWrap = 'WRAP'; wrap.itemSpacing = 12; wrap.counterAxisSpacing = 14; wrap.resize(240, 200); wrap.paddingLeft = wrap.paddingTop = 10;
for (let i = 0; i < 5; i++) { const c = figma.createRectangle(); c.resize(60, 50); c.fills = gray(0.4 + i * 0.1); c.name = 'wrapped' + i; wrap.appendChild(c); }
const guided = far(figma.createFrame(), 720, 260, 210, 100, 'Guided'); guided.layoutGrids = [{pattern: 'COLUMNS', alignment: 'MIN', gutterSize: 10, count: Infinity, sectionSize: 30, offset: 5, visible: true, color: {r: 1, g: 0, b: 0, a: 0.2}}, {pattern: 'ROWS', alignment: 'CENTER', gutterSize: 6, count: Infinity, sectionSize: 20, visible: true, color: {r: 0, g: 0, b: 1, a: 0.2}}];
const tall = far(figma.createFrame(), 720, 400, 210, 100, 'Tall'); tall.layoutGrids = [{pattern: 'ROWS', alignment: 'MAX', gutterSize: 10, count: Infinity, sectionSize: 30, offset: 5, visible: true, color: {r: 1, g: 0, b: 0, a: 0.2}}];
const other = far(figma.createFrame(), 0, 700, 120, 80, 'Other');
const to = (navigation) => ({type: 'NODE', destinationId: other.id, navigation, transition: null, preserveScrollPosition: false});
for (const [i, [trigger, action]] of [['ON_CLICK', {type: 'BACK'}], ['ON_CLICK', {type: 'CLOSE'}], ['ON_CLICK', {type: 'URL', url: 'https://example.com'}], ['ON_CLICK', to('OVERLAY')], ['ON_HOVER', to('NAVIGATE')], ['ON_PRESS', to('SWAP')]].entries()) {
  const n = far(figma.createFrame(), 180 + i * 140, 700, 100, 80, 'kind' + i); n.fills = gray(1);
  const part = at(figma.createFrame(), 20, 20, 50, 30, 'part' + i); part.fills = gray(0.8); n.appendChild(part); part.x = part.y = 20;
  await part.setReactionsAsync([{trigger: {type: trigger}, actions: [action]}]);
}
pg.guides = [{axis: 'X', offset: FAR - 4950}, {axis: 'Y', offset: -5950}];
figma.viewport.center = {x: 430, y: 330}; figma.viewport.zoom = 1; figma.currentPage.selection = [];
return 1
"""

def W(x, y):
    # A point of the canvas in CSS px
    v = p.eval("const v = window._fullscreen_.getViewportInfo(); return [v.x + v.width / 2, v.offsetX, v.zoomScale, v.y + v.height / 2, v.offsetY]")
    return v[0] + (x - v[1]) * v[2], v[3] + (y - v[4]) * v[2]
def move(x, y, mods=0):
    for d in (9, 0): p.mouse("mouseMoved", *W(x + d, y + d), mods=mods, wait=True); time.sleep(0.05)
def click(x, y, n=1, mods=0):
    move(x, y, mods)
    for k in range(1, n + 1):
        p.mouse("mousePressed", *W(x, y), "left", 1, k, mods); p.mouse("mouseReleased", *W(x, y), "left", 0, k, mods, wait=True)
    time.sleep(0.3)
def press(a, b, steps=12, mods=0):
    # A drag left held
    a, b = W(*a), W(*b)
    p.mouse("mouseMoved", *a, mods=mods); p.mouse("mousePressed", *a, "left", 1, 1, mods)
    for i in range(1, steps + 1): p.mouse("mouseMoved", a[0] + (b[0] - a[0]) * i / steps, a[1] + (b[1] - a[1]) * i / steps, "left", 1, mods=mods, wait=True); time.sleep(0.02)
    return b
def release(at): p.mouse("mouseReleased", *at, "left", 0, 1, wait=True); time.sleep(0.2)
def key(k, mods=0):
    vk = {"Enter": 13, "Escape": 27}.get(k) or ord(k.upper())
    p.key(k, k if len(k) > 1 else "Key" + k.upper(), vk, mods, k if len(k) == 1 and not mods else None); time.sleep(0.3)
def select(*names): p.eval("const s = %s; figma.currentPage.selection = figma.currentPage.findAll((c) => s.includes(c.name)); return 1" % json.dumps(names)); time.sleep(0.2)
def view(x, y, zoom): p.eval(f"figma.viewport.center = {{x: {x}, y: {y}}}; figma.viewport.zoom = {zoom}; return 1"); time.sleep(0.3)
def edit(name): select(name); key("Enter")
def far(x=430, y=330, zoom=1): view(30000 + x, y, zoom)
def swatch(name, kind):
    far(); select(name); time.sleep(0.5); b = ui.find(p, kind + " gradient")[0]
    ui.click(p, b[1] + 12, b[2] + b[4] / 2); time.sleep(0.8); move(30430, 600)

held = []
def dragged(a, b, mods=0): held.append(press(a, b, mods=mods))

STATES = {
    "rest": lambda: move(430, 400),
    "hover": lambda: move(80, 60),
    "hover_vector": lambda: move(850, 50),
    "hover_text": lambda: move(60, 215),
    "hover_turned": lambda: move(820, 490),
    "hover_component": lambda: move(60, 470),
    "hover_section": lambda: move(520, 520),
    "select": lambda: (select("rect"), move(80, 60)),
    "select_turned": lambda: (select("turned"), move(430, 400)),
    "select_vector": lambda: (select("vec"), move(430, 400)),
    "select_text": lambda: (select("text"), move(430, 400)),
    "select_arc": lambda: (select("arc"), move(500, 30)),
    "select_star": lambda: (select("star"), move(680, 60)),
    "select_component": lambda: (select("Set"), move(430, 400)),
    "select_instance": lambda: (select("copy"), move(250, 470)),
    "select_section": lambda: (select("A section"), move(430, 400)),
    "select_guides": lambda: (select("Guides"), move(430, 400)),
    "select_mask": lambda: (select("mask"), move(430, 400)),
    "select_many": lambda: (select("rect", "grad", "arc", "vec", "turned", "text"), move(430, 400)),
    "select_even": lambda: (select("even0", "even1", "even2"), move(1030, 480)),
    "gradient": lambda: (select("grad"), move(430, 400)),
    "gradient_edit": lambda: (select("grad"), time.sleep(0.5), ui.click(p, *(lambda b: (b[1] + 12, b[2] + b[4] / 2))(ui.find(p, "Linear gradient")[0])), time.sleep(0.8), move(430, 400)),
    "measure": lambda: (select("rect"), move(300, 60, ALT)),
    "row": lambda: (select("Row"), move(430, 400)),
    "row_gap": lambda: (select("Row"), move(310, 240)),
    "row_gap_2x": lambda: (view(330, 280, 2), select("Row"), move(310, 240)),
    "row_padding": lambda: (select("Row"), move(246, 260)),
    "row_child": lambda: (select("cell1"), move(340, 240)),
    "grid": lambda: (select("Grid"), move(430, 400)),
    "grid_hover": lambda: (select("Grid"), move(680, 240)),
    "grid_child": lambda: (select("item0"), move(430, 400)),
    "grid_drag": lambda: (select("item0"), dragged((585, 225), (760, 320))),
    "grid_drag_in": lambda: (select("even0"), dragged((980, 480), (760, 320))),
    "grid_drag_onto": lambda: (select("item0"), dragged((585, 225), (670, 225))),
    "grid_drag_two": lambda: (select("item0", "item1"), dragged((585, 225), (600, 320))),
    "grid_drag_two_in": lambda: (select("even0", "even1"), dragged((980, 480), (760, 320))),
    "row_gap_drag": lambda: (select("Row"), dragged((310, 280), (325, 280))),
    "row_padding_drag": lambda: (select("Row"), dragged((246, 280), (256, 280))),
    "radius_drag": lambda: (select("rect"), dragged((12, 12), (40, 40))),
    "rotate_drag": lambda: (select("rect"), dragged((168, 128), (150, 150))),
    "arc_drag": lambda: (select("arc"), move(500, 30), dragged((547, 60), (500, 100))),
    "measure_child": lambda: (select("cell1"), move(255, 330, ALT)),
    "measure_tool": lambda: (key("M", SHIFT), move(80, 2)),
    "slice_tool": lambda: (key("s"), dragged((500, 390), (620, 430))),
    "row_drag": lambda: (select("cell0"), dragged((275, 240), (420, 250))),
    "drag": lambda: (select("rect"), dragged((80, 60), (90, 70))),
    "resize": lambda: (select("rect"), dragged((160, 120), (190, 140))),
    "marquee": lambda: dragged((-40, -40), (500, 130)),
    "vector_edit": lambda: (edit("vec"), move(1000, 150)),
    "vector_edit_hover": lambda: (edit("vec"), move(850, -30)),
    "vector_edit_vertex": lambda: (edit("vec"), click(900, 0), move(1000, 150)),
    "vector_edit_all": lambda: (edit("vec"), key("a", CTRL), move(1000, 150)),
    "vector_edit_drag": lambda: (edit("vec"), dragged((900, 100), (930, 130))),
    "vector_edit_many": lambda: (select("vec", "star"), key("Enter"), move(1000, 150)),
    "text_edit": lambda: (edit("text"), move(430, 400)),
    "crop": lambda: (click(1030, 580, 2), move(430, 400)),
    "vector_bucket": lambda: (edit("vec"), key("b"), move(850, 50)),
    "vector_builder": lambda: (edit("vec"), key("m"), move(850, 50)),
    "vector_lasso": lambda: (edit("vec"), key("q"), dragged((790, -20), (880, 60))),
    "pencil": lambda: (key("p", SHIFT), dragged((500, 390), (620, 430))),
    "line_tool": lambda: (key("l"), dragged((500, 390), (620, 430))),
    "pen": lambda: (key("p"), click(500, 400), move(560, 420)),
    "pen_curve": lambda: (key("p"), click(500, 400), dragged((600, 420), (640, 390))),
    "frame_tool": lambda: (key("f"), move(540, 400)),
    "rect_tool_drag": lambda: (key("r"), dragged((500, 390), (620, 430))),
    "section_tool": lambda: (key("s", SHIFT), move(540, 400)),
    "scale_tool": lambda: (select("rect"), key("k"), move(80, 60)),
    "prototype": lambda: (select("Row"), key("e", SHIFT), move(430, 400)),
    "noodle": lambda: (key("e", SHIFT), click(250, 350), move(430, 400)),
    "outlines": lambda: (key("O", CTRL | SHIFT), move(430, 400)),
    "pixel_preview": lambda: (view(60, 220, 4), key("P", CTRL | SHIFT), move(60, 330)),
    "layout_guides": lambda: (key("g", SHIFT), move(430, 400)),
    "layout_guides_2x": lambda: (view(960, 270, 2.5), key("g", SHIFT), move(960, 330)),
    "layout_guides_far": lambda: (view(960, 270, 0.2), key("g", SHIFT), move(960, 330)),
    "layout_guides_more": lambda: (view(1740, 430, 1), key("g", SHIFT), move(1740, 720)),
    "layout_guides_small": lambda: (view(1740, 430, 0.37), key("g", SHIFT), move(1740, 900)),
    "layout_guides_big": lambda: (view(1560, 350, 3.3), key("g", SHIFT), move(1610, 380)),
    "layout_guides_tiny": lambda: (view(1740, 430, 0.1), key("g", SHIFT), move(1740, 1900)),
    "rulers": lambda: (select("rect"), key("r", SHIFT), move(430, 400)),
    "status": lambda: (far(), move(30430, 600)),
    "status_hover": lambda: (far(), move(30100, 260)),
    "status_select": lambda: (far(), select("Ready", "Section done"), move(30430, 600)),
    "locked_select": lambda: (far(), select("locked"), move(30430, 600)),
    "gradient_radial": lambda: swatch("radial", "Radial"),
    "gradient_angular": lambda: swatch("angular", "Angular"),
    "gradient_diamond": lambda: swatch("diamond", "Diamond"),
    "wrap": lambda: (far(), select("Wrap"), move(30796, 60)),
    "wrap_drag": lambda: (far(), select("wrapped4"), dragged((30830, 100), (30930, 45))),
    "guides_auto": lambda: (far(), key("g", SHIFT), move(30430, 600)),
    "prototype_kinds": lambda: (far(430, 600), key("e", SHIFT), select(*[f"part{i}" for i in range(6)]), move(30430, 900)),
    "prototype_all": lambda: (far(430, 600), key("e", SHIFT), move(30430, 900)),
    "prototype_overlay": lambda: (far(250, 600), key("e", SHIFT), select(*[f"part{i}" for i in range(6)]), move(30430, 900)),
    "page_guides": lambda: (view(25080, -5900, 1), key("r", SHIFT), move(25200, -5800)),
    "page_guide_hover": lambda: (view(25080, -5900, 1), key("r", SHIFT), move(25050, -5800)),
    "text_edit_small": lambda: (p.eval("figma.currentPage.findOne((c) => c.name === 'text').fontSize = 10; return 1"), edit("text"), move(430, 400)),
    "text_edit_big": lambda: (p.eval("figma.currentPage.findOne((c) => c.name === 'text').fontSize = 64; return 1"), edit("text"), move(430, 400)),
    "text_edit_2x": lambda: (view(100, 230, 2.5), edit("text"), move(200, 330)),
    "text_select_all": lambda: (edit("text"), key("a", CTRL), move(430, 400)),
    "even_drag": lambda: (select("even0", "even1", "even2"), dragged((980, 480), (1040, 482))),
    "even_gap_drag": lambda: (select("even0", "even1", "even2"), move(1010, 480), dragged((1010, 480), (1025, 480))),
    "snap_drag": lambda: (select("rect"), dragged((80, 60), (81, 190))),
    "section_child_drag": lambda: (select("even0"), dragged((980, 480), (530, 530))),
    "line_select": lambda: (key("l"), dragged((500, 390), (620, 430)), release(held.pop()), move(430, 420)),
    "zoomed_in": lambda: (view(0, 0, 12), select("rect"), move(20, 20)),
    "zoomed_out": lambda: (view(430, 330, 0.3), select("rect", "Row"), move(430, 400)),
}
def undo_state(name):
    if held: release(held.pop())
    if name in ("prototype", "noodle", "prototype_kinds", "prototype_all", "prototype_overlay"): key("e", SHIFT)
    if name == "outlines": key("O", CTRL | SHIFT)
    if name == "pixel_preview": key("P", CTRL | SHIFT); view(430, 330, 1)
    if name.startswith("layout_guides") or name == "guides_auto": key("g", SHIFT)
    if name in ("rulers", "page_guides", "page_guide_hover"): key("r", SHIFT)
    for _ in range(3): key("Escape")
    key("v"); p.eval("figma.currentPage.selection = []; return 1")

was = p.eval("const left = figma.currentPage.name === '__feel'; return [left ? figma.root.children.find((c) => c.name !== '__feel').id : figma.currentPage.id, figma.viewport.center, figma.viewport.zoom]")
failed = []
try:
    p.eval(SCENE); time.sleep(2)
    for name, bring in STATES.items():
        if only and name not in only: continue
        try:
            bring(); time.sleep(0.5)
            # Figma shows the selection again once a drag's held still a while
            if not held: r.quiet(250, timeout=2500)
            t, img = r.c.grab(); cv2.imwrite(f"{out}/{name}.png", img[Y0:Y1, X0:X1])
        except Exception as e: failed.append((name, str(e)[:200]))
        undo_state(name)
        # Back as it was, whatever the drag or the tool made
        if name.endswith(("drag", "tool", "pen", "curve", "resize", "in", "crop")) or name.startswith(("pen", "line", "zoomed", "vector", "status", "locked", "wrap", "guides", "prototype_", "page_", "gradient_")) or name.endswith(("2x", "far", "onto", "two", "more", "small", "big", "tiny")): p.eval(SCENE); time.sleep(0.6)
finally:
    p.eval("""const [id, c, z] = %s; const pg = figma.root.children.find((c) => c.name === '__feel');
await figma.setCurrentPageAsync(await figma.getNodeByIdAsync(id)); pg?.remove(); figma.viewport.center = c; figma.viewport.zoom = z; figma.currentPage.selection = []; return 1""" % json.dumps(was))
    r.c.stop()
print("saved", out, "failed", failed)
