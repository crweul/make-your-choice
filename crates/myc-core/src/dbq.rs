//! Dead by Queue (deadbyqueue.com): which regions are online, and queue times.
//!
//! Region status is one request for all regions. Queue times are fetched only for the server the
//! player is connected to, and only while connected, to keep requests down.

use std::collections::HashMap;

use serde_json::Value;

use crate::net;

const REGION_URLS: [&str; 2] = ["https://api2.deadbyqueue.com/regions", "https://api.deadbyqueue.com/regions"];
const QUEUE_URLS: [&str; 2] =
    ["https://api2.deadbyqueue.com/queuetime?region=", "https://api.deadbyqueue.com/queuetime?region="];
const LIMIT: u64 = 1024 * 1024;

/// Online state per AWS region code.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegionStatus {
    pub online: HashMap<String, bool>,
    /// Dead by Queue's own last update (unix seconds), to pick the fresher mirror.
    pub updated: Option<i64>,
}

/// Parses `/regions`. `None` for an empty answer, or one that says every region is offline: a
/// mirror glitch, never real.
pub fn parse_regions(json: &str) -> Option<RegionStatus> {
    let v: Value = serde_json::from_str(json).ok()?;
    let online: HashMap<String, bool> =
        v.get("regions")?.as_object()?.iter().filter_map(|(k, v)| v.as_bool().map(|b| (k.clone(), b))).collect();
    if online.is_empty() || !online.values().any(|b| *b) {
        return None;
    }
    Some(RegionStatus { online, updated: v.get("lastupdated2").and_then(Value::as_i64) })
}

/// Asks both mirrors and keeps the freshest sane answer.
pub fn fetch_regions() -> Option<RegionStatus> {
    REGION_URLS
        .iter()
        .filter_map(|url| match net::get_text(url, LIMIT) {
            Ok(text) => parse_regions(&text),
            Err(e) => {
                log::debug!("{url}: {e}");
                None
            }
        })
        .max_by_key(|s| s.updated.unwrap_or(0))
}

/// Queue times in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Queue {
    pub killer_secs: u32,
    pub survivor_secs: u32,
}

/// Parses `/queuetime`: plain text like `Killer: 10m24s | Survivor: 12s`.
pub fn parse_queue(text: &str) -> Option<Queue> {
    let mut killer = None;
    let mut survivor = None;
    for part in text.split('|') {
        let (label, value) = part.split_once(':')?;
        let secs = parse_duration(value.trim())?;
        match label.trim().to_ascii_lowercase().as_str() {
            "killer" => killer = Some(secs),
            "survivor" => survivor = Some(secs),
            _ => {}
        }
    }
    Some(Queue { killer_secs: killer?, survivor_secs: survivor? })
}

/// Queue times for one region, from the first mirror with a real answer.
pub fn fetch_queue(code: &str) -> Option<Queue> {
    if !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    QUEUE_URLS.iter().find_map(|base| net::get_text(&format!("{base}{code}"), LIMIT).ok().and_then(|t| parse_queue(&t)))
}

/// `1h2m3s`, `10m24s`, `12s`, `5m` → seconds.
fn parse_duration(s: &str) -> Option<u32> {
    let mut total: u32 = 0;
    let mut num = String::new();
    let mut any = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            num.push(c);
        } else {
            let n: u32 = num.parse().ok()?;
            num.clear();
            total = total.checked_add(match c {
                'h' => n.checked_mul(3600)?,
                'm' => n.checked_mul(60)?,
                's' => n,
                _ => return None,
            })?;
            any = true;
        }
    }
    (num.is_empty() && any).then_some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_queue_text() {
        assert_eq!(parse_queue("Killer: 10m24s | Survivor: 12s"), Some(Queue { killer_secs: 624, survivor_secs: 12 }));
        assert_eq!(parse_queue("Survivor: 1h | Killer: 5m"), Some(Queue { killer_secs: 300, survivor_secs: 3600 }));
        assert_eq!(parse_queue("HTTP 500"), None);
        assert_eq!(parse_queue("Killer: soon | Survivor: 3s"), None);
    }

    #[test]
    fn region_status_ignores_glitched_mirrors() {
        let good = r#"{"regions":{"eu-west-2":true,"us-west-1":false},"lastupdated2":1700000000}"#;
        let s = parse_regions(good).expect("status");
        assert_eq!(s.online.get("us-west-1"), Some(&false));
        assert_eq!(s.updated, Some(1_700_000_000));
        assert!(parse_regions(r#"{"regions":{"eu-west-2":false,"us-west-1":false}}"#).is_none());
        assert!(parse_regions("not json").is_none());
    }
}
