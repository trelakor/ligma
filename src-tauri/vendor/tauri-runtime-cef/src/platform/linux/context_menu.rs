// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! A page's context menu, as a GTK menu on its view. Chromium has no toolkit to show one
//! with (`--ozone-platform=headless`)

use std::{
  cell::{Cell, RefCell},
  os::raw::c_int,
  rc::Rc,
};

use cef::{
  ImplBrowser, ImplContextMenuParams, ImplMenuModel, ImplRunContextMenuCallback,
  sys::{cef_event_flags_t, cef_menu_item_type_t},
};
use gtk::{gdk, gio, glib, prelude::*};

/// The prefix of the menu's actions, which are the popover's
const ACTIONS: &str = "menu";

/// A menu being shown. The callback is there until CEF has its answer
struct Shown {
  callback: RefCell<Option<cef::RunContextMenuCallback>>,
  popover: glib::WeakRef<gtk::PopoverMenu>,
}

/// A label with Chromium's mnemonics, `&File`, as GTK's, `_File`
fn label(label: &str) -> String {
  let mut converted = String::with_capacity(label.len());
  let mut chars = label.chars().peekable();
  while let Some(char) = chars.next() {
    match char {
      '&' if chars.peek() == Some(&'&') => {
        chars.next();
        converted.push('&');
      }
      '&' => converted.push('_'),
      '_' => converted.push_str("__"),
      char => converted.push(char),
    }
  }
  converted
}

/// An item's shortcut as GTK writes them, `<Control><Shift>i`, for the keys it is likely
/// to be, by their Windows key code
fn accelerator(model: &cef::MenuModel, index: usize) -> Option<String> {
  let (mut key, mut shift, mut ctrl, mut alt) = (0, 0, 0, 0);
  if model.accelerator_at(
    index,
    Some(&mut key),
    Some(&mut shift),
    Some(&mut ctrl),
    Some(&mut alt),
  ) == 0
  {
    return None;
  }
  let key = match key {
    0x30..=0x39 => char::from(key as u8).to_string(),
    0x41..=0x5A => char::from(key as u8).to_ascii_lowercase().to_string(),
    0x70..=0x87 => format!("F{}", key - 0x6F),
    _ => return None,
  };
  let modifier = |pressed: c_int, name: &'static str| if pressed != 0 { name } else { "" };
  Some(format!(
    "{}{}{}{key}",
    modifier(ctrl, "<Control>"),
    modifier(alt, "<Alt>"),
    modifier(shift, "<Shift>"),
  ))
}

/// CEF's menu as GTK's, with an action in `actions` for each item that is a command
fn menu(model: &cef::MenuModel, actions: &gio::SimpleActionGroup, shown: &Rc<Shown>) -> gio::Menu {
  let menu = gio::Menu::new();
  // A separator ends a section, which GTK draws one between
  let mut section = gio::Menu::new();
  for index in 0..model.count() {
    let kind = *model.type_at(index).as_ref();
    if kind == cef_menu_item_type_t::MENUITEMTYPE_SEPARATOR {
      if section.n_items() > 0 {
        menu.append_section(None, &section);
        section = gio::Menu::new();
      }
      continue;
    }
    if model.is_visible_at(index) == 0 {
      continue;
    }
    let item = gio::MenuItem::new(
      Some(&label(
        &cef::CefString::from(&model.label_at(index)).to_string(),
      )),
      None,
    );
    if kind == cef_menu_item_type_t::MENUITEMTYPE_SUBMENU {
      if let Some(submenu) = model.sub_menu_at(index) {
        item.set_submenu(Some(&self::menu(&submenu, actions, shown)));
        section.append_item(&item);
      }
      continue;
    }

    let name = format!("item{}", actions.list_actions().len());
    let checked = model.is_checked_at(index) != 0;
    // GTK draws an action with a boolean state as a check, and one whose state is the
    // item's target as a chosen radio
    let action = match kind {
      cef_menu_item_type_t::MENUITEMTYPE_CHECK => {
        gio::SimpleAction::new_stateful(&name, None, &checked.to_variant())
      }
      cef_menu_item_type_t::MENUITEMTYPE_RADIO => gio::SimpleAction::new_stateful(
        &name,
        Some(glib::VariantTy::STRING),
        &if checked { "on" } else { "off" }.to_variant(),
      ),
      _ => gio::SimpleAction::new(&name, None),
    };
    action.set_enabled(model.is_enabled_at(index) != 0);
    let command_id = model.command_id_at(index);
    let shown = shown.clone();
    action.connect_activate(move |_, _| {
      if let Some(callback) = shown.callback.take() {
        callback.cont(command_id, cef_event_flags_t::EVENTFLAG_NONE.into());
      }
      if let Some(popover) = shown.popover.upgrade() {
        popover.popdown();
      }
    });
    actions.add_action(&action);
    let target = (kind == cef_menu_item_type_t::MENUITEMTYPE_RADIO).then(|| "on".to_variant());
    item.set_action_and_target_value(Some(&format!("{ACTIONS}.{name}")), target.as_ref());
    if let Some(accelerator) = accelerator(model, index) {
      item.set_attribute_value("accel", Some(&accelerator.to_variant()));
    }
    section.append_item(&item);
  }
  if section.n_items() > 0 {
    menu.append_section(None, &section);
  }
  menu
}

/// Shows CEF's menu where the page was clicked, and answers CEF with the item chosen, or
/// that none was. Returns whether the menu is shown, as `run_context_menu` does
pub(crate) fn run(
  browser: Option<&mut cef::Browser>,
  params: Option<&mut cef::ContextMenuParams>,
  model: Option<&mut cef::MenuModel>,
  callback: Option<&mut cef::RunContextMenuCallback>,
) -> c_int {
  let (Some(browser), Some(params), Some(model), Some(callback)) =
    (browser, params, model, callback)
  else {
    return 0;
  };
  let Some(view) = super::view::find(browser.identifier()) else {
    return 0;
  };
  let shown = Rc::new(Shown {
    callback: RefCell::new(None),
    popover: glib::WeakRef::new(),
  });
  let actions = gio::SimpleActionGroup::new();
  let menu = menu(model, &actions, &shown);
  if menu.n_items() == 0 {
    return 0;
  }
  shown.callback.replace(Some(callback.clone()));

  // Submenus open beside the menu, as Chromium's. GTK's other way, sliding them into
  // the menu, resizes it, which takes its parent presenting it as it's allocated
  let popover = gtk::PopoverMenu::from_model_full(&menu, gtk::PopoverMenuFlags::NESTED);
  shown.popover.set(Some(&popover));
  popover.insert_action_group(ACTIONS, Some(&actions));
  popover.set_parent(&view);
  popover.set_has_arrow(false);
  popover.set_halign(gtk::Align::Start);
  popover.set_position(gtk::PositionType::Bottom);
  // The click in the view, whose DIPs are GTK's units
  popover.set_pointing_to(Some(&gdk::Rectangle::new(
    params.xcoord(),
    params.ycoord(),
    1,
    1,
  )));

  // A view must not be left with the popover when it goes
  let view_destroyed = view.connect_destroy(glib::clone!(
    #[weak]
    popover,
    move |_| popover.unparent()
  ));
  let view_destroyed = Rc::new(Cell::new(Some(view_destroyed)));
  let view = view.downgrade();
  popover.connect_closed(move |popover| {
    let popover = popover.clone();
    let shown = shown.clone();
    let view = view.clone();
    let view_destroyed = view_destroyed.clone();
    // GTK closes the menu before it activates the item chosen, so only after that is
    // the menu known to be dismissed
    glib::idle_add_local_once(move || {
      if let Some(callback) = shown.callback.take() {
        callback.cancel();
      }
      if let (Some(view), Some(view_destroyed)) = (view.upgrade(), view_destroyed.take()) {
        view.disconnect(view_destroyed);
      }
      if popover.parent().is_some() {
        popover.unparent();
      }
    });
  });
  popover.popup();
  1
}
