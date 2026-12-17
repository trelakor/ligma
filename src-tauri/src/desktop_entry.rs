//! Ligma's hidden desktop entry on Linux, `dev.ligma.client.desktop`, which
//! runs this Ligma (or its AppImage):
//!
//! - Matched to Ligma's windows by their `WM_CLASS` (see `main`), so the
//!   taskbar and app switcher group them under it and show its icon, the
//!   one picked in Settings too (see app_icon.rs)
//! - Handles `figma://`, where Figma sends Google sign-in back to (see
//!   auth.rs) and its "Open in desktop app" links point. Ligma makes itself
//!   the default only when no other app handles the scheme, as on Windows
//!   (figma_scheme.rs), and otherwise borrows it while a sign-in waits
//!   (`borrow`), putting the other app back once the link arrives, the
//!   sign-in expires or Ligma quits (`restore`). A link starts a second
//!   Ligma, which `tauri-plugin-single-instance` hands to the running one
//!   (`auth::on_args`)
//!
//! `discord-<id>://`, which Discord opens for someone joining a file, has an
//! entry of its own, as Discord's RPC library registers it (see presence.rs)

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;

use tauri::{AppHandle, Manager};

const ENTRY: &str = "dev.ligma.client.desktop";
const FIGMA: &str = "x-scheme-handler/figma";

/// The icon the entries name: the picked one, or Ligma's own as a file, as
/// the AppImage installs none in the icon theme
static ICON: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Where the app that handled `figma://` before Ligma borrowed it is kept,
/// in the config folder, so a Ligma that crashed meanwhile still gives it
/// back at its next launch
static BORROWED_FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Writes Ligma's own icon to the app data folder, unless it's there
fn write_default_icon(app: &AppHandle) -> Option<PathBuf> {
    let icon = app.default_window_icon()?;
    let path = app.path().app_local_data_dir().ok()?.join("ligma.png");
    let mut png = Vec::new();
    image::RgbaImage::from_raw(icon.width(), icon.height(), icon.rgba().to_vec())?
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    if std::fs::read(&path).ok().as_deref() != Some(png.as_slice()) {
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::write(&path, png).ok()?;
    }
    Some(path)
}

fn icon() -> String {
    match ICON.lock().unwrap().as_deref() {
        Some(path) => path.to_string_lossy().into_owned(),
        None => "ligma".to_owned(),
    }
}

/// Where this Ligma runs from: the AppImage itself rather than its
/// temporary mount. `APPIMAGE` alone could be another AppImage's, passed
/// down to whatever it started
fn executable() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let app_image = std::env::var_os("APPDIR")
        .filter(|dir| exe.starts_with(dir))
        .and_then(|_| std::env::var_os("APPIMAGE"))
        .map(PathBuf::from);
    Some(app_image.unwrap_or(exe))
}

fn applications_dir() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
    Some(data.join("applications"))
}

/// Writes Ligma's entry and takes `figma://` if no other app has it. Off
/// the main thread, as it runs `xdg-mime`. Call at launch, after
/// `app_icon::init` has named the picked icon
pub fn register(app: &AppHandle) {
    // A Flatpak's entry is the one it exports, and its handlers are set
    // outside, so nothing here would reach the desktop
    if tauri_runtime_electron::flatpak() {
        return;
    }
    *BORROWED_FILE.lock().unwrap() = app.path().app_config_dir().ok().map(|dir| dir.join("borrowed-figma-handler"));
    {
        let mut icon = ICON.lock().unwrap();
        if icon.is_none() {
            *icon = write_default_icon(app);
        }
    }
    std::thread::spawn(|| {
        // A sign-in cut short by a crash may still have `figma://` borrowed
        restore();
        // Its name before it became the app's entry
        if let Some(dir) = applications_dir() {
            let _ = std::fs::remove_file(dir.join("dev.ligma.client.figma.desktop"));
        }
        if write_entry(ENTRY, "Ligma", Some(FIGMA)) && is_free(FIGMA) {
            set_default(ENTRY, FIGMA);
        }
    });
}

/// Names `icon` in Ligma's entry from now on, or Ligma's own with None.
/// `rewrite` writes the entry now, rather than at `register`
pub fn set_icon(app: &AppHandle, icon: Option<PathBuf>, rewrite: bool) {
    if tauri_runtime_electron::flatpak() {
        return;
    }
    *ICON.lock().unwrap() = icon.or_else(|| write_default_icon(app));
    if rewrite {
        std::thread::spawn(|| {
            write_entry(ENTRY, "Ligma", Some(FIGMA));
        });
    }
}

/// Points `figma://` at Ligma while a sign-in waits, keeping the app that
/// had it for `restore`
pub fn borrow() {
    if tauri_runtime_electron::flatpak() {
        return;
    }
    let Some(current) = default_for(FIGMA).filter(|current| current != ENTRY) else {
        set_default(ENTRY, FIGMA);
        return;
    };
    let Some(file) = BORROWED_FILE.lock().unwrap().clone() else {
        return;
    };
    // A backup from an earlier borrow is the other app's; keep it
    if !file.is_file() && std::fs::write(&file, &current).is_err() {
        return;
    }
    set_default(ENTRY, FIGMA);
}

/// Gives `figma://` back to the app that had it before `borrow`, unless
/// another app took it meanwhile
pub fn restore() {
    let Some(file) = BORROWED_FILE.lock().unwrap().clone() else {
        return;
    };
    let Some(previous) = std::fs::read_to_string(&file).ok().map(|previous| previous.trim().to_owned()) else {
        return;
    };
    // Kept for the next try if the app can't have it back
    if default_for(FIGMA).as_deref() == Some(ENTRY) && !previous.is_empty() && !set_default(&previous, FIGMA) {
        return;
    }
    let _ = std::fs::remove_file(&file);
}

/// Points `discord-<client_id>://` at this Ligma, off the main thread
pub fn register_discord(client_id: &str) {
    if tauri_runtime_electron::flatpak() {
        return;
    }
    let client_id = client_id.to_owned();
    std::thread::spawn(move || {
        let (file_name, mime_type) = (format!("discord-{client_id}.desktop"), format!("x-scheme-handler/discord-{client_id}"));
        if write_entry(&file_name, "Ligma", Some(&mime_type)) || default_for(&mime_type).as_deref() != Some(file_name.as_str()) {
            set_default(&file_name, &mime_type);
        }
    });
}

/// Writes desktop entry `file_name`, running this Ligma with a link of
/// `mime_type`. True if it wrote something new
fn write_entry(file_name: &str, name: &str, mime_type: Option<&str>) -> bool {
    let (Some(exe), Some(dir)) = (executable(), applications_dir()) else {
        return false;
    };
    // Quoted for the Exec key, as the desktop entry spec asks
    let exe = exe.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$");
    let mime_type = mime_type.map(|mime_type| format!("MimeType={mime_type};\n")).unwrap_or_default();
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec=\"{exe}\" %u\nIcon={}\nStartupWMClass=ligma\nNoDisplay=true\nTerminal=false\n{mime_type}",
        icon()
    );
    let path = dir.join(file_name);
    if std::fs::read_to_string(&path).ok().as_deref() == Some(entry.as_str()) {
        return false;
    }
    if std::fs::create_dir_all(&dir).is_err() || std::fs::write(&path, entry).is_err() {
        log::warn!("Couldn't write {}", path.display());
        return false;
    }
    let _ = Command::new("update-desktop-database").arg(&dir).stderr(Stdio::null()).status();
    true
}

/// The desktop entry that handles `mime_type` for this user, if any
fn default_for(mime_type: &str) -> Option<String> {
    let out = Command::new("xdg-mime").args(["query", "default", mime_type]).stderr(Stdio::null()).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|entry| !entry.is_empty())
}

/// True if no installed app handles `mime_type`, or Ligma does
fn is_free(mime_type: &str) -> bool {
    let Some(entry) = default_for(mime_type) else {
        return true;
    };
    if entry == ENTRY {
        return true;
    }
    let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".to_owned());
    let installed = applications_dir()
        .into_iter()
        .chain(data_dirs.split(':').map(|dir| PathBuf::from(dir).join("applications")))
        .any(|dir| dir.join(&entry).is_file());
    !installed
}

fn set_default(entry: &str, mime_type: &str) -> bool {
    let set = Command::new("xdg-mime").args(["default", entry, mime_type]).stderr(Stdio::null()).status();
    let set = set.is_ok_and(|status| status.success());
    if !set {
        log::warn!("Couldn't make {entry} handle {mime_type}");
    }
    set
}
