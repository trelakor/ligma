# Vendored code

- `figwright/`: Figwright's plugin code, see `src/mcp_bridge.rs`
- `tauri-runtime-cef/` and `tauri-winit-gtk4/`: Tauri's CEF runtime (3.0.0-alpha.7) and its GTK 4 windowing (0.31.0-beta.3), as published, applied through `[patch.crates-io]` in `Cargo.toml`. Linux only. Ligma's changes are commits of their own on top, each a fix for upstream; once Tauri releases them, drop the copies and the patch:
  - The runtime gives windows on Linux what a frame does, as browsers there are X11 children GTK sees no events of (`src/platform/linux/frame.rs`): Tauri's drag regions move the window and maximize it on a double-click, through CEF's draggable regions, with the meaning Tauri's `drag.js` gives them, also in windows shown after they're made; undecorated resizable windows resize from their edges, with the resize cursors GTK has for its own window edges, from the cursor theme the desktop set for GTK; and the keyboard follows the focused browser (`CefFocusHandler`)
  - `on_pre_key_event` on the CEF webview builders: the key events before the page sees them, for an app's keyboard shortcuts, as WebView2's `AcceleratorKeyPressed`
  - `inner_position` is where the window's content is on screen, not only where it is in the window
  - `focusable(false)` on X11: the window never takes the keyboard, as GTK 4 keeps it from its popovers and tooltips, by leaving it to the app rather than the window manager (override-redirect)
  - The page load, title change and `eval_with_callback` callbacks run from the event loop, so they can call getters, which from CEF's message pump wait on themselves
  - A launch CEF hands to the running instance (its process singleton) exits, rather than failing to build
  - A webview's zoom (`set_zoom`) applies to every page it loads, from as the page loads, as in WebView2 and WKWebView, rather than to the page's host after the fact. Figma sets up its canvas text for the pixel ratio it starts with
  - Browsers are hidden while their window can't be seen, being hidden, not yet shown or minimized, as in CEF's own samples, and shown again as they were. Chromium otherwise keeps presenting into X11 windows that aren't viewable, which crashes Xwayland (24.1 and older with NVIDIA's explicit sync). `tauri-winit-gtk4` reports this through `WindowEvent::Occluded`
  - `tauri-winit-gtk4`: `set_size` resizes a window that can't be resized by the user on X11, where GTK holds it to its default size
  - `tauri-winit-gtk4`: a window shown after it was positioned, like a centered one built hidden, shows there on X11, rather than where GTK last placed it
