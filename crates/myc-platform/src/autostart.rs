//! Start with Windows / start on login.
//!
//! Windows: a scheduled task at logon with the highest run level, so the elevated app starts
//! without a UAC prompt (same task as v2). Linux: an XDG autostart entry.

use std::io;
use std::path::PathBuf;

/// The executable to start: the AppImage itself when running from one.
pub fn launch_path() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        return Some(PathBuf::from(appimage));
    }
    std::env::current_exe().ok()
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::windows::hidden_command;

    const TASK: &str = "MakeYourChoice AutoStart";

    pub fn set(enabled: bool) -> io::Result<()> {
        let mut cmd = hidden_command("schtasks");
        if enabled {
            let exe = launch_path().ok_or_else(|| io::Error::other("no executable path"))?;
            cmd.args(["/create", "/tn", TASK, "/tr"])
                .arg(format!("\"{}\" --autostart", exe.display()))
                .args(["/sc", "onlogon", "/rl", "highest", "/f"]);
        } else {
            if !is_enabled() {
                return Ok(());
            }
            cmd.args(["/delete", "/tn", TASK, "/f"]);
        }
        let out = cmd.output()?;
        if out.status.success() {
            Ok(())
        } else {
            Err(io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_owned()))
        }
    }

    fn query() -> Option<String> {
        let out = hidden_command("schtasks").args(["/query", "/tn", TASK, "/fo", "list", "/v"]).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn is_enabled() -> bool {
        query().is_some()
    }

    /// Re-points the task when the app was moved (or updated to a new file name).
    pub fn refresh_if_stale() {
        let (Some(listing), Some(exe)) = (query(), launch_path()) else { return };
        if !listing.to_lowercase().contains(&exe.display().to_string().to_lowercase()) {
            let _ = set(true);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    use std::fs;

    fn entry() -> PathBuf {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
        config.join("autostart").join("make-your-choice.desktop")
    }

    fn quote(path: &std::path::Path) -> String {
        let s = path.to_string_lossy();
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$"))
    }

    pub fn set(enabled: bool) -> io::Result<()> {
        let path = entry();
        if !enabled {
            return match fs::remove_file(&path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let exe = launch_path().ok_or_else(|| io::Error::other("no executable path"))?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(
            &path,
            format!(
                "[Desktop Entry]\nType=Application\nName=Make Your Choice\nExec={} --autostart\nIcon=make-your-choice\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
                quote(&exe)
            ),
        )
    }

    pub fn is_enabled() -> bool {
        entry().is_file()
    }

    pub fn refresh_if_stale() {
        let (Ok(text), Some(exe)) = (fs::read_to_string(entry()), launch_path()) else { return };
        if !text.contains(&quote(&exe)) {
            let _ = set(true);
        }
    }
}

pub use imp::{is_enabled, refresh_if_stale, set};
