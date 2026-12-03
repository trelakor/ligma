//! 3D models (Settings > Images > 3D models): GLB, glTF, OBJ and STL files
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
//! Selecting a 3D layer opens a panel, as After Effects' Effect Controls
//! do, until its X or Escape closes it; Edit 3D in the image bar opens or
//! closes it too. Its list starts with the model's materials, each with
//! its texture, from the .mtl or the file or picked or dropped there, and
//! a way to add the files the model names but didn't come with. The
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

use crate::settings::Settings;

/// Runs in Figma tabs (three_d.js). `__LIGMA_3D__` is `{ on, rev }`: the
/// setting when the tab was made. A page loaded later in the same tab may
/// find a newer one in `localStorage`; the higher `rev` wins
const PAGE_JS: &str = include_str!("three_d.js");

/// The setting,
static ON: AtomicBool = AtomicBool::new(true);
/// and when it last changed, for `PAGE_JS` to tell it from an older one in
/// `localStorage`. Launch counts as a change
static REV: AtomicU64 = AtomicU64::new(0);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}

fn state() -> String {
    let (on, rev) = (ON.load(Ordering::Relaxed), REV.load(Ordering::Relaxed));
    format!(r#"{{"on":{on},"rev":{rev}}}"#)
}

/// Call at launch, before any tab
pub fn init(settings: &Settings) {
    ON.store(settings.three_d, Ordering::Relaxed);
    REV.store(now(), Ordering::Relaxed);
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
    REV.store(now(), Ordering::Relaxed);
    let script = format!("window.__ligma3d?.set({})", state());
    for webview in crate::tabs::scriptable_tabs(app) {
        let _ = webview.eval(&script);
    }
}

/// On Windows, a model dropped without the files it names (an OBJ's .mtl
/// and textures, a glTF's .bin and images) has them read from its folder:
/// the page posts the dropped file to WebView2, which hands Ligma its path,
/// and gets them back through `window.__ligma3d.siblings(job, files)`.
/// Only files named by the model or its .mtl are read, by a relative path
/// inside the model's folder or, for any other path, by name in that folder
/// or a `textures`, `maps` or `images` folder in it; only .mtl, .bin and
/// image files, 64 MB each and 128 MB in all. macOS doesn't give the page's
/// files a path, so there they're picked with Add files in the panel
#[cfg(windows)]
pub fn listen(webview: &tauri::Webview) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2File, ICoreWebView2WebMessageReceivedEventArgs2};
    use webview2_com::{take_pwstr, WebMessageReceivedEventHandler};
    use windows_core::{Interface, PWSTR};

    let handle = webview.clone();
    let _ = webview.with_webview(move |platform| unsafe {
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
            std::thread::spawn(move || {
                use base64::Engine;
                let files: Vec<(String, String)> = path
                    .map(|path| siblings(&path))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(name, bytes)| (name, base64::engine::general_purpose::STANDARD.encode(bytes)))
                    .collect();
                let files = serde_json::to_string(&files).unwrap_or_else(|_| "[]".into());
                let _ = webview.eval(format!("window.__ligma3d?.siblings({job:?}, {files})"));
            });
            Ok(())
        }));
        let mut token = 0;
        let _ = core.add_WebMessageReceived(&handler, &mut token);
    });
}

/// The files `model` names, by file name, read from its folder as `listen`
/// says
#[cfg(windows)]
fn siblings(model: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    use std::path::{Component, Path, PathBuf};

    const EACH: u64 = 64 << 20;
    const ALL: u64 = 128 << 20;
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
        tries.into_iter().find_map(|path| {
            let path = path.canonicalize().ok()?;
            (path.starts_with(&folder) && path.is_file() && KINDS.contains(&kind(&path).as_str())).then_some(path)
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
            // Every .mtl it could be: those it names, and those in its folder
            let mut candidates: Vec<(PathBuf, bool)> = Vec::new();
            for library in &named {
                for name in std::iter::once(library.as_str()).chain(library.split_whitespace()) {
                    if let Some(path) = find(&folder, name).filter(|path| !candidates.iter().any(|(each, _)| each == path)) {
                        candidates.push((path, true));
                    }
                }
            }
            for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten().take(1000) {
                let path = entry.path();
                if kind(&path) == "mtl" && entry.metadata().is_ok_and(|meta| meta.len() <= 8 << 20) && !candidates.iter().any(|(each, _)| each == &path) {
                    candidates.push((path, false));
                }
            }
            // Ranked by how many of its materials each defines, then by how
            // like the OBJ's its name is, then by being named by it
            let mut ranked: Vec<(i64, PathBuf, Vec<(String, String)>)> = Vec::new();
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
                ranked.push((covered * 1000 + (like * 100.0) as i64 + if is_named { 50 } else { 0 }, path, maps));
            }
            ranked.sort_by(|a, b| b.0.cmp(&a.0));
            // Each material from the best .mtl that defines it
            let mut given = std::collections::HashSet::new();
            for (_, mtl, maps) in ranked.into_iter().take(6) {
                let base = mtl.parent().unwrap_or(&folder).to_path_buf();
                let mut useful = false;
                for (material, rest) in maps {
                    if (!wanted.is_empty() && !wanted.contains(&material)) || given.contains(&material) {
                        continue;
                    }
                    given.insert(material);
                    useful = true;
                    // The file name is last, after any options
                    let words: Vec<&str> = rest.split_whitespace().collect();
                    add(find(&base, &rest).or_else(|| words.last().and_then(|last| find(&base, last))), &mut found);
                }
                if useful || found.is_empty() {
                    add(Some(mtl), &mut found);
                }
            }
        }
        "gltf" => {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&read_text(model)) {
                for list in ["buffers", "images"] {
                    for item in json.get(list).and_then(|items| items.as_array()).into_iter().flatten() {
                        if let Some(uri) = item.get("uri").and_then(|uri| uri.as_str()).filter(|uri| !uri.starts_with("data:")) {
                            add(find(&folder, uri), &mut found);
                        }
                    }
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
        // folders stay apart
        let name = path.strip_prefix(&folder).map(|relative| relative.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        if let (Ok(bytes), false) = (std::fs::read(&path), name.is_empty()) {
            total += meta.len();
            out.push((name, bytes));
        }
    }
    out
}

/// How alike two file names are, from 0 to 1: 1 the same but for case and
/// punctuation, 0.8 one inside the other, else the share they start with
#[cfg(windows)]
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
#[cfg(windows)]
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

#[cfg(all(test, windows))]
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
}
