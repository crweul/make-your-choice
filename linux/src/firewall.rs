// Enforced mode: block the game-server data plane (UDP) of every region you didn't choose.
//
// The hosts file only steers matchmaking (DNS for the GameLift beacons/service endpoints); it
// can't stop the game connecting to a server it was placed on (a raw EC2 IP over UDP 7777-7820),
// nor the server-side fallback to N. Virginia. So outbound UDP 7770-7820 (ping beacon + game
// servers) to the unchosen regions' EC2 ranges is dropped with one nftables interval set. TCP (EAC,
// matchmaking, startup) is untouched.
//
// The binary only holds cap_net_raw/cap_dac_override, so nft runs through pkexec, with the ruleset
// on stdin (no temporary file another user could swap). Requires nftables.
use crate::region;
use std::collections::HashSet;
use std::io::Write;
use std::process::{Command, Stdio};

pub const TABLE: &str = "myc_regionlock";
pub const BLOCKED_UDP_PORTS: &str = "7770-7820";

/// AWS codes of every region (shown or always-blocked) outside the allowed regions.
pub fn block_codes(allowed_names: &HashSet<&str>) -> HashSet<String> {
    let allowed: HashSet<&str> = allowed_names
        .iter()
        .filter_map(|n| region::by_name(n))
        .map(|r| r.code)
        .collect();
    region::ALL
        .iter()
        .map(|r| r.code)
        .filter(|c| !allowed.contains(c))
        .map(str::to_string)
        .collect()
}

/// Declaring the table first makes the delete succeed whether or not it existed, so replacing
/// the lock is one atomic nft transaction.
fn reset_table() -> String {
    format!("table inet {TABLE}\ndelete table inet {TABLE}\n")
}

pub fn build_ruleset(cidrs: &[String]) -> String {
    format!(
        "{reset}table inet {TABLE} {{\n\
         \tset blocked {{\n\
         \t\ttype ipv4_addr\n\
         \t\tflags interval\n\
         \t\tauto-merge\n\
         \t\telements = {{ {elements} }}\n\
         \t}}\n\
         \tchain output {{\n\
         \t\ttype filter hook output priority 0; policy accept;\n\
         \t\tudp dport {BLOCKED_UDP_PORTS} ip daddr @blocked drop\n\
         \t}}\n\
         }}\n",
        reset = reset_table(),
        elements = cidrs.join(", "),
    )
}

fn run_nft(ruleset: &str) -> Result<(), String> {
    // Debian/Ubuntu place nft in /usr/sbin or /sbin, which pkexec's default PATH can omit.
    let mut child = Command::new("pkexec")
        .args(["sh", "-c", "PATH=\"/usr/sbin:/sbin:/usr/bin:/bin:$PATH\" exec nft -f -"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not run pkexec: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(ruleset.as_bytes()).map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    match out.status.code() {
        Some(0) => Ok(()),
        // pkexec: 126 = the authentication dialog was dismissed, 127 = not authorized.
        Some(126) | Some(127) => Err("Permission was not granted.".to_string()),
        _ => {
            let err = String::from_utf8_lossy(&out.stderr);
            let err = err.trim();
            Err(if err.contains("not found") && err.contains("nft") {
                "nftables (the nft command) is not installed.".to_string()
            } else if err.is_empty() {
                "nft failed.".to_string()
            } else {
                format!("nft failed: {err}")
            })
        }
    }
}

/// Load the lock for these CIDRs (replacing any earlier one). Blocking: run off the UI thread.
pub fn apply_lock(cidrs: &[String]) -> Result<(), String> {
    if cidrs.is_empty() {
        return Err("The AWS IP ranges are not available (offline?). No firewall rules were changed.".into());
    }
    run_nft(&build_ruleset(cidrs))
}

/// Remove the lock. Blocking: run off the UI thread.
pub fn remove_lock() -> Result<(), String> {
    run_nft(&reset_table())
}

/// Current boot's id: the nftables table lives until the next reboot.
pub fn boot_id() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok().map(|s| s.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_every_unchosen_region() {
        let allowed: HashSet<&str> = ["Europe (London)", "US East (Ohio)"].into_iter().collect();
        let codes = block_codes(&allowed);
        assert!(!codes.contains("eu-west-2") && !codes.contains("us-east-2"));
        assert!(codes.contains("us-east-1") && codes.contains("cn-north-1") && codes.contains("eu-north-1"));
        assert_eq!(codes.len(), region::ALL.len() - 2);
    }

    #[test]
    fn ruleset_replaces_the_table_atomically() {
        let r = build_ruleset(&["3.5.0.0/19".to_string(), "13.212.0.0/15".to_string()]);
        assert!(r.starts_with("table inet myc_regionlock\ndelete table inet myc_regionlock\n"));
        assert!(r.contains("elements = { 3.5.0.0/19, 13.212.0.0/15 }"));
        assert!(r.contains("udp dport 7770-7820 ip daddr @blocked drop"));
        assert!(apply_lock(&[]).is_err(), "an empty set never reaches pkexec");
    }
}
