# Captures Ligma's main window with Windows Graphics Capture, which works
# under other windows, keeping each frame's time and the regions asked for
import threading, time, collections, numpy as np
from windows_capture import WindowsCapture

class Capture:
    def __init__(self, hwnd):
        self.rois = {}          # name -> (x0, y0, x1, y1, step)
        self.frames = collections.deque(maxlen=20000)  # (t_ms, {name: gray array})
        self.want_full = None
        self.full = None
        self.lock = threading.Lock()
        self.size = None
        # Whether `full` is the last frame at all times, not the first after `grab`
        self.keep = False
        # Every frame the window shows, where by default it was at most 30 a second
        c = WindowsCapture(cursor_capture=False, draw_border=False, window_hwnd=hwnd, minimum_update_interval=1)
        @c.event
        def on_frame_arrived(frame, control):
            t = frame.timespan / 1e4  # 100 ns units -> ms, on QPC
            buf = frame.frame_buffer
            self.size = (frame.width, frame.height)
            got = {}
            with self.lock:
                rois = dict(self.rois)
                if self.keep or self.want_full is not None:
                    self.full = (t, buf[:, :, :3].copy())
                if self.want_full is not None:
                    self.want_full.set(); self.want_full = None
            for n, (x0, y0, x1, y1, s) in rois.items():
                a = buf[y0:y1:s, x0:x1:s, :3]
                # "*_c" regions keep their colors, as a green mask
                if n.endswith("_raw"):
                    got[n] = a.copy()
                elif n.endswith("_rgb"):
                    got[n] = a.reshape(-1, 3).mean(axis=0)[::-1]
                elif n.endswith("_c"):
                    got[n] = ((a[:, :, 1] > 200) & (a[:, :, 2] < 70) & (a[:, :, 0] > 80) & (a[:, :, 0] < 180)).astype(np.int16) * 382
                else:
                    got[n] = a.astype(np.int16).sum(axis=2)
            self.frames.append((t, got))
        @c.event
        def on_closed():
            pass
        self.control = c.start_free_threaded()

    def set_rois(self, rois):
        with self.lock: self.rois = rois

    def grab(self, timeout=2):
        e = threading.Event()
        with self.lock: self.want_full = e
        e.wait(timeout)
        return self.full

    def stop(self):
        self.control.stop()

def now_ms():
    return time.perf_counter_ns() / 1e6
