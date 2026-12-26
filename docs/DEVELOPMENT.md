# Development

## Requirements

- [Rust](https://rustup.rs) (stable)
- Node.js, for the Tauri CLI and, on Linux, Electron, which `npm install` downloads
- On Linux, D-Bus's and OpenSSL's development packages. On Fedora: `sudo dnf install dbus-devel openssl-devel`. On Ubuntu: `sudo apt install libdbus-1-dev libssl-dev pkg-config`

## Build and run

```sh
npm install
npm run dev     # debug build, opens the app
npm run build   # release bundle in src-tauri/target/release/bundle/
```

On Linux, `npm run build -- --bundles appimage,deb,rpm,pacman` builds the Linux packages, as `tauri.conf.json` lists only the macOS and Windows ones, the same as the release workflow. The pacman bundle is a PKGBUILD and an archive of the files it packages: `makepkg` in `src-tauri/target/release/bundle/pacman` makes the `.pkg.tar.zst`, as the release workflow's `pacman` job does on Arch. Without the update signing key, add `--config '{"bundle":{"createUpdaterArtifacts":false}}'`. Ligma's windows on Linux are Electron's, the version `package.json` pins, which the build copies into Ligma's resources (`copy_electron` in `src-tauri/build.rs`). `LIGMA_ELECTRON_DIST` builds with another copy of the same version, and `TAURI_ELECTRON_PATH` runs Ligma with another Electron

The macOS icon is `assets/Ligma.icon`, an Icon Composer document, so it follows macOS 26's dark, tinted and clear icon styles. Edit it in Icon Composer (Xcode 26 or later, in Xcode > Open Developer Tool). The Windows icon is `assets/icon-windows.png`. Regenerate the icons after editing either, on macOS with Xcode 26 or later:

```sh
npm run icon
```

This renders `assets/icon.png` and the PNGs and `icon.icns` (the icon on macOS 11 to 15) from the Icon Composer document. It also compiles `src-tauri/icons/Assets.car`, which macOS 26 and later use, and makes `icon.ico` from the Windows icon. All of them are committed, so building Ligma doesn't need Xcode 26. If actool fails with "Bad file descriptor", run `pkill ibtoold` and try again

The social cover, `site/social-cover.png`, is the site's `og:image`, the README's header on GitHub's dark theme and the repo's social preview. `site/social-cover-light.png` is the README's header on the light theme. Both are drawn in `assets/social/cover.html`. The README's other graphics (the download buttons and the cards) are drawn in `assets/readme/readme.html`, each in a light and a dark version. After editing either, render them again with a local Chrome or Edge (set `CHROME` to its path if it isn't found). Upload a new cover in the repo's Settings > General > Social preview:

```sh
npm run graphics
```

The installers have their own art, drawn in `assets/installer/installer.html` and rendered by the same command into `src-tauri/installer/`: the DMG window's background (a 1x and 2x TIFF, so rendering it needs macOS) and the Windows installer's header. The DMG's icon positions in `tauri.conf.json` must match the art. The release workflow sets `TAURI_BUNDLER_DMG_IGNORE_CI`, since Tauri otherwise skips laying out the DMG in CI.

The Windows installer is one click: it installs over any earlier version and opens Ligma. It's built from `src-tauri/installer/installer.nsi`, Tauri's NSIS template with Ligma's changes marked `Ligma:`. When it's opened by hand, it shows Ligma's own window in place of the NSIS wizard: a small WebView2 program in `src-tauri/installer/ui` that reads the wizard's progress and hands the wizard back if the install stops on an error. A first install, with no earlier Ligma in the registry, walks through a welcome (with a desktop shortcut checkbox), the install, a theme, saved to `settings.json` along with `last-version` so What's New stays quiet, and an Open Ligma button. Reinstalls show only the install and open Ligma by themselves. To see the first-install steps on a PC with Ligma, uninstall it first. `scripts/installer-ui.mjs` builds it before Tauri bundles (`beforeBundleCommand`), and without WebView2 the installer falls back to the wizard's progress page. The updater's `/P /UPDATE` installs never show either. The template is tied to the Tauri CLI version in `package-lock.json`, so when the CLI is upgraded, start from Tauri's new template and carry the marked changes over.

## Ligma MCP

Ligma's own MCP server, in `src-tauri/src/mcp/`, will take the place of Figwright's (`mcp_bridge.rs`). It's being built and isn't set up in AI tools yet. It reads any file you can edit, and changes one after you allow the task on a card in the file. It can edit designs, FigJam boards, Slides decks and Buzz assets. To try it with a debug build, sign in to Figma in `npm run dev`, open a file you can edit, and add the server to an AI tool by hand:

```sh
claude mcp add ligma -- "$PWD/src-tauri/target/debug/ligma" mcp
```

The AI tool starts `ligma mcp`, which passes tool calls to the running Ligma over a socket. Debug and release builds each have their own. See `src-tauri/src/mcp/mod.rs` for how the parts fit together. Allowed files, and changes not kept or undone yet, are saved in `mcp-tasks.json` beside `settings.json`.

A file can have a guide: rules AI tools get with their first call for it and follow from then on. Write one from Ligma MCP in Figma's right panel or the tab's right-click menu (Add AI Guide), or save what an AI tool suggests. Only you can save rules. Both show once an AI tool has used Ligma's server, and guides are kept in `mcp-guides.json`.

## Cleaning up branches and worktrees

Each feature gets its own branch, and often its own worktree. Once a branch's PR is merged, clear out everything that has landed on `main`:

```sh
npm run prune           # lists what would go
npm run prune -- --yes  # removes it
```

This removes worktrees and local branches whose commits are all on `origin/main`, squash merges included. Worktrees with uncommitted changes or unmerged commits stay, as do the main checkout and the worktree you run it from. Build output in `src-tauri/target*/` is ignored, so a separate `--target-dir` won't show up as a change.

## Releasing

1. Bump `version` in `src-tauri/tauri.conf.json`.
2. Add a `## <version> - <date>` section with its changes to [`CHANGELOG.md`](../CHANGELOG.md).
3. If Rust dependencies changed, run `npm run notices` (needs `cargo install --locked cargo-about --features cli`) to refresh [`THIRD_PARTY_NOTICES.md`](../THIRD_PARTY_NOTICES.md), which ships in the installers.
4. Commit the release on `main` as `chore(release): v0.6.0`.
5. Push a matching tag: `git tag v0.6.0 && git push --tags`.

`.github/workflows/release.yml` then:

- stops if the changelog section is missing or the tag doesn't match the version,
- writes the release notes from the changelog section with `scripts/release-notes.mjs` (run it locally to preview),
- builds both platforms, attaches the installers and writes the `latest.json` that installed apps check.

### Update signing

CI signs the update packages with the `TAURI_SIGNING_PRIVATE_KEY` repository secret (a key from `npx tauri signer generate`, without password), whose public key is `plugins.updater.pubkey` in `tauri.conf.json`. Keep the private key: without it, installed apps can't update.
