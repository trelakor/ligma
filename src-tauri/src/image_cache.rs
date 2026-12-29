//! The image cache (Settings > Images > Image cache): images of the files
//! you open are kept on the disk, so opening a file again reads them from
//! there instead of downloading them again. Off by default, as it takes
//! storage
//!
//! The browser's own cache has them too, but it's small: a file with 2 GB of
//! images was downloaded whole again minutes after it was closed. It also
//! can't tell they're the same images once Figma signs their addresses anew,
//! every few days. `image_cache.js` answers the downloads from the disk, for the
//! page to go on as if they'd been downloaded, whatever draws them.
//! Figma's server is still asked for each image's address first, which it
//! only gives to those who may see the image
//!
//! The images are in the page's own storage, a database in the webview's
//! profile, for Ligma to have no part in reading them. They're under the
//! SHA-1 of their bytes, which is what Figma's addresses end in, so one in
//! several files is kept once
//!
//! Once the limit's reached, what stays is what was used most recently and
//! most often: an image's worth is the time it was last used, put later for
//! each time before that, which counts half as much for every week that's
//! passed, and small images a little more than large ones. The least worth
//! goes first, and only for something clearly worth more, so a file larger
//! than the limit keeps the same part of its images rather than pushing them
//! out by turns
//!
//! It's for all files but those left out (`imageCacheSkipped`), or only for
//! chosen ones (`imageCacheChosen`), in Settings and in tabs' menus

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Webview};

use crate::settings::{ImageCache, Settings};

const PAGE_JS: &str = include_str!("image_cache.js");

const GB: u64 = 1024 * 1024 * 1024;

/// How long the page has to answer Settings
const ANSWER_TIMEOUT: Duration = Duration::from_secs(20);

/// What `PAGE_JS` goes by, `limit` in bytes. `rev` is when it last changed, for a
/// page to tell it from an older one in `localStorage`
#[derive(Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    on: bool,
    rev: u64,
    limit: u64,
    /// Keys of the files it's for where `only`, else of those it isn't for
    files: Vec<String>,
    only: bool,
}

impl Config {
    fn new(settings: &Settings) -> Self {
        let only = settings.image_cache == ImageCache::Chosen;
        let files = if only { &settings.image_cache_chosen } else { &settings.image_cache_skipped };
        Self {
            on: settings.image_cache != ImageCache::Off,
            rev: 0,
            limit: u64::from(settings.image_cache_limit_gb.max(1)) * GB,
            files: files.keys().cloned().collect(),
            only,
        }
    }
}

/// The settings pages have
static CONFIG: Mutex<Option<Config>> = Mutex::new(None);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}

/// Call at launch, before any tab
pub fn init(settings: &Settings) {
    *CONFIG.lock().unwrap() = Some(Config { rev: now(), ..Config::new(settings) });
}

/// `PAGE_JS`, for a new Figma tab
pub fn page_js() -> String {
    let config = CONFIG.lock().unwrap().clone().unwrap_or_default();
    PAGE_JS.replace("__LIGMA_IMAGE_CACHE__", &serde_json::to_string(&config).unwrap())
}

/// Sends changed settings to every loaded tab
pub fn apply_settings(app: &AppHandle, settings: &Settings) {
    let script = {
        let mut current = CONFIG.lock().unwrap();
        let next = Config { rev: current.as_ref().map_or(0, |config| config.rev), ..Config::new(settings) };
        if current.as_ref() == Some(&next) {
            return;
        }
        let next = Config { rev: now().max(next.rev + 1), ..next };
        let script = format!("window.__ligmaImageCache?.apply({})", serde_json::to_string(&next).unwrap());
        *current = Some(next);
        script
    };
    for webview in crate::tabs::scriptable_tabs(app) {
        let _ = webview.eval(&script);
    }
}

/// Whether images of file `key` are kept, or None while none are of any
pub fn keeps(app: &AppHandle, key: &str) -> Option<bool> {
    let settings = crate::settings::current(app);
    match settings.image_cache {
        ImageCache::Off => None,
        ImageCache::All => Some(!settings.image_cache_skipped.contains_key(key)),
        ImageCache::Chosen => Some(settings.image_cache_chosen.contains_key(key)),
    }
}

fn set(settings: &mut Settings, key: String, name: String, keep: bool) {
    let only = settings.image_cache == ImageCache::Chosen;
    let files = if only { &mut settings.image_cache_chosen } else { &mut settings.image_cache_skipped };
    if keep == only {
        files.insert(key, name);
    } else {
        files.remove(&key);
    }
}

/// From a tab's menu
pub fn set_kept(app: &AppHandle, key: String, keep: bool) {
    let app = app.clone();
    // Saving waits for other changes
    std::thread::spawn(move || {
        let name = crate::tabs::file_names(&app).remove(&key).unwrap_or_default();
        match crate::settings::update_blocking(&app, |settings| {
            set(settings, key, name, keep);
            true
        }) {
            Ok(Some(settings)) => crate::settings::show_in_window(&app, &settings),
            Ok(None) => {}
            Err(error) => log::warn!("Couldn't save which files keep images: {error}"),
        }
    });
}

/// Has a Figma page `run` ("read" or "clear") on the cache and gives its
/// answer: `{ bytes }`. None with no page to ask
fn ask(app: &AppHandle, run: &str) -> Option<serde_json::Value> {
    static ASKED: AtomicU64 = AtomicU64::new(0);
    let webview = crate::tabs::scriptable_tabs(app)
        .into_iter()
        .find(|webview| webview.url().is_ok_and(|url| url.scheme() == "https" && url.host_str() == Some("www.figma.com")))?;
    let id = ASKED.fetch_add(1, Ordering::Relaxed);
    let asked = serde_json::to_string(&(id, run)).unwrap();
    webview.eval(format!("window.__ligmaImageCache?.ask({})", &asked[1..asked.len() - 1])).ok()?;
    let started = Instant::now();
    // Async results don't come back through `eval_with_callback`, so it's
    // read again until there
    while started.elapsed() < ANSWER_TIMEOUT {
        std::thread::sleep(Duration::from_millis(30));
        let (tx, rx) = std::sync::mpsc::channel();
        let read = format!("(() => {{ const all = window.__ligmaImageCache?.answers; const answer = all?.[{id}] ?? null; if (answer) delete all[{id}]; return answer; }})()");
        webview.eval_with_callback(read, move |json| drop(tx.send(json))).ok()?;
        let answer: serde_json::Value = serde_json::from_str(&rx.recv_timeout(Duration::from_secs(5)).ok()?).ok()?;
        if answer.is_null() {
            continue;
        }
        if let Some(error) = answer.get("error") {
            log::warn!("Couldn't {run} the image cache: {error}");
            return None;
        }
        return Some(answer);
    }
    None
}

/// What `run` leaves, with the open files, for the settings window to list
fn shown(app: &AppHandle, run: &str) -> serde_json::Value {
    let bytes = ask(app, run).map(|answer| answer["bytes"].clone());
    serde_json::json!({ "bytes": bytes, "open": crate::tabs::file_names(app) })
}

/// What's kept, for the settings window
#[tauri::command]
pub async fn get_image_cache(app: AppHandle, webview: Webview) -> Option<serde_json::Value> {
    if !crate::settings::from_settings_window(&webview) {
        return None;
    }
    tauri::async_runtime::spawn_blocking(move || shown(&app, "read")).await.ok()
}

/// Deletes all the images kept, and gives what's left
#[tauri::command]
pub async fn clear_image_cache(app: AppHandle, webview: Webview) -> Option<serde_json::Value> {
    if !crate::settings::from_settings_window(&webview) {
        return None;
    }
    tauri::async_runtime::spawn_blocking(move || shown(&app, "clear")).await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_reach_the_page() {
        let settings = Settings { image_cache_limit_gb: 2, image_cache_skipped: [("a".to_owned(), "A".to_owned())].into(), ..Settings::default() };
        let config = serde_json::to_value(Config::new(&settings)).unwrap();
        assert_eq!(config, serde_json::json!({ "on": false, "rev": 0, "limit": 2 * GB, "files": ["a"], "only": false }));
    }

    #[test]
    fn a_file_is_left_out_of_all_or_chosen() {
        let mut settings = Settings { image_cache: ImageCache::All, ..Settings::default() };
        let mut files = |cache, keep| {
            settings.image_cache = cache;
            set(&mut settings, "a".into(), "A".into(), keep);
            (settings.image_cache_skipped.len(), settings.image_cache_chosen.len())
        };
        assert_eq!(files(ImageCache::All, false), (1, 0));
        assert_eq!(files(ImageCache::All, true), (0, 0));
        assert_eq!(files(ImageCache::Chosen, true), (0, 1));
        assert_eq!(files(ImageCache::Chosen, false), (0, 0));
    }
}
