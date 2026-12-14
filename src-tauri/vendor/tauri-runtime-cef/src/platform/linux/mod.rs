// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

pub(crate) mod clipboard;
pub(crate) mod context_menu;
mod drag;
mod event_loop;
pub(crate) mod file_dialog;
mod ime;
pub(crate) mod js_dialog;
mod monitor;
mod taskbar;
mod utils;
pub(crate) mod view;
mod webview;
mod window;

pub(crate) use window::CefHost;
