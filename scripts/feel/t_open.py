# What opening a file costs: reloads the one open, with its images coming as
# slowly as `--mbit` has them, as a file of thousands does on any connection.
# Needs Ligma started with -Trace, and changes nothing in the file. Prints
# how many frames Figma handed over with something changed and the longest
# its page was held up, what of Ligma's drawing took over 50 ms, and how the
# images it draws were had. Run twice, the second has them all from disk:
#
#   python scripts/feel/t_open.py --mbit 5 --seconds 60
import argparse, json, os, re, time
import cdp

args = argparse.ArgumentParser()
args.add_argument("--mbit", type=float, default=5)
args.add_argument("--seconds", type=float, default=60)
args = args.parse_args()
TRACE = os.path.join(os.environ["TEMP"], "ligma-trace.txt")
WATCH = "window.__held = []; new PerformanceObserver((l) => { for (const e of l.getEntries()) window.__held.push([e.startTime, e.duration]) }).observe({ type: 'long-animation-frame', buffered: true })"
LINE = re.compile(r"\s*([\d.]+)\s+(.*)")
FRAME = re.compile(r"frame \d+ mode=\d+ new=(\d+)")

def trace(start):
    with open(TRACE, encoding="utf8", errors="replace") as f:
        f.seek(start)
        return [(float(m[1]) / 1000, m[2]) for m in map(LINE.match, f) if m]

page = cdp.Page()
start = os.path.getsize(TRACE)
page.send("Page.enable")
watch = page.send("Page.addScriptToEvaluateOnNewDocument", {"source": WATCH})["result"]["identifier"]
page.send("Network.enable", {"maxTotalBufferSize": 1000000, "maxResourceBufferSize": 1000})
page.send("Network.setCacheDisabled", {"cacheDisabled": True})
began = time.time()
try:
    page.send("Page.reload")
    # Figma itself comes as fast as it can, and slowed from its first frame
    while time.time() - began < 60 and not any((m := FRAME.match(said)) and int(m[1]) for _, said in trace(start)):
        time.sleep(0.2)
    page.send("Network.emulateNetworkConditions", {"offline": False, "latency": 20, "downloadThroughput": args.mbit * 125000, "uploadThroughput": -1})
    opened = time.time() - began
    time.sleep(args.seconds)
    held = json.loads(page.send("Runtime.evaluate", {"expression": "JSON.stringify(window.__held)", "returnByValue": True})["result"]["result"]["value"])
finally:
    page.send("Network.emulateNetworkConditions", {"offline": False, "latency": 0, "downloadThroughput": -1, "uploadThroughput": -1})
    page.send("Network.setCacheDisabled", {"cacheDisabled": False})
    page.send("Network.disable")
    page.send("Page.removeScriptToEvaluateOnNewDocument", {"identifier": watch})

lines = trace(start)
frames = [(at, int(m[1])) for at, said in lines if (m := FRAME.match(said)) and int(m[1])]
if not frames:
    raise SystemExit("no frames came: is Ligma's renderer on, started with -Trace?")
first = frames[0][0]
passes = [int(m[1]) for at, said in lines if at >= first and (m := re.match(r"slow render pass (\d+)", said))]
read = [int(m[1]) for _, said in lines if (m := re.search(r"image \w+ read, the job started after \d+ ms, read after (\d+)", said))]
disk = sum("read from disk" in said for _, said in lines)
asked = [e["params"]["request"]["url"] for e in list(page.events) if e["method"] == "Network.requestWillBeSent"]
held = [ms for at, ms in held if at > 4000]
print(f"first frame       {opened:.1f} s after the reload")
print(f"frames changed    {len(frames)}, the last {frames[-1][0] - first:.0f} s after the first, {sum(n for _, n in frames)} nodes")
print(f"page held up      {sum(held) / 1000:.1f} s in all, {max(held or [0]):.0f} ms at most")
print(f"passes over 50 ms {sum(ms > 50 for ms in passes)}, {max(passes or [0])} ms at most")
print(f"images            {len(read)} read through the page{f', {sum(read) / len(read):.0f} ms each' if read else ''}, {disk} originals from disk")
print(f"Figma's downloads {sum('/img/' in url and '__ligma_native' not in url for url in asked)}, and {sum('__ligma_native' in url and '/o-' in url for url in asked)} answered by Ligma")
