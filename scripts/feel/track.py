# Lag of a moving canvas behind its input: the displayed shift, from phase
# correlation of consecutive captured frames, against the input's own
# cumulative shift, as time behind
import numpy as np, cv2, bisect

def shifts(frames, name):
    # cumulative (dx, dy) of region `name` per frame, in its sample px
    out, acc, prev = [], np.zeros(2), None
    win = None
    for t, got in frames:
        a = got.get(name)
        if a is None: continue
        a = a.astype(np.float32)
        if win is None: win = cv2.createHanningWindow((a.shape[1], a.shape[0]), cv2.CV_32F)
        if prev is not None:
            (dx, dy), resp = cv2.phaseCorrelate(prev, a, win)
            if resp > 0.05: acc = acc + (dx, dy)
        out.append((t, acc.copy()))
        prev = a
    return out

def lag(inputs, shown, axis=0):
    # inputs: [(t, cumulative input)], shown: [(t, cumulative shown)], same
    # sign; both scaled so their totals match. Returns ms behind per shown
    # frame while moving
    ti = [t for t, _ in inputs]; vi = [v for _, v in inputs]
    total_in = vi[-1]
    total_sh = shown[-1][1]
    if abs(total_sh) < 1e-6: return []
    k = total_in / total_sh
    res = []
    for t, v in shown:
        v = v * k
        if not (0.1 * abs(total_in) < abs(v) < 0.9 * abs(total_in)): continue
        # first input time reaching v
        j = next((j for j in range(len(vi)) if abs(vi[j]) >= abs(v)), None)
        if j is None: continue
        if j > 0:
            f = (abs(v) - abs(vi[j - 1])) / max(1e-9, abs(vi[j]) - abs(vi[j - 1]))
            tin = ti[j - 1] + f * (ti[j] - ti[j - 1])
        else: tin = ti[0]
        res.append(t - tin)
    return res
