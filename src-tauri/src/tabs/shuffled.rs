//! What a user does with Ligma's tabs, windows and settings, in any order and
//! at once: after each, every tab's webview has to be where it should, shown
//! only where it is, and drawn by one of the renderers. In windows that are
//! never shown, with a data folder of its own and pages made up here, so
//! nothing's asked of Figma or the network, and nothing of the Ligma that runs
//!
//! `renderer-tests tabs::shuffled::longer --ignored --nocapture` goes on for a
//! minute from a random seed. `LIGMA_SHUFFLED="7 40"` does seeds 7 to 40, and
//! `LIGMA_SHUFFLED="open; split 1 2; + close 1"` those steps. One that fails
//! is said with its seed and the fewest of its steps that still do.
//! `LIGMA_SHUFFLED_OFF=1` leaves out the renderer, which takes the GPU, and
//! `LIGMA_SHUFFLED_LOG=1` says what Ligma logs too
//!
//! Each runs in a process of its own, as a crash or a hang is one of the
//! things looked for

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::str::FromStr;
use std::sync::mpsc;

use base64::Engine;
use tauri::PhysicalSize;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{take_pwstr, CallDevToolsProtocolMethodCompletedHandler, WebResourceRequestedEventHandler};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, GetRgnBox, GetWindowRgn, MapWindowPoints};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{w, Interface, HSTRING};

use super::*;
use crate::native_renderer as renderer;

// ------------------------------------------------------------------ pages

/// The file tab `file` is of
fn file_url(file: u32) -> Url {
    format!("https://www.figma.com/design/madeup{file}/Made-up-{file}").parse().unwrap()
}

/// The blank page a tab's made with and what's to be loaded in it once its
/// requests are answered here, if it's one of Figma's
pub fn made_up(url: Url) -> (Url, Option<Url>) {
    match ON.load(Ordering::Relaxed) == 1 && is_figma(&url) {
        true => ("about:blank".parse().unwrap(), Some(url)),
        false => (url, None),
    }
}

static ON: AtomicU64 = AtomicU64::new(0);

/// The page at `url`, one of four scenes, or nothing where it isn't a file
fn page_of(url: &str) -> String {
    const SCENES: [&str; 4] = ["fills", "gradients", "borders", "blends"];
    let key = Url::parse(url).ok().and_then(|url| file_key(&url));
    let number = key.as_ref().and_then(|key| key.strip_prefix("madeup")?.parse::<usize>().ok());
    let (scene, root) = number.map_or_else(Default::default, |number| {
        let path = format!("{}/tests/visual/scenes/{}.zip", env!("CARGO_MANIFEST_DIR"), SCENES[number % SCENES.len()]);
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut zip.by_name("frames").unwrap(), &mut bytes).unwrap();
        let length = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let (end, forest) = (4 + length(0), 8 + length(4));
        let header: serde_json::Value = serde_json::from_slice(&bytes[8..forest]).unwrap();
        let end = end - header["ui"].as_u64().unwrap_or(0) as usize;
        (base64::engine::general_purpose::STANDARD.encode(&bytes[forest..end]), header["root"].to_string())
    });
    include_str!("made_up.html").replace("__NAME__", key.as_deref().unwrap_or("Files")).replace("__SCENE__", &scene).replace("__ROOT__", &root)
}

/// Answers all `webview` asks for, and loads `page` in it
pub fn load(webview: &Webview, page: Url) {
    let _ = webview.with_webview(move |platform| unsafe {
        let platform = platform.downcast_ref::<tauri_runtime_wry::Webview>().unwrap();
        let Ok(core) = platform.controller().CoreWebView2() else { return };
        let environment = platform.environment();
        let _ = core.cast::<ICoreWebView2_22>().and_then(|core| {
            core.AddWebResourceRequestedFilterWithRequestSourceKinds(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL)
        });
        let handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut uri = windows_core::PWSTR::null();
            args.Request()?.Uri(&mut uri)?;
            let uri = take_pwstr(uri);
            // Ligma's own answers those
            if uri.contains("/__ligma_native/") {
                return Ok(());
            }
            let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
            args.ResourceContext(&mut context)?;
            let response = if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT {
                let body = SHCreateMemStream(Some(page_of(&uri).as_bytes()));
                environment.CreateWebResourceResponse(body.as_ref(), 200, w!("OK"), w!("Content-Type: text/html; charset=utf-8"))?
            } else {
                environment.CreateWebResourceResponse(None, 404, w!("Not Found"), w!(""))?
            };
            args.SetResponse(&response)
        }));
        let mut token = 0;
        let _ = core.add_WebResourceRequested(&handler, &mut token);
        let _ = core.Navigate(&HSTRING::from(page.as_str()));
    });
}

// ------------------------------------------------------------------ steps

/// Something the user does. Tabs, windows and places are counted round, as
/// there may be fewer by then: tab 0 is the first after Home, window 0 the
/// main one
#[derive(Clone, Debug, PartialEq)]
struct Step {
    what: &'static str,
    with: Vec<i64>,
    /// Not waiting for the one before to be done
    at_once: bool,
}

/// What there is, how often, how many numbers it takes, up to which
const STEPS: &[(&str, usize, &[usize])] = &[
    ("open", 14, &[9]),
    ("close", 8, &[8]),
    ("select", 16, &[9]),
    ("home", 3, &[]),
    ("move", 3, &[8, 8]),
    ("pin", 3, &[8]),
    ("out", 5, &[8]),
    ("into", 5, &[8, 4]),
    ("there", 4, &[8, 4]),
    ("split", 9, &[8, 8]),
    ("swap", 4, &[4]),
    ("unsplit", 2, &[4]),
    ("ratio", 4, &[4, 100]),
    ("press", 4, &[4]),
    ("size", 5, &[4, 600, 400]),
    ("minimize", 2, &[4]),
    ("restore", 3, &[4]),
    ("screen", 3, &[4, 6]),
    ("zoom", 2, &[3]),
    ("panels", 2, &[2]),
    ("reload", 3, &[8]),
    ("go", 2, &[8, 12]),
    ("pan", 6, &[8]),
    ("later", 3, &[2]),
    ("rest", 2, &[]),
    ("wake", 3, &[]),
    ("renderer", 4, &[2]),
    ("lost", 1, &[]),
    ("crash", 2, &[8]),
    ("webview2", 1, &[400]),
    ("shut", 2, &[4]),
    ("scheme", 2, &[2]),
    ("theme", 2, &[3]),
    ("font", 2, &[3]),
    ("sleeps", 2, &[]),
    ("discord", 3, &[3]),
    ("update", 2, &[2]),
];

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}{}", if self.at_once { "+ " } else { "" }, self.what)?;
        self.with.iter().try_for_each(|number| write!(f, " {number}"))
    }
}

impl FromStr for Step {
    type Err = String;

    fn from_str(text: &str) -> Result<Step, String> {
        let text = text.trim();
        let (at_once, rest) = text.strip_prefix('+').map_or((false, text), |rest| (true, rest));
        let mut words = rest.split_whitespace();
        let name = words.next().unwrap_or_default();
        let &(what, _, most) = STEPS.iter().find(|(what, ..)| *what == name).ok_or(format!("no step {name:?}"))?;
        let with: Vec<i64> = words.map(|word| word.parse().map_err(|_| format!("{word:?} in {text:?}"))).collect::<Result<_, _>>()?;
        (with.len() == most.len()).then_some(Step { what, with, at_once }).ok_or(format!("{text:?} takes {} numbers", most.len()))
    }
}

fn read(steps: &str) -> Vec<Step> {
    steps.split(';').filter(|step| !step.trim().is_empty()).map(|step| step.parse().unwrap()).collect()
}

fn written(steps: &[Step]) -> String {
    steps.iter().map(Step::to_string).collect::<Vec<_>>().join("; ")
}

/// As the renderer's random edits are
struct Random(u64);

impl Random {
    fn seeded(seed: u64) -> Random {
        Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn below(&mut self, most: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % most.max(1) as u64) as usize
    }
}

fn shuffled(seed: u64, count: usize) -> Vec<Step> {
    let mut random = Random::seeded(seed);
    let all: usize = STEPS.iter().map(|(_, often, _)| often).sum();
    // A few tabs to start with, in half of them with the renderer on
    let mut steps: Vec<Step> = (0..3).map(|file| Step { what: "open", with: vec![file], at_once: false }).collect();
    if random.below(2) == 0 {
        steps.insert(0, Step { what: "renderer", with: vec![1], at_once: false });
    }
    while steps.len() < count {
        let mut at = random.below(all);
        let &(what, _, most) = STEPS.iter().find(|(_, often, _)| at.checked_sub(*often).map(|left| at = left).is_none()).unwrap();
        let with = most.iter().map(|&most| random.below(most) as i64).collect();
        steps.push(Step { what, with, at_once: random.below(5) == 0 });
        // In the middle of it
        if random.below(25) == 0 {
            steps.push(Step { what: "webview2", with: vec![random.below(400) as i64], at_once: true });
        }
    }
    steps
}

// --------------------------------------------------------------- the app

/// Longest a step may take, and Ligma to answer meanwhile, and while it makes
/// webviews, which WebView2 takes seconds over with the computer busy
const DONE_IN: Duration = Duration::from_secs(40);
const ANSWERS_IN: Duration = Duration::from_secs(4);
const MAKES_IN: Duration = Duration::from_secs(40);
const MAKES: [&str; 13] = ["open", "go", "out", "select", "home", "press", "close", "wake", "webview2", "crash", "split", "there", "swap"];
/// Longest till all's as it should be after, in seconds. The renderer's first
/// picture takes a slow computer without a GPU most of that, and a tab bar
/// that keeps ending is made again only after half a minute
const RIGHT_IN: u64 = 60;
/// And as it starts, which is WebView2's first on a computer just set up, as
/// GitHub's are, beside two more and all else that's tested first
const STARTS_IN: u64 = 120;
/// Another for that, for finding which steps go wrong sooner
const HURRY: &str = "LIGMA_SHUFFLED_HURRY";

fn with_state<T>(app: &AppHandle, f: impl FnOnce(&mut TabState) -> T) -> T {
    f(&mut app.state::<Tabs>().inner().0.lock().unwrap())
}

/// The tab counted round to by `number`, after Home or with it
fn nth_tab(app: &AppHandle, number: i64, home: bool) -> Option<u32> {
    with_state(app, |state| {
        let ids: Vec<u32> = state.tabs.iter().map(|tab| tab.id).filter(|&id| home || id != HOME_ID).collect();
        (!ids.is_empty()).then(|| ids[number as usize % ids.len()])
    })
}

fn nth_window(app: &AppHandle, number: i64) -> Option<Window> {
    let windows = tab_windows(app);
    (!windows.is_empty()).then(|| windows[number as usize % windows.len()].clone())
}

/// Interface fonts, Inter first
const FONTS: [&str; 3] = ["", "Georgia", "Verdana"];

/// How big windows are that were minimized since
static MINIMIZED: Mutex<BTreeMap<String, PhysicalSize<u32>>> = Mutex::new(BTreeMap::new());

fn change_settings(app: &AppHandle, change: impl FnOnce(&mut crate::settings::Settings)) {
    static CHANGING: Mutex<()> = Mutex::new(());
    let _changing = CHANGING.lock().unwrap();
    let mut settings = crate::settings::current(app);
    change(&mut settings);
    crate::settings::put(app, &settings);
    // As `settings::change` has them
    apply_settings(app, &settings);
    crate::appearance::apply_settings(app, &settings);
    crate::presence::apply_settings(app, &settings);
    renderer::apply_settings(app, &settings);
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateNamedPipeW(name: windows_core::PCWSTR, open: u32, mode: u32, most: u32, out: u32, into: u32, wait: u32, security: *const std::ffi::c_void) -> isize;
    fn ConnectNamedPipe(pipe: isize, overlapped: *mut std::ffi::c_void) -> i32;
}

/// Whether there's a Discord to talk to
static DISCORD: AtomicU64 = AtomicU64::new(1);

/// A Discord of the test's own, which says yes to all it's told, and hangs up
/// on the next once it's quit
fn be_discord() {
    use std::io::{Read, Write};
    use std::os::windows::io::FromRawHandle;
    let name = HSTRING::from(format!(r"\\.\pipe\ligma-tests-{}-0", std::process::id()));
    let there = || DISCORD.load(Ordering::Relaxed) == 1;
    loop {
        if !there() {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        let pipe = unsafe { CreateNamedPipeW(windows_core::PCWSTR(name.as_ptr()), 3, 0, 255, 1 << 16, 1 << 16, 0, std::ptr::null()) };
        unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) };
        let mut pipe = unsafe { std::fs::File::from_raw_handle(pipe as _) };
        let mut header = [0; 8];
        while there() && pipe.read_exact(&mut header).is_ok() {
            let mut body = vec![0; u32::from_le_bytes(header[4..].try_into().unwrap()) as usize];
            let answer: &[u8] = br#"{"cmd":"DISPATCH","evt":"READY"}"#;
            let answer = [&1u32.to_le_bytes(), &(answer.len() as u32).to_le_bytes(), answer].concat();
            if pipe.read_exact(&mut body).is_err() || !there() || pipe.write_all(&answer).is_err() {
                break;
            }
        }
    }
}

/// Where there's a newer version to be had
fn be_updates() -> Url {
    static AT: OnceLock<Url> = OnceLock::new();
    AT.get_or_init(|| {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/latest.json", server.local_addr().unwrap()).parse().unwrap();
        std::thread::spawn(move || {
            for mut asked in server.incoming().map_while(Result::ok) {
                use std::io::{Read, Write};
                let _ = asked.read(&mut [0; 4096]);
                let body = r#"{"version":"999.0.0","url":"http://127.0.0.1:9/none","signature":"none"}"#;
                let _ = write!(asked, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}", body.len());
            }
        });
        at
    })
    .clone()
}

/// Tells Ligma's windows and WebView2's what Windows does as the computer
/// goes to sleep and is back, and no others
fn sleep_and_wake(app: &AppHandle) {
    const SUSPEND: usize = 4;
    const RESUME_AUTOMATIC: usize = 18;
    const RESUME: usize = 7;
    struct Found(Vec<u32>, Vec<HWND>);
    unsafe extern "system" fn add(hwnd: HWND, found: LPARAM) -> windows_core::BOOL {
        let found = &mut *(found.0 as *mut Found);
        let mut process = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut process));
        if found.0.contains(&process) {
            found.1.push(hwnd);
        }
        true.into()
    }
    let ours = [std::process::id()].into_iter().chain(tests::browser_of(app, MAIN)).collect();
    let mut found = Found(ours, Vec::new());
    unsafe {
        let _ = EnumWindows(Some(add), LPARAM(&raw mut found as isize));
        let mut last = None;
        while let Ok(hwnd) = FindWindowExW(Some(HWND_MESSAGE), last, None, None) {
            let _ = add(hwnd, LPARAM(&raw mut found as isize));
            last = Some(hwnd);
        }
        let tell = |message: u32, what: usize| {
            for &hwnd in &found.1 {
                SendMessageTimeoutW(hwnd, message, WPARAM(what), LPARAM(0), SMTO_ABORTIFHUNG, 1000, None);
            }
        };
        tell(WM_POWERBROADCAST, SUSPEND);
        std::thread::sleep(Duration::from_millis(50));
        tell(WM_POWERBROADCAST, RESUME_AUTOMATIC);
        tell(WM_POWERBROADCAST, RESUME);
    }
}

/// Does `step`, and says what's not as it should be right after it alone
fn act(app: &AppHandle, step: &Step) -> tauri::Result<Option<String>> {
    let n = |at: usize| step.with.get(at).copied().unwrap_or(0);
    let tab = || nth_tab(app, n(0), step.what == "select" || step.what == "pan" || step.what == "reload");
    let wrong = |right: bool, what: &str| Ok((!right).then(|| what.to_string()));
    match step.what {
        "open" => {
            // As many as anyone's likely to look at in a while
            if with_state(app, |state| state.tabs.len()) < 9 {
                open(app, file_url(n(0) as u32))?;
            }
        }
        "home" => select(app, HOME_ID)?,
        "size" | "minimize" | "restore" | "screen" | "press" | "ratio" | "unsplit" | "swap" | "shut" | "into" | "there" => {
            let Some(window) = nth_window(app, if step.what == "into" || step.what == "there" { n(1) } else { n(0) }) else { return Ok(None) };
            let label = window.label().to_string();
            let hwnd = window.hwnd()?;
            let small = MINIMIZED.lock().unwrap().contains_key(&label);
            match step.what {
                "size" if !small => window.set_size(LogicalSize::new(800.0 + n(1) as f64, 600.0 + n(2) as f64))?,
                // What's in it is told the same of one that's minimized, which
                // Windows would show
                "minimize" if !small => {
                    let (all, within) = (window.outer_size()?, window.inner_size()?);
                    MINIMIZED.lock().unwrap().insert(label, within);
                    let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING;
                    let frame = [all.width - within.width, all.height - within.height].map(|side| side as i32);
                    unsafe { SetWindowPos(hwnd, None, 0, 0, frame[0], frame[1], flags) }.map_err(std::io::Error::other)?;
                }
                "restore" => {
                    let size = MINIMIZED.lock().unwrap().remove(&label);
                    if let Some(size) = size {
                        window.set_size(size)?;
                    }
                }
                // As Windows tells a window moved to one of another scale, or
                // one as large as the screen whose scale is changed
                "screen" if !small => {
                    let dpi = [96, 120, 144][n(1) as usize % 3];
                    let mut at = RECT::default();
                    unsafe {
                        let _ = GetWindowRect(hwnd, &mut at);
                        if n(1) < 3 {
                            let by = dpi as f64 / 96.0 / window.scale_factor()?;
                            at.right = at.left + ((at.right - at.left) as f64 * by) as i32;
                            at.bottom = at.top + ((at.bottom - at.top) as f64 * by) as i32;
                        }
                        SendMessageW(hwnd, WM_DPICHANGED, Some(WPARAM(dpi | dpi << 16)), Some(LPARAM(&raw const at as isize)));
                    }
                }
                "press" => {
                    let other = with_state(app, |state| state.splits.get(&label).and_then(|pair| pair.iter().copied().find(|&tab| tab != state.active_in(&label))));
                    if let Some(webview) = other.and_then(|other| scriptable(app, other)) {
                        webview.eval("document.body.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, button: 0 }))")?;
                    }
                }
                "ratio" => {
                    if let Some(bar) = app.get_webview(&label) {
                        tauri::async_runtime::block_on(set_split_ratio(app.clone(), bar, n(1) as f64 / 100.0));
                    }
                }
                "unsplit" => {
                    end_split(app, &label);
                    return wrong(with_state(app, |state| !state.splits.contains_key(&label)), "it's split still");
                }
                "swap" => {
                    let split = with_state(app, |state| state.splits.get(&label).map(|&pair| (pair, state.active_in(&label))));
                    if let Some(([first, second], active)) = split {
                        split_pair(app, &label, second, first, active)?;
                    }
                }
                // There and back before it's settled
                "there" => {
                    let Some(id) = nth_tab(app, n(0), false) else { return Ok(None) };
                    let from = with_tab(app, id, |tab| tab.window.clone()).unwrap_or_default();
                    move_to_window(app, id, &label, 0, false)?;
                    move_to_window(app, id, &from, 0, false)?;
                }
                "shut" if label != MAIN => {
                    MINIMIZED.lock().unwrap().remove(&label);
                    window.close()?;
                }
                "into" => {
                    let Some(id) = nth_tab(app, n(0), false) else { return Ok(None) };
                    move_to_window(app, id, &label, n(0) as usize, false)?;
                    return wrong(with_tab(app, id, |tab| tab.window == label).unwrap_or(true), "the tab's in another window");
                }
                _ => {}
            }
        }
        "zoom" => change_settings(app, |settings| settings.interface_scale = [100, 75, 125][n(0) as usize % 3]),
        "panels" => change_settings(app, |settings| settings.uniform_split = n(0) == 1),
        "renderer" => change_settings(app, |settings| {
            settings.experimental = true;
            settings.native_renderer = n(0) == 1;
        }),
        "scheme" => change_settings(app, |settings| {
            use crate::settings::ColorScheme::*;
            settings.color_scheme = [Light, Dark][n(0) as usize % 2];
        }),
        "theme" => change_settings(app, |settings| {
            let theme = ["figma", "grove", "midnight"][n(0) as usize % 3];
            (settings.light_theme, settings.dark_theme) = (theme.into(), theme.into());
        }),
        "font" => change_settings(app, |settings| settings.interface_font = FONTS[n(0) as usize % 3].into()),
        "sleeps" => sleep_and_wake(app),
        "discord" => match n(0) {
            2 => _ = DISCORD.fetch_xor(1, Ordering::Relaxed),
            on => change_settings(app, |settings| settings.discord_rich_presence = on == 1),
        },
        "update" => crate::updater::offer(app, (n(0) == 1).then(be_updates)).map_err(|error| tauri::Error::Io(std::io::Error::other(error.to_string())))?,
        "rest" => sleep_all(app),
        "wake" => wake_shown(app),
        "lost" => drop(renderer::lose_gpu()),
        "later" => {
            // Long enough for hidden tabs to be frozen, or to sleep
            let ago = [SUSPEND_AFTER, Duration::from_secs(24 * 3600)][n(0) as usize % 2];
            with_state(app, |state| {
                for tab in &mut state.tabs {
                    tab.hidden_since = tab.hidden_since.map(|since| since.checked_sub(ago).unwrap_or(since));
                }
            });
            rest_idle(app);
        }
        "webview2" => {
            std::thread::sleep(Duration::from_millis(n(0) as u64));
            if let Some(browser) = tests::browser_of(app, MAIN) {
                tests::end(browser);
            }
        }
        "split" => {
            let (Some(first), Some(second)) = (nth_tab(app, n(0), false), nth_tab(app, n(1), false)) else { return Ok(None) };
            let window = with_tab(app, first, |tab| tab.window.clone()).unwrap_or_default();
            split_pair(app, &window, first, second, second)?;
        }
        _ => {
            let Some(id) = tab() else { return Ok(None) };
            match step.what {
                "select" => {
                    select(app, id)?;
                    return wrong(with_state(app, |state| state.tabs.iter().find(|tab| tab.id == id).is_none_or(|tab| state.is_active(tab))), "another tab's active");
                }
                "close" => {
                    close(app, id)?;
                    return wrong(with_tab(app, id, |_| ()).is_none(), "it's there still");
                }
                "move" => move_tab(app, id, n(1) as usize),
                "pin" => {
                    let pinned = with_tab(app, id, |tab| tab.pinned).unwrap_or(false);
                    set_pinned(app, id, !pinned);
                }
                // As `move_to_new_window` does, but for showing it
                "out" => {
                    if with_state(app, |state| {
                        let window = &state.tabs.iter().find(|tab| tab.id == id)?.window;
                        Some(state.tabs_in(window).count() > 1)
                    }) != Some(true)
                    {
                        return Ok(None);
                    }
                    let label = with_state(app, |state| {
                        state.next_window += 1;
                        format!("{WINDOW_PREFIX}{}", state.next_window - 1)
                    });
                    build_window(app, &label, LogicalSize::new(900.0, 700.0), false)?;
                    move_to_window(app, id, &label, 0, false)?;
                    layout(app);
                }
                "reload" => reload(app, id),
                "go" => navigate(app, id, file_url(n(1) as u32 + 20)),
                "pan" => {
                    if let Some(webview) = scriptable(app, id) {
                        webview.eval("window.madeUp?.pan?.(20)")?;
                    }
                }
                "crash" => {
                    if let Some(webview) = app.get_webview(&label(id)) {
                        webview.with_webview(|platform| unsafe {
                            let platform = platform.downcast_ref::<tauri_runtime_wry::Webview>().unwrap();
                            if let Ok(core) = platform.controller().CoreWebView2() {
                                let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
                                let _ = core.CallDevToolsProtocolMethod(w!("Page.crash"), w!("{}"), &done);
                            }
                        })?;
                    }
                }
                other => unreachable!("{other}"),
            }
        }
    }
    Ok(None)
}

// -------------------------------------------------------- what always holds

/// A webview as Windows and WebView2 have it
#[derive(Clone, Debug, Default)]
struct Seen {
    window: String,
    /// Its own window's parent's the one it's in
    inside: bool,
    /// By its window, and by WebView2
    shown: (bool, bool),
    /// In its window, in pixels, and as WebView2 has it
    at: [i32; 4],
    size: (i32, i32),
    clip: Option<[i32; 4]>,
    /// Pixels a logical one
    factor: f64,
}

#[link(name = "user32")]
extern "system" {
    fn GetDpiForWindow(hwnd: HWND) -> u32;
}

fn seen(webview: &Webview) -> Option<Seen> {
    let window = webview.window();
    let parent = window.hwnd().ok()?.0 as isize;
    let (send, receive) = mpsc::channel();
    webview
        .with_webview(move |platform| unsafe {
            let platform = platform.downcast_ref::<tauri_runtime_wry::Webview>().unwrap();
            let controller = platform.controller();
            let (mut hwnd, mut shown, mut bounds, mut at) = (HWND::default(), Default::default(), RECT::default(), RECT::default());
            if controller.ParentWindow(&mut hwnd).is_err() || controller.IsVisible(&mut shown).is_err() || controller.Bounds(&mut bounds).is_err() {
                return;
            }
            let parent = HWND(parent as _);
            let _ = GetWindowRect(hwnd, &mut at);
            let corners = std::slice::from_raw_parts_mut((&raw mut at).cast::<POINT>(), 2);
            MapWindowPoints(None, Some(parent), corners);
            let region = CreateRectRgn(0, 0, 0, 0);
            let mut around = RECT::default();
            let clip = (GetWindowRgn(hwnd, region).0 != 0).then(|| GetRgnBox(region, &mut around)).map(|_| [around.left, around.top, around.right, around.bottom]);
            let _ = DeleteObject(region.into());
            let style = WINDOW_STYLE(GetWindowLongPtrW(hwnd, GWL_STYLE) as u32);
            let _ = send.send(Seen {
                window: String::new(),
                inside: GetParent(hwnd).is_ok_and(|its| its == parent),
                shown: (style.contains(WS_VISIBLE), shown.as_bool()),
                at: [at.left, at.top, at.right - at.left, at.bottom - at.top],
                size: (bounds.right - bounds.left, bounds.bottom - bounds.top),
                clip,
                factor: GetDpiForWindow(hwnd) as f64 / 96.0,
            });
        })
        .ok()?;
    let seen = receive.recv_timeout(ANSWERS_IN).ok()?;
    Some(Seen { window: window.label().into(), ..seen })
}

/// What a page says of itself
#[derive(Debug, Default, Deserialize)]
struct Told {
    path: String,
    width: f64,
    canvas: bool,
    scene: bool,
    other: bool,
    dark: bool,
    font: String,
    hook: Option<Hook>,
}

#[derive(Debug, Default, Deserialize)]
#[allow(dead_code, reason = "said where it isn't as it should be")]
struct Hook {
    pushes: bool,
    replacing: bool,
    resting: bool,
    worker: bool,
    error: Option<String>,
}

const TOLD_JS: &str = r#"(() => {
  const hook = window.__ligmaHook;
  return {
    path: location.pathname,
    width: innerWidth * devicePixelRatio,
    canvas: !!document.querySelector("canvas"),
    scene: !!window.madeUp?.scene,
    dark: matchMedia("(prefers-color-scheme: dark)").matches,
    font: getComputedStyle(document.body).fontFamily,
    other: document.documentElement.classList.contains("ligma-split-other"),
    hook: hook && { pushes: !!hook.pushTo, replacing: hook.replacing, resting: hook.resting, worker: hook.toWorker, error: hook.error },
  };
})()"#;

fn told(webview: &Webview) -> Option<Told> {
    let (send, receive) = mpsc::channel();
    webview.eval_with_callback(TOLD_JS, move |json| drop(send.send(json))).ok()?;
    serde_json::from_str(&receive.recv_timeout(ANSWERS_IN).ok()?).ok()
}

/// What's of a tab in `TabState`
#[derive(Debug)]
struct Kept {
    id: u32,
    window: String,
    active: bool,
    split: Option<[u32; 2]>,
    asleep: bool,
    suspended: bool,
    pinned: bool,
    loading: bool,
    key: Option<String>,
    url: Url,
}

/// How things may be other than usual, as what was done says
#[derive(Clone, Copy, Default)]
struct Meanwhile {
    /// All were put to sleep, the ones shown too, and not woken since
    rested: bool,
    /// Times WebView2 or a page ended and the GPU was lost, past which each is
    /// given up on
    ended: u32,
    lost: usize,
}

/// All that isn't as it always should be, a line each
fn wrong(app: &AppHandle, meanwhile: Meanwhile) -> Vec<String> {
    let mut wrong = Vec::new();
    let settings = crate::settings::current(app);
    let (tabs, actives, splits, focused) = with_state(app, |state| {
        let tabs: Vec<Kept> = state
            .tabs
            .iter()
            .map(|tab| Kept {
                id: tab.id,
                window: tab.window.clone(),
                active: state.is_active(tab),
                split: state.splits.get(&tab.window).copied(),
                asleep: tab.asleep,
                suspended: tab.suspended,
                pinned: tab.pinned,
                loading: tab.loading,
                key: tab.file_key.clone(),
                url: tab.url.clone(),
            })
            .collect();
        (tabs, state.actives.clone(), state.splits.clone(), state.focused.clone())
    });
    let windows: BTreeMap<String, Window> = tab_windows(app).into_iter().map(|window| (window.label().to_string(), window)).collect();

    // The tabs and windows there are
    let of = |window: &str| tabs.iter().filter(|tab| tab.window == window).collect::<Vec<_>>();
    for (label, window) in &windows {
        let its = of(label);
        if its.is_empty() {
            wrong.push(format!("window {label} has no tabs"));
        } else if its.iter().filter(|tab| tab.active).count() != 1 {
            wrong.push(format!("window {label}'s active tab {:?} isn't in it", actives.get(label)));
        }
        let group = |tab: &&Kept| if tab.id == HOME_ID { 0 } else if tab.pinned { 1 } else { 2 };
        if !its.is_sorted_by_key(group) {
            wrong.push(format!("window {label}'s tabs aren't Home, the pinned and the rest: {:?}", its.iter().map(|tab| (tab.id, tab.pinned)).collect::<Vec<_>>()));
        }
        if let Some(pair) = splits.get(label) {
            if pair[0] == pair[1] || !pair.iter().all(|id| its.iter().any(|tab| tab.id == *id)) || !its.iter().any(|tab| tab.active && pair.contains(&tab.id)) {
                wrong.push(format!("window {label}'s split between {pair:?}, with {:?} active", actives.get(label)));
            }
        }
        if window.is_visible().unwrap_or(false) {
            wrong.push(format!("window {label} is on screen"));
        }
    }
    for label in tabs.iter().map(|tab| &tab.window).chain(actives.keys()).chain(splits.keys()).chain([&focused]) {
        if !windows.contains_key(label) && !wrong.iter().any(|one| one.ends_with(&format!("{label} isn't there"))) {
            wrong.push(format!("window {label} isn't there"));
        }
    }
    let ids: HashSet<u32> = tabs.iter().map(|tab| tab.id).collect();
    if ids.len() != tabs.len() {
        wrong.push("a tab's there twice".into());
    }

    // Their webviews
    let shows = |tab: &Kept| tab.active || tab.split.is_some_and(|pair| pair.contains(&tab.id));
    let webviews = app.webviews();
    for label in webviews.keys().filter(|label| label.strip_prefix("tab-").is_some_and(|id| !id.parse().is_ok_and(|id| ids.contains(&id)))) {
        wrong.push(format!("{label}'s webview was left"));
    }
    let ratio = |tab: &Kept| with_state(app, |state| state.split_ratios.get(&tab.window).copied().unwrap_or(0.5));
    let near = |a: i32, b: f64| (a as f64 - b).abs() <= 1.5;
    let mut sizes = BTreeMap::new();
    for tab in &tabs {
        let name = label(tab.id);
        if tab.key != file_key(&tab.url) {
            wrong.push(format!("{name} was {:?} and its address is {}", tab.key, tab.url));
        }
        let (Some(window), found) = (windows.get(&tab.window), webviews.get(&name)) else { continue };
        if tab.asleep {
            if found.is_some() {
                wrong.push(format!("{name} is asleep with a webview"));
            }
            if shows(tab) && !meanwhile.rested && meanwhile.ended <= REMAKES {
                wrong.push(format!("{name} is asleep and shown"));
            }
            continue;
        }
        let Some(seen) = found.and_then(seen) else {
            wrong.push(format!("{name} has no webview that answers"));
            continue;
        };
        if !seen.inside || seen.window != tab.window {
            wrong.push(format!("{name} is in window {}, not {}", seen.window, tab.window));
            continue;
        }
        if seen.shown != (shows(tab), shows(tab)) {
            wrong.push(format!("{name} is shown {:?}, not {}", seen.shown, shows(tab)));
        }
        let split = tab.split.filter(|pair| pair.contains(&tab.id));
        let clipped = split.filter(|_| settings.uniform_split);
        if seen.clip.is_some() != clipped.is_some() {
            wrong.push(format!("{name} is clipped: {:?}", seen.clip));
        }
        let (Ok(size), top) = (content_size(app, window), bar_height(app)) else { continue };
        let all = [0.0, 0.0, size.width, size.height];
        let at = match split.filter(|_| !settings.uniform_split) {
            Some(pair) => {
                crate::split::halves(all, ratio(tab), 6.0 * scale(app)).0[if pair[0] == tab.id { 0 } else { 1 }]
            }
            None => all,
        };
        let expected = [at[0], at[1] + top, at[2] - at[0], at[3] - at[1]].map(|side| side.max(0.0) * seen.factor);
        if !seen.at.iter().zip(expected).all(|(&is, should)| near(is, should)) || !near(seen.size.0, expected[2]) || !near(seen.size.1, expected[3]) {
            wrong.push(format!("{name} is at {:?} sized {:?}, not {expected:.0?}", seen.at, seen.size));
        }
        // The other half's, of the canvas, which is all but the panel
        let canvas = clipped.filter(|_| !tab.active && window.scale_factor().is_ok_and(|factor| factor == seen.factor) && size.height > 0.0);
        if let (Some(pair), Some(clip)) = (canvas, seen.clip) {
            let half = crate::split::halves([60.0 * scale(app), 0.0, size.width, size.height], ratio(tab), 6.0 * scale(app)).0[if pair[0] == tab.id { 0 } else { 1 }];
            if !clip.iter().zip(half).all(|(&is, should)| (is as f64 - should * seen.factor).abs() <= 3.0) {
                wrong.push(format!("{name} is clipped to {clip:?}, not {half:.0?}"));
            }
        }
        sizes.insert(tab.id, expected);
    }
    for (label, window) in &windows {
        let Some(seen) = webviews.get(label).and_then(seen) else {
            wrong.push(format!("window {label} has no tab bar that answers"));
            continue;
        };
        let (Ok(size), Ok(factor)) = (window.inner_size(), window.scale_factor()) else { continue };
        let size = size.to_logical::<f64>(factor);
        let height = if splits.contains_key(label) { size.height } else { bar_height(app).min(size.height) };
        let expected = [0.0, 0.0, size.width, height].map(|side| side * seen.factor);
        if seen.shown != (true, true) || !seen.at.iter().zip(expected).all(|(&is, should)| near(is, should)) {
            wrong.push(format!("window {label}'s bar is at {:?}, shown {:?}, not {expected:.0?}", seen.at, seen.shown));
        }
    }

    // Who draws them
    let (on, now) = renderer::now();
    // Tried again for a while where the GPU's gone
    let given_up = meanwhile.lost > 3;
    if on != settings.native_renderer && !(given_up && !on) {
        wrong.push(format!("the renderer's on: {on}"));
    }
    let drawn = tabs.iter().find(|tab| on && tab.window == MAIN && tab.active && !tab.asleep && kind(&tab.url) == "design").map(|tab| label(tab.id));
    for gone in now.reading.iter().chain(&now.parked).chain(&now.replaced).chain(&now.framing).filter(|tab| !webviews.contains_key(*tab)) {
        wrong.push(format!("the renderer has {gone} still, which is gone"));
    }
    if on {
        let under = drawn.clone().map(|tab| {
            let at = webviews.get(&tab).and_then(|webview| webview.position().ok()).map_or((0, 0), |at| (at.x, at.y));
            (tab, at)
        });
        if now.under != under {
            wrong.push(format!("what's drawn shows under {:?}, not {under:?}", now.under));
        }
        // With nothing for it to draw, it keeps the one it drew last, hidden
        let kept = drawn.is_none() && !tabs.iter().any(|tab| now.framing.as_ref() == Some(&label(tab.id)) && shows(tab));
        if now.framing != drawn && !kept {
            wrong.push(format!("the renderer draws {:?}, not {drawn:?}", now.framing));
        }
    }
    for tab in tabs.iter().filter(|tab| !tab.asleep && !tab.suspended) {
        let name = label(tab.id);
        let Some(webview) = webviews.get(&name) else { continue };
        let Some(told) = told(webview) else {
            wrong.push(format!("{name}'s page doesn't answer"));
            continue;
        };
        if tab.key.is_some() && !told.path.contains(tab.key.as_deref().unwrap_or_default()) {
            wrong.push(format!("{name} shows {} rather than {}", told.path, tab.url));
            continue;
        }
        if tab.loading && told.canvas {
            wrong.push(format!("{name} is loading, with its page there"));
        }
        let split = tab.split.filter(|pair| pair.contains(&tab.id));
        if told.other != (split.is_some() && !tab.active && settings.uniform_split) {
            wrong.push(format!("{name}'s page takes itself for the other half: {}", told.other));
        }
        if settings.color_scheme != crate::settings::ColorScheme::System && told.dark != (settings.color_scheme == crate::settings::ColorScheme::Dark) {
            wrong.push(format!("{name}'s page is dark: {}", told.dark));
        }
        if told.canvas && !told.font.contains(if settings.interface_font.is_empty() { "Inter" } else { &settings.interface_font }) {
            wrong.push(format!("{name}'s page is in {}, not {:?}", told.font, settings.interface_font));
        }
        if shows(tab) && sizes.get(&tab.id).is_some_and(|size| size[2] > 0.0 && (told.width - size[2]).abs() > 4.0) {
            wrong.push(format!("{name}'s page is {} wide, not {}", told.width, sizes[&tab.id][2]));
        }
        if !told.canvas {
            continue;
        }
        let by_ligma = drawn.as_ref() == Some(&name);
        match &told.hook {
            None if by_ligma => wrong.push(format!("{name} loaded without Ligma's hook")),
            // Figma's alone
            None if shows(tab) && !told.scene => wrong.push(format!("{name}'s drawn by no one")),
            None => {}
            Some(hook) if hook.error.is_some() => wrong.push(format!("{name} was given up on: {:?}", hook.error)),
            Some(hook) if by_ligma => {
                if !hook.pushes || !hook.replacing || hook.worker || now.whole.as_ref() != Some(&name) || !now.replaced.contains(&name) {
                    wrong.push(format!("{name} is Ligma's to draw, with {hook:?} and {now:?}"));
                }
            }
            Some(hook) if shows(tab) => {
                if !hook.worker || !told.scene || hook.replacing {
                    wrong.push(format!("{name} is Figma's to draw, with {hook:?}, its worker given a scene: {}", told.scene));
                }
            }
            Some(hook) => {
                if hook.pushes && !now.parked.contains(&name) && now.framing.as_ref() != Some(&name) {
                    wrong.push(format!("{name} is hidden and hands over frames no one takes: {hook:?}"));
                }
            }
        }
    }
    wrong
}

/// Waits till nothing's `wrong`, twice in a row, and says how long that took,
/// or what still is after `most` seconds. It's waited for as long again then, to
/// say whether it was only late
fn settled(app: &AppHandle, meanwhile: Meanwhile, most: u64) -> Result<Duration, String> {
    let hurry = std::env::var(HURRY).ok().and_then(|seconds| seconds.parse().ok());
    let most = hurry.unwrap_or(most);
    let began = Instant::now();
    let mut right = None;
    let mut late: Option<String> = None;
    loop {
        let now = wrong(app, meanwhile);
        match (now.is_empty(), right, &late) {
            (true, Some(since), None) => return Ok(since),
            (true, Some(since), Some(late)) => return Err(format!("{late}\n  but right after {} s, so only late", since.as_secs())),
            (true, None, _) => right = Some(began.elapsed()),
            (false, ..) => right = None,
        }
        let waited = began.elapsed().as_secs();
        if !now.is_empty() && waited >= most {
            let still = now.join("\n  ");
            if hurry.is_some() {
                return Err(still);
            }
            if waited >= most * 2 {
                return Err(format!("{still}\n  still after {waited} s"));
            }
            late.get_or_insert(still);
        }
        std::thread::sleep(Duration::from_millis(60));
    }
}

// -------------------------------------------------------------- one run

/// What Windows has of this process: threads, handles, windows and GDI's and
/// USER's objects, and its memory in KB
#[derive(Clone, Debug)]
struct Held {
    threads: BTreeMap<String, usize>,
    handles: u32,
    windows: usize,
    objects: (u32, u32),
    private: usize,
}

fn held() -> Held {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    use windows::Win32::System::ProcessStatus::*;
    use windows::Win32::System::Threading::*;
    unsafe extern "system" fn count(hwnd: HWND, counted: LPARAM) -> windows_core::BOOL {
        let mut process = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut process));
        *(counted.0 as *mut usize) += (process == std::process::id()) as usize;
        true.into()
    }
    unsafe {
        let me = GetCurrentProcess();
        let mut threads = BTreeMap::new();
        if let Ok(all) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) {
            let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
            let mut more = Thread32First(all, &mut entry).is_ok();
            while more {
                if entry.th32OwnerProcessID == std::process::id() {
                    let name = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, entry.th32ThreadID).ok().map(|thread| {
                        let name = GetThreadDescription(thread).map(|name| take_pwstr(name)).unwrap_or_default();
                        let _ = CloseHandle(thread);
                        name
                    });
                    *threads.entry(name.unwrap_or_default()).or_default() += 1;
                }
                more = Thread32Next(all, &mut entry).is_ok();
            }
            let _ = CloseHandle(all);
        }
        let (mut handles, mut windows, mut memory) = (0, 0usize, PROCESS_MEMORY_COUNTERS_EX::default());
        let _ = GetProcessHandleCount(me, &mut handles);
        let _ = EnumWindows(Some(count), LPARAM(&raw mut windows as isize));
        let _ = GetProcessMemoryInfo(me, (&raw mut memory).cast(), size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32);
        Held { threads, handles, windows, objects: (GetGuiResources(me, GR_GDIOBJECTS), GetGuiResources(me, GR_USEROBJECTS)), private: memory.PrivateUsage >> 10 }
    }
}

/// Does `steps` in an app of its own, and says what went wrong
fn run(name: &str, steps: Vec<Step>, look: impl FnOnce(&AppHandle) -> Result<(), String> + Send + 'static) -> Result<(), String> {
    ON.store(1, Ordering::Relaxed);
    let app = crate::test_app::named(name, |_| {});
    let settings = crate::settings::Settings { restore_tabs: false, ..Default::default() };
    crate::settings::put(app.handle(), &settings);
    crate::thread("discord-itself", be_discord);
    app.manage(crate::presence::start(app.handle(), &settings));
    apply_settings(app.handle(), &settings);
    let window = build_window(app.handle(), MAIN, LogicalSize::new(1000.0, 760.0), false).unwrap();
    // As `setup` has it
    let handle = app.handle().clone();
    window.on_window_event(move |event| {
        if let WindowEvent::Destroyed = event {
            close_other_windows(&handle);
            close_popups(&handle);
        }
    });
    let handle = app.handle().clone();
    crate::thread("split-layout", move || crate::split::follow(handle));
    let handle = app.handle().clone();
    crate::thread("split-watch", move || crate::split::watch(handle));
    let handle = app.handle().clone();
    crate::thread("each-second", move || loop {
        std::thread::sleep(Duration::from_secs(1));
        sync_theme(&handle);
        crate::presence::sync(&handle);
        keep_session(&handle);
        rest_idle(&handle);
    });

    // How long it doesn't answer
    let longest = Arc::new(Mutex::new((Duration::ZERO, String::new())));
    let doing = Arc::new(Mutex::new(String::new()));
    let (handle, late, during) = (app.handle().clone(), longest.clone(), doing.clone());
    crate::thread("answers", move || loop {
        let (began, what) = (Instant::now(), during.lock().unwrap().clone());
        let (send, receive) = mpsc::channel();
        if handle.run_on_main_thread(move || _ = send.send(())).is_err() || receive.recv().is_err() {
            return;
        }
        let mut late = late.lock().unwrap();
        if began.elapsed() > late.0 {
            *late = (began.elapsed(), what);
        }
        drop(late);
        std::thread::sleep(Duration::from_millis(20));
    });

    let handle = app.handle().clone();
    let at = doing.clone();
    let driver = std::thread::spawn(move || {
        let done = drive(&handle, &steps, &at).and_then(|()| look(&handle));
        *at.lock().unwrap() = "the window closing".into();
        println!("{}", if done.is_ok() { "closing" } else { "failed" });
        match handle.get_window(MAIN) {
            Some(window) if done.is_ok() => drop(window.close()),
            _ => handle.exit(0),
        }
        done
    });
    app.run_return(|_, _| {});
    driver.join().map_err(|_| "the test itself panicked".to_string())??;
    let (longest, during) = longest.lock().unwrap().clone();
    println!("Ligma answered within {} ms, at {during}", longest.as_millis());
    if longest > if during.is_empty() || MAKES.iter().any(|makes| during.contains(*makes)) { MAKES_IN } else { ANSWERS_IN } {
        return Err(format!("Ligma didn't answer for {} ms, at {during}", longest.as_millis()));
    }
    Ok(())
}

fn drive(app: &AppHandle, steps: &[Step], doing: &Mutex<String>) -> Result<(), String> {
    open(app, HOME_URL.parse().unwrap()).map_err(|error| error.to_string())?;
    settled(app, Meanwhile::default(), STARTS_IN).map_err(|wrong| format!("as it starts:\n  {wrong}"))?;
    // Not made to wait for how often WebView2 ended in the round before
    BARS.lock().unwrap().clear();
    let mut meanwhile = Meanwhile::default();
    let mut at = 0;
    while at < steps.len() {
        let together = at + 1 + steps[at + 1..].iter().take_while(|step| step.at_once).count();
        let now = &steps[at..together];
        let said = written(now);
        *doing.lock().unwrap() = said.clone();
        println!("doing {said}");
        let began = Instant::now();
        let (send, receive) = mpsc::channel();
        for step in now {
            meanwhile.rested = step.what == "rest" || (meanwhile.rested && step.what != "wake");
            meanwhile.ended += ["webview2", "crash"].contains(&step.what) as u32;
            meanwhile.lost += (step.what == "lost") as usize;
            let (app, step, send) = (app.clone(), step.clone(), send.clone());
            std::thread::spawn(move || drop(send.send((act(&app, &step), step))));
            if now.len() > 1 {
                std::thread::sleep(Duration::from_millis(3));
            }
        }
        for _ in now {
            let left = DONE_IN.saturating_sub(began.elapsed());
            let (done, step) = receive.recv_timeout(left).map_err(|_| format!("{said}: not done after {} s", DONE_IN.as_secs()))?;
            match done {
                Ok(Some(wrong)) if now.len() == 1 => return Err(format!("{step}: {wrong}")),
                // What's gone meanwhile may well fail, alone it has to do
                Err(error) if now.len() == 1 && meanwhile.ended == 0 => return Err(format!("{step}: {error}")),
                _ => {}
            }
        }
        let took = began.elapsed();
        let right = settled(app, meanwhile, RIGHT_IN).map_err(|wrong| format!("after {said}:\n  {wrong}"))?;
        println!("did {said} in {} ms, right after {} ms", took.as_millis(), right.as_millis());
        at = together;
    }
    Ok(())
}

// ---------------------------------------------------------------- tests

/// Steps for `one` to do, and the name of the data folder it has
const TO_DO: &str = "LIGMA_SHUFFLED_STEPS";
const NAMED: &str = "LIGMA_SHUFFLED_NAME";

/// Says all Ligma logs, and when, where that's asked for
fn say_log() {
    struct Said(Instant);
    impl log::Log for Said {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, record: &log::Record) {
            if record.target().starts_with("ligma") {
                println!("{:>6} {}", self.0.elapsed().as_millis(), record.args());
            }
        }
        fn flush(&self) {}
    }
    if std::env::var_os("LIGMA_SHUFFLED_LOG").is_some() && log::set_boxed_logger(Box::new(Said(Instant::now()))).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}

/// Does `TO_DO`, for the others
#[test]
#[ignore = "run by the others, in a process of its own"]
fn one() {
    let Ok(steps) = std::env::var(TO_DO) else { return };
    let name = std::env::var(NAMED).unwrap();
    // Wherever it is, none's to be let go by
    std::panic::set_hook(Box::new(|info| {
        println!("WRONG a panic: {}", info.to_string().replace('\n', " "));
        std::process::exit(3);
    }));
    say_log();
    let (rounds, steps) = steps.split_once('|').unwrap_or(("1", &steps));
    let (rounds, steps) = (rounds.trim().parse::<usize>().unwrap(), read(steps));
    let again = steps.clone();
    let done = run(&name, steps, move |app| if rounds > 1 { keeps_nothing(app, &again, rounds) } else { Ok(()) });
    match done {
        Ok(()) => println!("RIGHT"),
        Err(wrong) => println!("WRONG {}", wrong.replace('\n', "\nWRONG ")),
    }
    // As Ligma goes, without waiting on threads that run for good
    std::process::exit(0);
}

/// Does `steps` `rounds` times, each with all closed again after, and says
/// what there's more of than a third of the way
fn keeps_nothing(app: &AppHandle, steps: &[Step], rounds: usize) -> Result<(), String> {
    let mut before: Option<Held> = None;
    let mut last = held();
    for round in 0..rounds {
        drive_round(app, steps)?;
        // What's let go of on a timer
        std::thread::sleep(Duration::from_secs(2));
        last = held();
        println!("round {round}: {} threads, {} handles, {} windows, {:?} objects, {} MB", last.threads.values().sum::<usize>(), last.handles, last.windows, last.objects, last.private >> 10);
        if round == rounds / 3 {
            before = Some(last.clone());
        }
    }
    let before = before.unwrap();
    let mut wrong = Vec::new();
    let more: Vec<_> = last.threads.iter().filter(|(name, count)| **count > before.threads.get(*name).copied().unwrap_or(0) + 3).collect();
    if !more.is_empty() {
        wrong.push(format!("threads left: {more:?}, from {:?}", before.threads));
    }
    let since = (rounds - 1 - rounds / 3) as u32;
    if last.handles > before.handles + 4 * since + 30 {
        wrong.push(format!("handles: {} to {} in {since} rounds", before.handles, last.handles));
    }
    if last.windows > before.windows + 1 || last.objects.0 > before.objects.0 + 2 * since || last.objects.1 > before.objects.1 + 2 * since {
        wrong.push(format!("windows: {} to {}, objects {:?} to {:?}", before.windows, last.windows, before.objects, last.objects));
    }
    if last.private > before.private + (1 << 10) * since as usize + (8 << 10) {
        wrong.push(format!("memory: {} to {} KB in {since} rounds", before.private, last.private));
    }
    if wrong.is_empty() { Ok(()) } else { Err(wrong.join("\n  ")) }
}

fn drive_round(app: &AppHandle, steps: &[Step]) -> Result<(), String> {
    for step in steps {
        act(app, step).map_err(|error| format!("{step}: {error}"))?;
        settled(app, Meanwhile::default(), RIGHT_IN).map_err(|wrong| format!("after {step}:\n  {wrong}"))?;
    }
    let all: Vec<u32> = with_state(app, |state| state.tabs.iter().map(|tab| tab.id).collect());
    close_tabs(app, &all).map_err(|error| error.to_string())?;
    settled(app, Meanwhile::default(), RIGHT_IN).map(drop).map_err(|wrong| format!("after all are closed:\n  {wrong}"))
}

/// Has `one` do `steps` in a process of its own, and says what's wrong
struct Runner {
    name: String,
}

impl Runner {
    /// Each has a data folder of its own, gone after
    fn new() -> Runner {
        static MADE: AtomicU64 = AtomicU64::new(0);
        Runner { name: format!("dev.ligma.shuffled.{}.{}", std::process::id(), MADE.fetch_add(1, Ordering::Relaxed)) }
    }

    fn holds(&self, steps: &str, most: Duration, say: bool, hurry: bool) -> Result<(), String> {
        let mut child = Command::new(std::env::current_exe().unwrap());
        if hurry {
            child.env(HURRY, "20");
        }
        let mut child = child
            .args(["--exact", "tabs::shuffled::one", "--ignored", "--nocapture"])
            .env(TO_DO, steps)
            .env(NAMED, &self.name)
            .env("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", "--mute-audio --host-resolver-rules=\"MAP * ~NOTFOUND\"")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let (send, lines) = mpsc::channel();
        std::thread::spawn(move || BufReader::new(out).lines().map_while(Result::ok).try_for_each(|line| send.send(line).ok()));
        let (began, mut last, mut wrong, mut right) = (Instant::now(), String::new(), Vec::new(), false);
        let mut all = Vec::new();
        loop {
            match lines.recv_timeout(most.saturating_sub(began.elapsed())) {
                Ok(line) => {
                    if say {
                        println!("  {line}");
                    } else {
                        all.push(line.clone());
                    }
                    match line.strip_prefix("WRONG ") {
                        Some(what) => wrong.push(what.to_string()),
                        None if line == "RIGHT" => right = true,
                        None => last = line,
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    wrong.push(format!("it hangs, after {last:?}"));
                    end(&mut child);
                    break;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        let code = child.wait().unwrap();
        if wrong.is_empty() && !right {
            wrong.push(format!("it ended with {:x?}, after {last:?}", code.code()));
        }
        if wrong.is_empty() {
            return Ok(());
        }
        if std::env::var_os("LIGMA_SHUFFLED_LOG").is_some() {
            all.iter().for_each(|line| println!("  {line}"));
        }
        Err(wrong.join("\n"))
    }

    /// The fewest of `steps` that still go wrong, and how, as far as can be
    /// told in `most`
    fn fewest(&self, mut steps: Vec<Step>, mut wrong: String, most: Duration) -> (Vec<Step>, String) {
        // What's wrong first, but for which tab and where
        let kind = |wrong: &str| {
            let line = wrong.lines().find(|line| line.starts_with("  ")).or(wrong.lines().next()).unwrap_or_default();
            line.chars().filter(|c| c.is_alphabetic()).take(24).collect::<String>()
        };
        let first = kind(&wrong);
        let began = Instant::now();
        let mut take = steps.len().div_ceil(2);
        while take > 0 {
            let mut at = 0;
            let mut fewer = false;
            while at < steps.len() && began.elapsed() < most {
                let mut without = steps.clone();
                without.drain(at..(at + take).min(steps.len()));
                if let Some(first) = without.first_mut() {
                    first.at_once = false;
                }
                // Those at once may go right now and then
                let tries = 1 + without.iter().any(|step| step.at_once) as usize;
                match (0..tries).find_map(|_| self.holds(&written(&without), Duration::from_secs(90), false, true).err().filter(|how| kind(how) == first)) {
                    Some(how) => (steps, wrong, fewer) = (without, how, true),
                    None => at += take,
                }
            }
            if began.elapsed() >= most {
                break;
            }
            take = if take == 1 && fewer { 1 } else { take / 2 };
        }
        (steps, wrong)
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        for folder in ["LOCALAPPDATA", "APPDATA"].into_iter().filter_map(std::env::var_os) {
            let folder = std::path::Path::new(&folder).join(&self.name);
            // WebView2 ends a moment after what had it
            for _ in 0..40 {
                if !folder.exists() || std::fs::remove_dir_all(&folder).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn end(child: &mut Child) {
    let _ = child.kill();
}

/// Steps in one go
const COUNT: usize = 25;

/// Does the steps of each of `seeds`, `jobs` at once, till `most` has passed,
/// and says what goes wrong
fn all(seeds: impl Iterator<Item = u64> + Send, count: usize, jobs: usize, most: Duration, fewest: bool) -> Vec<String> {
    let (seeds, began, wrong) = (Mutex::new(seeds), Instant::now(), Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| {
                let runner = Runner::new();
                while began.elapsed() < most {
                    let Some(seed) = seeds.lock().unwrap().next() else { break };
                    let mut steps = shuffled(seed, count);
                    if std::env::var_os("LIGMA_SHUFFLED_OFF").is_some() {
                        steps.retain(|step| step.what != "renderer" && step.what != "lost");
                    }
                    let one = Instant::now();
                    let Err(how) = runner.holds(&written(&steps), Duration::from_secs(300), false, false) else {
                        println!("seed {seed}: right, {:.0} s", one.elapsed().as_secs_f64());
                        continue;
                    };
                    println!("seed {seed}: {}\n  {how}", written(&steps));
                    let (steps, how) = if fewest { runner.fewest(steps, how, Duration::from_secs(150)) } else { (steps, how) };
                    let said = format!("seed {seed}, as LIGMA_SHUFFLED=\"{}\":\n  {how}", written(&steps));
                    println!("{said}");
                    wrong.lock().unwrap().push(said);
                }
            });
        }
    });
    wrong.into_inner().unwrap()
}

/// Some of everything, each time the same
#[test]
fn a_few() {
    let wrong = all([3, 16, 18, 21].into_iter(), 12, 3, Duration::from_secs(60), false);
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Held by those of `once!` that run, three at once
static THREE: [Mutex<()>; 3] = [const { Mutex::new(()) }; 3];

/// The fewest steps that once went wrong, a test each
macro_rules! once {
    ($($(#[doc = $why:literal])* $name:ident: $steps:literal;)*) => {$(
        $(#[doc = $why])*
        #[test]
        #[ignore = "starts WebView2, out of sight"]
        fn $name() {
            let _turn = THREE[$steps.len() % 3].lock().unwrap_or_else(|held| held.into_inner());
            Runner::new().holds($steps, Duration::from_secs(300), true, false).unwrap();
        }
    )*};
}

once! {
    /// The tab bar was made again under the tabs
    bar_back_in_place: "webview2 0";
    /// Each half covered the window, taken for placed already
    halves_back_after_sleep: "panels 0; open 0; open 1; split 0 1; rest; wake";
    /// Laid out only once its size changed, which it needn't
    another_scale_as_large: "open 0; screen 0 5; screen 0 3";
    /// A tab was cut to its half after the split had ended
    split_ended_as_it_is_laid_out: "open 0; open 1; open 2; select 0; select 1; + select 2; + select 0; + split 0 1; + select 2; + out 1; + reload 0";
    /// Both were shown, or neither
    two_selected_at_once: "open 1; open 2; select 0; + go 5 1";
    /// Its page went on, over the window
    closed_as_it_opens: "open 0; open 1; + close 1";
    /// Its window stayed, empty
    closed_as_it_is_dragged_out: "open 0; open 1; + out 0; + close 0; + close 0";
    /// Figma's renderer drew the hidden one, and Ligma was sent it too
    gpu_lost_with_a_tab_hidden: "renderer 1; open 0; open 1; lost";
    /// Its scene and tiles were kept while Home showed, for no tab
    webview2_ended_with_home_shown: "renderer 1; open 0; home; webview2 0; select 0";
    /// And as it slept
    slept_with_home_shown: "renderer 1; open 0; home; later 1; select 0";
    /// The halves of no room were less than none
    split_while_minimized: "panels 0; open 0; open 1; minimize 0; split 0 1";
    /// It stayed as large as the window was
    sized_as_a_tab_opens: "open 0; open 1; + size 0 430 320; + size 0 460 340; + size 0 490 360; + size 0 520 380; + size 0 550 400; + size 0 580 420; + size 0 610 440; + size 0 640 460; + size 0 670 480; + size 0 700 500; + size 0 730 520; + size 0 760 540";
    /// The tab bar stayed as wide as the window was
    scaled_as_it_is_sized: "zoom 2; + size 3 365 12";
    /// Its other half slept on, and it was over all of the window
    a_half_selected_after_both_slept: "open 0; open 1; split 0 1; rest; select 1";
    /// The split was with a tab that's gone
    closed_as_its_split: "open 0; open 1; open 2; split 2 1; split 0 2; + close 3";
    /// It went back to a window that was closing, and was lost with it
    back_as_its_window_closes: "open 0; open 1; out 2; there 1 0";
    /// The second was to be shown for the first, and nothing was
    neighbors_dragged_out_at_once: "open 0; open 1; open 2; out 2; + out 1";
    /// It ended before it was known to be told of, and its tab bar was dead
    webview2_ended_as_a_window_was_made: "open 0; open 1; + webview2 300; + out 1";
    /// It was left blank
    crashed_again: "open 0; crash 0; crash 0";
}

#[test]
#[ignore = "goes on for a minute or as long as it's told to"]
fn longer() {
    let asked = std::env::var("LIGMA_SHUFFLED").unwrap_or_default();
    if asked.contains(char::is_alphabetic) {
        let rounds = if asked.contains('|') { 600 } else { 300 };
        if let Err(wrong) = Runner::new().holds(&asked, Duration::from_secs(rounds), true, false) {
            panic!("{wrong}");
        }
        return;
    }
    let numbers: Vec<u64> = asked.split_whitespace().map(|number| number.parse().unwrap()).collect();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() % 1_000_000;
    let (from, to) = (numbers.first().copied().unwrap_or(now), numbers.get(1).copied().unwrap_or(u64::MAX - 1));
    let wrong = all(from..=to, COUNT, 3, Duration::from_secs(60), true);
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
