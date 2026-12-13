// The Make Your Choice section of /etc/hosts.
//
// Everything the app writes sits between two marker lines; nothing outside them is touched except
// by the explicit conflict clean-up and the reset. Writing needs CAP_DAC_OVERRIDE (granted to the
// binary on first launch) and keeps a copy of the previous file as /etc/hosts.bak.
use crate::region::{self, BlockMode};
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

pub const SECTION_MARKER: &str = "# --+ Make Your Choice +--";
const SYSTEM_HOSTS: &str = "/etc/hosts";

pub struct HostsFile {
    path: PathBuf,
}

/// (start of the first marker, end of the second marker) when both are present.
fn section_bounds(text: &str) -> (Option<usize>, Option<usize>) {
    let Some(first) = text.find(SECTION_MARKER) else { return (None, None) };
    let after = first + SECTION_MARKER.len();
    let second = text[after..].find(SECTION_MARKER).map(|p| after + p + SECTION_MARKER.len());
    (Some(first), second)
}

/// `original` with its Make Your Choice section replaced by `inner` (removed when empty).
pub fn with_section(original: &str, inner: &str) -> String {
    let wrapped = if inner.trim().is_empty() {
        String::new()
    } else {
        let nl = if inner.ends_with('\n') { "" } else { "\n" };
        format!("{SECTION_MARKER}\n{inner}{nl}{SECTION_MARKER}\n")
    };
    match section_bounds(original) {
        (Some(f), Some(l)) => {
            let rest = original[l..].strip_prefix('\n').unwrap_or(&original[l..]);
            format!("{}{wrapped}{rest}", &original[..f])
        }
        // Only one marker (hand-edited or cut short): replace from it to the end.
        (Some(f), None) => format!("{}{wrapped}", &original[..f]),
        (None, _) if wrapped.is_empty() => original.to_string(),
        (None, _) => {
            let sep = if original.is_empty() || original.ends_with("\n\n") {
                ""
            } else if original.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            format!("{original}{sep}{wrapped}")
        }
    }
}

fn host_entries(line: &str) -> Option<(&str, impl Iterator<Item = &str>)> {
    let line = line.split('#').next()?.trim();
    let mut parts = line.split_whitespace();
    let ip = parts.next()?;
    Some((ip, parts))
}

/// The Gatekeep section: allowed regions' endpoints commented out, every other region's blocked
/// (scoped by `block_mode`), and the regions DBD doesn't use always blocked.
pub fn gatekeep_section(allowed: &HashSet<&str>, block_mode: BlockMode, discord: &str) -> String {
    let mut s = String::new();
    s.push_str("# Edited by Make Your Choice (DbD Server Selector)\n");
    s.push_str("# Unselected servers are blocked (Gatekeep Mode); selected servers are commented out.\n");
    s.push_str(&format!("# Need help? Discord: {discord}\n\n"));
    for r in region::selectable() {
        let allow = allowed.contains(r.name);
        for (i, host) in r.hosts.iter().enumerate() {
            let is_ping = i == 1;
            let include = match block_mode {
                BlockMode::Both => true,
                BlockMode::OnlyPing => is_ping,
                BlockMode::OnlyService => !is_ping,
            };
            if include {
                s.push_str(&format!("{:9} {host}\n", if allow { "#" } else { "0.0.0.0" }));
            }
        }
        s.push('\n');
    }
    push_always_blocked(&mut s);
    s
}

/// The Universal Redirect section: every region's endpoints point at the chosen region's IPs.
pub fn redirect_section(service_ip: &str, ping_ip: &str, discord: &str) -> String {
    let mut s = String::new();
    s.push_str("# Edited by Make Your Choice (DbD Server Selector)\n");
    s.push_str("# Universal Redirect mode: redirect all GameLift endpoints to selected region\n");
    s.push_str(&format!("# Need help? Discord: {discord}\n\n"));
    for r in region::selectable() {
        s.push_str(&format!("{service_ip} {}\n{ping_ip} {}\n\n", r.hosts[0], r.hosts[1]));
    }
    push_always_blocked(&mut s);
    s
}

fn push_always_blocked(s: &mut String) {
    for r in region::ALL.iter().filter(|r| !r.is_selectable()) {
        for host in r.hosts {
            s.push_str(&format!("0.0.0.0 {host}\n"));
        }
        s.push('\n');
    }
}

/// Every endpoint the app manages, lowercase.
pub fn managed_hostnames() -> HashSet<String> {
    region::ALL.iter().flat_map(|r| r.hosts).map(|h| h.to_ascii_lowercase()).collect()
}

/// Lines outside our section that map one of the game's endpoints (they would override ours).
pub fn find_conflicts(text: &str, managed: &HashSet<String>) -> Vec<String> {
    let outside = match section_bounds(text) {
        (Some(f), Some(l)) => format!("{}{}", &text[..f], &text[l..]),
        (Some(f), None) => text[..f].to_string(),
        (None, _) => text.to_string(),
    };
    let mut out: Vec<String> = Vec::new();
    for line in outside.lines() {
        let Some((_, mut hosts)) = host_entries(line) else { continue };
        if hosts.any(|h| managed.contains(&h.to_ascii_lowercase())) {
            let t = line.trim().to_string();
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out
}

/// `text` without the given lines (matched trimmed).
pub fn without_lines(text: &str, lines: &[String]) -> String {
    let drop: HashSet<&str> = lines.iter().map(|l| l.trim()).collect();
    let mut out: String = text
        .lines()
        .filter(|l| !drop.contains(l.trim()))
        .collect::<Vec<_>>()
        .join("\n");
    if text.ends_with('\n') {
        out.push('\n');
    }
    out
}

impl HostsFile {
    pub fn system() -> Self {
        Self { path: PathBuf::from(SYSTEM_HOSTS) }
    }

    #[cfg(test)]
    pub fn at(path: &Path) -> Self {
        Self { path: path.to_path_buf() }
    }

    pub fn read(&self) -> String {
        std::fs::read_to_string(&self.path).unwrap_or_default()
    }

    /// Replace the whole file (in place, so its owner, mode and SELinux label are kept), after
    /// copying the current one to hosts.bak.
    pub fn write_all(&self, content: &str) -> io::Result<()> {
        let mut backup = self.path.clone().into_os_string();
        backup.push(".bak");
        let _ = std::fs::copy(&self.path, backup);
        std::fs::write(&self.path, content)?;
        if self.path == Path::new(SYSTEM_HOSTS) {
            flush_dns_caches();
        }
        Ok(())
    }

    pub fn write_section(&self, inner: &str) -> io::Result<()> {
        let original = self.read();
        let updated = with_section(&original, inner);
        if updated == original {
            return Ok(());
        }
        self.write_all(&updated)
    }

    /// True when the file has a Make Your Choice section with entries in it.
    pub fn is_section_active(&self) -> bool {
        let text = self.read();
        match section_bounds(&text) {
            (Some(f), Some(l)) => text[f + SECTION_MARKER.len()..l - SECTION_MARKER.len()]
                .lines()
                .any(|l| host_entries(l).is_some()),
            _ => false,
        }
    }

    /// Hostnames our section blocks (0.0.0.0 entries), lowercase.
    pub fn blocked_hostnames(&self) -> HashSet<String> {
        let text = self.read();
        let (Some(f), Some(l)) = section_bounds(&text) else { return HashSet::new() };
        let mut out = HashSet::new();
        for line in text[f..l].lines() {
            if let Some(("0.0.0.0", hosts)) = host_entries(line) {
                out.extend(hosts.map(|h| h.to_ascii_lowercase()));
            }
        }
        out
    }

    pub fn conflicts(&self) -> Vec<String> {
        find_conflicts(&self.read(), &managed_hostnames())
    }

    pub fn clear_conflicts(&self, conflicts: &[String]) -> io::Result<()> {
        self.write_all(&without_lines(&self.read(), conflicts))
    }

    /// Reset: remove our section and every other entry for the game's endpoints. Unlike Windows'
    /// reset (which writes Microsoft's template), the rest of the file is kept: on Linux it holds
    /// the machine's own name and distribution entries that a template would break.
    pub fn reset(&self) -> io::Result<()> {
        let text = with_section(&self.read(), "");
        let conflicts = find_conflicts(&text, &managed_hostnames());
        self.write_all(&without_lines(&text, &conflicts))
    }
}

/// Drop cached answers for the changed names. systemd-resolved re-reads /etc/hosts on its own;
/// this covers its cache and nscd. Runs in the background and never asks for a password.
fn flush_dns_caches() {
    std::thread::spawn(|| {
        use std::process::{Command, Stdio};
        for (cmd, args) in [
            ("resolvectl", &["--no-ask-password", "flush-caches"][..]),
            ("nscd", &["-i", "hosts"][..]),
        ] {
            let _ = Command::new(cmd)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYSTEM: &str = "127.0.0.1 localhost\n::1 localhost\n127.0.1.1 gamingpc\n";

    #[test]
    fn section_is_added_replaced_and_removed() {
        let once = with_section(SYSTEM, "0.0.0.0 a.example\n");
        assert_eq!(once, format!("{SYSTEM}\n{SECTION_MARKER}\n0.0.0.0 a.example\n{SECTION_MARKER}\n"));
        let twice = with_section(&once, "0.0.0.0 b.example");
        assert!(twice.contains("b.example") && !twice.contains("a.example"));
        assert_eq!(twice.matches(SECTION_MARKER).count(), 2);
        assert_eq!(with_section(&twice, ""), format!("{SYSTEM}\n"));
        let tail = format!("{once}10.0.0.2 nas\n");
        assert!(with_section(&tail, "").ends_with("10.0.0.2 nas\n"), "text after the section is kept");
        let broken = format!("{SYSTEM}{SECTION_MARKER}\n0.0.0.0 x\n");
        assert_eq!(with_section(&broken, ""), SYSTEM);
    }

    #[test]
    fn gatekeep_blocks_unselected_regions() {
        let allowed: HashSet<&str> = ["Europe (London)"].into_iter().collect();
        let s = gatekeep_section(&allowed, BlockMode::Both, "https://discord.gg/x");
        assert!(s.contains("#         gamelift.eu-west-2.amazonaws.com\n"));
        assert!(s.contains("0.0.0.0   gamelift-ping.us-east-1.api.aws\n"));
        assert!(s.contains("0.0.0.0 gamelift.cn-north-1.amazonaws.com.cn\n"), "always-blocked regions");
        let ping_only = gatekeep_section(&allowed, BlockMode::OnlyPing, "d");
        assert!(!ping_only.contains("gamelift.us-east-1.amazonaws.com\n0"), "service hosts left out");
        assert!(ping_only.contains("0.0.0.0   gamelift-ping.us-east-1.api.aws\n"));
        assert!(!ping_only.contains("0.0.0.0   gamelift.us-east-1.amazonaws.com"));
    }

    #[test]
    fn redirect_points_everything_at_one_region() {
        let s = redirect_section("1.2.3.4", "5.6.7.8", "d");
        assert!(s.contains("1.2.3.4 gamelift.us-east-1.amazonaws.com\n5.6.7.8 gamelift-ping.us-east-1.api.aws\n"));
        assert!(s.contains("1.2.3.4 ec2.ap-east-1.amazonaws.com\n"));
    }

    #[test]
    fn file_operations() {
        let dir = crate::testutil::temp_dir("hosts");
        let path = dir.join("hosts");
        let user = "203.0.113.7 gamelift.eu-west-1.amazonaws.com # mine\n";
        std::fs::write(&path, format!("{SYSTEM}{user}")).unwrap();
        let h = HostsFile::at(&path);
        assert!(!h.is_section_active());

        let allowed: HashSet<&str> = ["Europe (London)"].into_iter().collect();
        h.write_section(&gatekeep_section(&allowed, BlockMode::Both, "d")).unwrap();
        assert!(h.is_section_active());
        assert!(dir.join("hosts.bak").exists());
        let blocked = h.blocked_hostnames();
        assert!(blocked.contains("gamelift.us-east-1.amazonaws.com"));
        assert!(!blocked.contains("gamelift.eu-west-2.amazonaws.com"));

        let conflicts = h.conflicts();
        assert_eq!(conflicts, vec![user.trim().to_string()]);
        h.clear_conflicts(&conflicts).unwrap();
        assert!(h.conflicts().is_empty());

        std::fs::write(&path, format!("{SYSTEM}{user}")).unwrap();
        h.write_section(&gatekeep_section(&allowed, BlockMode::Both, "d")).unwrap();
        h.reset().unwrap();
        assert_eq!(h.read(), format!("{SYSTEM}\n"), "reset keeps the machine's own entries");
        let _ = std::fs::remove_dir_all(dir);
    }
}
