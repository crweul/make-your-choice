//! The Make Your Choice app: the Slint window and tray, and the controller that drives them.

/// Code generated from the .slint files and lang/en.toml (not held to this crate's lints).
#[allow(clippy::all, clippy::unwrap_used, clippy::todo, missing_docs)]
mod generated {
    slint::include_modules!();
    include!(concat!(env!("OUT_DIR"), "/tx.rs"));
}
pub use generated::*;

pub mod accent;
pub mod avatars;
pub mod cli;
mod controller;
mod corners;
pub mod fonts;
pub mod gamefiles;
mod languages;
mod letterforms;
mod licenses;
mod logging;
pub mod model;
pub mod news;
pub mod splash;
pub mod updater;
pub mod view;

pub use controller::run as run_gui;
