// DNS lookups that ignore /etc/hosts.
//
// Universal Redirect resolves the chosen region's endpoints and writes those IPs into the hosts
// file for every region. The normal resolver reads /etc/hosts first, so once a redirect (or a
// Gatekeep 0.0.0.0 block) is in place the next redirect got the OLD answer back (issue #5), and
// latency checks of blocked regions failed. These queries go straight to the DNS servers.
//
// systemd-resolved's stub (127.0.0.53) also answers from /etc/hosts, so when it is configured the
// upstream servers it uses (/run/systemd/resolve/resolv.conf) are asked instead.
use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

const QUERY_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_SERVERS: usize = 3;
const SYSTEMD_STUB: IpAddr = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 53));
/// Last-resort resolvers used only when every system nameserver either fails or answers with
/// 0.0.0.0/loopback (e.g. local dnsmasq, an unreadable systemd-resolved stub, or WSL's DNS proxy
/// reading a blocked hosts file).
const FALLBACK_SERVERS: [IpAddr; 2] = [
    IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
    IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
];

pub fn random_u64() -> u64 {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(Instant::now().elapsed().as_nanos() ^ std::process::id() as u128);
    h.finish()
}

fn parse_resolv_conf(text: &str) -> Vec<IpAddr> {
    text.lines()
        .filter_map(|l| {
            let mut parts = l.split_whitespace();
            (parts.next()? == "nameserver").then(|| parts.next()?.parse::<IpAddr>().ok())?
        })
        .collect()
}

/// The servers to ask: /etc/resolv.conf's, except that a systemd-resolved stub is replaced by
/// the upstream servers behind it when they are known.
pub fn choose_nameservers(etc_resolv: &str, systemd_upstream: Option<&str>) -> Vec<IpAddr> {
    let mut servers = parse_resolv_conf(etc_resolv);
    if servers.contains(&SYSTEMD_STUB) {
        let upstream: Vec<IpAddr> = systemd_upstream
            .map(parse_resolv_conf)
            .unwrap_or_default()
            .into_iter()
            .filter(|ip| !ip.is_loopback())
            .collect();
        if !upstream.is_empty() {
            servers = upstream;
        }
    }
    servers.truncate(MAX_SERVERS);
    servers
}

fn system_nameservers() -> Vec<IpAddr> {
    let etc = std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
    let upstream = std::fs::read_to_string("/run/systemd/resolve/resolv.conf").ok();
    choose_nameservers(&etc, upstream.as_deref())
}

/// A standard recursive A query for `name`.
pub fn build_query(id: u16, name: &str) -> Option<Vec<u8>> {
    let name = name.trim_end_matches('.');
    if name.is_empty() || name.len() > 253 {
        return None;
    }
    let mut q = Vec::with_capacity(18 + name.len());
    q.extend_from_slice(&id.to_be_bytes());
    q.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]); // RD; 1 question
    for label in name.split('.') {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.extend_from_slice(&[0, 0, 1, 0, 1]); // root, QTYPE A, QCLASS IN
    Some(q)
}

/// Skip a (possibly compressed) name; returns the offset just past it.
fn skip_name(buf: &[u8], mut pos: usize) -> Option<usize> {
    loop {
        let len = *buf.get(pos)? as usize;
        if len == 0 {
            return Some(pos + 1);
        }
        if len & 0xC0 == 0xC0 {
            buf.get(pos + 1)?;
            return Some(pos + 2); // a pointer ends the name
        }
        pos += 1 + len;
    }
}

/// The A records of a response to query `id`, or None for a mismatched, failed or truncated one.
pub fn parse_response(buf: &[u8], id: u16) -> Option<Vec<Ipv4Addr>> {
    if buf.len() < 12 || u16::from_be_bytes([buf[0], buf[1]]) != id {
        return None;
    }
    let flags = u16::from_be_bytes([buf[2], buf[3]]);
    if flags & 0x8000 == 0 || flags & 0x0200 != 0 || flags & 0x000F != 0 {
        return None; // not a response, truncated, or an error RCODE
    }
    let qd = u16::from_be_bytes([buf[4], buf[5]]) as usize;
    let an = u16::from_be_bytes([buf[6], buf[7]]) as usize;
    let mut pos = 12;
    for _ in 0..qd {
        pos = skip_name(buf, pos)? + 4;
    }
    let mut out = Vec::new();
    for _ in 0..an {
        pos = skip_name(buf, pos)?;
        let header = buf.get(pos..pos + 10)?;
        let rtype = u16::from_be_bytes([header[0], header[1]]);
        let class = u16::from_be_bytes([header[2], header[3]]);
        let len = u16::from_be_bytes([header[8], header[9]]) as usize;
        let data = buf.get(pos + 10..pos + 10 + len)?;
        if rtype == 1 && class == 1 && len == 4 {
            out.push(Ipv4Addr::new(data[0], data[1], data[2], data[3]));
        }
        pos += 10 + len;
    }
    Some(out)
}

async fn query(server: IpAddr, name: &str) -> Option<Vec<Ipv4Addr>> {
    let id = random_u64() as u16;
    let packet = build_query(id, name)?;
    let bind: SocketAddr = if server.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }.parse().ok()?;
    let sock = UdpSocket::bind(bind).await.ok()?;
    sock.connect(SocketAddr::new(server, 53)).await.ok()?;
    sock.send(&packet).await.ok()?;
    let mut buf = [0u8; 1500];
    tokio::time::timeout(QUERY_TIMEOUT, async {
        loop {
            let n = sock.recv(&mut buf).await.ok()?;
            if let Some(ips) = parse_response(&buf[..n], id) {
                return Some(ips);
            }
        }
    })
    .await
    .ok()
    .flatten()
}

/// Real-DNS IPv4 addresses for `name`, skipping /etc/hosts. None when no server answered with a
/// usable address (0.0.0.0 and loopback answers, e.g. from a stub reading /etc/hosts, don't count).
pub async fn resolve_bypassing_hosts(name: &str) -> Option<Vec<Ipv4Addr>> {
    let mut servers = system_nameservers();
    for fb in FALLBACK_SERVERS {
        if !servers.contains(&fb) {
            servers.push(fb);
        }
    }
    for server in servers {
        if let Some(ips) = query(server, name).await {
            let usable: Vec<Ipv4Addr> =
                ips.into_iter().filter(|ip| !ip.is_unspecified() && !ip.is_loopback()).collect();
            if !usable.is_empty() {
                return Some(usable);
            }
        }
    }
    None
}

/// Resolved addresses kept for 10 minutes, so latency passes don't re-query every time.
#[derive(Default)]
pub struct DnsCache {
    entries: Mutex<HashMap<String, (Ipv4Addr, Instant)>>,
}

const CACHE_TTL: Duration = Duration::from_secs(600);

impl DnsCache {
    pub async fn lookup(&self, host: &str) -> Option<Ipv4Addr> {
        if let Some((ip, at)) = self.entries.lock().unwrap().get(host).copied() {
            if at.elapsed() < CACHE_TTL {
                return Some(ip);
            }
        }
        let ip = match resolve_bypassing_hosts(host).await {
            Some(ips) => ips[0],
            // No answer from real DNS (offline, or no usable server): the normal resolver, minus
            // the hosts file's 0.0.0.0 blocks.
            None => tokio::net::lookup_host((host, 0))
                .await
                .ok()?
                .filter_map(|a| match a.ip() {
                    IpAddr::V4(v4) if !v4.is_unspecified() && !v4.is_loopback() => Some(v4),
                    _ => None,
                })
                .next()?,
        };
        self.entries.lock().unwrap().insert(host.to_string(), (ip, Instant::now()));
        Some(ip)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_upstream_servers_behind_the_systemd_stub() {
        let etc = "# generated\nnameserver 127.0.0.53\noptions edns0 trust-ad\nsearch lan\n";
        let upstream = "nameserver 192.168.1.1\nnameserver 2606:4700:4700::1111\n";
        assert_eq!(
            choose_nameservers(etc, Some(upstream)),
            vec!["192.168.1.1".parse::<IpAddr>().unwrap(), "2606:4700:4700::1111".parse().unwrap()]
        );
        assert_eq!(choose_nameservers(etc, None), vec![SYSTEMD_STUB]);
        assert_eq!(
            choose_nameservers("nameserver 9.9.9.9\nnameserver fe80::1%eth0\n", None),
            vec!["9.9.9.9".parse::<IpAddr>().unwrap()]
        );
    }

    #[test]
    fn builds_a_query() {
        let q = build_query(0xABCD, "gamelift.eu-west-2.amazonaws.com.").unwrap();
        assert_eq!(&q[..4], &[0xAB, 0xCD, 0x01, 0x00]);
        assert_eq!(q[12], 8);
        assert_eq!(&q[13..21], b"gamelift");
        assert_eq!(&q[q.len() - 5..], &[0, 0, 1, 0, 1]);
        assert!(build_query(1, "bad..name").is_none());
        assert!(build_query(1, "").is_none());
    }

    fn response(id: u16, flags: u16) -> Vec<u8> {
        let mut r = build_query(id, "gamelift.eu-west-2.amazonaws.com").unwrap();
        r[2..4].copy_from_slice(&flags.to_be_bytes());
        r[6..8].copy_from_slice(&3u16.to_be_bytes()); // 3 answers
        // CNAME pointing elsewhere (owner = pointer to the question name at offset 12)
        r.extend_from_slice(&[0xC0, 12, 0, 5, 0, 1, 0, 0, 0, 60, 0, 6, 3, b'f', b'o', b'o', 0xC0, 12]);
        // Two A records
        r.extend_from_slice(&[0xC0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 18, 168, 1, 44]);
        r.extend_from_slice(&[0xC0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 3, 8, 9, 10]);
        r
    }

    #[test]
    fn parses_answers_and_rejects_bad_responses() {
        let ips = parse_response(&response(7, 0x8180), 7).unwrap();
        assert_eq!(ips, vec![Ipv4Addr::new(18, 168, 1, 44), Ipv4Addr::new(3, 8, 9, 10)]);
        assert!(parse_response(&response(7, 0x8180), 8).is_none(), "id mismatch");
        assert!(parse_response(&response(7, 0x8183), 7).is_none(), "NXDOMAIN");
        assert!(parse_response(&response(7, 0x8380), 7).is_none(), "truncated");
        assert!(parse_response(&response(7, 0x0100), 7).is_none(), "a query, not a response");
        let r = response(7, 0x8180);
        assert!(parse_response(&r[..r.len() - 3], 7).is_none(), "cut short");
    }
}
