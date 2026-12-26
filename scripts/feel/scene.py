# Temporary test content, deleted afterwards: a page of its own for light
# edits, and a node over the file's own content for heavy ones
import json

LIGHT = r"""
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
const f = figma.createFrame();
f.name = 'frame'; f.x = 0; f.y = 0; f.resize(1400, 900);
f.fills = [{type: 'SOLID', color: {r: 0.93, g: 0.93, b: 0.95}}];
const add = (n, x, y, name) => { f.appendChild(n); n.x = x; n.y = y; n.name = name; return n; };
const a = add(figma.createRectangle(), 120, 120, 'track'); a.resize(160, 120);
a.fills = [{type: 'SOLID', color: {r: 0, g: 1, b: 0.5}}];
const b = add(figma.createRectangle(), 120, 420, 'paint'); b.resize(240, 160);
b.fills = [{type: 'SOLID', color: {r: 0.2, g: 0.3, b: 0.9}}];
await figma.loadFontAsync({family: 'Inter', style: 'Regular'});
const t = add(figma.createText(), 520, 120, 'text'); t.fontSize = 48; t.characters = 'Type';
t.fills = [{type: 'SOLID', color: {r: 0.1, g: 0.1, b: 0.1}}];
const s = add(figma.createRectangle(), 520, 420, 'slot'); s.resize(320, 220);
s.fills = [{type: 'SOLID', color: {r: 0.8, g: 0.8, b: 0.8}}];
window.__feel = {frame: f, track: a, paint: b, text: t, slot: s};
figma.viewport.center = {x: 350, y: 450}; figma.viewport.zoom = 1;
figma.currentPage.selection = [];
return 1
"""

LIGHT_DONE = r"""
const was = window.__feelWas && await figma.getNodeByIdAsync(window.__feelWas);
await figma.setCurrentPageAsync(was && was.name !== '__feel' ? was : figma.root.children.find(p => p.name !== '__feel'));
for (const p of figma.root.children) if (p.name === '__feel') p.remove();
if (window.__feelView) { figma.viewport.center = window.__feelView.center; figma.viewport.zoom = window.__feelView.zoom; }
delete window.__feel;
return 1
"""

# A rect over what's in view of the file's own page, top-level
HEAVY = r"""
for (const n of figma.currentPage.findChildren(n => n.name === '__feel')) n.remove();
const r = figma.createRectangle(); r.name = '__feel';
const c = figma.viewport.center;
r.resize(160, 120); r.x = Math.round(c.x - 80); r.y = Math.round(c.y - 60);
r.fills = [{type: 'SOLID', color: {r: 0, g: 1, b: 0.5}}];
figma.currentPage.selection = [];
window.__feel = {track: r};
return 1
"""

HEAVY_DONE = r"""
for (const n of figma.currentPage.findChildren(n => n.name === '__feel')) n.remove();
delete window.__feel;
return 1
"""

def node_css(r, name):
    # CSS box of test node `name` in the tab
    return r.p.eval(f"""
const n = window.__feel['{name}'];
const vb = figma.viewport.bounds, z = figma.viewport.zoom, c = {json.dumps(r.canvas)};
const t = n.absoluteTransform;
return [c[0] + (t[0][2] - vb.x) * z, c[1] + (t[1][2] - vb.y) * z, n.width * z, n.height * z]""")

# A PNG made in the page, different each time: as a File
MAKE_PNG = r"""
const k = %d;
const cv = new OffscreenCanvas(%d, %d); const g = cv.getContext('2d');
for (let y = 0; y < cv.height; y += 40) for (let x = 0; x < cv.width; x += 40) {
  g.fillStyle = `hsl(${(x * 3 + y * 5 + k * 37) %% 360} 90%% 50%%)`; g.fillRect(x, y, 40, 40);
}
g.fillStyle = '#000'; g.font = '80px sans-serif'; g.fillText(String(k) + Math.random().toFixed(6), 20, 120);
const blob = await cv.convertToBlob({type: 'image/png'});
window.__feelPng = new File([blob], 'feel' + k + '.png', {type: 'image/png'});
window.__feelBytes = new Uint8Array(await blob.arrayBuffer());
return window.__feelBytes.length
"""

# The light page's nodes again, after the tab's reloaded
REBIND = r"""
const page = figma.root.children.find(p => p.name === '__feel');
if (!page) return 0;
if (figma.currentPage !== page) await figma.setCurrentPageAsync(page);
const f = page.children.find(n => n.name === 'frame');
const by = (name) => f.children.find(n => n.name === name);
window.__feel = {frame: f, track: by('track'), paint: by('paint'), text: by('text'), slot: by('slot')};
figma.viewport.center = {x: 350, y: 450}; figma.viewport.zoom = 1;
figma.currentPage.selection = [];
return 1
"""
