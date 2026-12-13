// Server IP -> region answers for the "Connected to" chip, kept on the UI thread.
//
// Self-healing (issue #50 follow-up): an answer that couldn't name a region (reverse DNS timed
// out, ranges not downloaded yet, an AWS "GLOBAL" address) is never cached as final. The IP is
// looked up again after 30 s, then 60, 120 … at most every 10 minutes. Placed answers are kept;
// all answers are dropped when the AWS ranges are reloaded (a new generation).
use crate::aws_ranges::IpRegionInfo;
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

const FIRST_RETRY: Duration = Duration::from_secs(30);
const MAX_RETRY: Duration = Duration::from_secs(600);
const MAX_ENTRIES: usize = 256;

/// Wait before the n-th retry (n starts at 1): 30 s, 60, 120, 240, 480, then 600.
pub fn backoff(attempt: u32) -> Duration {
    let factor = 1u64 << attempt.saturating_sub(1).min(16);
    (FIRST_RETRY * factor as u32).min(MAX_RETRY)
}

#[derive(Debug)]
enum Entry {
    /// A lookup is running; `failures` carries the earlier failed attempts forward.
    Pending { failures: u32 },
    Done { info: IpRegionInfo, generation: u64, failures: u32, retry_at: Option<Instant> },
}

#[derive(Debug, PartialEq)]
pub enum Decision {
    /// Show this answer; nothing to do.
    Use(IpRegionInfo),
    /// Start a lookup. `show_looking_up` is false when an older answer can stay on screen.
    Resolve { show_looking_up: bool, previous: Option<IpRegionInfo> },
    /// A lookup for this IP is already running.
    Wait,
}

#[derive(Default)]
pub struct LookupCache {
    entries: HashMap<Ipv4Addr, Entry>,
}

impl LookupCache {
    /// What to do for a packet from `ip`, given the current ranges generation.
    pub fn decide(&mut self, ip: Ipv4Addr, generation: u64, now: Instant) -> Decision {
        match self.entries.get(&ip) {
            Some(Entry::Pending { .. }) => Decision::Wait,
            Some(Entry::Done { info, generation: g, retry_at, failures }) => {
                let stale = *g != generation;
                let due = retry_at.map(|t| now >= t).unwrap_or(false);
                if stale || due {
                    let previous = Some(info.clone());
                    // New ranges start the schedule over; a due retry keeps counting.
                    let failures = if stale { 0 } else { *failures };
                    self.entries.insert(ip, Entry::Pending { failures });
                    Decision::Resolve { show_looking_up: false, previous }
                } else {
                    Decision::Use(info.clone())
                }
            }
            None => {
                if self.entries.len() >= MAX_ENTRIES {
                    self.entries.clear(); // a session sees a few dozen servers at most
                }
                self.entries.insert(ip, Entry::Pending { failures: 0 });
                Decision::Resolve { show_looking_up: true, previous: None }
            }
        }
    }

    /// Record a finished lookup. Unplaced answers get a retry time from the backoff schedule.
    pub fn complete(&mut self, ip: Ipv4Addr, info: IpRegionInfo, generation: u64, now: Instant) {
        let previous_failures = match self.entries.get(&ip) {
            Some(Entry::Pending { failures }) | Some(Entry::Done { failures, .. }) => *failures,
            None => 0,
        };
        let (failures, retry_at) = if info.region_code.is_some() {
            (0, None)
        } else {
            let n = previous_failures + 1;
            (n, Some(now + backoff(n)))
        };
        self.entries.insert(ip, Entry::Done { info, generation, failures, retry_at });
    }

    /// A lookup task died without an answer: forget it so the next packet retries.
    pub fn abandon(&mut self, ip: Ipv4Addr) {
        self.entries.remove(&ip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unplaced() -> IpRegionInfo {
        IpRegionInfo { is_aws_global: true, ranges_loaded: true, ..Default::default() }
    }
    fn placed() -> IpRegionInfo {
        IpRegionInfo { region_code: Some("eu-west-2".into()), ranges_loaded: true, ..Default::default() }
    }
    const IP: Ipv4Addr = Ipv4Addr::new(15, 177, 49, 211);

    #[test]
    fn backoff_schedule() {
        let secs: Vec<u64> = (1..=7).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(secs, vec![30, 60, 120, 240, 480, 600, 600]);
        assert_eq!(backoff(40).as_secs(), 600);
    }

    #[test]
    fn placed_answers_are_kept() {
        let mut c = LookupCache::default();
        let t0 = Instant::now();
        assert_eq!(c.decide(IP, 1, t0), Decision::Resolve { show_looking_up: true, previous: None });
        assert_eq!(c.decide(IP, 1, t0), Decision::Wait);
        c.complete(IP, placed(), 1, t0);
        assert_eq!(c.decide(IP, 1, t0 + Duration::from_secs(3600)), Decision::Use(placed()));
    }

    #[test]
    fn unplaced_answers_retry_with_backoff_without_flashing() {
        let mut c = LookupCache::default();
        let t0 = Instant::now();
        c.decide(IP, 1, t0);
        c.complete(IP, unplaced(), 1, t0);
        assert_eq!(c.decide(IP, 1, t0 + Duration::from_secs(29)), Decision::Use(unplaced()));
        assert_eq!(
            c.decide(IP, 1, t0 + Duration::from_secs(30)),
            Decision::Resolve { show_looking_up: false, previous: Some(unplaced()) }
        );
        // Second failure: the next retry waits 60 s.
        let t1 = t0 + Duration::from_secs(31);
        c.complete(IP, unplaced(), 1, t1);
        assert!(matches!(c.decide(IP, 1, t1 + Duration::from_secs(59)), Decision::Use(_)));
        assert!(matches!(c.decide(IP, 1, t1 + Duration::from_secs(60)), Decision::Resolve { show_looking_up: false, .. }));
        // It heals: a placed answer stops the retries.
        c.complete(IP, placed(), 1, t1 + Duration::from_secs(61));
        assert_eq!(c.decide(IP, 1, t1 + Duration::from_secs(9999)), Decision::Use(placed()));
    }

    #[test]
    fn a_ranges_reload_drops_cached_answers() {
        let mut c = LookupCache::default();
        let t0 = Instant::now();
        c.decide(IP, 1, t0);
        c.complete(IP, placed(), 1, t0);
        assert!(matches!(c.decide(IP, 2, t0), Decision::Resolve { show_looking_up: false, .. }));
    }

    #[test]
    fn abandoned_lookups_retry_on_the_next_packet() {
        let mut c = LookupCache::default();
        let t0 = Instant::now();
        c.decide(IP, 1, t0);
        c.abandon(IP);
        assert!(matches!(c.decide(IP, 1, t0), Decision::Resolve { show_looking_up: true, .. }));
    }
}
