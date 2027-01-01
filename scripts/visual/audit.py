# How far what Ligma's renderer draws is from Figma's own pictures, block by
# block, so a thin line or a faint highlight that's off isn't lost in the rest
# of a picture, against fixed limits rather than how far it was before (see
# docs/DEVELOPMENT.md)
#
#   python audit.py [scene...]                 the tests' pictures of Figma
#   python audit.py --check [scene...]         and fails where more of a
#                                              picture's off than audit.json
#                                              says, as npm run test:renderer
#                                              runs it
#   python audit.py --check --accept [scene...]
#                                              and keeps where less is
#   python audit.py pair <figma.png> <ligma.png> [name]
#                                              any two pictures of the same
#
# Leaves what's off, the worst first, in src-tauri/target/visual/audit:
# report.txt, and sheets of Figma's, Ligma's and where Ligma's is lighter
# (red) or darker (blue). What's off on purpose, as where Figma has a bug, is
# in src-tauri/tests/visual/known.json with why, and isn't counted. Wants the
# tests built (npm run test:renderer)
import json, os, subprocess, sys
from multiprocessing import Pool
import cv2, numpy as np
HERE = os.path.dirname(os.path.abspath(__file__))
DATA = os.path.normpath(os.path.join(HERE, "..", "..", "src-tauri", "tests", "visual"))
BUILT = os.path.normpath(os.path.join(HERE, "..", "..", "src-tauri", "target", "visual"))
# Another for each that runs at the same time, as the parts of the tests may
OUT = os.path.join(BUILT, os.environ.get("LIGMA_VISUAL_AUDIT") or "audit")
TESTS = os.environ.get("LIGMA_VISUAL_TESTS") or os.path.join(BUILT, "bin", "renderer-tests.exe")
# How many of each picture's blocks are off, at most
RECORD = os.path.join(DATA, "audit.json")

# Blocks of this many pixels, each half over the next, so what's on the line
# between two is in the middle of another
BLOCK = 32
# A block's edges are this much fainter or stronger than Figma's, of all of
# them, where it has some
EDGES = 0.12
# Lighter or darker by this much, of 255, on its edges, or all over
BIAS, TINT = 3.0, 2.5
# Its brightest or darkest, as a thin highlight or line, this far off
PEAK = 8.0
# This many of a block's pixels off by more than OFF, even a pixel over
SHAPE, OFF = 0.02, 24
# This many of a block's pixels off by more than SHARP, past what being a
# quarter of a pixel apart could make them, as a line that's dotted where
# Figma's is whole, which a pixel's leeway each way hides
PIXELS, SHARP, SHIFT = 6, 24, 0.3
# Edges as strong as these, summed over a block, are something to compare
SOME_EDGES = 40.0 * BLOCK
# All of it moved this many pixels from Figma's
MOVED = 0.05

# What's off by too little for any of the above, but all over: half of a
# block's pixels or more lighter or darker by this much, once what's off from
# one pixel to the next is blurred away
FLAT = 1.25
# A faint pattern, as squares, dots or grain, strong enough to see but not as
# strong as an edge, that's off by this much of itself, as one of another size
# or in another place
FAINT, STRONG, UNLIKE = 1.5, 10.0, 0.6

def luma(p):
    return p[..., 0] * 0.0722 + p[..., 1] * 0.7152 + p[..., 2] * 0.2126

def edges(y):
    return np.hypot(cv2.Sobel(y, cv2.CV_32F, 1, 0, ksize=3), cv2.Sobel(y, cv2.CV_32F, 0, 1, ksize=3)) / 4

# How far each pixel of `a` is from what `b` has within a pixel of it
def apart(a, b):
    def one(a, b):
        hi, lo = cv2.dilate(b, np.ones((3, 3))), cv2.erode(b, np.ones((3, 3)))
        return np.maximum(np.maximum(a - hi, lo - a), 0).max(axis=2)
    return np.maximum(one(a, b), one(b, a))

def blocks(figma, ligma):
    f, l = figma.astype(np.float32), ligma.astype(np.float32)
    yf, yl = luma(f), luma(l)
    ef, el = edges(yf), edges(yl)
    off = apart(f, l)
    sharp = np.abs(l - f).max(axis=2) - SHIFT * np.maximum(ef, el) * 4
    found = []
    h, w = yf.shape
    step = BLOCK // 2
    for top in range(0, max(h - BLOCK, 0) + 1, step):
        for left in range(0, max(w - BLOCK, 0) + 1, step):
            box = (slice(top, top + BLOCK), slice(left, left + BLOCK))
            why, worst = [], 0.0
            sf, sl = float(ef[box].sum()), float(el[box].sum())
            if max(sf, sl) > SOME_EDGES:
                ratio = sl / max(sf, 1e-6)
                if abs(ratio - 1) > EDGES:
                    why.append(f"edges {'fainter' if ratio < 1 else 'stronger'} {ratio:.2f}x")
                    worst = max(worst, abs(ratio - 1) / EDGES)
                weight = ef[box] + el[box]
                bias = float(((yl[box] - yf[box]) * weight).sum() / weight.sum())
                if abs(bias) > BIAS:
                    why.append(f"{'lighter' if bias > 0 else 'darker'} on its edges by {abs(bias):.1f}")
                    worst = max(worst, abs(bias) / BIAS)
            # Highlights and lines a pixel or two wide, which the rest hides
            for name, q in (("brightest", 99.5), ("darkest", 0.5)):
                pf, pl = float(np.percentile(yf[box], q)), float(np.percentile(yl[box], q))
                if abs(pl - pf) > PEAK and abs(pf - float(np.median(yf[box]))) > PEAK:
                    why.append(f"{name} {pl - pf:+.0f}")
                    worst = max(worst, abs(pl - pf) / PEAK)
            tint = (l[box] - f[box]).reshape(-1, 3).mean(axis=0)
            if np.abs(tint).max() > TINT:
                b, g, r = tint
                why.append(f"tinted {r:+.1f} {g:+.1f} {b:+.1f}")
                worst = max(worst, float(np.abs(tint).max()) / TINT)
            here = sharp[box]
            many = int((here > SHARP).sum())
            if many >= PIXELS:
                why.append(f"{many} pixels off by up to {float(here.max()) + SHARP:.0f}")
                worst = max(worst, many / PIXELS)
            shaped = float((off[box] > OFF).mean())
            if shaped > SHAPE:
                why.append(f"shaped otherwise over {shaped * 100:.0f}%")
                worst = max(worst, shaped / SHAPE)
            if why: found.append((worst, (left, top, BLOCK, BLOCK), why))
    return found

def faint(figma, ligma):
    f, l = figma.astype(np.float32), ligma.astype(np.float32)
    off = cv2.GaussianBlur(l - f, (0, 0), 1)
    pf, pl = (y - cv2.GaussianBlur(y, (0, 0), 4) for y in (luma(f), luma(l)))
    found = []
    h, w = pf.shape
    step = BLOCK // 2
    for top in range(0, max(h - BLOCK, 0) + 1, step):
        for left in range(0, max(w - BLOCK, 0) + 1, step):
            box = (slice(top, top + BLOCK), slice(left, left + BLOCK))
            why, worst = [], 0.0
            flat = np.median(off[box].reshape(-1, 3), axis=0)
            if np.abs(flat).max() > FLAT:
                b, g, r = flat
                why.append(f"all over by {r:+.1f} {g:+.1f} {b:+.1f}")
                worst = float(np.abs(flat).max()) / FLAT
            some = max(float((pf[box] ** 2).mean()), float((pl[box] ** 2).mean())) ** 0.5
            if FAINT < some < STRONG:
                unlike = float(((pf[box] - pl[box]) ** 2).mean()) ** 0.5 / some
                if unlike > UNLIKE:
                    why.append(f"faint pattern {unlike * 100:.0f}% unlike")
                    worst = max(worst, unlike / UNLIKE)
            if why: found.append((worst, (left, top, BLOCK, BLOCK), why))
    return found

def known():
    path = os.path.join(DATA, "known.json")
    return json.load(open(path)) if os.path.exists(path) else {}

def excused(name, box, allowed):
    x, y, w, h = box
    for entry in allowed.get(name, []):
        bx, by, bw, bh = entry["box"]
        if x >= bx and y >= by and x + w <= bx + bw and y + h <= by + bh: return True
    return False

# Neighboring blocks that are off together, as one place to look at, no
# wider than a few of them
WIDEST = 6 * BLOCK
def places(found):
    out = []
    for worst, box, why in sorted(found, key=lambda one: -one[0]):
        x, y, w, h = box
        for place in out:
            px, py, pw, ph = place["box"]
            x0, y0, x1, y1 = min(px, x), min(py, y), max(px + pw, x + w), max(py + ph, y + h)
            if x < px + pw + BLOCK and px < x + w + BLOCK and y < py + ph + BLOCK and py < y + h + BLOCK and x1 - x0 <= WIDEST and y1 - y0 <= WIDEST:
                place["box"] = (x0, y0, x1 - x0, y1 - y0)
                place["blocks"] += 1
                break
        else:
            out.append({"worst": worst, "box": box, "why": list(why), "blocks": 1})
    return out

def sheet(name, figma, ligma, place):
    x, y, w, h = place["box"]
    m = 8
    x0, y0 = max(x - m, 0), max(y - m, 0)
    x1, y1 = min(x + w + m, figma.shape[1]), min(y + h + m, figma.shape[0])
    a, b = figma[y0:y1, x0:x1], ligma[y0:y1, x0:x1]
    d = luma(b.astype(np.float32)) - luma(a.astype(np.float32))
    signed = np.zeros(a.shape, np.uint8)
    signed[..., 2] = np.clip(d * 8, 0, 255)
    signed[..., 0] = np.clip(-d * 8, 0, 255)
    scale = max(1, min(8, 300 // max(a.shape[0], a.shape[1], 1)))
    up = [cv2.resize(p, None, fx=scale, fy=scale, interpolation=cv2.INTER_NEAREST) for p in (a, b, signed)]
    gap = np.full((up[0].shape[0], 6, 3), 255, np.uint8)
    return np.concatenate([up[0], gap, up[1], gap, up[2]], axis=1)

# Where a picture's off
def judge(pair):
    name, figma, ligma = pair
    allowed = known()
    whole = (0, 0, figma.shape[1], figma.shape[0])
    if figma.shape != ligma.shape:
        return [{"name": name, "worst": 99, "box": whole, "why": [f"sized {ligma.shape[1]}x{ligma.shape[0]} not {figma.shape[1]}x{figma.shape[0]}"], "blocks": 0}]
    off = []
    dx, dy = moved(figma, ligma)
    if max(abs(dx), abs(dy)) > MOVED and not excused(name, whole, allowed):
        off.append({"name": name, "worst": max(abs(dx), abs(dy)) / MOVED, "box": whole, "why": [f"all of it moved {dx:+.2f},{dy:+.2f} pixels"], "blocks": 1})
    for kind, look in (("", blocks), (" faint", faint)):
        found = [one for one in look(figma, ligma) if not excused(name, one[1], allowed)]
        off += [{"name": name + kind, **place, "sheet": sheet(name, figma, ligma, place)} for place in places(found)]
    return off

def report(pairs):
    os.makedirs(OUT, exist_ok=True)
    for old in os.listdir(OUT):
        if old.endswith(".png") or old == "report.txt": os.remove(os.path.join(OUT, old))
    with Pool(min(4, len(pairs) or 1)) as pool: every = sum(pool.map(judge, pairs, chunksize=1), [])
    every.sort(key=lambda place: -place["worst"] * place["blocks"] ** 0.5)
    with open(os.path.join(OUT, "report.txt"), "w", encoding="utf-8") as f:
        for n, place in enumerate(every):
            x, y, w, h = place["box"]
            f.write(f"{n + 1}. {place['name']} at {x},{y} {w}x{h}, {place['blocks']} blocks: {', '.join(place['why'])}\n")
    for n, place in enumerate(every[:200]):
        if "sheet" in place: cv2.imwrite(os.path.join(OUT, f"{n + 1:03d} {place['name']}.png"), place["sheet"])
    names = {place["name"].split(" ")[0] for place in every}
    print(f"{len(every)} places off in {len(names)} of {len(pairs)} pictures: {OUT}" if every else f"all {len(pairs)} as Figma's")
    return every

# How far Ligma's picture is moved from Figma's, in pixels, where it can be
# told. What's drawn unlike Figma's moves it some too
def moved(figma, ligma):
    a, b = (cv2.cvtColor(p, cv2.COLOR_BGR2GRAY).astype(np.float32) for p in (figma, ligma))
    (dx, dy), response = cv2.phaseCorrelate(a, b, cv2.createHanningWindow(a.shape[::-1], cv2.CV_32F))
    return (dx, dy) if response > 0.8 and max(abs(dx), abs(dy)) < 1 else (0.0, 0.0)

def ours(asked):
    os.makedirs(OUT, exist_ok=True)
    path = os.path.join(OUT, "asked.json")
    with open(path, "w") as f: json.dump(asked, f)
    # One that isn't drawn is found missing, not taken for the last run's
    for one in asked:
        if os.path.exists(one["to"]): os.remove(one["to"])
    done = subprocess.run([TESTS, "native_renderer::render::visual::figma::draws", "--exact", "--ignored", "--nocapture", "--test-threads=1"], env={**os.environ, "LIGMA_VISUAL_DRAW": path}, capture_output=True, text=True, creationflags=subprocess.BELOW_NORMAL_PRIORITY_CLASS)
    if done.returncode: raise SystemExit(done.stdout[-3000:] + done.stderr[-3000:])

# Fails where more of a picture's blocks are off than before, and with
# `accept` keeps where fewer are, never more. Where more are meant, take its
# line out of audit.json first
def check(every, keys, accept):
    keys = [key + kind for key in keys for kind in ("", " faint")]
    off = dict.fromkeys(keys, 0)
    for place in every: off[place["name"]] += max(place["blocks"], 1)
    record = json.load(open(RECORD)) if os.path.exists(RECORD) else {}
    worse = []
    for key in keys:
        was = record.get(key)
        # A block can tip either way between runs
        if was is not None and off[key] > was + 1 + was // 20: worse.append(f"{key}: {off[key]} blocks off, where it was {was}")
        elif was is None and not accept: worse.append(f"{key}: {off[key]} blocks off, with nothing to say how many were before. Run npm run test:renderer -- --accept")
        elif accept and (was is None or off[key] < was): record[key] = off[key]
    if accept:
        with open(RECORD, "w", newline="\n") as f: f.write(json.dumps(dict(sorted(record.items())), separators=(",", ":")).replace(',"', ',\n"') + "\n")
    for line in worse: print(f"  {line}")
    return not worse

if __name__ == "__main__":
    args = sys.argv[1:]
    flag = lambda name: name in args and not args.remove(name)
    checking, accept = flag("--check"), flag("--accept")
    if args[:1] == ["pair"]:
        figma, ligma = cv2.imread(args[1]), cv2.imread(args[2])
        report([(args[3] if len(args) > 3 else "pair", figma, ligma)])
        sys.exit()
    looks = json.load(open(os.path.join(DATA, "figma", "looks.json")))
    keys = [key for key in looks if not args or key.rsplit("-", 1)[0] in args]
    drawn = os.path.join(OUT, "drawn")
    os.makedirs(drawn, exist_ok=True)
    asked = lambda look, key: {"recording": os.path.join(DATA, "scenes", key.rsplit("-", 1)[0]), "look": look, "to": os.path.join(drawn, key + ".png"), "preview": 2 if key.endswith("-previewed") else 0}
    ours([asked(looks[key], key) for key in keys])
    every = report([(key, cv2.imread(os.path.join(DATA, "figma", key + ".png")), cv2.imread(os.path.join(drawn, key + ".png"))) for key in keys])
    if checking and not check(every, keys, accept): sys.exit(1)
