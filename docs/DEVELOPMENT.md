# Development

## Requirements

- [Rust](https://rustup.rs) (stable)
- Node.js (only for the Tauri CLI)

## Build and run

```sh
npm install
npm run dev     # debug build, opens the app
npm run build   # release bundle in src-tauri/target/release/bundle/
```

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

## Measuring how the native renderer feels

`scripts/feel/` times Ligma's renderer against Figma's on Windows, from input to what's on screen. It drives Figma's tab over the WebView2 remote debugging port, so input goes to the page and never to the OS, and captures Ligma's window with Windows Graphics Capture, which works with the window behind others. Each test makes what it edits on a temporary page or as a temporary layer and deletes it after. Open a big Figma Design file in Ligma first, as the `heavy` tests edit over what's in view

```powershell
pip install -r scripts/feel/requirements.txt
scripts/feel/restart.ps1 -Trace         # builds, starts Ligma with its renderer
python scripts/feel/ready.py            # waits for the file
python scripts/feel/t_suite.py native   # pans, zooms, selects, drags, types, pastes images
python scripts/feel/t_more.py native    # color picker drags, resizes, drawing, zooming
python scripts/feel/t_fill.py native    # shader fills picked from the fill picker
python scripts/feel/t_shader.py native  # shader effects applied, scrubbed and switched
python scripts/feel/t_pop.py native     # how long the view keeps changing once a pan or zoom stops
python scripts/feel/t_glue.py native    # whether the selection outline stays on what's dragged
python scripts/feel/t_look.py native    # the canvas at rest at a few zooms, saved as images
python scripts/feel/t_image.py native   # photos pasted, up to a camera's
python scripts/feel/t_type.py native    # letters typed at 8, 16 and 33 a second
python scripts/feel/t_far.py native     # a drag with the whole page in view
python scripts/feel/t_overlay.py native # whether HTML over the canvas moves in step with it through a pan
python scripts/feel/t_pins.py native    # the same with a real comment pin, which needs a comment in view
python scripts/feel/t_3d.py native      # layers turned in 3D and frames with a perspective, saved as images
python scripts/feel/t_overlays.py native # everything Figma draws over the canvas, saved as an image of each state
scripts/feel/restart.ps1 -NoBuild -Figma
python scripts/feel/ready.py
python scripts/feel/t_suite.py figma    # the same with Figma's renderer, to compare
```

Results go to `scripts/feel/out/results/`, in milliseconds from input to the first frame that shows it, or for drags and pans how far behind the input the screen is. `python scripts/feel/look_diff.py native figma` shows where two renderers' `t_look.py` and `t_overlays.py` images differ. Figma changes how it sends what it draws over the canvas without notice, so `t_overlays.py` is the one to run when something there is gone or wrong. With several files open, set `LIGMA_FILE` to the key of the one to test in, from its URL. `t_suite.py` takes the sections to run after the label, as in `t_suite.py native heavy,light`. `restart.ps1 -Exe <path>` starts another build, for comparing two. With `-Trace`, the renderer writes what it does each frame to `%TEMP%\ligma-trace.txt`. Setting `LIGMA_NATIVE_VERIFY=1` before `restart.ps1` checks tiles drawn in part against the whole drawn again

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
