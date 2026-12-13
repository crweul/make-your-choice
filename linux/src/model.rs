// Server status as shown: Dead by Queue's view (freshest of /regions and /queues), overridden by
// live connections, plus queue times, latency and the freshness line. No GTK in here.
use crate::status::{format_duration, PollResult, Queue, Source};
use chrono::{Local, TimeZone};
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A live connection counts as "online" for this long, overriding Dead by Queue's lagging data.
pub const LIVE_WINDOW: Duration = Duration::from_secs(120);
/// Show the "just came back online" caution in the status tooltip for this long.
pub const BACK_ONLINE_WINDOW_SECS: i64 = 20 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Live,
    Data,
}

#[derive(Default)]
pub struct Model {
    pub dbq: HashMap<String, bool>,
    pub status_unix: Option<i64>,
    pub status_from_queues: bool,
    pub source: Option<Source>,
    pub queues: HashMap<String, Queue>,
    pub queue_unix: Option<i64>,
    pub last_seen: HashMap<String, i64>,
    /// Unix time a region transitioned offline -> online during this session.
    pub back_online: HashMap<String, i64>,
    pub live_until: HashMap<&'static str, Instant>,
    pub status_loaded: bool,
    pub status_failed: bool,
    pub queue_failed: bool,
    /// Wall time of the last poll that brought queue data.
    pub last_checked: Option<i64>,
    pub latency: HashMap<&'static str, Option<u32>>,
    pub last_ping: Option<i64>,
}

pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// "just now", "42s ago", "17m ago", "3h ago".
pub fn format_age(seconds: i64) -> String {
    let s = seconds.max(0);
    match s {
        0..=9 => "just now".to_string(),
        10..=59 => format!("{s}s ago"),
        60..=3599 => format!("{}m ago", s / 60),
        _ => format!("{}h ago", s / 3600),
    }
}

pub fn local_hm(unix: i64) -> String {
    Local.timestamp_opt(unix, 0).single().map(|t| t.format("%H:%M").to_string()).unwrap_or_default()
}

pub fn local_hms(unix: i64) -> String {
    Local.timestamp_opt(unix, 0).single().map(|t| t.format("%H:%M:%S").to_string()).unwrap_or_default()
}

pub fn format_interval(seconds: u64) -> String {
    match seconds {
        s if s < 60 => format!("{s} seconds"),
        60 => "minute".to_string(),
        s => format!("{} minutes", s / 60),
    }
}

pub struct Freshness {
    pub text: String,
    pub warning: bool,
    pub tooltip: String,
}

impl Model {
    /// Merge one poll. `want_queues` says whether queue data was asked for.
    /// Returns true when any region's online/offline status changed.
    pub fn apply_poll(&mut self, r: PollResult, want_queues: bool, now: i64) -> bool {
        let mut status_changed = false;
        match r.status {
            Some(s) => {
                for (code, &is_online) in &s.data {
                    let prev = self.dbq.get(code).copied();
                    if prev != Some(is_online) {
                        status_changed = true;
                    }
                    if prev == Some(false) && is_online {
                        self.back_online.insert(code.clone(), now);
                    }
                }
                self.status_from_queues = r.status_from_queues;
                self.dbq = s.data;
                self.status_unix = s.unix;
                self.source = r.source;
                self.status_failed = false;
            }
            None => self.status_failed = true,
        }
        self.status_loaded = true;
        if want_queues {
            match r.queues {
                Some(q) => {
                    self.queues = q.data;
                    self.queue_unix = q.unix;
                    self.queue_failed = false;
                    self.last_checked = Some(now);
                }
                None => self.queue_failed = true,
            }
        }
        match r.last_seen {
            Some(w) => self.last_seen = w,
            None if !self.dbq.values().any(|on| !on) => self.last_seen.clear(),
            None => {}
        }
        status_changed
    }

    /// Mark a region online because we're connected to it right now. True when that changed
    /// what is shown.
    pub fn mark_live(&mut self, code: &'static str, now: Instant, now_unix: i64) -> bool {
        let was = self.online(code, now);
        self.live_until.insert(code, now + LIVE_WINDOW);
        if was == Some(false) {
            self.back_online.insert(code.to_string(), now_unix);
        }
        was != Some(true)
    }

    pub fn online(&self, code: &str, now: Instant) -> Option<bool> {
        if self.live_until.get(code).map(|t| now < *t).unwrap_or(false) {
            return Some(true);
        }
        self.dbq.get(code).copied()
    }

    pub fn origin(&self, code: &str, now: Instant) -> Option<Origin> {
        if self.live_until.get(code).map(|t| now < *t).unwrap_or(false) {
            Some(Origin::Live)
        } else {
            self.dbq.contains_key(code).then_some(Origin::Data)
        }
    }

    /// Queue times for a region, only while it is online (DBQ mirrors other regions' values for
    /// ramped-down ones).
    pub fn queue(&self, code: &str, now: Instant) -> Option<Queue> {
        (self.online(code, now) == Some(true)).then(|| self.queues.get(code).copied()).flatten()
    }

    pub fn source_name(&self) -> &'static str {
        match self.source {
            Some(Source::Kaery) => "kaery.fr (relaying Dead by Queue)",
            _ => "Dead by Queue",
        }
    }

    /// Tooltip for a region's status pill.
    pub fn status_detail(&self, code: &str, now: Instant, now_unix: i64) -> String {
        match (self.origin(code, now), self.online(code, now)) {
            (Some(Origin::Live), _) => {
                "Online: you were connected to a server here in the last 2 minutes.".to_string()
            }
            (Some(Origin::Data), Some(online)) => {
                let mut s = format!("{}, according to {}", if online { "Online" } else { "Offline" }, self.source_name());
                if let Some(t) = self.status_unix {
                    s.push_str(&format!("\nMeasured at {} ({})", local_hm(t), format_age(now_unix - t)));
                }
                if self.status_from_queues {
                    s.push_str("\nFrom its queue data, which is newer than its server list.");
                }
                if !online {
                    if let Some(seen) = self.last_seen.get(code) {
                        s.push_str(&format!("\nLast seen online at {} ({}).", local_hm(*seen), format_age(now_unix - seen)));
                    }
                } else if let Some(&back) = self.back_online.get(code) {
                    if now_unix - back < BACK_ONLINE_WINDOW_SECS {
                        s.push_str(&format!(
                            "\nCame back online at {}. A server that just came back\ncan still fail to find matches for a few minutes.",
                            local_hm(back)
                        ));
                    }
                }
                s
            }
            _ => "No status data for this server yet.".to_string(),
        }
    }

    pub fn any_online(&self, codes: &[&str], now: Instant) -> bool {
        codes.iter().any(|c| self.online(c, now) == Some(true))
    }

    /// The "Data from 21:04" line above the server list and its tooltip.
    pub fn freshness(&self, updating: bool, has_online_rows: bool, poll_seconds: u64, now_unix: i64) -> Freshness {
        let mut warning = false;
        let has_queue_time = self.last_checked.is_some();
        let text = if updating || !self.status_loaded {
            "Updating…".to_string()
        } else if self.status_failed && !has_online_rows {
            warning = true;
            "Status update failed".to_string()
        } else if !has_online_rows {
            "No online servers".to_string()
        } else if self.queue_failed && !has_queue_time {
            warning = true;
            "Queue update failed".to_string()
        } else if !has_queue_time {
            "Loading queues…".to_string()
        } else {
            let measured = match (self.status_unix, self.queue_unix) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
            let mut t = match measured {
                Some(m) => format!("Data from {}", local_hm(m)),
                None => format!("Updated {}", local_hms(self.last_checked.unwrap_or(now_unix))),
            };
            if self.queue_failed {
                warning = true;
                t.push_str(" · retrying");
            }
            t
        };

        let mut tip = String::new();
        match self.status_unix {
            Some(t) => {
                tip.push_str(&format!(
                    "Server status: measured by {} at {} ({}){}",
                    self.source_name(),
                    local_hm(t),
                    format_age(now_unix - t),
                    if self.status_from_queues { ", from its queue data" } else { "" }
                ));
            }
            None => tip.push_str("Server status: not loaded yet"),
        }
        tip.push('\n');
        match self.queue_unix {
            Some(t) => tip.push_str(&format!("Queue times: measured at {} ({})", local_hm(t), format_age(now_unix - t))),
            None => tip.push_str("Queue times: not loaded yet"),
        }
        tip.push('\n');
        match self.last_checked {
            Some(t) => tip.push_str(&format!("Last checked: {}, every {}", local_hms(t), format_interval(poll_seconds))),
            None => tip.push_str("Last checked: —"),
        }
        tip.push('\n');
        match self.last_ping {
            Some(t) => tip.push_str(&format!("Latency: {} ({})", local_hms(t), format_age(now_unix - t))),
            None => tip.push_str("Latency: waiting for the first ping"),
        }
        if self.status_failed {
            tip.push_str("\nServer status: update failed; showing the last known values.");
        }
        if self.queue_failed {
            tip.push_str("\nQueue update failed; keeping the last known values while retrying.");
        }
        tip.push_str("\n\nDead by Queue measures queue times about every 20 minutes and server status once an hour;");
        tip.push_str("\nthe newer of the two decides Online/Offline.");
        Freshness { text, warning, tooltip: tip }
    }
}

/// Text for a queue cell.
pub fn queue_text(seconds: Option<u32>) -> String {
    seconds.map(format_duration).unwrap_or_else(|| "—".to_string())
}

/// CSS class for a latency value (same thresholds as the Windows app).
pub fn latency_class(ms: Option<u32>) -> &'static str {
    match ms {
        None => "lat-none",
        Some(m) if m < 80 => "lat-good",
        Some(m) if m < 130 => "lat-ok",
        Some(m) if m < 250 => "lat-bad",
        Some(_) => "lat-awful",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::Timed;

    fn poll(status: &[(&str, bool)], unix: i64, queues: &[(&str, u32)], qunix: i64) -> PollResult {
        PollResult {
            status: Some(Timed { data: status.iter().map(|(c, b)| (c.to_string(), *b)).collect(), unix: Some(unix) }),
            queues: (!queues.is_empty()).then(|| Timed {
                data: queues
                    .iter()
                    .map(|(c, s)| (c.to_string(), Queue { killer: Some(*s), survivor: Some(5) }))
                    .collect(),
                unix: Some(qunix),
            }),
            source: Some(Source::DeadByQueue),
            status_from_queues: false,
            last_seen: None,
        }
    }

    #[test]
    fn live_connection_overrides_for_two_minutes() {
        let mut m = Model::default();
        m.apply_poll(poll(&[("us-east-1", true), ("ca-central-1", false)], 1000, &[("us-east-1", 200)], 900), true, 2000);
        let t0 = Instant::now();
        assert_eq!(m.online("ca-central-1", t0), Some(false));
        assert!(m.mark_live("ca-central-1", t0, 2000));
        assert!(!m.mark_live("ca-central-1", t0, 2000), "already shown online");
        assert_eq!(m.online("ca-central-1", t0 + Duration::from_secs(119)), Some(true));
        assert_eq!(m.origin("ca-central-1", t0), Some(Origin::Live));
        assert_eq!(m.online("ca-central-1", t0 + LIVE_WINDOW), Some(false));
        assert_eq!(m.online("eu-west-1", t0), None);
    }

    #[test]
    fn queues_show_only_for_online_regions() {
        let mut m = Model::default();
        m.apply_poll(poll(&[("us-east-1", true), ("us-east-2", false)], 1000, &[("us-east-1", 200), ("us-east-2", 150)], 900), true, 2000);
        let now = Instant::now();
        assert_eq!(m.queue("us-east-1", now).unwrap().killer, Some(200));
        assert_eq!(m.queue("us-east-2", now), None);
    }

    #[test]
    fn failed_polls_keep_the_last_values() {
        let mut m = Model::default();
        m.apply_poll(poll(&[("us-east-1", true)], 1000, &[("us-east-1", 200)], 1100), true, 2000);
        m.apply_poll(PollResult::default(), true, 2100);
        assert!(m.status_failed && m.queue_failed);
        assert_eq!(m.dbq.get("us-east-1"), Some(&true));
        let f = m.freshness(false, true, 30, 2100);
        assert!(f.text.ends_with(" · retrying") && f.warning, "{}", f.text);
        assert!(f.tooltip.contains("update failed"));
        // Without queue data (window hidden) the queue state is left alone.
        m.apply_poll(poll(&[("us-east-1", true)], 1200, &[], 0), false, 2200);
        assert!(!m.status_failed && m.queue_failed);
    }

    #[test]
    fn freshness_states() {
        let mut m = Model::default();
        assert_eq!(m.freshness(false, false, 30, 0).text, "Updating…");
        m.apply_poll(PollResult::default(), true, 10);
        let f = m.freshness(false, false, 30, 10);
        assert_eq!(f.text, "Status update failed");
        assert!(f.warning);
        m.apply_poll(poll(&[("us-east-1", true)], 1000, &[], 0), true, 1000);
        assert_eq!(m.freshness(false, true, 30, 1000).text, "Queue update failed");
        assert_eq!(m.freshness(false, false, 30, 1000).text, "No online servers");
        m.apply_poll(poll(&[("us-east-1", true)], 1000, &[("us-east-1", 9)], 1500), true, 1600);
        assert_eq!(m.freshness(false, true, 60, 1600).text, format!("Data from {}", local_hm(1500)));
        assert!(m.freshness(false, true, 60, 1600).tooltip.contains("every minute"));
    }

    #[test]
    fn small_formatters() {
        assert_eq!(format_age(3), "just now");
        assert_eq!(format_age(42), "42s ago");
        assert_eq!(format_age(17 * 60 + 5), "17m ago");
        assert_eq!(format_age(3 * 3600 + 1), "3h ago");
        assert_eq!(format_interval(30), "30 seconds");
        assert_eq!(format_interval(60), "minute");
        assert_eq!(format_interval(600), "10 minutes");
        assert_eq!(latency_class(Some(79)), "lat-good");
        assert_eq!(latency_class(Some(129)), "lat-ok");
        assert_eq!(latency_class(Some(249)), "lat-bad");
        assert_eq!(latency_class(Some(250)), "lat-awful");
        assert_eq!(latency_class(None), "lat-none");
        assert_eq!(queue_text(Some(216)), "3m36s");
        assert_eq!(queue_text(None), "—");
    }

    #[test]
    fn back_online_notice_shows_for_twenty_minutes() {
        let mut m = Model::default();
        let t0 = Instant::now();
        assert!(m.apply_poll(poll(&[("ca-central-1", false)], 1000, &[], 0), false, 1000));
        assert!(m.apply_poll(poll(&[("ca-central-1", true)], 1100, &[("ca-central-1", 40)], 1100), true, 1200));
        let tip = m.status_detail("ca-central-1", t0, 1200 + 60);
        assert!(tip.contains("Came back online at"), "{tip}");
        let later = m.status_detail("ca-central-1", t0, 1200 + BACK_ONLINE_WINDOW_SECS);
        assert!(!later.contains("Came back online"), "{later}");
    }
}
