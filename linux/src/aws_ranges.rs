// AWS IP ranges (ip-ranges.json): which region a game server IP belongs to, and which CIDRs to
// firewall for Enforced mode.
//
// The 2.7 MB list is cached in $XDG_CACHE_HOME/make-your-choice/ (ip-ranges.json + its ETag),
// loaded instantly at startup and revalidated in the background with If-None-Match once it is
// over a day old (a 304 costs no download). Offline, the cache is used at any age. A corrupt
// cache is discarded and fetched again; with no cache and no network, downloads are retried at
// most once a minute.
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const IP_RANGES_URL: &str = "https://ip-ranges.amazonaws.com/ip-ranges.json";
const CACHE_FILE: &str = "ip-ranges.json";
const META_FILE: &str = "ip-ranges.meta.json";
const MAX_AGE: Duration = Duration::from_secs(24 * 3600);
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(60);
const REVALIDATE_MIN_GAP: Duration = Duration::from_secs(600);
// A real ip-ranges.json has ~10,000 IPv4 prefixes; anything tiny is a broken download.
const MIN_PREFIXES: usize = 100;

#[derive(Debug, Clone, Copy)]
struct Cidr {
    network: u32,
    prefix_len: u8,
    region: u16,
    service: u16,
}

impl Cidr {
    fn mask(&self) -> u32 {
        if self.prefix_len == 0 { 0 } else { u32::MAX << (32 - self.prefix_len) }
    }
    fn contains(&self, ip: u32) -> bool {
        ip & self.mask() == self.network
    }
}

/// Parsed ranges with region/service names interned, so each range is 12 bytes instead of
/// three heap strings.
#[derive(Debug, Default)]
struct Table {
    cidrs: Vec<Cidr>,
    regions: Vec<String>,
    services: Vec<String>,
}

#[derive(Deserialize)]
struct RangesDoc<'a> {
    #[serde(borrow, default)]
    prefixes: Vec<PrefixDoc<'a>>,
}

#[derive(Deserialize)]
struct PrefixDoc<'a> {
    #[serde(borrow, default)]
    ip_prefix: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    region: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    service: Option<Cow<'a, str>>,
}

fn intern(list: &mut Vec<String>, value: &str) -> u16 {
    if let Some(i) = list.iter().position(|v| v == value) {
        return i as u16;
    }
    list.push(value.to_string());
    (list.len() - 1) as u16
}

impl Table {
    fn parse(json: &str) -> Option<Table> {
        let doc: RangesDoc = serde_json::from_str(json).ok()?;
        let mut t = Table::default();
        for p in doc.prefixes {
            let Some((network, prefix_len)) = p.ip_prefix.as_deref().and_then(parse_ipv4_cidr) else {
                continue;
            };
            let region = intern(&mut t.regions, p.region.as_deref().unwrap_or(""));
            let service = intern(&mut t.services, p.service.as_deref().unwrap_or(""));
            t.cidrs.push(Cidr { network, prefix_len, region, service });
        }
        (t.cidrs.len() >= MIN_PREFIXES || cfg!(test) && !t.cidrs.is_empty()).then_some(t)
    }

    fn region(&self, c: &Cidr) -> &str {
        &self.regions[c.region as usize]
    }
    fn service(&self, c: &Cidr) -> &str {
        &self.services[c.service as usize]
    }

    /// Longest-prefix matches, kept apart for regional and GLOBAL ranges. On a tie the specific
    /// service tag beats the "AMAZON" umbrella entry that duplicates most prefixes.
    fn best_matches(&self, ip: u32) -> (Option<Cidr>, Option<Cidr>) {
        let better = |c: &Cidr, best: &Option<Cidr>| match best {
            None => true,
            Some(b) if c.prefix_len != b.prefix_len => c.prefix_len > b.prefix_len,
            Some(b) => {
                self.service(b).eq_ignore_ascii_case("AMAZON")
                    && !self.service(c).eq_ignore_ascii_case("AMAZON")
            }
        };
        let (mut regional, mut global) = (None, None);
        for c in self.cidrs.iter().filter(|c| c.contains(ip)) {
            let slot = if self.region(c).eq_ignore_ascii_case("GLOBAL") { &mut global } else { &mut regional };
            if better(c, slot) {
                *slot = Some(*c);
            }
        }
        (regional, global)
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Meta {
    etag: Option<String>,
    validated_unix: u64,
}

/// What is known about a server IP: its AWS region (if any), whether it sits in AWS "GLOBAL"
/// address space, the matching service tag, and its reverse DNS name when that was consulted.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IpRegionInfo {
    pub region_code: Option<String>,
    pub is_aws_global: bool,
    pub service: String,
    pub reverse_dns: Option<String>,
    pub ranges_loaded: bool,
}

impl IpRegionInfo {
    pub fn pretty_region(&self) -> Option<String> {
        self.region_code.as_deref().map(crate::region::pretty_name)
    }
}

struct Inner {
    table: RwLock<Arc<Table>>,
    generation: AtomicU64,
    fetch_lock: tokio::sync::Mutex<()>,
    last_failure: Mutex<Option<Instant>>,
    last_attempt: Mutex<Option<Instant>>,
    meta: Mutex<Meta>,
    cache_dir: Option<PathBuf>,
    http: reqwest::Client,
}

#[derive(Clone)]
pub struct AwsIpService {
    inner: Arc<Inner>,
    reverse_dns: fn(Ipv4Addr) -> Option<String>,
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl AwsIpService {
    pub fn new(cache_dir: Option<PathBuf>) -> Self {
        let http = reqwest::Client::builder()
            .user_agent("make-your-choice")
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_default();
        Self {
            inner: Arc::new(Inner {
                table: RwLock::new(Arc::new(Table::default())),
                generation: AtomicU64::new(0),
                fetch_lock: tokio::sync::Mutex::new(()),
                last_failure: Mutex::new(None),
                last_attempt: Mutex::new(None),
                meta: Mutex::new(Meta::default()),
                cache_dir,
                http,
            }),
            reverse_dns: reverse_dns_lookup,
        }
    }

    pub fn default_cache_dir() -> Option<PathBuf> {
        dirs::cache_dir().map(|d| d.join("make-your-choice"))
    }

    /// Bumped every time a new table is installed; callers drop answers from older generations.
    pub fn generation(&self) -> u64 {
        self.inner.generation.load(Ordering::Acquire)
    }

    fn snapshot(&self) -> Arc<Table> {
        self.inner.table.read().unwrap().clone()
    }

    pub fn is_loaded(&self) -> bool {
        !self.snapshot().cidrs.is_empty()
    }

    fn install(&self, table: Table) {
        *self.inner.table.write().unwrap() = Arc::new(table);
        self.inner.generation.fetch_add(1, Ordering::AcqRel);
    }

    fn cache_path(&self, file: &str) -> Option<PathBuf> {
        self.inner.cache_dir.as_ref().map(|d| d.join(file))
    }

    /// Load the disk cache (blocking file read + parse). A corrupt cache is deleted.
    pub fn load_cache(&self) -> bool {
        let Some(path) = self.cache_path(CACHE_FILE) else { return false };
        let Ok(json) = std::fs::read_to_string(&path) else { return false };
        match Table::parse(&json) {
            Some(t) => {
                let meta = self
                    .cache_path(META_FILE)
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .and_then(|m| serde_json::from_str::<Meta>(&m).ok())
                    .unwrap_or_default();
                *self.inner.meta.lock().unwrap() = meta;
                self.install(t);
                true
            }
            None => {
                eprintln!("AWS ranges: cache at {path:?} is unreadable; discarding it.");
                let _ = std::fs::remove_file(&path);
                if let Some(m) = self.cache_path(META_FILE) {
                    let _ = std::fs::remove_file(m);
                }
                false
            }
        }
    }

    fn write_cache(&self, json: &str, meta: &Meta) {
        let (Some(dir), Some(file), Some(meta_file)) =
            (self.inner.cache_dir.as_ref(), self.cache_path(CACHE_FILE), self.cache_path(META_FILE))
        else {
            return;
        };
        let _ = std::fs::create_dir_all(dir);
        let write_atomic = |path: &Path, data: &[u8]| {
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, data).and_then(|_| std::fs::rename(&tmp, path))
        };
        if write_atomic(&file, json.as_bytes()).is_ok() {
            let _ = write_atomic(&meta_file, serde_json::to_string(meta).unwrap_or_default().as_bytes());
        }
    }

    fn save_meta(&self) {
        if let Some(p) = self.cache_path(META_FILE) {
            let m = serde_json::to_string(&*self.inner.meta.lock().unwrap()).unwrap_or_default();
            let _ = std::fs::write(p, m);
        }
    }

    fn validated_age(&self) -> Duration {
        let v = self.inner.meta.lock().unwrap().validated_unix;
        Duration::from_secs(now_unix().saturating_sub(v))
    }

    /// Make sure some ranges are loaded: the cache first, then a download (no more than once a
    /// minute after a failure). Returns whether ranges are available.
    pub async fn ensure_loaded(&self) -> bool {
        if self.is_loaded() {
            return true;
        }
        let _guard = self.inner.fetch_lock.lock().await;
        if self.is_loaded() {
            return true;
        }
        let me = self.clone();
        if tokio::task::spawn_blocking(move || me.load_cache()).await.unwrap_or(false) {
            return true;
        }
        let recently_failed = self
            .inner
            .last_failure
            .lock()
            .unwrap()
            .map(|t| t.elapsed() < RETRY_AFTER_FAILURE)
            .unwrap_or(false);
        if recently_failed {
            return false;
        }
        self.download(false).await.is_ok() && self.is_loaded()
    }

    /// Revalidate when the data is over a day old (and no attempt was made in the last ten
    /// minutes). Cheap when nothing changed: the server answers 304.
    pub async fn revalidate_if_stale(&self) {
        if self.is_loaded() && self.validated_age() < MAX_AGE {
            return;
        }
        {
            let mut last = self.inner.last_attempt.lock().unwrap();
            if last.map(|t| t.elapsed() < REVALIDATE_MIN_GAP).unwrap_or(false) {
                return;
            }
            *last = Some(Instant::now());
        }
        let _guard = self.inner.fetch_lock.lock().await;
        let conditional = self.is_loaded();
        let _ = self.download(conditional).await;
    }

    /// GET ip-ranges.json (with If-None-Match when `conditional`). Caller holds fetch_lock.
    async fn download(&self, conditional: bool) -> Result<(), String> {
        let mut req = self.inner.http.get(IP_RANGES_URL);
        let etag = self.inner.meta.lock().unwrap().etag.clone();
        if let (true, Some(tag)) = (conditional, etag) {
            req = req.header(reqwest::header::IF_NONE_MATCH, tag);
        }
        let result = async {
            let resp = req.send().await.map_err(|e| e.to_string())?;
            if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
                self.inner.meta.lock().unwrap().validated_unix = now_unix();
                self.save_meta();
                return Ok(());
            }
            if !resp.status().is_success() {
                return Err(format!("HTTP {}", resp.status()));
            }
            let new_etag = resp
                .headers()
                .get(reqwest::header::ETAG)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            let body = resp.text().await.map_err(|e| e.to_string())?;
            let parsed = tokio::task::spawn_blocking(move || Table::parse(&body).map(|t| (t, body)))
                .await
                .map_err(|e| e.to_string())?;
            let (table, body) = parsed.ok_or("unparseable ip-ranges.json")?;
            let meta = Meta { etag: new_etag, validated_unix: now_unix() };
            self.write_cache(&body, &meta);
            *self.inner.meta.lock().unwrap() = meta;
            self.install(table);
            Ok(())
        }
        .await;
        if result.is_err() {
            *self.inner.last_failure.lock().unwrap() = Some(Instant::now());
        }
        result
    }

    /// Where an IP is, as far as the AWS ranges (and reverse DNS) can tell.
    ///
    /// AWS files some address space under the pseudo-region "GLOBAL" (Global Accelerator,
    /// CloudFront, relay/anycast and cross-region EC2 pools). That is never a location, so a
    /// regional range always wins, and for an IP that only matches GLOBAL ranges (or none) the
    /// region is read from its reverse DNS name (ec2-…<region>.compute.amazonaws.com) instead.
    /// Printing GLOBAL's code verbatim is what produced "Connected to: GLOBAL" (issue #50).
    pub async fn resolve(&self, ip: Ipv4Addr) -> IpRegionInfo {
        let ranges_loaded = self.ensure_loaded().await;
        let table = self.snapshot();
        let (regional, global) = table.best_matches(u32::from(ip));
        if let Some(c) = regional {
            return IpRegionInfo {
                region_code: Some(table.region(&c).to_string()),
                service: table.service(&c).to_string(),
                ranges_loaded,
                ..Default::default()
            };
        }
        let lookup = self.reverse_dns;
        let ptr = tokio::task::spawn_blocking(move || lookup(ip)).await.ok().flatten();
        let info = IpRegionInfo {
            region_code: ptr.as_deref().and_then(region_from_reverse_dns),
            is_aws_global: global.is_some(),
            service: global.map(|g| table.service(&g).to_string()).unwrap_or_default(),
            reverse_dns: ptr,
            ranges_loaded,
        };
        if info.region_code.is_none() && ranges_loaded {
            // Unplaceable: maybe the ranges are stale. Check in the background (rate-limited).
            let me = self.clone();
            tokio::spawn(async move { me.revalidate_if_stale().await });
        }
        info
    }

    /// CIDR strings (e.g. "3.5.0.0/16") of the EC2 ranges (where GameLift game servers run) for
    /// the given region codes. Scoping to EC2 leaves unrelated AWS traffic alone and keeps the
    /// set ~4x smaller.
    pub async fn get_cidrs_for_regions(&self, codes: &std::collections::HashSet<String>) -> Vec<String> {
        self.ensure_loaded().await;
        let table = self.snapshot();
        let mut out: Vec<String> = table
            .cidrs
            .iter()
            .filter(|c| table.service(c).eq_ignore_ascii_case("EC2") && codes.contains(table.region(c)))
            .map(|c| format!("{}/{}", Ipv4Addr::from(c.network), c.prefix_len))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    #[cfg(test)]
    fn with_table(json: &str, ptr: fn(Ipv4Addr) -> Option<String>) -> Self {
        let mut s = Self::new(None);
        s.reverse_dns = ptr;
        s.install(Table::parse(json).unwrap());
        // Freshly validated, so an unresolved lookup doesn't start a background download.
        s.inner.meta.lock().unwrap().validated_unix = now_unix();
        s
    }
}

/// The AWS region named in an EC2 reverse DNS name, or None. "ec2-1-2-3-4.eu-west-2.compute.amazonaws.com"
/// gives "eu-west-2"; us-east-1 uses "ec2-1-2-3-4.compute-1.amazonaws.com".
pub fn region_from_reverse_dns(host: &str) -> Option<String> {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.ends_with(".compute-1.amazonaws.com") {
        return Some("us-east-1".to_string());
    }
    let rest = host.strip_suffix(".compute.amazonaws.com")?;
    let region = rest.rsplit('.').next()?;
    // <letters>-<letters>[-<letters>…]-<digits>, e.g. "ap-southeast-1", "us-gov-west-1"
    let parts: Vec<&str> = region.split('-').collect();
    let (last, words) = parts.split_last()?;
    let ok = words.len() >= 2
        && words[0].len() == 2
        && words.iter().all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase()))
        && !last.is_empty()
        && last.bytes().all(|b| b.is_ascii_digit());
    ok.then(|| region.to_string())
}

/// PTR name for an IPv4 address via getnameinfo, or None when there is no record.
fn reverse_dns_lookup(ip: Ipv4Addr) -> Option<String> {
    let addr = libc::sockaddr_in {
        sin_family: libc::AF_INET as libc::sa_family_t,
        sin_port: 0,
        sin_addr: libc::in_addr { s_addr: u32::from(ip).to_be() },
        sin_zero: [0; 8],
    };
    let mut host = [0 as libc::c_char; 1025];
    // SAFETY: addr is a valid sockaddr_in and host a writable buffer of the given length.
    let rc = unsafe {
        libc::getnameinfo(
            &addr as *const libc::sockaddr_in as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
            host.as_mut_ptr(),
            host.len() as libc::socklen_t,
            std::ptr::null_mut(),
            0,
            libc::NI_NAMEREQD,
        )
    };
    if rc != 0 {
        return None;
    }
    // SAFETY: getnameinfo NUL-terminates the host buffer on success.
    let name = unsafe { std::ffi::CStr::from_ptr(host.as_ptr()) }.to_string_lossy().into_owned();
    (!name.is_empty() && name != ip.to_string()).then_some(name)
}

pub fn parse_ipv4_cidr(cidr: &str) -> Option<(u32, u8)> {
    let (ip, len) = cidr.split_once('/')?;
    let ip: Ipv4Addr = ip.parse().ok()?;
    let len: u8 = len.parse().ok()?;
    if len > 32 {
        return None;
    }
    let mask = if len == 0 { 0 } else { u32::MAX << (32 - len) };
    Some((u32::from(ip) & mask, len))
}


#[cfg(test)]
mod tests {
    use super::*;

    const RANGES: &str = r#"{ "syncToken": "1", "prefixes": [
        { "ip_prefix": "13.212.0.0/15",  "region": "ap-southeast-1", "service": "EC2" },
        { "ip_prefix": "13.212.0.0/15",  "region": "ap-southeast-1", "service": "AMAZON" },
        { "ip_prefix": "75.2.0.0/17",    "region": "GLOBAL",         "service": "AMAZON" },
        { "ip_prefix": "75.2.0.0/17",    "region": "GLOBAL",         "service": "GLOBALACCELERATOR" },
        { "ip_prefix": "15.177.0.0/18",  "region": "GLOBAL",         "service": "EC2" },
        { "ip_prefix": "15.177.82.0/24", "region": "ap-southeast-1", "service": "ROUTE53_HEALTHCHECKS" },
        { "ip_prefix": "3.5.0.0/19",     "region": "us-east-2",      "service": "EC2" }
    ], "ipv6_prefixes": [ { "ipv6_prefix": "2600:1f14::/35", "region": "us-west-2", "service": "EC2" } ] }"#;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
    }

    fn ip(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn regional_range_wins() {
        let s = AwsIpService::with_table(RANGES, |_| panic!("no PTR lookup expected"));
        let info = rt().block_on(s.resolve(ip("13.213.10.20")));
        assert_eq!(info.region_code.as_deref(), Some("ap-southeast-1"));
        assert_eq!(info.pretty_region().as_deref(), Some("Asia Pacific (Singapore)"));
        assert!(!info.is_aws_global);
        assert_eq!(info.service, "EC2");
    }

    #[test]
    fn global_range_is_never_a_region() {
        let s = AwsIpService::with_table(RANGES, |_| None);
        let info = rt().block_on(s.resolve(ip("75.2.1.2")));
        assert_eq!(info.region_code, None);
        assert!(info.is_aws_global);
        assert_eq!(info.service, "GLOBALACCELERATOR");
    }

    #[test]
    fn global_range_falls_back_to_reverse_dns() {
        let s = AwsIpService::with_table(RANGES, |_| {
            Some("ec2-15-177-49-211.ap-southeast-1.compute.amazonaws.com".into())
        });
        let info = rt().block_on(s.resolve(ip("15.177.49.211")));
        assert_eq!(info.region_code.as_deref(), Some("ap-southeast-1"));
        assert!(info.is_aws_global);
    }

    #[test]
    fn more_specific_regional_range_inside_global_wins() {
        let s = AwsIpService::with_table(RANGES, |_| panic!("no PTR lookup expected"));
        let info = rt().block_on(s.resolve(ip("15.177.82.9")));
        assert_eq!(info.region_code.as_deref(), Some("ap-southeast-1"));
        assert!(!info.is_aws_global);
    }

    #[test]
    fn firewall_cidrs_are_ec2_only() {
        let s = AwsIpService::with_table(RANGES, |_| None);
        let codes = ["ap-southeast-1".to_string(), "us-east-2".to_string()].into_iter().collect();
        let cidrs = rt().block_on(s.get_cidrs_for_regions(&codes));
        assert_eq!(cidrs, vec!["13.212.0.0/15".to_string(), "3.5.0.0/19".to_string()]);
    }

    #[test]
    fn cache_loads_and_corrupt_cache_is_discarded() {
        let dir = crate::testutil::temp_dir("aws-cache");
        std::fs::write(dir.join(CACHE_FILE), RANGES).unwrap();
        std::fs::write(dir.join(META_FILE), r#"{"etag":"\"abc\"","validated_unix":1}"#).unwrap();
        let s = AwsIpService::new(Some(dir.clone()));
        assert_eq!(s.generation(), 0);
        assert!(s.load_cache());
        assert!(s.is_loaded());
        assert_eq!(s.generation(), 1);
        assert_eq!(s.inner.meta.lock().unwrap().etag.as_deref(), Some("\"abc\""));
        assert!(s.validated_age() > MAX_AGE, "an old validation time makes it stale");

        std::fs::write(dir.join(CACHE_FILE), "{\"prefixes\": [truncated").unwrap();
        let s2 = AwsIpService::new(Some(dir.clone()));
        assert!(!s2.load_cache());
        assert!(!dir.join(CACHE_FILE).exists(), "corrupt cache removed");
        assert!(!s2.is_loaded());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn written_cache_round_trips() {
        let dir = crate::testutil::temp_dir("aws-write");
        let s = AwsIpService::new(Some(dir.clone()));
        s.write_cache(RANGES, &Meta { etag: Some("\"e1\"".into()), validated_unix: now_unix() });
        let s2 = AwsIpService::new(Some(dir.clone()));
        assert!(s2.load_cache());
        assert!(s2.validated_age() < Duration::from_secs(60));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn no_cache_no_network_waits_a_minute() {
        let s = AwsIpService::new(None);
        *s.inner.last_failure.lock().unwrap() = Some(Instant::now());
        assert!(!rt().block_on(s.ensure_loaded()), "no download attempt right after a failure");
    }

    #[test]
    fn reverse_dns_names() {
        assert_eq!(region_from_reverse_dns("ec2-18-168-1-44.eu-west-2.compute.amazonaws.com").as_deref(), Some("eu-west-2"));
        assert_eq!(region_from_reverse_dns("ec2-44-192-1-44.compute-1.amazonaws.com").as_deref(), Some("us-east-1"));
        assert_eq!(region_from_reverse_dns("EC2-3-0-0-1.AP-SOUTHEAST-1.COMPUTE.AMAZONAWS.COM.").as_deref(), Some("ap-southeast-1"));
        assert_eq!(region_from_reverse_dns("ec2-1-2-3-4.us-gov-west-1.compute.amazonaws.com").as_deref(), Some("us-gov-west-1"));
        assert_eq!(region_from_reverse_dns("a1b2c3.awsglobalaccelerator.com"), None);
        assert_eq!(region_from_reverse_dns("server-54-230-198-145.lhr50.r.cloudfront.net"), None);
        assert_eq!(region_from_reverse_dns(""), None);
    }
}
