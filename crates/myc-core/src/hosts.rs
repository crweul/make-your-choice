//! The hosts file block: render it, find it, and splice it in or out.
//!
//! The block sits between two marker lines (the same marker v2 used, so v3 reads and replaces v2
//! blocks). Lines for regions the user allowed are commented out; the others map to `0.0.0.0`.
//!
//! Entries elsewhere in the file that point a managed hostname somewhere would win over ours (the
//! first match counts), so applying comments them out with a tag, and disabling restores them.
//! Disabling therefore gives back the original file byte for byte in the usual cases.

use std::collections::BTreeSet;

use crate::regions::Catalog;

/// Start and end marker of the block.
pub const MARKER: &str = "# --+ Make Your Choice +--";

/// Prefix for outside entries we switched off while a block is in place.
const DISABLED_TAG: &str = "#[myc-disabled] ";

/// What a hosts block currently does.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockState {
    /// Hostnames mapped to 0.0.0.0, lower-case.
    pub blocked: BTreeSet<String>,
    /// True if any line sends a hostname to a real address (v2's Universal Redirect).
    pub redirected: bool,
}

impl BlockState {
    /// Regions with none of their hostnames blocked.
    pub fn allowed_regions(&self, catalog: &Catalog) -> BTreeSet<String> {
        catalog
            .regions
            .iter()
            .filter(|r| r.hosts.iter().all(|h| !self.blocked.contains(&h.to_ascii_lowercase())))
            .map(|r| r.code.clone())
            .collect()
    }
}

/// The lines between the markers for a selection, LF line endings, ending with a newline.
pub fn render_block(allowed: &BTreeSet<String>, catalog: &Catalog) -> String {
    let mut s = String::new();
    s.push_str("# Added by Make Your Choice. The app rewrites everything between these markers.\n");
    s.push_str("# Regions you allowed are commented out; the others point to 0.0.0.0.\n");
    s.push_str("# Help: ");
    s.push_str(crate::DISCORD_URL);
    s.push_str("\n\n");
    for region in &catalog.regions {
        let allow = allowed.contains(&region.code);
        for host in &region.hosts {
            s.push_str(if allow { "#        " } else { "0.0.0.0  " });
            s.push_str(host);
            s.push('\n');
        }
    }
    s.push('\n');
    for region in &catalog.always_blocked {
        for host in &region.hosts {
            s.push_str("0.0.0.0  ");
            s.push_str(host);
            s.push('\n');
        }
    }
    s
}

/// Finds the block in a hosts file and reads what it does. `None` if there is no block.
pub fn read_block(text: &str) -> Option<BlockState> {
    let lf = to_lf(text);
    let span = find_block(&lf)?;
    let inner = &lf[span.inner_start..span.inner_end];
    let mut state = BlockState::default();
    for line in inner.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(addr) = parts.next() else { continue };
        let names: Vec<_> = parts.take_while(|p| !p.starts_with('#')).collect();
        if addr == "0.0.0.0" {
            state.blocked.extend(names.iter().map(|n| n.to_ascii_lowercase()));
        } else if !names.is_empty() {
            state.redirected = true;
        }
    }
    Some(state)
}

/// The hosts file with our block set to `block` (the inner lines from [`render_block`]), or
/// removed when `block` is `None`. Keeps the file's line endings; `default_newline` is used for an
/// empty file.
pub fn write_block(original: &str, block: Option<&str>, managed: &BTreeSet<String>, default_newline: &str) -> String {
    let newline = if original.contains("\r\n") {
        "\r\n"
    } else if original.contains('\n') {
        "\n"
    } else {
        default_newline
    };
    let lf = to_lf(original);

    // Cut out the current block, and the blank line we put in front of it.
    let mut rest = match find_block(&lf) {
        Some(span) => {
            let mut before = lf[..span.start].to_owned();
            if before.ends_with("\n\n") {
                before.pop();
            }
            let after = lf[span.end..].strip_prefix('\n').unwrap_or(&lf[span.end..]);
            before + after
        }
        None => lf,
    };

    // Switch outside entries for our hostnames off while a block is in place, back on without one.
    let had_trailing_newline = rest.ends_with('\n');
    let mut lines: Vec<String> = rest.split('\n').map(str::to_owned).collect();
    if had_trailing_newline {
        lines.pop();
    }
    for line in &mut lines {
        if block.is_some() {
            if maps_managed_host(line, managed) {
                line.insert_str(0, DISABLED_TAG);
            }
        } else if let Some(original) = line.strip_prefix(DISABLED_TAG) {
            *line = original.to_owned();
        }
    }
    rest = lines.join("\n");
    if had_trailing_newline {
        rest.push('\n');
    }

    if let Some(block) = block {
        if !rest.is_empty() && !rest.ends_with('\n') {
            rest.push('\n');
        }
        if !rest.is_empty() {
            rest.push('\n');
        }
        rest.push_str(MARKER);
        rest.push('\n');
        rest.push_str(&to_lf(block));
        if !rest.ends_with('\n') {
            rest.push('\n');
        }
        rest.push_str(MARKER);
        rest.push('\n');
    }

    if newline == "\n" { rest } else { rest.replace('\n', newline) }
}

/// Lines outside our block that map one of our hostnames: they would override the block.
pub fn conflicts(text: &str, managed: &BTreeSet<String>) -> Vec<String> {
    let lf = to_lf(text);
    let outside = match find_block(&lf) {
        Some(span) => format!("{}{}", &lf[..span.start], &lf[span.end..]),
        None => lf,
    };
    outside.lines().filter(|l| maps_managed_host(l, managed)).map(|l| l.trim().to_owned()).collect()
}

/// The Windows default hosts file.
pub fn default_windows() -> String {
    [
        "# Copyright (c) 1993-2009 Microsoft Corp.",
        "#",
        "# This is a sample HOSTS file used by Microsoft TCP/IP for Windows.",
        "#",
        "# This file contains the mappings of IP addresses to host names. Each",
        "# entry should be kept on an individual line. The IP address should",
        "# be placed in the first column followed by the corresponding host name.",
        "# The IP address and the host name should be separated by at least one",
        "# space.",
        "#",
        "# Additionally, comments (such as these) may be inserted on individual",
        "# lines or following the machine name denoted by a '#' symbol.",
        "#",
        "# For example:",
        "#",
        "#      102.54.94.97     rhino.acme.com          # source server",
        "#       38.25.63.10     x.acme.com              # x client host",
        "",
        "# localhost name resolution is handled within DNS itself.",
        "#\t127.0.0.1       localhost",
        "#\t::1             localhost",
        "",
    ]
    .join("\r\n")
}

/// A safe Linux default hosts file. Keeps the machine's own name resolvable.
pub fn default_linux(hostname: Option<&str>) -> String {
    let mut s = String::from("127.0.0.1\tlocalhost\n::1\t\tlocalhost ip6-localhost ip6-loopback\n");
    if let Some(name) = hostname
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.'))
    {
        s.push_str("127.0.1.1\t");
        s.push_str(name);
        s.push('\n');
    }
    s
}

fn to_lf(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Where the block is in LF text.
struct Span {
    /// Start of the first marker.
    start: usize,
    /// Just after the first marker.
    inner_start: usize,
    /// Start of the second marker, or the end of the text when it is missing.
    inner_end: usize,
    /// Just after the second marker, or the end of the text when it is missing.
    end: usize,
}

/// Finds the block. A lone first marker (a damaged file) counts as a block that runs to the end.
fn find_block(lf: &str) -> Option<Span> {
    let start = find_marker_line(lf, 0)?;
    let inner_start = start + MARKER.len();
    Some(match find_marker_line(lf, inner_start) {
        Some(second) => Span { start, inner_start, inner_end: second, end: second + MARKER.len() },
        None => Span { start, inner_start, inner_end: lf.len(), end: lf.len() },
    })
}

/// Position of a line that is exactly the marker (surrounding spaces allowed), from `from`.
fn find_marker_line(lf: &str, from: usize) -> Option<usize> {
    let mut search = from;
    while let Some(rel) = lf[search..].find(MARKER) {
        let pos = search + rel;
        let line_start = lf[..pos].rfind('\n').map_or(0, |i| i + 1);
        let line_end = lf[pos..].find('\n').map_or(lf.len(), |i| pos + i);
        if lf[line_start..line_end].trim() == MARKER {
            return Some(pos);
        }
        search = pos + MARKER.len();
    }
    None
}

fn maps_managed_host(line: &str, managed: &BTreeSet<String>) -> bool {
    let t = line.trim();
    if t.is_empty() || t.starts_with('#') {
        return false;
    }
    let mut parts = t.split_whitespace();
    if parts.next().is_none() {
        return false;
    }
    parts.take_while(|p| !p.starts_with('#')).any(|h| managed.contains(&h.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(codes: &[&str]) -> BTreeSet<String> {
        codes.iter().map(|s| (*s).to_owned()).collect()
    }

    fn apply(original: &str, allowed: &[&str]) -> String {
        let c = Catalog::get();
        write_block(original, Some(&render_block(&set(allowed), c)), &c.managed_hosts(), "\r\n")
    }

    fn disable(text: &str) -> String {
        write_block(text, None, &Catalog::get().managed_hosts(), "\r\n")
    }

    const WIN: &str = "# sample\r\n127.0.0.1 localhost\r\n";

    #[test]
    fn apply_then_disable_restores_the_file_byte_for_byte() {
        for original in [WIN, "a\n", "a\n\n", "", "x\r\ny\r\n\r\n# end\r\n"] {
            let applied = apply(original, &["eu-west-2"]);
            assert_ne!(applied, original);
            assert_eq!(disable(&applied), original, "original {original:?}");
        }
    }

    #[test]
    fn applying_twice_gives_the_same_file() {
        let once = apply(WIN, &["eu-west-2", "eu-central-1"]);
        assert_eq!(apply(&once, &["eu-west-2", "eu-central-1"]), once);
    }

    #[test]
    fn keeps_crlf_and_reads_back_the_selection() {
        let c = Catalog::get();
        let applied = apply(WIN, &["eu-west-2", "eu-central-1"]);
        assert!(!applied.replace("\r\n", "").contains('\n'), "mixed line endings");
        let state = read_block(&applied).expect("block");
        assert!(!state.redirected);
        assert_eq!(state.allowed_regions(c), set(&["eu-central-1", "eu-west-2"]));
        assert!(state.blocked.contains("gamelift.us-east-1.amazonaws.com"));
        assert!(state.blocked.contains("gamelift-ping.us-east-1.api.aws"));
        assert!(state.blocked.contains("gamelift.cn-north-1.amazonaws.com.cn"));
    }

    #[test]
    fn changing_the_selection_replaces_the_old_block() {
        let c = Catalog::get();
        let first = apply(WIN, &["eu-west-2"]);
        let second = apply(&first, &["us-east-1"]);
        assert_eq!(second.matches(MARKER).count(), 2);
        assert_eq!(read_block(&second).expect("block").allowed_regions(c), set(&["us-east-1"]));
        assert_eq!(disable(&second), WIN);
    }

    #[test]
    fn reads_a_v2_gatekeep_block() {
        let c = Catalog::get();
        let v2 = "127.0.0.1 localhost\r\n\r\n\r\n# --+ Make Your Choice +--\r\n# Edited by Make Your Choice (DbD Server Selector)\r\n\r\n#         gamelift.eu-west-2.amazonaws.com\r\n#         gamelift-ping.eu-west-2.api.aws\r\n\r\n0.0.0.0   gamelift.us-east-1.amazonaws.com\r\n0.0.0.0   gamelift-ping.us-east-1.api.aws\r\n# --+ Make Your Choice +--\r\n";
        let state = read_block(v2).expect("block");
        let allowed = state.allowed_regions(c);
        assert!(allowed.contains("eu-west-2"));
        assert!(!allowed.contains("us-east-1"));
        // Our block replaces it cleanly.
        let replaced = apply(v2, &["eu-west-1"]);
        assert_eq!(replaced.matches(MARKER).count(), 2);
        assert!(!replaced.contains("Edited by Make Your Choice"));
    }

    #[test]
    fn flags_a_v2_universal_redirect_block() {
        let ur = "# --+ Make Your Choice +--\n52.1.2.3 gamelift.us-east-1.amazonaws.com\n# --+ Make Your Choice +--\n";
        assert!(read_block(ur).expect("block").redirected);
    }

    #[test]
    fn outside_entries_for_our_hosts_are_switched_off_and_restored() {
        let original = "127.0.0.1 localhost\n1.2.3.4 gamelift.eu-west-2.amazonaws.com\n";
        let c = Catalog::get();
        assert_eq!(conflicts(original, &c.managed_hosts()).len(), 1);
        let applied = apply(original, &["eu-west-2"]);
        assert!(conflicts(&applied, &c.managed_hosts()).is_empty());
        assert!(applied.contains("#[myc-disabled] 1.2.3.4 gamelift.eu-west-2.amazonaws.com"));
        assert_eq!(disable(&applied), original);
    }

    #[test]
    fn a_damaged_block_with_one_marker_is_replaced() {
        let damaged = "127.0.0.1 localhost\n\n# --+ Make Your Choice +--\n0.0.0.0 gamelift.us-east-1.amazonaws.com\n";
        let fixed = apply(damaged, &["eu-west-2"]);
        assert_eq!(fixed.matches(MARKER).count(), 2);
        assert!(fixed.starts_with("127.0.0.1 localhost\n"));
    }

    #[test]
    fn no_block_reads_as_none() {
        assert!(read_block(WIN).is_none());
        assert_eq!(disable(WIN), WIN);
    }

    #[test]
    fn linux_default_keeps_the_hostname() {
        assert!(default_linux(Some("deck")).contains("127.0.1.1\tdeck"));
        assert!(!default_linux(Some("bad name;rm")).contains("127.0.1.1"));
        assert!(default_windows().ends_with("localhost\r\n"));
    }
}
