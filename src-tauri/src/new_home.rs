//! Ligma's home page (Settings > General > Home, on by default): the Home
//! tab shows `dist/home.html` in place of Figma's file browser. Starred,
//! suggestions, Recents, Shared with you, Drafts, teams, search, the inbox
//! and organizing files, read from and sent to Figma with the user's session
//!
//! The page needs www.figma.com as its origin, for the session's cookies,
//! but none of Figma's home page, which is megabytes of script. So Home
//! loads `URL`, a tiny text file on www.figma.com with no
//! Content-Security-Policy, and `PAGE_JS` swaps the page in once that has
//! loaded. Files opened from it go to their own tabs like any link from
//! Home (see `tabs::on_navigation`)

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Url};

use crate::settings::{ColorScheme, Settings};

/// Where Home loads while on. The query marks it for `PAGE_JS`
pub const URL: &str = "https://www.figma.com/.well-known/security.txt?ligma-home";

const HTML: &str = include_str!("../../dist/home.html");
const THEMES_JS: &str = include_str!("../../dist/themes.js");

/// Runs in the Home tab. Replaces the text file's page with
/// `__LIGMA_HOME_HTML__` and runs its scripts, which the page's lack of a
/// Content-Security-Policy allows
const PAGE_JS: &str = r##"(() => {
  if (location.hostname !== "www.figma.com" || location.pathname !== "/.well-known/security.txt" || location.search !== "?ligma-home" || window.top !== window) return;
  const html = __LIGMA_HOME_HTML__;
  const swap = () => {
    const doc = new DOMParser().parseFromString(html, "text/html");
    document.replaceChild(document.adoptNode(doc.documentElement), document.documentElement);
    // Scripts parsed elsewhere don't run; fresh ones do, in order
    for (const old of document.querySelectorAll("script")) {
      const script = document.createElement("script");
      script.textContent = old.textContent;
      old.replaceWith(script);
    }
  };
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", swap, { once: true });
  else swap();
})()"##;

/// Runs in every Figma tab. The few account settings the page leaves to
/// Figma (email, two-factor, deleting the account or the public profile)
/// open Figma's file browser at `#ligma-settings=<tab>`, and this opens its
/// settings dialog on that tab, as its account menu would. Figma has no
/// link to the dialog. Its own markers find the menu and the tab, and the
/// file browser is left as it is if they've gone
pub const SETTINGS_JS: &str = r##"(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window) return;
  const match = /^#ligma-settings=(account|community|notifications|security)$/.exec(location.hash);
  if (!match) return;
  history.replaceState(history.state, "", location.pathname + location.search);
  const tab = match[1].toUpperCase();
  // Figma's menus open on the pointer, not on click()
  const press = (el) => {
    const r = el.getBoundingClientRect();
    const at = { bubbles: true, cancelable: true, composed: true, clientX: r.x + r.width / 2, clientY: r.y + r.height / 2, button: 0, pointerId: 1, pointerType: "mouse", isPrimary: true };
    el.dispatchEvent(new PointerEvent("pointerdown", at));
    el.dispatchEvent(new MouseEvent("mousedown", at));
    el.dispatchEvent(new PointerEvent("pointerup", at));
    el.dispatchEvent(new MouseEvent("mouseup", at));
    el.dispatchEvent(new MouseEvent("click", at));
  };
  // Each pressed once a second at most, so a menu or dialog still opening
  // isn't closed again
  const last = { menu: 0, item: 0 };
  const started = Date.now();
  const timer = setInterval(() => {
    const now = Date.now();
    if (now - started > 30000) return clearInterval(timer);
    const trigger = document.querySelector(`[role=dialog] [role=tab][id$="-${tab}-trigger"]`);
    if (trigger) {
      clearInterval(timer);
      if (trigger.getAttribute("aria-selected") !== "true") press(trigger);
      return;
    }
    const item = document.querySelector("[data-onboarding-key=settings-nav-bar-item]");
    if (item) {
      if (now - last.item > 1000) {
        last.item = now;
        press(item);
      }
      return;
    }
    const profile = document.querySelector("[data-testid=ProfileButton]");
    if (profile && profile.getAttribute("aria-expanded") !== "true" && now - last.menu > 1000 && now - last.item > 1000) {
      last.menu = now;
      press(profile);
    }
  }, 200);
})()"##;

static ON: AtomicBool = AtomicBool::new(false);

/// A new tab starts as the launcher (`ligmaHomeNewTabSearch`)
static SEARCH: AtomicBool = AtomicBool::new(true);

/// The Figma account the page is showing (its user id), so turning the page
/// off opens Figma's file browser on that same account
static ACCOUNT: Mutex<Option<String>> = Mutex::new(None);

/// The page it opens on (`ligmaHomeStart`), passed as the URL's fragment
static START: Mutex<String> = Mutex::new(String::new());

/// The pages it can open on; anything else opens on Home
const STARTS: [&str; 5] = ["home", "recents", "starred", "shared", "drafts"];

fn start(settings: &Settings) -> String {
    let start = settings.ligma_home_start.as_str();
    if STARTS.contains(&start) { start } else { "home" }.to_owned()
}

/// Call at launch, before any tab
pub fn init(settings: &Settings) {
    ON.store(settings.ligma_home, Ordering::Relaxed);
    SEARCH.store(settings.ligma_home_new_tab_search, Ordering::Relaxed);
    *START.lock().unwrap() = start(settings);
}

/// What Home loads: Ligma's home page or Figma's file browser, on the
/// account Ligma's page was last showing (Figma's `fuid` picks it)
pub fn home_url() -> Url {
    if ON.load(Ordering::Relaxed) {
        let mut url: Url = URL.parse().unwrap();
        url.set_fragment(Some(&START.lock().unwrap()));
        return url;
    }
    let mut url: Url = crate::tabs::HOME_URL.parse().unwrap();
    if let Some(account) = ACCOUNT.lock().unwrap().as_deref() {
        url.query_pairs_mut().append_pair("fuid", account);
    }
    url
}

/// Whether a new tab starts as the launcher, its search over the current
/// tab (see launcher.rs)
pub fn launcher_on() -> bool {
    ON.load(Ordering::Relaxed) && SEARCH.load(Ordering::Relaxed)
}

/// What a new tab loads: Ligma's home page while it's on, on `view` or its
/// start page, marked `tab` so it opens files in place. `None` for Figma's
/// file browser
pub fn new_tab_url(view: Option<&str>) -> Option<Url> {
    if !ON.load(Ordering::Relaxed) {
        return None;
    }
    let mut url: Url = URL.parse().unwrap();
    let view = view.map_or_else(|| START.lock().unwrap().clone(), str::to_owned);
    url.set_fragment(Some(&format!("{view}&tab")));
    Some(url)
}

/// The launcher's page: Ligma's home page as its search alone
pub fn launcher_url() -> Url {
    let mut url: Url = URL.parse().unwrap();
    url.set_fragment(Some("home&launcher"));
    url
}

/// Whether `url` is Ligma's home page, on whichever page
pub fn is_url(url: &Url) -> bool {
    let mut url = url.clone();
    url.set_fragment(None);
    url.as_str() == URL
}

/// Whether Home loading `url` is Figma sending it to its file browser after
/// signing in, with Ligma's home page on. The page sends a signed-out Home
/// to Figma's login page, and Figma's links from the page open new tabs, so
/// only signing in loads the bare file browser in Home. Not the page that
/// redeems a Google sign-in (auth.rs) or opens account settings
pub fn is_sign_in_landing(url: &Url) -> bool {
    ON.load(Ordering::Relaxed)
        && url.host_str() == Some("www.figma.com")
        && matches!(url.path(), "/files" | "/files/" | "/files/recents" | "/files/recent")
        && url.fragment().is_none()
        && !url.query_pairs().any(|(key, _)| key == "ligma_signin")
}

/// `PAGE_JS`, for the Home tab. Its themes come inline: the page can't load
/// Ligma's files from figma.com
pub fn page_js() -> String {
    let html = HTML.replace(r#"<script src="themes.js"></script>"#, &format!("<script>{THEMES_JS}</script>"));
    PAGE_JS.replace("__LIGMA_HOME_HTML__", &serde_json::to_string(&html).unwrap())
}

/// Origin of the links the page opens to ask Ligma for something: a color
/// scheme picked in its account menu's Change theme, Settings, or to say
/// which account it's on
pub const SIGNAL_HOST: &str = "home.ligma.invalid";

/// A request from the page in tab `tab`, taken only from Home or a tab
/// showing the page. Not from within the webview's own callback, which is
/// still deciding on the page
pub fn on_signal(app: &AppHandle, tab: u32, url: &Url) {
    if tab != crate::tabs::HOME_ID && !crate::tabs::shows_url(app, tab, is_url) {
        return;
    }
    let path = url.path().to_owned();
    let value = url.query_pairs().find(|(key, _)| key == "value").map(|(_, value)| value.into_owned());
    // A Figma user id is all digits
    if path == "/account" {
        if let Some(id) = value.filter(|id| !id.is_empty() && id.len() < 32 && id.bytes().all(|b| b.is_ascii_digit())) {
            *ACCOUNT.lock().unwrap() = Some(id);
        }
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || match path.as_str() {
        "/settings" => {
            if let Err(error) = crate::settings::open_window(&app) {
                log::warn!("Couldn't open Settings: {error}");
            }
        }
        "/scheme" => {
            let scheme = match value.as_deref() {
                Some("system") => ColorScheme::System,
                Some("light") => ColorScheme::Light,
                Some("dark") => ColorScheme::Dark,
                _ => return,
            };
            let changed = crate::settings::update_blocking(&app, |settings| {
                let changed = settings.color_scheme != scheme;
                settings.color_scheme = scheme;
                changed
            });
            match changed {
                Ok(Some(settings)) => crate::settings::show_in_window(&app, &settings),
                Ok(None) => {}
                Err(error) => log::error!("Couldn't save settings: {error}"),
            }
        }
        _ => {}
    });
}

/// Moves Home to the other page when the setting changes
pub fn apply_settings(app: &AppHandle, settings: &Settings) {
    SEARCH.store(settings.ligma_home_new_tab_search, Ordering::Relaxed);
    let switched = ON.swap(settings.ligma_home, Ordering::Relaxed) != settings.ligma_home;
    let moved = {
        let start = start(settings);
        let mut current = START.lock().unwrap();
        let moved = *current != start;
        *current = start;
        moved
    };
    // A new start page shows at once: the fragment changes, the page goes
    // there without loading again
    if switched || (moved && settings.ligma_home) {
        crate::tabs::set_home_url(app, home_url());
    }
}
