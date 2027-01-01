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

## Testing

`cargo test --manifest-path src-tauri/Cargo.toml --bin ligma -- --skip visual` runs the unit tests, without the renderer's pictures. What runs in Figma's page and what the renderer draws have tests of their own, below. Run those of what you changed:

On Windows a few of them go through tabs, windows and splits at random, in a hidden window with made-up pages in place of Figma's, and check after each step that everything's where it should be and nothing's left over. After a change to `tabs.rs`, `split.rs` or `run.rs` in `native_renderer/`, go on for a minute with `cargo test --manifest-path src-tauri/Cargo.toml --bin ligma -- tabs::shuffled --include-ignored`. What fails is said with its seed and the shortest steps that still do, and `LIGMA_SHUFFLED` takes either to run again, see `src-tauri/src/tabs/shuffled.rs`

| Changed | Run |
| --- | --- |
| `src-tauri/src/native_renderer/`, `src-tauri/vendor/vello*` | `npm run test:renderer` |
| `page_hook.js`, `page.js`, `stats_panel.js`, `image_files.js`, `idle_worker.js`, `outlines.js`, `modules.rs` | `npm run test:page`, and `npm run test:images` where it's how images or textures are handled |
| `image_cache.js`, or its settings | `npm run test:image-cache` |
| Any other script Ligma adds to Figma's page | `npm run test:scripts` |
| How `effects.rs` makes an effect again as its original changes | `npm run test:effects` |

A pull request that changes the renderer has its pictures checked by GitHub too, without a GPU, and Ligma checked to build on macOS and Linux (`.github/workflows/renderer.yml`). The pictures of what's off are the run's artifacts. Its parts are weighed by what each kind of test took (`WEIGHTS` in `scripts/test-renderer.mjs`), which each says at its end (`Took`)

## Testing how effects follow their original

`npm run test:effects` runs the part of `effects.rs` that makes Extrude 3D and Long Shadow again as their original changes, against a stand-in for Figma whose layers take as long to read as the real ones. It checks edits and undo are followed, and that looking for them never holds Figma's page up. It takes under a minute

## Testing the images Figma decodes

`npm run test:images` runs `page_hook.js` in a hidden Edge or Chrome that reaches no network, against stand-ins for Figma's image decoder, its workers and its publisher. It checks that images made smaller in Figma's own worker look as they did, that exports and Figma's renderer still get them whole, and how long they hold the page up. It also checks that textures Figma hasn't used for a while leave the GPU and come back with the same pixels, in whatever way they're used next. It takes under a minute. `GPU=1` runs it on your GPU rather than the processor

The stand-ins only call Ligma as Figma did when they were written, so check in a real file too: `__ligmaHook.images.there` in the page's console should be close to `deferred`, with `stretched`, `scaled` and `failed` at 0, and `__ligmaHook.parked.failed` too

## Testing what runs in Figma's page

`npm run test:page` runs `page_hook.js`, `page.js`, `stats_panel.js`, `image_files.js`, `idle_worker.js`, `outlines.js` and the script in `modules.rs` in node alone, against stand-ins for the page. It checks that frames reach Ligma as Figma made them, that nothing there holds Figma's page up or keeps memory longer than it's needed, that Figma never draws its outline mode, yet has it on whenever it hears of a press or a key, that Ligma gets the page's layers and what changes of them for it, and that Figma's renderer draws the tab again, with no error in the page, where Figma's changed. It ends with what a frame costs the page while panning, dragging, typing and so on. The counts can be compared from run to run, the times only on an idle computer. It takes a few seconds

`npm run test:scripts` runs all the other scripts Ligma adds to Figma's page in a hidden Edge or Chrome that reaches no network, against a stand-in for the page. It checks that what they add still comes and goes with Figma's own, and that they search, measure, look up and write next to nothing while the page is edited, left alone, panned or hidden, then lists the time each took. In a second browser it types, drags, scrolls the layers panel, points at layers, opens menus, undoes and switches page in a big made-up file, with all of Ligma's settings on and with no Ligma, and compares how much of the page is styled again, the time it's busy and the memory held. A third has `page_hook.js` and `page.js` in as well, with a made-up canvas that sends its frames and asks for its images as Figma does, for what the renderer holds and takes there. It also checks that every script, found in the Rust code, means the same as `lean` in `tabs.rs` gives it to the page (`scripts/lean.mjs`). It takes about a minute. `npm run test:scripts -- main` runs those of a git ref instead, to compare with, and `ALL=1` has the first of them run with the settings that are off at first on too, worth it after a change to frame colors, layer previews, effects or the AI tools' icons. It needs nothing else

Figma's page changes all the time, so a script that looks for something in it as it changes uses `window.__ligmaDom` (`dom.rs`) rather than `document.querySelector` and an observer of its own. It uses `window.__ligmaFigma()` (`plugin_api.rs`) rather than `window.figma` too, as a layer of that stops working once any plugin runs. One that changes what a part of Figma does patches Figma's own module as it loads, through `modules.rs`

## Testing what the native renderer draws

`npm run test:renderer` draws pages and edits recorded from Figma with Ligma's renderer, in a window that's never shown, and checks every pixel. All of it takes about twenty minutes on Windows, at idle priority so the computer stays usable, and part of it seconds:

```powershell
npm run test:renderer                   # everything
npm run test:renderer -- shadows edits  # only tests with either in their name
npm run test:renderer -- --accept text  # what's drawn now is right, keep it
npm run test:renderer -- --speed        # GPU time of some scenes against the last run
npm run test:renderer -- --waits dense  # how long a frame waits for the GPU while a busy scene's drawn
npm run test:renderer -- --steady photos  # how even frames are while a file opens and after, and what held them up
npm run test:renderer -- --crowd         # how long thousands of small photos take to draw, and what memory
npm run test:renderer -- --software     # without a GPU
npm run test:renderer -- --checks       # with D3D12 checking what it's asked, as for memory freed too soon, failing a test on what it finds
npm run test:renderer -- --no-build     # with the last build
```

The app comes with its shaders compiled already, in `src-tauri/src/native_renderer/programs/`, so neither its first start nor what's first drawn with one waits for that: Vello's, and Skia's as the scenes need them. After a change to a shader, `src-tauri/vendor/vello*`, Skia or a scene, `programs`, and with `--software` `scenes` and `skia`, fail until they're made anew, which takes most of an hour. Which programs Skia asks for depends a little on when images arrive, so a slow computer such as GitHub's can meet a few others: those are left in `src-tauri/target/visual/missing-programs/`, which is in the report of a run there too, and `--add` adds them to what's there in seconds:

```powershell
npm run programs
npm run programs -- --add
```

What's off is listed with why, and `src-tauri/target/visual/report.html` shows each picture next to the one it should be and where they differ. The tests are in `src-tauri/src/native_renderer/render/visual/`:

| Tests | Catch |
| --- | --- |
| `scenes` | A picture that changed since it was last approved, or that comes out different after zooming in or out than when opened there |
| `figma` | Drawing that's further from Figma's own picture of the same thing than it has been |
| `seams` | Lines where tiles or shapes meet, with the view at fractions of a pixel |
| `pieces` | Anything drawn otherwise on a page big enough to be drawn in pieces, as real files are. Each scene is split as small as it goes and has to look as it does drawn whole |
| `rounds` | A busy part of the view, which the GPU puts down partway so frames to show needn't wait for it, coming out different than when it's drawn at once |
| `moving` | Anything that flashes, goes missing, shows in the wrong place or stays blurry while panning, zooming, resizing the window or switching tabs. They look at every frame the window shows |
| `close` | Glass zoomed in to 25600%, where what's under it is blurred and bent over far more pixels than the view has: each step closer has to show the one before, only bigger, and take about as many pixels for its blurs as the view has |
| `edits` | Leftovers, flicker and shaders that vanish through edits and drags. After each step, the page has to look just as if it had been opened that way |
| `overlays` | Selections, handles, guides, labels and everything else Figma draws over the canvas |
| `settings` | Page backgrounds, pixel grid and preview, and screen scales |
| `resized` | Anything missing while the window, or a panel beside the canvas, is dragged to another size |
| `resting` | A view at rest between whole pixels that isn't sharp |
| `shuffled` | Leftovers of edits nobody thought of: recorded scenes changed at random, over and over, each time as if opened that way |
| `editing` | An edit of a very big page that goes through or draws more than what it changed |
| `others` | A file others work in, which changes in view and out of it, that's held up or ends up coarse |
| `bursts` | Much at once: hundreds of photos pasted while panning, big edits undone over and over, pages switched as they load |
| `memory` | Images, tiles, shaders and the rest kept once they're of no more use, and shaders run twice for the same picture |
| `lost` | A GPU that's removed or reset, or Vello stopping, that leaves the canvas empty |
| `skia` | The fallback for when there's no Vello drawing something else than Vello does |

Others only run when asked, as they take minutes or only say how long something takes, each with how to run it at the top of its file: `soak`, a day's work over and over, finds what goes on growing

When a change is meant to look different, look through the report, then accept. Approved pictures are in `src-tauri/tests/visual/approved/`, so the pull request shows them before and after. `--accept` never takes a picture that's further from Figma's than before, or a Skia one further from Vello's. If that's meant too, first take its line out of `figma.json` or `skia.json` in `src-tauri/tests/visual/`. Seams, flicker and leftovers can't be accepted.

To add a scene or an edit, write it in `scripts/visual/scenes.js` or `edits.js`, with its views in `src-tauri/tests/visual/views.json` for a scene, add it to the list in `scenes.rs`, `figma.rs` or `edits.rs`, and record it from a file you don't mind being drawn in. That works on a temporary page:

```powershell
pip install -r scripts/feel/requirements.txt
scripts/feel/restart.ps1 -Vello
$env:LIGMA_FILE = "<the file's key, from its URL>"
python scripts/visual/capture.py scenes shadows      # or edits, drags or overlays
scripts/feel/restart.ps1 -NoBuild -Figma
python scripts/visual/capture.py figma shadows       # Figma's own picture of it
```

The `brushes` scene isn't recorded, as the brushes there are to record are Figma's own pictures: `python scripts/visual/brushes.py` writes it, with brushes made up there.

Figma's pictures have to be taken with Ligma's renderer off. With it on, Figma draws with its threaded renderer, which Ligma turns on to be sent the scene, and that draws some things unlike the renderer Figma uses otherwise, as glass's lit edge over nothing, so `capture.py figma` refuses to run then. Record the scenes first: the `seeded` scene's noise and texture are added in Figma's own effects panel, the only way to give them seeds of their own, onto a page, `__seeds`, which is kept till Figma's pictures of them are taken and then removed. The octaves Figma's GPU gives those seeds go to `src-tauri/tests/visual/seeded.json`, as the tests can't ask Figma's GPU.

To find what's drawn otherwise than Figma beyond the scenes, `scripts/visual/compare.py` has both draw the same designs in such a file, and leaves the cells furthest apart in `src-tauri/target/visual/compare/`, the worst first in `worst.txt` and side by side in `worst-1.png` on:

```powershell
python scripts/visual/compare.py random 1 4     # designs made up from the numbers 1 to 4, see random.js
python scripts/visual/compare.py scenes dark    # the scenes on a dark page
python scripts/visual/compare.py cells mine.js  # cells a script draws with lib.js
python scripts/visual/compare.py again          # the same again, drawn by Ligma as it is now
```

Run `random`, `scenes` or `cells` twice, first with Ligma's renderer on for what Figma sends, then the same with it off (`restart.ps1 -NoBuild -Figma`) for how Figma draws it, which then compares them.

`figma.json` only keeps each picture from getting further from Figma's than it was. So `npm run test:renderer` also has `scripts/visual/audit.py` hold Ligma's pictures to Figma's against fixed limits, 32 pixels at a time, so a thin highlight that's off isn't lost in the rest of a picture, and fails where more of a picture's blocks are off than `src-tauri/tests/visual/audit.json` says. `--accept` keeps where fewer are, never more. It's only run with a GPU, and needs Python with `numpy` and `opencv-python`. To see everything that's still off:

```powershell
python scripts/visual/audit.py                  # every picture of Figma's the tests have
python scripts/visual/audit.py glass text       # only those scenes
python scripts/visual/audit.py pair figma.png ligma.png
```

It looks at how strong the edges are, whether they're lighter or darker, the brightest and darkest of each block, its color, and single pixels that are off by more than a quarter of a pixel's move could make them, as a highlight that's dotted or aliased where Figma's is whole. What's off by only a level or two but all over a block, and faint patterns such as grain or checkerboards that aren't as Figma's, count on their own, as `<picture> faint` in `audit.json`. The worst are listed first in `src-tauri/target/visual/audit/report.txt`, with sheets of both and where Ligma's is lighter or darker. What's off because of a bug of Figma's, as the strips its grain is drawn in, goes in `src-tauri/tests/visual/known.json` with why, and only that.

The recordings are public, so only record what those scripts draw, never your own designs. They also keep Figma as it was when they were made, so when Figma itself changes what it sends, `scripts/feel/t_overlays.py` below is what notices.

## Measuring how the native renderer feels

`scripts/feel/` times Ligma's renderer against Figma's on Windows, from input to what's on screen. It drives Figma's tab over the WebView2 remote debugging port, so input goes to the page and never to the OS, and captures Ligma's window with Windows Graphics Capture, which works with the window behind others. Each test makes what it edits on a temporary page or as a temporary layer and deletes it after. Open a big Figma Design file in Ligma first, as the `heavy` tests edit over what's in view

```powershell
pip install -r scripts/feel/requirements.txt
scripts/feel/restart.ps1 -Trace         # builds, starts Ligma with its renderer
python scripts/feel/ready.py            # waits for the file
python scripts/feel/t_suite.py native   # pans, zooms, selects, drags, types, pastes images
python scripts/feel/t_more.py native    # color picker drags, resizes, drawing, zooming
python scripts/feel/t_open.py           # pans while the file's images come slowly
python scripts/feel/t_fill.py native    # shader fills picked from the fill picker
python scripts/feel/t_fillscrub.py native # a slider of a shader fill's open settings scrubbed
python scripts/feel/t_shader.py native  # shader effects applied, scrubbed and switched
python scripts/feel/t_pop.py native     # how long the view keeps changing once a pan or zoom stops
python scripts/feel/t_rest.py native    # whether the renderer goes quiet at rest, its GPU use and memory at a few zooms
python scripts/feel/t_drag.py native    # how steadily a dragged layer keeps up with the cursor
python scripts/feel/t_page.py native    # pages switched from the pages list
python scripts/feel/t_glue.py native    # whether the selection outline stays on what's dragged
python scripts/feel/t_look.py native    # the canvas at rest at a few zooms, saved as images
python scripts/feel/t_image.py native   # photos pasted, up to a camera's
python scripts/feel/t_type.py native    # letters typed at 8, 16 and 33 a second
python scripts/feel/t_far.py native     # a drag with the whole page in view
python scripts/feel/t_overlay.py native # whether HTML over the canvas moves in step with it through a pan
python scripts/feel/t_step.py native    # the same on the page as it is, adding nothing to the file
python scripts/feel/t_pins.py native    # the same with a real comment pin, which needs a comment in view
python scripts/feel/t_3d.py native      # layers turned in 3D and frames with a perspective, saved as images
python scripts/feel/t_overlays.py native # everything Figma draws over the canvas, saved as an image of each state
python scripts/feel/t_worker.py native  # Figma keeps its canvas worker, and never shows "An error occurred"
python scripts/feel/t_layers.py         # what Figma's page costs Chrome each frame of a pan, on the page as it is
python scripts/feel/t_restyle.py        # whether the browser restyles the whole page for one element added
python scripts/feel/t_names.py          # which of Figma's class names that Ligma looks for its page has no style for any more
python scripts/feel/t_patches.py        # which of Ligma's changes to Figma's modules found nothing to change, as after an update of Figma's
python scripts/feel/t_writes.py <key> <tab's name> # whether what Ligma writes to a file is what it means to, in a file only for testing
scripts/feel/restart.ps1 -NoBuild -Figma
python scripts/feel/ready.py
python scripts/feel/t_suite.py figma    # the same with Figma's renderer, to compare
```

Results go to `scripts/feel/out/results/`, in milliseconds from input to the first frame that shows it, or for drags and pans how far behind the input the screen is. `python scripts/feel/look_diff.py native figma` shows where two renderers' `t_look.py` and `t_overlays.py` images differ. Figma changes how it sends what it draws over the canvas without notice, so `t_overlays.py` is the one to run when something there is gone or wrong. With several files open, set `LIGMA_FILE` to the key of the one to test in, from its URL. `t_suite.py` takes the sections to run after the label, as in `t_suite.py native heavy,light`. `restart.ps1 -Exe <path>` starts another build, for comparing two, which has to be in a `target` folder, as anywhere else Ligma updates itself. With `-Trace`, the renderer writes what it does each frame to `%TEMP%\ligma-trace.txt`. Setting `LIGMA_NATIVE_VERIFY=1` before `restart.ps1` checks tiles drawn in part against the whole drawn again

`scripts/native-audit.mjs` compares the two renderers view by view in the file that's open, layer by layer if asked, and `scripts/native-bench.mjs` jumps, pans and zooms through a file `scripts/native-bench-file.mjs` fills with images, effects and tens of thousands of layers, and sums how smooth and sharp that was and the GPU memory it took. Each says at its top what it needs and takes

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
- builds all three platforms, attaches the installers and writes the `latest.json` that installed apps check.

### Update signing

CI signs the update packages with the `TAURI_SIGNING_PRIVATE_KEY` repository secret (a key from `npx tauri signer generate`, without password), whose public key is `plugins.updater.pubkey` in `tauri.conf.json`. Keep the private key: without it, installed apps can't update.
