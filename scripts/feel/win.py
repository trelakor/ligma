# Ligma's main window: its HWND, and where its client area sits on screen
import ctypes, ctypes.wintypes as W, subprocess
u = ctypes.windll.user32
ctypes.windll.shcore.SetProcessDpiAwareness(2)

def pids():
    # ligma.exe, or another build restart.ps1 started, as ligma-old.exe
    out = subprocess.run(["tasklist", "/FI", "IMAGENAME eq ligma*", "/FO", "CSV", "/NH"], capture_output=True, text=True).stdout
    return {int(l.split('","')[1]) for l in out.splitlines() if l.startswith('"')}

def main_hwnd():
    ps = pids()
    best = [None, 0]
    @ctypes.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)
    def cb(h, l):
        p = W.DWORD()
        u.GetWindowThreadProcessId(h, ctypes.byref(p))
        r = W.RECT()
        if p.value in ps and u.IsWindowVisible(h) and u.GetWindowRect(h, ctypes.byref(r)):
            a = (r.right - r.left) * (r.bottom - r.top)
            if a > best[1]: best[:] = [h, a]
        return True
    u.EnumWindows(cb, 0)
    # Never None, which would have the whole screen captured
    if not best[0]: raise RuntimeError("Ligma's window isn't there")
    return best[0]

def rect(h):
    r = W.RECT(); u.GetWindowRect(h, ctypes.byref(r)); return r.left, r.top, r.right, r.bottom

def foreground_is(h):
    return u.GetForegroundWindow() == h
