// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod app;
pub mod artifacts;
pub mod client;
pub mod components;
pub mod connection;
pub mod cycle;
pub mod cycles;
pub mod document;
pub mod error;
mod fonts;
pub mod history;
mod keymap;
pub mod library;
pub mod native_session;
pub mod notifications;
mod organization;
pub mod plots;
pub mod route;
#[path = "settings.rs"]
pub mod settings;
#[path = "settings/mod.rs"]
pub mod settings_page;
pub mod shell;
pub mod state;
mod theme;
mod touch;

pub use app::run;
pub use dokime_runtime::paths;
pub mod parameters;

pub mod updates;

mod usage;

#[cfg(test)]
pub(crate) mod testing;
