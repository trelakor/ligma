# python t_worker.py <label>: whether Figma keeps its canvas worker while
# Ligma draws. Figma restarts a worker that doesn't catch up with the frames
# it's sent, or throws, and after two restarts gives up on its canvas with
# "An error occurred". Watched as the file opens (the tab's reloaded), at
# rest, as Ligma asks for the whole scene, as Figma lets go of media its
# worker never had, and as Ligma hands drawing back and takes it again,
# which swaps Figma's worker for a fresh one.
# Results go to results/worker_<label>.json, and it fails if Figma restarted
# its worker but for that swap, or gave up
import os, time, json, sys
import cdp
label = sys.argv[1] if len(sys.argv) > 1 else "native"
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out", "results")
os.makedirs(OUT, exist_ok=True)
p = cdp.Page()

STATE = r"""
const h = window.__ligmaHook, m = h?.canvasWorker;
const dialog = [...document.querySelectorAll("div, span")].some((e) => e.childElementCount === 0 && e.textContent.trim() === "An error occurred");
return { replacing: h?.replacing ?? null, state: m?._currentState ?? null, restarts: m?._canvasRecoveryRestarts ?? null,
  exhausted: m?._canvasRecoveryExhausted ?? null, workers: m?._workerGeneration ?? null, dialog };
"""

def watch(seconds):
    seen = []
    end = time.time() + seconds
    while time.time() < end:
        seen.append(p.eval(STATE))
        time.sleep(1)
    return seen

def verdict(name, seen, swaps=0):
    first, last = seen[0], seen[-1]
    workers = None if first["workers"] is None else last["workers"] - first["workers"]
    bad = []
    if any(s["dialog"] for s in seen): bad.append("Figma showed that an error occurred")
    if any(s["exhausted"] for s in seen): bad.append("Figma gave up on its canvas")
    if workers is not None and workers > swaps: bad.append(f"Figma restarted its worker {workers - swaps} times")
    if last["restarts"]: bad.append(f"Figma still counts {last['restarts']} restarts toward giving up")
    row = {"workers": workers, "restarts": [s["restarts"] for s in seen], "states": sorted({str(s["state"]) for s in seen}), "bad": bad}
    print(name, "ok" if not bad else "; ".join(bad))
    return row

before = p.eval(STATE)
if before["state"] is None: sys.exit("can't find Figma's canvas worker, Figma may have changed")
if not before["replacing"]: sys.exit("Ligma isn't drawing this tab")
if before["exhausted"] or before["dialog"]: sys.exit("Figma had already given up on its canvas, reload the tab first")

res = {}
# As the file opens, when Ligma asks for the whole scene while Figma's
# frames carry the images it's loading, which Figma can't send again: one
# of those turned down, Figma restarts its worker
p.send("Page.reload", {"ignoreCache": False})
time.sleep(2)
seen, end = [], time.time() + 90
while time.time() < end:
    try:
        state = p.eval(STATE)
        state["turned"] = p.eval("return window.__ligmaHook?.turnedDown ?? null")
        seen.append(state)
    except Exception:
        pass
    time.sleep(1)
# From its first worker's start, as it counts that worker as it spawns
opened = [s for s in seen if s["state"] is not None]
first = next((i for i, s in enumerate(opened) if s["state"] == "started"), None)
if first is None: sys.exit("Figma's canvas worker didn't start after the reload")
opened = opened[first:]
swaps = p.eval("return window.__ligmaHook.freshWorkers ?? 0")
res["opening"] = verdict("the file opening", opened, swaps=swaps)
turned = opened[-1]["turned"]
if turned: res["opening"]["bad"].append(f"Ligma turned down {turned} of Figma's frames")
if not opened[-1]["replacing"]: res["opening"]["bad"].append("Ligma didn't take over drawing the tab")

res["rest"] = verdict("at rest", watch(25))

seen = []
turned = p.eval("return window.__ligmaHook.turnedDown ?? 0")
for _ in range(3):
    p.eval("window.__ligmaHook.resync(); return 1")
    seen += watch(15)
res["whole scene"] = verdict("whole scene asked for", seen)
turned = p.eval("return window.__ligmaHook.turnedDown ?? 0") - turned
if turned: res["whole scene"]["bad"].append(f"Ligma turned down {turned} of Figma's frames")
if p.eval("return window.__ligmaHook.wantFull"): res["whole scene"]["bad"].append("the whole scene didn't come")

# Media Figma's worker was never handed, let go of as Figma does
released = p.eval(r"""
const channel = window.__ligmaHook.canvasWorker._channel;
try { await channel.request("releaseCanvasImageFromRenderWorker", { imageHash: "0".repeat(40) }); return "ok" } catch (error) { return String(error?.message ?? error) }
""")
seen = watch(15)
res["release"] = verdict("media let go of", seen)
res["release"]["answer"] = released
if released != "ok": res["release"]["bad"].append(f"letting go of media failed: {released}")

# Taken again once Figma's worker has drawn, so Ligma swaps it for a fresh
# one. Figma sends a frame once something changes, so the view's set to
# where it is
swapped = p.eval("return window.__ligmaHook.freshWorkers ?? 0")
p.eval("window.__ligmaHook.replace(false); return 1")
end = time.time() + 30
while time.time() < end and not p.eval("return !!window.__ligmaHook.workerScene"):
    p.eval("figma.viewport.center = figma.viewport.center; return 1")
    time.sleep(0.5)
p.eval("window.__ligmaHook.replace(true); return 1")
seen = watch(30)
swaps = p.eval("return window.__ligmaHook.freshWorkers ?? 0") - swapped
res["handed back"] = verdict("drawing handed back and taken again", seen, swaps=swaps)
if not swaps:
    res["handed back"]["bad"].append("Ligma didn't swap Figma's worker for a fresh one")

json.dump(res, open(os.path.join(OUT, f"worker_{label}.json"), "w"), indent=1)
failed = [name for name, row in res.items() if row["bad"]]
print(json.dumps({"failed": failed}))
sys.exit(1 if failed else 0)
