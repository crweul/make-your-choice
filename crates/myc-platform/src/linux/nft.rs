//! Enforced mode on Linux: an nftables table that drops UDP game-port traffic to unchosen regions.
//!
//! Linux can't match traffic to an executable the way Windows Firewall can (the game runs under
//! Proton/Wine), so the rule covers all programs, but only UDP ports 7770–7820 to AWS game-server
//! ranges of regions you didn't choose. Nothing else on the system uses those.
//!
//! Reading nftables needs root, so the helper records what it put in place under /run, which the
//! app can read. Both the table and /run are cleared on reboot.

use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use myc_core::plan::{Firewall, parse_fingerprint};

const FAMILY: &str = "inet";
const TABLE: &str = "make_your_choice";
const PORTS: &str = "7770-7820";

pub fn state_file() -> PathBuf {
    PathBuf::from(super::STATE_DIR).join("firewall")
}

pub fn observe() -> Firewall {
    match fs::read_to_string(state_file()) {
        Ok(s) => {
            let fp = s.trim();
            Firewall::Present { fingerprint: parse_fingerprint(fp).map(|_| fp.to_owned()) }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Firewall::Absent,
        Err(_) => Firewall::Unknown,
    }
}

/// The nft script that replaces our table.
pub fn script(cidrs: &[String]) -> String {
    let mut s = String::new();
    // Creating before deleting makes the delete safe when the table doesn't exist yet.
    s.push_str(&format!("table {FAMILY} {TABLE}\ndelete table {FAMILY} {TABLE}\n"));
    s.push_str(&format!("table {FAMILY} {TABLE} {{\n"));
    s.push_str("\tset blocked {\n\t\ttype ipv4_addr\n\t\tflags interval\n\t\tauto-merge\n\t\telements = {\n");
    for (i, c) in cidrs.iter().enumerate() {
        s.push_str("\t\t\t");
        s.push_str(c);
        s.push_str(if i + 1 < cidrs.len() { ",\n" } else { "\n" });
    }
    s.push_str("\t\t}\n\t}\n");
    s.push_str(&format!(
        "\tchain output {{\n\t\ttype filter hook output priority filter; policy accept;\n\t\tip daddr @blocked udp dport {PORTS} drop\n\t}}\n"
    ));
    s.push_str("}\n");
    s
}

fn nft(stdin: Option<&str>, args: &[&str]) -> Result<(), String> {
    let mut cmd = Command::new("nft");
    cmd.args(args).stdout(Stdio::null()).stderr(Stdio::piped());
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut child = cmd
        .spawn()
        .map_err(|e| if e.kind() == io::ErrorKind::NotFound { "nft is not installed".into() } else { e.to_string() })?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()) }
}

pub fn replace(cidrs: &[String], fingerprint: &str) -> Result<(), String> {
    if cidrs.is_empty() {
        return Err("nothing to block".into());
    }
    nft(Some(&script(cidrs)), &["-f", "-"])?;
    write_state(fingerprint).map_err(|e| e.to_string())
}

pub fn remove() -> Result<(), String> {
    let result = nft(None, &["delete", "table", FAMILY, TABLE]);
    let _ = fs::remove_file(state_file());
    match result {
        Err(e) if !e.contains("No such file") && !e.contains("does not exist") => Err(e),
        _ => Ok(()),
    }
}

fn write_state(fingerprint: &str) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = PathBuf::from(super::STATE_DIR);
    fs::create_dir_all(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))?;
    let tmp = dir.join("firewall.tmp");
    fs::write(&tmp, fingerprint)?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644))?;
    fs::rename(&tmp, state_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_a_table_script() {
        let s = script(&["3.0.0.0/15".into(), "52.94.0.0/22".into()]);
        assert!(s.starts_with("table inet make_your_choice\ndelete table inet make_your_choice\n"));
        assert!(s.contains("3.0.0.0/15,\n"));
        assert!(s.contains("52.94.0.0/22\n"));
        assert!(s.contains("udp dport 7770-7820 drop"));
    }
}
