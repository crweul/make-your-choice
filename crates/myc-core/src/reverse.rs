//! Regions of game servers whose address AWS lists only as GLOBAL, from their reverse DNS name
//! (`ec2-15-177-49-211.ap-southeast-1.compute.amazonaws.com`). Not every server has one; a server
//! without one is looked up again later, less often each time.

use std::collections::HashMap;
use std::net::Ipv4Addr;

/// The first retry comes after this many seconds, and each later one waits twice as long.
const FIRST_RETRY_SECS: u64 = 30;
/// No retry waits longer than this.
const MAX_RETRY_SECS: u64 = 600;
/// A session sees a few dozen servers at most; past this many, the answers start over.
const MAX_ENTRIES: usize = 256;

#[derive(Debug, Default)]
struct Entry {
    region: Option<String>,
    /// Lookups finished without a region.
    misses: u32,
    /// When the next lookup may start (unix seconds).
    next: u64,
    running: bool,
}

/// What reverse DNS said about each server, and when to ask again.
#[derive(Debug, Default)]
pub struct ReverseNames {
    entries: HashMap<Ipv4Addr, Entry>,
}

impl ReverseNames {
    /// The region found for `ip`, if any.
    pub fn region(&self, ip: Ipv4Addr) -> Option<&str> {
        self.entries.get(&ip)?.region.as_deref()
    }

    /// Whether to look `ip` up now. A true answer counts the lookup as running until
    /// [`ReverseNames::finish`].
    pub fn start(&mut self, ip: Ipv4Addr, now: u64) -> bool {
        if self.entries.len() >= MAX_ENTRIES && !self.entries.contains_key(&ip) {
            self.entries.clear();
        }
        let entry = self.entries.entry(ip).or_default();
        if entry.running || entry.region.is_some() || now < entry.next {
            return false;
        }
        entry.running = true;
        true
    }

    /// Records the region a lookup found, or schedules the next one.
    pub fn finish(&mut self, ip: Ipv4Addr, region: Option<String>, now: u64) {
        let entry = self.entries.entry(ip).or_default();
        entry.running = false;
        if region.is_some() {
            entry.region = region;
        } else {
            entry.misses += 1;
            entry.next = now + retry_after(entry.misses);
        }
    }
}

/// Seconds to wait after the n-th lookup without a region: 30, 60, 120, 240, 480, then 600.
fn retry_after(misses: u32) -> u64 {
    FIRST_RETRY_SECS.saturating_mul(1 << misses.saturating_sub(1).min(16)).min(MAX_RETRY_SECS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: Ipv4Addr = Ipv4Addr::new(15, 177, 49, 211);

    #[test]
    fn retries_wait_longer_each_time() {
        let waits: Vec<u64> = (1..=7).map(retry_after).collect();
        assert_eq!(waits, [30, 60, 120, 240, 480, 600, 600]);
        assert_eq!(retry_after(40), 600);
    }

    #[test]
    fn a_found_region_is_kept() {
        let mut names = ReverseNames::default();
        assert!(names.start(IP, 1000));
        assert!(!names.start(IP, 1000), "one lookup at a time");
        names.finish(IP, Some("ap-southeast-1".into()), 1001);
        assert_eq!(names.region(IP), Some("ap-southeast-1"));
        assert!(!names.start(IP, 99_999));
    }

    #[test]
    fn a_server_without_a_name_is_looked_up_again_later() {
        let mut names = ReverseNames::default();
        assert!(names.start(IP, 1000));
        names.finish(IP, None, 1000);
        assert_eq!(names.region(IP), None);
        assert!(!names.start(IP, 1029));
        assert!(names.start(IP, 1030));
        names.finish(IP, None, 1030);
        assert!(!names.start(IP, 1089));
        assert!(names.start(IP, 1090));
        names.finish(IP, Some("ap-southeast-1".into()), 1091);
        assert_eq!(names.region(IP), Some("ap-southeast-1"));
    }
}
