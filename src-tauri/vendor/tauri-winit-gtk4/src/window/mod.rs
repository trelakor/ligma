use std::cell::RefCell;
use std::fmt;
use std::ops::Deref;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use dpi::{LogicalSize, PhysicalInsets, PhysicalPosition, PhysicalSize, Position, Size};
use gtk4::gdk::prelude::{DeviceExt, DisplayExt, SeatExt, SurfaceExt, ToplevelExt};
use gtk4::prelude::*;
use winit_core::cursor::{Cursor, CursorIcon};
use winit_core::error::{NotSupportedError, RequestError};
use winit_core::event::WindowEvent;
use winit_core::event_loop::DragIcon;
use winit_core::icon::Icon;
use winit_core::keyboard::{ModifiersState, PhysicalKey};
use winit_core::monitor::{Fullscreen, MonitorHandle};
use winit_core::window::{
    CursorGrabMode, ImeCapabilities, ImeRequest, ImeRequestError, ResizeDirection, Theme,
    UserAttentionType, Window as CoreWindow, WindowAttributes, WindowButtons, WindowId,
    WindowLevel, WindowType,
};

use crate::cursor::{GtkCustomCursor, invisible_cursor};
use crate::event_loop::{ActiveEventLoop, OwnedDisplayHandle, SharedState};
use crate::icon::PlatformIconExt;
use crate::sink::CommandSink;

mod keyboards;
mod pointers;
mod touches;

const TRANSPARENT_WINDOW_CSS_CLASS: &str = "winit-transparent-window";
const POPUP_CSS_CLASS: &str = "winit-popup";
/// A popup without the frame GTK's theme gives popovers: its border, rounded corners and shadow
const FLAT_POPUP_CSS_CLASS: &str = "winit-flat-popup";
// GTK draws a popover's background, frame and shadow on its `contents` node, around a padding
// that's left out here, the window's content going to its edges as a toplevel's does
const WINDOW_CSS: &str = r#"
.winit-transparent-window {
    background-color: transparent;
}
popover.winit-popup > contents {
    padding: 0;
}
popover.winit-popup.winit-transparent-window > contents {
    background: none;
}
popover.winit-popup.winit-flat-popup > contents {
    border: none;
    border-radius: 0;
    box-shadow: none;
}
"#;

/// What a window is to GTK: a toplevel, or a popup of another window. They're GDK's two kinds
/// of surface, an `xdg_toplevel` and an `xdg_popup` on Wayland
#[derive(Clone, Debug)]
pub(crate) enum Shell {
    Toplevel(gtk4::ApplicationWindow),
    Popup(gtk4::Popover),
}

impl Shell {
    pub(crate) fn widget(&self) -> &gtk4::Widget {
        match self {
            Shell::Toplevel(window) => window.upcast_ref(),
            Shell::Popup(popover) => popover.upcast_ref(),
        }
    }

    pub(crate) fn toplevel(&self) -> Option<&gtk4::ApplicationWindow> {
        match self {
            Shell::Toplevel(window) => Some(window),
            Shell::Popup(_) => None,
        }
    }

    pub(crate) fn popup(&self) -> Option<&gtk4::Popover> {
        match self {
            Shell::Toplevel(_) => None,
            Shell::Popup(popover) => Some(popover),
        }
    }

    fn surface(&self) -> Option<gtk4::gdk::Surface> {
        surface_of(self.widget())
    }

    fn child(&self) -> Option<gtk4::Widget> {
        match self {
            Shell::Toplevel(window) => window.child(),
            Shell::Popup(popover) => popover.child(),
        }
    }

    /// The widget this window's popups are children of, which they're placed in: its content,
    /// which GTK lays out, presenting the popups as it does
    fn popup_parent(&self) -> gtk4::Widget {
        self.child().unwrap_or_else(|| self.widget().clone())
    }

    /// Closes the window for good
    pub(crate) fn destroy(&self) {
        match self {
            Shell::Toplevel(window) => window.destroy(),
            Shell::Popup(popover) => {
                popover.set_visible(false);
                if popover.parent().is_some() {
                    popover.unparent();
                }
                // What `destroy` does to a toplevel: a widget is otherwise only destroyed with
                // its last reference.
                // SAFETY: the window is closed, and nothing uses its popover from here on
                unsafe { popover.run_dispose() };
            },
        }
    }
}

/// The surface `widget` is the root of, once it's realized
fn surface_of(widget: &gtk4::Widget) -> Option<gtk4::gdk::Surface> {
    widget.dynamic_cast_ref::<gtk4::Native>().and_then(|native| native.surface())
}

/// GTK4-backed winit window.
///
/// The window owns a [`gtk4::ApplicationWindow`], or a [`gtk4::Popover`] when it was built
/// with a parent window of this event loop, and translates GTK/GDK events into winit window
/// events. Access to the underlying GTK object is available through
/// [`WindowExtGtk4`](crate::WindowExtGtk4); callers must follow GTK's thread and main-context
/// rules when using it.
///
/// A window with a parent is a popup of it, which the desktop places: where its position
/// says, counted from the top left of its parent's content, moved only to stay on screen. It
/// follows its parent, stays above it, and never shows in a taskbar. Built active, it takes
/// the keyboard while shown, and GTK hides it at a click outside it or when its parent loses
/// the keyboard, which is reported as its losing focus. Otherwise it leaves the keyboard
/// where it is
///
/// Raw window handles are captured after GTK realizes the window surface. The
/// handle reflects the active GDK backend, currently Wayland or X11, and can be
/// unavailable if GTK has not provided a surface.
#[derive(Debug)]
pub struct Window(Arc<UnownedWindow>);

impl Deref for Window {
    type Target = UnownedWindow;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

pub struct UnownedWindow {
    window_id: WindowId,

    pub(crate) shell: Shell,
    /// The widget a popup is a child of, and what takes it out of there when that widget goes
    popup_parent: Mutex<Option<(gtk4::glib::WeakRef<gtk4::Widget>, gtk4::glib::SignalHandlerId)>>,
    /// The frame clock redraws are timed by, a popup's being its parent's
    redraw_clock: Mutex<Option<(gtk4::gdk::FrameClock, gtk4::glib::SignalHandlerId)>>,
    xwindow: Mutex<Option<crate::x11::GtkXWindow>>,
    wayland: Mutex<Option<crate::wayland::GtkWaylandWindow>>,
    pointer_device: Mutex<Option<gtk4::gdk::Device>>,
    pointer_button_press: Mutex<Option<PointerButtonPressState>>,
    /// Where the window was asked to be while hidden, on X11: GTK places a toplevel
    /// where it last put it when it presents it, so it's placed there again once shown
    pending_position: Mutex<Option<PhysicalPosition<i32>>>,

    display_handle: OwnedDisplayHandle,
    window_handle: Mutex<Option<rwh_06::RawWindowHandle>>,

    context: gtk4::glib::MainContext,
    commands: Arc<Mutex<CommandSink>>,
    pub(crate) requests: Arc<WindowRequests>,
    state: Arc<Mutex<WindowState>>,
}

#[derive(Clone, Debug)]
pub(crate) struct PointerButtonPress {
    button: i32,
    x: f64,
    y: f64,
    timestamp: u32,
}

#[derive(Clone, Debug)]
struct PointerButtonPressState {
    button_press: PointerButtonPress,
    button_event: gtk4::gdk::Event,
}

#[derive(Clone, Copy, Debug)]
struct InitialSurfaceAttributes {
    position: Option<PhysicalPosition<i32>>,
    parent_window: Option<rwh_06::RawWindowHandle>,
}

#[derive(Debug)]
pub(crate) struct WindowState {
    surface_size: LogicalSize<u32>,
    last_layout: Option<PhysicalSize<u32>>,
    last_position: Option<PhysicalPosition<i32>>,
    inner_position_rel_parent: Option<PhysicalPosition<i32>>,
    frame_extents: Option<crate::x11::FrameExtentsHeuristic>,
    scale_factor: f64,
    visible: bool,
    resizable: bool,
    minimized: bool,
    /// Whether the window can't be seen, being unmapped or minimized, as last
    /// reported through `WindowEvent::Occluded`
    occluded: bool,
    maximized: bool,
    fullscreen: Option<Fullscreen>,
    decorated: bool,
    undecorated_shadow: bool,
    enabled_buttons: WindowButtons,
    has_focus: bool,
    modifiers: ModifiersState,
    held_key_press: Option<PhysicalKey>,
    theme: Option<Theme>,
    /// The theme asked for, none when following the desktop's
    preferred_theme: Option<Theme>,
    title: String,
    window_level: WindowLevel,
    cursor: Cursor,
    cursor_visible: bool,
    cursor_grab_mode: CursorGrabMode,
    /// Whether the pointer goes through the window to what's under it
    cursor_passes: bool,
    frame_clock_state: FrameClockState,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FrameClockState {
    #[default]
    None,
    Requested,
    Received,
}

/// Requests from the window to the event loop.
#[derive(Debug)]
pub(crate) struct WindowRequests {
    /// Close requested.
    close_requested: AtomicBool,

    /// Redraw requested.
    redraw_requested: AtomicBool,
}

impl WindowRequests {
    pub fn take_close_requested(&self) -> bool {
        self.close_requested.swap(false, Ordering::Relaxed)
    }

    fn take_redraw_requested(&self) -> bool {
        self.redraw_requested.swap(false, Ordering::Relaxed)
    }
}

impl fmt::Debug for UnownedWindow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnownedWindow").field("window_id", &self.window_id).finish()
    }
}

unsafe impl Send for UnownedWindow {}
unsafe impl Sync for UnownedWindow {}

impl Window {
    pub(crate) fn new(
        event_loop: &ActiveEventLoop,
        attributes: WindowAttributes,
    ) -> Result<Self, RequestError> {
        Ok(Self(UnownedWindow::new(event_loop, attributes)?))
    }

    pub(crate) fn gtk_window(&self) -> Option<gtk4::ApplicationWindow> {
        self.shell.toplevel().cloned()
    }

    pub(crate) fn gtk_popover(&self) -> Option<gtk4::Popover> {
        self.shell.popup().cloned()
    }
}

impl UnownedWindow {
    fn new(
        event_loop: &ActiveEventLoop,
        mut attributes: WindowAttributes,
    ) -> Result<Arc<Self>, RequestError> {
        let gtk4_attributes = attributes
            .platform
            .take()
            .and_then(|attrs| attrs.cast::<crate::WindowAttributesGtk4>().ok())
            .unwrap_or_default();

        if attributes.window_type == WindowType::Popup {
            return Err(NotSupportedError::new("popup windows are not supported by GTK4").into());
        }

        // Clone the app out of `SharedState` before `present()`, which can
        // synchronously realize the widget and re-enter callbacks that mutate it.
        let app = event_loop.shared.borrow().app.clone();

        // A parent that's a window of this event loop has this one as its popup. Any other is
        // an X11 window this one is put into
        let parent = attributes
            .parent_window()
            .copied()
            .and_then(|handle| event_loop.window_with_handle(handle));

        let scale_factor = match &parent {
            Some(parent) => parent.scale_factor(),
            None => guessed_monitor().map(|monitor| monitor.scale()).unwrap_or(1.0),
        };

        let surface_size = attributes
            .surface_size
            .map(|size| size.to_logical::<u32>(scale_factor))
            .unwrap_or_else(|| LogicalSize::new(800, 600));

        let position =
            attributes.position.map(|position| position.to_physical::<i32>(scale_factor));

        let surface_attributes = InitialSurfaceAttributes {
            position,
            parent_window: attributes.parent_window().copied().filter(|_| parent.is_none()),
        };

        let fullscreen = effective_fullscreen(attributes.fullscreen);
        let fullscreened = fullscreen.is_some();
        let maximized = attributes.maximized && !fullscreened;
        let decorated = attributes.decorations;
        let undecorated_shadow = gtk4_attributes.undecorated_shadow;
        let enabled_buttons = attributes.enabled_buttons;
        let cursor = attributes.cursor.clone();

        let initial_cursor = gdk_cursor_from_cursor(&cursor);
        let shell = if parent.is_some() {
            let popover = gtk4::Popover::new();
            popover.add_css_class(POPUP_CSS_CLASS);
            popover.set_has_arrow(false);
            // Its top left where its position says
            popover.set_position(gtk4::PositionType::Bottom);
            popover.set_halign(gtk4::Align::Start);
            // With the keyboard comes GTK's hiding it at a click outside it
            popover.set_autohide(attributes.active);
            if let Some(cursor) = initial_cursor.as_ref() {
                popover.set_cursor(Some(cursor));
            }
            Shell::Popup(popover)
        } else {
            let mut builder = gtk4::ApplicationWindow::builder()
                .application(&app)
                .title(attributes.title.as_str())
                .default_width(surface_size.width as i32)
                .default_height(surface_size.height as i32)
                .resizable(attributes.resizable)
                // GTK only exposes the close button through the native toplevel API.
                // Minimize/maximize hints require taking over the titlebar, so winit-gtk4 leaves
                // them to the compositor/window manager.
                .deletable(enabled_buttons.contains(WindowButtons::CLOSE))
                .maximized(maximized)
                .fullscreened(fullscreened);

            // GTK4/GDK exposes minimum toplevel size, but no maximum-size constraint.
            if let Some(min_surface_size) = attributes.min_surface_size {
                let (width, height): (i32, i32) =
                    min_surface_size.to_logical::<i32>(scale_factor).into();
                builder = builder.width_request(width).height_request(height);
            }

            if let Some(cursor) = initial_cursor.as_ref() {
                builder = builder.cursor(cursor);
            }

            Shell::Toplevel(builder.build())
        };
        apply_frame(&shell, decorated, undecorated_shadow);
        let window_id = WindowId::from_raw(shell.widget().as_ptr() as usize);

        let title = attributes.title;
        let visible = attributes.visible;
        let resizable = attributes.resizable;
        let window_level = attributes.window_level;
        let window_icon = attributes.window_icon;

        let preferred_theme = attributes.preferred_theme;
        let settings = shell.widget().settings();
        apply_theme(&settings, preferred_theme);
        let theme = Some(theme_from_settings(&settings));

        let state = WindowState {
            surface_size,
            last_layout: None,
            last_position: None,
            inner_position_rel_parent: None,
            frame_extents: None,
            scale_factor,
            visible,
            resizable,
            minimized: false,
            occluded: true,
            maximized,
            fullscreen: fullscreen.clone(),
            decorated,
            undecorated_shadow,
            enabled_buttons,
            has_focus: false,
            modifiers: ModifiersState::default(),
            held_key_press: None,
            theme,
            preferred_theme,
            title,
            window_level,
            cursor,
            cursor_visible: true,
            cursor_grab_mode: CursorGrabMode::None,
            cursor_passes: false,
            frame_clock_state: FrameClockState::None,
        };
        let state = Arc::new(Mutex::new(state));

        install_css(shell.widget());

        let commands = event_loop.shared.borrow().commands.clone();
        let requests = Arc::new(WindowRequests {
            close_requested: AtomicBool::new(false),
            redraw_requested: AtomicBool::new(false),
        });
        let window = Arc::new(Self {
            window_id,
            context: event_loop.context.clone(),
            commands,
            requests,
            shell,
            popup_parent: Mutex::new(None),
            redraw_clock: Mutex::new(None),
            display_handle: event_loop.display_handle,
            window_handle: Mutex::new(None),
            xwindow: Mutex::new(None),
            wayland: Mutex::new(None),
            pointer_device: Mutex::new(None),
            pointer_button_press: Mutex::new(None),
            pending_position: Mutex::new(surface_attributes.position),
            state,
        });

        event_loop.shared.borrow_mut().windows.insert(window.id(), Arc::downgrade(&window));

        Self::connect_events(
            event_loop,
            &window.shell,
            window.id(),
            Arc::downgrade(&window),
            surface_attributes,
        );

        if let Some(position) = position {
            window.set_popup_position(position.to_logical(scale_factor));
        }
        // A popup's surface is made in its parent's
        if let Some(parent) = &parent {
            window.set_popup_parent(&parent.shell.popup_parent());
        } else {
            // Realize before `present()` so that X11-only initial state, such as
            // position and window level, can be applied before the window is shown.
            WidgetExt::realize(window.shell.widget());
        }

        window.set_window_icon(window_icon.as_ref());
        window.set_transparent(attributes.transparent);
        if fullscreen.is_some() {
            window.set_fullscreen(fullscreen.as_ref());
        }

        if visible {
            window.set_shown(true);
        }

        Ok(window)
    }

    pub(crate) fn id(&self) -> WindowId {
        self.window_id
    }

    pub(crate) fn scale_factor(&self) -> f64 {
        self.state.lock().unwrap().scale_factor
    }

    pub(crate) fn take_redraw_requested(&self) -> bool {
        if !self.requests.redraw_requested.load(Ordering::Relaxed) {
            return false;
        }

        if self.shell.widget().frame_clock().is_none() {
            return self.requests.take_redraw_requested();
        }

        let mut state = self.state.lock().unwrap();
        if state.frame_clock_state != FrameClockState::Received {
            return false;
        }

        state.frame_clock_state = FrameClockState::None;
        drop(state);

        self.requests.take_redraw_requested()
    }

    pub(crate) fn raw_handle(&self) -> Option<rwh_06::RawWindowHandle> {
        *self.window_handle.lock().unwrap()
    }

    pub(crate) fn xwindow(&self) -> std::sync::MutexGuard<'_, Option<crate::x11::GtkXWindow>> {
        self.xwindow.lock().unwrap()
    }

    fn is_wayland_backend(&self) -> bool {
        matches!(self.display_handle, OwnedDisplayHandle::Wayland { .. })
    }

    fn connect_events(
        event_loop: &ActiveEventLoop,
        shell: &Shell,
        window_id: WindowId,
        window: Weak<UnownedWindow>,
        surface_attributes: InitialSurfaceAttributes,
    ) {
        let widget = shell.widget();
        match shell {
            Shell::Toplevel(gtk_window) => {
                Self::connect_close_request(event_loop, gtk_window, window.clone());
                Self::connect_focus(event_loop, gtk_window, window.clone());
                Self::connect_maximized(gtk_window, window.clone());
                Self::connect_fullscreen(gtk_window, window.clone());
                Self::connect_decorated(gtk_window, window.clone());
            },
            Shell::Popup(popover) => Self::connect_popup_focus(event_loop, popover, window.clone()),
        }
        Self::connect_destroy(event_loop, widget, window_id);
        Self::connect_surface_events(event_loop, widget, window.clone(), surface_attributes);
        Self::connect_theme(event_loop, widget, window.clone());
        crate::dnd::connect_ingoing_drag(event_loop, widget, window.clone());
        keyboards::connect(event_loop, widget, window.clone());
        pointers::connect(event_loop, widget, window.clone());
        touches::connect(event_loop, widget, window);
    }

    fn connect_redraw(&self, window: Weak<UnownedWindow>) {
        let Some(frame_clock) = self.shell.widget().frame_clock() else {
            return;
        };

        let handler = frame_clock.connect_update(move |_| {
            let Some(window) = window.upgrade() else {
                return;
            };

            if window.requests.redraw_requested.load(Ordering::Relaxed) {
                window.state.lock().unwrap().frame_clock_state = FrameClockState::Received;
            }
        });
        *self.redraw_clock.lock().unwrap() = Some((frame_clock, handler));
    }

    fn disconnect_redraw(&self) {
        if let Some((frame_clock, handler)) = self.redraw_clock.lock().unwrap().take() {
            frame_clock.disconnect(handler);
        }
    }

    fn connect_close_request(
        event_loop: &ActiveEventLoop,
        gtk_window: &gtk4::ApplicationWindow,
        window: Weak<UnownedWindow>,
    ) {
        let context = event_loop.context.clone();
        gtk_window.connect_close_request(move |_| {
            let Some(window) = window.upgrade() else {
                return gtk4::glib::Propagation::Proceed;
            };

            window.requests.close_requested.store(true, Ordering::Relaxed);
            context.wakeup();

            gtk4::glib::Propagation::Stop
        });
    }

    fn connect_destroy(event_loop: &ActiveEventLoop, widget: &gtk4::Widget, window_id: WindowId) {
        let shared = event_loop.shared.clone();
        widget.connect_destroy(move |_| {
            let mut shared = shared.borrow_mut();
            shared.windows.remove(&window_id);
            shared.events_sink.push_window_event(WindowEvent::Destroyed, window_id);
        });
    }

    fn connect_focus(
        event_loop: &ActiveEventLoop,
        gtk_window: &gtk4::ApplicationWindow,
        window: Weak<UnownedWindow>,
    ) {
        let shared = event_loop.shared.clone();

        gtk_window.connect_is_active_notify(move |gtk_window| {
            if let Some(window) = window.upgrade() {
                window.set_focused(&shared, gtk_window.is_active());
            }
        });
    }

    /// A popup that takes the keyboard has it for as long as it's shown: GTK hides it when
    /// the keyboard goes anywhere else
    fn connect_popup_focus(
        event_loop: &ActiveEventLoop,
        popover: &gtk4::Popover,
        window: Weak<UnownedWindow>,
    ) {
        let shared = event_loop.shared.clone();
        let window_on_map = window.clone();
        popover.connect_map(move |popover| {
            if let Some(window) = window_on_map.upgrade().filter(|_| popover.is_autohide()) {
                window.set_focused(&shared, true);
            }
        });

        let shared = event_loop.shared.clone();
        popover.connect_unmap(move |_| {
            if let Some(window) = window.upgrade() {
                window.set_focused(&shared, false);
            }
        });
    }

    fn set_focused(&self, shared: &Rc<RefCell<SharedState>>, focused: bool) {
        let modifiers = if focused {
            let modifiers = self
                .shell
                .widget()
                .display()
                .default_seat()
                .and_then(|seat| seat.keyboard())
                .map(|keyboard| keyboard.modifier_state())
                .unwrap_or_else(gtk4::gdk::ModifierType::empty);

            keyboards::gdk_mods_to_winit_mods(modifiers)
        } else {
            ModifiersState::empty()
        };

        let window_id = self.id();

        {
            let mut state = self.state.lock().unwrap();
            if state.has_focus == focused {
                return;
            }

            state.has_focus = focused;
            state.modifiers = modifiers;
            if !focused {
                state.held_key_press = None;
            }
        }

        let mut shared = shared.borrow_mut();
        let event_sink = &mut shared.events_sink;
        if focused {
            let focus_event = WindowEvent::Focused(true);
            let mods_event = WindowEvent::ModifiersChanged(modifiers.into());
            event_sink.push_window_event(focus_event, window_id);
            event_sink.push_window_event(mods_event, window_id);
        } else {
            let mods_event = WindowEvent::ModifiersChanged(ModifiersState::empty().into());
            let focus_event = WindowEvent::Focused(false);
            event_sink.push_window_event(mods_event, window_id);
            event_sink.push_window_event(focus_event, window_id);
        }
    }

    fn connect_maximized(gtk_window: &gtk4::ApplicationWindow, window: Weak<UnownedWindow>) {
        gtk_window.connect_maximized_notify(move |gtk_window| {
            let Some(window) = window.upgrade() else {
                return;
            };

            window.state.lock().unwrap().maximized = gtk_window.is_maximized();
        });
    }

    fn connect_fullscreen(gtk_window: &gtk4::ApplicationWindow, window: Weak<UnownedWindow>) {
        gtk_window.connect_fullscreened_notify(move |gtk_window| {
            let Some(window) = window.upgrade() else {
                return;
            };

            let mut state = window.state.lock().unwrap();
            if gtk_window.is_fullscreen() {
                // GTK reports fullscreen as a boolean, so preserve any monitor-specific
                // state cached from a winit request.
                if state.fullscreen.is_none() {
                    state.fullscreen = Some(Fullscreen::Borderless(None));
                }
            } else {
                state.fullscreen = None;
            }
        });
    }

    fn connect_decorated(gtk_window: &gtk4::ApplicationWindow, window: Weak<UnownedWindow>) {
        gtk_window.connect_decorated_notify(move |gtk_window| {
            let Some(window) = window.upgrade() else {
                return;
            };

            // A frame without a title bar is no decoration
            window.state.lock().unwrap().decorated =
                gtk_window.is_decorated() && gtk_window.titlebar().is_none();
        });
    }

    fn connect_surface_events(
        event_loop: &ActiveEventLoop,
        widget: &gtk4::Widget,
        window: Weak<UnownedWindow>,
        surface_attributes: InitialSurfaceAttributes,
    ) {
        let window_on_map = window.clone();
        let window_on_unrealize = window.clone();

        let shared = event_loop.shared.clone();
        let xconn = event_loop.xconn.clone();
        // Each time for a popup, which has a new surface in every parent it's given
        widget.connect_realize(move |widget| {
            let Some(surface) = surface_of(widget) else {
                return;
            };
            let popup = widget.is::<gtk4::Popover>();

            Self::connect_scale_factor(&shared, &surface, window.clone());
            Self::connect_surface_layout(&shared, &surface, window.clone());
            if !popup {
                Self::connect_moved(&shared, &surface, window.clone());
            }
            Self::connect_surface_state(&shared, &surface, window.clone());

            let weak = window.clone();
            let Some(window) = window.upgrade() else {
                return;
            };
            window.connect_redraw(weak);

            // Store backend window handles for later use. GDK places a popup, and stacks it, so
            // its X11 window is left to it
            let xconn = xconn.clone().filter(|_| !popup);
            let xwindow = xconn.and_then(|x| crate::x11::GtkXWindow::from_surface(&surface, x));
            let wayland = crate::wayland::GtkWaylandWindow::from_surface(&surface);
            *window.window_handle.lock().unwrap() = raw_window_handle(&surface);

            if let Some(xwindow) = &xwindow {
                let parent = surface_attributes.parent_window.and_then(crate::x11::parent_window);
                if let Some(parent) = parent {
                    xwindow.set_parent(parent, surface_attributes.position.unwrap_or_default());
                }

                if let Some(position) = surface_attributes.position {
                    xwindow.set_position(position);
                }
            }

            *window.xwindow.lock().unwrap() = xwindow;
            *window.wayland.lock().unwrap() = wayland;
        });

        widget.connect_unrealize(move |_| {
            let Some(window) = window_on_unrealize.upgrade() else {
                return;
            };

            window.disconnect_redraw();
            window.window_handle.lock().unwrap().take();
            window.xwindow.lock().unwrap().take();
            window.wayland.lock().unwrap().take();
        });

        widget.connect_map(move |_| {
            let Some(window) = window_on_map.upgrade() else {
                return;
            };

            let window_level = window.state.lock().unwrap().window_level;
            if let Some(xwindow) = window.xwindow.lock().unwrap().as_ref() {
                xwindow.set_window_level(window_level);
            }
            // Shown where it was asked to be, or placed from now on by the user
            window.pending_position.lock().unwrap().take();
        });
    }

    fn connect_scale_factor(
        shared: &Rc<RefCell<SharedState>>,
        surface: &gtk4::gdk::Surface,
        window: Weak<UnownedWindow>,
    ) {
        let Some(winit_window) = window.upgrade() else {
            return;
        };

        let scale_factor = surface.scale();
        let surface_size = {
            let mut state = winit_window.state.lock().unwrap();
            let logical_size = state.surface_size;

            // Window creation only has a guessed monitor scale. Once the GDK surface exists,
            // seed the state from the actual surface scale before listening for later changes.
            state.scale_factor = scale_factor;

            logical_size.to_physical(scale_factor)
        };

        // Push initial scale factor event
        {
            let mut shared = shared.borrow_mut();
            shared.events_sink.push_scale_factor_changed(
                scale_factor,
                surface_size,
                winit_window.id(),
            );
        }

        let shared = shared.clone();
        surface.connect_scale_notify(move |surface| {
            let Some(window) = window.upgrade() else {
                return;
            };

            let scale_factor = surface.scale();
            let surface_size = {
                let mut state = window.state.lock().unwrap();
                if state.scale_factor == scale_factor {
                    return;
                }

                let logical_size = state.surface_size;
                state.scale_factor = scale_factor;
                logical_size.to_physical(scale_factor)
            };

            let mut shared = shared.borrow_mut();
            shared.events_sink.push_scale_factor_changed(scale_factor, surface_size, window.id());
        });
    }

    fn connect_surface_state(
        shared: &Rc<RefCell<SharedState>>,
        surface: &gtk4::gdk::Surface,
        window: Weak<UnownedWindow>,
    ) {
        let toplevel = surface.clone().downcast::<gtk4::gdk::Toplevel>().ok();

        if let Some(window) = window.upgrade() {
            if let Some(toplevel) = &toplevel {
                let is_minimized = toplevel.state().contains(gtk4::gdk::ToplevelState::MINIMIZED);
                window.state.lock().unwrap().minimized = is_minimized;
            }
            Self::update_occluded(shared, surface, &window);
        }

        if let Some(toplevel) = toplevel {
            let window_on_state = window.clone();
            let shared_on_state = shared.clone();
            toplevel.connect_state_notify(move |toplevel| {
                let Some(window) = window_on_state.upgrade() else {
                    return;
                };

                let is_minimized = toplevel.state().contains(gtk4::gdk::ToplevelState::MINIMIZED);
                window.state.lock().unwrap().minimized = is_minimized;
                Self::update_occluded(&shared_on_state, toplevel.upcast_ref(), &window);
            });
        }

        // GDK marks the surface mapped once the server has mapped it, so what
        // draws into it from then on is seen
        let shared = shared.clone();
        surface.connect_mapped_notify(move |surface| {
            if let Some(window) = window.upgrade() {
                Self::update_occluded(&shared, surface, &window);
            }
        });
    }

    fn update_occluded(
        shared: &Rc<RefCell<SharedState>>,
        surface: &gtk4::gdk::Surface,
        window: &UnownedWindow,
    ) {
        let occluded = {
            let mut state = window.state.lock().unwrap();
            let occluded = !surface.is_mapped() || state.minimized;
            if state.occluded == occluded {
                return;
            }
            state.occluded = occluded;
            occluded
        };
        shared.borrow_mut().events_sink.push_window_event(WindowEvent::Occluded(occluded), window.id());
    }

    fn connect_surface_layout(
        shared: &Rc<RefCell<SharedState>>,
        surface: &gtk4::gdk::Surface,
        window: Weak<UnownedWindow>,
    ) {
        let shared = shared.clone();
        surface.connect_layout(move |_, _, _| {
            let Some(window) = window.upgrade() else {
                return;
            };

            // The window's size, which GTK just laid it out at. Its surface is larger by the
            // shadow when GTK draws the frame, which a popup's content is inside of
            let content = match &window.shell {
                Shell::Toplevel(gtk_window) => Some(gtk_window.clone().upcast::<gtk4::Widget>()),
                Shell::Popup(popover) => popover.child(),
            };
            let Some(content) = content else {
                return;
            };
            let width = content.width().max(0) as u32;
            let height = content.height().max(0) as u32;
            let logical_size = LogicalSize::new(width, height);
            // GTK gives a popover the input region of its frame as it lays it out
            window.apply_cursor_hittest();

            let surface_size = {
                let mut state = window.state.lock().unwrap();
                let surface_size = logical_size.to_physical(state.scale_factor);
                let resized = state
                    .last_layout
                    .map(|last_layout| last_layout != surface_size)
                    .unwrap_or(true);

                if resized {
                    state.surface_size = logical_size;
                    state.last_layout = Some(surface_size);
                    Some(surface_size)
                } else {
                    None
                }
            };

            if let Some(surface_size) = surface_size {
                let event = WindowEvent::SurfaceResized(surface_size);
                let mut shared = shared.borrow_mut();
                shared.events_sink.push_window_event(event, window.id());
            }
        });
    }

    fn connect_moved(
        shared: &Rc<RefCell<SharedState>>,
        surface: &gtk4::gdk::Surface,
        window: Weak<UnownedWindow>,
    ) {
        let Ok(surface) = surface.clone().downcast::<gdk4_x11::X11Surface>() else {
            return;
        };
        let Ok(display) = surface.display().downcast::<gdk4_x11::X11Display>() else {
            return;
        };

        let xwindow = surface.xid();
        let shared = shared.clone();

        unsafe {
            display.connect_xevent(move |_, xevent| {
                let Some(window) = window.upgrade() else {
                    return gtk4::glib::Propagation::Proceed;
                };

                let xevent = &*xevent;
                if xevent.get_type() != gdk4_x11::x11::xlib::ConfigureNotify {
                    return gtk4::glib::Propagation::Proceed;
                }

                let configure = xevent.configure;
                if configure.window != xwindow {
                    return gtk4::glib::Propagation::Proceed;
                }

                let configure_position = PhysicalPosition::new(configure.x, configure.y);
                // `XSendEvent` (synthetic `ConfigureNotify`) -> position relative to root.
                // `XConfigureNotify` (real `ConfigureNotify`) -> position relative to parent.
                let is_synthetic = configure.send_event != 0;
                if !is_synthetic {
                    window.update_frame_extents_if_changed(configure_position);
                    return gtk4::glib::Propagation::Proceed;
                }

                let position = window
                    .frame_extents()
                    .map(|frame_extents| {
                        let (x, y) = configure_position.into();
                        let (x, y) = frame_extents.inner_pos_to_outer(x, y);
                        PhysicalPosition::new(x, y)
                    })
                    .unwrap_or(configure_position);
                let moved = {
                    let mut state = window.state.lock().unwrap();
                    let moved = state.last_position != Some(position);
                    state.last_position = Some(position);
                    moved
                };

                if moved {
                    let mut shared = shared.borrow_mut();
                    let events_sink = &mut shared.events_sink;
                    events_sink.push_window_event(WindowEvent::Moved(position), window.id());
                }

                gtk4::glib::Propagation::Proceed
            });
        }
    }

    fn connect_theme(
        event_loop: &ActiveEventLoop,
        widget: &gtk4::Widget,
        window: Weak<UnownedWindow>,
    ) {
        let shared = event_loop.shared.clone();
        let settings = widget.settings();

        // The desktop's light or dark changed: followed unless the window has its own
        if settings.find_property(crate::COLOR_SCHEME).is_some() {
            let window = window.clone();
            settings.connect_notify_local(Some(crate::COLOR_SCHEME), move |settings, _| {
                if let Some(window) = window.upgrade() {
                    let preferred_theme = window.state.lock().unwrap().preferred_theme;
                    if preferred_theme.is_none() {
                        apply_theme(settings, None);
                    }
                }
            });
        }

        settings.connect_gtk_application_prefer_dark_theme_notify(move |settings| {
            let Some(window) = window.upgrade() else {
                return;
            };

            let theme = theme_from_settings(settings);
            let changed = {
                let mut state = window.state.lock().unwrap();
                let changed = state.theme != Some(theme);
                state.theme = Some(theme);
                changed
            };

            if changed {
                let mut shared = shared.borrow_mut();
                shared.events_sink.push_window_event(WindowEvent::ThemeChanged(theme), window.id());
            }
        });
    }

    fn set_window_icon(&self, icon: Option<&Icon>) {
        let Some(surface) = self.shell.surface() else {
            return;
        };
        let Ok(toplevel) = surface.downcast::<gtk4::gdk::Toplevel>() else {
            return;
        };

        if let Some(texture) = icon.and_then(|icon| icon.texture()) {
            toplevel.set_icon_list(&[texture]);
        } else {
            toplevel.set_icon_list(&[]);
        }
    }

    fn set_fullscreen(&self, fullscreen: Option<&Fullscreen>) {
        let Some(gtk_window) = self.shell.toplevel() else {
            return;
        };
        match fullscreen {
            Some(Fullscreen::Borderless(Some(monitor)) | Fullscreen::Exclusive(monitor, _)) => {
                if let Some(monitor) = crate::monitor::gdk_monitor(monitor) {
                    gtk_window.fullscreen_on_monitor(&monitor);
                } else {
                    gtk_window.fullscreen();
                }
            },
            Some(Fullscreen::Borderless(None)) => gtk_window.fullscreen(),
            Some(_) => gtk_window.fullscreen(),
            None => gtk_window.unfullscreen(),
        }
    }

    fn set_transparent(&self, transparent: bool) {
        let widget = self.shell.widget();
        if transparent {
            widget.add_css_class(TRANSPARENT_WINDOW_CSS_CLASS);
        } else {
            widget.remove_css_class(TRANSPARENT_WINDOW_CSS_CLASS);
        }
    }

    fn set_cursor(&self, cursor: Cursor) {
        if let Some(cursor) = gdk_cursor_from_cursor(&cursor) {
            self.shell.widget().set_cursor(Some(&cursor));
        }
    }

    /// Shows or hides the window. A popup comes up where its position says, in its parent
    fn set_shown(&self, shown: bool) {
        match &self.shell {
            Shell::Toplevel(gtk_window) if shown => gtk_window.present(),
            Shell::Toplevel(gtk_window) => gtk_window.set_visible(false),
            Shell::Popup(popover) if shown => popover.popup(),
            Shell::Popup(popover) => popover.popdown(),
        }
    }

    /// Makes a popup a child of `parent`, in whose surface its own is then made
    fn set_popup_parent(&self, parent: &gtk4::Widget) {
        let Shell::Popup(popover) = &self.shell else {
            return;
        };
        let mut current = self.popup_parent.lock().unwrap();
        if popover.parent().as_ref() == Some(parent) {
            return;
        }
        if let Some((old, handler)) = current.take() {
            if let Some(old) = old.upgrade() {
                old.disconnect(handler);
            }
        }
        // Hidden first: a shown popover would come up in its new parent by itself
        popover.set_visible(false);
        if popover.parent().is_some() {
            popover.unparent();
        }
        popover.set_parent(parent);
        // GTK asks that a widget is not left with a popover when it goes
        let weak = popover.downgrade();
        let handler = parent.connect_destroy(move |_| {
            if let Some(popover) = weak.upgrade() {
                popover.set_visible(false);
                if popover.parent().is_some() {
                    popover.unparent();
                }
            }
        });
        *current = Some((parent.downgrade(), handler));
        drop(current);
        if parent.is_realized() {
            WidgetExt::realize(popover);
        }
    }

    /// Places a popup with its top left `position` logical pixels into its parent
    fn set_popup_position(&self, position: dpi::LogicalPosition<i32>) {
        if let Shell::Popup(popover) = &self.shell {
            // GTK puts a popover under the rectangle it points to, from its left
            let rect = gtk4::gdk::Rectangle::new(position.x, position.y - 1, 1, 1);
            popover.set_pointing_to(Some(&rect));
        }
    }

    /// Sizes a popup, which is as large as its content asks to be
    fn set_popup_size(&self, size: LogicalSize<u32>) {
        if let Shell::Popup(popover) = &self.shell {
            self.state.lock().unwrap().surface_size = size;
            if let Some(child) = popover.child() {
                child.set_size_request(size.width as i32, size.height as i32);
            }
        }
    }

    pub(crate) fn set_child(&self, child: &gtk4::Widget) {
        match &self.shell {
            Shell::Toplevel(gtk_window) => gtk_window.set_child(Some(child)),
            Shell::Popup(popover) => {
                let size = self.state.lock().unwrap().surface_size;
                child.set_size_request(size.width as i32, size.height as i32);
                popover.set_child(Some(child));
            },
        }
    }

    /// The size the window is asked to be, in logical pixels
    pub(crate) fn set_logical_size(&self, width: i32, height: i32) {
        match &self.shell {
            Shell::Toplevel(gtk_window) => gtk_window.set_default_size(width, height),
            Shell::Popup(_) => {
                self.set_popup_size(LogicalSize::new(width.max(0) as u32, height.max(0) as u32))
            },
        }
    }

    fn set_cursor_grab(&self, mode: CursorGrabMode) -> Result<(), RequestError> {
        if let Some(xwindow) = self.xwindow.lock().unwrap().as_ref() {
            return xwindow.set_cursor_grab(mode);
        }

        let Some(surface) = self.shell.surface() else {
            return Err(NotSupportedError::new("GDK surface is not available").into());
        };

        let pointer_device = self.pointer_device.lock().unwrap().clone();
        let mut wayland = self.wayland.lock().unwrap();
        let Some(wayland) = wayland.as_mut() else {
            let e = NotSupportedError::new("cursor grabbing is not supported on this GDK backend");
            return Err(e.into());
        };

        wayland.set_cursor_grab(&surface, pointer_device.as_ref(), mode)
    }

    fn set_cursor_position(&self, position: Position) -> Result<(), RequestError> {
        let scale_factor = self.state.lock().unwrap().scale_factor;

        if let Some(xwindow) = self.xwindow.lock().unwrap().as_ref() {
            let position = position.to_physical::<i32>(scale_factor);
            return xwindow.set_cursor_position(position);
        }

        let mut wayland = self.wayland.lock().unwrap();
        let Some(wayland) = wayland.as_mut() else {
            let e =
                NotSupportedError::new("cursor positioning is not supported on this GDK backend");
            return Err(e.into());
        };

        let position = position.to_logical::<f64>(scale_factor);
        wayland.set_cursor_position(position)
    }

    fn set_cursor_hittest(&self, hittest: bool) {
        self.state.lock().unwrap().cursor_passes = !hittest;
        let Some(surface) = self.shell.surface() else {
            return;
        };

        if hittest {
            surface.set_input_region(None);
        } else {
            let region = gtk4::cairo::Region::create();
            surface.set_input_region(Some(&region));
        }
        surface.queue_render();
    }

    /// Lets the pointer through a window that was asked to, whose surface is new or whose
    /// input region GTK has set since
    fn apply_cursor_hittest(&self) {
        if !self.state.lock().unwrap().cursor_passes {
            return;
        }
        if let Some(surface) = self.shell.surface() {
            surface.set_input_region(Some(&gtk4::cairo::Region::create()));
        }
    }

    fn schedule_redraw(&self) {
        if let Some(frame_clock) = self.shell.widget().frame_clock() {
            self.state.lock().unwrap().frame_clock_state = FrameClockState::Requested;
            frame_clock.request_phase(gtk4::gdk::FrameClockPhase::UPDATE);
        }

        if let Some(surface) = self.shell.surface() {
            surface.queue_render();
        }
    }

    pub(crate) fn start_drag(
        &self,
        content: &impl IsA<gtk4::gdk::ContentProvider>,
        actions: gtk4::gdk::DragAction,
        icon: Option<DragIcon>,
    ) -> Result<gtk4::gdk::Drag, RequestError> {
        let Some(surface) = self.shell.surface() else {
            return Err(NotSupportedError::new("drag-and-drop requires a GDK surface").into());
        };

        let (device, press) = {
            let Some(device) = self.pointer_device.lock().unwrap().clone() else {
                let e = NotSupportedError::new("drag-and-drop requires a pointer device");
                return Err(e.into());
            };
            let Some(press) = self.pointer_button_press.lock().unwrap().clone() else {
                let e = NotSupportedError::new("drag-and-drop requires a pointer button press");
                return Err(e.into());
            };

            (device, press.button_press)
        };

        let drag = gtk4::gdk::Drag::begin(&surface, &device, content, actions, press.x, press.y)
            .ok_or(RequestError::Ignored)?;

        if let Some(icon) = icon {
            if let Some(texture) = icon.icon.texture() {
                gtk4::DragIcon::set_from_paintable(&drag, &texture, -icon.offset_x, -icon.offset_y);
            }
        }

        Ok(drag)
    }

    fn drag_window(&self) -> Result<(), RequestError> {
        let surface = self.shell.surface();
        let toplevel = surface.and_then(|surface| surface.downcast::<gtk4::gdk::Toplevel>().ok());
        let Some(toplevel) = toplevel else {
            let e = NotSupportedError::new("window dragging is not supported on this GDK surface");
            return Err(e.into());
        };

        let (device, press) = {
            let Some(device) = self.pointer_device.lock().unwrap().clone() else {
                let e = NotSupportedError::new("window dragging requires a pointer device");
                return Err(e.into());
            };
            let Some(press) = self.pointer_button_press.lock().unwrap().clone() else {
                let e = NotSupportedError::new("window dragging requires a pointer button press");
                return Err(e.into());
            };

            (device, press.button_press)
        };

        toplevel.begin_move(&device, press.button, press.x, press.y, press.timestamp);
        Ok(())
    }

    fn drag_resize_window(&self, direction: ResizeDirection) -> Result<(), RequestError> {
        let surface = self.shell.surface();
        let toplevel = surface.and_then(|surface| surface.downcast::<gtk4::gdk::Toplevel>().ok());
        let Some(toplevel) = toplevel else {
            let e = "window resize dragging is not supported on this GDK surface";
            return Err(NotSupportedError::new(e).into());
        };

        let (device, press) = {
            let Some(device) = self.pointer_device.lock().unwrap().clone() else {
                let e = "window resize dragging requires a pointer device";
                return Err(NotSupportedError::new(e).into());
            };
            let Some(press) = self.pointer_button_press.lock().unwrap().clone() else {
                let e = "window resize dragging requires a pointer button press";
                return Err(NotSupportedError::new(e).into());
            };

            (device, press.button_press)
        };

        let edge = resize_direction_to_gdk_edge(direction);

        toplevel.begin_resize(edge, Some(&device), press.button, press.x, press.y, press.timestamp);
        Ok(())
    }

    fn show_window_menu(&self) -> Result<(), RequestError> {
        let surface = self.shell.surface();
        let toplevel = surface.and_then(|surface| surface.downcast::<gtk4::gdk::Toplevel>().ok());
        let Some(toplevel) = toplevel else {
            let e = NotSupportedError::new("window menu is not supported on this GDK surface");
            return Err(e.into());
        };

        let Some(press) = self.pointer_button_press.lock().unwrap().clone() else {
            let e = NotSupportedError::new("window menu requires a pointer button event");
            return Err(e.into());
        };

        let _ = toplevel.show_window_menu(press.button_event);
        Ok(())
    }

    fn inner_position(&self) -> Option<PhysicalPosition<i32>> {
        self.xwindow().as_ref().and_then(|xwindow| xwindow.inner_position())
    }

    fn outer_position(&self) -> Option<PhysicalPosition<i32>> {
        let inner_position = self.inner_position()?;
        let frame_extents = self.frame_extents()?;
        Some(frame_extents.inner_pos_to_outer(inner_position.x, inner_position.y).into())
    }

    fn update_cached_frame_extents(&self) -> Option<crate::x11::FrameExtentsHeuristic> {
        let frame_extents = self.xwindow().as_ref().map(|xwindow| xwindow.frame_extents())?;
        self.state.lock().unwrap().frame_extents = Some(frame_extents.clone());
        Some(frame_extents)
    }

    fn invalidate_cached_frame_extents(&self) {
        self.state.lock().unwrap().frame_extents = None;
    }

    fn update_frame_extents_if_changed(&self, inner_position_rel_parent: PhysicalPosition<i32>) {
        let changed = {
            let mut state = self.state.lock().unwrap();
            let changed = state
                .inner_position_rel_parent
                .map(|last| last != inner_position_rel_parent)
                .unwrap_or(true);
            state.inner_position_rel_parent = Some(inner_position_rel_parent);
            changed
        };

        if changed {
            self.invalidate_cached_frame_extents();
        }
    }

    fn frame_extents(&self) -> Option<crate::x11::FrameExtentsHeuristic> {
        if let Some(frame_extents) = self.state.lock().unwrap().frame_extents.clone() {
            Some(frame_extents)
        } else {
            self.update_cached_frame_extents()
        }
    }
}

impl Window {
    fn queue_command(&self, command: WindowCommand) {
        self.commands.lock().unwrap().push_window_command(self.window_id, command);
        self.context.wakeup();
    }

    /// Makes this popup a popup of `parent` instead, in which it's placed from then on
    pub(crate) fn set_parent_window(&self, parent: &Window) {
        if self.shell.popup().is_some() {
            self.queue_command(WindowCommand::SetPopupParent(parent.shell.popup_parent()));
        }
    }

    pub(crate) fn set_undecorated_shadow(&self, shadow: bool) {
        let mut state = self.state.lock().unwrap();
        state.undecorated_shadow = shadow;
        let decorated = state.decorated;
        drop(state);
        self.queue_command(WindowCommand::SetFrame { decorated, shadow });
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.commands.lock().unwrap().push_close_window(self.shell.clone());
        self.context.wakeup();
    }
}

impl CoreWindow for Window {
    fn window_type(&self) -> WindowType {
        WindowType::Window
    }

    fn id(&self) -> WindowId {
        self.window_id
    }

    fn scale_factor(&self) -> f64 {
        self.state.lock().unwrap().scale_factor
    }

    fn request_redraw(&self) {
        // NOTE: try to not wake up the loop when the event was already scheduled and not yet
        // processed by the loop, because if at this point the value was `true` it could only
        // mean that the loop still haven't dispatched the value to the client and will do
        // eventually, resetting it to `false`.
        if self
            .requests
            .redraw_requested
            .compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            self.queue_command(WindowCommand::RequestRedraw);
        }
    }

    fn pre_present_notify(&self) {}

    fn reset_dead_keys(&self) {
        // GTK4 key input currently comes from GDK keyvals, not winit_common's xkb compose state.
        // There is no backend-neutral GTK/GDK API to reset GDK's dead-key compose state.
    }

    fn surface_position(&self) -> PhysicalPosition<i32> {
        self.frame_extents()
            .map(|frame_extents| frame_extents.surface_position())
            .unwrap_or((0, 0))
            .into()
    }

    fn outer_position(&self) -> Result<PhysicalPosition<i32>, RequestError> {
        if let Some(position) = self.0.outer_position() {
            return Ok(position);
        }

        // Where a popup was put in its parent, or a toplevel was last seen on X11

        if let Some(position) = self.state.lock().unwrap().last_position {
            return Ok(position);
        }

        Err(NotSupportedError::new(
            "window position information is not available on this GDK backend",
        )
        .into())
    }

    fn set_outer_position(&self, position: Position) {
        let scale_factor = self.state.lock().unwrap().scale_factor;
        self.queue_command(WindowCommand::SetOuterPosition { position, scale_factor });
    }

    fn surface_size(&self) -> PhysicalSize<u32> {
        let state = self.state.lock().unwrap();
        state.surface_size.to_physical(state.scale_factor)
    }

    fn request_surface_size(&self, size: Size) -> Option<PhysicalSize<u32>> {
        let scale_factor = self.state.lock().unwrap().scale_factor;
        self.queue_command(WindowCommand::SetSurfaceSize { size, scale_factor });
        None
    }

    fn outer_size(&self) -> PhysicalSize<u32> {
        let surface_size = self.surface_size();
        self.frame_extents()
            .map(|frame_extents| {
                frame_extents.surface_size_to_outer(surface_size.width, surface_size.height).into()
            })
            .unwrap_or(surface_size)
    }

    fn safe_area(&self) -> PhysicalInsets<u32> {
        PhysicalInsets::new(0, 0, 0, 0)
    }

    fn set_min_surface_size(&self, min_size: Option<Size>) {
        let scale_factor = self.state.lock().unwrap().scale_factor;
        self.queue_command(WindowCommand::SetMinSurfaceSize { min_size, scale_factor });
    }

    fn set_max_surface_size(&self, _max_size: Option<Size>) {
        // GTK4/GDK does not expose a native maximum toplevel size constraint.
    }

    fn surface_resize_increments(&self) -> Option<PhysicalSize<u32>> {
        None
    }

    fn set_surface_resize_increments(&self, _increments: Option<Size>) {
        // GTK4/GDK does not expose a native toplevel geometry-increment hint.
    }

    fn set_title(&self, title: &str) {
        let title = title.to_owned();
        self.state.lock().unwrap().title = title.clone();
        self.queue_command(WindowCommand::SetTitle(title));
    }

    fn set_transparent(&self, transparent: bool) {
        self.queue_command(WindowCommand::SetTransparent(transparent));
    }

    fn set_blur(&self, _blur: bool) {}

    fn set_visible(&self, visible: bool) {
        self.state.lock().unwrap().visible = visible;
        self.queue_command(WindowCommand::SetVisible(visible));
    }

    fn is_visible(&self) -> Option<bool> {
        Some(self.state.lock().unwrap().visible)
    }

    fn set_resizable(&self, resizable: bool) {
        self.state.lock().unwrap().resizable = resizable;
        self.queue_command(WindowCommand::SetResizable(resizable));
    }

    fn is_resizable(&self) -> bool {
        self.state.lock().unwrap().resizable
    }

    fn set_enabled_buttons(&self, buttons: WindowButtons) {
        self.state.lock().unwrap().enabled_buttons = buttons;
        self.queue_command(WindowCommand::SetEnabledButtons(buttons));
    }

    fn enabled_buttons(&self) -> WindowButtons {
        self.state.lock().unwrap().enabled_buttons
    }

    fn set_minimized(&self, minimized: bool) {
        self.queue_command(WindowCommand::SetMinimized(minimized));
    }

    fn is_minimized(&self) -> Option<bool> {
        Some(self.state.lock().unwrap().minimized)
    }

    fn set_maximized(&self, maximized: bool) {
        self.state.lock().unwrap().maximized = maximized;
        self.queue_command(WindowCommand::SetMaximized(maximized));
    }

    fn is_maximized(&self) -> bool {
        self.state.lock().unwrap().maximized
    }

    fn set_fullscreen(&self, fullscreen: Option<Fullscreen>) {
        let fullscreen = effective_fullscreen(fullscreen);
        self.state.lock().unwrap().fullscreen = fullscreen.clone();
        self.queue_command(WindowCommand::SetFullscreen(fullscreen));
    }

    fn fullscreen(&self) -> Option<Fullscreen> {
        self.state.lock().unwrap().fullscreen.clone()
    }

    fn set_decorations(&self, decorations: bool) {
        let mut state = self.state.lock().unwrap();
        state.decorated = decorations;
        let shadow = state.undecorated_shadow;
        drop(state);
        self.queue_command(WindowCommand::SetFrame { decorated: decorations, shadow });
    }

    fn is_decorated(&self) -> bool {
        self.state.lock().unwrap().decorated
    }

    fn set_window_level(&self, level: WindowLevel) {
        self.state.lock().unwrap().window_level = level;
        self.queue_command(WindowCommand::SetWindowLevel(level));
    }

    fn set_window_icon(&self, window_icon: Option<Icon>) {
        self.queue_command(WindowCommand::SetWindowIcon(window_icon));
    }

    fn request_ime_update(&self, _request: ImeRequest) -> Result<(), ImeRequestError> {
        // TODO: implement IME support.
        Err(ImeRequestError::NotSupported)
    }

    fn ime_capabilities(&self) -> Option<ImeCapabilities> {
        // TODO: report real IME capabilities
        None
    }

    fn focus_window(&self) {
        self.queue_command(WindowCommand::FocusWindow);
    }

    fn has_focus(&self) -> bool {
        self.state.lock().unwrap().has_focus
    }

    fn request_user_attention(&self, request_type: Option<UserAttentionType>) {
        self.queue_command(WindowCommand::RequestUserAttention(request_type));
    }

    fn set_theme(&self, theme: Option<Theme>) {
        let effective_theme = theme.unwrap_or_else(crate::system_theme);
        self.state.lock().unwrap().theme = Some(effective_theme);
        self.queue_command(WindowCommand::SetTheme(theme));
    }

    fn theme(&self) -> Option<Theme> {
        self.state.lock().unwrap().theme
    }

    fn set_content_protected(&self, _protected: bool) {
        // GTK4/GDK does not expose a toplevel API for compositor-level screen capture protection.
    }

    fn title(&self) -> String {
        self.state.lock().unwrap().title.clone()
    }

    fn set_cursor(&self, cursor: Cursor) {
        self.state.lock().unwrap().cursor = cursor.clone();
        self.queue_command(WindowCommand::SetCursor(cursor));
    }

    fn set_cursor_position(&self, position: Position) -> Result<(), RequestError> {
        if self.is_wayland_backend() {
            if self.state.lock().unwrap().cursor_grab_mode != CursorGrabMode::Locked {
                return Err(NotSupportedError::new(
                    "cursor positioning requires a locked pointer on Wayland",
                )
                .into());
            }
        }

        self.queue_command(WindowCommand::SetCursorPosition(position));
        Ok(())
    }

    fn set_cursor_grab(&self, mode: CursorGrabMode) -> Result<(), RequestError> {
        if mode != CursorGrabMode::None && self.state.lock().unwrap().cursor_grab_mode == mode {
            return Ok(());
        }

        self.state.lock().unwrap().cursor_grab_mode = mode;
        self.queue_command(WindowCommand::SetCursorGrab(mode));

        Ok(())
    }

    fn set_cursor_visible(&self, visible: bool) {
        self.state.lock().unwrap().cursor_visible = visible;
        self.queue_command(WindowCommand::SetCursorVisible(visible));
    }

    fn drag_window(&self) -> Result<(), RequestError> {
        if self.pointer_button_press.lock().unwrap().is_none() {
            let e = NotSupportedError::new("window dragging requires a pointer button press");
            return Err(e.into());
        }

        self.queue_command(WindowCommand::DragWindow);
        Ok(())
    }

    fn drag_resize_window(&self, direction: ResizeDirection) -> Result<(), RequestError> {
        if self.pointer_button_press.lock().unwrap().is_none() {
            let e = NotSupportedError::new("window resizing requires a pointer button press");
            return Err(e.into());
        }

        self.queue_command(WindowCommand::DragResizeWindow(direction));
        Ok(())
    }

    fn show_window_menu(&self, _position: Position) {
        self.queue_command(WindowCommand::ShowWindowMenu);
    }

    fn set_cursor_hittest(&self, hittest: bool) -> Result<(), RequestError> {
        if let Some(surface) = self.shell.surface()
            && !surface.display().supports_input_shapes()
        {
            return Err(NotSupportedError::new(
                "cursor hit testing is not supported on this GDK backend",
            )
            .into());
        }

        self.queue_command(WindowCommand::SetCursorHittest(hittest));

        Ok(())
    }

    fn current_monitor(&self) -> Option<MonitorHandle> {
        self.shell.surface().and_then(|surface| crate::monitor::current_monitor(&surface))
    }

    fn available_monitors(&self) -> Box<dyn Iterator<Item = MonitorHandle>> {
        crate::monitor::available_monitors()
    }

    fn primary_monitor(&self) -> Option<MonitorHandle> {
        crate::monitor::primary_monitor()
    }

    fn rwh_06_display_handle(&self) -> &dyn rwh_06::HasDisplayHandle {
        self
    }

    fn rwh_06_window_handle(&self) -> &dyn rwh_06::HasWindowHandle {
        self
    }
}

#[derive(Debug)]
pub(crate) enum WindowCommand {
    RequestRedraw,
    SetSurfaceSize { size: Size, scale_factor: f64 },
    SetMinSurfaceSize { min_size: Option<Size>, scale_factor: f64 },
    SetOuterPosition { position: Position, scale_factor: f64 },
    SetTheme(Option<Theme>),
    SetTitle(String),
    SetTransparent(bool),
    SetVisible(bool),
    SetResizable(bool),
    SetEnabledButtons(WindowButtons),
    SetMinimized(bool),
    SetMaximized(bool),
    SetFullscreen(Option<Fullscreen>),
    SetFrame { decorated: bool, shadow: bool },
    SetWindowLevel(WindowLevel),
    SetWindowIcon(Option<Icon>),
    SetCursor(Cursor),
    SetCursorPosition(Position),
    SetCursorGrab(CursorGrabMode),
    SetCursorVisible(bool),
    SetCursorHittest(bool),
    DragWindow,
    DragResizeWindow(ResizeDirection),
    ShowWindowMenu,
    FocusWindow,
    RequestUserAttention(Option<UserAttentionType>),
    /// The widget a popup becomes a child of
    SetPopupParent(gtk4::Widget),
}

impl WindowCommand {
    pub(crate) fn apply_to(self, window: &UnownedWindow) {
        match self {
            WindowCommand::RequestRedraw => window.schedule_redraw(),
            WindowCommand::SetSurfaceSize { size, scale_factor } => {
                let (width, height): (i32, i32) = size.to_logical::<i32>(scale_factor).into();
                let gtk_window = match &window.shell {
                    Shell::Toplevel(gtk_window) => gtk_window,
                    Shell::Popup(_) => return window.set_logical_size(width, height),
                };
                // On X11, using set_default_size causes the window position to shift downwards
                if let Some(xwindow) = window.xwindow.lock().unwrap().as_ref() {
                    // Except a window that can't be resized: GTK holds it to its
                    // default size, in its size hints, so the window manager would
                    // keep it there
                    if !gtk_window.is_resizable() {
                        gtk_window.set_default_size(width, height);
                    }
                    let surface_size = size.to_physical::<u32>(scale_factor);
                    xwindow.request_surface_size(surface_size);
                } else {
                    gtk_window.set_default_size(width, height);
                }
            },
            WindowCommand::SetMinSurfaceSize { min_size, scale_factor } => {
                // A popup is the size it's asked to be
                if let Some(gtk_window) = window.shell.toplevel() {
                    let (width, height) = min_size
                        .map(|size| size.to_logical::<i32>(scale_factor).into())
                        .unwrap_or((-1, -1));
                    gtk_window.set_size_request(width, height);
                }
            },
            WindowCommand::SetOuterPosition { position, scale_factor } => {
                if window.shell.popup().is_some() {
                    window.state.lock().unwrap().last_position =
                        Some(position.to_physical::<i32>(scale_factor));
                    window.set_popup_position(position.to_logical::<i32>(scale_factor));
                } else if let Some(xwindow) = window.xwindow.lock().unwrap().as_ref() {
                    let position = position.to_physical::<i32>(scale_factor);
                    if !window.shell.widget().is_mapped() {
                        *window.pending_position.lock().unwrap() = Some(position);
                    }
                    xwindow.set_position(position);
                } else {
                    // GDK Wayland does not support client-driven toplevel positioning.
                }
            },
            WindowCommand::SetTheme(theme) => {
                window.state.lock().unwrap().preferred_theme = theme;
                apply_theme(&window.shell.widget().settings(), theme)
            },
            WindowCommand::SetTitle(title) => {
                if let Some(gtk_window) = window.shell.toplevel() {
                    gtk_window.set_title(Some(&title));
                }
            },
            WindowCommand::SetTransparent(transparent) => window.set_transparent(transparent),
            WindowCommand::SetVisible(visible) => {
                let pending = visible.then(|| window.pending_position.lock().unwrap().take()).flatten();
                if window.shell.popup().is_some() {
                    window.set_shown(visible);
                } else {
                    window.shell.widget().set_visible(visible);
                }
                // After GTK's own placement, which its requests carry, so they go first
                if let (Some(position), Some(xwindow)) = (pending, window.xwindow.lock().unwrap().as_ref()) {
                    gtk4::prelude::DisplayExt::flush(&window.shell.widget().display());
                    xwindow.set_position(position);
                }
            },
            WindowCommand::SetResizable(resizable) => {
                if let Some(gtk_window) = window.shell.toplevel() {
                    gtk_window.set_resizable(resizable);
                }
            },
            WindowCommand::SetEnabledButtons(buttons) => {
                // GTK4 only exposes the close button through the native toplevel API.
                if let Some(gtk_window) = window.shell.toplevel() {
                    gtk_window.set_deletable(buttons.contains(WindowButtons::CLOSE));
                }
            },
            WindowCommand::SetMinimized(minimized) => {
                if let Some(gtk_window) = window.shell.toplevel() {
                    if minimized {
                        gtk_window.minimize();
                    } else {
                        gtk_window.unminimize();
                    }
                }
            },
            WindowCommand::SetMaximized(maximized) => {
                if let Some(gtk_window) = window.shell.toplevel() {
                    gtk_window.set_maximized(maximized);
                }
            },
            WindowCommand::SetFullscreen(fullscreen) => window.set_fullscreen(fullscreen.as_ref()),
            WindowCommand::SetFrame { decorated, shadow } => {
                apply_frame(&window.shell, decorated, shadow)
            }
            WindowCommand::SetWindowLevel(level) => {
                if let Some(xwindow) = window.xwindow.lock().unwrap().as_ref() {
                    xwindow.set_window_level(level);
                }
            },
            WindowCommand::SetWindowIcon(icon) => {
                window.set_window_icon(icon.as_ref());
            },
            WindowCommand::SetCursor(cursor) => {
                if window.state.lock().unwrap().cursor_visible {
                    window.set_cursor(cursor);
                } else {
                    window.shell.widget().set_cursor(Some(&invisible_cursor()));
                }
            },
            WindowCommand::SetCursorPosition(position) => _ = window.set_cursor_position(position),

            WindowCommand::SetCursorGrab(mode) => _ = window.set_cursor_grab(mode),
            WindowCommand::SetCursorVisible(visible) => {
                if visible {
                    let cursor = window.state.lock().unwrap().cursor.clone();
                    window.set_cursor(cursor);
                } else {
                    window.shell.widget().set_cursor(Some(&invisible_cursor()));
                }
            },
            WindowCommand::SetCursorHittest(hittest) => window.set_cursor_hittest(hittest),
            WindowCommand::DragWindow => _ = window.drag_window(),
            WindowCommand::DragResizeWindow(direction) => _ = window.drag_resize_window(direction),
            WindowCommand::ShowWindowMenu => _ = window.show_window_menu(),
            WindowCommand::FocusWindow => {
                if let Some(toplevel) = window
                    .shell
                    .surface()
                    .and_then(|surface| surface.downcast::<gtk4::gdk::Toplevel>().ok())
                {
                    toplevel.focus(0);
                }
                // A popup has the keyboard while it's shown, or never
            },
            WindowCommand::RequestUserAttention(request_type) => {
                if let Some(xwindow) = window.xwindow.lock().unwrap().as_ref() {
                    xwindow.request_user_attention(request_type.is_some());
                }
            },
            WindowCommand::SetPopupParent(parent) => window.set_popup_parent(&parent),
        }
    }
}

/// Decorations are GTK's or the compositor's frame and title bar. An undecorated window with
/// a shadow keeps GTK's frame, given a title bar of nothing. A popup has no title bar, and the
/// frame of GTK's popovers when it has a shadow
fn apply_frame(shell: &Shell, decorated: bool, shadow: bool) {
    let window = match shell {
        Shell::Toplevel(window) => window,
        Shell::Popup(popover) => {
            if decorated || shadow {
                popover.remove_css_class(FLAT_POPUP_CSS_CLASS);
            } else {
                popover.add_css_class(FLAT_POPUP_CSS_CLASS);
            }
            return;
        },
    };
    let frame_only = !decorated && shadow;
    if frame_only != window.titlebar().is_some() {
        // Hidden, it takes no room and GTK styles it as no title bar
        let titlebar = frame_only.then(|| {
            let titlebar = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            titlebar.set_visible(false);
            titlebar
        });
        window.set_titlebar(titlebar.as_ref());
    }
    window.set_decorated(decorated || shadow);
}

fn install_css(widget: &gtk4::Widget) {
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(WINDOW_CSS);
    gtk4::style_context_add_provider_for_display(
        &widget.display(),
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

/// GTK has no exclusive video mode fullscreen, so we map it to borderless fullscreen.
fn effective_fullscreen(fullscreen: Option<Fullscreen>) -> Option<Fullscreen> {
    match fullscreen {
        Some(Fullscreen::Exclusive(monitor, _)) => Some(Fullscreen::Borderless(Some(monitor))),
        fullscreen => fullscreen,
    }
}

fn gdk_cursor_from_icon(cursor_icon: CursorIcon) -> Option<gtk4::gdk::Cursor> {
    gtk4::gdk::Cursor::from_name(cursor_icon.name(), None).or_else(|| {
        cursor_icon.alt_names().iter().find_map(|name| gtk4::gdk::Cursor::from_name(name, None))
    })
}

fn gdk_cursor_from_cursor(cursor: &Cursor) -> Option<gtk4::gdk::Cursor> {
    match cursor {
        Cursor::Icon(cursor_icon) => gdk_cursor_from_icon(*cursor_icon),
        Cursor::Custom(cursor) => cursor.cast_ref::<GtkCustomCursor>().map(GtkCustomCursor::cursor),
    }
}

fn resize_direction_to_gdk_edge(direction: ResizeDirection) -> gtk4::gdk::SurfaceEdge {
    match direction {
        ResizeDirection::East => gtk4::gdk::SurfaceEdge::East,
        ResizeDirection::North => gtk4::gdk::SurfaceEdge::North,
        ResizeDirection::NorthEast => gtk4::gdk::SurfaceEdge::NorthEast,
        ResizeDirection::NorthWest => gtk4::gdk::SurfaceEdge::NorthWest,
        ResizeDirection::South => gtk4::gdk::SurfaceEdge::South,
        ResizeDirection::SouthEast => gtk4::gdk::SurfaceEdge::SouthEast,
        ResizeDirection::SouthWest => gtk4::gdk::SurfaceEdge::SouthWest,
        ResizeDirection::West => gtk4::gdk::SurfaceEdge::West,
    }
}

fn guessed_monitor() -> Option<gtk4::gdk::Monitor> {
    let display = gtk4::gdk::Display::default()?;

    monitor_under_pointer(&display).or_else(|| first_monitor(&display))
}

fn monitor_under_pointer(display: &gtk4::gdk::Display) -> Option<gtk4::gdk::Monitor> {
    display
        .default_seat()
        .and_then(|seat| seat.pointer())
        .and_then(|pointer| pointer.surface_at_position().0)
        .and_then(|surface| display.monitor_at_surface(&surface))
}

fn first_monitor(display: &gtk4::gdk::Display) -> Option<gtk4::gdk::Monitor> {
    display.monitors().item(0).and_then(|monitor| monitor.downcast::<gtk4::gdk::Monitor>().ok())
}

/// GTK draws dark when the window is, or when it follows a dark desktop
fn apply_theme(settings: &gtk4::Settings, theme: Option<Theme>) {
    let dark = theme.unwrap_or_else(crate::system_theme) == Theme::Dark;
    if settings.is_gtk_application_prefer_dark_theme() != dark {
        settings.set_gtk_application_prefer_dark_theme(dark);
    }
}

pub(crate) fn theme_from_settings(settings: &gtk4::Settings) -> Theme {
    let is_dark = settings.is_gtk_application_prefer_dark_theme();
    if is_dark { Theme::Dark } else { Theme::Light }
}

impl rwh_06::HasWindowHandle for Window {
    fn window_handle(&self) -> Result<rwh_06::WindowHandle<'_>, rwh_06::HandleError> {
        let raw = self.window_handle.lock().unwrap().ok_or(rwh_06::HandleError::Unavailable)?;

        unsafe { Ok(rwh_06::WindowHandle::borrow_raw(raw)) }
    }
}

impl rwh_06::HasDisplayHandle for Window {
    fn display_handle(&self) -> Result<rwh_06::DisplayHandle<'_>, rwh_06::HandleError> {
        self.display_handle.display_handle()
    }
}

fn raw_window_handle(surface: &gtk4::gdk::Surface) -> Option<rwh_06::RawWindowHandle> {
    if let Some(handle) = crate::wayland::raw_window_handle(surface) {
        return Some(handle);
    }

    crate::x11::raw_window_handle(surface)
}
