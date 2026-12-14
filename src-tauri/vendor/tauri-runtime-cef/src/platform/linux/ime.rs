// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Input methods on Linux. Chromium runs headless there and knows of none, so a view's keys
//! go through GTK's input method first, as they do in GTK's own text fields, and the page
//! gets what the input method makes of them: the text it composes, and the text it commits.
//! Dead keys and Compose sequences are an input method's too

use std::cell::{Cell, RefCell};

use cef::ImplBrowserHost;
use gtk::{gdk, glib::translate::IntoGlib, pango, prelude::*};

use super::view::CefView;

/// The Windows virtual key code of a key an input method took, `VK_PROCESSKEY`
const PROCESS_KEY: i32 = 0xE5;

/// The text a key press types
pub(super) enum Text {
  /// What the key itself says
  OfKey,
  /// This, which the input method made of the key
  Char(u16),
  /// None of its own: the input method took the key
  Processed,
}

impl Text {
  pub(super) fn windows_key_code(&self, of_key: i32) -> i32 {
    match self {
      Text::Processed => PROCESS_KEY,
      _ => of_key,
    }
  }

  pub(super) fn character(&self, of_key: u16) -> u16 {
    match self {
      Text::OfKey => of_key,
      Text::Char(character) => *character,
      Text::Processed => 0,
    }
  }
}

/// A view's input method
#[derive(Default)]
pub(crate) struct Ime {
  context: gtk::IMMulticontext,
  focused: Cell<bool>,
  /// The page shows text being composed
  composing: Cell<bool>,
  /// What the input method did with the key it is being asked about
  filtering: RefCell<Option<Filtered>>,
}

#[derive(Default)]
struct Filtered {
  commit: Option<String>,
  preedit: bool,
}

/// No range, for CEF
fn no_range() -> cef::Range {
  cef::Range { from: u32::MAX, to: u32::MAX }
}

pub(super) fn attach(view: &CefView) {
  let context = &view.ime().context;
  context.set_client_widget(Some(view));
  context.set_use_preedit(true);

  let weak = view.downgrade();
  context.connect_commit(move |_, text| {
    let Some(view) = weak.upgrade() else {
      return;
    };
    // Applied once the key is dealt with, when it comes of one
    if let Some(filtered) = view.ime().filtering.borrow_mut().as_mut() {
      filtered.commit.get_or_insert_default().push_str(text);
      return;
    }
    commit(&view, text);
  });
  let weak = view.downgrade();
  context.connect_preedit_changed(move |_| {
    let Some(view) = weak.upgrade() else {
      return;
    };
    if let Some(filtered) = view.ime().filtering.borrow_mut().as_mut() {
      filtered.preedit = true;
      return;
    }
    compose(&view);
  });
}

pub(super) fn detach(view: &CefView) {
  view.ime().context.set_client_widget(gtk::Widget::NONE);
}

/// A key of the view's: the input method gets it first, and the page what's left of it.
/// A key that types a character is still that key to the page, with the character as its
/// text, as in Chromium; one that composes text is a key in process
pub(super) fn key(view: &CefView, host: &cef::BrowserHost, event: &gdk::KeyEvent) {
  let ime = view.ime();
  let composing = ime.composing.get();
  ime.filtering.replace(Some(Filtered::default()));
  let taken = ime.context.filter_keypress(event);
  let mut filtered = ime.filtering.take().unwrap_or_default();

  if event.event_type() == gdk::EventType::KeyRelease || !taken {
    view.send_key(host, event, Text::OfKey);
  } else if let Some(character) = single(filtered.commit.as_deref()).filter(|_| !composing && !filtered.preedit) {
    filtered.commit = None;
    view.send_key(host, event, Text::Char(character));
  } else if filtered.commit.is_some() || filtered.preedit {
    view.send_key(host, event, Text::Processed);
  }
  // Otherwise the input method kept the key to itself, or hands it back once it knows

  if let Some(text) = filtered.commit {
    commit(view, &text);
  }
  if filtered.preedit {
    compose(view);
  }
}

/// The one UTF-16 unit this text is, when it is one
fn single(text: Option<&str>) -> Option<u16> {
  let mut units = text?.encode_utf16();
  let first = units.next()?;
  units.next().is_none().then_some(first)
}

fn commit(view: &CefView, text: &str) {
  let Some(host) = view.host() else {
    return;
  };
  host.ime_commit_text(Some(&cef::CefString::from(text)), Some(&no_range()), 0);
  view.ime().composing.set(false);
}

/// Shows the page the text the input method is composing
fn compose(view: &CefView) {
  let ime = view.ime();
  let Some(host) = view.host() else {
    return;
  };
  let (text, attributes, cursor) = ime.context.preedit_string();
  if text.is_empty() {
    if ime.composing.replace(false) {
      host.ime_cancel_composition();
    }
    return;
  }
  let cursor = text
    .chars()
    .take(cursor.max(0) as usize)
    .map(|character| character.len_utf16() as u32)
    .sum();
  host.ime_set_composition(
    Some(&cef::CefString::from(text.as_str())),
    Some(&underlines(&text, &attributes)),
    Some(&no_range()),
    Some(&cef::Range { from: cursor, to: cursor }),
  );
  ime.composing.set(true);
}

/// How the composed text is underlined: thick where the input method underlines it twice or
/// sets it off with a background, as the part being converted is, thin elsewhere
fn underlines(text: &str, attributes: &pango::AttrList) -> Vec<cef::CompositionUnderline> {
  let offset = |index: u32| {
    let index = (index as usize).min(text.len());
    text.get(..index).map(|before| before.encode_utf16().count() as u32)
  };
  let underline = |from: u32, to: u32, thick: bool| cef::CompositionUnderline {
    size: std::mem::size_of::<cef::sys::cef_composition_underline_t>(),
    range: cef::Range { from, to },
    // The color of the text
    color: 0,
    background_color: 0,
    thick: thick as i32,
    style: cef::sys::cef_composition_underline_style_t::CEF_CUS_SOLID.into(),
  };
  let mut found = Vec::new();
  for attribute in attributes.attributes() {
    let thick = match attribute.type_() {
      pango::AttrType::Underline => {
        let Some(kind) = attribute.downcast_ref::<pango::AttrInt>().map(|kind| kind.value()) else {
          continue;
        };
        if kind == pango::Underline::None.into_glib() {
          continue;
        }
        kind == pango::Underline::Double.into_glib()
      }
      pango::AttrType::Background => true,
      _ => continue,
    };
    if let (Some(from), Some(to)) = (offset(attribute.start_index()), offset(attribute.end_index()))
      && from < to
    {
      found.push(underline(from, to, thick));
    }
  }
  if found.is_empty() {
    found.push(underline(0, text.encode_utf16().count() as u32, false));
  }
  found
}

/// Ends what is being composed, as when the text field it's in is left: the input method
/// commits it or drops it, as it would in a GTK text field
pub(super) fn reset(view: &CefView) {
  let ime = view.ime();
  if !ime.composing.get() {
    return;
  }
  ime.context.reset();
  if ime.composing.replace(false)
    && let Some(host) = view.host()
  {
    host.ime_cancel_composition();
  }
}

/// The input method follows the keyboard, as the page does
pub(super) fn set_focus(view: &CefView, focused: bool) {
  let ime = view.ime();
  if ime.focused.replace(focused) == focused {
    return;
  }
  if focused {
    ime.context.focus_in();
  } else {
    reset(view);
    ime.context.focus_out();
  }
}

/// Where the composed text is in the view, which is where the input method shows its choices
pub(super) fn set_cursor(view: &CefView, bounds: &[cef::Rect]) {
  if let Some(first) = bounds.first() {
    view
      .ime()
      .context
      .set_cursor_location(&gdk::Rectangle::new(first.x, first.y, first.width, first.height));
  }
}
