// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Dragging into and out of pages on Linux. Chromium runs headless there and takes part in
//! no drag of the system's, so a view's GTK drop target tells its page of what is dragged
//! over it, and a drag a page starts is one GDK runs with what the page dragged

use std::{
  cell::{Cell, RefCell},
  rc::Rc,
};

use cef::sys::{cef_drag_operations_mask_t as Operations, cef_event_flags_t};
use cef::{ImplBinaryValue, ImplBrowserHost, ImplDragData, ImplImage};
use gtk::{gdk, gio, glib, prelude::*};

use super::view::{CefView, mouse_event};

/// What Chromium adds to all a page drags, so no page is taken for the user's own files
const RENDERER_TAINT: &str = "chromium/x-renderer-taint";

/// A view's part in drags
#[derive(Default)]
pub(crate) struct Dnd {
  incoming: RefCell<Option<Incoming>>,
  /// The pointer that last pressed the view, which is the one a page's drag follows
  device: RefCell<Option<gdk::Device>>,
}

impl Dnd {
  pub(super) fn pressed_by(&self, device: Option<gdk::Device>) {
    self.device.replace(device);
  }
}

/// Something dragged over the view
struct Incoming {
  drop: gdk::Drop,
  /// The page was told, which it is once what's dragged was read
  entered: bool,
  /// Let go of over the view, perhaps before the page was told
  dropped: bool,
  position: (f64, f64),
  /// What the page would do with it, once it said
  operation: Option<gdk::DragAction>,
}

/// What a page is dragging
struct Source {
  drag: gdk::Drag,
  data: cef::DragData,
  view: glib::WeakRef<CefView>,
  /// Where in its own view it was dropped
  dropped_at: Option<(i32, i32)>,
}

/// A drag of the app's own, which only its views take
struct AppDrag {
  drag: gdk::Drag,
  on_event: Box<dyn Fn(crate::AppDragEvent)>,
  /// Told how it ended
  ended: Cell<bool>,
  /// Let go of, rather than called off
  performed: Cell<bool>,
}

/// What an app's drag carries, for no other app to take
const APP_DRAG: &str = "application/x-tauri-app-drag";

thread_local! {
  static SOURCE: RefCell<Option<Source>> = const { RefCell::new(None) };
  static APP: RefCell<Option<Rc<AppDrag>>> = const { RefCell::new(None) };
}

/// The app's drag, when this drop is it
fn app_drag(drop: &gdk::Drop) -> Option<Rc<AppDrag>> {
  let drag = drop.drag()?;
  APP.with(|app| app.borrow().as_ref().filter(|app| app.drag == drag).cloned())
}

impl AppDrag {
  fn tell(&self, event: crate::AppDragEvent) {
    if !self.ended.get() {
      (self.on_event)(event);
    }
  }

  fn over(&self, view: &CefView, x: f64, y: f64) -> gdk::DragAction {
    self.tell(crate::AppDragEvent::Over { label: view.label(), x, y });
    gdk::DragAction::MOVE
  }
}

/// Starts a drag of the app's own from `view` (see `Webview::start_app_drag`)
pub(super) fn start_app(
  view: &CefView,
  icon: Option<gdk::Paintable>,
  (hotspot_x, hotspot_y): (f64, f64),
  on_event: Box<dyn Fn(crate::AppDragEvent)>,
) -> bool {
  let Some(surface) = view.native().and_then(|native| native.surface()) else {
    return false;
  };
  let device = view.dnd().device.borrow().clone();
  let Some(device) = device.or_else(|| view.display().default_seat().and_then(|seat| seat.pointer())) else {
    return false;
  };
  let content = gdk::ContentProvider::for_bytes(APP_DRAG, &glib::Bytes::from_static(b""));
  let Some(drag) = gdk::Drag::begin(&surface, &device, &content, gdk::DragAction::MOVE, 0.0, 0.0) else {
    return false;
  };
  if let Some(icon) = icon {
    let picture = gtk::Picture::for_paintable(&icon);
    picture.set_size_request(icon.intrinsic_width(), icon.intrinsic_height());
    gtk::DragIcon::for_drag(&drag).set_child(Some(&picture));
    drag.set_hotspot(hotspot_x.round() as i32, hotspot_y.round() as i32);
  }
  let app = Rc::new(AppDrag {
    drag: drag.clone(),
    on_event,
    ended: Cell::new(false),
    performed: Cell::new(false),
  });
  drag.connect_dnd_finished(|drag| {
    drag.drop_done(true);
    APP.take();
  });
  drag.connect_drop_performed(|_| {
    APP.with(|app| {
      if let Some(app) = app.borrow().as_ref() {
        app.performed.set(true);
      }
    });
  });
  // Wayland says only that a drag ended without a drop, let go of or called off with
  // Escape alike: one that was let go of was performed first
  drag.connect_cancel(|drag, _| {
    drag.drop_done(false);
    if let Some(app) = APP.take() {
      app.tell(crate::AppDragEvent::Ended { cancelled: !app.performed.get() });
    }
  });
  APP.replace(Some(app));
  true
}

const ACTIONS: [(gdk::DragAction, Operations); 3] = [
  (gdk::DragAction::COPY, Operations::DRAG_OPERATION_COPY),
  (gdk::DragAction::MOVE, Operations::DRAG_OPERATION_MOVE),
  (gdk::DragAction::LINK, Operations::DRAG_OPERATION_LINK),
];

fn actions(operations: cef::DragOperationsMask) -> gdk::DragAction {
  let operations: Operations = operations.into();
  ACTIONS
    .iter()
    .filter(|(_, operation)| operations.0 & operation.0 != 0)
    .fold(gdk::DragAction::empty(), |all, (action, _)| all | *action)
}

fn operations(actions: gdk::DragAction) -> cef::DragOperationsMask {
  let bits = ACTIONS
    .iter()
    .filter(|(action, _)| actions.contains(*action))
    .fold(0, |all, (_, operation)| all | operation.0);
  Operations(bits).into()
}

/// The one of these actions to take
fn preferred(actions: gdk::DragAction) -> gdk::DragAction {
  ACTIONS
    .iter()
    .map(|(action, _)| *action)
    .find(|action| actions.contains(*action))
    .unwrap_or_else(gdk::DragAction::empty)
}

fn string(value: cef::CefStringUserfree) -> String {
  cef::CefString::from(&value).to_string()
}

fn drag_event((x, y): (f64, f64)) -> cef::MouseEvent {
  mouse_event(x, y, cef_event_flags_t::EVENTFLAG_LEFT_MOUSE_BUTTON.0)
}

/// What a page dragged, when this is its drag: handed to the page it's dragged over as it
/// is, with all the page put in it
fn source_data(drop: &gdk::Drop) -> Option<cef::DragData> {
  let drag = drop.drag()?;
  SOURCE.with(|source| {
    source
      .borrow()
      .as_ref()
      .filter(|source| source.drag == drag)
      .map(|source| Clone::clone(&source.data))
  })
}

fn offers(formats: &gdk::ContentFormats, type_: glib::Type) -> bool {
  gdk::ContentFormats::for_type(type_)
    .union_deserialize_mime_types()
    .match_(formats)
}

/// Takes what is dragged over the view for its page
pub(super) fn attach(view: &CefView) {
  let accepted = gdk::ContentFormats::builder()
    .add_type(gdk::FileList::static_type())
    .add_type(String::static_type())
    .add_mime_type("text/html")
    .build()
    .union_deserialize_mime_types();
  let target = gtk::DropTargetAsync::new(
    None,
    gdk::DragAction::COPY | gdk::DragAction::MOVE | gdk::DragAction::LINK,
  );
  target.connect_accept(move |_, drop| {
    app_drag(drop).is_some() || source_data(drop).is_some() || accepted.match_(&drop.formats())
  });
  let weak = view.downgrade();
  target.connect_drag_enter(move |_, drop, x, y| {
    weak
      .upgrade()
      .map_or_else(gdk::DragAction::empty, |view| enter(&view, drop, x, y))
  });
  let weak = view.downgrade();
  target.connect_drag_motion(move |_, drop, x, y| {
    weak
      .upgrade()
      .map_or_else(gdk::DragAction::empty, |view| motion(&view, drop, x, y))
  });
  let weak = view.downgrade();
  target.connect_drag_leave(move |_, drop| {
    if let Some(view) = weak.upgrade() {
      leave(&view, drop);
    }
  });
  let weak = view.downgrade();
  target.connect_drop(move |_, drop, x, y| weak.upgrade().is_some_and(|view| dropped(&view, drop, x, y)));
  view.add_controller(target);
}

fn enter(view: &CefView, drop: &gdk::Drop, x: f64, y: f64) -> gdk::DragAction {
  if let Some(app) = app_drag(drop) {
    return app.over(view, x, y);
  }
  let previous = view.dnd().incoming.replace(Some(Incoming {
    drop: drop.clone(),
    entered: false,
    dropped: false,
    position: (x, y),
    operation: None,
  }));
  if let Some(previous) = previous {
    abandon(view, previous);
  }
  match source_data(drop) {
    Some(data) => loaded(view, drop, data),
    None => read(view, drop),
  }
  action(view)
}

fn motion(view: &CefView, drop: &gdk::Drop, x: f64, y: f64) -> gdk::DragAction {
  if let Some(app) = app_drag(drop) {
    return app.over(view, x, y);
  }
  let entered = {
    let mut incoming = view.dnd().incoming.borrow_mut();
    let Some(incoming) = incoming.as_mut().filter(|incoming| incoming.drop == *drop) else {
      return gdk::DragAction::empty();
    };
    incoming.position = (x, y);
    incoming.entered
  };
  if entered && let Some(host) = view.host() {
    host.drag_target_drag_over(Some(&drag_event((x, y))), operations(drop.actions()));
  }
  action(view)
}

fn leave(view: &CefView, drop: &gdk::Drop) {
  if let Some(app) = app_drag(drop) {
    app.tell(crate::AppDragEvent::Out);
    return;
  }
  // Not what was dropped, which the page is still to get once it was read
  let left = {
    let mut incoming = view.dnd().incoming.borrow_mut();
    if incoming
      .as_ref()
      .is_some_and(|incoming| incoming.drop == *drop && !incoming.dropped)
    {
      incoming.take()
    } else {
      None
    }
  };
  if let Some(left) = left {
    abandon(view, left);
  }
}

fn dropped(view: &CefView, drop: &gdk::Drop, x: f64, y: f64) -> bool {
  if let Some(app) = app_drag(drop) {
    app.tell(crate::AppDragEvent::Dropped { label: view.label(), x, y });
    app.ended.set(true);
    drop.finish(gdk::DragAction::MOVE);
    return true;
  }
  let entered = {
    let mut incoming = view.dnd().incoming.borrow_mut();
    let Some(incoming) = incoming.as_mut().filter(|incoming| incoming.drop == *drop) else {
      return false;
    };
    incoming.position = (x, y);
    incoming.dropped = true;
    incoming.entered
  };
  if entered {
    finish(view);
  }
  true
}

/// The action the drag over the view would end in: the one the page said, or the likely
/// one until it does, as a drag that no action is said for can't be dropped at all
fn action(view: &CefView) -> gdk::DragAction {
  view
    .dnd()
    .incoming
    .borrow()
    .as_ref()
    .map_or_else(gdk::DragAction::empty, |incoming| {
      incoming
        .operation
        .unwrap_or_else(|| preferred(incoming.drop.actions()))
    })
}

/// Ends a drag the page isn't to get
fn abandon(view: &CefView, incoming: Incoming) {
  if incoming.entered
    && let Some(host) = view.host()
  {
    host.drag_target_drag_leave();
  }
  if incoming.dropped {
    incoming.drop.finish(gdk::DragAction::empty());
  }
}

/// Reads what is dragged, which GDK only hands over in time, and tells the page once all
/// of it is there
fn read(view: &CefView, drop: &gdk::Drop) {
  let Some(data) = cef::drag_data_create() else {
    view.dnd().incoming.take();
    return;
  };
  let reading = Rc::new(Reading {
    view: view.downgrade(),
    drop: drop.clone(),
    data,
    pending: Cell::new(1),
  });
  let formats = drop.formats();

  if offers(&formats, gdk::FileList::static_type()) {
    let reading = reading.begin();
    drop.read_value_async(
      gdk::FileList::static_type(),
      glib::Priority::DEFAULT,
      gio::Cancellable::NONE,
      move |value| {
        let files = value
          .ok()
          .and_then(|value| value.get::<gdk::FileList>().ok())
          .map(|list| list.files())
          .unwrap_or_default();
        let mut link = None;
        for file in files {
          // A file that isn't on this computer is a link to it
          match file.path() {
            Some(path) => {
              let name = path.file_name().map(|name| name.to_string_lossy().into_owned());
              reading.data.add_file(
                Some(&cef::CefString::from(path.to_string_lossy().as_ref())),
                name.as_deref().map(cef::CefString::from).as_ref(),
              );
            }
            None => {
              link.get_or_insert_with(|| file.uri());
            }
          }
        }
        if let Some(link) = link {
          reading.data.set_link_url(Some(&cef::CefString::from(link.as_str())));
        }
        reading.done();
      },
    );
  }

  if offers(&formats, String::static_type()) {
    let reading = reading.begin();
    drop.read_value_async(
      String::static_type(),
      glib::Priority::DEFAULT,
      gio::Cancellable::NONE,
      move |value| {
        if let Some(text) = value.ok().and_then(|value| value.get::<String>().ok()) {
          reading.data.set_fragment_text(Some(&cef::CefString::from(text.as_str())));
        }
        reading.done();
      },
    );
  }

  if formats.contain_mime_type("text/html") {
    let reading = reading.begin();
    drop.read_async(
      &["text/html"],
      glib::Priority::DEFAULT,
      gio::Cancellable::NONE,
      move |stream| {
        let Ok((stream, _)) = stream else {
          reading.done();
          return;
        };
        let output = gio::MemoryOutputStream::new_resizable();
        output.clone().splice_async(
          &stream,
          gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gio::OutputStreamSpliceFlags::CLOSE_TARGET,
          glib::Priority::DEFAULT,
          gio::Cancellable::NONE,
          move |result| {
            if result.is_ok() {
              let html = html(&output.steal_as_bytes());
              reading.data.set_fragment_html(Some(&cef::CefString::from(html.as_str())));
            }
            reading.done();
          },
        );
      },
    );
  }

  reading.done();
}

/// What is being read of a drag
struct Reading {
  view: glib::WeakRef<CefView>,
  drop: gdk::Drop,
  data: cef::DragData,
  pending: Cell<u32>,
}

impl Reading {
  fn begin(self: &Rc<Self>) -> Rc<Self> {
    self.pending.set(self.pending.get() + 1);
    self.clone()
  }

  fn done(&self) {
    self.pending.set(self.pending.get() - 1);
    if self.pending.get() == 0
      && let Some(view) = self.view.upgrade()
    {
      loaded(&view, &self.drop, Clone::clone(&self.data));
    }
  }
}

/// HTML as text. Some apps hand it over as UTF-16, which they mark
fn html(bytes: &[u8]) -> String {
  let utf16 = |decode: fn([u8; 2]) -> u16| {
    let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|pair| decode([pair[0], pair[1]])).collect();
    String::from_utf16_lossy(&units)
  };
  let text = match bytes {
    [0xFF, 0xFE, ..] => utf16(u16::from_le_bytes),
    [0xFE, 0xFF, ..] => utf16(u16::from_be_bytes),
    _ => String::from_utf8_lossy(bytes).into_owned(),
  };
  text.trim_end_matches('\0').to_string()
}

/// Tells the page of the drag over it, now that what's dragged is known, and of its drop
/// if that came first
fn loaded(view: &CefView, drop: &gdk::Drop, mut data: cef::DragData) {
  let (position, dropped) = {
    let mut incoming = view.dnd().incoming.borrow_mut();
    let Some(incoming) = incoming.as_mut().filter(|incoming| incoming.drop == *drop) else {
      return;
    };
    incoming.entered = true;
    (incoming.position, incoming.dropped)
  };
  if let Some(host) = view.host() {
    let event = drag_event(position);
    let allowed = operations(drop.actions());
    host.drag_target_drag_enter(Some(&mut data), Some(&event), allowed);
    host.drag_target_drag_over(Some(&event), allowed);
  }
  if dropped {
    finish(view);
  }
}

/// Drops what was dragged on the page
fn finish(view: &CefView) {
  let Some(incoming) = view.dnd().incoming.take() else {
    return;
  };
  let action = incoming
    .operation
    .unwrap_or_else(|| preferred(incoming.drop.actions()));
  let Some(host) = view.host().filter(|_| !action.is_empty()) else {
    abandon(view, incoming);
    return;
  };
  host.drag_target_drop(Some(&drag_event(incoming.position)));
  if let Some(drag) = incoming.drop.drag() {
    SOURCE.with(|source| {
      if let Some(source) = source.borrow_mut().as_mut()
        && source.drag == drag
        && source.view.upgrade().as_ref() == Some(view)
      {
        let (x, y) = incoming.position;
        source.dropped_at = Some((x.floor() as i32, y.floor() as i32));
      }
    });
  }
  incoming.drop.finish(action);
}

/// What the page would do with what's dragged over it, which the pointer then shows
pub(super) fn update_operation(view: &CefView, operation: cef::DragOperationsMask) {
  let (drop, action) = {
    let mut incoming = view.dnd().incoming.borrow_mut();
    let Some(incoming) = incoming.as_mut().filter(|incoming| incoming.entered) else {
      return;
    };
    let action = preferred(actions(operation) & incoming.drop.actions());
    incoming.operation = Some(action);
    if incoming.dropped {
      return;
    }
    (incoming.drop.clone(), action)
  };
  drop.status(action, action);
}

/// Starts the drag a page began, with what it dragged for other apps to take
pub(super) fn start(view: &CefView, data: &cef::DragData, allowed: cef::DragOperationsMask) -> bool {
  let Some(surface) = view.native().and_then(|native| native.surface()) else {
    return false;
  };
  let device = view.dnd().device.borrow().clone();
  let Some(device) = device.or_else(|| view.display().default_seat().and_then(|seat| seat.pointer())) else {
    return false;
  };
  let actions = actions(allowed);
  if actions.is_empty() {
    return false;
  }
  if let Some(previous) = SOURCE.take() {
    previous.end(gdk::DragAction::empty());
  }
  let Some(drag) = gdk::Drag::begin(&surface, &device, &content(data), actions, 0.0, 0.0) else {
    return false;
  };
  set_icon(view, &drag, data);
  drag.connect_dnd_finished(|drag| {
    drag.drop_done(true);
    end(drag, drag.selected_action());
  });
  drag.connect_cancel(|drag, _| {
    drag.drop_done(false);
    end(drag, gdk::DragAction::empty());
  });
  SOURCE.replace(Some(Source {
    drag,
    data: Clone::clone(data),
    view: view.downgrade(),
    dropped_at: None,
  }));
  true
}

fn end(drag: &gdk::Drag, action: gdk::DragAction) {
  let source = SOURCE.with(|source| {
    let mut source = source.borrow_mut();
    if source.as_ref().is_some_and(|source| source.drag == *drag) {
      source.take()
    } else {
      None
    }
  });
  if let Some(source) = source {
    source.end(action);
  }
}

impl Source {
  /// Tells the page its drag ended, and how
  fn end(self, action: gdk::DragAction) {
    if let Some(host) = self.view.upgrade().and_then(|view| view.host()) {
      // Where it was dropped is only known in the page's own view
      let (x, y) = self.dropped_at.unwrap_or((-1, -1));
      host.drag_source_ended_at(x, y, operations(action));
      host.drag_source_system_drag_ended();
    }
  }
}

/// What the page dragged, as other apps take it
fn content(data: &cef::DragData) -> gdk::ContentProvider {
  let mut providers = vec![gdk::ContentProvider::for_bytes(
    RENDERER_TAINT,
    &glib::Bytes::from_static(b""),
  )];
  let link = string(data.link_url());
  let text = Some(string(data.fragment_text()))
    .filter(|text| !text.is_empty())
    .unwrap_or_else(|| link.clone());
  if !link.is_empty() {
    providers.push(gdk::ContentProvider::for_bytes(
      "text/uri-list",
      &glib::Bytes::from_owned(format!("{link}\r\n").into_bytes()),
    ));
  }
  if !text.is_empty() {
    providers.push(gdk::ContentProvider::for_value(&text.to_value()));
  }
  let html = string(data.fragment_html());
  if !html.is_empty() {
    providers.push(gdk::ContentProvider::for_bytes(
      "text/html",
      &glib::Bytes::from_owned(html.into_bytes()),
    ));
  }
  // An image or another file of the page's, as the kind of file it is
  let name = string(data.file_name());
  if !name.is_empty() && data.file_contents(None) > 0 {
    let bytes = contents::read(data);
    let (kind, _) = gio::content_type_guess(Some(name.as_str()), bytes.as_slice());
    if !bytes.is_empty()
      && let Some(mime) = gio::content_type_get_mime_type(&kind)
    {
      providers.push(gdk::ContentProvider::for_bytes(&mime, &glib::Bytes::from_owned(bytes)));
    }
  }
  gdk::ContentProvider::new_union(&providers)
}

/// Shows what the page drags under the pointer, as the page drew it
fn set_icon(view: &CefView, drag: &gdk::Drag, data: &cef::DragData) {
  let Some(image) = data.image() else {
    return;
  };
  let scale = view.scale();
  let (mut width, mut height) = (0, 0);
  let Some(png) = image.as_png(scale as f32, 1, Some(&mut width), Some(&mut height)) else {
    return;
  };
  let (pixels, size) = (png.raw_data(), png.size());
  if pixels.is_null() || size == 0 || width <= 0 || height <= 0 {
    return;
  }
  // SAFETY: the value holds `size` bytes at `raw_data` while it lives
  let bytes = glib::Bytes::from(unsafe { std::slice::from_raw_parts(pixels.cast::<u8>(), size) });
  let Ok(texture) = gdk::Texture::from_bytes(&bytes) else {
    return;
  };
  let picture = gtk::Picture::for_paintable(&texture);
  picture.set_can_shrink(true);
  picture.set_size_request(
    (width as f64 / scale).round() as i32,
    (height as f64 / scale).round() as i32,
  );
  gtk::DragIcon::for_drag(drag).set_child(Some(&picture));
  let hotspot = data.image_hotspot();
  drag.set_hotspot(hotspot.x, hotspot.y);
}

mod contents {
  use std::sync::{Arc, Mutex};

  use cef::*;

  wrap_write_handler! {
    struct Buffer {
      bytes: Arc<Mutex<Vec<u8>>>,
    }

    impl WriteHandler {
      fn write(&self, ptr: *const u8, size: usize, n: usize) -> usize {
        let Some(length) = size.checked_mul(n).filter(|length| *length > 0 && !ptr.is_null()) else {
          return 0;
        };
        // SAFETY: CEF hands `n` items of `size` bytes
        let bytes = unsafe { std::slice::from_raw_parts(ptr, length) };
        self.bytes.lock().unwrap().extend_from_slice(bytes);
        n
      }

      fn tell(&self) -> i64 {
        self.bytes.lock().unwrap().len() as i64
      }

      // Written from start to end only
      fn seek(&self, _offset: i64, _whence: std::os::raw::c_int) -> std::os::raw::c_int {
        -1
      }
    }
  }

  /// The file a page dragged, like an image of its own
  pub(super) fn read(data: &DragData) -> Vec<u8> {
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let mut handler = Buffer::new(bytes.clone());
    if let Some(mut writer) = stream_writer_create_for_handler(Some(&mut handler)) {
      data.file_contents(Some(&mut writer));
    }
    std::mem::take(&mut *bytes.lock().unwrap())
  }
}
