use reqwest;
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;

#[derive(Debug, Clone)]
pub struct AwsCidr {
    network: u32,
    mask: u32,
    prefix_len: u8,
    region: String,
    prefix: String,
    service: String, // AWS service tag, e.g. "EC2", "S3", "AMAZON"
}

/// What is known about a server IP: its AWS region (if any), whether it sits in AWS "GLOBAL"
/// address space, the matching service tag, and its reverse DNS name when that was consulted.
#[derive(Debug, Clone, Default)]
pub struct IpRegionInfo {
    pub region_code: Option<String>,
    pub is_aws_global: bool,
    pub service: String,
    pub reverse_dns: Option<String>,
    #[allow(dead_code)]
    pub ranges_loaded: bool,
}

impl IpRegionInfo {
    pub fn pretty_region(&self) -> Option<String> {
        self.region_code.as_deref().map(AwsIpService::get_pretty_region_name)
    }
}

#[derive(Clone)]
pub struct AwsIpService {
    cidrs: Arc<Mutex<Vec<AwsCidr>>>,
    fetch_lock: Arc<AsyncMutex<()>>,
    reverse_dns: fn(Ipv4Addr) -> Option<String>,
}

impl AwsIpService {
    pub fn new() -> Self {
        Self {
            cidrs: Arc::new(Mutex::new(Vec::new())),
            fetch_lock: Arc::new(AsyncMutex::new(())),
            reverse_dns: reverse_dns_lookup,
        }
    }

    async fn refresh(&self) -> Result<(), Box<dyn std::error::Error>> {
        let _guard = self.fetch_lock.lock().await;
        {
            let cidrs = self.cidrs.lock().unwrap();
            if !cidrs.is_empty() {
                return Ok(());
            }
        }
        let url = "https://ip-ranges.amazonaws.com/ip-ranges.json";
        let client = reqwest::Client::new();
        let resp = client
            .get(url)
            .header("User-Agent", "make-your-choice")
            .send()
            .await?
            .json::<Value>()
            .await?;

        let list = parse_ranges(&resp);
        let mut cidrs = self.cidrs.lock().unwrap();
        *cidrs = list;
        Ok(())
    }

    /// Where an IP is, as far as the AWS ranges (and reverse DNS) can tell.
    ///
    /// AWS files some address space under the pseudo-region "GLOBAL" (Global Accelerator,
    /// CloudFront, relay/anycast and cross-region EC2 pools). That is never a location, so a
    /// regional range always wins, and for an IP that only matches GLOBAL ranges (or none) the
    /// region is read from its reverse DNS name (ec2-…<region>.compute.amazonaws.com) instead.
    /// Printing GLOBAL's code verbatim is what produced "Connected to: GLOBAL" (issue #50).
    pub async fn resolve(&self, ip_str: &str) -> IpRegionInfo {
        let ranges_loaded = self.refresh().await.is_ok();
        let ip = match ip_str.parse::<IpAddr>() {
            Ok(IpAddr::V4(v4)) => v4,
            _ => return IpRegionInfo { ranges_loaded, ..Default::default() },
        };
        let (regional, global) = {
            let cidrs = self.cidrs.lock().unwrap();
            best_matches(&cidrs, u32::from(ip))
        };
        if let Some(c) = regional {
            return IpRegionInfo {
                region_code: Some(c.region),
                service: c.service,
                ranges_loaded,
                ..Default::default()
            };
        }

        let lookup = self.reverse_dns;
        let ptr = tokio::task::spawn_blocking(move || lookup(ip)).await.ok().flatten();
        IpRegionInfo {
            region_code: ptr.as_deref().and_then(region_from_reverse_dns),
            is_aws_global: global.is_some(),
            service: global.map(|g| g.service).unwrap_or_default(),
            reverse_dns: ptr,
            ranges_loaded,
        }
    }

    /// CIDR strings (e.g. "3.5.0.0/16") for the given AWS region codes. Used to firewall-block a
    /// region's game-server data plane.
    ///
    /// Scoped to the EC2 service — that's where GameLift game servers run — so we block the game-server
    /// ranges without also nuking unrelated AWS traffic (S3, CloudFront, Route53, …). This also shrinks
    /// the set ~4x (~7000 -> ~1800 CIDRs).
    pub async fn get_cidrs_for_regions(&self, codes: &std::collections::HashSet<String>) -> Vec<String> {
        let _ = self.refresh().await;
        let cidrs = self.cidrs.lock().unwrap();
        let mut set = std::collections::HashSet::new();
        for c in cidrs.iter() {
            if c.service.eq_ignore_ascii_case("EC2") && codes.contains(&c.region) {
                set.insert(c.prefix.clone());
            }
        }
        set.into_iter().collect()
    }

    pub fn get_pretty_region_name(region_code: &str) -> String {
        match region_code {
            "us-east-1" => "US East (N. Virginia)",
            "us-east-2" => "US East (Ohio)",
            "us-west-1" => "US West (N. California)",
            "us-west-2" => "US West (Oregon)",
            "ca-central-1" => "Canada (Central)",
            "ca-west-1" => "Canada West (Calgary)",
            "sa-east-1" => "South America (São Paulo)",
            "mx-central-1" => "Mexico (Central)",
            "eu-west-1" => "Europe (Ireland)",
            "eu-west-2" => "Europe (London)",
            "eu-central-1" => "Europe (Frankfurt am Main)",
            "eu-central-2" => "Europe (Zurich)",
            "eu-north-1" => "Europe (Stockholm)",
            "eu-west-3" => "Europe (Paris)",
            "eu-south-1" => "Europe (Milan)",
            "eu-south-2" => "Europe (Spain)",
            "ap-northeast-1" => "Asia Pacific (Tokyo)",
            "ap-northeast-2" => "Asia Pacific (Seoul)",
            "ap-northeast-3" => "Asia Pacific (Osaka)",
            "ap-south-1" => "Asia Pacific (Mumbai)",
            "ap-south-2" => "Asia Pacific (Hyderabad)",
            "ap-southeast-1" => "Asia Pacific (Singapore)",
            "ap-southeast-2" => "Asia Pacific (Sydney)",
            "ap-southeast-3" => "Asia Pacific (Jakarta)",
            "ap-southeast-4" => "Asia Pacific (Melbourne)",
            "ap-east-1" => "Asia Pacific (Hong Kong)",
            "af-south-1" => "Africa (Cape Town)",
            "me-south-1" => "Middle East (Bahrain)",
            "me-central-1" => "Middle East (UAE)",
            "il-central-1" => "Israel (Tel Aviv)",
            _ => region_code,
        }.to_string()
    }
}

fn parse_ranges(resp: &Value) -> Vec<AwsCidr> {
    let mut list = Vec::new();
    if let Some(prefixes) = resp.get("prefixes").and_then(|p| p.as_array()) {
        for p in prefixes {
            let ip_prefix = match p.get("ip_prefix").and_then(|v| v.as_str()) {
                Some(v) if !v.is_empty() => v,
                _ => continue,
            };

            let region = p.get("region").and_then(|v| v.as_str()).unwrap_or("");
            let service = p.get("service").and_then(|v| v.as_str()).unwrap_or("");

            if let Some((network, mask, prefix_len)) = parse_ipv4_cidr(ip_prefix) {
                list.push(AwsCidr {
                    network,
                    mask,
                    prefix_len,
                    region: region.to_string(),
                    prefix: ip_prefix.to_string(),
                    service: service.to_string(),
                });
            }
        }
    }
    list
}

/// Longest-prefix matches for `ip`, kept apart for regional and GLOBAL ranges. On a tie the more
/// specific service tag wins over the "AMAZON" umbrella entry that duplicates most prefixes.
fn best_matches(cidrs: &[AwsCidr], ip: u32) -> (Option<AwsCidr>, Option<AwsCidr>) {
    fn better(c: &AwsCidr, best: &Option<&AwsCidr>) -> bool {
        match best {
            None => true,
            Some(b) if c.prefix_len != b.prefix_len => c.prefix_len > b.prefix_len,
            Some(b) => b.service.eq_ignore_ascii_case("AMAZON") && !c.service.eq_ignore_ascii_case("AMAZON"),
        }
    }
    let mut regional: Option<&AwsCidr> = None;
    let mut global: Option<&AwsCidr> = None;
    for c in cidrs.iter().filter(|c| (ip & c.mask) == c.network) {
        let slot = if c.region.eq_ignore_ascii_case("GLOBAL") { &mut global } else { &mut regional };
        if better(c, slot) {
            *slot = Some(c);
        }
    }
    (regional.cloned(), global.cloned())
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
    let name = unsafe { std::ffi::CStr::from_ptr(host.as_ptr()) }.to_string_lossy().into_owned();
    (!name.is_empty() && name != ip.to_string()).then_some(name)
}

fn parse_ipv4_cidr(cidr: &str) -> Option<(u32, u32, u8)> {
    let mut parts = cidr.split('/');
    let ip_str = parts.next()?;
    let prefix_str = parts.next()?;
    if parts.next().is_some() {
        return None;
    }

    let ip: Ipv4Addr = ip_str.parse().ok()?;
    let prefix_len: u8 = prefix_str.parse().ok()?;
    if prefix_len > 32 {
        return None;
    }

    let ip_val = u32::from(ip);
    let mask = if prefix_len == 0 { 0 } else { u32::MAX << (32 - prefix_len) };
    let network = ip_val & mask;
    Some((network, mask, prefix_len))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RANGES: &str = r#"{ "prefixes": [
        { "ip_prefix": "13.212.0.0/15",  "region": "ap-southeast-1", "service": "EC2" },
        { "ip_prefix": "13.212.0.0/15",  "region": "ap-southeast-1", "service": "AMAZON" },
        { "ip_prefix": "75.2.0.0/17",    "region": "GLOBAL",         "service": "AMAZON" },
        { "ip_prefix": "75.2.0.0/17",    "region": "GLOBAL",         "service": "GLOBALACCELERATOR" },
        { "ip_prefix": "15.177.0.0/18",  "region": "GLOBAL",         "service": "EC2" },
        { "ip_prefix": "15.177.82.0/24", "region": "ap-southeast-1", "service": "ROUTE53_HEALTHCHECKS" }
    ] }"#;

    fn service(ptr: fn(Ipv4Addr) -> Option<String>) -> AwsIpService {
        let s = AwsIpService { reverse_dns: ptr, ..AwsIpService::new() };
        *s.cidrs.lock().unwrap() = parse_ranges(&serde_json::from_str(RANGES).unwrap());
        s
    }

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
    }

    #[test]
    fn regional_range_wins() {
        let info = rt().block_on(service(|_| panic!("no PTR lookup expected")).resolve("13.213.10.20"));
        assert_eq!(info.region_code.as_deref(), Some("ap-southeast-1"));
        assert_eq!(info.pretty_region().as_deref(), Some("Asia Pacific (Singapore)"));
        assert!(!info.is_aws_global);
        assert_eq!(info.service, "EC2");
    }

    #[test]
    fn global_range_is_never_a_region() {
        let info = rt().block_on(service(|_| None).resolve("75.2.1.2"));
        assert_eq!(info.region_code, None);
        assert!(info.is_aws_global);
        assert_eq!(info.service, "GLOBALACCELERATOR");
    }

    #[test]
    fn global_range_falls_back_to_reverse_dns() {
        let info = rt().block_on(
            service(|_| Some("ec2-15-177-49-211.ap-southeast-1.compute.amazonaws.com".into())).resolve("15.177.49.211"),
        );
        assert_eq!(info.region_code.as_deref(), Some("ap-southeast-1"));
        assert!(info.is_aws_global);
    }

    #[test]
    fn more_specific_regional_range_inside_global_wins() {
        let info = rt().block_on(service(|_| panic!("no PTR lookup expected")).resolve("15.177.82.9"));
        assert_eq!(info.region_code.as_deref(), Some("ap-southeast-1"));
        assert!(!info.is_aws_global);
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
