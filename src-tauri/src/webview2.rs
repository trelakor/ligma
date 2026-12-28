//! WebView2 memory controls for hidden tabs, the tab shortcuts, tab
//! preview images, a fix for Figma's plugin downloads, and the downloads
//! Figma tabs hand Ligma their images with (Windows only)

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use tauri::webview::WebviewBuilder;
use tauri::{AppHandle, Manager, Webview, Window};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2Environment, ICoreWebView2Environment12, ICoreWebView2SharedBuffer, ICoreWebView2_17, ICoreWebView2_19, ICoreWebView2_22,
    ICoreWebView2_3, COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG, COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_WRITE,
    COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS,
    COREWEBVIEW2_PERMISSION_STATE_ALLOW, COREWEBVIEW2_PHYSICAL_KEY_STATUS, COREWEBVIEW2_PROCESS_FAILED_KIND,
    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
};
use webview2_com::{
    take_pwstr, AcceleratorKeyPressedEventHandler, CapturePreviewCompletedHandler, PermissionRequestedEventHandler,
    ProcessFailedEventHandler, TrySuspendCompletedHandler, WebResourceRequestedEventHandler,
};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND, WAIT_OBJECT_0};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{IStream, STREAM_SEEK_CUR, STREAM_SEEK_SET};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LBUTTON, VK_LWIN, VK_MENU, VK_RMENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, FindWindowExW, KillTimer, PeekMessageW, PostQuitMessage, SetTimer, MSG, PM_REMOVE, WM_QUIT,
};
use windows_core::{w, Interface, Owned};

use crate::native_renderer::Canvas;
use crate::preview::{data_url, Cut};

/// Ligma's own shortcuts (see keyboard.rs), which macOS has in its menu
/// bar and Windows doesn't: `Ctrl+T` new tab, `Ctrl+W` close tab (or the
/// settings window, when that has focus), `Ctrl+Tab` / `Ctrl+Shift+Tab`
/// switch tabs by default. Added to every webview that can have keyboard
/// focus, before the page sees the keys; figma.com leaves them to the
/// browser anyway
pub fn add_tab_shortcuts(webview: &Webview) {
    let app = webview.app_handle().clone();
    let _ = webview.with_webview(move |platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return;
        };
        let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = Default::default();
            let mut key = 0;
            let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
            args.KeyEventKind(&mut kind)?;
            args.VirtualKey(&mut key)?;
            args.PhysicalKeyStatus(&mut status)?;
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
                return Ok(());
            }
            let down = |key: VIRTUAL_KEY| GetKeyState(key.0 as i32) < 0;
            let (control, alt) = (down(VK_CONTROL), down(VK_MENU));
            // AltGr is Ctrl+Alt to Windows, and types characters
            if control && alt && down(VK_RMENU) {
                return Ok(());
            }
            let Some(code) = crate::keyboard::code_from_vk(key) else {
                return Ok(());
            };
            let meta = down(VK_LWIN) || down(VK_RWIN);
            let combo = crate::keyboard::combo(control, alt, down(VK_SHIFT), meta, &code);
            let Some(action) = crate::keyboard::action_for(&combo) else {
                return Ok(());
            };
            args.SetHandled(true)?;
            // Held keys repeat, as menu shortcuts do on macOS, for switching
            // tabs only: closing would take every tab with it
            if status.WasKeyDown.as_bool() && !crate::keyboard::repeats(action) {
                return Ok(());
            }
            crate::keyboard::run(&app, action);
            Ok(())
        }));
        let mut token = 0;
        let _ = platform.controller().add_AcceleratorKeyPressed(&handler, &mut token);
    });
}

/// The process WebView2 runs the tabs' pages under, or 0. It's not always one
/// Ligma started: one started just after another ended takes on that one's
pub static BROWSER: AtomicU32 = AtomicU32::new(0);

/// Longest a webview's waited for as it's made. WebView2 may take tens of
/// seconds to start on a slow or busy computer, and Ligma can't start
/// without one
const MAKING: Duration = Duration::from_secs(120);

/// And longest where the WebView2 there was had ended before. The one started
/// since may end too, which nothing tells of, but has started here before
const MAKING_AGAIN: Duration = Duration::from_secs(30);

/// And longest once the WebView2 there was has ended, from which an answer
/// may never come
const MAKING_AFTER_END: Duration = Duration::from_secs(5);

/// The webview being made on the main thread
struct Making {
    since: Instant,
    most: Duration,
    browser: Option<Owned<HANDLE>>,
    ended: Option<Instant>,
    given_up: bool,
}

thread_local! {
    static BEING_MADE: RefCell<Option<Making>> = const { RefCell::new(None) };
}

fn ended(process: &Owned<HANDLE>) -> bool {
    unsafe { WaitForSingleObject(**process, 0) == WAIT_OBJECT_0 }
}

/// WebView2's process `id`, if it hasn't ended. One that has can still be
/// opened while anything else has it open
fn living(id: u32) -> Option<Owned<HANDLE>> {
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, id) }.ok()?;
    Some(unsafe { Owned::new(process) }).filter(|process| !ended(process))
}

/// Ends the wait for the webview being made once that's taken too long. wry
/// handles messages till WebView2 answers, and stops with an error at the
/// one to quit
unsafe extern "system" fn check_making(_: HWND, _: u32, _: usize, _: u32) {
    BEING_MADE.with_borrow_mut(|making| {
        let Some(making) = making else { return };
        if making.ended.is_none() && making.browser.as_ref().is_some_and(ended) {
            making.ended = Some(Instant::now());
        }
        if making.since.elapsed() >= making.most || making.ended.is_some_and(|at| at.elapsed() >= MAKING_AFTER_END) {
            making.given_up = true;
            unsafe { PostQuitMessage(0) };
        }
    });
}

/// Runs `make`, which makes a webview, on the main thread, and gives up on it
/// where WebView2 doesn't answer. WebView2 ending at the wrong moment never
/// does, and all of Ligma would stop with the main thread
pub fn make_webview<T: Send>(app: &AppHandle, make: impl FnOnce() -> tauri::Result<T> + Send) -> tauri::Result<T> {
    let (send, receive) = std::sync::mpsc::channel();
    let run: Box<dyn FnOnce() + Send + '_> = Box::new(move || {
        let known = BROWSER.load(Ordering::Relaxed);
        let browser = living(known);
        let most = if known != 0 && browser.is_none() { MAKING_AGAIN } else { MAKING };
        BEING_MADE.set(Some(Making { since: Instant::now(), most, browser, ended: None, given_up: false }));
        let timer = unsafe { SetTimer(None, 0, 500, Some(check_making)) };
        let made = make();
        let _ = unsafe { KillTimer(None, timer) };
        if BEING_MADE.take().is_some_and(|making| making.given_up) {
            log::warn!("WebView2 didn't answer as a webview was made");
            // Not for the app's own loop, which it would end
            let _ = unsafe { PeekMessageW(&mut MSG::default(), None, WM_QUIT, WM_QUIT, PM_REMOVE) };
        }
        let _ = send.send(made);
    });
    // SAFETY: what it borrows lasts till this returns, which is once it has
    // run or been dropped, as either lets go of `send`
    let run = unsafe { std::mem::transmute::<Box<dyn FnOnce() + Send + '_>, Box<dyn FnOnce() + Send + 'static>>(run) };
    app.run_on_main_thread(run)?;
    receive.recv().unwrap_or_else(|_| Err(tauri::Error::WebviewNotFound))
}

thread_local! {
    static ENVIRONMENT: RefCell<Option<ICoreWebView2Environment>> = const { RefCell::new(None) };
}

/// What another webview there was made from, for the next to be made from it
/// too: one of its own takes a while to be had. None once the WebView2 it's
/// of has ended, or on another thread than the main one
fn environment(app: &AppHandle) -> Option<ICoreWebView2Environment> {
    for webview in app.webviews().into_values() {
        let _ = webview.with_webview(|platform| unsafe {
            let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else { return };
            let mut browser = 0;
            let Ok(()) = platform.controller().CoreWebView2().and_then(|core| core.BrowserProcessId(&mut browser)) else { return };
            if living(browser).is_some() {
                ENVIRONMENT.set(Some(platform.environment()));
            }
        });
        let found = ENVIRONMENT.take();
        if found.is_some() {
            return found;
        }
    }
    None
}

/// `window.add_child` with `make_webview`'s limit. A webview that couldn't be
/// made leaves the empty window it was to be in, over the tab that's shown,
/// so that goes too
pub fn add_child(window: &Window, mut builder: WebviewBuilder<tauri::DynRuntime>) -> tauri::Result<Webview> {
    make_webview(window.app_handle(), || {
        if let Some(attributes) = builder.runtime_specific_attributes_mut().get_or_default::<tauri_runtime_wry::WryWebviewAttributes>() {
            attributes.environment = environment(window.app_handle());
        }
        let parent = window.hwnd()?;
        let holders = || {
            let next = |after: Option<HWND>| unsafe { FindWindowExW(Some(parent), after, w!("WRY_WEBVIEW"), None) }.ok();
            std::iter::successors(next(None), |&holder| next(Some(holder))).collect::<Vec<_>>()
        };
        let before = holders();
        let made = window.add_child(builder);
        if made.is_err() {
            for holder in holders().into_iter().filter(|holder| !before.contains(holder)) {
                let _ = unsafe { DestroyWindow(holder) };
            }
        }
        made
    })
}

/// Has `on_gone` hear when WebView2 itself ends under `webview`, which
/// leaves it blank for good, and loads the page again where only its own
/// process ended, crashed or killed, which leaves it blank till it does.
/// `on_gone` hears of that too where it soon ends again
pub fn on_process_failed(webview: &Webview, on_gone: impl Fn() + Send + 'static) {
    let _ = webview.with_webview(move |platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return;
        };
        let on_gone = Rc::new(on_gone);
        let (gone, tell) = (Cell::new(false), on_gone.clone());
        let ended = Rc::new(move || {
            if !gone.replace(true) {
                log::warn!("WebView2 ended under a tab");
                tell();
            }
        });
        let mut browser = 0;
        let core = platform.controller().CoreWebView2().and_then(|core| core.BrowserProcessId(&mut browser).map(|()| core));
        let Ok(core) = core else { return ended() };
        BROWSER.store(browser, Ordering::Relaxed);
        // Not again within a while, as a page that ends as it loads would
        // otherwise load over and over, which `on_gone` keeps count of
        let mut reloaded: Option<std::time::Instant> = None;
        let told = ended.clone();
        let handler = ProcessFailedEventHandler::create(Box::new(move |sender, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            args.ProcessFailedKind(&mut kind)?;
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                told();
            } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                if reloaded.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(30)) {
                    log::warn!("a tab's page process ended again");
                    on_gone();
                    return Ok(());
                }
                log::warn!("a tab's page process ended, so it's loaded again");
                reloaded = Some(std::time::Instant::now());
                if let Some(core) = sender {
                    let _ = core.Reload();
                }
            }
            Ok(())
        }));
        let mut token = 0;
        let _ = core.add_ProcessFailed(&handler, &mut token);
        // Ended since the webview was made, which it doesn't tell of
        if living(browser).is_none() {
            ended();
        }
    });
}

/// Takes Tauri's request filters off a Figma tab, which never loads
/// Tauri's own `tauri:`, `ipc:` or `asset:` URLs: Figma pages get no IPC
///
/// While a webview has any such filter, WebView2 follows a redirect from
/// the page's origin to another without an `Origin` header. Figma loads a
/// community plugin's code that way, from `/community/plugin/<id>/code`
/// to a signed copy on `s3-alpha-sig.figma.com`, which then answers
/// without `Access-Control-Allow-Origin`; the read fails and Figma says "An
/// error occurred while loading the plugin environment"
pub fn drop_request_filters(webview: &Webview) {
    let _ = webview.with_webview(|platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return;
        };
        let Ok(core) = platform.controller().CoreWebView2().and_then(|core| core.cast::<ICoreWebView2_22>()) else {
            return;
        };
        // As wry adds them (`custom_protocol_workaround`). Missing ones
        // (no `asset:` here) just fail
        for uri in [w!("http://tauri.*"), w!("http://ipc.*"), w!("http://asset.*")] {
            let _ = core.RemoveWebResourceRequestedFilterWithRequestSourceKinds(
                uri,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            );
        }
    });
}

/// Makes `webview` see-through wherever its page is, and runs `script`, if
/// it doesn't have it yet, as each of its pages starts from now on, then
/// loads it again so it runs. For a tab opened before the native renderer
/// was turned on
pub fn hook_and_reload(webview: &Webview, script: Option<String>) {
    let _ = webview.with_webview(move |platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return;
        };
        use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2Controller2, COREWEBVIEW2_COLOR};
        if let Ok(controller) = platform.controller().cast::<ICoreWebView2Controller2>() {
            let _ = controller.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 0, R: 0, G: 0, B: 0 });
        }
        let Ok(core) = platform.controller().CoreWebView2() else {
            return;
        };
        let Some(script) = script.map(windows_core::HSTRING::from) else {
            let _ = core.Reload();
            return;
        };
        let reload = core.clone();
        let handler = webview2_com::AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, _| {
            let _ = reload.Reload();
            Ok(())
        }));
        let _ = core.AddScriptToExecuteOnDocumentCreated(&script, &handler);
    });
}

/// Lets a Figma tab start downloads one after another without a click in
/// between. WebView2, like Chrome, asks first for the second and stops it
/// meanwhile, and Select object hands Ligma a request each time the
/// pointer moves over the image (see handoff.rs). Other downloads still
/// ask where to save (see downloads.rs)
pub fn allow_downloads(webview: &Webview) {
    let _ = webview.with_webview(|platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return;
        };
        let Ok(core) = platform.controller().CoreWebView2() else {
            return;
        };
        let handler = PermissionRequestedEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
            args.PermissionKind(&mut kind)?;
            if kind == COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS {
                args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW)?;
            }
            Ok(())
        }));
        let mut token = 0;
        let _ = core.add_PermissionRequested(&handler, &mut token);
    });
}

/// Has hidden tab `webview` moved out of RAM, without stopping the page. It
/// keeps nearly all its memory, and reads it back in when it's shown, which
/// takes some 0.1 s, so only for when the system is short of RAM. Runtimes
/// older than 1.0.1774 don't have the API and are left alone
pub fn trim(webview: &Webview) {
    set_memory_target(webview, true);
}

/// Tells WebView2 that tab `webview`'s window moved, or that it moved to
/// another window. Tauri only does that for a window's own webview, and
/// without it the page's popups and input go where the window was
pub fn on_moved(webview: &Webview) {
    let _ = webview.with_webview(|platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return;
        };
        let _ = platform.controller().NotifyParentWindowPositionChanged();
    });
}

/// Clips tab `webview` to `region`, in physical pixels from its top left,
/// or unclips it with None (see split.rs). A window region on wry's window
/// around the webview, which clips clicks too
pub fn clip(webview: &Webview, region: Option<crate::split::Region>) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, SetWindowRgn, HRGN, RGN_COMBINE_MODE, RGN_DIFF,
        RGN_OR,
    };
    unsafe fn combine(region: HRGN, [left, top, right, bottom, radius]: crate::split::Shape, mode: RGN_COMBINE_MODE) {
        let (l, t, r, b) = (left.round() as i32, top.round() as i32, right.round() as i32, bottom.round() as i32);
        let part = if radius > 0.0 {
            // Its corners' ellipses, which reach a pixel short
            let d = (radius * 2.0).round() as i32;
            CreateRoundRectRgn(l, t, r + 1, b + 1, d, d)
        } else {
            CreateRectRgn(l, t, r, b)
        };
        CombineRgn(Some(region), Some(region), Some(part), mode);
        let _ = DeleteObject(part.into());
    }
    let _ = webview.with_webview(move |platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return;
        };
        let mut hwnd = HWND::default();
        if platform.controller().ParentWindow(&mut hwnd).is_err() {
            return;
        }
        let region = region.map(|region| {
            let hrgn = CreateRectRgn(0, 0, 0, 0);
            for shape in region.add {
                combine(hrgn, shape, RGN_OR);
            }
            for shape in region.cut {
                combine(hrgn, shape, RGN_DIFF);
            }
            hrgn
        });
        // Windows owns the region from here on
        SetWindowRgn(hwnd, region, true);
    });
}

/// Puts `webview` under the others in its window
pub fn lower(webview: &Webview) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, HWND_BOTTOM, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE};
    let _ = webview.with_webview(|platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return;
        };
        let mut hwnd = HWND::default();
        if platform.controller().ParentWindow(&mut hwnd).is_ok() {
            let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
        }
    });
}

/// True while the left mouse button is held down, anywhere
pub fn left_button_down() -> bool {
    unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 }
}

/// Undoes `trim` and `try_suspend` for a tab that's shown again
pub fn on_shown(webview: &Webview) {
    set_memory_target(webview, false);
    let _ = webview.with_webview(|platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return;
        };
        if let Ok(core) = platform.controller().CoreWebView2().and_then(|core| core.cast::<ICoreWebView2_3>()) {
            let _ = core.Resume();
        }
    });
}

fn set_memory_target(webview: &Webview, low: bool) {
    let level = if low {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
    } else {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
    };
    let _ = webview.with_webview(move |platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return;
        };
        if let Ok(core) = platform.controller().CoreWebView2().and_then(|core| core.cast::<ICoreWebView2_19>()) {
            let _ = core.SetMemoryUsageTargetLevel(level);
        }
    });
}

/// Freezes a hidden tab: scripts and timers stop and WebView2 trims its
/// memory further. Only works while the webview is hidden; showing it
/// resumes the page. `done` gets whether it worked, on the main thread
pub fn try_suspend(webview: &Webview, done: impl FnOnce(bool) + Send + 'static) {
    let _ = webview.with_webview(move |platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return;
        };
        let Ok(core) = platform.controller().CoreWebView2().and_then(|core| core.cast::<ICoreWebView2_3>()) else {
            return;
        };
        let handler = TrySuspendCompletedHandler::create(Box::new(move |result, suspended| {
            done(result.is_ok() && suspended);
            Ok(())
        }));
        let _ = core.TrySuspend(&handler);
    });
}

/// What a page's told of a request Ligma answers itself (see `intercept`)
pub enum Answer {
    Taken,
    Refused,
    Bytes(Vec<u8>),
}

/// Answers the requests tab `webview` makes to addresses starting with
/// `prefix` itself, mostly with an empty response, so they never reach the
/// network: `on` gets the rest of the address and the request's body, on
/// the main thread, and says whether it could be taken. How the native
/// renderer's page script hands Ligma what it reads, as Figma tabs get no
/// IPC. `added` is told whether that's set up
pub fn intercept(
    webview: &Webview,
    prefix: String,
    on: impl Fn(&str, Vec<u8>) -> Answer + Send + 'static,
    added: impl FnOnce(bool) + Send + 'static,
) {
    let result = webview.with_webview(move |platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return added(false);
        };
        let Ok(core) = platform.controller().CoreWebView2() else {
            return added(false);
        };
        added(answer(&core, platform.environment(), prefix, on));
    });
    if result.is_err() {
        log::warn!("native renderer: couldn't reach the tab's webview");
    }
}

/// `intercept`, of the page `core` has
unsafe fn answer(core: &ICoreWebView2, environment: ICoreWebView2Environment, prefix: String, on: impl Fn(&str, Vec<u8>) -> Answer + 'static) -> bool {
    let filter = windows_core::HSTRING::from(format!("{prefix}*"));
    let filtered = match core.cast::<ICoreWebView2_22>() {
        Ok(core) => core.AddWebResourceRequestedFilterWithRequestSourceKinds(
            &filter,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
            COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
        ),
        Err(_) => core.AddWebResourceRequestedFilter(&filter, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL),
    };
    if filtered.is_err() {
        return false;
    }
    let handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let request = args.Request()?;
        let mut uri = windows_core::PWSTR::null();
        request.Uri(&mut uri)?;
        let uri = take_pwstr(uri);
        let Some(rest) = uri.strip_prefix(prefix.as_str()) else {
            return Ok(());
        };
        let mut body = Vec::new();
        if let Ok(content) = request.Content() {
            let mut buffer = vec![0u8; 1 << 20];
            loop {
                let mut read = 0u32;
                if content.Read(buffer.as_mut_ptr().cast(), buffer.len() as u32, Some(&mut read)).is_err() || read == 0 {
                    break;
                }
                body.extend_from_slice(&buffer[..read as usize]);
            }
        }
        let response = match on(rest, body) {
            Answer::Taken => environment.CreateWebResourceResponse(None, 204, w!("No Content"), w!(""))?,
            Answer::Refused => environment.CreateWebResourceResponse(None, 409, w!("Conflict"), w!(""))?,
            Answer::Bytes(bytes) => {
                let stream = SHCreateMemStream(Some(&bytes)).ok_or_else(windows_core::Error::from_thread)?;
                // Kept out of the cache, which is on disk
                environment.CreateWebResourceResponse(&stream, 200, w!("OK"), w!("Cache-Control: no-store"))?
            }
        };
        args.SetResponse(&response)?;
        Ok(())
    }));
    let mut token = 0;
    core.add_WebResourceRequested(&handler, &mut token).is_ok()
}

/// Memory shared with a tab's page, which it can write to and Ligma read
/// from any thread at once, with no round trip through either's main thread
#[derive(Clone, Copy)]
pub struct Shared {
    pub ptr: *mut u8,
    pub len: usize,
}

// The memory stays mapped till it's let go of by `unshare`
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

/// A number of its own each time it's shared, which the page has too
struct Kept(ICoreWebView2SharedBuffer, u32);
unsafe impl Send for Kept {}

/// The memory shared with each tab, by its label
static KEPT: std::sync::Mutex<Vec<(String, Shared, Kept)>> = std::sync::Mutex::new(Vec::new());

/// The `len` bytes shared with tab `label`, if they are and `number`'s the
/// last time they were, there for as long as the main thread, which this is
/// for, doesn't go on to let go of them. Not while they're being shared,
/// which could have a page's request answered in the middle
pub fn shared_with(label: &str, len: usize, number: u32) -> Option<Shared> {
    KEPT.try_lock().ok()?.iter().find(|(kept, shared, Kept(_, last))| kept == label && shared.len == len && *last == number).map(|(_, shared, _)| *shared)
}

/// Lets go of the `len` bytes shared with each tab that's closed since. On the
/// main thread, where tabs are made and memory's shared with them, so one made
/// again since keeps what it was given
pub fn unshare_closed(app: &tauri::AppHandle, len: usize) {
    let at = app.clone();
    let _ = app.run_on_main_thread(move || {
        let closed: Vec<Shared> = KEPT.lock().unwrap().iter().filter(|(label, shared, _)| shared.len == len && at.get_webview(label).is_none()).map(|(_, shared, _)| *shared).collect();
        closed.into_iter().for_each(close);
    });
}

/// Lets go of memory shared with a tab, unless it's `read` again since. On
/// the main thread, where memory's shared with tabs
pub fn unshare(app: &tauri::AppHandle, gone: Shared, read: impl Fn() -> bool + Send + 'static) {
    let _ = app.run_on_main_thread(move || {
        if !read() {
            close(gone);
        }
    });
}

fn close(gone: Shared) {
    KEPT.lock().unwrap().retain(|(_, shared, Kept(buffer, _))| {
        let gone = shared.ptr == gone.ptr;
        if gone {
            let _ = unsafe { buffer.Close() };
        }
        !gone
    });
}

/// Hands tab `webview`'s page `len` bytes of memory shared with Ligma, the
/// same each time it's asked for the tab, as an ArrayBuffer through the
/// `sharedbufferreceived` event of `chrome.webview`, whose `additionalData`
/// has another number each time as `name`. `done` gets it, on the main
/// thread, or None where WebView2 is too old to share memory
pub fn share(webview: &Webview, len: usize, name: &'static str, done: impl FnOnce(Option<Shared>) + Send + 'static) {
    let label = webview.label().to_string();
    let result = webview.with_webview(move |platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return done(None);
        };
        done(platform.controller().CoreWebView2().and_then(|core| post(&core, &platform.environment(), &label, len, name)).ok());
    });
    if result.is_err() {
        log::warn!("native renderer: couldn't reach the tab's webview");
    }
}

/// `share`, in WebView2's own terms
unsafe fn post(core: &ICoreWebView2, environment: &ICoreWebView2Environment, label: &str, len: usize, name: &str) -> windows_core::Result<Shared> {
    let core = core.cast::<ICoreWebView2_17>()?;
    let mut kept = KEPT.lock().unwrap();
    let found = kept.iter().position(|(kept, shared, _)| *kept == label && shared.len == len);
    let index = match found {
        Some(index) => index,
        None => {
            let buffer = environment.cast::<ICoreWebView2Environment12>()?.CreateSharedBuffer(len as u64)?;
            let mut ptr = std::ptr::null_mut();
            buffer.Buffer(&mut ptr)?;
            kept.push((label.to_string(), Shared { ptr, len }, Kept(buffer, 0)));
            kept.len() - 1
        }
    };
    static NUMBER: AtomicU32 = AtomicU32::new(1);
    let (_, shared, Kept(buffer, number)) = &mut kept[index];
    *number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let data = format!("{{\"{name}\":{number}}}");
    core.PostSharedBufferToScript(&*buffer, COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_WRITE, &windows_core::HSTRING::from(&data))?;
    Ok(*shared)
}

/// Takes an image of what `webview` shows now. `done` gets it as a JPEG
/// `data:` URL, on the main thread or another, and whether it's only what
/// `cut` keeps of it, which it is where that saves encoding it whole; it
/// isn't called if the image can't be had
pub fn capture(webview: &Webview, cut: Option<impl FnOnce() -> Cut + Send + 'static>, done: impl FnOnce(String, bool) + Send + 'static) {
    let canvas = crate::native_renderer::canvas_shown(webview.label());
    let _ = webview.with_webview(move |platform| unsafe {
        let Some(platform) = platform.downcast_ref::<tauri_runtime_wry::Webview>() else {
            return;
        };
        if let Ok(core) = platform.controller().CoreWebView2() {
            capture_over(&core, canvas, cut, done);
        }
    });
}

/// The page over `canvas`, if some of it's see-through, which only a PNG
/// keeps, or as it is
unsafe fn capture_over(
    core: &ICoreWebView2,
    canvas: Option<Receiver<Canvas>>,
    cut: Option<impl FnOnce() -> Cut + Send + 'static>,
    done: impl FnOnce(String, bool) + Send + 'static,
) {
    let Ok(stream) = CreateStreamOnHGlobal(HGLOBAL::default(), true) else {
        return;
    };
    let format = if canvas.is_some() { COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG } else { COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG };
    let written = stream.clone();
    let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
        let Some(bytes) = result.ok().and_then(|_| written_to(&written)) else {
            return Ok(());
        };
        let Some(canvas) = canvas else {
            done(data_url(&bytes), false);
            return Ok(());
        };
        std::thread::spawn(move || {
            // Better the picture it had than one with nothing on the canvas
            let canvas = canvas.recv_timeout(std::time::Duration::from_secs(2)).ok();
            let page = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok().map(|page| page.into_rgba8());
            let (Some(canvas), Some(page)) = (canvas, page) else {
                return;
            };
            let small = cut.map(|cut| cut().of(page.dimensions(), |y, to| over(&page, &canvas, y, to)));
            let is_cut = small.is_some();
            if let Some(url) = small.unwrap_or_else(|| Some(data_url(&jpeg(page.dimensions(), |y, to| over(&page, &canvas, y, to))?))) {
                done(url, is_cut);
            }
        });
        Ok(())
    }));
    let _ = core.CapturePreview(format, &stream, &handler);
}

/// Row `y` of a page over the canvas under it, as RGB
fn over(page: &image::RgbaImage, canvas: &Canvas, y: u32, to: &mut [u8]) {
    let wide = page.width() as usize * 4;
    let (left, y_in) = (canvas.at.0, y as i32 - canvas.at.1);
    let wide_under = canvas.size.0 as usize * 4;
    let under = if y_in >= 0 && y_in < canvas.size.1 as i32 { &canvas.rgba[y_in as usize * wide_under..][..wide_under] } else { &[] };
    for (x, (pixel, to)) in page.as_raw()[y as usize * wide..][..wide].chunks_exact(4).zip(to.chunks_exact_mut(3)).enumerate() {
        let at = usize::try_from(x as i32 - left).ok().and_then(|x| under.get(x * 4..x * 4 + 3)).unwrap_or(&[0; 3]);
        let a = u32::from(pixel[3]);
        for nth in 0..3 {
            to[nth] = ((u32::from(pixel[nth]) * a + u32::from(at[nth]) * (255 - a) + 127) / 255) as u8;
        }
    }
}

/// An image `size` pixels large, whose rows of RGB `row` writes, as a JPEG.
/// It's encoded in strips side by side, each what's between two restart
/// markers, which is most of the wait for the launcher's image otherwise
fn jpeg(size: (u32, u32), row: impl Fn(u32, &mut [u8]) + Sync) -> Option<Vec<u8>> {
    let (width, height) = size;
    let blocks = width.div_ceil(8);
    let threads = std::thread::available_parallelism().map_or(1, |count| count.get().min(8)) as u32;
    // Restart markers come at most this many blocks apart
    let rows = height.div_ceil(8).div_ceil(threads).min(65535 / blocks) * 8;
    let strip = |top: u32| {
        let tall = rows.min(height - top);
        let mut rgb = vec![0; width as usize * tall as usize * 3];
        for (y, to) in (top..).zip(rgb.chunks_exact_mut(width as usize * 3)) {
            row(y, to);
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85).encode(&rgb, width, tall, image::ExtendedColorType::Rgb8).ok()?;
        Some(jpeg)
    };
    let strips: Vec<Option<Vec<u8>>> = std::thread::scope(|scope| {
        let strip = &strip;
        let running: Vec<_> = (0..height).step_by(rows as usize).map(|top| scope.spawn(move || strip(top))).collect();
        running.into_iter().map(|strip| strip.join().ok().flatten()).collect()
    });
    let mut whole = Vec::new();
    for (nth, strip) in strips.into_iter().enumerate() {
        let strip = strip?;
        // Past the first strip's, headers go: they're the same but for the height
        let mut at = 2;
        loop {
            let (marker, long) = (*strip.get(at + 1)?, u16::from_be_bytes([*strip.get(at + 2)?, *strip.get(at + 3)?]) as usize);
            if nth == 0 {
                if marker == 0xDA {
                    whole.extend([0xFF, 0xDD, 0, 4]);
                    whole.extend(((blocks * rows / 8) as u16).to_be_bytes());
                }
                let kept = if at == 2 { 0 } else { at };
                whole.extend(strip.get(kept..at + 2 + long)?);
                if marker == 0xC0 {
                    let tall = whole.len() - long + 3;
                    whole[tall..tall + 2].copy_from_slice(&(height as u16).to_be_bytes());
                }
            }
            at += 2 + long;
            if marker == 0xDA {
                break;
            }
        }
        if nth > 0 {
            whole.extend([0xFF, 0xD0 + ((nth - 1) % 8) as u8]);
        }
        whole.extend(strip.get(at..strip.len() - 2)?);
    }
    whole.extend([0xFF, 0xD9]);
    Some(whole)
}

/// What a capture wrote to `stream`
unsafe fn written_to(stream: &IStream) -> Option<Vec<u8>> {
    let mut len = 0u64;
    stream.Seek(0, STREAM_SEEK_CUR, Some(&mut len)).ok()?;
    stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
    let mut bytes = vec![0u8; usize::try_from(len).ok()?];
    let mut read = 0u32;
    stream.Read(bytes.as_mut_ptr().cast(), bytes.len() as u32, Some(&mut read)).ok().ok()?;
    bytes.truncate(read as usize);
    (!bytes.is_empty()).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use webview2_com::Microsoft::Web::WebView2::Win32::{CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2Controller, ICoreWebView2Controller2, COREWEBVIEW2_COLOR, ICoreWebView2EnvironmentOptions};
    use webview2_com::{CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler, ExecuteScriptCompletedHandler};
    use windows::Win32::Foundation::RECT;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE};
    use windows::Win32::UI::WindowsAndMessaging::HWND_MESSAGE;

    /// A page in a WebView2 with an environment of its own, as each tab's
    /// is, and no window
    struct Page {
        environment: ICoreWebView2Environment,
        controller: ICoreWebView2Controller,
        core: ICoreWebView2,
    }

    impl Page {
        fn open(folder: &std::path::Path) -> Page {
            let folder = windows_core::HSTRING::from(folder.as_os_str());
            let (send, receive) = std::sync::mpsc::channel();
            CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| unsafe {
                    CreateCoreWebView2EnvironmentWithOptions(windows_core::PCWSTR::null(), &folder, None::<&ICoreWebView2EnvironmentOptions>, &handler).map_err(webview2_com::Error::WindowsError)
                }),
                Box::new(move |_, environment| {
                    let _ = send.send(environment);
                    Ok(())
                }),
            )
            .unwrap();
            let environment = receive.recv().unwrap().unwrap();
            let (send, receive) = std::sync::mpsc::channel();
            let made = environment.clone();
            CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| unsafe { made.CreateCoreWebView2Controller(HWND_MESSAGE, &handler).map_err(webview2_com::Error::WindowsError) }),
                Box::new(move |_, controller| {
                    let _ = send.send(controller);
                    Ok(())
                }),
            )
            .unwrap();
            let controller = receive.recv().unwrap().unwrap();
            let core = unsafe { controller.CoreWebView2() }.unwrap();
            let page = Page { environment, controller, core };
            page.run("chrome.webview.addEventListener('sharedbufferreceived', (event) => { window.shared = new Float64Array(event.getBuffer()); })");
            page
        }

        fn run(&self, script: &str) -> String {
            let (send, receive) = std::sync::mpsc::channel();
            let (core, script) = (self.core.clone(), windows_core::HSTRING::from(script));
            ExecuteScriptCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| unsafe { core.ExecuteScript(&script, &handler).map_err(webview2_com::Error::WindowsError) }),
                Box::new(move |_, result| {
                    let _ = send.send(result);
                    Ok(())
                }),
            )
            .unwrap();
            receive.recv().unwrap()
        }

        /// Whether the page and Ligma each see what the other writes to
        /// memory shared as tab `label`'s
        fn shares(&self, label: &str) -> Result<Shared, String> {
            let shared = unsafe { post(&self.core, &self.environment, label, 4096, "test") }.map_err(|error| error.to_string())?;
            let slots = shared.ptr as *mut f64;
            static NTH: AtomicU32 = AtomicU32::new(1);
            let number = NTH.fetch_add(1, Ordering::Relaxed) as f64 + 0.5;
            unsafe { slots.write_volatile(number) };
            let until = Instant::now() + Duration::from_secs(5);
            while self.run("window.shared ? (shared[1] = shared[0]) : null") != number.to_string() {
                if Instant::now() > until {
                    return Err("the page doesn't see it".into());
                }
            }
            match unsafe { slots.add(1).read_volatile() } == number {
                true => Ok(shared),
                false => Err("Ligma doesn't see it".into()),
            }
        }
    }

    /// What image_files.js reads back, as Figma's engine waits for it: how
    /// long that takes, and that nothing's stuck where Ligma's main thread is
    /// busy, making another tab or closing this one. From Figma's own address,
    /// though nothing's asked of it: Ligma answers for the page too
    #[test]
    #[ignore = "starts WebView2, out of sight"]
    fn a_page_reads_files_back_as_it_waits() {
        use crate::native_renderer::image_files;
        use sha2::Digest;
        const PREFIX: &str = "https://www.figma.com/__ligma_native/test/";
        // As image_files.js does
        const READ: &str = "const ask = (key) => { const request = new XMLHttpRequest(); request.open('GET', '/__ligma_native/test/file-' + key, false);
                request.overrideMimeType('text/plain; charset=x-user-defined'); request.send(); return request; };
            chrome.webview.addEventListener('sharedbufferreceived', (event) => (window.memory = { bytes: new Uint8Array(event.getBuffer()), number: event.additionalData.ligmaFiles }));
            window.text = (hash) => { const from = performance.now(), { status, responseText: text } = ask(hash);
                const array = new Uint8Array(text.length); for (let i = 0; i < array.length; i++) array[i] = text.charCodeAt(i);
                window.last = array; return [status, array.length, Math.round((performance.now() - from) * 10) / 10]; };
            window.read = (hash, bytes) => { const from = performance.now(), array = new Uint8Array(bytes); let status;
                for (let at = 0; at < bytes; at += memory.bytes.length) { status = ask(`${hash}-${memory.number}-${at}`).status; array.set(memory.bytes.subarray(0, bytes - at), at); }
                window.last = array; return [status, array.length, Math.round((performance.now() - from) * 10) / 10]; }";
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.unwrap();
        let folder = std::env::temp_dir().join(format!("ligma-test-webview2-files-{}", std::process::id()));
        let page = Page::open(&folder);
        // In KB, the first as most are
        let sizes = [70u32, 1000, 10_000, 40_000];
        let mut digests = serde_json::Map::new();
        for size in sizes {
            let bytes: Vec<u8> = (0..size * 1000).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
            let digest: String = sha2::Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect();
            digests.insert(format!("image{size}"), digest.into());
            std::fs::write(folder.join(format!("image{size}")), bytes).unwrap();
        }
        let (files, core, environment) = (folder.clone(), page.core.clone(), page.environment.clone());
        let on = move |key: &str, body: Vec<u8>| match key {
            "page" => Answer::Bytes(b"<!doctype html><title>test</title>".to_vec()),
            "files" => image_files::ask("test", &body, |hash| Some(files.join(hash)), || {
                unsafe { post(&core, &environment, "test files", image_files::PART_BYTES, "ligmaFiles") }.unwrap();
            }),
            "files-back" => image_files::read_all("test", &body),
            _ => key.strip_prefix("file-").map_or(Answer::Refused, |asked| image_files::read("test", asked, |number| shared_with("test files", image_files::PART_BYTES, number))),
        };
        unsafe {
            assert!(answer(&page.core, page.environment.clone(), PREFIX.into(), on));
            page.core.Navigate(&windows_core::HSTRING::from(format!("{PREFIX}page"))).unwrap();
        }
        let till = |script: &str, said: &str| {
            let until = Instant::now() + Duration::from_secs(20);
            while page.run(script) != said {
                assert!(Instant::now() < until, "{script} never was {said}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        till("document.title", "\"test\"");
        page.run(READ);
        let body = serde_json::json!({ "page": "1", "files": digests }).to_string();
        page.run(&format!("window.body = {}", serde_json::to_string(&body).unwrap()));
        till("fetch('/__ligma_native/test/files', { method: 'POST', body }).then((answer) => answer.json()).then((has) => (window.has = has.length)); window.has", "4");
        till("window.memory?.bytes.length", &image_files::PART_BYTES.to_string());
        let mut said = Vec::new();
        for size in sizes {
            let hash = format!("image{size}");
            for (how, status) in [("read", 204.0), ("text", 200.0)] {
                let took: Vec<f64> = (0..3)
                    .map(|_| {
                        let answer: [f64; 3] = serde_json::from_str(&page.run(&format!("{how}('{hash}', {size}e3)"))).unwrap();
                        assert_eq!(answer[..2], [status, size as f64 * 1e3]);
                        answer[2]
                    })
                    .collect();
                page.run("window.digest = null; crypto.subtle.digest('SHA-256', last).then((digest) => (window.digest = Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, '0')).join('')))");
                till("window.digest", &digests[&hash].to_string());
                said.push(format!("{size} KB as {how} in {took:?} ms"));
            }
        }
        // Many at once, as before they're all read, and how long the page
        // stood still for at most meanwhile
        page.run("window.back = async (hashes) => { let last = performance.now(), still = 0; const from = last;
                const timer = setInterval(() => { const now = performance.now(); still = Math.max(still, now - last); last = now; }, 1);
                const answer = await fetch('/__ligma_native/test/files-back', { method: 'POST', body: JSON.stringify(hashes) }), bytes = new Uint8Array(await answer.arrayBuffer());
                const took = performance.now() - from; clearInterval(timer);
                window.all = [answer.status, bytes.length, bytes.length > 0 && [0, bytes.length - 1].map((at) => bytes[at] === last70[at % 70000]).join(), Math.round(took * 10) / 10, Math.round(still * 10) / 10]; }");
        // Not given back: a list of 70,000 holds the browser up for 2 s
        page.run("read('image70', 70e3); window.last70 = last; 0");
        for _ in 0..3 {
            page.run("window.all = null; back(Array(58).fill('image70'))");
            till("window.all?.slice(0, 3)", "[200,4060000,\"true,true\"]");
            said.push(format!("58 of 70 KB at once in {} ms, the page still for {} of it", page.run("all[3]"), page.run("all[4]")));
        }
        page.run("window.all = null; back(['image70', 'another'])");
        till("window.all?.[0]", "409");
        assert_eq!(page.run("[ask('another').status, ask(`another-${memory.number}-0`).status, ask(`image70-${memory.number + 1}-0`).status, ask(`image70-${memory.number}-70001`).status]"), "[409,409,409,409]");
        let trips = "(() => { const took = Array.from({ length: 40 }, () => { const from = performance.now(); ask('another'); return performance.now() - from; }).sort((a, b) => a - b); return [took[0], took[20], took[39]].map((ms) => Math.round(ms * 10) / 10); })()";
        said.push(format!("{} ms to be told no, the least, median and most", page.run(trips)));
        // The main thread making another tab meanwhile, whose wait has it answer
        page.run("window.got = null; setTimeout(() => (window.got = read('image10000', 10e6)), 30)");
        let began = Instant::now();
        let other = Page::open(&folder);
        said.push(format!("another tab made in {} ms", began.elapsed().as_millis()));
        till("window.got?.[1]", "10000000");
        said.push(format!("10 MB beside that in {} ms", page.run("got[2]")));
        // Or busy with something else, and then closing the tab that waits
        page.run("setTimeout(() => text('image40000'), 0)");
        std::thread::sleep(Duration::from_millis(300));
        let began = Instant::now();
        unsafe { page.controller.Close() }.unwrap();
        assert_eq!(other.run("1 + 1"), "2");
        said.push(format!("closed as it waited in {} ms", began.elapsed().as_millis()));
        assert!(began.elapsed() < Duration::from_secs(5), "{said:?}");
        let mut browser = 0;
        unsafe {
            other.core.BrowserProcessId(&mut browser).unwrap();
            let process = OpenProcess(PROCESS_SYNCHRONIZE, false, browser).unwrap();
            other.controller.Close().unwrap();
            WaitForSingleObject(process, 10_000);
        }
        image_files::page_gone("test");
        KEPT.lock().unwrap().retain(|(label, ..)| label != "test files");
        std::fs::remove_dir_all(&folder).unwrap();
        println!("read back: {}", said.join(", "));
    }

    /// Encoded in strips, a picture is the very one it is encoded in one
    #[test]
    fn strips_make_the_same_picture() {
        for size in [(1u32, 1u32), (333, 70), (640, 129), (2560, 1440)] {
            let row = |y: u32, to: &mut [u8]| {
                for (x, to) in to.chunks_exact_mut(3).enumerate() {
                    let noise = (x as u32 * 7919 + y * 104729) % 61;
                    to.copy_from_slice(&[(x as u32 / 3 + noise) as u8, (y + noise) as u8, (x as u32 ^ y) as u8]);
                }
            };
            let mut rgb = vec![0; (size.0 * size.1 * 3) as usize];
            (0..).zip(rgb.chunks_exact_mut(size.0 as usize * 3)).for_each(|(y, to)| row(y, to));
            let mut one = Vec::new();
            let started = Instant::now();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut one, 85).encode(&rgb, size.0, size.1, image::ExtendedColorType::Rgb8).unwrap();
            let (in_one, started) = (started.elapsed(), Instant::now());
            let strips = jpeg(size, row).unwrap();
            println!("{size:?}: {in_one:?} in one, {:?} in strips", started.elapsed());
            let decoded = |jpeg: &[u8]| image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).unwrap().into_rgb8();
            assert!(decoded(&one) == decoded(&strips), "{size:?}");
        }
    }

    /// A picture of a page whose canvas is see-through has what's under it
    #[test]
    #[ignore = "starts WebView2, out of sight"]
    fn pictures_whats_under_a_page() {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.unwrap();
        let folder = std::env::temp_dir().join(format!("ligma-test-webview2-picture-{}", std::process::id()));
        let page = Page::open(&folder);
        unsafe {
            let controller: ICoreWebView2Controller2 = page.controller.cast().unwrap();
            controller.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 0, R: 0, G: 0, B: 0 }).unwrap();
            page.controller.SetBounds(RECT { left: 0, top: 0, right: 300, bottom: 100 }).unwrap();
        }
        // Red, half red and nothing
        page.run("document.body.innerHTML = '<div style=\"position:fixed;inset:0;background:linear-gradient(90deg,red 33%,rgb(255 0 0/.5) 33% 66%,transparent 66%)\"></div>'");
        let (to, canvas) = std::sync::mpsc::channel();
        assert!(to.send(Canvas { rgba: [0, 0, 255, 255].repeat(300 * 90), size: (300, 90), at: (0, 10) }).is_ok());
        let (done, picture) = std::sync::mpsc::channel();
        unsafe { capture_over(&page.core, Some(canvas), None::<fn() -> Cut>, move |url, _| done.send(url).unwrap()) };
        let until = Instant::now() + Duration::from_secs(20);
        let url = loop {
            assert!(Instant::now() < until, "no picture");
            // What pumps messages, which it's told by
            page.run("0");
            if let Ok(url) = picture.recv_timeout(Duration::from_millis(5)) {
                break url;
            }
        };
        unsafe { page.controller.Close() }.unwrap();
        use base64::Engine;
        let jpeg = base64::engine::general_purpose::STANDARD.decode(url.strip_prefix("data:image/jpeg;base64,").unwrap()).unwrap();
        let picture = image::load_from_memory(&jpeg).unwrap().into_rgb8();
        let at = |x: f32| picture.get_pixel((picture.width() as f32 * x) as u32, picture.height() / 2).0;
        for (x, is) in [(0.15, [255, 0, 0]), (0.5, [128, 0, 128]), (0.85, [0, 0, 255])] {
            assert!(at(x).iter().zip(is).all(|(&a, b): (&u8, u8)| a.abs_diff(b) < 12), "{:?} at {x}, not {is:?}", at(x));
        }
    }

    /// Tabs made again keep the memory shared with them before, though each
    /// has an environment of its own and WebView2 may have ended under them,
    /// and get other memory once that's let go of. A page's worker has it too
    /// once it's handed to it, as images are written to
    #[test]
    #[ignore = "starts WebView2, out of sight"]
    fn memory_shared_with_a_tab_made_again() {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.unwrap();
        let folder = std::env::temp_dir().join(format!("ligma-test-webview2-{}", std::process::id()));
        let (first, beside) = (Page::open(&folder), Page::open(&folder));
        let before = first.shares("tab").unwrap();
        let mut said = vec![format!("beside another: {:?}", beside.shares("tab").map(|shared| shared.ptr == before.ptr))];
        unsafe { first.controller.Close() }.unwrap();
        let again = Page::open(&folder);
        said.push(format!("made again: {:?}", again.shares("tab").map(|shared| shared.ptr == before.ptr)));
        again.run("new Worker(URL.createObjectURL(new Blob(['onmessage = ({ data }) => { new Float64Array(data)[2] = 7.5; }']))).postMessage(shared.buffer, [shared.buffer])");
        let until = Instant::now() + Duration::from_secs(5);
        let by_worker = || unsafe { (before.ptr as *const f64).add(2).read_volatile() } == 7.5;
        while !by_worker() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        said.push(format!("written by a worker: {}", by_worker()));
        let mut browser = 0;
        unsafe { again.core.BrowserProcessId(&mut browser) }.unwrap();
        unsafe {
            let process = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, browser).unwrap();
            TerminateProcess(process, 1).unwrap();
            WaitForSingleObject(process, 10_000);
        }
        let after = Page::open(&folder);
        said.push(format!("after WebView2 ended: {:?}", after.shares("tab").map(|shared| shared.ptr == before.ptr)));
        close(before);
        let kept = KEPT.lock().unwrap().len();
        said.push(format!("let go of: {:?}, {kept} kept", after.shares("tab").map(|_| true)));
        unsafe { after.core.BrowserProcessId(&mut browser) }.unwrap();
        unsafe {
            let process = OpenProcess(PROCESS_SYNCHRONIZE, false, browser).unwrap();
            for page in [&beside, &again, &after] {
                let _ = page.controller.Close();
            }
            WaitForSingleObject(process, 10_000);
        }
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(said, ["beside another: Ok(true)", "made again: Ok(true)", "written by a worker: true", "after WebView2 ended: Ok(true)", "let go of: Ok(true), 0 kept"]);
    }
}
