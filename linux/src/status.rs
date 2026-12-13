// Server status and queue times.
//
// Both public sources carry the same Dead by Queue measurements: kaery.fr relays DBQ with the
// same timestamps. DBQ measures two things on different clocks: /regions (online/offline) and
// /queues (queue times for every ACTIVE region; ramped-down regions are left out). /queues is
// usually the newer measurement (it was 15 min old while /regions was 47 min old), so the
// freshest one wins: when /queues is newer, a region is online exactly when it has queue data.
//
// One poll = two small requests (/regions + /queues) instead of one per region; kaery.fr is the
// fallback when DBQ fails, and /region/when ("last seen online") is only asked for when some
// region is offline. DBQ's per-region /queuetime is not used: for a ramped-down region it
// returns ANOTHER region's numbers.
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;

const REGIONS_URLS: [&str; 2] = [
    "https://api2.deadbyqueue.com/regions",
    "https://api.deadbyqueue.com/regions",
];
const QUEUES_URLS: [&str; 2] = [
    "https://api2.deadbyqueue.com/queues",
    "https://api.deadbyqueue.com/queues",
];
const WHEN_URLS: [&str; 2] = [
    "https://api2.deadbyqueue.com/region/when",
    "https://api.deadbyqueue.com/region/when",
];
const KAERY_URL: &str = "https://kaery.fr/api/matchmaking";
// DBQ answers browser-like User-Agents with an error page, so send a plain product token.
const USER_AGENT: &str = "make-your-choice";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Queue {
    pub killer: Option<u32>,
    pub survivor: Option<u32>,
}

impl Queue {
    pub fn has_data(&self) -> bool {
        self.killer.is_some() || self.survivor.is_some()
    }
    /// "Killer: 4m11s | Survivor: 14s", for tooltips and the tray.
    pub fn summary(&self) -> String {
        let part = |v: Option<u32>| v.map(format_duration).unwrap_or_else(|| "—".to_string());
        format!("Killer: {} | Survivor: {}", part(self.killer), part(self.survivor))
    }
}

/// A measurement and when the source took it (unix seconds).
#[derive(Debug, Clone, PartialEq)]
pub struct Timed<T> {
    pub data: T,
    pub unix: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    DeadByQueue,
    Kaery,
}

#[derive(Debug, Clone, Default)]
pub struct PollResult {
    /// Resolved online/offline per AWS code and the time of the data it came from; None = failed.
    pub status: Option<Timed<HashMap<String, bool>>>,
    /// Queue times for online regions; None = not requested or failed.
    pub queues: Option<Timed<HashMap<String, Queue>>>,
    pub source: Option<Source>,
    /// The online/offline view came from /queues because it was newer than /regions.
    pub status_from_queues: bool,
    /// Unix time each region was last seen online (only fetched when some region is offline).
    pub last_seen: Option<HashMap<String, i64>>,
}

/// Same format as the Windows app: "4m11s", "14s", "1h2m3s".
pub fn format_duration(seconds: u32) -> String {
    let (h, m, s) = (seconds / 3600, (seconds % 3600) / 60, seconds % 60);
    if h > 0 {
        format!("{h}h{m}m{s}s")
    } else if m > 0 {
        format!("{m}m{s}s")
    } else {
        format!("{s}s")
    }
}

fn number(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<f64>().ok().map(|f| f as i64),
        _ => None,
    }
}

fn seconds(v: Option<&Value>) -> Option<u32> {
    v.and_then(number).filter(|n| *n >= 0).map(|n| n.min(u32::MAX as i64) as u32)
}

fn iso_unix(v: Option<&Value>) -> Option<i64> {
    let s = v?.as_str()?;
    chrono::DateTime::parse_from_rfc3339(s).ok().map(|d| d.timestamp())
}

/// DBQ /regions. None when it failed to parse, or for the glitch where a mirror reports EVERY
/// region offline (never real: the stable regions are always up).
pub fn parse_dbq_regions(json: &str) -> Option<Timed<HashMap<String, bool>>> {
    let v: Value = serde_json::from_str(json).ok()?;
    let map: HashMap<String, bool> = v
        .get("regions")?
        .as_object()?
        .iter()
        .filter_map(|(k, b)| b.as_bool().map(|b| (k.clone(), b)))
        .collect();
    if map.is_empty() || !map.values().any(|&b| b) {
        return None;
    }
    Some(Timed { data: map, unix: v.get("lastupdated2").and_then(number) })
}

/// DBQ /queues, "live" mode. None when it failed or carried no regions.
pub fn parse_dbq_queues(json: &str) -> Option<Timed<HashMap<String, Queue>>> {
    let v: Value = serde_json::from_str(json).ok()?;
    let live = v.get("queues")?.get("live")?.as_object()?;
    let map: HashMap<String, Queue> = live
        .iter()
        .map(|(code, q)| {
            let role = |r: &str| seconds(q.get(r).and_then(|x| x.get("time")));
            (code.clone(), Queue { killer: role("killer"), survivor: role("survivor") })
        })
        .filter(|(_, q)| q.has_data())
        .collect();
    if map.is_empty() {
        return None;
    }
    Some(Timed { data: map, unix: v.get("lastupdated2").and_then(number) })
}

/// DBQ /region/when: unix time each region was last seen online.
pub fn parse_region_when(json: &str) -> Option<HashMap<String, i64>> {
    let v: Value = serde_json::from_str(json).ok()?;
    let map: HashMap<String, i64> = v
        .get("regions")?
        .as_object()?
        .iter()
        .filter_map(|(k, t)| number(t).map(|t| (k.clone(), t)))
        .collect();
    (!map.is_empty()).then_some(map)
}

/// kaery.fr /api/matchmaking: (region status, live queue times), each with its measurement time.
pub fn parse_kaery(
    json: &str,
) -> Option<(Option<Timed<HashMap<String, bool>>>, Option<Timed<HashMap<String, Queue>>>)> {
    let v: Value = serde_json::from_str(json).ok()?;

    let mut status = HashMap::new();
    for r in v.get("etatsRegions").and_then(|x| x.as_array()).into_iter().flatten() {
        let (Some(code), Some(etat)) = (
            r.get("region").and_then(|x| x.as_str()),
            r.get("etat").and_then(|x| x.as_str()),
        ) else {
            continue;
        };
        match etat {
            "active" => status.insert(code.to_string(), true),
            "desactivee" => status.insert(code.to_string(), false),
            _ => None,
        };
    }
    let status = (!status.is_empty() && status.values().any(|&b| b)).then(|| Timed {
        data: status,
        unix: iso_unix(v.get("regions").and_then(|r| r.get("mesureLe"))),
    });

    let mut queues = HashMap::new();
    for e in v.get("estimations").and_then(|x| x.as_array()).into_iter().flatten() {
        let s = |k: &str| e.get(k).and_then(|x| x.as_str()).unwrap_or("");
        if s("mode") != "live" || s("fraicheur") == "indisponible" || s("etatRegion") == "desactivee" {
            continue;
        }
        let q = Queue {
            killer: seconds(e.get("tueurSecondes")),
            survivor: seconds(e.get("survivantSecondes")),
        };
        if q.has_data() && !s("region").is_empty() {
            queues.insert(s("region").to_string(), q);
        }
    }
    let queues = (!queues.is_empty()).then(|| Timed {
        data: queues,
        unix: iso_unix(v.get("files").and_then(|f| f.get("mesureLe"))),
    });

    (status.is_some() || queues.is_some()).then_some((status, queues))
}

/// Combine a /regions view and a /queues view into one online/offline map: the newer
/// measurement wins. When the queue data is newer, a region is online exactly when it has queue
/// times (DBQ only measures queues for active regions). `universe` lists the codes to report even
/// when only queue data is available.
/// True when the queue measurement decides online/offline: it is newer than /regions, or
/// /regions is unavailable. A queue response listing fewer than half the known regions is
/// treated as partial and never used to mark regions offline.
pub fn queues_decide(
    regions: Option<&Timed<HashMap<String, bool>>>,
    queues: Option<&Timed<HashMap<String, Queue>>>,
) -> bool {
    match (regions, queues) {
        (_, None) => false,
        (None, Some(q)) => !q.data.is_empty(),
        (Some(r), Some(q)) => {
            let complete = q.data.len() >= (r.data.len() / 2).max(1);
            match (r.unix, q.unix) {
                (Some(rt), Some(qt)) => complete && qt > rt,
                (None, Some(_)) => complete,
                _ => false,
            }
        }
    }
}

pub fn merge_freshest(
    regions: Option<&Timed<HashMap<String, bool>>>,
    queues: Option<&Timed<HashMap<String, Queue>>>,
    universe: &[&str],
) -> Option<Timed<HashMap<String, bool>>> {
    if !queues_decide(regions, queues) {
        return regions.cloned();
    }
    let q = queues?;
    let mut codes: Vec<String> = universe.iter().map(|c| c.to_string()).collect();
    for k in regions.map(|r| r.data.keys()).into_iter().flatten().chain(q.data.keys()) {
        if !codes.contains(k) {
            codes.push(k.clone());
        }
    }
    let data = codes.into_iter().map(|c| {
        let online = q.data.contains_key(&c);
        (c, online)
    });
    Some(Timed {
        data: data.collect(),
        unix: q.unix.max(regions.and_then(|r| r.unix)),
    })
}

pub struct StatusClient {
    http: reqwest::Client,
}

impl StatusClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .unwrap_or_default();
        Self { http }
    }

    async fn text(&self, url: &str) -> Option<String> {
        let resp = self.http.get(url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        resp.text().await.ok()
    }

    async fn first<T>(&self, urls: &[&str], parse: fn(&str) -> Option<T>) -> Option<T> {
        for url in urls {
            if let Some(v) = self.text(url).await.as_deref().and_then(parse) {
                return Some(v);
            }
        }
        None
    }

    /// Query every mirror and keep the sane response with the freshest timestamp.
    async fn freshest_regions(&self) -> Option<Timed<HashMap<String, bool>>> {
        let mut best: Option<Timed<HashMap<String, bool>>> = None;
        for url in REGIONS_URLS {
            let Some(cand) = self.text(url).await.as_deref().and_then(parse_dbq_regions) else {
                continue;
            };
            let take = match &best {
                None => true,
                Some(b) => cand.unix.unwrap_or(0) > b.unix.unwrap_or(0),
            };
            if take {
                best = Some(cand);
            }
        }
        best
    }

    /// One status poll. `want_queues` is false while the window is hidden: the tray and the
    /// online notification only need /regions. `want_last_seen` gates /region/when so callers
    /// can throttle it (e.g. once every 5 minutes) instead of hitting it on every poll.
    pub async fn poll(&self, want_queues: bool, want_last_seen: bool, universe: &[&str]) -> PollResult {
        let (regions, mut queues) = tokio::join!(
            self.freshest_regions(),
            async {
                if want_queues {
                    self.first(&QUEUES_URLS, parse_dbq_queues).await
                } else {
                    None
                }
            }
        );
        let mut source = Source::DeadByQueue;
        let mut regions = regions;

        if regions.is_none() && queues.is_none() {
            // DBQ is unreachable: kaery.fr carries the same measurements.
            if let Some((ks, kq)) = self.text(KAERY_URL).await.as_deref().and_then(parse_kaery) {
                source = Source::Kaery;
                regions = ks;
                queues = if want_queues { kq } else { None };
            }
        } else if want_queues && queues.is_none() {
            if let Some((_, kq)) = self.text(KAERY_URL).await.as_deref().and_then(parse_kaery) {
                queues = kq;
            }
        }

        let status = merge_freshest(regions.as_ref(), queues.as_ref(), universe);
        let status_from_queues = status.is_some() && queues_decide(regions.as_ref(), queues.as_ref());
        let last_seen = if want_queues
            && want_last_seen
            && status.as_ref().map(|s| s.data.values().any(|on| !on)).unwrap_or(false)
        {
            self.first(&WHEN_URLS, parse_region_when).await
        } else {
            None
        };
        PollResult {
            source: status.as_ref().map(|_| source),
            status_from_queues,
            status,
            queues,
            last_seen,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGIONS: &str = r#"{"lastupdated":"2026-12-12 20:06:30","lastupdated2":1797105990,
        "regions":{"us-east-1":true,"us-east-2":true,"ca-central-1":false,"eu-west-2":true}}"#;
    const QUEUES: &str = r#"{"lastupdated":"2026-12-12 20:37:42","lastupdated2":1797107862,
        "queues":{"live":{"us-east-1":{"killer":{"time":"206"},"survivor":{"time":"6"}},
                          "eu-west-2":{"killer":{"time":"128"},"survivor":{"time":"15"}}},
                  "live-event":{"us-east-2":{"killer":{"time":"108"},"survivor":{"time":"6"}}}}}"#;

    #[test]
    fn formats_like_windows() {
        assert_eq!(format_duration(6), "6s");
        assert_eq!(format_duration(216), "3m36s");
        assert_eq!(format_duration(3723), "1h2m3s");
        let q = Queue { killer: Some(251), survivor: None };
        assert_eq!(q.summary(), "Killer: 4m11s | Survivor: —");
    }

    #[test]
    fn parses_dbq_and_rejects_all_offline_glitch() {
        let r = parse_dbq_regions(REGIONS).unwrap();
        assert_eq!(r.unix, Some(1797105990));
        assert_eq!(r.data["ca-central-1"], false);
        assert!(parse_dbq_regions(r#"{"regions":{"us-east-1":false,"eu-west-1":false}}"#).is_none());
        assert!(parse_dbq_regions("<html>").is_none());

        let q = parse_dbq_queues(QUEUES).unwrap();
        assert_eq!(q.data["us-east-1"], Queue { killer: Some(206), survivor: Some(6) });
        assert!(!q.data.contains_key("us-east-2"), "only the live mode counts");
    }

    #[test]
    fn newer_queue_data_wins() {
        let r = parse_dbq_regions(REGIONS).unwrap();
        let q = parse_dbq_queues(QUEUES).unwrap();
        let s = merge_freshest(Some(&r), Some(&q), &["us-west-2"]).unwrap();
        assert_eq!(s.unix, Some(1797107862));
        assert_eq!(s.data["us-east-1"], true);
        assert_eq!(s.data["us-east-2"], false, "no queue data in the newer measurement");
        assert_eq!(s.data["ca-central-1"], false);
        assert_eq!(s.data["us-west-2"], false, "universe codes are reported too");
    }

    #[test]
    fn older_queue_data_loses() {
        let mut r = parse_dbq_regions(REGIONS).unwrap();
        r.unix = Some(1797200000);
        let q = parse_dbq_queues(QUEUES).unwrap();
        let s = merge_freshest(Some(&r), Some(&q), &[]).unwrap();
        assert_eq!(s, r);
        // No timestamps to compare: keep /regions.
        let mut q2 = q.clone();
        q2.unix = None;
        assert_eq!(merge_freshest(Some(&parse_dbq_regions(REGIONS).unwrap()), Some(&q2), &[]).unwrap().data["us-east-2"], true);
        // /regions failed: queue presence alone.
        let only_q = merge_freshest(None, Some(&q), &["ca-central-1"]).unwrap();
        assert_eq!(only_q.data["eu-west-2"], true);
        assert_eq!(only_q.data["ca-central-1"], false);
        assert!(merge_freshest(None, None, &["us-east-1"]).is_none());
    }

    #[test]
    fn parses_kaery_fallback() {
        let k = r#"{"genereLe":"2026-12-12T20:53:28.332Z","source":"Dead by Queue",
          "files":{"mesureLe":"2026-12-12T20:37:42.000Z"},
          "regions":{"mesureLe":"2026-12-12T20:06:30.000Z"},
          "etatsRegions":[{"region":"eu-central-1","etat":"active"},{"region":"ca-central-1","etat":"desactivee","derniereActivation":"2026-12-12T17:07:15.000Z"}],
          "estimations":[
            {"region":"eu-central-1","mode":"live","tueurSecondes":134,"survivantSecondes":6,"etatRegion":"active","fraicheur":"frais"},
            {"region":"eu-central-1","mode":"live-event","tueurSecondes":99,"survivantSecondes":6,"etatRegion":"active","fraicheur":"frais"},
            {"region":"ca-central-1","mode":"live","tueurSecondes":null,"survivantSecondes":null,"etatRegion":"desactivee","fraicheur":"indisponible"}]}"#;
        let (s, q) = parse_kaery(k).unwrap();
        let s = s.unwrap();
        let q = q.unwrap();
        assert_eq!(s.unix, Some(1797105990));
        assert_eq!(q.unix, Some(1797107862));
        assert_eq!(s.data["ca-central-1"], false);
        assert_eq!(q.data["eu-central-1"], Queue { killer: Some(134), survivor: Some(6) });
        assert!(!q.data.contains_key("ca-central-1"));
        let merged = merge_freshest(Some(&s), Some(&q), &[]).unwrap();
        assert_eq!(merged.data["eu-central-1"], true);
        assert_eq!(merged.data["ca-central-1"], false);
        assert!(parse_kaery("{}").is_none());
    }

    #[test]
    fn partial_queue_response_does_not_override_regions() {
        let r = parse_dbq_regions(REGIONS).unwrap(); // 4 regions
        let mut partial = HashMap::new();
        partial.insert("us-east-1".to_string(), Queue { killer: Some(120), survivor: Some(10) });
        let q = Timed { data: partial, unix: Some(1797107862) }; // only 1 of 4 (< half)
        assert!(!queues_decide(Some(&r), Some(&q)));
        let merged = merge_freshest(Some(&r), Some(&q), &[]).unwrap();
        assert_eq!(merged.data["us-east-2"], true, "partial queues must not flip other regions offline");
    }

    #[test]
    fn parses_region_when() {
        let w = parse_region_when(r#"{"lastupdated2":1797105990,"regions":{"us-east-1":1797105990,"ca-central-1":1797095235}}"#).unwrap();
        assert_eq!(w["ca-central-1"], 1797095235);
    }
}
