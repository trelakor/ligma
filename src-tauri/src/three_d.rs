//! 3D models (Settings > Images > 3D models): GLB, glTF, OBJ, FBX and STL files
//! dropped on the canvas are placed as a layer with an image of the model,
//! which can be turned, scaled and lit as After Effects does its 3D layers.
//! On by default
//!
//! Figma can't draw models, so the page draws them itself with WebGL 2 and
//! puts the picture in the layer's image fill, 1 to 4 times the layer's
//! size as the panel's Resolution says (2 by default), up to the 4096
//! pixels Figma keeps. The model and the files it names (a
//! glTF's .bin and textures, an OBJ's .mtl and textures) are kept on the
//! layer, gzipped in shared plugin data `ligma`/`3d-model-<n>`, with what
//! the picture was made with in `ligma`/`3d`, so anyone with Ligma can edit
//! it again, in any copy of the file. Without Ligma it's a plain image
//!
//! A dropped model's panel opens as it's placed, as After Effects' Effect
//! Controls do, until its X or Escape closes it; after that, Edit 3D in the
//! image bar opens or closes it, and double-clicking the layer opens it. Its list starts with the model's
//! materials, each with its texture, from the .mtl or the file or picked
//! or dropped there, and a way to add the files the model names but
//! didn't come with. The
//! panel has a preview, dragged to orbit the model, with a handle for the
//! light, dragged around it independently of the model, and After
//! Effects' controls: X, Y and Z Rotation and Scale (with Keep in frame,
//! scaling resizes the layer rather than cropping the model),
//! the camera's Angle of View, a parallel light's intensity, color, angle
//! and elevation, an ambient light and the material's specular and
//! shininess. While a control moves, the model is drawn over its layer on
//! the canvas; once it's let go, the picture is made and swapped in as one
//! undo step. Resizing the layer makes it again at the new size

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::AppHandle;
#[cfg(target_os = "macos")]
use tauri::Url;

use crate::settings::Settings;

/// Runs in Figma tabs (three_d.js). `__LIGMA_3D__` is `{ on, rev, session }`:
/// the setting when the tab was made. A page loaded later in the same tab
/// may find a newer one in `localStorage`; the higher `rev` wins, but only
/// from the same `session`
const PAGE_JS: &str = include_str!("three_d.js");

/// The setting,
static ON: AtomicBool = AtomicBool::new(true);
/// and how many times it's changed since launch, for `PAGE_JS` to tell it
/// from an older one in `localStorage`
static REV: AtomicU64 = AtomicU64::new(0);
/// When Ligma launched, so a `rev` kept from an earlier launch is never
/// taken for a newer one, as the clock can go back between them
static SESSION: AtomicU64 = AtomicU64::new(0);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}

fn state() -> String {
    let (on, rev, session) = (ON.load(Ordering::Relaxed), REV.load(Ordering::Relaxed), SESSION.load(Ordering::Relaxed));
    format!(r#"{{"on":{on},"rev":{rev},"session":{session}}}"#)
}

/// Call at launch, before any tab
pub fn init(settings: &Settings) {
    ON.store(settings.three_d, Ordering::Relaxed);
    SESSION.store(now(), Ordering::Relaxed);
}

/// `PAGE_JS`, for a new Figma tab
pub fn page_js() -> String {
    PAGE_JS.replace("__LIGMA_3D__", &state())
}

/// Sends a changed setting to every loaded tab
pub fn apply_settings(app: &AppHandle, settings: &Settings) {
    if ON.swap(settings.three_d, Ordering::Relaxed) == settings.three_d {
        return;
    }
    REV.fetch_add(1, Ordering::Relaxed);
    let script = format!("window.__ligma3d?.set({})", state());
    for webview in crate::tabs::scriptable_tabs(app) {
        let _ = webview.eval(&script);
    }
}

/// Sends the setting to one tab, as one resumed after missing a change
#[cfg(target_os = "macos")]
pub fn sync(webview: &tauri::Webview) {
    let _ = webview.eval(format!("window.__ligma3d?.set({})", state()));
}

/// A model dropped without the files it names (an OBJ's .mtl and textures,
/// a glTF's or GLB's .bin and images, an FBX's textures) has them read from its
/// folder, and sent back
/// through `window.__ligma3d.siblings(job, files)`. On Windows the page
/// posts the dropped file to WebView2, which hands Ligma its path. On macOS
/// WebKit doesn't, so the tab notes the paths of what's dropped on it (see
/// `wkwebview::remember_drops`) and the page asks by loading `SIGNAL_HOST`
/// with the file's name and size, which match only the file it was given.
/// Only files named by the model or its .mtl are read, by a relative path
/// inside the model's folder or, for any other path, by name in that folder
/// or a `textures`, `maps` or `images` folder in it. An OBJ's materials no
/// .mtl defines, and an FBX's that name no image, take the images named
/// for them or the model from a `textures` or `maps` folder in the model's
/// folder or a `textures` folder beside it, never through a link out of
/// it; only .mtl, .bin and image files, 32 MB each and 48 MB in all
#[cfg(windows)]
pub fn listen(webview: &tauri::Webview) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2File, ICoreWebView2WebMessageReceivedEventArgs2};
    use webview2_com::{take_pwstr, WebMessageReceivedEventHandler};
    use windows_core::{Interface, PWSTR};

    let handle = webview.clone();
    let _ = webview.with_webview(move |platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return;
        };
        let Ok(core) = platform.controller().CoreWebView2() else {
            return;
        };
        let handler = WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut source = PWSTR::null();
            args.Source(&mut source)?;
            if !take_pwstr(source).starts_with("https://www.figma.com/") {
                return Ok(());
            }
            let mut message = PWSTR::null();
            if args.TryGetWebMessageAsString(&mut message).is_err() {
                return Ok(());
            }
            let Some(job) = serde_json::from_str::<serde_json::Value>(&take_pwstr(message))
                .ok()
                .and_then(|value| value.get("ligma3d")?.as_str().map(str::to_owned))
                .filter(|job| job.len() <= 64 && job.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
            else {
                return Ok(());
            };
            // Answered even when there's no file, so the page doesn't wait
            let path = args
                .cast::<ICoreWebView2WebMessageReceivedEventArgs2>()
                .ok()
                .and_then(|args| args.AdditionalObjects().ok())
                .and_then(|objects| objects.GetValueAtIndex(0).ok())
                .and_then(|object| object.cast::<ICoreWebView2File>().ok())
                .and_then(|file| {
                    let mut path = PWSTR::null();
                    file.Path(&mut path).ok()?;
                    Some(std::path::PathBuf::from(take_pwstr(path)))
                });
            let webview = handle.clone();
            std::thread::spawn(move || answer(&webview, &job, path));
            Ok(())
        }));
        let mut token = 0;
        let _ = core.add_WebMessageReceived(&handler, &mut token);
    });
}

/// Origin of the page's asks for a dropped model's files on macOS
#[cfg(target_os = "macos")]
pub const SIGNAL_HOST: &str = "3d.ligma.invalid";

/// The page in tab `tab` asks for the files a model it was dropped names,
/// as `listen` says. Answered even when the model isn't among the files
/// last dropped, so the page doesn't wait
#[cfg(target_os = "macos")]
pub fn on_signal(app: &AppHandle, tab: u32, url: &Url) {
    if url.path() != "/siblings" {
        return;
    }
    let param = |name: &str| url.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned());
    let Some(job) = param("job").filter(|job| job.len() <= 64 && job.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')) else {
        return;
    };
    let (name, size) = (param("name").unwrap_or_default(), param("size").and_then(|size| size.parse::<u64>().ok()));
    // The one file this tab's last drop has of that name and size, the
    // names compared composed, as a name may reach the page in another
    // Unicode form. None when two match, rather than the wrong one
    let name = crate::wkwebview::composed(&name);
    let matching: Vec<std::path::PathBuf> = crate::wkwebview::dropped_files(tab)
        .into_iter()
        .filter(|path| path.file_name().is_some_and(|file| crate::wkwebview::composed(&file.to_string_lossy()) == name))
        .filter(|path| std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && Some(meta.len()) == size))
        .collect();
    let path = (matching.len() == 1).then(|| matching[0].clone());
    if let Some(path) = &path {
        crate::wkwebview::forget_dropped(tab, path);
    }
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(webview) = crate::tabs::scriptable(&app, tab) {
            answer(&webview, &job, path);
        }
    });
}

/// Sends the page the files the model at `path` names, for `job`
#[cfg(any(windows, target_os = "macos"))]
fn answer(webview: &tauri::Webview, job: &str, path: Option<std::path::PathBuf>) {
    use base64::Engine;
    let files: Vec<(String, String)> = path
        .map(|path| siblings(&path))
        .unwrap_or_default()
        .into_iter()
        .map(|(name, bytes)| (name, base64::engine::general_purpose::STANDARD.encode(bytes)))
        .collect();
    let files = serde_json::to_string(&files).unwrap_or_else(|_| "[]".into());
    // Only to Figma, in case the tab went elsewhere while they were read
    if !webview.url().is_ok_and(|url| url.scheme() == "https" && url.host_str() == Some("www.figma.com")) {
        return;
    }
    let _ = webview.eval(format!("window.__ligma3d?.siblings({job:?}, {files})"));
}

/// The files `model` names, by file name, read from its folder as `listen`
/// says
#[cfg(any(windows, target_os = "macos"))]
fn siblings(model: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    use std::path::{Component, Path, PathBuf};

    // A layer keeps no more than 24 MB packed, and all of it goes to the
    // page in one script, so more would only be refused after
    const EACH: u64 = 32 << 20;
    const ALL: u64 = 48 << 20;
    const KINDS: [&str; 9] = ["mtl", "bin", "png", "jpg", "jpeg", "webp", "gif", "bmp", "tga"];
    let Some(folder) = model.parent().and_then(|folder| folder.canonicalize().ok()) else {
        return Vec::new();
    };
    let kind = |path: &Path| path.extension().map(|ext| ext.to_string_lossy().to_lowercase()).unwrap_or_default();
    // A name as the file gives it, as a file in the folder: its relative
    // path when it stays inside, else its file name in the folder or one of
    // the usual texture folders
    let find = |base: &Path, name: &str| -> Option<PathBuf> {
        let name = name.trim().trim_matches('"').replace('\\', "/");
        let name = percent_decode(&name);
        let relative = Path::new(&name);
        let mut tries = Vec::new();
        if relative.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir)) {
            tries.push(base.join(relative));
        }
        let file = relative.file_name()?;
        for sub in ["", "textures", "Textures", "maps", "images"] {
            tries.push(folder.join(sub).join(file));
        }
        // Checked where it really is, but kept by the name the model gave
        // it, so a link inside the folder is found under that name
        tries.into_iter().find(|path| {
            path.canonicalize().is_ok_and(|real| real.starts_with(&folder) && real.is_file() && KINDS.contains(&kind(&real).as_str()) && KINDS.contains(&kind(path).as_str()))
        })
    };
    let mut found: Vec<PathBuf> = Vec::new();
    let add = |path: Option<PathBuf>, found: &mut Vec<PathBuf>| {
        if let Some(path) = path.filter(|path| !found.contains(path)) {
            found.push(path);
        }
    };
    let read_text = |path: &Path| -> String {
        std::fs::metadata(path)
            .ok()
            .filter(|meta| meta.len() <= 512 << 20)
            .and_then(|_| std::fs::read(path).ok())
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default()
    };
    // Images named for any of `names`, as materials or the model, in a
    // texture folder in the model's folder or beside it, as Sketchfab's
    // downloads keep them. The names come from the model, so whoever made
    // it chooses them: never in the model's own folder, as Downloads, or
    // in an `images` folder, where they could pick out a person's own
    // pictures to be kept in the Figma file, and never through a link
    // that leads out of those folders
    let named_images = |names: &[String]| -> Vec<PathBuf> {
        let plain = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
        let names: Vec<String> = names.iter().map(|name| plain(name)).filter(|name| name.len() >= 3).collect();
        let mut places: Vec<(PathBuf, PathBuf)> = ["textures", "Textures", "maps"].iter().map(|sub| (folder.join(sub), folder.clone())).collect();
        if let Some(parent) = folder.parent() {
            places.extend(["textures", "Textures"].iter().map(|sub| (parent.join(sub), parent.to_path_buf())));
        }
        let mut images: Vec<PathBuf> = Vec::new();
        for (place, within) in places {
            let Ok(place) = place.canonicalize() else { continue };
            // A texture folder itself, not one linked elsewhere, as to
            // `images`, nor the model's own folder when that's `textures`
            let texture_folder = place.file_name().is_some_and(|name| matches!(name.to_string_lossy().to_lowercase().as_str(), "textures" | "maps"));
            if place.parent() != Some(within.as_path()) || !texture_folder || place == folder {
                continue;
            }
            for entry in std::fs::read_dir(&place).into_iter().flatten().flatten().take(1000) {
                let path = entry.path();
                let image = kind(&path) != "mtl" && kind(&path) != "bin" && KINDS.contains(&kind(&path).as_str());
                let path = match path.canonicalize() {
                    Ok(real) if real.starts_with(&place) => real,
                    _ => continue,
                };
                let named = path.file_stem().is_some_and(|stem| names.iter().any(|name| plain(&stem.to_string_lossy()).contains(name.as_str())));
                if image && named && entry.metadata().is_ok_and(|meta| meta.is_file()) && !images.contains(&path) {
                    images.push(path);
                }
            }
        }
        images.sort();
        images.truncate(32);
        images
    };
    match kind(model).as_str() {
        "obj" => {
            let source = read_text(model);
            let stem = model.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
            let after = |line: &str, keyword: &str| -> Option<String> {
                let line = line.trim();
                let rest = line.get(keyword.len()..)?;
                (line.get(..keyword.len())?.eq_ignore_ascii_case(keyword) && rest.starts_with(char::is_whitespace)).then(|| rest.trim().to_owned())
            };
            let wanted: std::collections::HashSet<String> = source.lines().filter_map(|line| after(line, "usemtl")).collect();
            let named: Vec<String> = source.lines().filter_map(|line| after(line, "mtllib")).collect();
            // Every .mtl it could be: those it names, and those in its folder,
            // each once by where it really is, a named one by the name given
            let mut candidates: Vec<(PathBuf, bool)> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for library in &named {
                for name in std::iter::once(library.as_str()).chain(library.split_whitespace()) {
                    if let Some(path) = find(&folder, name).filter(|path| path.canonicalize().is_ok_and(|real| seen.insert(real))) {
                        candidates.push((path, true));
                    }
                }
            }
            for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten().take(1000) {
                // Never through a link out of the folder
                let Ok(path) = entry.path().canonicalize() else { continue };
                let inside = path.starts_with(&folder) && path.is_file();
                if inside && kind(&path) == "mtl" && std::fs::metadata(&path).is_ok_and(|meta| meta.len() <= 8 << 20) && seen.insert(path.clone()) {
                    candidates.push((path, false));
                }
            }
            // Ranked by how many of its materials each defines, then by being
            // named by it, then by how like the OBJ's its name is
            // Score, path and its (material, map_Kd) pairs
            type Ranked = (i64, PathBuf, Vec<(String, String)>, std::collections::HashSet<String>);
            let mut ranked: Vec<Ranked> = Vec::new();
            for (path, is_named) in candidates {
                let mut maps = Vec::new();
                let mut defined = std::collections::HashSet::new();
                let mut current = String::new();
                for line in read_text(&path).lines() {
                    if let Some(name) = after(line, "newmtl") {
                        defined.insert(name.clone());
                        current = name;
                    } else if let Some(rest) = after(line, "map_Kd") {
                        maps.push((current.clone(), rest));
                    }
                }
                let covered = wanted.intersection(&defined).count() as i64;
                let like = similarity(&stem, &path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default());
                if covered == 0 && !(wanted.is_empty() && (is_named || like >= 1.0)) {
                    continue;
                }
                ranked.push((covered * 1000 + if is_named { 200 } else { 0 } + (like * 100.0) as i64, path, maps, defined));
            }
            ranked.sort_by_key(|each| std::cmp::Reverse(each.0));
            // Each material from the best .mtl that defines it
            let mut given = std::collections::HashSet::new();
            // Those whose map was found, the rest taking images named for them
            let mut textured = std::collections::HashSet::new();
            // Materials a better .mtl defines already, with or without a map
            let mut defined_by = std::collections::HashSet::new();
            for (_, mtl, maps, defined) in ranked.into_iter().take(6) {
                let base = mtl.parent().unwrap_or(&folder).to_path_buf();
                // One defining a material none before it did is sent, as it
                // gives that material its color even without a map
                let mut useful = false;
                // The materials it's the best for, as the page takes each
                // from the best .mtl defining it
                let mut won = std::collections::HashSet::new();
                for material in defined {
                    if (wanted.is_empty() || wanted.contains(&material)) && defined_by.insert(material.clone()) {
                        won.insert(material);
                        useful = true;
                    }
                }
                for (material, rest) in maps {
                    // A map for one a better .mtl defines isn't used
                    if !won.contains(&material) || given.contains(&material) {
                        continue;
                    }
                    given.insert(material.clone());
                    useful = true;
                    // The file name is last, after any options
                    let words: Vec<&str> = rest.split_whitespace().collect();
                    let map = find(&base, &rest).or_else(|| words.last().and_then(|last| find(&base, last)));
                    if map.is_some() {
                        textured.insert(material);
                    }
                    add(map, &mut found);
                }
                if useful || found.is_empty() {
                    add(Some(mtl), &mut found);
                }
            }
            // Materials no .mtl defines take the images named for them or
            // for the model, as Sketchfab's downloads come without their
            // .mtl and with the textures in a folder beside the model's
            if wanted.iter().any(|material| !textured.contains(material)) || (wanted.is_empty() && found.is_empty()) {
                let names: Vec<String> = wanted.iter().filter(|material| !textured.contains(*material)).cloned().chain([stem.clone()]).collect();
                for image in named_images(&names) {
                    add(Some(image), &mut found);
                }
            }
        }
        "gltf" | "glb" => {
            let json = if kind(model) == "glb" { glb_json(model) } else { serde_json::from_str::<serde_json::Value>(&read_text(model)).ok() };
            if let Some(json) = json {
                for list in ["buffers", "images"] {
                    for item in json.get(list).and_then(|items| items.as_array()).into_iter().flatten() {
                        if let Some(uri) = item.get("uri").and_then(|uri| uri.as_str()).filter(|uri| !uri.starts_with("data:")) {
                            add(find(&folder, uri), &mut found);
                        }
                    }
                }
            }
        }
        "fbx" => {
            let bytes = std::fs::metadata(model).ok().filter(|meta| meta.len() <= 512 << 20).and_then(|_| std::fs::read(model).ok()).unwrap_or_default();
            for name in fbx_images(&bytes) {
                add(find(&folder, &name), &mut found);
            }
            // Materials no color image it names is named for take those named
            // for them, as when it names only normal or roughness maps for
            // some. Which image is a material's isn't read here, so one is
            // taken as its own by name, as the page matches them: each the
            // material it starts with, else the longest one it holds, so
            // `Body_Coat_Color` is Body's, not Coat's too
            let plain = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
            let colors: Vec<String> = found.iter().filter(|path| is_color_map(path)).filter_map(|path| path.file_stem()).map(|stem| plain(&stem.to_string_lossy())).collect();
            let materials = fbx_materials(&bytes);
            let owners: Vec<String> = colors
                .iter()
                .filter_map(|color| {
                    let named = materials.iter().map(|material| plain(material)).filter(|material| !material.is_empty() && color.contains(material.as_str()));
                    named.max_by_key(|material| (color.starts_with(material.as_str()), material.len()))
                })
                .collect();
            let bare: Vec<String> = materials.into_iter().filter(|material| !owners.contains(&plain(material))).collect();
            if !bare.is_empty() {
                for image in named_images(&bare) {
                    add(Some(image), &mut found);
                }
            }
        }
        _ => {}
    }
    let mut total = 0;
    let mut out = Vec::new();
    for path in found {
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if meta.len() > EACH || total + meta.len() > ALL {
            continue;
        }
        // By its path in the folder, so two files of one name in different
        // folders stay apart, or in the one above for a folder beside it
        let name = match (path.strip_prefix(&folder), folder.parent().map(|parent| path.strip_prefix(parent))) {
            (Ok(relative), _) => relative.to_string_lossy().replace('\\', "/"),
            (_, Some(Ok(relative))) => format!("../{}", relative.to_string_lossy().replace('\\', "/")),
            _ => String::new(),
        };
        if out.iter().any(|(each, _): &(String, Vec<u8>)| each == &name) {
            continue;
        }
        if let (Ok(bytes), false) = (std::fs::read(&path), name.is_empty()) {
            total += meta.len();
            out.push((name, bytes));
        }
    }
    out
}

/// Whether an image is a color map, not a normal, roughness or other map,
/// as three_d.js's `NOT_COLOR` tells them
#[cfg(any(windows, target_os = "macos"))]
fn is_color_map(path: &std::path::Path) -> bool {
    const NOT_COLOR: [&str; 13] = ["normal", "nrm", "rough", "metal", "gloss", "spec", "occlusion", "height", "displace", "bump", "opacity", "emissi", "mask"];
    const NOT_COLOR_END: [&str; 8] = ["ao", "n", "r", "m", "h", "orm", "arm", "mra"];
    let kind = path.extension().map(|ext| ext.to_string_lossy().to_lowercase()).unwrap_or_default();
    if kind == "mtl" || kind == "bin" {
        return false;
    }
    let stem = path.file_stem().map(|stem| stem.to_string_lossy().to_lowercase()).unwrap_or_default();
    let ends = stem.rsplit(['_', '-', '.', ' ']).next().filter(|_| stem.contains(['_', '-', '.', ' ']));
    !NOT_COLOR.iter().any(|word| stem.contains(word)) && !ends.is_some_and(|end| NOT_COLOR_END.contains(&end))
}

/// A GLB's JSON chunk, which comes first, read without the rest of the file
#[cfg(any(windows, target_os = "macos"))]
fn glb_json(path: &std::path::Path) -> Option<serde_json::Value> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 20];
    file.read_exact(&mut head).ok()?;
    let word = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    if word(0) != 0x4654_6c67 || word(16) != 0x4e4f_534a || word(12) > 64 << 20 {
        return None;
    }
    let mut chunk = Vec::new();
    file.take(u64::from(word(12))).read_to_end(&mut chunk).ok()?;
    serde_json::from_slice(&chunk).ok()
}

/// The image files an FBX names, binary or text, by the paths it gives
/// them: each read back from an image extension to the quote, nul or
/// control character before it
#[cfg(any(windows, target_os = "macos"))]
fn fbx_images(bytes: &[u8]) -> Vec<String> {
    const EXTENSIONS: [&[u8]; 7] = [b".png", b".jpg", b".jpeg", b".webp", b".gif", b".bmp", b".tga"];
    let mut names = Vec::new();
    for at in 0..bytes.len() {
        if bytes[at] != b'.' {
            continue;
        }
        let Some(extension) = EXTENSIONS.iter().find(|extension| bytes.len() >= at + extension.len() && bytes[at..at + extension.len()].eq_ignore_ascii_case(extension)) else {
            continue;
        };
        let end = at + extension.len();
        if bytes.get(end).is_some_and(|next| next.is_ascii_alphanumeric()) {
            continue;
        }
        let mut start = at;
        while start > 0 && at - start < 512 && !matches!(bytes[start - 1], b'"' | 0..=0x1f) {
            start -= 1;
        }
        let name = String::from_utf8_lossy(&bytes[start..end]).trim().to_owned();
        if name.len() > extension.len() && !names.contains(&name) {
            names.push(name);
            if names.len() >= 200 {
                break;
            }
        }
    }
    names
}

/// The names of an FBX's materials, binary (`Name\x00\x01Material`) or text
/// (`"Material::Name"`)
#[cfg(any(windows, target_os = "macos"))]
fn fbx_materials(bytes: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut add = |name: &[u8]| {
        let name = String::from_utf8_lossy(name).trim().to_owned();
        if !name.is_empty() && name.len() <= 200 && !names.contains(&name) && names.len() < 200 {
            names.push(name);
        }
    };
    for marker in [&b"\x00\x01Material"[..], &b"Material::"[..]] {
        let mut at = 0;
        while let Some(found) = bytes[at..].windows(marker.len()).position(|window| window == marker) {
            let here = at + found;
            if marker[0] == 0 {
                // Its length is saved before it, counting the marker
                let start = (here.saturating_sub(200)..=here).rev().find(|&start| {
                    start >= 4 && u32::from_le_bytes([bytes[start - 4], bytes[start - 3], bytes[start - 2], bytes[start - 1]]) as usize == here - start + marker.len()
                });
                if let Some(start) = start {
                    add(&bytes[start..here]);
                }
            } else {
                let start = here + marker.len();
                let end = bytes[start..].iter().take(200).position(|byte| matches!(byte, b'"' | 0..=0x1f)).map_or(start, |length| start + length);
                add(&bytes[start..end]);
            }
            at = here + marker.len();
        }
    }
    names
}

/// How alike two file names are, from 0 to 1: 1 the same but for case and
/// punctuation, 0.8 one inside the other, else the share they start with
#[cfg(any(windows, target_os = "macos"))]
fn similarity(a: &str, b: &str) -> f64 {
    let plain = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<Vec<char>>();
    let (a, b) = (plain(a), plain(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let (sa, sb): (String, String) = (a.iter().collect(), b.iter().collect());
    if sa.contains(&sb) || sb.contains(&sa) {
        return 0.8;
    }
    let shared = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    0.7 * shared as f64 / a.len().max(b.len()) as f64
}

/// `%20` and the like in a glTF's URIs, as the bytes they stand for
#[cfg(any(windows, target_os = "macos"))]
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(value) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::siblings;

    #[test]
    fn reads_only_what_the_model_names_from_its_folder() {
        let root = std::env::temp_dir().join(format!("ligma-3d-test-{}", std::process::id()));
        let folder = root.join("model");
        std::fs::create_dir_all(folder.join("textures")).unwrap();
        std::fs::write(root.join("secret.png"), b"outside").unwrap();
        std::fs::write(folder.join("crate.obj"), "mtllib crate.mtl\nv 0 0 0\n").unwrap();
        std::fs::write(
            folder.join("crate.mtl"),
            "newmtl Wood\nmap_Kd textures\\wood.png\nnewmtl Metal\nmap_Kd -s 1 1 1 C:\\Elsewhere\\metal.jpg\nnewmtl Sneaky\nmap_Kd ../secret.png\nnewmtl Notes\nmap_Kd notes.txt\n",
        )
        .unwrap();
        std::fs::write(folder.join("textures").join("wood.png"), b"wood").unwrap();
        std::fs::write(folder.join("textures").join("metal.jpg"), b"metal").unwrap();
        std::fs::write(folder.join("notes.txt"), b"text").unwrap();
        let mut names: Vec<String> = siblings(&folder.join("crate.obj")).into_iter().map(|(name, _)| name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(names, ["crate.mtl", "textures/metal.jpg", "textures/wood.png"]);
    }

    #[test]
    fn reads_what_a_glb_names_from_its_folder() {
        let folder = std::env::temp_dir().join(format!("ligma-3d-test-glb-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("textures")).unwrap();
        let json = br#"{"buffers":[{"byteLength":4},{"uri":"geometry.bin","byteLength":4}],"images":[{"uri":"textures/wood.png"},{"uri":"data:image/png;base64,AA=="}]}"#;
        let mut glb = Vec::new();
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(20 + json.len() as u32 + 12).to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(b"JSON");
        glb.extend_from_slice(json);
        glb.extend_from_slice(&4u32.to_le_bytes());
        glb.extend_from_slice(b"BIN\0");
        glb.extend_from_slice(&[0; 4]);
        std::fs::write(folder.join("chair.glb"), glb).unwrap();
        std::fs::write(folder.join("geometry.bin"), b"bin").unwrap();
        std::fs::write(folder.join("textures").join("wood.png"), b"wood").unwrap();
        std::fs::write(folder.join("other.png"), b"other").unwrap();
        let mut names: Vec<String> = siblings(&folder.join("chair.glb")).into_iter().map(|(name, _)| name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(names, ["geometry.bin", "textures/wood.png"]);
    }

    #[test]
    fn takes_each_material_from_the_mtl_that_best_matches() {
        let folder = std::env::temp_dir().join(format!("ligma-3d-test-rank-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("body")).unwrap();
        std::fs::create_dir_all(folder.join("head")).unwrap();
        std::fs::write(folder.join("robot.obj"), "mtllib untitled.mtl
usemtl Body
usemtl Head
v 0 0 0
").unwrap();
        std::fs::write(folder.join("untitled.mtl"), "newmtl Other
map_Kd other.png
").unwrap();
        std::fs::write(folder.join("table.mtl"), "newmtl Body
map_Kd wrong.png
").unwrap();
        std::fs::write(folder.join("robot.mtl"), "newmtl Body
map_Kd body/diffuse.png
newmtl Head
map_Kd head/diffuse.png
").unwrap();
        for name in ["other.png", "wrong.png", "body/diffuse.png", "head/diffuse.png"] {
            std::fs::write(folder.join(name), name.as_bytes()).unwrap();
        }
        let mut names: Vec<String> = siblings(&folder.join("robot.obj")).into_iter().map(|(name, _)| name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(names, ["body/diffuse.png", "head/diffuse.png", "robot.mtl"]);
    }

    #[test]
    fn reads_the_textures_an_fbx_names_from_its_folder() {
        let root = std::env::temp_dir().join(format!("ligma-3d-test-fbx-{}", std::process::id()));
        let folder = root.join("car");
        std::fs::create_dir_all(folder.join("textures")).unwrap();
        std::fs::write(root.join("secret.png"), b"outside").unwrap();
        // As a binary FBX keeps them: strings after their length, among
        // other bytes, with an artist's absolute path and a relative one
        let mut fbx = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
        for name in ["C:\\Users\\artist\\Body Paint.PNG", "textures\\rims.jpg", "../secret.png", "notes.txt"] {
            fbx.extend_from_slice(&[b'S', name.len() as u8, 0, 0, 0]);
            fbx.extend_from_slice(name.as_bytes());
            fbx.push(0);
        }
        std::fs::write(folder.join("car.fbx"), &fbx).unwrap();
        std::fs::write(folder.join("Body Paint.PNG"), b"paint").unwrap();
        std::fs::write(folder.join("textures").join("rims.jpg"), b"rims").unwrap();
        std::fs::write(folder.join("unnamed.png"), b"unnamed").unwrap();
        std::fs::write(folder.join("notes.txt"), b"text").unwrap();
        let mut names: Vec<String> = siblings(&folder.join("car.fbx")).into_iter().map(|(name, _)| name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(names, ["Body Paint.PNG", "textures/rims.jpg"]);
    }

    #[test]
    fn takes_textures_named_for_materials_beside_an_obj_without_its_mtl() {
        let root = std::env::temp_dir().join(format!("ligma-3d-test-sketchfab-{}", std::process::id()));
        std::fs::create_dir_all(root.join("source")).unwrap();
        std::fs::create_dir_all(root.join("textures")).unwrap();
        std::fs::write(root.join("source").join("cat toy.obj"), "mtllib cat toy.mtl
usemtl Fur_SG
v 0 0 0
").unwrap();
        for name in ["cat_toy_Fur_SG_Diffuse.png", "cat_toy_Fur_SG_Diffuse1.png", "other.png", "notes.txt"] {
            std::fs::write(root.join("textures").join(name), b"image").unwrap();
        }
        let names: Vec<String> = siblings(&root.join("source").join("cat toy.obj")).into_iter().map(|(name, _)| name).collect();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(names, ["../textures/cat_toy_Fur_SG_Diffuse.png", "../textures/cat_toy_Fur_SG_Diffuse1.png"]);
    }

    #[test]
    fn takes_textures_named_for_an_fbx_materials_beside_it() {
        let root = std::env::temp_dir().join(format!("ligma-3d-test-fbx-names-{}", std::process::id()));
        std::fs::create_dir_all(root.join("source")).unwrap();
        std::fs::create_dir_all(root.join("textures")).unwrap();
        let mut fbx = b"Kaydara FBX Binary  ".to_vec();
        for name in ["Hair", "Outline_Hair", "Coat"] {
            let field = [name.as_bytes(), &[0, 1], b"Material"].concat();
            fbx.push(b'S');
            fbx.extend_from_slice(&(field.len() as u32).to_le_bytes());
            fbx.extend_from_slice(&field);
        }
        std::fs::write(root.join("source").join("witch.fbx"), fbx).unwrap();
        for name in ["Hair.png", "Coat.png", "Unrelated.png"] {
            std::fs::write(root.join("textures").join(name), b"image").unwrap();
        }
        let names: Vec<String> = siblings(&root.join("source").join("witch.fbx")).into_iter().map(|(name, _)| name).collect();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(names, ["../textures/Coat.png", "../textures/Hair.png"]);
    }

    #[test]
    fn leaves_a_persons_own_pictures_alone_whatever_a_model_names() {
        let root = std::env::temp_dir().join(format!("ligma-3d-test-private-{}", std::process::id()));
        std::fs::create_dir_all(root.join("images")).unwrap();
        std::fs::create_dir_all(root.join("textures")).unwrap();
        std::fs::write(root.join("Screenshot.obj"), "usemtl passport
v 0 0 0
").unwrap();
        for name in ["Screenshot 1.png", "passport.png", "images/passport scan.png"] {
            std::fs::write(root.join(name), b"private").unwrap();
        }
        std::fs::write(root.join("textures").join("passport_Diffuse.png"), b"texture").unwrap();
        let names: Vec<String> = siblings(&root.join("Screenshot.obj")).into_iter().map(|(name, _)| name).collect();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(names, ["textures/passport_Diffuse.png"]);
    }

    #[test]
    fn finds_the_mtl_that_shares_the_obj_name() {
        let folder = std::env::temp_dir().join(format!("ligma-3d-test-stem-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("chair.obj"), "v 0 0 0\n").unwrap();
        std::fs::write(folder.join("chair.mtl"), "newmtl Seat\nmap_Kd seat.png\n").unwrap();
        std::fs::write(folder.join("seat.png"), b"seat").unwrap();
        let mut names: Vec<String> = siblings(&folder.join("chair.obj")).into_iter().map(|(name, _)| name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(names, ["chair.mtl", "seat.png"]);
    }

    #[test]
    fn keeps_out_of_the_model_folder_and_folders_linked_elsewhere() {
        let root = std::env::temp_dir().join(format!("ligma-3d-test-links-{}", std::process::id()));
        // A model inside a folder named textures: its own folder isn't
        // looked through for images named for it
        std::fs::create_dir_all(root.join("textures")).unwrap();
        std::fs::write(root.join("textures").join("passport.obj"), "usemtl passport\nv 0 0 0\n").unwrap();
        std::fs::write(root.join("textures").join("passport_photo.png"), b"private").unwrap();
        let names: Vec<String> = siblings(&root.join("textures").join("passport.obj")).into_iter().map(|(name, _)| name).collect();
        assert!(names.is_empty(), "{names:?}");
        // A textures folder that's a link to images
        let other = root.join("elsewhere").join("other");
        std::fs::create_dir_all(other.join("images")).unwrap();
        std::fs::write(other.join("images").join("passport scan.png"), b"private").unwrap();
        std::fs::write(other.join("scan.obj"), "usemtl passport\nv 0 0 0\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(other.join("images"), other.join("textures")).unwrap();
        let names: Vec<String> = siblings(&other.join("scan.obj")).into_iter().map(|(name, _)| name).collect();
        let _ = std::fs::remove_dir_all(&root);
        assert!(names.is_empty(), "{names:?}");
    }

    #[test]
    fn keeps_a_texture_beside_the_folder_apart_from_one_inside_it() {
        let root = std::env::temp_dir().join(format!("ligma-3d-test-keys-{}", std::process::id()));
        std::fs::create_dir_all(root.join("source").join("textures")).unwrap();
        std::fs::create_dir_all(root.join("textures")).unwrap();
        std::fs::write(root.join("source").join("coat.obj"), "mtllib coat.mtl\nusemtl Shell\nusemtl Coat\nv 0 0 0\n").unwrap();
        std::fs::write(root.join("source").join("coat.mtl"), "newmtl Shell\nmap_Kd textures/shell.png\nnewmtl Coat\nmap_Kd missing.png\n").unwrap();
        std::fs::write(root.join("source").join("textures").join("shell.png"), b"inside").unwrap();
        std::fs::write(root.join("textures").join("Coat_Diffuse.png"), b"beside").unwrap();
        let mut names: Vec<String> = siblings(&root.join("source").join("coat.obj")).into_iter().map(|(name, _)| name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&root);
        // Coat's map is missing, so it takes the one named for it
        assert_eq!(names, ["../textures/Coat_Diffuse.png", "coat.mtl", "textures/shell.png"]);
    }

    #[test]
    fn gives_an_fbx_naming_only_a_normal_map_the_images_named_for_its_materials() {
        let root = std::env::temp_dir().join(format!("ligma-3d-test-fbx-normal-{}", std::process::id()));
        std::fs::create_dir_all(root.join("textures")).unwrap();
        let mut fbx = b"Kaydara FBX Binary  ".to_vec();
        let field = [&b"Coat"[..], &[0, 1], b"Material"].concat();
        fbx.push(b'S');
        fbx.extend_from_slice(&(field.len() as u32).to_le_bytes());
        fbx.extend_from_slice(&field);
        let name = b"textures\\Coat_Normal.png";
        fbx.extend_from_slice(&[b'S', name.len() as u8, 0, 0, 0]);
        fbx.extend_from_slice(name);
        fbx.push(0);
        std::fs::write(root.join("coat.fbx"), fbx).unwrap();
        for name in ["Coat_Normal.png", "Coat_Diffuse.png"] {
            std::fs::write(root.join("textures").join(name), b"image").unwrap();
        }
        let mut names: Vec<String> = siblings(&root.join("coat.fbx")).into_iter().map(|(name, _)| name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(names, ["textures/Coat_Diffuse.png", "textures/Coat_Normal.png"]);
    }

    #[test]
    fn prefers_the_mtl_an_obj_names_and_never_follows_a_link_out() {
        let root = std::env::temp_dir().join(format!("ligma-3d-test-named-{}", std::process::id()));
        let folder = root.join("chair");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("chair.obj"), "mtllib chair-extra.mtl\nusemtl Seat\nusemtl Back\nv 0 0 0\n").unwrap();
        std::fs::write(folder.join("chair.mtl"), "newmtl Seat\nmap_Kd plain.png\n").unwrap();
        std::fs::write(folder.join("chair-extra.mtl"), "newmtl Seat\nmap_Kd fancy.png\n").unwrap();
        std::fs::write(folder.join("plain.png"), b"plain").unwrap();
        std::fs::write(folder.join("fancy.png"), b"fancy").unwrap();
        std::fs::write(root.join("outside.mtl"), "newmtl Seat\nnewmtl Back\nmap_Kd fancy.png\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("outside.mtl"), folder.join("linked.mtl")).unwrap();
        let mut names: Vec<String> = siblings(&folder.join("chair.obj")).into_iter().map(|(name, _)| name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(names, ["chair-extra.mtl", "fancy.png"]);
    }

    #[test]
    fn sends_an_mtl_that_only_gives_a_material_its_color() {
        let folder = std::env::temp_dir().join(format!("ligma-3d-test-color-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("lamp.obj"), "mtllib lamp.mtl shade.mtl\nusemtl Base\nusemtl Shade\nv 0 0 0\n").unwrap();
        std::fs::write(folder.join("lamp.mtl"), "newmtl Base\nmap_Kd base.png\n").unwrap();
        std::fs::write(folder.join("shade.mtl"), "newmtl Shade\nKd 1 0.5 0\n").unwrap();
        std::fs::write(folder.join("base.png"), b"base").unwrap();
        let mut names: Vec<String> = siblings(&folder.join("lamp.obj")).into_iter().map(|(name, _)| name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(names, ["base.png", "lamp.mtl", "shade.mtl"]);
    }

    #[cfg(unix)]
    #[test]
    fn keeps_the_name_a_gltf_gives_a_linked_file() {
        let folder = std::env::temp_dir().join(format!("ligma-3d-test-alias-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("mesh-data.bin"), b"bin").unwrap();
        std::os::unix::fs::symlink(folder.join("mesh-data.bin"), folder.join("geometry.bin")).unwrap();
        std::fs::write(folder.join("box.gltf"), r#"{"buffers":[{"uri":"geometry.bin"}]}"#).unwrap();
        let names: Vec<String> = siblings(&folder.join("box.gltf")).into_iter().map(|(name, _)| name).collect();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(names, ["geometry.bin"]);
    }

    #[cfg(unix)]
    #[test]
    fn counts_a_linked_mtl_once() {
        let folder = std::env::temp_dir().join(format!("ligma-3d-test-mtl-once-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut obj = String::from("mtllib alias.mtl l1.mtl l2.mtl l3.mtl l4.mtl l5.mtl\nusemtl A\nusemtl B\n");
        std::fs::write(folder.join("real.mtl"), "newmtl A\nKd 1 0 0\nnewmtl B\nKd 0 1 0\n").unwrap();
        std::os::unix::fs::symlink(folder.join("real.mtl"), folder.join("alias.mtl")).unwrap();
        for i in 1..=5 {
            std::fs::write(folder.join(format!("l{i}.mtl")), format!("newmtl C{i}\nKd 0 0 1\n")).unwrap();
            obj.push_str(&format!("usemtl C{i}\n"));
        }
        std::fs::write(folder.join("set.obj"), obj).unwrap();
        let mut names: Vec<String> = siblings(&folder.join("set.obj")).into_iter().map(|(name, _)| name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(names, ["alias.mtl", "l1.mtl", "l2.mtl", "l3.mtl", "l4.mtl", "l5.mtl"]);
    }

    #[test]
    fn takes_a_material_from_the_best_mtl_only() {
        let folder = std::env::temp_dir().join(format!("ligma-3d-test-best-mtl-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("textures")).unwrap();
        std::fs::write(folder.join("chair.obj"), "mtllib chair.mtl\nusemtl Seat\nv 0 0 0\n").unwrap();
        std::fs::write(folder.join("chair.mtl"), "newmtl Seat\nKd 1 0 0\n").unwrap();
        std::fs::write(folder.join("old.mtl"), "newmtl Seat\nmap_Kd old.png\n").unwrap();
        std::fs::write(folder.join("old.png"), b"old").unwrap();
        std::fs::write(folder.join("textures").join("Seat_Diffuse.png"), b"seat").unwrap();
        let mut names: Vec<String> = siblings(&folder.join("chair.obj")).into_iter().map(|(name, _)| name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(names, ["chair.mtl", "textures/Seat_Diffuse.png"]);
    }

    #[test]
    fn gives_each_fbx_material_without_a_color_image_its_own() {
        let root = std::env::temp_dir().join(format!("ligma-3d-test-fbx-each-{}", std::process::id()));
        std::fs::create_dir_all(root.join("textures")).unwrap();
        let mut fbx = b"Kaydara FBX Binary  ".to_vec();
        for material in [&b"Body"[..], b"Coat"] {
            let field = [material, &[0, 1], b"Material"].concat();
            fbx.push(b'S');
            fbx.extend_from_slice(&(field.len() as u32).to_le_bytes());
            fbx.extend_from_slice(&field);
        }
        for name in [&b"textures\\Body_Color.png"[..], b"textures\\Coat_Normal.png"] {
            fbx.extend_from_slice(&[b'S', name.len() as u8, 0, 0, 0]);
            fbx.extend_from_slice(name);
            fbx.push(0);
        }
        std::fs::write(root.join("car.fbx"), fbx).unwrap();
        for name in ["Body_Color.png", "Body_Alt.png", "Coat_Normal.png", "Coat_Diffuse.png"] {
            std::fs::write(root.join("textures").join(name), b"image").unwrap();
        }
        let mut names: Vec<String> = siblings(&root.join("car.fbx")).into_iter().map(|(name, _)| name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(names, ["textures/Body_Color.png", "textures/Coat_Diffuse.png", "textures/Coat_Normal.png"]);
    }

    #[test]
    fn gives_an_fbx_color_image_named_for_two_materials_to_the_first() {
        let root = std::env::temp_dir().join(format!("ligma-3d-test-fbx-overlap-{}", std::process::id()));
        std::fs::create_dir_all(root.join("textures")).unwrap();
        let mut fbx = b"Kaydara FBX Binary  ".to_vec();
        for material in [&b"Body"[..], b"Coat"] {
            let field = [material, &[0, 1], b"Material"].concat();
            fbx.push(b'S');
            fbx.extend_from_slice(&(field.len() as u32).to_le_bytes());
            fbx.extend_from_slice(&field);
        }
        for name in [&b"textures\\Body_Coat_Color.png"[..], b"textures\\Coat_Normal.png"] {
            fbx.extend_from_slice(&[b'S', name.len() as u8, 0, 0, 0]);
            fbx.extend_from_slice(name);
            fbx.push(0);
        }
        std::fs::write(root.join("car.fbx"), fbx).unwrap();
        for name in ["Body_Coat_Color.png", "Coat_Normal.png", "Coat_Diffuse.png"] {
            std::fs::write(root.join("textures").join(name), b"image").unwrap();
        }
        let mut names: Vec<String> = siblings(&root.join("car.fbx")).into_iter().map(|(name, _)| name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(names, ["textures/Body_Coat_Color.png", "textures/Coat_Diffuse.png", "textures/Coat_Normal.png"]);
    }
}
