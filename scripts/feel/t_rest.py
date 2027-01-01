# python t_rest.py <label>: whether Ligma's renderer goes quiet once the view
# stops, at the file's own view and a few zooms around it, which in a big
# file are past what images may take, as tests' scenes never are. After each
# has had time to settle, Ligma's use of the GPU's 3D engine and its GPU
# memory are sampled a while: both should be about nothing and flat. So
# should the processor be, whose use says when something in the page moves for
# good, as a spinner does, which has all of it drawn again for every frame.
# Results go to results/rest_<label>.json
import time, json, sys, subprocess
import psutil
import base, cdp, win

label = sys.argv[1]
SETTLE, SAMPLE = 40, 15
p = cdp.Page()
view = p.eval("return JSON.stringify([figma.viewport.center, figma.viewport.zoom])")
center, zoom = json.loads(view)

def gpu(seconds):
    # Of every Ligma process, summed each second
    paths = [path for pid in win.pids() for path in (rf"\GPU Engine(pid_{pid}_*engtype_3D)\Utilization Percentage", rf"\GPU Process Memory(pid_{pid}_*)\Local Usage")]
    script = ("$c = Get-Counter -Counter @(" + ",".join(f"'{path}'" for path in paths) + f") -SampleInterval 1 -MaxSamples {seconds} -ErrorAction SilentlyContinue; "
              "foreach ($s in $c) { $u = ($s.CounterSamples | Where-Object Path -match 'utilization' | Measure-Object CookedValue -Sum).Sum; "
              "$m = ($s.CounterSamples | Where-Object Path -match 'local usage' | Measure-Object CookedValue -Sum).Sum; \"$u $m\" }")
    out = subprocess.run(["powershell", "-NoProfile", "-Command", script], capture_output=True, text=True).stdout
    rows = [line.split() for line in out.splitlines() if len(line.split()) == 2]
    return [(float(use or 0), float(memory or 0) / 2**20) for use, memory in rows]

def processor():
    # Seconds each of Ligma's processes has used by now, the page's too
    used = {}
    for pid in win.pids():
        try:
            for process in [psutil.Process(pid), *psutil.Process(pid).children(recursive=True)]:
                used[process.pid] = sum(process.cpu_times()[:2])
        except psutil.Error:
            pass
    return used

# What moves for good, with who made it
MOVES = """return document.getAnimations().filter((a) => a.playState === "running" && a.effect?.getTiming().iterations === Infinity).map((a) => {
  const from = a.effect.target;
  return `${a.animationName ?? "?"} in ${from.closest("[id]")?.id ?? "?"}${from.closest("[data-ligma-mcp], [id^=ligma]") ? ", Ligma's" : ""}`;
})"""

res = {}
try:
    # Not powers of two, where levels Ligma keeps around the view draw
    # images a little otherwise than the view
    for by in (1.0, 0.83, 0.55, 1.3):
        p.eval(f"figma.viewport.center = {json.dumps(center)}; figma.viewport.zoom = {zoom * by}; return 1")
        time.sleep(SETTLE)
        before, began = processor(), time.time()
        got = gpu(SAMPLE)
        cores = [(used - before[pid]) / (time.time() - began) * 100 for pid, used in processor().items() if pid in before]
        if not got: continue
        uses, memory = [use for use, _ in got], [mb for _, mb in got]
        res[f"{zoom * by:.4f}"] = {"gpu_mean": round(sum(uses) / len(uses), 2), "gpu_most": round(max(uses), 2),
                                   "memory_mb": round(memory[-1]), "memory_swing_mb": round(max(memory) - min(memory)),
                                   "percent_of_a_core": round(sum(cores), 1), "moves": p.eval(MOVES)}
finally:
    p.eval(f"const [c, z] = {view}; figma.viewport.center = c; figma.viewport.zoom = z; return 1")
busy = {at: row for at, row in res.items() if row["gpu_mean"] > 1 or row["memory_swing_mb"] > 32 or row["percent_of_a_core"] > 30 or row["moves"]}
res["quiet"] = not busy and bool(res)
json.dump(res, open(f"results/rest_{label}.json", "w"), indent=1)
print(json.dumps(res))
if busy:
    print("busy at rest at zooms " + ", ".join(busy))
