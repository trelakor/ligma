# python t_writes.py <file key> <tab's name>: whether what Ligma writes to a
# file is what it means to, in Figma itself: layers carried over a split, a
# shadow following its original, and an effect left open by a closed tab put
# back. The file is only one to test in, open in one tab or none. Everything's
# made on two pages of its own, deleted after, and pasted from the page's own
# events, never the clipboard. Selects the tab it's in, and then the one that
# was selected. With effects off in Settings, or not in this build, that part of
# Ligma is added to the file's page from this checkout, and the page loaded
# again after. About two minutes, a line for each check, `BAD` where it's wrong
import itertools, json, os, re, sys, threading, time, websocket
import cdp

KEY, NAME = sys.argv[1:3]
PAGE = "__ligma writes check"

def connect(target):
    p = cdp.Page.__new__(cdp.Page)
    p.url, p.events, p.waiting = target["url"], [], {}
    p.ws = websocket.create_connection(target["webSocketDebuggerUrl"], suppress_origin=True, enable_multithread=True)
    p.ids, p.lock = itertools.count(1), threading.Lock()
    threading.Thread(target=p._read, daemon=True).start()
    return p

def pages(match):
    return [t for t in cdp.targets() if t["type"] == "page" and match(t["url"])]

bar = connect(pages(lambda url: url == "http://tauri.localhost/")[0])
def tabs(): return bar.eval("return [...document.querySelectorAll('.tab[data-id]')].map((n) => [Number(n.dataset.id), n.innerText.trim(), n.classList.contains('active')])")
def invoke(what, args=None): bar.eval(f"await window.__TAURI_INTERNALS__.invoke({json.dumps(what)}, {json.dumps(args or {})}); return 1")
def until(test, what, seconds=30):
    end = time.time() + seconds
    while time.time() < end:
        try:
            found = test()
            if found: return found
        except (StopIteration, RuntimeError, OSError): pass
        time.sleep(0.25)
    raise SystemExit(what)

failed = 0
def told(name, good, detail=""):
    global failed
    failed += good is False
    print(f"{'BAD ' if good is False else 'ok  ' if good else 'told'} {name}{': ' + detail if detail else ''}", flush=True)
short = lambda value: json.dumps(value, separators=(",", ":"))
# What `body` gives, or None where it throws, the rest still checked
def run(name, body):
    try: found = page.eval(body)
    except RuntimeError as error:
        said = json.loads(re.search(r'"description": ("(?:[^"\\]|\\.)*)', str(error))[1] + '"') if '"description"' in str(error) else str(error)
        return told(name, False, said.split("\n")[0][:160])
    if found is None: told(name, False, "no answer")
    return found

READY = "return !!(window.figma?.currentPage && figma.editorType === 'figma' && document.querySelector('.gpu-view-content canvas, canvas') && document.querySelector('input.focus-target') && window.__ligmaCarryIn)"

SETUP = r"""
const [name, title] = %s;
if (figma.root.name !== name) return "another file's open there";
const old = figma.root.children.filter((page) => page.name.startsWith(title));
const t = (window.__ligmaWrites = { page: figma.currentPage, selection: [...figma.currentPage.selection], center: { ...figma.viewport.center }, zoom: figma.viewport.zoom, undo: [], copied: 0 });
if (old.includes(t.page)) t.page = figma.root.children.find((page) => !old.includes(page));
if (!t.page) return "only this check's own pages are left in it";
// Should Figma go past the page's own copy event, nothing reaches the clipboard
for (const [on, what] of [[navigator.clipboard, "write"], [navigator.clipboard, "writeText"], [document, "execCommand"]]) {
  on[what] = () => (t.copied++, what === "execCommand" ? true : Promise.resolve());
  t.undo.push(() => delete on[what]);
}
t.wait = (ms) => new Promise((done) => setTimeout(done, ms));
t.until = async (test, ms) => { for (const end = performance.now() + ms; performance.now() < end; await t.wait(30)) if (test()) return true; return !!test(); };
t.show = async (page) => { try { await figma.setCurrentPageAsync(page); } catch { figma.currentPage = page; } };
t.a = figma.createPage(); t.a.name = title;
t.b = figma.createPage(); t.b.name = title + " 2";
await t.show(t.a);
for (const page of old) page.remove();
t.rect = (x, y, parent = figma.currentPage, w = 60, h = 40) => {
  const node = figma.createRectangle();
  parent.appendChild(node);
  node.x = x; node.y = y; node.resize(w, h);
  return node;
};
t.look = (x, y) => { figma.viewport.zoom = 1; figma.viewport.center = { x, y }; };
t.event = (type, data) => {
  const target = document.querySelector("input.focus-target");
  target.focus();
  return !target.dispatchEvent(new ClipboardEvent(type, { clipboardData: data, bubbles: true, cancelable: true }));
};
// What the page has that it hadn't, each frame it changes: ms and frame, the
// new layers not in a new one with what they're in, and how much is selected
t.watch = async (page, ms, enough = () => false) => {
  const had = new Set(page.findAll().map((node) => node.id));
  const start = performance.now();
  const log = [];
  let last = "";
  for (let frame = 0; performance.now() - start < ms; frame++) {
    const fresh = page.findAll((node) => !had.has(node.id) && (node.parent.type === "PAGE" || had.has(node.parent.id)));
    const selected = page.selection;
    const now = [fresh.map((node) => `${node.type} in ${node.parent.type}`).join(" + ") || "nothing new", `${selected.length} selected, ${selected.filter((node) => !had.has(node.id)).length} of them new`];
    if (JSON.stringify(now) !== last) log.push([Math.round(performance.now() - start), frame, ...now]);
    last = JSON.stringify(now);
    if (enough(fresh)) break;
    await new Promise(requestAnimationFrame);
  }
  return log;
};
t.html = (nodes) => {
  figma.currentPage.selection = nodes;
  const data = new DataTransfer();
  t.event("copy", data);
  return data.getData("text/html");
};
await t.wait(600);
return null;
"""

# Figma's own paste, as Ligma's carry sets it off
PASTE = r"""
const t = window.__ligmaWrites;
const from = [t.rect(-3000, 0), t.rect(-2900, 0), t.rect(-2800, 0)];
await t.wait(200);
const out = {};
for (const [what, count, framed] of [["one", 1, false], ["three", 3, true]]) {
  const html = t.html(from.slice(0, count));
  if (!html) return { error: "Figma put nothing in the copy event" };
  const [x, y] = [framed ? 3000 : 0, 0];
  t.look(x, y);
  if (framed) { const frame = figma.createFrame(); figma.currentPage.appendChild(frame); frame.resize(800, 600); frame.x = x - 400; frame.y = y - 300; }
  await t.wait(400);
  figma.currentPage.selection = [];
  const data = new DataTransfer();
  data.setData("text/html", html);
  data.setData("text/plain", "");
  const watching = t.watch(figma.currentPage, 2000);
  const handled = t.event("paste", data);
  out[what] = [handled ? "handled" : "not marked as handled", ...(await watching)];
}
t.htmlOfTwo = t.html(from.slice(0, 2));
out.copied = t.copied;
return out;
"""

# Ligma's, with another's layer put there right after
CARRY = r"""
const t = window.__ligmaWrites;
const how = %s;
const page = t.a;
await t.show(page);
t.look(6000 + (how === "keep" ? 0 : 1000), 0);
await t.wait(400);
const canvas = [...document.querySelectorAll("canvas")].map((each) => each.getBoundingClientRect()).sort((a, b) => b.width * b.height - a.width * a.height)[0];
const at = [canvas.left + canvas.width / 2 + 80, canvas.top + canvas.height / 2 + 40];
const had = new Set(page.children.map((node) => node.id));
const [hadB, center] = [t.b.children.length, { ...figma.viewport.center }];
const start = performance.now();
window.__ligmaCarryIn({ html: t.htmlOfTwo, offset: { x: -10, y: -10 }, count: 2, at });
if (how === "page") await t.show(t.b);
const theirs = t.rect(center.x - 300, 0, page);
let end = null, landed = 0;
for (let frame = 0; performance.now() - start < 5000 && end === null; frame++) {
  window.__ligmaCarryMove(...at);
  if (frame > 20) end = window.__ligmaCarryEnd(how !== "cancel");
  await new Promise(requestAnimationFrame);
}
await t.wait(300);
const fresh = page.children.filter((node) => !had.has(node.id) && node !== theirs && node.id !== theirs.id);
const spot = fresh.length && [Math.min(...fresh.map((node) => node.x)) - center.x, Math.min(...fresh.map((node) => node.y)) - center.y].map(Math.round);
const result = { end, ms: Math.round(performance.now() - start - 300), landed: fresh.length, spot, selected: page.selection.length, theirs: !theirs.removed, other: t.b.children.length - hadB };
await t.show(t.a);
return result;
"""

SHADOW = r"""
const t = window.__ligmaWrites;
await t.show(t.a);
t.look(9000, 0);
const touch = () => dispatchEvent(new Event("input"));
const sentinel = t.rect(8800, 200);
const source = t.rect(9000, 0);
const shadow = figma.createVector();
shadow.vectorPaths = [{ windingRule: "NONZERO", data: "M 0 0 L 60 0 L 60 40 L 0 40 Z" }];
shadow.x = 9020; shadow.y = 20;
const role = (node, value) => node.setSharedPluginData("ligma", "repeater-role", value);
role(source, "source"); role(shadow, "made");
const group = figma.group([shadow, source], t.a);
group.setSharedPluginData("ligma", "longShadow", JSON.stringify({ angle: 45, length: 120, color: "#000000", opacity: 30, fade: 100, follow: true, editable: true }));
figma.commitUndo();
// The user's own steps, which nothing here is to take back
for (let i = 0; i < 10; i++) { sentinel.name = `step ${i}`; figma.commitUndo(); }
const state = () => ({ ids: group.removed ? [] : group.children.filter((node) => node.getSharedPluginData("ligma", "repeater-role") === "made").map((node) => node.id), width: source.removed ? null : Math.round(source.width), step: sentinel.removed ? null : sentinel.name });
const start = performance.now();
const watch = async (ms, enough = () => false) => {
  const log = [];
  let last = "";
  for (const end = performance.now() + ms; performance.now() < end; await new Promise(requestAnimationFrame)) {
    const now = state();
    if (JSON.stringify(now) !== last) log.push([Math.round(performance.now() - start), now]);
    last = JSON.stringify(now);
    if (enough(now)) break;
  }
  return log;
};
figma.currentPage.selection = [source];
touch();
await t.wait(1600);
const on = !!document.querySelector("[data-ligma-effects-section]");
const first = state().ids;
const theirs = t.rect(9100, 0, group);
figma.commitUndo();
touch();
await t.wait(1600);
const beside = { step: state().step, theirs: !theirs.removed, ids: state().ids };
let undos = 0;
const undo = figma.triggerUndo;
try { figma.triggerUndo = () => (undos++, undo.call(figma)); if (figma.triggerUndo !== undo) t.undo.push(() => (figma.triggerUndo = undo)); } catch {}
const counted = figma.triggerUndo !== undo;
const before = state();
source.resize(90, 40);
figma.commitUndo();
touch();
const made = await watch(4000, (now) => now.ids.join() !== before.ids.join() && now.ids.length > 0);
await t.wait(500);
const after = state();
const keptBeside = !theirs.removed;
// Something else done after, undone by itself
sentinel.name = "step after";
figma.commitUndo();
await t.wait(500);
undo.call(figma);
touch();
await t.wait(1600);
const alike = state();
undo.call(figma);
touch();
const undone = await watch(3500);
return { on, first, beside, before, after, alike, made, undone, last: state(), keptBeside, undos: counted ? undos : null };
"""

# A shadow followed over steps on their own and some in quick succession, to be
# undone and done again a step at a time. Figma's own undo and redo from its menu
# are the same actions, run as its page runs them
STEPS = r"""
const t = window.__ligmaWrites;
await t.show(t.a);
t.look(9000, 2000);
const last = t.rect(8800, 2200), source = t.rect(9000, 2000);
const shadow = figma.createVector();
shadow.vectorPaths = [{ windingRule: "NONZERO", data: "M 0 0 L 60 0 L 60 40 L 0 40 Z" }];
shadow.x = 9020; shadow.y = 2020;
const role = (node, value) => node.setSharedPluginData("ligma", "repeater-role", value);
role(source, "source"); role(shadow, "made");
const group = figma.group([shadow, source], t.a);
group.setSharedPluginData("ligma", "longShadow", JSON.stringify({ angle: 45, length: 120, color: "#000000", opacity: 30, fade: 100, follow: true, editable: true }));
last.name = "first";
figma.commitUndo();
const ids = () => group.children.filter((node) => node.getSharedPluginData("ligma", "repeater-role") === "made").map((node) => node.id).join();
t.steps = () => group.removed || source.removed ? ["gone", "", ""] : [Math.round(source.width), ids(), last.name];
t.touch = () => dispatchEvent(new Event("input"));
figma.currentPage.selection = [source];
t.touch();
await t.wait(1600);
const seen = [t.steps()];
const slow = [];
for (const widths of [[90], [120], [130, 140, 150]]) {
  const was = ids();
  for (const width of widths) {
    source.resize(width, 40);
    figma.commitUndo();
    await t.wait(30);
    seen.push(t.steps());
  }
  t.touch();
  if (!(await t.until(() => ids() !== was && ids(), 5000))) slow.push(widths.at(-1));
  await t.wait(600);
  seen.push(t.steps());
}
last.name = "last";
figma.commitUndo();
await t.wait(300);
seen.push(t.steps());
const modules = { heard: [], run: null };
window.__ligmaModules?.look((text, id, require) => {
  const pick = (test) => Object.values(require(id)).find((value) => typeof value === "function" && test(Function.prototype.toString.call(value)));
  if (text.includes("undoRedoListener threw")) t.undo.push(pick((it) => /\.add\(([\w$]+)\)[^]*\.delete\(\1\)/.test(it))((how) => modules.heard.push(how)));
  if (text.includes('source:"cpp"') && text.includes(".reportUnregisteredTrigger(") && text.includes("triggerAction(")) modules.run = pick((it) => it.includes("reportUnregisteredTrigger"));
}).now();
t.modules = modules;
return { seen, slow, on: !!document.querySelector("[data-ligma-effects-section]"), hears: t.undo.length, runs: !!modules.run };
"""
STEP = r"""
const t = window.__ligmaWrites;
const how = %s;
t.modules.heard.length = 0;
if (how) {
  for (const type of ["pointerdown", "pointerup"]) document.body.dispatchEvent(new PointerEvent(type, { bubbles: true }));
  t.modules.run(how, { source: "menu" });
}
else document.querySelector("input.focus-target").focus();
return null;
"""
STEPPED = r"""
const t = window.__ligmaWrites;
await t.wait(%s);
return { now: t.steps(), heard: [...t.modules.heard] };
"""

# What a tab closed with a new Long Shadow open leaves, put back as the tab's
# shown again
LEFT = r"""
const t = window.__ligmaWrites;
if (!window.__ligmaUnfinished) return { absent: true };
const key = /^\/(?:design|file)\/(\w+)(?:\/branch\/(\w+))?/.exec(location.pathname);
const source = t.rect(12000, 0), made = t.rect(12020, 20), loader = t.rect(212000, 0);
made.setSharedPluginData("ligma", "repeater-role", "made");
const wrap = figma.group([made, source], t.a);
source.visible = false;
await t.wait(200);
const entry = `ligma-unfinished:${key[2] ?? key[1]}:check:0`;
localStorage.setItem(entry, JSON.stringify({ holder: wrap.id, wrapped: true, made: [], layers: [{ id: source.id, visible: true }], temp: [loader.id] }));
t.undo.push(() => localStorage.removeItem(entry));
document.dispatchEvent(new Event("visibilitychange"));
const seen = await t.until(() => localStorage.getItem(entry) === null, 8000);
return { seen, source: !source.removed && source.visible && source.parent === t.a, made: made.removed, wrap: wrap.removed, loader: loader.removed };
"""

# What Figma says of who made a layer, and of other pages' selections. Only
# whether ids match, never whose they are
ORIGIN = r"""
const t = window.__ligmaWrites;
await t.show(t.a);
const tell = (run) => { try { return run(); } catch (error) { return `throws: ${String(error?.message ?? error).slice(0, 90)}`; } };
const said = { nodechange: [], documentchange: [] };
const hear = (into) => ({ nodeChanges, documentChanges }) => { for (const each of nodeChanges ?? documentChanges) into.push(`${each.type} ${each.origin}`); };
const [onNode, onDocument] = [hear(said.nodechange), hear(said.documentchange)];
const on = { nodechange: tell(() => (t.a.on("nodechange", onNode), "on")), documentchange: tell(() => (figma.on("documentchange", onDocument), "on")) };
const node = t.rect(15000, 0);
await t.wait(400);
node.resize(70, 40);
t.look(15000, 0);
const had = new Set(t.a.children.map((each) => each.id));
figma.currentPage.selection = [];
const data = new DataTransfer();
data.setData("text/html", t.htmlOfTwo);
data.setData("text/plain", "");
t.event("paste", data);
await t.wait(1500);
tell(() => t.a.off("nodechange", onNode));
tell(() => figma.off("documentchange", onDocument));
const pasted = t.a.findAll((each) => !had.has(each.id));
const session = (each) => Number(each.id.split(":")[0]);
const names = new Set();
for (let at = node; at && at !== Object.prototype; at = Object.getPrototypeOf(at)) for (const name of Object.getOwnPropertyNames(at)) if (/creat|user|author|owner|session/i.test(name)) names.add(name);
const mine = tell(() => figma.currentUser?.sessionId ?? null);
const other = t.rect(0, 0, t.b);
return {
  on, said: Object.fromEntries(Object.entries(said).map(([name, all]) => [name, [...new Set(all)]])), names: [...names],
  session: typeof mine === "number" ? { made: session(node) === mine, pasted: pasted.length ? pasted.every((each) => session(each) === mine) : null } : mine,
  alike: pasted.length ? pasted.every((each) => session(each) === session(node)) : null,
  active: tell(() => figma.activeUsers.length),
  alone: tell(() => window.__ligmaAlone?.() ?? null),
  selecting: tell(() => ((figma.currentPage.selection = [other]), "takes it")),
  elsewhere: tell(() => ((t.b.selection = [other]), t.b.selection.length === 1 ? "takes it" : "says it did, has none")),
};
"""

CLEAN = r"""
const t = window.__ligmaWrites;
if (!t) return null;
delete window.__ligmaWrites;
const wrong = [];
const run = async (what) => { try { await what(); } catch (error) { wrong.push(String(error?.message ?? error).slice(0, 120)); } };
for (const undo of t.undo.reverse()) await run(undo);
if (t.show) await run(() => t.show(t.page));
await run(() => (t.page.selection = t.selection.filter((node) => !node.removed)));
await run(() => { figma.viewport.zoom = t.zoom; figma.viewport.center = t.center; });
for (const page of [t.a, t.b]) if (page && !page.removed) await run(() => page.remove());
const left = figma.root.children.filter((page) => page.name.startsWith(%s)).length;
return left || wrong.length ? `${left} of its pages left, ${wrong.join(", ")}` : null;
"""

# A layer held as Ligma's scripts do while a plugin's run puts another API in
# place of the one it's from, and what's been asked of it. Only looks
RENEWED = r"""
if (!window.__ligmaFigma) return { absent: true };
const host = (%s)();
if (!host?.isConsole()) return null;
const had = window.figma;
const figma = window.__ligmaFigma();
const page = figma.currentPage;
const node = page.children[0] ?? page;
const { id } = node;
const small = { format: "PNG", constraint: { type: "WIDTH", value: 16 } };
const outcome = (what) => {
  let asked;
  try { asked = what(); } catch (error) { asked = Promise.reject(error); }
  return Promise.race([asked.then(() => "answered", (error) => "threw " + String(error?.message ?? error).slice(0, 80)), new Promise((done) => setTimeout(done, 10000, "never answered"))]);
};
const under = outcome(() => node.exportAsync(small));
host.close();
host.reset();
const read = outcome(async () => { if (node.id !== id || !node.type || node.removed !== false) throw new Error("read wrong"); });
const same = outcome(async () => { if ((page.children[0] ?? page) !== node || figma.getNodeById(id) !== node) throw new Error("another object"); });
const [asked, picture, found, was, kept] = await Promise.all([under, outcome(() => node.exportAsync(small)), outcome(() => figma.getNodeByIdAsync(id)), read, same]);
return { another: window.figma !== had, "its picture, asked for before": asked, "after": picture, "a layer by its ID": found, "read": was, "the same layer": kept };
"""

was = next((t[0] for t in tabs() if t[2]), None)
opened = page = None
added = []
try:
    there = pages(lambda url: f"/{KEY}" in url)
    if len(there) > 1: raise SystemExit("The file's open in more than one tab, close all but one")
    if not there:
        had = {t[0] for t in tabs()}
        invoke("open_new_tab")
        # Not till the launcher's there: sent on before that, it stays blank.
        # The tab bar may not have the tab till it's sent on
        home = until(lambda: next(p for p in map(connect, pages(lambda url: "ligma-home" in url)) if p.eval("return document.readyState === 'complete' && !!window.__ligmaLaunch")), "The new tab never loaded")
        home.send("Page.navigate", {"url": f"https://www.figma.com/design/{KEY}"})
        opened = until(lambda: next(t[0] for t in tabs() if t[0] not in had), "The new tab never got into the tab bar")
        until(lambda: pages(lambda url: f"/{KEY}" in url), "The file never opened")
    else:
        tab = [t[0] for t in tabs() if t[1] == NAME]
        if len(tab) != 1: raise SystemExit(f"{len(tab)} tabs have that name, not one")
        invoke("select_tab", {"id": tab[0]})
    page = connect(pages(lambda url: f"/{KEY}" in url)[0])
    until(lambda: page.eval(READY), "The file never loaded, or can't be edited", 60)
    time.sleep(1.5)
    page.send("Emulation.setFocusEmulationEnabled", {"enabled": True})
    refused = page.eval(SETUP % json.dumps([NAME, PAGE]))
    if refused: raise SystemExit(refused)
    # On in this page alone, as what's told to other tabs is only by Ligma
    # itself. Newer than any setting it could be told of
    for name, there in (("unfinished", "__ligmaUnfinished"), ("effects", "__ligmaEffects")):
        if page.eval(f"return !!window.{there}"): continue
        source = open(os.path.join(os.path.dirname(os.path.abspath(cdp.__file__)), "../../src-tauri/src", name + ".rs"), encoding="utf8").read()
        script = re.search(r'const PAGE_JS: &str = r(#+)"(.*?)"\1;', source, re.S)[2].replace("__LIGMA_EFFECTS__", '{"on":true,"rev":9e15}')
        said = page.send("Runtime.evaluate", {"expression": script}).get("result", {})
        added.append(name)
        if "exceptionDetails" in said: told(f"{name} added to the page", False, said["exceptionDetails"]["text"])
    if added: told("added to the page", None, ", ".join(added))

    pasted = run("paste", PASTE)
    if pasted and "error" in pasted: told("paste", False, pasted["error"])
    elif pasted:
        for what, count in (("one", 1), ("three", 3)):
            log = pasted[what]
            last = log[-1] if len(log) > 1 else [0, 0, "nothing new", ""]
            told(f"{what} pasted, {'over a frame' if count == 3 else 'on the canvas'}", last[2].count(" in ") == count and last[3] == f"{count} selected, {count} of them new", short(log))
        told("the clipboard's left alone", pasted["copied"] == 0, f"asked to write {pasted['copied']} times, all kept from it")
        for how, name in (("keep", "carried over"), ("cancel", "carried back"), ("page", "carried over, another page shown")):
            r = run(name, CARRY % json.dumps(how))
            if not r: continue
            wanted = 0 if how == "cancel" else 2
            # With another page shown it's on whichever Figma pasted into, and
            # known to be. Not known to be, there's none of it
            good = r["theirs"] and (r["landed"] + r["other"] == (2 if r["end"] else 0) if how == "page" else r["landed"] == wanted and r["other"] == 0 and r["end"] is (how == "keep"))
            told(name, good, short(r))
    r = run("shadow", SHADOW)
    if r and not r["on"]: told("shadow", False if "effects" in added else None, "effects are off in the page, so nothing's followed")
    elif r:
        old, new = r["before"]["ids"], r["after"]["ids"]
        told("a layer put beside a shadow", r["beside"]["theirs"] and r["beside"]["step"] == "step 9" and r["beside"]["ids"] == r["first"], short(r["beside"]))
        told("what's done after it undone by itself", r["alike"] == r["after"], f"{short(r['after'])} to {short(r['alike'])}")
        told("a shadow made again", bool(new) and not set(new) & set(old) and r["after"]["step"] == "step 9" and r["keptBeside"], f"{short(old)} to {short(new)}, {short(r['made'])}")
        told("undone once", r["last"]["width"] == 60 and r["last"]["step"] == "step 9" and len(r["last"]["ids"]) == len(old), f"{short(r['undone'])}, undone by Ligma {'?' if r['undos'] is None else r['undos']} times")
    r = run("steps", STEPS)
    if r and r["on"]:
        seen, top = r["seen"], r["seen"][-1]
        told("a shadow made for each of the steps", not r["slow"], short(r["slow"] or seen))
        shadows = {each[1] for each in seen}
        # Steps till it's at `end`, and those that left a shadow there never was,
        # which leaves nothing to be done again
        def go(how, end, menu):
            went, new, heard = [], [], []
            while len(went) < len(seen) + 3 and (went or [None])[-1] != end:
                page.eval(STEP % json.dumps(how if menu else None))
                if not menu: page.key("Z" if how == "redo" else "z", "KeyZ", 90, 10 if how == "redo" else 2)
                it = page.eval(STEPPED % 1400)
                if went and it["now"] == went[-1] and not it["heard"]: break
                went.append(it["now"])
                heard += it["heard"]
                if it["now"][1] not in shadows: new.append(it["now"])
            return went, new, heard
        for name, menu in (("by keys", False), ("from Figma's menu", True)):
            if menu and not r["runs"]:
                told(f"undone and done again {name}", None, "its actions weren't found")
                continue
            for how, end in (("undo", seen[0]), ("redo", top)):
                went, new, heard = go(how, end, menu)
                told(f"{'undone' if how == 'undo' else 'done again'} a step at a time {name}", bool(went) and went[-1] == end and not new, short(went))
                told("  told of by Figma", how in heard, f"{len(heard)} times" if heard else "never")
                if not went or went[-1] != end: break
            else: continue
            break
    r = run("what a closed tab left", LEFT)
    if r: told("what a closed tab left", None if "absent" in r else all(r.values()), "not in this build" if "absent" in r else short(r))
    r = run("who made a layer", ORIGIN) or {}
    if r: told("changes heard", None, short({key: r.get(key) for key in ("on", "said")}))
    if r: told("who made a layer", None, short({key: r.get(key) for key in ("names", "session", "alike", "active", "alone")}))
    if r: told("another page's layer selected", None, short({"there": r.get("elsewhere"), "on the page shown": r.get("selecting")}))
finally:
    if page:
        try:
            wrong = page.eval(CLEAN % json.dumps(PAGE))
            page.send("Emulation.setFocusEmulationEnabled", {"enabled": False})
            print(f"CLEAN UP BY HAND: {wrong}" if wrong else "cleaned up", flush=True)
        except Exception as error:
            print(f"CLEAN UP BY HAND: pages named {PAGE} may be left, {type(error).__name__}", flush=True)
        # Last, as what's above holds layers itself
        try:
            source = open(os.path.join(os.path.dirname(os.path.abspath(cdp.__file__)), "../../src-tauri/src/plugins.rs"), encoding="utf8").read()
            r = page.eval(RENEWED % re.search(r'const FIND_HOST_JS: &str = r#"(.*?)"#;', source, re.S)[1])
            told("a layer held while a plugin's run", None if not r or "absent" in r else all(value in (True, "answered") for value in r.values()), "not in this build" if r and "absent" in r else short(r))
        except Exception as error: told("a layer held while a plugin's run", False, f"{type(error).__name__}")
        # Saved before it's closed
        time.sleep(4)
        # Without what was added, as Ligma has it
        if added and not opened: page.fire("Page.reload")
    if opened: invoke("close_tab", {"id": opened})
    if was: invoke("select_tab", {"id": was})
print(f"{failed} wrong" if failed else "nothing wrong")
sys.exit(1 if failed else 0)
