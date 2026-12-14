# Vendored code

- `figwright/`: Figwright's plugin code, see `src/mcp_bridge.rs`
- `tauri-runtime-cef/` and `tauri-winit-gtk4/`: Tauri's CEF runtime (3.0.0-alpha.7) and its GTK 4 windowing (0.31.0-beta.3), as published, applied through `[patch.crates-io]` in `Cargo.toml`. Linux only. Ligma's changes are commits of their own on top, each a fix for upstream; once Tauri releases them, drop the copies and the patch:
  - Pages on Linux are rendered off screen into GTK widgets (`src/platform/linux/view.rs`), so windows are native Wayland or X11 windows, whichever GTK opens, and Chromium never presents into windows of its own. Xwayland crashes (24.1 and older with NVIDIA's explicit sync) when Chromium presents into X11 windows that aren't viewable. The views take GTK's input and pass it to CEF, Tauri's drag regions move the window and maximize it on a double-click, through CEF's draggable regions, with the meaning Tauri's `drag.js` gives them, and the keyboard follows the focused browser (`CefFocusHandler`)
  - A page's file choosers, its `alert`, `confirm`, `prompt` and question before it unloads, and its context menus are GTK's on Linux (`src/platform/linux/file_dialog.rs`, `js_dialog.rs` and `context_menu.rs`), through CEF's `CefDialogHandler`, `CefJSDialogHandler` and `run_context_menu`. Chromium has no toolkit to show its own with, running headless, so none of them appeared. The file chooser is the desktop's own, through its portal
  - `on_pre_key_event` on the CEF webview builders: the key events before the page sees them, for an app's keyboard shortcuts, as WebView2's `AcceleratorKeyPressed`
  - `inner_position` is where the window's content is on screen, not only where it is in the window
  - `focusable(false)` on X11: the window never takes the keyboard, as GTK 4 keeps it from its popovers and tooltips, by leaving it to the app rather than the window manager (override-redirect)
  - The page load, title change and `eval_with_callback` callbacks run from the event loop, so they can call getters, which from CEF's message pump wait on themselves
  - A launch CEF hands to the running instance (its process singleton) exits, rather than failing to build
  - A webview's zoom (`set_zoom`) applies to every page it loads, from as the page loads, as in WebView2 and WKWebView, rather than to the page's host after the fact. Figma sets up its canvas text for the pixel ratio it starts with
  - Browsers are hidden while their window can't be seen, being hidden, not yet shown or minimized, as in CEF's own samples, and shown again as they were. `tauri-winit-gtk4` reports this through `WindowEvent::Occluded`
  - `tauri-winit-gtk4`: `set_size` resizes a window that can't be resized by the user on X11, where GTK holds it to its default size
  - `tauri-winit-gtk4`: a window shown after it was positioned, like a centered one built hidden, shows there on X11, rather than where GTK last placed it
