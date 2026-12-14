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
    /// Returns the underlying GTK application window.
    ///
    /// GTK objects must be used according to GTK's thread and main-context rules.
    fn gtk_window(&self) -> Option<gtk4::ApplicationWindow>;

    /// Whether GTK draws the window's frame (see
    /// [`WindowAttributesGtk4::with_client_side_frame`])
    fn has_client_side_frame(&self) -> bool;
}

impl WindowExtGtk4 for dyn CoreWindow + '_ {
    #[inline]
    fn gtk_window(&self) -> Option<gtk4::ApplicationWindow> {
        Some(self.cast_ref::<Window>()?.gtk_window())
    }

    #[inline]
    fn has_client_side_frame(&self) -> bool {
        self.cast_ref::<Window>().is_some_and(|window| window.has_client_side_frame())
    }
}

/// Window attributes specific to GTK4.
///
/// GTK application identity is configured on
/// [`EventLoopBuilderExtGtk4::with_application_id`] because it is a process/application property,
/// not a per-window setting.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct WindowAttributesGtk4 {
    pub(crate) client_side_frame: bool,
}

impl WindowAttributesGtk4 {
    /// Gives an undecorated window the frame GTK draws for windows with their own title bar:
    /// the desktop's shadow, rounded corners and resize edges, with no title bar of GTK's. On
    /// X11. Sizes and positions stay the contents', without the shadow. GTK picks a window's
    /// frame once, so a window with one stays framed whatever its decorations
    pub fn with_client_side_frame(mut self, client_side_frame: bool) -> Self {
        self.client_side_frame = client_side_frame;
        self
    }
}

impl PlatformWindowAttributes for WindowAttributesGtk4 {
    fn box_clone(&self) -> Box<dyn PlatformWindowAttributes> {
        Box::new(self.clone())
    }
}
