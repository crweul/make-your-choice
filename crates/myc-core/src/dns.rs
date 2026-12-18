//! A minimal DNS client for A records.
//!
//! The system resolver reads the hosts file, so once a region is blocked its names resolve to
//! 0.0.0.0. To keep showing latency for blocked regions (greyed out), the app asks a DNS server
//! directly: the network's own servers first, public ones as a fallback.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Public resolvers tried after the network's own.
pub const FALLBACK_SERVERS: [IpAddr; 2] =
    [IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))];

/// Resolves `name` without the hosts file. Answers of 0.0.0.0 or loopback (a resolver that reads
/// the hosts file itself, like systemd-resolved's stub) are skipped.
pub fn resolve(name: &str, servers: &[IpAddr], timeout: Duration) -> Vec<Ipv4Addr> {
    for server in servers.iter().chain(FALLBACK_SERVERS.iter()) {
        match query_a(name, SocketAddr::new(*server, 53), timeout) {
            Ok(addrs) => {
                let good: Vec<_> = addrs.into_iter().filter(|a| !a.is_unspecified() && !a.is_loopback()).collect();
                if !good.is_empty() {
                    return good;
                }
            }
            Err(e) => log::debug!("DNS {server} for {name}: {e}"),
        }
    }
    Vec::new()
}

/// One A query over UDP.
pub fn query_a(name: &str, server: SocketAddr, timeout: Duration) -> io::Result<Vec<Ipv4Addr>> {
    let bind: SocketAddr = if server.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }.parse().map_err(io::Error::other)?;
    let socket = UdpSocket::bind(bind)?;
    socket.set_read_timeout(Some(timeout))?;
    socket.connect(server)?;
    let id = next_id();
    socket.send(&build_query(id, name).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad name"))?)?;
    let mut buf = [0u8; 1500];
    loop {
        let n = socket.recv(&mut buf)?;
        if let Some(addrs) = parse_response(id, &buf[..n]) {
            return Ok(addrs);
        }
    }
}

fn next_id() -> u16 {
    static COUNTER: AtomicU16 = AtomicU16::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    (nanos as u16) ^ COUNTER.fetch_add(0x9e37, Ordering::Relaxed)
}

/// A recursive A query for `name`. `None` for names that can't be encoded.
pub fn build_query(id: u16, name: &str) -> Option<Vec<u8>> {
    let mut q = Vec::with_capacity(18 + name.len());
    q.extend_from_slice(&id.to_be_bytes());
    q.extend_from_slice(&[0x01, 0x00]); // recursion desired
    q.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0]); // one question
    for label in name.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 || !label.is_ascii() {
            return None;
        }
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.push(0);
    q.extend_from_slice(&[0, 1, 0, 1]); // type A, class IN
    Some(q)
}

/// The A records in a response to query `id`. `None` if it isn't a usable answer to that query.
pub fn parse_response(id: u16, buf: &[u8]) -> Option<Vec<Ipv4Addr>> {
    if buf.len() < 12 || u16::from_be_bytes([buf[0], buf[1]]) != id {
        return None;
    }
    let flags = u16::from_be_bytes([buf[2], buf[3]]);
    if flags & 0x8000 == 0 || flags & 0x000f != 0 {
        return None; // not a response, or an error code
    }
    let qd = u16::from_be_bytes([buf[4], buf[5]]);
    let an = u16::from_be_bytes([buf[6], buf[7]]);
    let mut pos = 12;
    for _ in 0..qd {
        pos = skip_name(buf, pos)? + 4;
    }
    let mut out = Vec::new();
    for _ in 0..an {
        pos = skip_name(buf, pos)?;
        let head = buf.get(pos..pos + 10)?;
        let rtype = u16::from_be_bytes([head[0], head[1]]);
        let class = u16::from_be_bytes([head[2], head[3]]);
        let len = usize::from(u16::from_be_bytes([head[8], head[9]]));
        pos += 10;
        let data = buf.get(pos..pos + len)?;
        if rtype == 1 && class == 1 && len == 4 {
            out.push(Ipv4Addr::new(data[0], data[1], data[2], data[3]));
        }
        pos += len;
    }
    Some(out)
}

fn skip_name(buf: &[u8], mut pos: usize) -> Option<usize> {
    loop {
        let len = *buf.get(pos)?;
        if len == 0 {
            return Some(pos + 1);
        }
        if len & 0xc0 == 0xc0 {
            return Some(pos + 2);
        }
        pos += 1 + usize::from(len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_a_query() {
        let q = build_query(0x1234, "gamelift-ping.eu-west-2.api.aws").expect("query");
        assert_eq!(&q[..4], &[0x12, 0x34, 0x01, 0x00]);
        assert_eq!(q[12], 13);
        assert_eq!(&q[q.len() - 4..], &[0, 1, 0, 1]);
        assert!(build_query(1, "bad..name").is_none());
    }

    #[test]
    fn parses_an_answer_with_a_cname_chain() {
        let id = 0xbeef;
        let mut r = build_query(id, "a.example").expect("query");
        r[2] = 0x81;
        r[3] = 0x80;
        r[7] = 2; // two answers
        // CNAME pointing elsewhere, compressed owner name.
        r.extend_from_slice(&[0xc0, 0x0c, 0, 5, 0, 1, 0, 0, 0, 60, 0, 4, 1, b'b', 0xc0, 0x0e]);
        // A record 3.120.1.2
        r.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 3, 120, 1, 2]);
        assert_eq!(parse_response(id, &r), Some(vec![Ipv4Addr::new(3, 120, 1, 2)]));
        assert_eq!(parse_response(id + 1, &r), None);
    }

    #[test]
    fn rejects_truncated_answers() {
        let id = 7;
        let mut r = build_query(id, "a.example").expect("query");
        r[2] = 0x81;
        r[7] = 1;
        r.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0]);
        assert_eq!(parse_response(id, &r), None);
    }
}
