// Hide the console window on Windows release builds
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adjustments;
mod ai_actions;
mod app_icon;
mod appearance;
mod auth;
mod background;
mod color_adjustments;
mod copy_code;
#[cfg(target_os = "linux")]
mod desktop_entry;
mod discord_ipc;
mod dom;
mod downloads;
mod effects;
mod figma_flags;
#[cfg(target_os = "linux")]
mod electron;
mod emoji_picker;
mod file_load;
#[cfg(windows)]
mod figma_scheme;
mod frame_colors;
#[cfg(windows)]
mod frame;
mod game_mode;
mod handoff;
mod heal;
mod home;
mod image_cache;
mod interface_font;
mod keyboard;
mod lasso;
mod launcher;
mod layers;
mod loading_logo;
mod mcp_bridge;
mod mcp_clients;
mod models;
mod modules;
mod native_renderer;
mod new_home;
mod notifications;
mod objects;
mod page_avatars;
#[cfg(windows)]
mod patient;
mod plugin_api;
mod plugins;
mod presence;
mod preview;
mod pressure;
mod prompt;
mod report;
mod settings;
mod split;
mod tab_menu;
mod tabs;
mod three_d;
#[cfg(target_os = "macos")]
mod titlebar;
mod toolbar;
mod unfinished;
mod updater;
mod upscale;
mod vectorize;
mod view_state;
#[cfg(windows)]
mod webview2;
#[cfg(target_os = "macos")]
mod web_auth;
mod whats_new;
mod whole;
#[cfg(target_os = "macos")]
mod wkwebview;
#[cfg(target_os = "linux")]
mod x11;

use std::process::Child;
use std::sync::Mutex;

use tauri::{Manager, RunEvent, WindowEvent};

// The tests count what's asked for with one of their own
#[cfg(all(windows, not(test)))]
#[global_allocator]
static MEMORY: patient::Patient = patient::Patient(std::alloc::System);

/// Font agent process started by Ligma, killed again on exit
struct FontAgent(Mutex<Option<Child>>);

/// Where the Figma desktop app and Figma's font installer put the agent
#[cfg(target_os = "macos")]
fn font_agent_path() -> Option<std::path::PathBuf> {
    Some(
        std::path::PathBuf::from(std::env::var_os("HOME")?)
            .join("Library/Application Support/Figma/FigmaAgent.app/Contents/MacOS/figma_agent"),
    )
}

#[cfg(windows)]
fn font_agent_path() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("FigmaAgent/figma_agent.exe"))
}

/// Figma has no font agent for Linux; figma-agent-linux, which stands in
/// for it, installs here when it isn't run as a service
#[cfg(not(any(target_os = "macos", windows)))]
fn font_agent_path() -> Option<std::path::PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| Some(std::path::PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
    Some(data.join("figma-agent/figma-agent"))
}

/// Starts Figma's local font helper if it isn't already running. figma.com
/// asks it (on http://127.0.0.1:44950 or https://figmadaemon.com:44960) for
/// the user's installed fonts. It normally runs only alongside the Figma
/// desktop app or Figma's font installer
fn start_font_agent() -> Option<Child> {
    use std::net::{SocketAddr, TcpStream};
    use std::process::{Command, Stdio};
    use std::time::Duration;

    let addr = SocketAddr::from(([127, 0, 0, 1], 44950));
    if TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok() {
        return None;
    }
    let exe = font_agent_path().filter(|exe| exe.is_file())?;
    let mut command = Command::new(exe);
    command.stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.spawn().ok()
}

/// macOS menu bar. The app menu opens the settings window and checks for
/// updates. File and Window hold Ligma's tab actions, on the shortcuts set
/// in Settings > Keyboard (see keyboard.rs), and Help reports a problem;
/// Cmd+W closes the tab, not the window (or the settings window, when that
/// has focus). Other platforms have no menu bar: on Windows it would show
/// as a strip inside the window
#[cfg(target_os = "macos")]
pub fn build_menu(app: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::DynRuntime>> {
    use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};

    // Ligma action `id`, on its shortcut. One the menu bar can't take is
    // left off, so the item still shows
    let item = |id: &str, text: &str| -> tauri::Result<MenuItem<tauri::DynRuntime>> {
        let menu_id = format!("keyboard:{id}");
        let accelerator = keyboard::accelerator(id);
        MenuItem::with_id(app, &menu_id, text, true, accelerator.as_deref())
            .or_else(|_| MenuItem::with_id(app, &menu_id, text, true, None::<&str>))
    };
    let tab_items: Vec<MenuItem<tauri::DynRuntime>> = (1..=8)
        .map(|n| (format!("tab-{n}"), format!("Show Tab {n}")))
        .chain([("last-tab".to_owned(), "Show Last Tab".to_owned())])
        .filter(|(id, _)| keyboard::has_shortcut(id))
        .map(|(id, text)| item(&id, &text))
        .collect::<tauri::Result<_>>()?;

    let name = app.package_info().name.clone();
    let app_menu = Submenu::with_items(
        app,
        &name,
        true,
        &[
            &PredefinedMenuItem::about(app, None, None)?,
            &PredefinedMenuItem::separator(app)?,
            &item("settings", "Settings…")?,
            &MenuItem::with_id(app, "check-for-updates", "Check for Updates…", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::services(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, None)?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::show_all(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::quit(app, None)?,
        ],
    )?;
    let file = Submenu::with_items(
        app,
        "File",
        true,
        &[
            &item("new-tab", "New Tab")?,
            &item("close-tab", "Close Tab")?,
            &item("close-other-tabs", "Close Other Tabs")?,
            &PredefinedMenuItem::separator(app)?,
            &item("reload-tab", "Reload Tab")?,
            &item("pin-tab", "Pin or Unpin Tab")?,
            &item("move-to-new-window", "Move Tab to New Window")?,
            &PredefinedMenuItem::separator(app)?,
            &item("copy-link", "Copy Link to Tab")?,
            &item("open-in-browser", "Open Tab in Browser")?,
        ],
    )?;
    let edit = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;
    let (minimize, maximize) = (PredefinedMenuItem::minimize(app, None)?, PredefinedMenuItem::maximize(app, None)?);
    let (separator, next, previous, home) = (
        PredefinedMenuItem::separator(app)?,
        item("next-tab", "Show Next Tab")?,
        item("previous-tab", "Show Previous Tab")?,
        item("home", "Show Home")?,
    );
    let (last_separator, fullscreen) = (PredefinedMenuItem::separator(app)?, PredefinedMenuItem::fullscreen(app, None)?);
    let mut window_items: Vec<&dyn IsMenuItem<tauri::DynRuntime>> = vec![&minimize, &maximize, &separator, &next, &previous, &home];
    window_items.extend(tab_items.iter().map(|item| item as &dyn IsMenuItem<tauri::DynRuntime>));
    window_items.extend([&last_separator as &dyn IsMenuItem<tauri::DynRuntime>, &fullscreen]);
    let window = Submenu::with_items(app, "Window", true, &window_items)?;
    let help = Submenu::with_items(
        app,
        "Help",
        true,
        &[&MenuItem::with_id(app, "report-problem", "Report a Problem…", true, None::<&str>)?],
    )?;
    Menu::with_items(app, &[&app_menu, &file, &edit, &window, &help])
}

/// Undoes what Ligma started or borrowed, before it quits. Also run when an
/// update's installer quits Ligma
fn shut_down(app: &tauri::AppHandle) {
    #[cfg(windows)]
    report::got_by();
    if let Some(mut agent) = app.state::<FontAgent>().0.lock().unwrap().take() {
        let _ = agent.kill();
    }
    #[cfg(windows)]
    {
        figma_scheme::restore();
        native_renderer::quit();
    }
    #[cfg(target_os = "linux")]
    desktop_entry::restore();
}

/// The engine Ligma's webviews run on: the system webview on macOS
/// (WKWebView) and Windows (WebView2), and Chromium through Electron on
/// Linux, which has no system Chromium webview to borrow (see electron.rs)
#[cfg(target_os = "linux")]
fn engine() -> tauri_runtime_electron::Electron {
    electron::engine()
}

#[cfg(not(target_os = "linux"))]
fn engine() -> tauri_runtime_wry::Wry {
    tauri_runtime_wry::Wry::default()
}

/// Runs `work`, for as long as Ligma does, on a thread named `name`, to tell
/// which takes what of the processor
pub fn thread(name: &str, work: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().name(name.into()).spawn(work).expect("a thread can't be started");
}

fn context() -> tauri::Context {
    tauri::generate_context!()
}

/// Ligma without its windows, under a name of its own so it has a data folder
/// of its own, as does each run of the tests: some end the WebView2 that all
/// who share a folder have, and another run's tests then waited on it for good
#[cfg(all(test, windows))]
mod test_app {
    use std::time::Duration;

    use tauri::Manager;
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE};

    const NAME: &str = "dev.ligma.tests.";

    /// Removes the folders of runs of the tests, other than of those `kept`
    fn remove(kept: impl Fn(u32) -> bool) {
        for root in ["LOCALAPPDATA", "APPDATA"].iter().filter_map(std::env::var_os) {
            for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
                let run = entry.file_name().to_str().and_then(|name| name.strip_prefix(NAME)?.parse().ok());
                if run.is_some_and(|run| !kept(run)) && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    // WebView2's other processes end a moment after it
                    for _ in 0..50 {
                        if std::fs::remove_dir_all(entry.path()).is_ok() || !entry.path().exists() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        }
    }

    fn runs(process: u32) -> bool {
        unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, process) }.is_ok_and(|process| {
            let process = unsafe { windows_core::Owned::new(process) };
            unsafe { WaitForSingleObject(*process, 0) }.0 != 0
        })
    }

    /// Ends the WebView2 this run started, which else only ends after it
    fn end_webview2() {
        let mut process = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let Ok(all) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else { return };
        let all = unsafe { windows_core::Owned::new(all) };
        let mut more = unsafe { Process32FirstW(*all, &mut process) }.is_ok();
        while more {
            let name = String::from_utf16_lossy(&process.szExeFile);
            if process.th32ParentProcessID == std::process::id() && name.trim_end_matches('\0') == "msedgewebview2.exe" {
                if let Ok(browser) = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, process.th32ProcessID) } {
                    let browser = unsafe { windows_core::Owned::new(browser) };
                    unsafe {
                        let _ = TerminateProcess(*browser, 0);
                        WaitForSingleObject(*browser, 5000);
                    }
                }
            }
            more = unsafe { Process32NextW(*all, &mut process) }.is_ok();
        }
    }

    /// As the tests are done. A run where one failed doesn't come here, and
    /// has its folder removed by the next
    extern "C" fn done() {
        end_webview2();
        remove(|run| run != std::process::id());
    }

    extern "C" {
        fn atexit(done: extern "C" fn()) -> i32;
    }

    /// `asked` hears each command a page of Ligma's runs
    pub fn build(asked: impl Fn(&str) + Send + Sync + 'static) -> tauri::App {
        static TIDY: std::sync::Once = std::sync::Once::new();
        TIDY.call_once(|| {
            remove(runs);
            unsafe { atexit(done) };
        });
        named(&format!("{NAME}{}", std::process::id()), asked)
    }

    /// With a data folder of its own by that name
    pub fn named(name: &str, asked: impl Fn(&str) + Send + Sync + 'static) -> tauri::App {
        let mut context = crate::context();
        context.config_mut().identifier = name.into();
        let app = tauri::Builder::default()
            .runtime(crate::engine())
            .any_thread()
            .plugin(tauri_plugin_updater::Builder::new().build())
            .invoke_handler(move |invoke| {
                asked(invoke.message.command());
                false
            })
            .build(context)
            .unwrap();
        let settings = crate::settings::load(app.handle());
        crate::appearance::init(app.handle(), &settings);
        app.manage(crate::tabs::Tabs::new(&settings));
        app.manage(crate::updater::Pending::default());
        app
    }
}

fn main() {
    let builder = tauri::Builder::default().runtime(engine());
    #[cfg(target_os = "macos")]
    let builder = builder.menu(build_menu);
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let builder = builder.on_web_content_process_terminate(|webview, _| tabs::on_process_terminated(webview));

    builder
        // First, so a second launch exits before anything else starts. It
        // brings this window forward, and on Windows and Linux the
        // `figma://` link that started it to `auth`
        .plugin(tauri_plugin_single_instance::init(|app, _args, _| {
            if let Some(window) = tabs::focused_window(app) {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
            // Off the main thread: a link may open a tab
            #[cfg(any(windows, target_os = "linux"))]
            {
                let app = app.clone();
                std::thread::spawn(move || auth::on_args(&app, _args));
            }
        }))
        // Ligma opens links from Rust. The plugin's own handler would catch
        // `target="_blank"` clicks in Figma tabs, which have no IPC, and drop
        // them (Add account, for one)
        .plugin(report::log_plugin())
        .plugin(tauri_plugin_opener::Builder::new().open_js_links_on_click(false).build())
        // Only the main window. Settings has a fixed size, which grows with
        // new options, and the plugin would show a new tab menu or prompt
        // right away, before it's placed
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_filter(|label| label == tabs::MAIN)
                // Its title bar comes from settings (`systemTitleBar`)
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::all() - tauri_plugin_window_state::StateFlags::DECORATIONS,
                )
                .build(),
        )
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_clipboard_manager::init())
        .on_menu_event(|app, event| {
            let _ = match event.id().as_ref() {
                "check-for-updates" => {
                    updater::check_now(app);
                    Ok(())
                }
                "report-problem" => {
                    report::open(app, None);
                    Ok(())
                }
                id if id.starts_with("keyboard:") => {
                    keyboard::run(app, &id["keyboard:".len()..]);
                    Ok(())
                }
                id if id.starts_with("tab-menu:") => tabs::on_menu(app, &id["tab-menu:".len()..]),
                _ => Ok(()),
            };
        })
        .invoke_handler(tauri::generate_handler![
            tabs::tab_bar_ready,
            tabs::select_tab,
            tabs::close_tab,
            tabs::open_new_tab,
            tabs::tab_menu,
            tabs::move_tab_to,
            tabs::tear_off_tab,
            tabs::drag_tab_started,
            tabs::drop_tab_on_bar,
            tabs::drag_tab_ended,
            tabs::set_split_ratio,
            tabs::window_control,
            tabs::update_now,
            settings::get_settings,
            figma_flags::get_figma_flags,
            figma_flags::reload_figma_flags,
            figma_flags::export_figma_flags,
            figma_flags::import_figma_flags,
            settings::get_theme,
            interface_font::get_interface_fonts,
            settings::update_settings,
            settings::get_version,
            settings::check_for_updates,
            settings::report_problem,
            app_icon::set_app_icon,
            models::get_model,
            models::install_model,
            models::cancel_model,
            models::uninstall_model,
            plugins::get_plugins,
            mcp_bridge::get_mcp_status,
            mcp_bridge::copy_mcp_config,
            mcp_bridge::get_mcp_config,
            mcp_clients::get_mcp_clients,
            mcp_clients::set_mcp_client,
            native_renderer::native_action,
            plugins::import_plugin,
            plugins::set_plugin_enabled,
            plugins::remove_plugin,
            plugins::reveal_plugin,
            tab_menu::get_menu,
            tab_menu::menu_ready,
            tab_menu::menu_pick,
            preview::show_tab_preview,
            preview::hide_tab_preview,
            preview::capture_active_tab,
            preview::get_tab_preview,
            preview::tab_preview_ready,
            emoji_picker::show_emoji_picker,
            emoji_picker::get_emoji_picker,
            emoji_picker::emoji_picker_ready,
            emoji_picker::emoji_pick,
            prompt::get_prompt,
            prompt::prompt_ready,
            prompt::prompt_answer,
            prompt::prompt_open_setting,
            whats_new::get_releases,
            image_cache::get_image_cache,
            image_cache::clear_image_cache,
            keyboard::get_keyboard,
            keyboard::set_keyboard_recording,
        ])
        .setup(|app| {
            report::catch_panics(app.handle());
            #[cfg(target_os = "macos")]
            wkwebview::disable_screen_time();
            app.manage(FontAgent(Mutex::new(None)));
            // Not waited on, as finding that none answers takes a while. Held
            // locked till it's started, for `shut_down` to find it
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let agent = handle.state::<FontAgent>();
                let mut agent = agent.0.lock().unwrap();
                *agent = start_font_agent();
            });
            app.manage(auth::Pending::default());
            // A sign-in cut short by a crash may still have Figma's
            // `figma://` borrowed
            #[cfg(windows)]
            {
                figma_scheme::restore();
                figma_scheme::claim_if_free();
            }
            // Before settings::load writes the settings file on first launch
            whats_new::init(app.handle());
            let settings = settings::load(app.handle());
            native_renderer::open_gpu_ahead(&settings);
            appearance::init(app.handle(), &settings);
            app_icon::init(app.handle(), &settings);
            #[cfg(target_os = "linux")]
            desktop_entry::register(app.handle());
            image_cache::init(&settings);
            layers::init(&settings);
            frame_colors::init(&settings);
            home::init(&settings);
            figma_flags::init(&settings);
            new_home::init(&settings);
            toolbar::init(&settings);
            adjustments::init(&settings);
            color_adjustments::init(&settings);
            ai_actions::init(&settings);
            three_d::init(&settings);
            copy_code::init(&settings);
            lasso::init(&settings);
            effects::init(&settings);
            game_mode::init(&settings);
            notifications::init(&settings);
            mcp_bridge::init(&settings);
            keyboard::init(app.handle(), &settings);
            app.manage(tabs::Tabs::new(&settings));
            app.manage(presence::start(app.handle(), &settings));
            updater::start(app.handle());
            game_mode::start(app.handle());
            notifications::start(app.handle());
            mcp_bridge::start(app.handle());

            let window = tabs::build_window(app.handle(), tabs::MAIN, tauri::LogicalSize::new(1440.0, 900.0), true)?;
            let handle = app.handle().clone();
            window.on_window_event(move |event| {
                // Ligma's other windows go with it: other windows' tabs, the
                // hidden tab menu, preview or emoji picker window, a prompt or settings
                // would keep the app running
                if let WindowEvent::Destroyed = event {
                    tabs::close_other_windows(&handle);
                    tabs::close_popups(&handle);
                }
            });

            tabs::apply_scale(app.handle());
            tabs::restore(app.handle(), &settings)?;
            native_renderer::init(app.handle(), &settings);
            // Once there's a window to show it over
            report::offer_last_crash(app.handle());
            updater::offer_last_failure(app.handle());
            whats_new::offer(app.handle());
            // Started by a `figma://` link
            #[cfg(any(windows, target_os = "linux"))]
            {
                let app = app.handle().clone();
                std::thread::spawn(move || auth::on_args(&app, std::env::args().skip(1)));
            }

            let handle = app.handle().clone();
            thread("split-layout", move || split::follow(handle));
            let handle = app.handle().clone();
            thread("split-watch", move || split::watch(handle));

            let handle = app.handle().clone();
            thread("each-second", move || {
                for second in 1u64.. {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    tabs::sync_theme(&handle);
                    presence::sync(&handle);
                    // Where you are in each file, for the next launch,
                    // even one that ends without warning
                    if second % 3 == 0 {
                        tabs::keep_session(&handle);
                    }
                    if second % 30 == 0 || (second % 5 == 0 && tabs::under_pressure()) {
                        tabs::rest_idle(&handle);
                    }
                }
            });
            Ok(())
        })
        .build(context())
        .expect("error while building Ligma")
        .run(|app, event| match event {
            RunEvent::Exit => {
                shut_down(app);
                updater::install_on_quit(app);
            }
            // A link a second Ligma was started with, on Linux
            #[cfg(target_os = "linux")]
            RunEvent::Opened { urls } => {
                if let Some(window) = tabs::focused_window(app) {
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
                let app = app.clone();
                std::thread::spawn(move || auth::on_args(&app, urls.into_iter().map(String::from)));
            }
            _ => {}
        });
}
