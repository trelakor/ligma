//! What Ligma's scripts look for in Figma's page, found once and kept as
//! the page changes. Several of them look for a picker, a bar or a panel
//! each time anything's added to the page, and mostly it isn't there: found
//! with `querySelector`, each look goes over the whole page

/// Runs in Figma tabs, before the features' own scripts. Sets
/// `window.__ligmaDom`:
///
/// - `find(selector)` is what `document.querySelector` would find right
///   then. `selector` may be a list, and may have `>`, but nothing else
///   that depends on other elements
/// - `changed(run)` runs `run` before the next frame each time elements come
///   or go anywhere in the page, once a frame. Returns what stops it
/// - `<body>` has `data-ligma-editor` while there's a canvas to edit on
/// - `moving()` is whether the view's on the move, when what can wait should:
///   a few milliseconds is a frame of a fast screen
/// - `canvas()` is the canvas Figma draws the file on
/// - `follow(key, run)` gives `run` a feature's settings, kept under `key` in
///   `localStorage`, as another tab changes them and as this one's shown
pub const PAGE_JS: &str = include_str!("dom.js");
