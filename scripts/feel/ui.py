# Helpers to look at and click Figma's UI by text, over CDP
import json, time
def find(p, text, sel="*"):
    # CSS boxes of visible elements whose own text or aria-label/title is `text`
    return p.eval("""
const want = %s, out = [];
for (const el of document.querySelectorAll(%s)) {
  const own = [...el.childNodes].filter(n => n.nodeType === 3).map(n => n.textContent.trim()).join(' ');
  const lab = el.getAttribute('aria-label') || el.getAttribute('title') || el.getAttribute('data-tooltip') || '';
  if (own === want || lab === want) { const r = el.getBoundingClientRect(); if (r.width && r.height) out.push([el.tagName, r.x, r.y, r.width, r.height, (el.className || '').toString().slice(0, 60), lab]); }
}
return out""" % (json.dumps(text), json.dumps(sel)))
def labels(p, area):
    # aria-labels of buttons in a CSS area
    x0, y0, x1, y1 = area
    return p.eval("""
const out = [];
for (const el of document.querySelectorAll('[aria-label],button,[role=button],[role=menuitem],[role=option]')) {
  const r = el.getBoundingClientRect();
  if (r.width && r.x >= %f && r.y >= %f && r.x <= %f && r.y <= %f) out.push([Math.round(r.x), Math.round(r.y), Math.round(r.width), Math.round(r.height), el.getAttribute('aria-label') || el.textContent.trim().slice(0, 40)]);
}
return out""" % (x0, y0, x1, y1))
def click(p, x, y):
    p.mouse("mouseMoved", x, y); time.sleep(0.05)
    p.mouse("mousePressed", x, y, "left", 1, 1); p.mouse("mouseReleased", x, y, "left", 0, 1)

def panel(p):
    # The right side panel, in CSS px: (left, 0, right, bottom)
    w, h = p.eval("return [innerWidth, innerHeight]")
    return (w - 253, 0, w, h)

def popups(p):
    # Where the panel's popups open, left of it
    w, h = p.eval("return [innerWidth, innerHeight]")
    return (w - 833, 0, w - 233, h)

def slider(p, name):
    # CSS box of the slider labelled `name`
    return p.eval("""for (const el of document.querySelectorAll('[role=slider][aria-label="%s"]')) { const b = el.getBoundingClientRect(); if (b.width) return [b.x, b.y, b.width, b.height]; } return null""" % name)
