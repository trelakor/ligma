# python t_overlays.py <label> [name...]: everything Figma draws over its
# canvas that can be brought up with the mouse and keys, one shot of each
# state, or only of those named, saved to look_<label>/ to set beside another
# renderer's (see look_diff.py). Run with each renderer (restart.ps1 and
# restart.ps1 -Figma), as Figma changes how it sends these without notice
# Works on a page of its own, __feel, which it removes
import time, json, sys, os, cv2
import base, states
label, only = sys.argv[1], sys.argv[2:]
r = base.Rig(); p = r.p
states.use(p)
out = f"look_{label}"
os.makedirs(out, exist_ok=True)
cx, cy, cw, ch = r.canvas
# Right of the stats panel and above the toolbar
X0, Y0 = r.px(cx + min(340, cw * 0.25), cy + 8); X1, Y1 = r.px(cx + cw - 12, cy + ch - 90)
was = p.eval("const left = figma.currentPage.name === '__feel'; return [left ? figma.root.children.find((c) => c.name !== '__feel').id : figma.currentPage.id, figma.viewport.center, figma.viewport.zoom]")
failed = []
try:
    states.draw(); time.sleep(2)
    for name, bring in states.STATES.items():
        if only and name not in only: continue
        try:
            bring(); time.sleep(0.5)
            # Figma shows the selection again once a drag's held still a while
            if not states.held: r.quiet(250, timeout=2500)
            t, img = r.c.grab(); cv2.imwrite(f"{out}/{name}.png", img[Y0:Y1, X0:X1])
        except Exception as e: failed.append((name, str(e)[:200]))
        states.undo(name)
finally:
    p.eval("""const [id, c, z] = %s; const pg = figma.root.children.find((c) => c.name === '__feel');
await figma.setCurrentPageAsync(await figma.getNodeByIdAsync(id)); pg?.remove(); figma.viewport.center = c; figma.viewport.zoom = z; figma.currentPage.selection = []; return 1""" % json.dumps(was))
    r.c.stop()
print("saved", out, "failed", failed)
