# python t_names.py [figma file key]: the class names of Figma's that Ligma's
# scripts look for, and which of them Figma's page no longer has a style for,
# as after an update of theirs. Styles of parts not opened yet aren't loaded,
# so open what's missing before believing it. Only reads the page
import glob, os, re, sys
import cdp
src = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "src-tauri", "src")
names = {}
for path in glob.glob(src + "/**/*.rs", recursive=True) + glob.glob(src + "/**/*.js", recursive=True):
    for name in re.findall(r'class\*=\\?"([a-z_]+--[A-Za-z]*)', open(path, encoding="utf8").read()):
        names.setdefault(name, set()).add(os.path.basename(path))
p = cdp.Page(sys.argv[1] if len(sys.argv) > 1 else "figma.com/design")
sheets, unread, there = p.eval("""
const names = %r, there = new Set(); let unread = 0;
const read = (rules) => { for (const rule of rules) {
  if (rule.selectorText) for (const [name] of rule.selectorText.matchAll(/[a-z_]+--[\\w-]+/g)) there.add(name);
  if (rule.cssRules) read(rule.cssRules);
} };
for (const sheet of document.styleSheets) try { read(sheet.cssRules) } catch { unread++ }
return [document.styleSheets.length, unread, names.filter((name) => [...there].some((each) => each.startsWith(name)))];
""" % sorted(names))
print(f"{sheets} style sheets, {unread} that can't be read, {len(there)} of {len(names)} names found")
for name in sorted(set(names) - set(there)): print("missing", name, "in", ", ".join(sorted(names[name])))
