//! AWS IP ranges: which addresses belong to which region.
//!
//! Used two ways: the firewall blocks the EC2 ranges (where GameLift game servers run) of every
//! region not allowed, and the match detector maps a game server's address to its region.
//! The ranges are cached on disk and rechecked with an ETag, so the app works offline at startup.

use std::collections::BTreeSet;
use std::fs;
use std::net::Ipv4Addr;
use std::path::Path;

use serde::Deserialize;

use crate::{Error, Result, net};

pub const URL: &str = "https://ip-ranges.amazonaws.com/ip-ranges.json";
const MAX_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Prefix {
    net: u32,
    len: u8,
    region: String,
    ec2: bool,
}

/// Parsed IPv4 ranges.
#[derive(Debug, Clone, Default)]
pub struct Ranges {
    prefixes: Vec<Prefix>,
}

#[derive(Deserialize)]
struct Raw {
    prefixes: Vec<RawPrefix>,
}

#[derive(Deserialize)]
struct RawPrefix {
    ip_prefix: String,
    region: String,
    service: String,
}

impl Ranges {
    pub fn parse(json: &str) -> Result<Ranges> {
        let raw: Raw = serde_json::from_str(json).map_err(|e| Error::parse("AWS IP ranges", e))?;
        let mut prefixes: Vec<Prefix> = Vec::with_capacity(raw.prefixes.len());
        for p in raw.prefixes {
            let Some((net, len)) = parse_cidr(&p.ip_prefix) else { continue };
            let ec2 = p.service.eq_ignore_ascii_case("EC2");
            // The same prefix is listed once per service (AMAZON, EC2, …). Keep one entry.
            prefixes.push(Prefix { net, len, region: p.region, ec2 });
        }
        prefixes.sort_by(|a, b| (a.net, a.len, &a.region, !a.ec2).cmp(&(b.net, b.len, &b.region, !b.ec2)));
        prefixes.dedup_by(|b, a| {
            if a.net == b.net && a.len == b.len && a.region == b.region {
                a.ec2 |= b.ec2;
                true
            } else {
                false
            }
        });
        if prefixes.is_empty() {
            return Err(Error::parse("AWS IP ranges", "no IPv4 prefixes"));
        }
        Ok(Ranges { prefixes })
    }

    pub fn len(&self) -> usize {
        self.prefixes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.prefixes.is_empty()
    }

    /// EC2 ranges of the given regions as `a.b.c.d/n`, with ranges inside other listed ranges left
    /// out. Sorted, so equal inputs give equal rule sets.
    pub fn cidrs_for(&self, codes: &BTreeSet<String>) -> Vec<String> {
        let mut out: Vec<(u32, u8)> = Vec::new();
        for p in self.prefixes.iter().filter(|p| p.ec2 && codes.contains(&p.region)) {
            if let Some(&(net, len)) = out.last()
                && p.len >= len
                && p.net & mask(len) == net
            {
                continue;
            }
            out.push((p.net, p.len));
        }
        out.into_iter().map(|(net, len)| format!("{}/{len}", Ipv4Addr::from(net))).collect()
    }

    /// The region an address belongs to, using the most specific range. Ranges marked `GLOBAL`
    /// never answer, so a game server never shows up as "GLOBAL".
    pub fn region_for(&self, ip: Ipv4Addr) -> Option<&str> {
        let ip = u32::from(ip);
        self.prefixes
            .iter()
            .filter(|p| p.region != "GLOBAL" && ip & mask(p.len) == p.net)
            .max_by_key(|p| p.len)
            .map(|p| p.region.as_str())
    }
}

/// The cached ranges, if a readable cache exists.
pub fn load_cached(cache_file: &Path) -> Option<Ranges> {
    let text = fs::read_to_string(cache_file).ok()?;
    Ranges::parse(&text).ok()
}

/// Rechecks the ranges online (cheap when unchanged) and updates the cache. Falls back to the cache
/// when offline.
pub fn refresh(cache_file: &Path) -> Result<Ranges> {
    let etag_file = cache_file.with_extension("etag");
    let cached = load_cached(cache_file);
    let etag = cached.as_ref().and_then(|_| fs::read_to_string(&etag_file).ok());
    match net::get_if_changed(URL, etag.as_deref().map(str::trim), MAX_BYTES) {
        Ok(fetched) => match fetched.body {
            None => cached.ok_or_else(|| Error::parse("AWS IP ranges", "server said unchanged but there is no cache")),
            Some(body) => {
                let ranges = Ranges::parse(&body)?;
                if let Some(dir) = cache_file.parent() {
                    let _ = fs::create_dir_all(dir);
                }
                write_atomic(cache_file, body.as_bytes())?;
                match fetched.etag {
                    Some(tag) => {
                        let _ = fs::write(&etag_file, tag);
                    }
                    None => {
                        let _ = fs::remove_file(&etag_file);
                    }
                }
                Ok(ranges)
            }
        },
        Err(e) => {
            log::warn!("couldn't refresh AWS IP ranges: {e}");
            cached.ok_or(e)
        }
    }
}

/// The region in an EC2 reverse DNS name, e.g. `ec2-3-120-1-2.eu-central-1.compute.amazonaws.com`.
/// `compute-1.amazonaws.com` names belong to us-east-1.
pub fn region_from_reverse_dns(name: &str) -> Option<String> {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name.ends_with(".compute-1.amazonaws.com") {
        return Some("us-east-1".into());
    }
    let rest = name.strip_suffix(".compute.amazonaws.com")?;
    let region = rest.rsplit('.').next()?;
    let parts: Vec<_> = region.split('-').collect();
    let looks_right = parts.len() >= 3 && parts.last().is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()));
    looks_right.then(|| region.to_owned())
}

fn mask(len: u8) -> u32 {
    if len == 0 { 0 } else { u32::MAX << (32 - u32::from(len)) }
}

fn parse_cidr(s: &str) -> Option<(u32, u8)> {
    let (addr, len) = s.split_once('/')?;
    let addr: Ipv4Addr = addr.parse().ok()?;
    let len: u8 = len.parse().ok()?;
    (len <= 32).then(|| (u32::from(addr) & mask(len), len))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"syncToken":"1","createDate":"x","prefixes":[
        {"ip_prefix":"3.120.0.0/14","region":"eu-central-1","service":"AMAZON","network_border_group":"eu-central-1"},
        {"ip_prefix":"3.120.0.0/14","region":"eu-central-1","service":"EC2","network_border_group":"eu-central-1"},
        {"ip_prefix":"3.121.0.0/16","region":"eu-central-1","service":"EC2","network_border_group":"eu-central-1"},
        {"ip_prefix":"3.0.0.0/8","region":"GLOBAL","service":"AMAZON","network_border_group":"GLOBAL"},
        {"ip_prefix":"18.130.0.0/16","region":"eu-west-2","service":"EC2","network_border_group":"eu-west-2"},
        {"ip_prefix":"52.94.0.0/22","region":"us-east-1","service":"AMAZON","network_border_group":"us-east-1"}
    ],"ipv6_prefixes":[]}"#;

    #[test]
    fn longest_match_wins_and_global_never_answers() {
        let r = Ranges::parse(SAMPLE).expect("parse");
        assert_eq!(r.region_for("3.121.4.5".parse().expect("ip")), Some("eu-central-1"));
        assert_eq!(r.region_for("3.5.0.1".parse().expect("ip")), None);
        assert_eq!(r.region_for("18.130.9.9".parse().expect("ip")), Some("eu-west-2"));
    }

    #[test]
    fn cidrs_are_ec2_only_without_nested_ranges() {
        let r = Ranges::parse(SAMPLE).expect("parse");
        let codes: BTreeSet<String> = ["eu-central-1", "us-east-1"].iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(r.cidrs_for(&codes), vec!["3.120.0.0/14"]);
    }

    #[test]
    fn reverse_dns_names() {
        assert_eq!(
            region_from_reverse_dns("ec2-3-120-1-2.eu-central-1.compute.amazonaws.com."),
            Some("eu-central-1".into())
        );
        assert_eq!(region_from_reverse_dns("ec2-54-1-2-3.compute-1.amazonaws.com"), Some("us-east-1".into()));
        assert_eq!(region_from_reverse_dns("example.com"), None);
    }

    #[test]
    fn bad_input_is_an_error() {
        assert!(Ranges::parse("{}").is_err());
        assert!(Ranges::parse(r#"{"prefixes":[]}"#).is_err());
    }
}
