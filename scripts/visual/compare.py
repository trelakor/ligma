# Finds what Ligma's renderer draws otherwise than Figma's, beyond what the
# tests have pictures of (see docs/DEVELOPMENT.md): has both draw the same
# designs and leaves the cells that are furthest apart, the worst first, in
# src-tauri/target/visual/compare
#
#   python compare.py random <first> <count> [light|clear|dark|color]
#       designs made up from that many numbers, see random.js
#   python compare.py scenes <page> [name...]
#       the tests' scenes on a page of another color
#   python compare.py cells <file> [light|clear|dark|color]
#       the cells a script makes with lib.js, to find out how Figma draws
#       something
#   python compare.py again
#       the same designs as last time, drawn by Ligma anew
#   python compare.py layers <design> <cell>
#       what Figma sent for one of those, to see why it's drawn as it is
#
# LIGMA_FILE as for capture.py. LIGMA_COMPARE is where they're left, if not
# there. Wants the tests built (npm run test:renderer)
import json, os, shutil, subprocess, sys, time
import cv2, numpy as np
HERE = os.path.dirname(os.path.abspath(__file__))
BUILT = os.path.normpath(os.path.join(HERE, "..", "..", "src-tauri", "target", "visual"))
OUT = os.path.abspath(os.environ.get("LIGMA_COMPARE") or os.path.join(BUILT, "compare"))
TESTS = os.path.join(BUILT, "bin", "renderer-tests.exe")
PAGES = ["light", "clear", "dark", "color"]
VIEWS = {"x1": (0, 0, 1, 820, 720), "x2": (0.37, 0.61, 2, 820, 720), "x2-far": (402.37, 350.61, 2, 820, 720)}
CELL, PITCH = (160, 140), (5, 2)
# Differences of color under this don't show
LEAST = 10

# How far `a` is from `b`, but for what's a pixel over or smoothed otherwise
# along an edge
def apart(a, b):
    a, b = a.astype(np.int16), b.astype(np.int16)
    def one(a, b):
        near = cv2.morphologyEx(b.astype(np.float32), cv2.MORPH_DILATE, np.ones((3, 3))), cv2.morphologyEx(b.astype(np.float32), cv2.MORPH_ERODE, np.ones((3, 3)))
        return np.maximum(np.maximum(a - near[0], near[1] - a), 0).max(axis=2)
    return np.maximum(one(a, b), one(b, a))

def ours(asked):
    path = os.path.join(OUT, "asked.json")
    with open(path, "w") as f: json.dump(asked, f)
    done = subprocess.run([TESTS, "native_renderer::render::visual::figma::draws", "--exact", "--ignored", "--nocapture", "--test-threads=1"], env={**os.environ, "LIGMA_VISUAL_DRAW": path}, capture_output=True, text=True, creationflags=subprocess.BELOW_NORMAL_PRIORITY_CLASS)
    if done.returncode: raise SystemExit(done.stdout[-3000:] + done.stderr[-3000:])

# With Ligma's renderer on, what Figma sends it of each, and with it off, run
# again the same, how Figma draws them: with Ligma's on, Figma draws with its
# threaded renderer, which Ligma turns on to be sent the scene, and that
# draws some things unlike the one Figma draws with otherwise. True once
# both are there
def record(drawings):
    import capture
    tab = capture.Tab()
    on = tab.p.eval("return !!window.__ligmaHook")
    if on:
        shutil.rmtree(OUT, ignore_errors=True)
        os.makedirs(os.path.join(OUT, "schemas"))
        shutil.copy(os.path.join(capture.DATA, "schemas", tab.schema + ".bkiwi"), os.path.join(OUT, "schemas"))
    elif not all(os.path.exists(os.path.join(OUT, name, "scene.zip")) for name, _ in drawings):
        tab.done()
        raise SystemExit("record them with Ligma's renderer on first, then the same with it off (restart.ps1 -NoBuild -Figma)")
    path = os.path.join(OUT, "looks.json")
    looks = {}
    try:
        for name, code in drawings:
            told = tab.p.eval(capture.js("lib.js", "scenes.js", "random.js") + code)
            folder = os.path.join(OUT, name)
            time.sleep(1)
            if on:
                os.makedirs(folder)
                tab.look(*VIEWS["x1"])
                frame = tab.whole()[0]
                while len((again := tab.whole()[0]).forest) != len(frame.forest): frame = again
                view = VIEWS["x1"]
                capture.save(os.path.join(folder, "scene.zip"), [frame.body(1, capture.crop(frame, *view[:2], *view[3:]))], {"schema": tab.schema}, tab.p.eval(capture.IMAGES))
                with open(os.path.join(folder, "cells.json"), "w") as f: json.dump(told, f, indent=1)
                continue
            for key, view in VIEWS.items():
                picture, look = capture.drawn(tab, *view)
                cv2.imwrite(os.path.join(folder, f"{key} figma.png"), picture)
                looks[f"{name}/{key}"] = look
    finally:
        tab.done()
        if not on:
            with open(path, "w") as f: json.dump(looks, f, indent=1)
    if on: print("now the same with Ligma's renderer off (restart.ps1 -NoBuild -Figma), for how Figma draws them")
    return not on

def compare():
    looks = json.load(open(os.path.join(OUT, "looks.json")))
    ours([{"recording": os.path.join(OUT, key.split("/")[0], "scene"), "look": look, "to": os.path.join(OUT, key + " ligma.png")} for key, look in looks.items()])
    found = []
    for key, (x, y, scale, w, h) in looks.items():
        name, view = key.split("/")
        a, b = (cv2.imread(os.path.join(OUT, f"{key} {whose}.png")) for whose in ("figma", "ligma"))
        off = apart(a, b)
        told = json.load(open(os.path.join(OUT, name, "cells.json")))
        for i in range(25):
            left, top = (round(((i % 5) * CELL[0] + PITCH[0] - x) * scale), round(((i // 5) * CELL[1] + PITCH[1] - y) * scale))
            box = (slice(max(top, 0), min(top + round(CELL[1] * scale), h)), slice(max(left, 0), min(left + round(CELL[0] * scale), w)))
            cell = off[box]
            if box[0].stop <= box[0].start or box[1].stop <= box[1].start: continue
            # By a 1x pixel, so the views count the same
            score = float(np.maximum(cell - LEAST, 0).sum()) / scale / scale
            if score > 0: found.append((score, name, view, i, box, told[i] if i < len(told) else ""))
    found.sort(key=lambda one: -one[0])
    seen, rows = set(), []
    for score, name, view, i, box, told in found:
        if (name, i) in seen: continue
        seen.add((name, i))
        a, b = (cv2.imread(os.path.join(OUT, name, f"{view} {whose}.png"))[box] for whose in ("figma", "ligma"))
        wide = 320 / (CELL[0] * (2 if view != "x1" else 1))
        shown = [cv2.resize(p, None, fx=wide, fy=wide, interpolation=cv2.INTER_NEAREST) for p in (a, b, np.clip(cv2.absdiff(a, b).astype(int) * 4, 0, 255).astype(np.uint8))]
        rows.append((score, name, view, i, told, shown))
    with open(os.path.join(OUT, "worst.txt"), "w", encoding="utf-8") as f:
        for n, (score, name, view, i, told, _) in enumerate(rows): f.write(f"{n + 1}. {score:.0f} {name} {view} cell {i}: {told}\n")
    # Sheets of 12, Figma's, Ligma's and how they differ side by side
    for sheet in range(0, min(len(rows), 60), 12):
        page = np.full((6 * 300, 2 * 990, 3), 60, np.uint8)
        for n, (score, name, view, i, told, shown) in enumerate(rows[sheet:sheet + 12]):
            x, y = (n % 2) * 990, (n // 2) * 300
            cv2.putText(page, f"{sheet + n + 1}. {score:.0f} {name} {view} cell {i}", (x + 5, y + 14), cv2.FONT_HERSHEY_SIMPLEX, 0.45, (255, 255, 255), 1, cv2.LINE_AA)
            for j, p in enumerate(shown):
                p = p[:280, :320]
                page[y + 18:y + 18 + p.shape[0], x + 5 + j * 326:x + 5 + j * 326 + p.shape[1]] = p
        cv2.imwrite(os.path.join(OUT, f"worst-{sheet // 12 + 1}.png"), page)
    print(f"{len(rows)} cells apart, by {sum(row[0] for row in rows):.0f} in all, the worst by {rows[0][0]:.0f}: {OUT}" if rows else "all the same")

def layers(name, cell):
    x, y = PITCH[0] + cell % 5 * CELL[0], PITCH[1] + cell // 5 * CELL[1]
    area = f"{x + 1},{y + 1},{x + CELL[0] - 1},{y + CELL[1] - 1}"
    done = subprocess.run([TESTS, "native_renderer::render::visual::figma::layers", "--exact", "--ignored", "--nocapture"], env={**os.environ, "LIGMA_VISUAL_RECORDING": os.path.join(OUT, name, "scene.zip"), "LIGMA_VISUAL_AREA": area}, capture_output=True, text=True, encoding="utf-8")
    print(json.load(open(os.path.join(OUT, name, "cells.json")))[cell], "\n")
    print(done.stdout if not done.returncode else done.stdout[-2000:] + done.stderr[-2000:])

if __name__ == "__main__":
    what, args = sys.argv[1], sys.argv[2:]
    if what == "layers":
        layers(args[0], int(args[1]))
        sys.exit()
    if what != "again" and not os.environ.get("LIGMA_FILE"): raise SystemExit("set LIGMA_FILE to the key of the file to draw in, as this edits it")
    if what == "random":
        first, count = int(args[0]), int(args[1])
        recorded = record([(f"{seed}-{on}", f"await start(); return await invent({seed}, {json.dumps(on)})") for seed in range(first, first + count) for on in [args[2] if len(args) > 2 else PAGES[seed % len(PAGES)]]])
    elif what == "cells":
        with open(args[0], encoding="utf-8") as f: made = f.read()
        page = json.dumps(args[1] if len(args) > 1 else "light")
        recorded = record([("cells", f"await start(); figma.currentPage.backgrounds = PAGES[{page}]; {{ {made} }} if (errors.length) throw new Error(errors.join('; ')); return [...new Set(figma.currentPage.children.map((n) => n.name))]")])
    elif what == "scenes":
        import capture
        recorded = record([(name, f"await start(); await SCENES[{json.dumps(name)}](); figma.currentPage.backgrounds = PAGES[{json.dumps(args[0])}]; return [...new Set(figma.currentPage.children.map((n) => n.name))]") for name in args[1:] or [name for name in capture.VIEWS if name not in capture.SEEDED]])
    if what == "again" or recorded: compare()
