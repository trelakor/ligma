//! Winit's GTK4 backend.

use winit_core::event_loop::ActiveEventLoop as CoreActiveEventLoop;
use winit_core::window::{PlatformWindowAttributes, Window as CoreWindow};

pub use self::event_loop::{ActiveEventLoop, EventLoop, PlatformSpecificEventLoopAttributes};
pub use self::window::Window;

macro_rules! os_error {
    ($error:expr $(,)?) => {{ winit_core::error::OsError::new(line!(), file!(), $error) }};
}

mod cursor;
mod dnd;
mod event_loop;
mod icon;
mod keysym;
mod monitor;
mod sink;
mod wayland;
mod window;
mod x11;

/// Additional methods on [`ActiveEventLoop`] that are specific to GTK4.
pub trait ActiveEventLoopExtGtk4 {
    /// True if the [`ActiveEventLoop`] uses GTK4.
    fn is_gtk4(&self) -> bool;
}

impl ActiveEventLoopExtGtk4 for dyn CoreActiveEventLoop + '_ {
    #[inline]
    fn is_gtk4(&self) -> bool {
        self.cast_ref::<ActiveEventLoop>().is_some()
    }
}

/// Additional methods on [`EventLoop`] that are specific to GTK4.
pub trait EventLoopExtGtk4 {
    /// True if the [`EventLoop`] uses GTK4.
    fn is_gtk4(&self) -> bool;
}

/// Additional methods when building event loop that are specific to GTK4.
pub trait EventLoopBuilderExtGtk4 {
    /// Force using GTK4.
    fn with_gtk4(&mut self) -> &mut Self;

    /// Whether to allow the event loop to be created off of the main thread.
    fn with_any_thread(&mut self, any_thread: bool) -> &mut Self;

    /// Set the GTK application ID.
    fn with_application_id(&mut self, application_id: String) -> &mut Self;
}

/// Additional methods on [`Window`] that are specific to GTK4.
///
/// [`Window`]: winit_core::window::Window
pub trait WindowExtGtk4 {
    /// Returns the underlying GTK application window, which a popup, a window built with a
    /// parent of this event loop, doesn't have
    ///
    /// GTK objects must be used according to GTK's thread and main-context rules.
    fn gtk_window(&self) -> Option<gtk4::ApplicationWindow>;

    /// Returns the popover a popup is, a window built with a parent of this event loop: a
    /// surface the desktop places in its parent, an `xdg_popup` on Wayland
    fn gtk_popover(&self) -> Option<gtk4::Popover>;

    /// Puts `child` in the window, as its only content. A popup is as large as its size says
    /// whatever the size its content asks for
    fn set_child(&self, child: &gtk4::Widget);

    /// Makes a popup a popup of `parent` instead, in which it's placed from then on. It's
    /// hidden as it changes parent
    fn set_parent_window(&self, parent: &dyn CoreWindow);

    /// Whether an undecorated window keeps GTK's frame without its title bar: its shadow,
    /// rounded corners and resize edges. See [`WindowAttributesGtk4::with_undecorated_shadow`]
    fn set_undecorated_shadow(&self, shadow: bool);
}

impl WindowExtGtk4 for dyn CoreWindow + '_ {
    #[inline]
    fn gtk_window(&self) -> Option<gtk4::ApplicationWindow> {
        self.cast_ref::<Window>()?.gtk_window()
    }

    #[inline]
    fn gtk_popover(&self) -> Option<gtk4::Popover> {
        self.cast_ref::<Window>()?.gtk_popover()
    }

    fn set_child(&self, child: &gtk4::Widget) {
        if let Some(window) = self.cast_ref::<Window>() {
            window.set_child(child);
        }
    }

    fn set_parent_window(&self, parent: &dyn CoreWindow) {
        if let (Some(window), Some(parent)) = (self.cast_ref::<Window>(), parent.cast_ref::<Window>()) {
            window.set_parent_window(parent);
        }
    }

    fn set_undecorated_shadow(&self, shadow: bool) {
        if let Some(window) = self.cast_ref::<Window>() {
            window.set_undecorated_shadow(shadow);
        }
    }
}

/// The GTK setting with the desktop's light or dark, from GTK 4.20
pub(crate) const COLOR_SCHEME: &str = "gtk-interface-color-scheme";

thread_local! {
    /// Whether the desktop asked GTK for dark, before any window picked its own
    static DESKTOP_PREFERS_DARK: std::cell::OnceCell<bool> = const { std::cell::OnceCell::new() };
}

/// The light or dark the desktop asks for, which windows follow when they have no theme of
/// their own. Call on the main thread, once GTK is initialized
pub fn system_theme() -> winit_core::window::Theme {
    use gtk4::prelude::*;
    use winit_core::window::Theme;

    let Some(settings) = gtk4::Settings::default() else {
        return Theme::Light;
    };
    let prefers_dark = DESKTOP_PREFERS_DARK
        .with(|dark| *dark.get_or_init(|| settings.is_gtk_application_prefer_dark_theme()));
    // GTK 4.20 and later have the desktop's color scheme from its settings portal: 2 is dark,
    // 3 light, anything else unknown
    let scheme = settings
        .find_property(COLOR_SCHEME)
        .and_then(|_| settings.property_value(COLOR_SCHEME).transform::<i32>().ok())
        .and_then(|value| value.get::<i32>().ok());
    match scheme {
        Some(2) => Theme::Dark,
        Some(3) => Theme::Light,
        _ if prefers_dark => Theme::Dark,
        _ => Theme::Light,
    }
}

/// Window attributes specific to GTK4.
///
/// GTK application identity is configured on
/// [`EventLoopBuilderExtGtk4::with_application_id`] because it is a process/application property,
/// not a per-window setting.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct WindowAttributesGtk4 {
    pub(crate) undecorated_shadow: bool,
}

impl WindowAttributesGtk4 {
    /// Keeps GTK's frame on an undecorated window, without its title bar: its shadow,
    /// rounded corners and resize edges, drawn by GTK where the compositor leaves window
    /// frames to apps. Off by default
    pub fn with_undecorated_shadow(mut self, shadow: bool) -> Self {
        self.undecorated_shadow = shadow;
        self
    }
}

impl PlatformWindowAttributes for WindowAttributesGtk4 {
    fn box_clone(&self) -> Box<dyn PlatformWindowAttributes> {
        Box::new(self.clone())
    }
}
