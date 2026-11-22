// Hide the console window on Windows release builds
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adjustments;
mod ai_actions;
mod app_icon;
mod appearance;
mod auth;
mod background;
mod copy_code;
#[cfg(target_os = "linux")]
mod desktop_entry;
mod discord_ipc;
mod downloads;
mod effects;
mod emoji_picker;
#[cfg(windows)]
mod figma_scheme;
mod frame_colors;
#[cfg(windows)]
mod frame;
mod game_mode;
mod handoff;
mod heal;
mod home;
mod lasso;
mod layers;
mod loading_logo;
mod mcp_bridge;
mod mcp_clients;
mod models;
mod modules;
mod new_home;
mod notifications;
mod objects;
mod page_avatars;
mod plugins;
mod presence;
mod preview;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod pressure;
mod prompt;
mod report;
mod settings;
mod split;
mod tab_menu;
mod tabs;
#[cfg(target_os = "macos")]
mod titlebar;
mod toolbar;
mod updater;
mod upscale;
mod vectorize;
mod view_state;
#[cfg(windows)]
mod webview2;
#[cfg(target_os = "linux")]
mod cef;
#[cfg(target_os = "macos")]
mod web_auth;
mod whats_new;
#[cfg(target_os = "macos")]
mod wkwebview;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
mod x11_frame;

use std::process::Child;
use std::sync::Mutex;

use tauri::{Manager, RunEvent, WindowEvent};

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
/// updates. File and Window
/// hold the tab shortcuts, and Help reports a problem; Cmd+W closes the tab, not the window (or the
/// settings window, when that has focus). Other platforms have no menu bar: on Windows it would
/// show as a strip inside the window
#[cfg(target_os = "macos")]
fn build_menu(app: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};

    let name = app.package_info().name.clone();
    Menu::with_items(
        app,
        &[
            &Submenu::with_items(
                app,
                &name,
                true,
                &[
                    &PredefinedMenuItem::about(app, None, None)?,
                    &PredefinedMenuItem::separator(app)?,
                    &MenuItem::with_id(app, "settings", "Settings…", true, Some("CmdOrCtrl+,"))?,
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
            )?,
            &Submenu::with_items(
                app,
                "File",
                true,
                &[
                    &MenuItem::with_id(app, "new-tab", "New Tab", true, Some("CmdOrCtrl+T"))?,
                    &MenuItem::with_id(app, "close-tab", "Close Tab", true, Some("CmdOrCtrl+W"))?,
                ],
            )?,
            &Submenu::with_items(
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
            )?,
            &Submenu::with_items(
                app,
                "Window",
                true,
                &[
                    &PredefinedMenuItem::minimize(app, None)?,
                    &PredefinedMenuItem::maximize(app, None)?,
                    &PredefinedMenuItem::separator(app)?,
                    &MenuItem::with_id(app, "next-tab", "Show Next Tab", true, Some("Ctrl+Tab"))?,
                    &MenuItem::with_id(
                        app,
                        "previous-tab",
                        "Show Previous Tab",
                        true,
                        Some("Ctrl+Shift+Tab"),
                    )?,
                    &PredefinedMenuItem::separator(app)?,
                    &PredefinedMenuItem::fullscreen(app, None)?,
                ],
            )?,
            &Submenu::with_items(
                app,
                "Help",
                true,
                &[&MenuItem::with_id(app, "report-problem", "Report a Problem…", true, None::<&str>)?],
            )?,
        ],
    )
}

/// Undoes what Ligma started or borrowed, before it quits. Also run when an
/// update's installer quits Ligma
fn shut_down(app: &tauri::AppHandle) {
    if let Some(mut agent) = app.state::<FontAgent>().0.lock().unwrap().take() {
        let _ = agent.kill();
    }
    #[cfg(windows)]
    figma_scheme::restore();
    #[cfg(target_os = "linux")]
    desktop_entry::restore();
}

/// The engine Ligma's webviews run on: the system webview on macOS
/// (WKWebView) and Windows (WebView2), and Chromium through CEF on Linux,
/// which has no system Chromium webview to borrow. CEF runs under X11
/// (XWayland on Wayland), as it embeds webviews as X windows
///
/// A second Ligma on Linux stops in Chromium, which finds its profile in
/// use, before `tauri_plugin_single_instance` could run. Chromium hands its
/// command line to the running Ligma instead, where the links with these
/// schemes arrive as `RunEvent::Opened` (see `main`)
#[cfg(target_os = "linux")]
fn engine() -> tauri_runtime_cef::Cef {
    tauri_runtime_cef::Cef::default().deep_link_schemes(["figma".to_owned(), presence::launch_scheme()])
}

#[cfg(not(target_os = "linux"))]
fn engine() -> tauri_runtime_wry::Wry {
    tauri_runtime_wry::Wry::default()
}

#[cfg_attr(target_os = "linux", tauri_runtime_cef::cef_entry_point)]
fn main() {
    // The name GTK gives Ligma's windows (`WM_CLASS`), which the taskbar
    // matches to Ligma's desktop entry (see desktop_entry.rs)
    #[cfg(target_os = "linux")]
    glib::set_prgname(Some("ligma"));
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
                .build(),
        )
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_clipboard_manager::init())
        .on_menu_event(|app, event| {
            let _ = match event.id().as_ref() {
                "new-tab" => tabs::new_tab(app),
                "settings" => settings::open_window(app),
                "check-for-updates" => {
                    updater::check_now(app);
                    Ok(())
                }
                "report-problem" => {
                    report::open(app, None);
                    Ok(())
                }
                "close-tab" if settings::close_if_focused(app) => Ok(()),
                "close-tab" => tabs::close_active(app),
                "next-tab" => tabs::cycle(app, 1),
                "previous-tab" => tabs::cycle(app, -1),
                id if id.starts_with("tab-menu:") => tabs::on_menu(app, &id["tab-menu:".len()..]),
                _ => Ok(()),
            };
        })
        .invoke_handler(tauri::generate_handler![
            tabs::tab_bar_ready,
            tabs::tab_shortcut,
            tabs::set_title_bars,
            tabs::select_tab,
            tabs::close_tab,
            tabs::open_new_tab,
            tabs::tab_menu,
            tabs::move_tab_to,
            tabs::tear_off_tab,
            tabs::set_split_ratio,
            tabs::window_control,
            tabs::update_now,
            settings::get_settings,
            settings::get_theme,
            settings::set_settings,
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
        ])
        .setup(|app| {
            report::catch_panics(app.handle());
            #[cfg(target_os = "macos")]
            wkwebview::disable_screen_time();
            app.manage(FontAgent(Mutex::new(start_font_agent())));
            app.manage(auth::Pending::default());
            // A sign-in cut short by a crash may still have Figma's
            // `figma://` borrowed
            #[cfg(windows)]
            {
                figma_scheme::restore();
                figma_scheme::claim_if_free();
            }
            #[cfg(target_os = "linux")]
            desktop_entry::register(app.handle());
            // Before settings::load writes the settings file on first launch
            whats_new::init(app.handle());
            let settings = settings::load(app.handle());
            appearance::init(app.handle(), &settings);
            app_icon::init(app.handle(), &settings);
            layers::init(&settings);
            frame_colors::init(&settings);
            home::init(&settings);
            new_home::init(&settings);
            toolbar::init(&settings);
            adjustments::init(&settings);
            ai_actions::init(&settings);
            copy_code::init(&settings);
            lasso::init(&settings);
            effects::init(&settings);
            game_mode::init(&settings);
            notifications::init(&settings);
            mcp_bridge::init(&settings);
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
                    tab_menu::close(&handle);
                    preview::close(&handle);
                    emoji_picker::close(&handle);
                    split::close(&handle);
                    prompt::close_all(&handle);
                    settings::close(&handle);
                }
            });

            tabs::apply_scale(app.handle());
            tabs::restore(app.handle(), &settings)?;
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
            std::thread::spawn(move || loop {
                std::thread::sleep(split::LAYOUT_EVERY);
                tabs::refresh_splits(&handle);
            });
            let handle = app.handle().clone();
            std::thread::spawn(move || split::watch(handle));

            let handle = app.handle().clone();
            std::thread::spawn(move || {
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
        .build(tauri::generate_context!())
        .unwrap_or_else(|error| {
            // A second Ligma on Linux, whose links Chromium has handed to the
            // running one (see `engine`)
            #[cfg(target_os = "linux")]
            if std::env::args().skip(1).any(|arg| arg.contains("://")) {
                log::info!("Another Ligma is running: {error}");
                std::process::exit(0);
            }
            panic!("error while building Ligma: {error}")
        })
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
