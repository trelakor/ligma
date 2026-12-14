// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! A page's `alert`, `confirm`, `prompt` and its question before it unloads, as GTK
//! dialogs. Chromium has no toolkit to show them with (`--ozone-platform=headless`)

use std::{
  cell::{Cell, RefCell},
  collections::HashMap,
};

use cef::{ImplBrowser, ImplJsdialogCallback, sys::cef_jsdialog_type_t};
use gtk::{gdk, gio, glib, prelude::*};

use super::file_dialog::window_of;

/// The dialog a browser waits on
struct Pending {
  /// Which dialog this is, as one closed for CEF still answers later, when the browser
  /// may wait on its next
  serial: u64,
  callback: cef::JsdialogCallback,
  close: Box<dyn FnOnce()>,
}

thread_local! {
  static PENDING: RefCell<HashMap<i32, Pending>> = RefCell::new(HashMap::new());
  static SERIAL: Cell<u64> = const { Cell::new(0) };
}

/// Shows a browser's dialog, which `show` does, given what to call `answer` with and
/// returning how to close the dialog
fn pend(
  browser_id: i32,
  callback: cef::JsdialogCallback,
  show: impl FnOnce(u64) -> Box<dyn FnOnce()>,
) {
  close(browser_id);
  let serial = SERIAL.with(|serial| serial.replace(serial.get() + 1));
  let close = show(serial);
  PENDING.with(|pending| {
    pending.borrow_mut().insert(
      browser_id,
      Pending {
        serial,
        callback,
        close,
      },
    );
  });
}

/// Gives the page the user's answer, unless CEF closed the dialog since
fn answer(browser_id: i32, serial: u64, accepted: bool, input: Option<&str>) {
  let pending = PENDING.with(|pending| {
    let mut pending = pending.borrow_mut();
    pending
      .get(&browser_id)
      .is_some_and(|pending| pending.serial == serial)
      .then(|| pending.remove(&browser_id))
      .flatten()
  });
  if let Some(pending) = pending {
    let input = input.map(cef::CefString::from);
    pending.callback.cont(accepted as i32, input.as_ref());
  }
}

/// Closes a browser's dialog without an answer, which CEF no longer waits for
fn close(browser_id: i32) {
  let pending = PENDING.with(|pending| pending.borrow_mut().remove(&browser_id));
  if let Some(pending) = pending {
    (pending.close)();
  }
}

/// Whose dialog it is, as Chromium titles them
fn heading(origin_url: &str) -> String {
  let host = url::Url::parse(origin_url).ok().and_then(|url| {
    let host = url.host_str().filter(|host| !host.is_empty())?;
    Some(match url.port() {
      Some(port) => format!("{host}:{port}"),
      None => host.to_string(),
    })
  });
  match host {
    Some(host) => format!("{host} says"),
    None => "This page says".to_string(),
  }
}

/// A dialog of buttons, the last of which accepts. Closing it otherwise answers `dismissed`
fn choose(
  browser_id: i32,
  callback: cef::JsdialogCallback,
  window: Option<gtk::Window>,
  heading: &str,
  body: &str,
  buttons: &[&str],
  dismissed: bool,
) {
  let accept = buttons.len() as i32 - 1;
  let dialog = gtk::AlertDialog::builder()
    .modal(true)
    .message(heading)
    .detail(body)
    .default_button(accept)
    .build();
  dialog.set_buttons(buttons);
  if accept > 0 {
    dialog.set_cancel_button(0);
  }
  pend(browser_id, callback, |serial| {
    let cancellable = gio::Cancellable::new();
    dialog.choose(window.as_ref(), Some(&cancellable), move |chosen| {
      let accepted = match chosen {
        Ok(button) => accept == 0 || button == accept,
        Err(_) => dismissed,
      };
      answer(browser_id, serial, accepted, None);
    });
    Box::new(move || cancellable.cancel())
  });
}

/// A window asking for a line of text. Enter accepts, Escape cancels
fn prompt(
  browser_id: i32,
  callback: cef::JsdialogCallback,
  parent: Option<gtk::Window>,
  heading: &str,
  body: &str,
  default_text: &str,
) {
  let window = gtk::Window::builder()
    .modal(true)
    .resizable(false)
    .title(heading)
    .default_width(380)
    .build();
  window.set_transient_for(parent.as_ref());

  let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
  content.set_margin_top(18);
  content.set_margin_bottom(18);
  content.set_margin_start(18);
  content.set_margin_end(18);
  if !body.is_empty() {
    let label = gtk::Label::new(Some(body));
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_max_width_chars(48);
    label.set_xalign(0.0);
    content.append(&label);
  }
  let entry = gtk::Entry::new();
  entry.set_text(default_text);
  entry.set_activates_default(true);
  content.append(&entry);
  let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
  buttons.set_halign(gtk::Align::End);
  let cancel = gtk::Button::with_label("Cancel");
  let ok = gtk::Button::with_label("OK");
  ok.add_css_class("suggested-action");
  buttons.append(&cancel);
  buttons.append(&ok);
  content.append(&buttons);
  window.set_child(Some(&content));
  window.set_default_widget(Some(&ok));

  pend(browser_id, callback, |serial| {
    ok.connect_clicked(glib::clone!(
      #[weak]
      window,
      #[weak]
      entry,
      move |_| {
        answer(browser_id, serial, true, Some(entry.text().as_str()));
        window.destroy();
      }
    ));
    cancel.connect_clicked(glib::clone!(
      #[weak]
      window,
      move |_| window.close()
    ));
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(glib::clone!(
      #[weak]
      window,
      #[upgrade_or]
      glib::Propagation::Proceed,
      move |_, key, _, _| {
        if key != gdk::Key::Escape {
          return glib::Propagation::Proceed;
        }
        window.close();
        glib::Propagation::Stop
      }
    ));
    window.add_controller(keys);
    window.connect_close_request(move |_| {
      answer(browser_id, serial, false, None);
      glib::Propagation::Proceed
    });
    window.present();
    entry.grab_focus();
    Box::new(move || window.destroy())
  });
}

mod handler {
  use super::*;
  use cef::*;

  wrap_jsdialog_handler! {
    pub(super) struct JsDialogHandler;

    impl JsdialogHandler {
      fn on_jsdialog(
        &self,
        browser: Option<&mut cef::Browser>,
        origin_url: Option<&cef::CefString>,
        dialog_type: cef::JsdialogType,
        message_text: Option<&cef::CefString>,
        default_prompt_text: Option<&cef::CefString>,
        callback: Option<&mut cef::JsdialogCallback>,
        _suppress_message: Option<&mut std::os::raw::c_int>,
      ) -> std::os::raw::c_int {
        let (Some(browser), Some(callback)) = (browser, callback) else {
          return 0;
        };
        let browser_id = browser.identifier();
        let callback = callback.clone();
        let window = window_of(browser_id);
        let text = |text: Option<&cef::CefString>| text.map(|text| text.to_string()).unwrap_or_default();
        let heading = heading(&text(origin_url));
        let body = text(message_text);
        match *dialog_type.as_ref() {
          cef_jsdialog_type_t::JSDIALOGTYPE_CONFIRM => {
            choose(browser_id, callback, window, &heading, &body, &["Cancel", "OK"], false)
          }
          cef_jsdialog_type_t::JSDIALOGTYPE_PROMPT => {
            prompt(browser_id, callback, window, &heading, &body, &text(default_prompt_text))
          }
          _ => choose(browser_id, callback, window, &heading, &body, &["OK"], true),
        }
        1
      }

      fn on_before_unload_dialog(
        &self,
        browser: Option<&mut cef::Browser>,
        _message_text: Option<&cef::CefString>,
        is_reload: std::os::raw::c_int,
        callback: Option<&mut cef::JsdialogCallback>,
      ) -> std::os::raw::c_int {
        let (Some(browser), Some(callback)) = (browser, callback) else {
          return 0;
        };
        let browser_id = browser.identifier();
        // Chromium's own words, where CEF passes one question for both
        let (heading, buttons) = if is_reload != 0 {
          ("Reload site?", ["Cancel", "Reload"])
        } else {
          ("Leave site?", ["Cancel", "Leave"])
        };
        choose(
          browser_id,
          callback.clone(),
          window_of(browser_id),
          heading,
          "Changes you made may not be saved",
          &buttons,
          false,
        );
        1
      }

      fn on_reset_dialog_state(&self, browser: Option<&mut cef::Browser>) {
        if let Some(browser) = browser {
          close(browser.identifier());
        }
      }

      /// After an answer there is nothing left to close. This closes a dialog answered
      /// for the user, as through DevTools' `Page.handleJavaScriptDialog`
      fn on_dialog_closed(&self, browser: Option<&mut cef::Browser>) {
        if let Some(browser) = browser {
          close(browser.identifier());
        }
      }
    }
  }
}

pub(crate) fn handler() -> cef::JsdialogHandler {
  handler::JsDialogHandler::new()
}
