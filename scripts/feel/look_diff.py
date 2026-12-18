# python look_diff.py <a> <b>: how far each of t_look.py's shots of one
# renderer is off the other's, and where, as look_<a>_<b>/<shot>.png with
# what differs in red over the first one, faded
import sys, os, glob, json, numpy as np, cv2
import base  # noqa: F401, works in out/
a, b = sys.argv[1], sys.argv[2]
out = f"look_{a}_{b}"
os.makedirs(out, exist_ok=True)
res = {}
for path in sorted(glob.glob(f"look_{a}/*.png")):
    name = os.path.basename(path)
    other = f"look_{b}/{name}"
    if not os.path.exists(other): continue
    x, y = cv2.imread(path).astype(int), cv2.imread(other).astype(int)
    h, w = min(x.shape[0], y.shape[0]), min(x.shape[1], y.shape[1])
    x, y = x[:h, :w], y[:h, :w]
    d = np.abs(x - y).max(axis=2)
    res[name[:-4]] = {"mean": round(float(d.mean()), 2), "over_32": round(float((d > 32).mean()) * 100, 3)}
    shown = (x * 0.35 + 165).astype(np.uint8)
    shown[d > 32] = (0, 0, 255)
    cv2.imwrite(f"{out}/{name}", shown)
print(json.dumps(res, indent=1))
