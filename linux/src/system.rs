// Process-level plumbing: privileges, start at login, opening links.
use std::path::{Path, PathBuf};
use std::process::Command;

const CAP_DAC_OVERRIDE: u32 = 1;
const CAP_NET_RAW: u32 = 13;
/// Set on the relaunch after granting capabilities, so a filesystem that ignores them (nosuid
/// mounts, no xattr support) can't cause an endless prompt-and-relaunch loop.
const RELAUNCH_ENV: &str = "MYC_CAPS_RELAUNCHED";
pub const SETCAP_ARGS: &str = "cap_net_raw,cap_dac_override+ep";

pub fn is_root() -> bool {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() == 0 }
}

/// The effective capability mask from a /proc/<pid>/status text.
pub fn parse_cap_eff(status: &str) -> Option<u64> {
    status
        .lines()
        .find_map(|l| l.strip_prefix("CapEff:"))
        .and_then(|v| u64::from_str_radix(v.trim(), 16).ok())
}

pub fn caps_sufficient(cap_eff: u64) -> bool {
    cap_eff & (1 << CAP_NET_RAW) != 0 && cap_eff & (1 << CAP_DAC_OVERRIDE) != 0
}

/// Whether this process can write /etc/hosts and capture packets.
pub fn has_required_caps() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| parse_cap_eff(&s))
        .map(caps_sufficient)
        .unwrap_or(false)
}

pub enum CapsOutcome {
    /// Capabilities are in place; carry on.
    Ready,
    /// They were just granted and a new instance was started; this one should exit.
    Relaunched,
    /// Not granted (cancelled, no pkexec, or ignored by the filesystem): run with limited
    /// features and explain why.
    Missing(String),
}

/// Resolve an admin binary that lives in /usr/sbin or /sbin on Debian/Ubuntu (which pkexec's
/// default PATH may omit) and /usr/bin on Arch/Fedora.
pub fn find_admin_bin(name: &str) -> String {
    for dir in ["/usr/sbin", "/sbin", "/usr/bin"] {
        let candidate = Path::new(dir).join(name);
        if candidate.is_file() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    name.to_string()
}

/// Make sure the binary holds the file capabilities it needs (one pkexec prompt on first run, or
/// after an update replaced the binary), then relaunch with the same arguments.
pub fn ensure_capabilities() -> CapsOutcome {
    if has_required_caps() {
        return CapsOutcome::Ready;
    }
    let Ok(exe) = std::env::current_exe() else {
        return CapsOutcome::Missing("The program's own path could not be determined.".into());
    };
    if std::env::var_os(RELAUNCH_ENV).is_some() {
        return CapsOutcome::Missing(format!(
            "The permissions were granted but did not take effect. The filesystem holding {} may \
             not support file capabilities (nosuid mount?). Move the program to e.g. ~/.local/bin.",
            exe.display()
        ));
    }
    let setcap = find_admin_bin("setcap");
    match Command::new("pkexec").arg(&setcap).arg(SETCAP_ARGS).arg(&exe).status() {
        Ok(s) if s.success() => {
            let relaunched = Command::new(&exe)
                .args(std::env::args_os().skip(1))
                .env(RELAUNCH_ENV, "1")
                .spawn()
                .is_ok();
            if relaunched {
                CapsOutcome::Relaunched
            } else {
                CapsOutcome::Missing("The program could not be restarted.".into())
            }
        }
        Ok(_) => CapsOutcome::Missing("Permission was not granted.".into()),
        Err(e) => CapsOutcome::Missing(format!("pkexec could not be run ({e}).")),
    }
}

/// Text explaining how to grant the capabilities by hand.
pub fn manual_caps_hint() -> String {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "make-your-choice".into());
    format!("sudo setcap {SETCAP_ARGS} \"{exe}\"")
}

fn autostart_file() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("autostart").join("make-your-choice.desktop")
}

/// Desktop-entry Exec value for `exe` (quoted per the spec when needed).
pub fn exec_line(exe: &Path) -> String {
    let s = exe.display().to_string();
    if s.chars().any(|c| c.is_whitespace() || "\"'\\$`".contains(c)) {
        let escaped: String = s
            .chars()
            .flat_map(|c| if "\"`$\\".contains(c) { vec!['\\', c] } else { vec![c] })
            .collect();
        format!("\"{escaped}\" --autostart")
    } else {
        format!("{s} --autostart")
    }
}

fn autostart_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Make Your Choice\nComment=Dead by Daylight server region selector\n\
         Exec={}\nIcon=make-your-choice\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        exec_line(exe)
    )
}

/// Create or remove the XDG autostart entry. Rewritten when the program moved, so an entry that
/// points at an old location heals itself on the next launch.
pub fn set_auto_start(enable: bool) -> std::io::Result<()> {
    let file = autostart_file();
    if !enable {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let exe = std::env::current_exe()?;
    let entry = autostart_entry(&exe);
    if std::fs::read_to_string(&file).ok().as_deref() == Some(entry.as_str()) {
        return Ok(());
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&file, entry)
}

pub fn open_url(url: &str) {
    if let Err(e) = open::that_detached(url) {
        eprintln!("Could not open {url}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_effective_capabilities() {
        let status = "Name:\tmake-your-choice\nCapInh:\t0000000000000000\nCapPrm:\t0000000000002002\nCapEff:\t0000000000002002\n";
        let eff = parse_cap_eff(status).unwrap();
        assert!(caps_sufficient(eff));
        assert!(!caps_sufficient(1 << CAP_NET_RAW));
        assert!(caps_sufficient(0x000001ffffffffff), "root");
        assert_eq!(parse_cap_eff("Name:\tx\n"), None);
    }

    #[test]
    fn autostart_exec_is_quoted_when_needed() {
        assert_eq!(exec_line(Path::new("/usr/bin/make-your-choice")), "/usr/bin/make-your-choice --autostart");
        assert_eq!(
            exec_line(Path::new("/home/p/My Apps/make-your-choice")),
            "\"/home/p/My Apps/make-your-choice\" --autostart"
        );
    }
}
