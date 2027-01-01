# python t_patches.py [figma file key]: which of Ligma's changes to Figma's
# modules found none to make in the page as it's open, as after an update of
# Figma's (see `landed` in modules.rs). Those for what's not been opened yet
# come later. Only reads the page
import sys
import cdp
p = cdp.Page(sys.argv[1] if len(sys.argv) > 1 else "figma.com/design")
patches = p.eval("return __ligmaModules.landed()")
gone = [each for each in patches if not each["took"]]
print(f"{len(patches) - len(gone)} of {len(patches)} changes made")
for each in gone: print("not made, though a module has its texts:" if each["matched"] else "no module has", each["patch"])
sys.exit(1 if gone else 0)
