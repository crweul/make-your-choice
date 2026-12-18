//! User settings, stored as TOML in the config folder, plus the one-time import from v2.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::i18n::Lang;
use crate::plan::LastApply;
use crate::regions::Catalog;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    #[default]
    System,
    Slate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The regions ticked on Servers (applied or not).
    pub selected: Vec<String>,
    /// Strict mode: firewall rules on top of the hosts file.
    pub strict: bool,
    /// How the last Apply & Enable went; `None` after Disable.
    pub last_apply: Option<LastApply>,
    pub theme: Theme,
    pub accent: Accent,
    /// `None` means Automatic: the system language, falling back to English (US).
    pub language: Option<Lang>,
    pub start_with_system: bool,
    /// Closing the window keeps the app in the tray (the name is from v2).
    pub minimize_to_tray: bool,
    pub notify_online: bool,
    /// A game folder the user chose. `None` means found automatically.
    pub game_folder: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            selected: Vec::new(),
            strict: true,
            last_apply: None,
            theme: Theme::System,
            accent: Accent::System,
            language: None,
            start_with_system: false,
            minimize_to_tray: true,
            notify_online: true,
            game_folder: None,
        }
    }
}

impl Settings {
    /// Options' Restore defaults: resets preferences, keeps the selection and what is applied.
    pub fn restore_defaults(&mut self) {
        let keep = (std::mem::take(&mut self.selected), self.last_apply.take());
        *self = Settings { selected: keep.0, last_apply: keep.1, ..Settings::default() };
    }

    /// Reads settings. A missing file gives defaults; a broken one is set aside and gives defaults.
    pub fn load(path: &Path) -> Settings {
        let Ok(text) = fs::read_to_string(path) else { return Settings::default() };
        match toml::from_str::<Settings>(&text) {
            Ok(mut s) => {
                s.selected = Catalog::get().sanitize(&s.selected);
                s
            }
            Err(e) => {
                log::warn!("settings unreadable, using defaults: {e}");
                let _ = fs::rename(path, path.with_extension("toml.broken"));
                Settings::default()
            }
        }
    }

    /// Writes settings atomically.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, text)?;
        fs::rename(&tmp, path)
    }
}

/// v2's region names in its `SelectedRegions` list.
const V2_NAMES: [(&str, &str); 15] = [
    ("Europe (London)", "eu-west-2"),
    ("Europe (Ireland)", "eu-west-1"),
    ("Europe (Frankfurt am Main)", "eu-central-1"),
    ("US East (N. Virginia)", "us-east-1"),
    ("US East (Ohio)", "us-east-2"),
    ("US West (N. California)", "us-west-1"),
    ("US West (Oregon)", "us-west-2"),
    ("Canada (Central)", "ca-central-1"),
    ("South America (São Paulo)", "sa-east-1"),
    ("Asia Pacific (Tokyo)", "ap-northeast-1"),
    ("Asia Pacific (Seoul)", "ap-northeast-2"),
    ("Asia Pacific (Mumbai)", "ap-south-1"),
    ("Asia Pacific (Singapore)", "ap-southeast-1"),
    ("Asia Pacific (Hong Kong)", "ap-east-1"),
    ("Asia Pacific (Sydney)", "ap-southeast-2"),
];

/// Settings from v2's `config.yaml`. Only the keys v3 still has are read; Strict mode comes from
/// v2's Enforced mode (or its older hard-lock flag).
pub fn import_v2(yaml: &str) -> Settings {
    let mut s = Settings::default();
    let mut in_regions = false;
    let mut enforced = false;
    for raw in yaml.lines() {
        let line = raw.trim_end();
        if in_regions {
            if let Some(item) = line.trim_start().strip_prefix("- ") {
                let name = unquote(item.trim());
                if let Some((_, code)) = V2_NAMES.iter().find(|(n, _)| *n == name) {
                    s.selected.push((*code).to_owned());
                }
                continue;
            }
            if line.starts_with(' ') && line.trim().is_empty() {
                continue;
            }
            in_regions = false;
        }
        let Some((key, value)) = line.split_once(':') else { continue };
        let value = unquote(value.trim());
        match key.trim() {
            "SelectedRegions" => in_regions = value.is_empty(),
            "ApplyMode" => enforced |= value.eq_ignore_ascii_case("Enforced"),
            "UseHardRegionLock" => enforced |= value.eq_ignore_ascii_case("true"),
            "Theme" => {
                s.theme = match value.to_ascii_lowercase().as_str() {
                    "light" => Theme::Light,
                    "dark" => Theme::Dark,
                    _ => s.theme,
                }
            }
            "DarkMode" if value.eq_ignore_ascii_case("true") && s.theme == Theme::System => s.theme = Theme::Dark,
            "MinimizeToTray" => s.minimize_to_tray = !value.eq_ignore_ascii_case("false"),
            "NotifyServerOnline" => s.notify_online = value.eq_ignore_ascii_case("true"),
            "StartWithWindows" => s.start_with_system = value.eq_ignore_ascii_case("true"),
            "GamePath" if !value.is_empty() && value != "~" && value != "null" => {
                s.game_folder = Some(PathBuf::from(value))
            }
            _ => {}
        }
    }
    s.strict = enforced || s.strict;
    s.selected = Catalog::get().sanitize(&s.selected);
    s
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        s[1..s.len() - 1].replace("''", "'")
    } else if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s[1..s.len() - 1].replace("\\\\", "\\").replace("\\\"", "\"")
    } else {
        s.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_toml() {
        let path = std::env::temp_dir().join(format!("myc-settings-{}.toml", std::process::id()));
        let s = Settings {
            selected: vec!["eu-west-2".into()],
            language: Some(Lang::De),
            last_apply: Some(LastApply { strict: true, game_found: true }),
            ..Settings::default()
        };
        s.save(&path).expect("save");
        assert_eq!(Settings::load(&path), s);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn broken_files_fall_back_to_defaults() {
        let path = std::env::temp_dir().join(format!("myc-broken-{}.toml", std::process::id()));
        fs::write(&path, "strict = \"maybe\"").expect("write");
        assert_eq!(Settings::load(&path), Settings::default());
        let _ = fs::remove_file(path.with_extension("toml.broken"));
    }

    #[test]
    fn imports_a_v2_config() {
        let yaml = "ApplyMode: Enforced\nBlockMode: Both\nGamePath: 'C:\\Program Files (x86)\\Steam\\steamapps\\common\\Dead by Daylight'\nAutoUpdateCheckPausedUntil: \nDarkMode: false\nTheme: Dark\nMinimizeToTray: false\nNotifyServerOnline: true\nStartWithWindows: true\nSelectedRegions:\n- Europe (London)\n- Europe (Frankfurt am Main)\n- Nowhere (Gone)\n";
        let s = import_v2(yaml);
        assert_eq!(s.selected, vec!["eu-west-2", "eu-central-1"]);
        assert!(s.strict);
        assert_eq!(s.theme, Theme::Dark);
        assert!(!s.minimize_to_tray);
        assert!(s.notify_online);
        assert!(s.start_with_system);
        assert_eq!(
            s.game_folder,
            Some(PathBuf::from("C:\\Program Files (x86)\\Steam\\steamapps\\common\\Dead by Daylight"))
        );
    }

    #[test]
    fn restore_defaults_keeps_the_selection() {
        let mut s =
            Settings { selected: vec!["eu-west-2".into()], strict: false, theme: Theme::Dark, ..Settings::default() };
        s.restore_defaults();
        assert_eq!(s.selected, vec!["eu-west-2"]);
        assert!(s.strict);
        assert_eq!(s.theme, Theme::System);
    }
}
