// User settings, stored as YAML in ~/.config/make-your-choice/config.yaml.
//
// Every field has a default so configs written by any earlier version still load: crweul's
// originals, the legacy fork's (use_hard_lock, live_server_scanning, debug_beacon, …) and the
// current ones. Unknown keys are ignored; `use_hard_lock: true` migrates to the Enforced mode.
use crate::region::{ApplyMode, BlockMode};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Server status refresh choices, in seconds (30 s, 1, 2, 5 and 10 min).
pub const POLL_CHOICES: [u64; 5] = [30, 60, 120, 300, 600];
pub const DEFAULT_POLL_SECONDS: u64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SortMode {
    #[default]
    Default,
    Killer,
    Survivor,
    Ping,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UserSettings {
    pub apply_mode: ApplyMode,
    pub block_mode: BlockMode,
    pub last_launched_version: String,
    /// Optional: Steam (incl. Flatpak) and Heroic installs are found automatically.
    pub game_path: String,
    pub auto_update_check_paused_until: Option<String>,
    /// Closing the window hides it to the system tray instead of quitting.
    pub minimize_to_tray: bool,
    /// Notify when the preferred server goes offline -> online.
    pub notify_server_online: bool,
    /// Ticked regions, restored on launch.
    pub selected_regions: Vec<String>,
    /// The selection that is actually applied on disk (drives the Rules pill / pending marks).
    pub applied_regions: Vec<String>,
    /// Start at login (XDG autostart entry).
    pub auto_start: bool,
    /// How often server status is refreshed from Dead by Queue (one of POLL_CHOICES).
    pub poll_interval_seconds: u64,
    /// Capture packets only while Dead by Daylight is running.
    pub sniff_only_while_game_running: bool,
    pub theme: Theme,
    pub sort_mode: SortMode,
    /// Boot id (/proc/sys/kernel/random/boot_id) of the boot the Enforced firewall table was
    /// loaded in. nftables tables don't survive a reboot, so the lock is active only while this
    /// matches the current boot.
    pub firewall_lock_boot_id: Option<String>,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            apply_mode: ApplyMode::Gatekeep,
            block_mode: BlockMode::Both,
            last_launched_version: String::new(),
            game_path: String::new(),
            auto_update_check_paused_until: None,
            minimize_to_tray: true,
            notify_server_online: false,
            selected_regions: Vec::new(),
            applied_regions: Vec::new(),
            auto_start: false,
            poll_interval_seconds: DEFAULT_POLL_SECONDS,
            sniff_only_while_game_running: false,
            theme: Theme::System,
            sort_mode: SortMode::Default,
            firewall_lock_boot_id: None,
        }
    }
}

/// Labels for POLL_CHOICES, the same wording as the Windows app.
pub const POLL_LABELS: [&str; 5] = [
    "Every 30 seconds (default)",
    "Every minute",
    "Every 2 minutes",
    "Every 5 minutes",
    "Every 10 minutes",
];

/// Snap any stored interval (the legacy fork allowed free values >= 5 s) to the nearest choice;
/// a tie picks the longer interval, like the Windows app.
pub fn snap_poll_interval(seconds: u64) -> u64 {
    *POLL_CHOICES
        .iter()
        .min_by_key(|c| (c.abs_diff(seconds), std::cmp::Reverse(**c)))
        .unwrap_or(&DEFAULT_POLL_SECONDS)
}

impl UserSettings {
    pub fn config_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("make-your-choice")
    }

    pub fn config_file() -> PathBuf {
        Self::config_dir().join("config.yaml")
    }

    pub fn poll_interval(&self) -> u64 {
        snap_poll_interval(self.poll_interval_seconds)
    }

    pub fn load() -> Self {
        Self::load_from(&Self::config_file())
    }

    /// Never fails: a missing or empty file gives the defaults; an unreadable one is kept aside
    /// as config.yaml.invalid (so the next save doesn't silently destroy it) and defaults are used.
    pub fn load_from(path: &Path) -> Self {
        let Ok(content) = fs::read_to_string(path) else {
            return Self::default();
        };
        match Self::parse(&content) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("Settings: {e:#}; using defaults.");
                let _ = fs::rename(path, path.with_extension("yaml.invalid"));
                Self::default()
            }
        }
    }

    pub fn parse(content: &str) -> Result<Self> {
        if content.trim().is_empty() {
            return Ok(Self::default());
        }
        let mut s: UserSettings =
            serde_yaml::from_str(content).context("Failed to parse settings YAML")?;
        // Legacy: the hard region lock was a bool on top of Gatekeep; it is the Enforced mode now.
        if s.apply_mode == ApplyMode::Gatekeep
            && content.lines().any(|l| l.trim() == "use_hard_lock: true")
        {
            s.apply_mode = ApplyMode::Enforced;
        }
        s.poll_interval_seconds = snap_poll_interval(s.poll_interval_seconds);
        Ok(s)
    }

    /// Atomic save: write a temporary file, then rename it over the config, so a crash or a full
    /// disk can't leave a half-written config behind.
    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::config_file())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).with_context(|| format!("Failed to create {dir:?}"))?;
        }
        let yaml = serde_yaml::to_string(self).context("Failed to serialize settings")?;
        let tmp = path.with_extension("yaml.tmp");
        fs::write(&tmp, yaml).with_context(|| format!("Failed to write {tmp:?}"))?;
        fs::rename(&tmp, path).with_context(|| format!("Failed to replace {path:?}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults() {
        let s = UserSettings::default();
        assert_eq!(s.poll_interval_seconds, 30);
        assert!(!s.sniff_only_while_game_running);
        assert!(s.minimize_to_tray);
        assert_eq!(s.apply_mode, ApplyMode::Gatekeep);
        assert_eq!(UserSettings::parse("").unwrap().poll_interval_seconds, 30);
    }

    #[test]
    fn loads_crweul_v28_config() {
        let yaml = "apply_mode: Gatekeep\nblock_mode: OnlyPing\nmerge_unstable: true\n\
                    last_launched_version: v2.8\ngame_path: ''\nauto_update_check_paused_until: null\n";
        let s = UserSettings::parse(yaml).unwrap();
        assert_eq!(s.block_mode, BlockMode::OnlyPing);
        assert_eq!(s.last_launched_version, "v2.8");
        assert!(s.minimize_to_tray);
        assert!(!s.sniff_only_while_game_running);
    }

    #[test]
    fn loads_legacy_fork_config_and_migrates_hard_lock() {
        let yaml = "apply_mode: Gatekeep\nblock_mode: Both\nmerge_unstable: false\n\
                    last_launched_version: v3.0\ngame_path: /games/Dead by Daylight\n\
                    auto_update_check_paused_until: null\nuse_hard_lock: true\n\
                    poll_interval_seconds: 45\nlive_server_scanning: true\ndebug_beacon: false\n\
                    minimize_to_tray: false\nselected_regions:\n- US East (Ohio)\n";
        let s = UserSettings::parse(yaml).unwrap();
        assert_eq!(s.apply_mode, ApplyMode::Enforced);
        assert_eq!(s.poll_interval_seconds, 60, "45 snaps to the nearest choice, ties go longer");
        assert!(!s.minimize_to_tray);
        assert_eq!(s.selected_regions, vec!["US East (Ohio)".to_string()]);
    }

    #[test]
    fn snaps_poll_intervals() {
        assert_eq!(snap_poll_interval(5), 30);
        assert_eq!(snap_poll_interval(60), 60);
        assert_eq!(snap_poll_interval(90), 120, "a tie goes to the longer interval");
        assert_eq!(snap_poll_interval(200), 120);
        assert_eq!(snap_poll_interval(10_000), 600);
    }

    #[test]
    fn round_trips_and_sets_invalid_file_aside() {
        let dir = crate::testutil::temp_dir("settings");
        let path = dir.join("config.yaml");
        let mut s = UserSettings::default();
        s.sniff_only_while_game_running = true;
        s.poll_interval_seconds = 300;
        s.theme = Theme::Dark;
        s.save_to(&path).unwrap();
        let back = UserSettings::load_from(&path);
        assert!(back.sniff_only_while_game_running);
        assert_eq!(back.poll_interval_seconds, 300);
        assert_eq!(back.theme, Theme::Dark);

        std::fs::write(&path, "apply_mode: [not, valid").unwrap();
        let fallback = UserSettings::load_from(&path);
        assert_eq!(fallback.poll_interval_seconds, 30);
        assert!(path.with_extension("yaml.invalid").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
