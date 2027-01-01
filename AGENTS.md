# AGENTS.md

## What this is

Ligma is a lightweight desktop app for Figma on macOS, Windows and Linux, built with Tauri 3. It opens figma.com in the system webview (WKWebView on macOS, WebView2 on Windows) instead of bundling a browser engine, and in Chromium through Electron on Linux, which has no system Chromium webview (the engine is picked in `engine` in `main.rs`), and adds tabs, Google sign-in, low memory use, color themes, plugins in the left rail, development plugins and Discord Rich Presence.

- `src-tauri/src/` is the app, one module per feature: `tabs.rs` the tabs, `split.rs` split view, `auth.rs` sign-in, `appearance.rs` themes, `interface_font.rs` the interface font, `new_home.rs` Ligma's home page and `home.rs` Figma's, `keyboard.rs` shortcuts, `settings.rs` the settings, `plugins.rs` the left rail and development plugins, `effects.rs` the effects library, `ai_actions.rs` the image bar with `background.rs`, `vectorize.rs`, `objects.rs`, `heal.rs` and `upscale.rs` its tools and `models.rs` what they run, `image_cache.rs` images kept on the disk, `presence.rs` and `discord_ipc.rs` Discord, `mcp_bridge.rs` and `mcp_clients.rs` AI tools through Figwright (its plugin code is vendored in `src-tauri/vendor/`), `updater.rs` updates. Each says at its top what it does
- Scripts that run in Figma's page are `PAGE_JS` in the module they're for, or a `.js` file beside it, and `tabs.rs` adds them. They look for things with `dom.js` and change Figma's own modules through `modules.rs`, see `docs/DEVELOPMENT.md`
- `wkwebview.rs`, `titlebar.rs` and `web_auth.rs` are macOS only, `webview2.rs`, `frame.rs` and `figma_scheme.rs` are Windows only, `electron.rs`, `x11.rs` and `desktop_entry.rs` are Linux only. Linux runs Ligma's own Tauri runtime for Electron, `src-tauri/runtime-electron/`, which starts Electron and drives its windows and pages from Rust (see its README)
- `dist/` holds Ligma's own pages: the tab bar (`index.html`), settings, menus, tab previews and prompts. `dist/themes.js` is the source of truth for themes
- `site/` is the project website, published to GitHub Pages from `main`
- `scripts/` holds the tests that aren't Rust's (`test-*.mjs`), the release notes, icon, graphics, memory measuring and worktree pruning scripts, `scripts/visual/` records and compares what the renderer's tests draw and `scripts/feel/` times it in the running app. `docs/` holds the feature, effects, memory and development docs
- `src-tauri/src/native_renderer/` is Ligma's own canvas renderer on Windows. After any change to it or to `src-tauri/vendor/vello*`, run `npm run test:renderer` and look at what it reports, see `docs/DEVELOPMENT.md`. Don't accept a changed picture without having looked at it. After a change to `page_hook.js`, `page.js`, `stats_panel.js`, `image_files.js`, `idle_worker.js`, `outlines.js` or `modules.rs`, run `npm run test:page` too, and `npm run test:images` where it's how images are handled. After a change to any other script that runs in Figma's page, run `npm run test:scripts`. After a change to `image_cache.js`, run `npm run test:image-cache`. After a change to how `effects.rs` makes an effect again as its original changes, run `npm run test:effects`
- `PRODUCT.md` describes the product, its users and its voice, read it before UI or copy changes
- Every release needs a `## <version> - <date>` section in `CHANGELOG.md`, the release workflow fails without it. See `docs/DEVELOPMENT.md` for releasing
- All three platforms are supported, keep `cfg(target_os = ...)` paths in step and don't break the other platforms' builds

## Conventions

- Comment only when it helps contributors understand non-obvious behavior
- Use scoped Conventional Commits, e.g. `fix(tabs): ...`, `feat(plugins): ...`, `chore(site): ...`
- Release commits are `chore(release): vX.Y.Z`
- Keep commit messages to the subject line, avoid commit bodies unless absolutely necessary, and keep them very short when used
- Never add co-author trailers, "Generated with" lines or any other AI or agent attribution to commits, PRs, issues or files. Commits and PRs carry no sign of an agent

## Branching

- Every feature or fix goes on its own branch, never straight onto `main`
- Before the first edit, branch from an up-to-date `main`: `git switch main && git pull && git switch -c feature/<short-slug>` (`fix/<short-slug>` for bug fixes)
- If you're already on a branch for the same work, keep using it. If it's for different work, ask before switching
- Commit to the branch and push it with `git push -u origin <branch>`. Open a PR against `main` only when asked, and don't merge it yourself
- Release commits and tags are the one exception: they're made on `main` after the feature branch has been merged
- After a merge or release, run `npm run prune -- --yes` to remove worktrees and local branches already on `main`. See `docs/DEVELOPMENT.md`

## Text Conventions

- Do not put periods at the end of comments
- Do not put periods at the end of user-facing strings, unless the string is more than one sentence long
