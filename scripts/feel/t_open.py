# Moving the view while a file's images come: reloads the open file with
# nothing cached and its images as slow as `--mbit` has them, as a file of
# thousands has them for minutes, and pans meanwhile. Needs Ligma started
# with -Trace. Changes nothing in the file and puts the view back. Prints how
# often the page and Ligma drew, and how many of the pan's frames had
# something changed in them, each of which Figma goes over all of its file
# for. Fails if Figma's own renderer loaded the file as well. Other programs
# keeping the processor busy make it worse:
#
#   python scripts/feel/t_open.py --mbit 12 --seconds 25
import argparse, ctypes, json, math, os, re, time
import cdp

ctypes.windll.winmm.timeBeginPeriod(1)
args = argparse.ArgumentParser()
args.add_argument("--mbit", type=float, default=12)
args.add_argument("--seconds", type=float, default=25)
args.add_argument("--zoom", type=float, default=0.05)
args = args.parse_args()
TRACE = os.path.join(os.environ["TEMP"], "ligma-trace.txt")
WATCH = "window.__drawn = []; (function drew(at) { window.__drawn.push(at); requestAnimationFrame(drew) })(performance.now())"
# Seconds between moves, less than a refresh of a fast screen, or they'd limit
# the frames there can be
STEP = 0.004
FULL = {"offline": False, "latency": 0, "downloadThroughput": -1, "uploadThroughput": -1}

page = cdp.Page()


def value(js):
    return page.send("Runtime.evaluate", {"expression": js, "returnByValue": True}).get("result", {}).get("result", {}).get("value")


def images():
    return sum(e["method"] == "Network.requestWillBeSent" and "/img/" in e["params"]["request"]["url"] for e in list(page.events))


def show(name, gaps):
    gaps = sorted(gaps) or [0]
    at = lambda share: gaps[min(len(gaps) - 1, int(len(gaps) * share))]
    print(f"{name:6} {len(gaps) / args.seconds:4.0f} frames/s, apart {at(.5):.0f} ms, 95% within {at(.95):.0f}, 99% within {at(.99):.0f}, at most {gaps[-1]:.0f}, {sum(gap > 50 for gap in gaps)} over 50")


start = os.path.getsize(TRACE)
page.send("Page.enable")
watch = page.send("Page.addScriptToEvaluateOnNewDocument", {"source": WATCH})["result"]["identifier"]
page.send("Network.enable", {"maxTotalBufferSize": 1000000, "maxResourceBufferSize": 1000})
page.send("Network.clearBrowserCache")
try:
    page.send("Page.reload")
    began = time.time()
    # Figma itself comes as fast as it can, and slowed from its first images
    while time.time() - began < 60 and not (images() > 5 and value("!!window.figma?.viewport")):
        time.sleep(0.05)
    page.send("Network.emulateNetworkConditions", {"offline": False, "latency": 20, "downloadThroughput": args.mbit * 125000, "uploadThroughput": -1})
    was = json.loads(value("JSON.stringify([figma.viewport.center, figma.viewport.zoom])"))
    x, y = json.loads(value("JSON.stringify([innerWidth / 2, innerHeight / 2])"))
    value(f"figma.viewport.zoom = {args.zoom}; 0")
    # Zoomed, all of the view's drawn anew once
    time.sleep(1)
    since = value("performance.timeOrigin + performance.now()")
    page.mouse("mouseMoved", x + 200, y)
    page.mouse("mousePressed", x + 200, y, "middle", 4, 1, wait=True)
    began, step = time.time(), 0
    while time.time() - began < args.seconds:
        angle = step * STEP / 0.9 * 2 * math.pi
        page.mouse("mouseMoved", x + 200 * math.cos(angle), y + 130 * math.sin(angle), "middle", 4)
        step += 1
        while time.time() < began + step * STEP:
            time.sleep(0.0004)
    page.mouse("mouseReleased", x + 200, y, "middle", 0, 1, wait=True)
    until = since + args.seconds * 1000
    drawn = json.loads(value("JSON.stringify(window.__drawn.map((at) => performance.timeOrigin + at))"))
    value(f"figma.viewport.center = {json.dumps(was[0])}; figma.viewport.zoom = {was[1]}; 0")
finally:
    page.send("Network.emulateNetworkConditions", FULL)
    page.send("Network.disable")
    page.send("Page.removeScriptToEvaluateOnNewDocument", {"identifier": watch})

shown, frames, changed, sent = [], 0, 0, 0
with open(TRACE, encoding="utf8", errors="replace") as trace:
    trace.seek(start)
    for line in trace:
        if m := re.search(r"frame \d+ came .* sent=([\d.]+)", line):
            sent = float(m[1])
        elif m := re.search(r"\sframe \d+ mode=\d+ new=(\d+)", line):
            if since <= sent <= until:
                frames += 1
                changed += int(m[1]) > 0
        elif m := re.search(r"\spresent seq=\d+ at=([\d.]+)", line):
            shown.append(float(m[1]))
within = lambda times: [b - a for a, b in zip(times, times[1:]) if since <= a and b <= until]
show("page", within(drawn))
show("Ligma", within(shown))
print(f"{changed} of the pan's {frames} frames had something changed")
# Handed the scene while Ligma draws it, Figma's renderer loads the file and
# its images as well, a gigabyte of GPU memory more
if value("!!(window.__ligmaHook?.workerScene || window.__ligmaHook?.freshWorkers) && !window.__ligmaHook.toWorker"):
    raise SystemExit("FAILED: Figma's own renderer loaded the file too")
