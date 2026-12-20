//! Window frames of Ligma's own frameless windows (Windows only): the
//! settings window, the tab menu, tab previews and prompts. Windows 11
//! outlines them in the accent color when "Show accent color on title bars
//! and window borders" is on, and keeps a strip of frame a pixel or two
//! tall above the page in the caption color. Like Figma's windows, they get
//! no border, just the system shadow, and the strip takes the page's
//! background so it doesn't show. Windows 10 has neither and ignores this

use tauri::{AppHandle, Manager, WebviewWindow, Window};

/// DWMWA_BORDER_COLOR
const BORDER_COLOR: u32 = 34;
/// DWMWA_CAPTION_COLOR
const CAPTION_COLOR: u32 = 35;
/// DWMWA_COLOR_NONE: no border at all
const COLOR_NONE: u32 = 0xFFFF_FFFE;
/// DWMWA_COLOR_DEFAULT: the system's color
const COLOR_DEFAULT: u32 = 0xFFFF_FFFF;

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(hwnd: isize, attribute: u32, value: *const core::ffi::c_void, size: u32) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn ShowWindow(hwnd: isize, command: i32) -> i32;
    fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    fn FindWindowExW(parent: isize, after: isize, class: *const u16, title: *const u16) -> isize;
    fn GetWindowThreadProcessId(hwnd: isize, process: *mut u32) -> u32;
}

/// The owner, in `SetWindowLongPtrW`
const GWLP_HWNDPARENT: i32 = -8;

const SW_HIDE: i32 = 0;
const SW_SHOWNOACTIVATE: i32 = 4;

const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_FRAMECHANGED: u32 = 0x0020;

/// Whether `window` is the one in front taking input. Not its own focus,
/// which moves to its webview once that takes the keys
pub fn is_foreground(window: &WebviewWindow) -> bool {
    let Ok(hwnd) = window.hwnd() else {
        return false;
    };
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() == hwnd }
}

/// Has Windows work out `window`'s frame again. A window made hidden keeps
/// the default frame, title bar and all, until it's first shown, so a size
/// set meanwhile comes out a title bar too tall. Call right after building
/// a hidden frameless window
pub fn refresh(window: &WebviewWindow) {
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    unsafe {
        SetWindowPos(
            hwnd.0 as isize,
            0,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Makes `owner` the window `window` is kept above and closed with
pub fn set_owner(window: &WebviewWindow, owner: &Window) {
    let (Ok(hwnd), Ok(owner)) = (window.hwnd(), owner.hwnd()) else {
        return;
    };
    unsafe {
        SetWindowLongPtrW(hwnd.0 as isize, GWLP_HWNDPARENT, owner.0 as isize);
    }
}

/// Shows or hides `window` without activating it, so the window that has
/// focus keeps it. Tauri's `show` only does that for a new window
pub fn show_inactive(window: &WebviewWindow, shown: bool) {
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    unsafe {
        ShowWindow(hwnd.0 as isize, if shown { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}

/// Hides every window of Ligma's titled `title`, those Tauri no longer
/// knows of too
pub fn hide_titled(title: &str) {
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    let id = std::process::id();
    let mut after = 0;
    loop {
        let hwnd = unsafe { FindWindowExW(0, after, std::ptr::null(), title.as_ptr()) };
        if hwnd == 0 {
            return;
        }
        let mut process = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut process);
            if process == id {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
        after = hwnd;
    }
}

/// Shows and hides `window` at once, without Windows' fade, for one whose
/// page animates itself
pub fn no_transitions(window: &WebviewWindow) {
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    // DWMWA_TRANSITIONS_FORCEDISABLED
    let disabled: i32 = 1;
    unsafe {
        DwmSetWindowAttribute(hwnd.0 as isize, 3, (&disabled as *const i32).cast(), 4);
    }
}

/// Takes `window`'s border away and gives the strip above its page the
/// active theme's background
pub fn match_theme(window: &WebviewWindow) {
    let theme = crate::tabs::theme(window.app_handle());
    let caption = theme
        .as_ref()
        .and_then(|theme| crate::settings::theme_color(theme, "bg"))
        // COLORREF: 0x00bbggrr
        .map_or(COLOR_DEFAULT, |color| u32::from_le_bytes([color.0, color.1, color.2, 0]));
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    for (attribute, color) in [(BORDER_COLOR, COLOR_NONE), (CAPTION_COLOR, caption)] {
        unsafe {
            DwmSetWindowAttribute(hwnd.0 as isize, attribute, (&color as *const u32).cast(), 4);
        }
    }
}

/// `match_theme` for every window but those with tabs, after the theme
/// changed
pub fn match_theme_all(app: &AppHandle) {
    for (label, window) in app.webview_windows() {
        if !crate::tabs::is_tab_window(&label) {
            match_theme(&window);
        }
    }
}
