// The interface font picked in Settings > Appearance, for Ligma's own
// pages (src-tauri/src/interface_font.rs). It comes with the theme as
// `theme.font`, `{ family, css }`, or null for Inter. Pages start their
// font stacks with `var(--ligma-font, "Inter")`; a Google font also needs
// its stylesheet. Inter's character variants (`cv11`) would pick another
// font's, so they're off with it
(() => {
  const style = document.createElement("style");
  style.textContent = ":root[data-ligma-font] body { font-feature-settings: normal; }";
  document.head.append(style);
  window.ligmaFont = (font) => {
    const root = document.documentElement;
    const family = font?.family;
    root.toggleAttribute("data-ligma-font", !!family);
    if (family) root.style.setProperty("--ligma-font", `"${family.replace(/[\\"]/g, "\\$&").replace(/[\n\r\f]/g, " ")}"`);
    else root.style.removeProperty("--ligma-font");
    let link = document.getElementById("ligma-font-css");
    if (!font?.css) return link?.remove();
    if (!link) {
      link = Object.assign(document.createElement("link"), { id: "ligma-font-css", rel: "stylesheet" });
      document.head.append(link);
    }
    if (link.href !== font.css) link.href = font.css;
  };
})();
