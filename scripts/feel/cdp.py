# A small CDP client for Figma's tab in Ligma's WebView2 (port 9222): the
# file whose URL has LIGMA_FILE in it, where several are open
import json, os, threading, itertools, urllib.request, websocket

def targets():
    return json.load(urllib.request.urlopen("http://127.0.0.1:9222/json"))

class Page:
    def __init__(self, match=None):
        match = match or os.environ.get("LIGMA_FILE", "figma.com/design")
        t = next(t for t in targets() if t["type"] == "page" and match in t["url"])
        self.url = t["url"]
        self.ws = websocket.create_connection(t["webSocketDebuggerUrl"], suppress_origin=True, enable_multithread=True)
        self.ids = itertools.count(1)
        self.waiting = {}
        self.events = []
        self.lock = threading.Lock()
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        while True:
            try: m = json.loads(self.ws.recv())
            except Exception: return
            if "id" in m:
                w = self.waiting.pop(m["id"], None)
                if w: w[1].update(m); w[0].set()
            else:
                self.events.append(m)

    def send(self, method, params=None, wait=True):
        i = next(self.ids)
        if wait:
            e, box = threading.Event(), {}
            self.waiting[i] = (e, box)
        with self.lock:
            self.ws.send(json.dumps({"id": i, "method": method, "params": params or {}}))
        if wait:
            e.wait(30)
            return box

    def fire(self, method, params=None):
        self.send(method, params, wait=False)

    def eval(self, body, wait=True):
        r = self.send("Runtime.evaluate", {"expression": f"(async () => {{{body}}})()", "awaitPromise": True, "returnByValue": True}, wait)
        if not wait: return None
        res = r.get("result", {})
        if "exceptionDetails" in res: raise RuntimeError(json.dumps(res["exceptionDetails"])[:600])
        return res.get("result", {}).get("value")

    # Input
    def mouse(self, type, x, y, button="none", buttons=0, clicks=0, mods=0, wait=False):
        self.send("Input.dispatchMouseEvent", {"type": type, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": clicks, "modifiers": mods}, wait)
    def wheel(self, x, y, dx, dy, mods=0, wait=False):
        self.send("Input.dispatchMouseEvent", {"type": "mouseWheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy, "modifiers": mods}, wait)
    def key(self, key, code=None, vk=0, mods=0, text=None, wait=True):
        p = {"type": "keyDown", "key": key, "code": code or key, "windowsVirtualKeyCode": vk, "modifiers": mods}
        if text: p["text"] = text
        self.send("Input.dispatchKeyEvent", p, wait)
        self.send("Input.dispatchKeyEvent", {"type": "keyUp", "key": key, "code": code or key, "windowsVirtualKeyCode": vk, "modifiers": mods}, wait)
