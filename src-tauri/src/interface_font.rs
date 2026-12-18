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
    // Hidden system fonts (macOS `.SF NS`) and vertical ones (Windows `@MS Gothic`).
    // Inter is the default, listed first: picked as a font of its own, it
    // would lose its 450 weight and its own features
    installed.retain(|name| !name.is_empty() && !name.starts_with(['.', '@']) && name != "Inter");
    installed.sort_by_cached_key(|name| name.to_lowercase());
    installed.dedup();
    let google =
        google_fonts().filter(|(family, _)| *family != "Inter").map(|(family, weights)| GoogleFont { family, query: query(family, weights) }).collect();
    Some(Fonts { installed, google })
}

/// The installed font families, from CoreText, which WebKit finds fonts
/// with. Those without Latin letters are left out: other scripts' (Geeza
/// Pro), whose interface would stay in Inter, and symbol ones (Wingdings),
/// which would turn it into pictures
#[cfg(target_os = "macos")]
fn installed() -> Vec<String> {
    use std::ffi::{c_char, c_void, CStr};

    use objc2::msg_send;
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;

    #[link(name = "CoreText", kind = "framework")]
    extern "C" {
        /// A CFArray of CFStrings, toll-free an NSArray of NSStrings
        fn CTFontManagerCopyAvailableFontFamilyNames() -> *mut AnyObject;
        fn CTFontCreateWithName(name: *const c_void, size: f64, matrix: *const c_void) -> *const c_void;
        fn CTFontCopyCharacterSet(font: *const c_void) -> *const c_void;
        fn CTFontGetSymbolicTraits(font: *const c_void) -> u32;
    }
    /// `kCTFontClassMaskTrait` and `kCTFontSymbolicClass`
    const CLASS_MASK: u32 = 15 << 28;
    const SYMBOLIC: u32 = 12 << 28;
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFCharacterSetIsCharacterMember(set: *const c_void, character: u16) -> bool;
        fn CFRelease(cf: *const c_void);
    }

    // The characters a symbol font maps its pictures from aren't in its set,
    // though CoreText finds glyphs for them. Some draw pictures for letters
    // they have (Bodoni Ornaments), and are of the symbol class
    let has_letters = |name: *mut AnyObject| unsafe {
        let font = CTFontCreateWithName(name.cast(), 12.0, std::ptr::null());
        if font.is_null() {
            return false;
        }
        let set = CTFontCopyCharacterSet(font);
        let has = !set.is_null()
            && CTFontGetSymbolicTraits(font) & CLASS_MASK != SYMBOLIC
            && ('a'..='z').chain('A'..='Z').all(|c| CFCharacterSetIsCharacterMember(set, c as u16));
        if !set.is_null() {
            CFRelease(set);
        }
        CFRelease(font);
        has
    };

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
            if !utf8.is_null() && has_letters(name) {
                out.push(CStr::from_ptr(utf8).to_string_lossy().into_owned());
            }
        }
        let _: () = msg_send![names, release];
        out
    })
}

/// The installed font families, from DirectWrite, whose names Chromium
/// matches. GDI's would differ for a family of many weights (`Aabak Bold`)
/// or a long name (cut at 31 characters), which then match nothing. Those
/// without Latin letters are left out, as on macOS, along with symbol ones
#[cfg(windows)]
fn installed() -> Vec<String> {
    use windows::core::{w, BOOL};
    use windows::Win32::Graphics::DirectWrite::{
        DWriteCreateFactory, IDWriteFactory, IDWriteFontFamily, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_WEIGHT_NORMAL,
    };

    unsafe fn name(family: &IDWriteFontFamily) -> windows::core::Result<Option<String>> {
        let font = family.GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL)?;
        if font.IsSymbolFont().as_bool() {
            return Ok(None);
        }
        for letter in ('a'..='z').chain('A'..='Z') {
            if !font.HasCharacter(letter as u32)?.as_bool() {
                return Ok(None);
            }
        }
        let names = family.GetFamilyNames()?;
        let (mut index, mut exists) = (0, BOOL(0));
        names.FindLocaleName(w!("en-us"), &mut index, &mut exists)?;
        if !exists.as_bool() {
            index = 0;
        }
        let len = names.GetStringLength(index)? as usize;
        let mut buffer = vec![0u16; len + 1];
        names.GetString(index, &mut buffer)?;
        Ok(Some(String::from_utf16_lossy(&buffer[..len])))
    }

    let families = || -> windows::core::Result<Vec<String>> {
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut collection = None;
            factory.GetSystemFontCollection(&mut collection, false)?;
            let Some(collection) = collection else {
                return Ok(Vec::new());
            };
            Ok((0..collection.GetFontFamilyCount())
                .filter_map(|i| collection.GetFontFamily(i).ok())
                .filter_map(|family| name(&family).ok().flatten())
                .collect())
        }
    };
    families().unwrap_or_default()
}

/// The installed font families, from fontconfig, which Chromium finds
/// fonts with
#[cfg(target_os = "linux")]
fn installed() -> Vec<String> {
    use std::process::{Command, Stdio};

    // Those that write English, less symbol ones (Wingdings), which
    // fontconfig counts as writing it with their pictures
    let Ok(out) = Command::new("fc-list").args([":lang=en", "--format", "%{symbol}\t%{family[0]}\n"]).stderr(Stdio::null()).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(symbol, _)| !symbol.eq_ignore_ascii_case("true"))
        .map(|(_, family)| family.to_owned())
        .collect()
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

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn installed_fonts_have_letters() {
        let fonts = installed();
        assert!(fonts.iter().any(|name| name == "Arial"));
        assert!(!fonts.iter().any(|name| name == "Wingdings" || name == "Webdings"));
        #[cfg(target_os = "macos")]
        assert!(!fonts.iter().any(|name| name == "Bodoni Ornaments"));
    }

    #[test]
    fn every_google_font_has_a_query() {
        let fonts: Vec<_> = google_fonts().collect();
        assert!(fonts.len() > 1000);
        assert!(fonts.iter().all(|(family, weights)| !family.is_empty() && (weights.is_empty() || weights.starts_with("wght@"))));
    }
}
