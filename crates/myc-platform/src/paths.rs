//! Where the app keeps its files.
//!
//! Windows: settings in `%APPDATA%\MakeYourChoice` (next to v2's `config.yaml`); match history,
//! cache and logs in `%LOCALAPPDATA%\MakeYourChoice`, which stays on this PC. Linux: the XDG
//! config, data, cache and state folders.

use std::env;
use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct Paths {
    pub config: PathBuf,
    /// Data that stays on this PC: not roamed, not cache.
    pub data: PathBuf,
    pub cache: PathBuf,
    pub logs: PathBuf,
}

impl Paths {
    pub fn settings_file(&self) -> PathBuf {
        self.config.join("settings.toml")
    }

    /// v2's settings, imported once on first run.
    pub fn v2_config(&self) -> PathBuf {
        self.config.join("config.yaml")
    }

    /// The splash screens to pick from: the game's own over time, and yours.
    pub fn splash_library(&self) -> PathBuf {
        self.data.join("Splash screens")
    }

    /// Official splash screens, downloaded from GitHub.
    pub fn splash_presets(&self) -> PathBuf {
        self.data.join("Splash presets")
    }

    pub fn match_history(&self) -> PathBuf {
        self.data.join("matches.json")
    }

    pub fn ranges_cache(&self) -> PathBuf {
        self.cache.join("ip-ranges.json")
    }

    pub fn credits_cache(&self) -> PathBuf {
        self.cache.join("credits.json")
    }

    /// Dead by Daylight's newest announcements on Steam and their pictures, for the sidebar.
    pub fn news_cache(&self) -> PathBuf {
        self.cache.join("news")
    }

    pub fn log_file(&self) -> PathBuf {
        self.logs.join("make-your-choice.log")
    }
}

pub fn paths() -> &'static Paths {
    static PATHS: OnceLock<Paths> = OnceLock::new();
    PATHS.get_or_init(compute)
}

#[cfg(windows)]
fn compute() -> Paths {
    let roaming = env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(env::temp_dir);
    let local = env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| roaming.clone());
    let local = local.join("MakeYourChoice");
    Paths {
        config: roaming.join("MakeYourChoice"),
        data: local.clone(),
        cache: local.join("Cache"),
        logs: local.join("Logs"),
    }
}

#[cfg(not(windows))]
fn compute() -> Paths {
    let home = env::var_os("HOME").map(PathBuf::from).unwrap_or_else(env::temp_dir);
    let xdg = |var: &str, fallback: &str| {
        env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(fallback))
    };
    Paths {
        config: xdg("XDG_CONFIG_HOME", ".config").join("make-your-choice"),
        data: xdg("XDG_DATA_HOME", ".local/share").join("make-your-choice"),
        cache: xdg("XDG_CACHE_HOME", ".cache").join("make-your-choice"),
        logs: xdg("XDG_STATE_HOME", ".local/state").join("make-your-choice"),
    }
}
