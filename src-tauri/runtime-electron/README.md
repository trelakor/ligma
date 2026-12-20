# tauri-runtime-electron

A Tauri 3 runtime whose windows and webviews are Electron's, for Ligma on Linux. Linux has no system Chromium webview, and Electron's Chromium runs natively on Wayland, with frameless windows the desktop doesn't decorate.

The app's Rust stays the app: Tauri, its plugins, IPC and custom protocols work as with any runtime. Electron is a child process that only draws, started from the app's own process (`ElectronRuntime::init`), which waits for it.

## How it works

- `src/host.rs` starts Electron on the host app in `host/`, written to `$XDG_RUNTIME_DIR` on start. It's embedded in the runtime, so nothing besides Electron's own files has to be installed with the app
- fd 3 carries messages both ways, each an 8-byte header (JSON length, then body length, both u32 little-endian), the JSON and a body: commands, window and page events, protocol requests and their responses, and requests the runtime waits on (`Host::request`)
- fd 4 carries the questions Electron must have answered before it goes on: whether a page may navigate or open a window, and whether the app takes a key. Electron waits for the answer there
- `host/main.js` keeps the windows (`BaseWindow`) and webviews (`WebContentsView`). `host/preload.js` runs Tauri's initialization scripts in each frame before the page's own and gives pages `window.ipc`
- Window state (size, position, scale, maximized and so on) is kept in Rust as Electron reports it, so getters don't wait on Electron
- Custom schemes (`tauri://`, `ipc://`) go to the app's protocol handlers. Chromium leaves out the origin of a custom scheme's requests, which Tauri's IPC checks, so the host adds it

## Beyond Tauri's API

- `Electron` picks the executable, Chromium switches, the app's name, the desktop entry its windows belong to (their Wayland app ID) and the profile directory
- `Electron::webgl_fallback`: WebGL on the CPU (SwiftShader) where the GPU can't run it. Electron starts as usual and says whether pages have WebGL, and only if not is it started again, before any window, with `--enable-unsafe-swiftshader`, which Chromium no longer turns on itself. Machines whose GPU runs WebGL keep Chromium's default
- `ElectronWebviewAttributes::on_pre_key_event`: key events before the page has them, for the app's shortcuts
- `ElectronWebviewDispatcher::overlay_in`: draws a window inside another window, above its webviews, for popups. Wayland lets only the desktop place windows, so a popup window wouldn't show where the app puts it
- `ElectronWebviewDispatcher::pointer`: where the pointer is and which buttons are down. On Wayland that's where it last was over one of the app's pages, as no app may know where it is on screen. `buttons` has the buttons alone without waiting for Electron, for checking often
- `ElectronWebviewDispatcher::clip`: shows only a region of the page, rounded rects less others, as a shaped view would. Electron gives views no shape, so the page is masked and transparent elsewhere, and the pointer there goes on to the view beneath whose page is there, its cursor shown
- `ElectronWebviewAttributes::on_drag_drop`: drags of the app's own types over the page go to the app instead
- `ElectronWebviewDispatcher::devtools` and `capture`: the DevTools protocol, and an image of the page
- Rounded corners: Electron rounds a frameless window with a shadow, but not the pages over it, so they're in a view of the window's shape, which clips them

## Not supported

- `NewWindowResponse::Create`, a window the app makes for a page that opens one: denied, with a warning
- One theme for all pages: `set_theme` sets Chromium's, which every page's `prefers-color-scheme` follows
- `start_dragging` and `start_resize_dragging`: Tauri's drag regions move windows through CSS `app-region` instead (`host/drag.js`)
- Native window handles, which Electron keeps to itself

Electron's version is the one the app ships (see Ligma's `src-tauri/build.rs`). The sandbox is Chromium's own, except where it can't run (`sandbox_available` in `src/lib.rs`)
