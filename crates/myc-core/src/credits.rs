//! About page credits.
//!
//! People are stored by GitHub user ID, never by username: a login can change, an ID can't. The
//! app looks up each ID's current login and display name, and keeps the last result for offline use.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Error, Result, net};

/// Kaii, the creator and maintainer.
pub const CREATOR_ID: u64 = 109_703_063;

/// Special thanks, in display order.
pub const THANKS_IDS: [u64; 2] = [191_955_932, 262_576_206];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub id: u64,
    pub login: String,
    pub name: Option<String>,
}

impl Person {
    /// The GitHub display name, or the username when there is none.
    pub fn display_name(&self) -> &str {
        self.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&self.login)
    }

    /// "@login", shown under the name unless it would just repeat it.
    pub fn handle(&self) -> Option<String> {
        (!self.display_name().eq_ignore_ascii_case(&self.login)).then(|| format!("@{}", self.login))
    }

    pub fn profile_url(&self) -> String {
        format!("https://github.com/{}", self.login)
    }

    pub fn initial(&self) -> String {
        self.display_name().chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default()
    }
}

/// Looks up one user by ID.
/// The profile picture, by user ID so it keeps working after a username change.
pub fn avatar_url(id: u64) -> String {
    format!("https://avatars.githubusercontent.com/u/{id}?s=128&v=4")
}

/// Downloads the profile picture (PNG or JPEG bytes).
pub fn fetch_avatar(id: u64) -> Result<Vec<u8>> {
    net::download(&avatar_url(id), 1024 * 1024, &mut |_, _| {})
}

pub fn fetch(id: u64) -> Result<Person> {
    let text = net::get_text_with(
        &format!("https://api.github.com/user/{id}"),
        &[("Accept", "application/vnd.github+json")],
        256 * 1024,
    )?;
    let v: Value = serde_json::from_str(&text).map_err(|e| Error::parse("GitHub user", e))?;
    let login = v.get("login").and_then(Value::as_str).ok_or_else(|| Error::parse("GitHub user", "no login"))?;
    Ok(Person { id, login: login.to_owned(), name: v.get("name").and_then(Value::as_str).map(str::to_owned) })
}

/// The cached people, keyed by ID.
pub fn load_cache(path: &Path) -> BTreeMap<u64, Person> {
    fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<Person>>(&t).ok())
        .map(|v| v.into_iter().map(|p| (p.id, p)).collect())
        .unwrap_or_default()
}

pub fn save_cache(path: &Path, people: &BTreeMap<u64, Person>) {
    let list: Vec<&Person> = people.values().collect();
    if let Ok(text) = serde_json::to_string_pretty(&list) {
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(path, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_fall_back_to_the_login() {
        let named = Person { id: 1, login: "crweul".into(), name: Some("Kaii".into()) };
        assert_eq!(named.display_name(), "Kaii");
        assert_eq!(named.handle().as_deref(), Some("@crweul"));
        assert_eq!(named.initial(), "K");
        let plain = Person { id: 2, login: "snoggles".into(), name: Some("  ".into()) };
        assert_eq!(plain.display_name(), "snoggles");
        assert_eq!(plain.handle(), None);
        let same = Person { id: 3, login: "snoggles".into(), name: Some("Snoggles".into()) };
        assert_eq!(same.handle(), None);
    }
}
