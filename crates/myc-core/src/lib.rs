//! Platform-independent logic for Make Your Choice.
//!
//! Nothing in this crate changes the system. It computes what the hosts file and firewall should
//! contain, parses what they do contain, and talks to the public web services the app uses. The
//! `myc-platform` crate applies the results.

pub mod aws;
pub mod credits;
pub mod dbq;
pub mod dns;
pub mod error;
pub mod format;
pub mod game;
pub mod hosts;
pub mod i18n;
pub mod matches;
pub mod net;
pub mod news;
pub mod plan;
pub mod probe;
pub mod regions;
pub mod reverse;
pub mod settings;
pub mod sniff;
pub mod splashes;
pub mod update;

pub use error::{Error, Result};

/// The app version, from the workspace manifest (always three numbers: `3.0.0`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The app version as people see it: `3.0`, or `3.0.1` when there is a third number.
pub fn version_shown() -> String {
    update::parse_tag(VERSION).map(|v| update::short(&v)).unwrap_or_else(|| VERSION.to_owned())
}

/// Where the source lives. Shown in the UI and used for release notes links.
pub const REPO_URL: &str = "https://github.com/crweul/make-your-choice";

/// The Discord invite shown on Misc.
pub const DISCORD_URL: &str = "https://discord.gg/xEMyAA8gn8";
