# How many elements the browser works out styles for as one's added to the
# page, as a comment pin coming into view is. A rule with :has() on any
# element had it do all 2,000, 15 ms and more, a hitch of a pan for each pin.
# Adds an empty element and takes it out, a few times, fails should that take
# in much more than the element, and says which rules of Ligma's took longest.
# Changes nothing in the file
import collections, json, sys, time
import cdp

TIMES = 6
OWN = ("ligma", "file-icon", "plus-icon", "gpu-view-content", "progress_bar--strokedLogo")

page = cdp.Page()

def trace(categories):
    page.events.clear()
    page.send("Tracing.start", {"categories": categories, "transferMode": "ReportEvents"})
    page.send("Runtime.evaluate", {"expression": """(() => {
      const host = document.querySelector('.gpu-view-content') ?? document.body;
      const key = document.querySelector('[data-onboarding-key]') ?? document.body;
      for (let i = 0; i < %d; i++) {
        const added = document.createElement('div');
        host.appendChild(added);
        key.checkVisibility();
        added.remove();
        key.checkVisibility();
      }
    })()""" % TIMES})
    page.send("Tracing.end")
    until = time.time() + 30
    while time.time() < until and not any(e["method"] == "Tracing.tracingComplete" for e in list(page.events)):
        time.sleep(0.1)
    return [x for e in list(page.events) if e["method"] == "Tracing.dataCollected" for x in e["params"]["value"]]

# How long each takes by itself, as counting by rule slows it several times
restyles = [x for x in trace("devtools.timeline") if x["name"] == "UpdateLayoutTree" and x.get("dur")]
whole = sorted((x["dur"] / 1000, x["args"].get("elementCount", 0)) for x in restyles)[-2 * TIMES:]
ms, elements = whole[len(whole) // 2]
print("%d elements in %.1f ms each" % (elements, ms))

rules = collections.Counter()
for event in trace("devtools.timeline,disabled-by-default-blink.debug"):
    if event["name"] == "SelectorStats":
        for rule in event["args"]["selector_stats"]["selector_timings"]:
            rules[rule["selector"]] += rule["elapsed (us)"] / 1000
total = sum(rules.values())
if not total:
    sys.exit("The browser gave no times by rule")
own = [(ms / total, rule) for rule, ms in rules.most_common() if any(part in rule for part in OWN)]
share = sum(part for part, _ in own)
print("Ligma's rules take %.1f%% of the time by rule" % (share * 100))
for part, rule in own[:6]:
    print("%5.1f%%  %s" % (part * 100, rule[:160]))
if elements > 100:
    sys.exit("FAILED: one element added has the browser restyle the page")
