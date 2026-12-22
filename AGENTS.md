# AGENTS.md

## What this is

Ligma is a lightweight desktop app for Figma on macOS, Windows and Linux, built with Tauri 3. It opens figma.com in the system webview (WKWebView on macOS, WebView2 on Windows) instead of bundling a browser engine, and in Chromium through Electron on Linux, which has no system Chromium webview (the engine is picked in `engine` in `main.rs`), and adds tabs, Google sign-in, low memory use, color themes, plugins in the left rail, development plugins and Discord Rich Presence.

- `src-tauri/src/` is the app, one module per feature: `tabs.rs` the tabs, `auth.rs` sign-in, `appearance.rs` themes, `interface_font.rs` the interface font, `plugins.rs` the left rail and development plugins, `presence.rs` and `discord_ipc.rs` Discord, `mcp_bridge.rs` and `mcp_clients.rs` AI tools through Figwright (its plugin code is vendored in `src-tauri/vendor/`), `updater.rs` updates
- `wkwebview.rs`, `titlebar.rs`, `pressure.rs` and `web_auth.rs` are macOS only, `webview2.rs`, `frame.rs` and `figma_scheme.rs` are Windows only, `electron.rs`, `x11.rs` and `desktop_entry.rs` are Linux only. Linux runs Ligma's own Tauri runtime for Electron, `src-tauri/runtime-electron/`, which starts Electron and drives its windows and pages from Rust (see its README)
- `dist/` holds Ligma's own pages: the tab bar (`index.html`), settings, menus, tab previews and prompts. `dist/themes.js` is the source of truth for themes
- `site/` is the project website, published to GitHub Pages from `main`
- `scripts/` holds the release notes, Discord asset, memory measuring and worktree pruning scripts, `docs/` the feature, memory and development docs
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

## Settings Descriptions

Strict rule for every setting in `dist/settings.html` and `dist/keyboard.js`, new or changed: it has no description. Clarify the name first. Add one only if the name, its section heading and its control can't tell the user something they need, which must be one of:

- What an unfamiliar feature does, when no short name can say it
- A cost, side effect, requirement or limit too long for a label
- A safety or privacy risk, e.g. "Not sandboxed, so only import plugins you trust"
- How to use it, when nothing in the app shows how, e.g. a shortcut or gesture

A caveat that fits in a few words is a label (`.tag`) beside the name, not a description, e.g. "Reloads open files", "Slower in large files" or "macOS 14 or later".

A description that is allowed:

- Is one short sentence or fragment that fits on one line of the settings window, about 70 characters at most
- Never restates or rephrases the name, says what on or off obviously does, or explains how it works inside
- Never lists details the user will see on turning it on

Figma's own flags and shortcuts are exempt, as their text comes from figma-flags and Figma. Put words people may search for in `data-keywords`, not in a description. Before committing, remove each description you added and read the row without it: if it still makes sense, leave it out
