// The interface font picked in Settings > Appearance, for Ligma's own
// pages (src-tauri/src/interface_font.rs). It comes with the theme as
// `theme.font`, `{ family, css }`, or null for Inter. Pages start their
// font stacks with `var(--ligma-font, "Inter")`, and their regular weight
// with `var(--ligma-regular, 450)`: Inter's 450, which most fonts round up
// to 500, is 400 with another font. A Google font also needs its
// stylesheet
(() => {
  const style = document.createElement("style");
  // As in Figma's pages (`PAGE_JS` in appearance.rs), Inter's own OpenType
  // features in the page's rules (`cv11`), which would pick another font's,
  // are dropped. In copies after the page's, which then win over them
  const OWN_FEATURE = /^["'](?:ss|cv)\d\d["']/;
  const copies = () => {
    const out = [];
    const walk = (rules, wrap) => {
      for (const rule of rules) {
        if (rule instanceof CSSStyleRule) {
          const features = rule.style.fontFeatureSettings.split(",").map((feature) => feature.trim());
          if (!features.some((feature) => OWN_FEATURE.test(feature))) continue;
          const shared = features.filter((feature) => !OWN_FEATURE.test(feature)).join(", ") || "normal";
          out.push(wrap.reduceRight((inner, media) => `@media ${media} { ${inner} }`, `${rule.selectorText} { font-feature-settings: ${shared} }`));
        } else if (rule instanceof CSSMediaRule) walk(rule.cssRules, [...wrap, rule.media.mediaText]);
      }
    };
    for (const sheet of document.styleSheets) {
      if (sheet.ownerNode === style) continue;
      try {
        walk(sheet.cssRules, []);
      } catch {}
    }
    return out.join("\n");
  };
  window.ligmaFont = (font) => {
    const root = document.documentElement;
    const family = font?.family;
    root.toggleAttribute("data-ligma-font", !!family);
    if (family) {
      root.style.setProperty("--ligma-font", `"${family.replace(/[\\"]/g, "\\$&").replace(/[\n\r\f]/g, " ")}"`);
      root.style.setProperty("--ligma-regular", "400");
      style.textContent = copies();
      if (document.head.lastElementChild !== style) document.head.append(style);
    } else {
      root.style.removeProperty("--ligma-font");
      root.style.removeProperty("--ligma-regular");
      style.remove();
    }
    let link = document.getElementById("ligma-font-css");
    if (!font?.css) return link?.remove();
    if (!link) {
      link = Object.assign(document.createElement("link"), { id: "ligma-font-css", rel: "stylesheet" });
      document.head.append(link);
    }
    if (link.href !== font.css) link.href = font.css;
  };
})();
