//! Puts text on the clipboard. On Linux through Electron, whose clipboard
//! works on Wayland by itself. The clipboard plugin's needs X11 there unless
//! the desktop has wlr's data control, and a Flatpak on GNOME has neither
use tauri::AppHandle;

pub fn write(app: &AppHandle, text: String) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    return crate::electron::write_clipboard(app, &text);
    #[cfg(not(target_os = "linux"))]
    {
        use tauri_plugin_clipboard_manager::ClipboardExt;
        app.clipboard().write_text(text).map_err(|error| error.to_string())
    }
}
