# Waits till Figma's tab has loaded its file and drawn, then a little more
import time, sys, cdp
t0 = time.time()
while time.time() - t0 < 240:
    try:
        p = cdp.Page()
        ok = p.eval("return !!(window.figma && figma.currentPage && document.querySelector('.gpu-view-content canvas'))")
        if ok:
            time.sleep(float(sys.argv[1]) if len(sys.argv) > 1 else 15)
            print("ready", round(time.time() - t0), "s, hook:", p.eval("return window.__ligmaHook ? window.__ligmaHook.replacing : 'none'"))
            break
    except Exception: pass
    time.sleep(2)
