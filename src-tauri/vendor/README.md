# Vendored code

- `figwright/`: Figwright's plugin code, see `src/mcp_bridge.rs`
- `tauri-runtime-cef/` and `tauri-winit-gtk4/`: Tauri's CEF runtime (3.0.0-alpha.7) and its GTK 4 windowing (0.31.0-beta.3), as published, applied through `[patch.crates-io]` in `Cargo.toml`. Linux only. Ligma's changes are commits of their own on top, each a fix for upstream; once Tauri releases them, drop the copies and the patch
