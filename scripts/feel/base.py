# Shared setup: the Figma tab over CDP, Ligma's window captured, and the
# mapping from the tab's CSS px to captured px
import os, time, json, numpy as np
import cdp, cap, win

# What the tests write goes to out/, next to them
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out")
os.makedirs(os.path.join(OUT, "results"), exist_ok=True)
os.chdir(OUT)

class Rig:
    def __init__(self):
        self.p = cdp.Page()
        # Figma takes no paste while its page hasn't focus, as when Ligma's
        # behind other windows, so the page acts as if it had, for as long as
        # the tests are connected
        self.p.send("Emulation.setFocusEmulationEnabled", {"enabled": True})
        self.hwnd = win.main_hwnd()
        self.c = cap.Capture(self.hwnd)
        info = self.p.eval("return [devicePixelRatio, screenY, (()=>{const r=document.querySelector('.gpu-view-content canvas').getBoundingClientRect(); return [r.x,r.y,r.width,r.height]})()]")
        self.dpr, self.top, self.canvas = info[0], info[1], info[2]
        time.sleep(0.3)

    # CSS px of the tab -> captured px
    def px(self, x, y):
        return int(round(x * self.dpr)), int(round(self.top + y * self.dpr))

    def roi(self, x0, y0, x1, y1, step=2):
        a, b = self.px(x0, y0); c, d = self.px(x1, y1)
        return (a, b, c, d, step)

    def quiet(self, ms=150, timeout=3000):
        # waits till no captured frame has come for `ms`
        t0 = cap.now_ms()
        while cap.now_ms() - t0 < timeout:
            last = self.c.frames[-1][0] if self.c.frames else 0
            if cap.now_ms() - last > ms: return True
            time.sleep(0.01)
        return False

    def frames_after(self, t):
        return [f for f in list(self.c.frames) if f[0] > t]

    def latest(self, name, timeout=3000):
        end = cap.now_ms() + timeout
        while cap.now_ms() < end:
            for t, got in reversed(self.c.frames):
                if name in got: return got[name]
            time.sleep(0.01)

    def first_change(self, name, base, t0, timeout=2000, thresh=6, frac=0.002):
        # first frame after t0 whose region `name` differs from `base`
        end = cap.now_ms() + timeout
        seen = 0
        while cap.now_ms() < end:
            fs = self.frames_after(t0)
            for t, got in fs[seen:]:
                a = got.get(name)
                if a is None or a.shape != base.shape: continue
                if (np.abs(a - base) > thresh).mean() > frac: return t - t0
            seen = len(fs)
            time.sleep(0.003)
        return None

    def settle(self, name, t0, still=250, timeout=5000, thresh=6, frac=0.002):
        # time from t0 till region `name` last changed, once it's been still for `still` ms
        end = cap.now_ms() + timeout
        while cap.now_ms() < end:
            fs = [f for f in self.frames_after(t0) if name in f[1]]
            last_change, prev = None, None
            for t, got in fs:
                a = got[name]
                if prev is not None and (np.abs(a - prev) > thresh).mean() > frac: last_change = t
                prev = a
            if last_change is not None and cap.now_ms() - last_change > still: return last_change - t0
            if last_change is None and cap.now_ms() - t0 > still * 2 and fs: return 0
            time.sleep(0.02)
        return None

def stats(xs):
    xs = sorted(x for x in xs if x is not None)
    if not xs: return {"n": 0}
    q = lambda f: round(xs[min(len(xs) - 1, int(len(xs) * f))], 1)
    return {"n": len(xs), "med": q(0.5), "p90": q(0.9), "max": round(xs[-1], 1), "min": round(xs[0], 1)}
