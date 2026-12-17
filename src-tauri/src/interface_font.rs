//! Interface font (Settings > Appearance): a font of the user's, installed
//! or from Google Fonts, in place of Inter in Figma's interface and in
//! Ligma's own. Designs keep their fonts, as does what Figma draws on the
//! canvas itself (rulers, selection sizes, frame names), whose renderer
//! has Inter built in
//!
//! Figma's pages take it with the themes (`Page` in appearance.rs), and
//! Ligma's own with the theme colors (`tabs::theme`, `dist/font.js`). A
//! Google font is loaded by each page from fonts.googleapis.com, which
//! Figma's Content-Security-Policy allows, in every upright weight the
//! family has (`google_fonts.txt`, from `npm run google-fonts`)

use serde::Serialize;
use tauri::Webview;

use crate::settings::{FontSource, Settings};

/// Google Fonts' families, most popular first: the family, a tab, then
/// the weights to ask for, if more than 400
const GOOGLE_FONTS: &str = include_str!("google_fonts.txt");

/// The interface font, for pages
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Font {
    pub family: String,
    /// Google Fonts' stylesheet for it, if it comes from there
    pub css: Option<String>,
}

fn google_fonts() -> impl Iterator<Item = (&'static str, &'static str)> {
    GOOGLE_FONTS
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('\t'))
}

/// `family` and its weights as Google's CSS API takes them, as in
/// `family=Open+Sans:wght@300..800`
fn query(family: &str, weights: &str) -> String {
    let mut query = String::new();
    for byte in family.bytes() {
        match byte {
            b' ' => query.push('+'),
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => query.push(byte as char),
            _ => query.push_str(&format!("%{byte:02X}")),
        }
    }
    if !weights.is_empty() {
        query.push(':');
        query.push_str(weights);
    }
    query
}

fn css_url(query: &str) -> String {
    format!("https://fonts.googleapis.com/css2?family={query}&display=swap")
}

/// The interface font picked in `settings`, if not Inter
pub fn from_settings(settings: &Settings) -> Option<Font> {
    let family = settings.interface_font.trim();
    if family.is_empty() {
        return None;
    }
    let css = (settings.interface_font_source == FontSource::Google).then(|| {
        // One not in the list is asked for at 400
        let weights = google_fonts().find(|(name, _)| *name == family).map_or("", |(_, weights)| weights);
        css_url(&query(family, weights))
    });
    Some(Font { family: family.to_owned(), css })
}

/// A Google font, for the settings window to list and show in itself
#[derive(Serialize)]
struct GoogleFont {
    family: &'static str,
    /// For `css2?family=`
    query: String,
}

#[derive(Serialize)]
pub struct Fonts {
    installed: Vec<String>,
    google: Vec<GoogleFont>,
}

/// The fonts the settings window offers: those installed, by name, and
/// Google Fonts', most popular first
#[tauri::command]
pub async fn get_interface_fonts(webview: Webview) -> Option<Fonts> {
    if !crate::settings::from_settings_window(&webview) {
        return None;
    }
    let mut installed: Vec<String> =
        tauri::async_runtime::spawn_blocking(installed).await.unwrap_or_default().iter().map(|name| name.trim().to_owned()).collect();
    // Hidden system fonts (macOS `.SF NS`) and vertical ones (Windows `@MS Gothic`)
    installed.retain(|name| !name.is_empty() && !name.starts_with(['.', '@']));
    installed.sort_by_cached_key(|name| name.to_lowercase());
    installed.dedup();
    let google = google_fonts().map(|(family, weights)| GoogleFont { family, query: query(family, weights) }).collect();
    Some(Fonts { installed, google })
}

/// The installed font families, from CoreText, which WebKit finds fonts
/// with
#[cfg(target_os = "macos")]
fn installed() -> Vec<String> {
    use std::ffi::{c_char, CStr};

    use objc2::msg_send;
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;

    #[link(name = "CoreText", kind = "framework")]
    extern "C" {
        /// A CFArray of CFStrings, toll-free an NSArray of NSStrings
        fn CTFontManagerCopyAvailableFontFamilyNames() -> *mut AnyObject;
    }

    autoreleasepool(|_| unsafe {
        let names = CTFontManagerCopyAvailableFontFamilyNames();
        if names.is_null() {
            return Vec::new();
        }
        let count: usize = msg_send![names, count];
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let name: *mut AnyObject = msg_send![names, objectAtIndex: i];
            let utf8: *const c_char = msg_send![name, UTF8String];
            if !utf8.is_null() {
                out.push(CStr::from_ptr(utf8).to_string_lossy().into_owned());
            }
        }
        let _: () = msg_send![names, release];
        out
    })
}

/// The installed font families, from GDI, whose names Chromium also takes
#[cfg(windows)]
fn installed() -> Vec<String> {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::Graphics::Gdi::{EnumFontFamiliesExW, GetDC, ReleaseDC, DEFAULT_CHARSET, LOGFONTW, RASTER_FONTTYPE, TEXTMETRICW};

    unsafe extern "system" fn add(font: *const LOGFONTW, _: *const TEXTMETRICW, kind: u32, names: LPARAM) -> i32 {
        // Bitmap fonts (System, Terminal, ...), which Chromium can't draw
        if kind & RASTER_FONTTYPE != 0 {
            return 1;
        }
        let names = &mut *(names.0 as *mut Vec<String>);
        let face = &(*font).lfFaceName;
        let len = face.iter().position(|&c| c == 0).unwrap_or(face.len());
        names.push(String::from_utf16_lossy(&face[..len]));
        1
    }

    let mut names: Vec<String> = Vec::new();
    // Every family, once for each character set it has
    let font = LOGFONTW { lfCharSet: DEFAULT_CHARSET, ..Default::default() };
    unsafe {
        let dc = GetDC(None);
        EnumFontFamiliesExW(dc, &font, Some(add), LPARAM(&mut names as *mut Vec<String> as isize), 0);
        ReleaseDC(None, dc);
    }
    names
}

/// The installed font families, from fontconfig, which Chromium finds
/// fonts with
#[cfg(target_os = "linux")]
fn installed() -> Vec<String> {
    use std::process::{Command, Stdio};

    let Ok(out) = Command::new("fc-list").args(["--format", "%{family[0]}\n"]).stderr(Stdio::null()).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout).lines().map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(family: &str, source: FontSource) -> Settings {
        Settings { interface_font: family.into(), interface_font_source: source, ..Settings::default() }
    }

    #[test]
    fn inter_by_default() {
        assert_eq!(from_settings(&Settings::default()), None);
        assert_eq!(from_settings(&settings("  ", FontSource::Google)), None);
    }

    #[test]
    fn installed_fonts_need_no_stylesheet() {
        let font = from_settings(&settings("SF Pro", FontSource::Installed)).unwrap();
        assert_eq!(font, Font { family: "SF Pro".into(), css: None });
    }

    #[test]
    fn google_fonts_come_in_their_weights() {
        let font = from_settings(&settings("Open Sans", FontSource::Google)).unwrap();
        assert!(font.css.unwrap().starts_with("https://fonts.googleapis.com/css2?family=Open+Sans:wght@"));
    }

    #[test]
    fn unknown_google_fonts_are_asked_for_by_name() {
        let font = from_settings(&settings("Not A Font!", FontSource::Google)).unwrap();
        assert_eq!(font.css.as_deref(), Some("https://fonts.googleapis.com/css2?family=Not+A+Font%21&display=swap"));
    }

    #[test]
    fn every_google_font_has_a_query() {
        let fonts: Vec<_> = google_fonts().collect();
        assert!(fonts.len() > 1000);
        assert!(fonts.iter().all(|(family, weights)| !family.is_empty() && (weights.is_empty() || weights.starts_with("wght@"))));
    }
}
