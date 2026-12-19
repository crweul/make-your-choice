//! Dead by Queue (deadbyqueue.com): which regions are online, and queue times.
//!
//! Region status comes from two requests that each cover all regions: `/regions`, measured about
//! once an hour, and `/queues`, measured about every 19 minutes. The newer of the two decides.
//! Queue times are fetched only for the server the player is connected to, and only while
//! connected, to keep requests down.

use std::collections::HashMap;

use serde_json::Value;

use crate::net;

const REGION_URLS: [&str; 2] = ["https://api2.deadbyqueue.com/regions", "https://api.deadbyqueue.com/regions"];
const QUEUES_URLS: [&str; 2] = ["https://api2.deadbyqueue.com/queues", "https://api.deadbyqueue.com/queues"];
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

/// Parses `/queues`, which lists queue times only for the regions that are up: each region it
/// lists is online. `None` when it lists none.
pub fn parse_queues(json: &str) -> Option<RegionStatus> {
    let v: Value = serde_json::from_str(json).ok()?;
    let online: HashMap<String, bool> =
        v.get("queues")?.get("live")?.as_object()?.keys().map(|code| (code.clone(), true)).collect();
    if online.is_empty() {
        return None;
    }
    Some(RegionStatus { online, updated: v.get("lastupdated2").and_then(Value::as_i64) })
}

/// The newer of the two answers decides. A region `/regions` knows that a newer `/queues` leaves
/// out is offline. A `/queues` answer listing fewer than half the regions `/regions` knows is
/// taken as incomplete and decides nothing.
pub fn merge(regions: Option<RegionStatus>, queues: Option<RegionStatus>) -> Option<RegionStatus> {
    let Some(queues) = queues else { return regions };
    let Some(regions) = regions else { return Some(queues) };
    let newer = queues.updated.unwrap_or(0) > regions.updated.unwrap_or(0);
    if !newer || queues.online.len() * 2 < regions.online.len() {
        return Some(regions);
    }
    let mut online: HashMap<String, bool> =
        regions.online.keys().map(|code| (code.clone(), queues.online.contains_key(code))).collect();
    online.extend(queues.online);
    Some(RegionStatus { online, updated: queues.updated })
}

/// Which regions are online, from both requests on both mirrors.
pub fn fetch_status() -> Option<RegionStatus> {
    merge(freshest(&REGION_URLS, parse_regions), freshest(&QUEUES_URLS, parse_queues))
}

/// Asks both mirrors and keeps the freshest sane answer.
fn freshest(urls: &[&str], parse: fn(&str) -> Option<RegionStatus>) -> Option<RegionStatus> {
    urls.iter()
        .filter_map(|url| match net::get_text(url, LIMIT) {
            Ok(text) => parse(&text),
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

    #[test]
    fn queues_list_the_regions_that_are_up() {
        let json = r#"{"lastupdated2":1700000900,"queues":{
            "live":{"eu-west-2":{"killer":{"time":"154"},"survivor":{"time":"6"}},"us-west-1":{"killer":{"time":335}}},
            "live-event":{"ap-south-1":{"killer":{"time":"21"},"survivor":{"time":"128"}}}}}"#;
        let s = parse_queues(json).expect("queues");
        assert_eq!(s.updated, Some(1_700_000_900));
        let mut up: Vec<_> = s.online.keys().map(String::as_str).collect();
        up.sort_unstable();
        assert_eq!(up, ["eu-west-2", "us-west-1"]);
        assert!(parse_queues(r#"{"queues":{"live":{}}}"#).is_none());
        assert!(parse_queues("not json").is_none());
    }

    fn status(at: i64, regions: &[(&str, bool)]) -> RegionStatus {
        RegionStatus { online: regions.iter().map(|(c, b)| ((*c).to_owned(), *b)).collect(), updated: Some(at) }
    }

    #[test]
    fn the_newer_answer_decides() {
        let regions = status(1000, &[("eu-west-2", true), ("us-west-1", true), ("ca-central-1", false)]);
        let queues = status(2000, &[("eu-west-2", true), ("ca-central-1", true)]);

        let merged = merge(Some(regions.clone()), Some(queues.clone())).expect("status");
        assert_eq!(merged, status(2000, &[("eu-west-2", true), ("us-west-1", false), ("ca-central-1", true)]));

        let older = RegionStatus { updated: Some(500), ..queues.clone() };
        assert_eq!(merge(Some(regions.clone()), Some(older)), Some(regions.clone()));
        assert_eq!(merge(Some(regions.clone()), None), Some(regions.clone()));
        assert_eq!(merge(None, Some(queues.clone())), Some(queues));
        assert_eq!(merge(None, None), None);
    }

    #[test]
    fn an_incomplete_queues_answer_decides_nothing() {
        let regions = status(1000, &[("a-1", true), ("b-1", true), ("c-1", true), ("d-1", true), ("e-1", true)]);
        let queues = status(2000, &[("a-1", true), ("b-1", true)]);
        assert_eq!(merge(Some(regions.clone()), Some(queues)), Some(regions));
    }
}
