# python t_layers.py: what each frame of a pan costs Figma's page in Chrome,
# at a few zooms round the view, which is put back after. Nothing's drawn or
# changed in the file. The numbers go up to twice as high while other programs
# keep the processor busy, so compare runs made one after the other. Fails
# where telling the page's layers apart takes long, as when each row of an
# expanded group had several, 6 ms and more (see rows.js)
import collections, ctypes, json, math, sys, time
import cdp

# Moves sent every 4 ms, which Windows would otherwise let go of in bursts
# 15 ms apart
ctypes.windll.winmm.timeBeginPeriod(1)

SECONDS = 0.8
STAGES = ("Layerize", "UpdateLayoutTree", "HitTest", "PrePaint", "Paint")
MOST = 3

p = cdp.Page("figma.com/design")


def value(js):
    return p.send("Runtime.evaluate", {"expression": js, "returnByValue": True})["result"]["result"].get("value")


def pan(x, y):
    """Round in circles with the middle button, as fast as a mouse"""
    p.events.clear()
    p.send("Tracing.start", {"transferMode": "ReportEvents", "traceConfig": {"includedCategories": ["devtools.timeline"], "excludedCategories": ["*"]}})
    p.mouse("mouseMoved", x + 200, y)
    p.mouse("mousePressed", x + 200, y, "middle", 4, 1, wait=True)
    began, step = time.time(), 0
    while time.time() - began < SECONDS:
        angle = step * 0.004 / 0.45 * 2 * math.pi
        p.mouse("mouseMoved", x + 200 * math.cos(angle), y + 130 * math.sin(angle), "middle", 4)
        step += 1
        while time.time() < began + step * 0.004:
            time.sleep(0.0004)
    p.mouse("mouseReleased", x + 200, y, "middle", 0, 1, wait=True)
    p.send("Tracing.end")
    ended = time.time()
    while time.time() - ended < 15 and not any(m["method"] == "Tracing.tracingComplete" for m in p.events):
        time.sleep(0.05)
    took, count = collections.Counter(), collections.Counter()
    for message in p.events:
        if message["method"] != "Tracing.dataCollected":
            continue
        for event in message["params"]["value"]:
            if event.get("ph") == "X" and event["name"] in STAGES:
                took[event["name"]] += event.get("dur", 0) / 1000
                count[event["name"]] += 1
    frames = max(1, count["Layerize"])
    return frames / SECONDS, {stage: took[stage] / frames for stage in STAGES}


was = json.loads(value("JSON.stringify([figma.viewport.center, figma.viewport.zoom])"))
x, y = json.loads(value("JSON.stringify([innerWidth / 2, innerHeight / 2])"))
try:
    layerize = []
    for zoom in sorted({0.02, 0.05, 0.2, 1, was[1]}):
        value(f"figma.viewport.zoom = {zoom}; figma.viewport.center = {json.dumps(was[0])}; 0")
        time.sleep(1.2)
        rate, stages = pan(x, y)
        layerize.append(stages["Layerize"])
        print(f"zoom {zoom:<7.4g} {rate:4.0f} frames/s, ms a frame: " + ", ".join(f"{stage} {ms:.2f}" for stage, ms in stages.items()), flush=True)
finally:
    value(f"figma.viewport.center = {json.dumps(was[0])}; figma.viewport.zoom = {was[1]}; 0")

# The least, as whatever else runs only makes it longer
if min(layerize) > MOST:
    sys.exit(f"FAILED: {min(layerize):.1f} ms a frame at best to tell the page's layers apart")
