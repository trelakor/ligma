//! Links that start Ligma on Linux, through hidden desktop entries that run
//! this Ligma (or its AppImage), made their scheme's default:
//!
//! - `figma://`, where Figma sends Google sign-in back to (see auth.rs) and
//!   its "Open in desktop app" links point. There's no Figma desktop app for
//!   Linux, so Ligma always handles them. A link starts a second Ligma,
//!   which `tauri-plugin-single-instance` hands to the running one
//!   (`auth::on_args`)
//! - `discord-<id>://`, which Discord opens for someone joining a file, as
//!   Discord's own RPC library registers it (see presence.rs)

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use tauri::{AppHandle, Manager};

/// Ligma's icon as a file, for the entries: the AppImage installs none in
/// the icon theme, so choosers would show them blank
static ICON: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Writes Ligma's own icon to the app data folder, unless it's there
fn write_icon(app: &AppHandle) -> Option<PathBuf> {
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
    match ICON.get().and_then(Option::as_deref) {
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

/// Points `figma://` at this Ligma for this user, off the main thread, as
/// it runs `xdg-mime`
pub fn register(app: &AppHandle) {
    let _ = ICON.set(write_icon(app));
    std::thread::spawn(|| register_scheme("dev.ligma.client.figma.desktop", "figma", "Ligma"));
}

/// Points `discord-<client_id>://` at this Ligma, off the main thread
pub fn register_discord(client_id: &str) {
    let client_id = client_id.to_owned();
    std::thread::spawn(move || {
        register_scheme(&format!("discord-{client_id}.desktop"), &format!("discord-{client_id}"), "Ligma");
    });
}

/// Writes desktop entry `file_name` for `scheme`, running this Ligma with the
/// link, and makes it the scheme's default. Skipped when both are already so
fn register_scheme(file_name: &str, scheme: &str, name: &str) {
    let (Some(exe), Some(dir)) = (executable(), applications_dir()) else {
        return;
    };
    // Quoted for the Exec key, as the desktop entry spec asks
    let exe = exe.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$");
    let mime_type = format!("x-scheme-handler/{scheme}");
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec=\"{exe}\" %u\nIcon={}\nNoDisplay=true\nTerminal=false\nMimeType={mime_type};\n",
        icon()
    );
    let path = dir.join(file_name);
    let changed = std::fs::read_to_string(&path).ok().as_deref() != Some(entry.as_str());
    if changed && (std::fs::create_dir_all(&dir).is_err() || std::fs::write(&path, entry).is_err()) {
        log::warn!("Couldn't write {}", path.display());
        return;
    }
    let current = Command::new("xdg-mime").args(["query", "default", &mime_type]).stderr(Stdio::null()).output();
    if current.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == file_name) && !changed {
        return;
    }
    let set = Command::new("xdg-mime").args(["default", file_name, &mime_type]).stderr(Stdio::null()).status();
    if !set.is_ok_and(|status| status.success()) {
        log::warn!("Couldn't make Ligma handle {scheme}:// links");
    }
    let _ = Command::new("update-desktop-database").arg(&dir).stderr(Stdio::null()).status();
}
