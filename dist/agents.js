// AI tools as Ligma shows them, in the tab bar, its previews and in files,
// whose tabs run this before canvas.js (see src-tauri/src/mcp/mod.rs)
window.ligmaAgents ??= (() => {
  // Hue, saturation and lightness of the cursor, dark enough for white text.
  // Others get one by their name
  const COLORS = { claude: [16, 54, 46], codex: [160, 84, 28], cursor: [250, 55, 58], gemini: [221, 70, 52], "visual studio code": [205, 100, 38], windsurf: [174, 80, 27], antigravity: [268, 55, 54] };
  const HUES = [330, 205, 262, 28, 145, 190, 300];
  const colorOf = (name) => {
    const key = Object.keys(COLORS).find((one) => name.toLowerCase().startsWith(one));
    if (key) return COLORS[key];
    const sum = [...name].reduce((sum, letter) => sum + letter.codePointAt(0), 0);
    return [HUES[sum % HUES.length], 60, 42];
  };
  const cursor = (fill) =>
    `<svg xmlns="http://www.w3.org/2000/svg" width="18" height="20" viewBox="0 0 18 20" aria-hidden="true"><path d="M1.6 1.3 16 8.2c.8.4.7 1.5-.1 1.8l-5.7 1.8a1.5 1.5 0 0 0-.9.8l-2.7 5.4c-.4.8-1.6.7-1.8-.2L.5 2.3c-.1-.7.5-1.3 1.1-1z" fill="${fill}" stroke="#fff" stroke-width="1.25" stroke-linejoin="round"/></svg>`;
  // As a CSS image
  const cursorImage = (name) => {
    const [hue, saturation, lightness] = colorOf(name);
    return `url("data:image/svg+xml,${encodeURIComponent(cursor(`hsl(${hue} ${saturation}% ${lightness}%)`))}")`;
  };
  // What a tab says of `{ client, phase }`
  const says = ({ client, phase }) =>
    ({ asking: `${client} is asking you something`, working: `${client} is editing`, reading: `${client} is reading`, review: `${client}'s changes to review` })[phase];
  return { colorOf, cursor, cursorImage, says };
})();
