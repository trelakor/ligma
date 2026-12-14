// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! The file chooser of a page, as GTK's, which is the desktop's own through its portal.
//! Chromium has no toolkit to show one with (`--ozone-platform=headless`)

use std::path::Path;

use cef::{
  ImplBrowser, ImplFileDialogCallback,
  sys::{cef_file_dialog_mode_t, cef_string_list_size, cef_string_list_value},
};
use gtk::{gio, glib, prelude::*};

/// The strings of a list CEF lends to a handler, keeping the empty ones, as the lists of
/// a file dialog go by index
fn strings(list: Option<&mut cef::CefStringList>) -> Vec<String> {
  let Some(list) = list else {
    return Vec::new();
  };
  let list: *mut cef::sys::_cef_string_list_t = list.into();
  if list.is_null() {
    return Vec::new();
  }
  // SAFETY: the list is CEF's for the length of the handler's call, and each value is
  // a copy, freed here
  unsafe {
    (0..cef_string_list_size(list))
      .map(|index| {
        let mut value: cef::sys::cef_string_t = std::mem::zeroed();
        if cef_string_list_value(list, index, &mut value) == 0 {
          return String::new();
        }
        let string = cef::CefString::from(std::ptr::from_ref(&value)).to_string();
        if let Some(free) = value.dtor {
          free(value.str_);
        }
        string
      })
      .collect()
  }
}

/// Adds what a page accepts to a filter, a MIME type or an extension like `.png`, by the
/// extensions Chromium knows for it (`.png;.jpg`) if any. Returns how to show it
fn accept(filter: &gtk::FileFilter, accept: &str, extensions: &str) -> String {
  let extensions: Vec<&str> = extensions
    .split(';')
    .filter(|extension| !extension.is_empty())
    .collect();
  if !extensions.is_empty() {
    for extension in &extensions {
      filter.add_suffix(extension.trim_start_matches('.'));
    }
    return extensions
      .iter()
      .map(|extension| format!("*{extension}"))
      .collect::<Vec<_>>()
      .join(", ");
  }
  match accept.strip_prefix('.') {
    Some(extension) => {
      filter.add_suffix(extension);
      format!("*{accept}")
    }
    None => {
      filter.add_mime_type(accept);
      accept.to_string()
    }
  }
}

/// GTK's filters for what a page accepts, each with the extensions and the description
/// Chromium has for it, which are lists of the same length
fn filters(
  accepted: &[String],
  extensions: &[String],
  descriptions: &[String],
  with_all_accepted: bool,
) -> Option<gio::ListStore> {
  let accepted: Vec<(usize, &String)> = accepted
    .iter()
    .enumerate()
    .filter(|(_, accepted)| !accepted.is_empty())
    .collect();
  if accepted.is_empty() {
    return None;
  }
  let extensions = |index: usize| extensions.get(index).map_or("", String::as_str);
  let list = gio::ListStore::new::<gtk::FileFilter>();
  // What a page accepts is often a filter an extension, so opening starts on all of
  // them together, as with Chromium's "Custom Files"
  if with_all_accepted && accepted.len() > 1 {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Supported Files"));
    for (index, accepted) in &accepted {
      accept(&filter, accepted, extensions(*index));
    }
    list.append(&filter);
  }
  for (index, accepted) in &accepted {
    let filter = gtk::FileFilter::new();
    let shown = accept(&filter, accepted, extensions(*index));
    let name = match descriptions
      .get(*index)
      .filter(|description| !description.is_empty())
    {
      Some(description) => format!("{description} ({shown})"),
      None => shown,
    };
    filter.set_name(Some(&name));
    list.append(&filter);
  }
  let all = gtk::FileFilter::new();
  all.set_name(Some("All Files"));
  all.add_pattern("*");
  list.append(&all);
  Some(list)
}

/// The window a browser's view is in, for its dialogs to be over
pub(super) fn window_of(browser_id: i32) -> Option<gtk::Window> {
  super::view::find(browser_id)
    .and_then(|view| view.root())
    .and_downcast::<gtk::Window>()
}

fn finish(callback: &cef::FileDialogCallback, files: impl IntoIterator<Item = gio::File>) {
  let mut paths = cef::CefStringList::new();
  let mut any = false;
  for path in files.into_iter().filter_map(|file| file.path()) {
    any |= paths.append(&path.to_string_lossy());
  }
  if any {
    callback.cont(Some(&mut paths));
  } else {
    callback.cancel();
  }
}

mod handler {
  use super::*;
  use cef::*;

  wrap_dialog_handler! {
    pub(super) struct FileDialogHandler;

    impl DialogHandler {
      fn on_file_dialog(
        &self,
        browser: Option<&mut cef::Browser>,
        mode: cef::FileDialogMode,
        title: Option<&cef::CefString>,
        default_file_path: Option<&cef::CefString>,
        accept_filters: Option<&mut cef::CefStringList>,
        accept_extensions: Option<&mut cef::CefStringList>,
        accept_descriptions: Option<&mut cef::CefStringList>,
        callback: Option<&mut cef::FileDialogCallback>,
      ) -> std::os::raw::c_int {
        let Some(callback) = callback.map(|callback| callback.clone()) else {
          return 0;
        };
        let mode = *mode.as_ref();
        let save = mode == cef_file_dialog_mode_t::FILE_DIALOG_SAVE;
        let folder = mode == cef_file_dialog_mode_t::FILE_DIALOG_OPEN_FOLDER;
        let dialog = gtk::FileDialog::new();
        dialog.set_modal(true);
        if let Some(title) = title.map(|title| title.to_string()).filter(|title| !title.is_empty()) {
          dialog.set_title(&title);
        }

        // A folder, a file in one, or only the name to save as
        let default_path = default_file_path.map(|path| path.to_string()).unwrap_or_default();
        if !default_path.is_empty() {
          let path = Path::new(&default_path);
          if path.is_dir() {
            dialog.set_initial_folder(Some(&gio::File::for_path(path)));
          } else if !save && !folder && path.is_file() {
            dialog.set_initial_file(Some(&gio::File::for_path(path)));
          } else {
            if let Some(parent) = path.parent().filter(|parent| parent.is_dir()) {
              dialog.set_initial_folder(Some(&gio::File::for_path(parent)));
            }
            if let Some(name) = path.file_name().filter(|_| save) {
              dialog.set_initial_name(Some(&name.to_string_lossy()));
            }
          }
        }

        let filters = filters(
          &strings(accept_filters),
          &strings(accept_extensions),
          &strings(accept_descriptions),
          !save,
        )
        .filter(|_| !folder);
        if let Some(filters) = &filters {
          dialog.set_default_filter(filters.item(0).and_downcast_ref::<gtk::FileFilter>());
          dialog.set_filters(Some(filters));
        }

        let window = browser.and_then(|browser| window_of(browser.identifier()));
        let window = window.as_ref();
        let cancellable = gio::Cancellable::NONE;
        if mode == cef_file_dialog_mode_t::FILE_DIALOG_OPEN_MULTIPLE {
          dialog.open_multiple(window, cancellable, move |files| {
            let files: Vec<gio::File> = files
              .map(|files| files.iter::<gio::File>().flatten().collect())
              .unwrap_or_default();
            finish(&callback, files);
          });
          return 1;
        }
        let chosen = move |file: Result<gio::File, glib::Error>| finish(&callback, file.ok());
        if folder {
          dialog.select_folder(window, cancellable, chosen);
        } else if save {
          dialog.save(window, cancellable, chosen);
        } else {
          dialog.open(window, cancellable, chosen);
        }
        1
      }
    }
  }
}

pub(crate) fn handler() -> cef::DialogHandler {
  handler::FileDialogHandler::new()
}
