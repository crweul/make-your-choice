//! A minimal DNS client for A records, and PTR records for reverse lookups.
//!
//! The system resolver reads the hosts file, so once a region is blocked its names resolve to
//! 0.0.0.0. To keep showing latency for blocked regions (greyed out), the app asks a DNS server
//! directly: the network's own servers first, public ones as a fallback.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const A: u16 = 1;
const PTR: u16 = 12;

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

/// The reverse DNS name of `ip`, from the first server that answers. `None` when it has none.
pub fn reverse(ip: Ipv4Addr, servers: &[IpAddr], timeout: Duration) -> Option<String> {
    let [a, b, c, d] = ip.octets();
    let name = format!("{d}.{c}.{b}.{a}.in-addr.arpa");
    for server in servers.iter().chain(FALLBACK_SERVERS.iter()) {
        match query_ptr(&name, SocketAddr::new(*server, 53), timeout) {
            Ok(answer) => return answer,
            Err(e) => log::debug!("DNS {server} for {name}: {e}"),
        }
    }
    None
}

/// One A query over UDP.
pub fn query_a(name: &str, server: SocketAddr, timeout: Duration) -> io::Result<Vec<Ipv4Addr>> {
    let id = next_id();
    let query = build_query(id, name).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad name"))?;
    exchange(server, timeout, &query, |buf| parse_response(id, buf))
}

/// One PTR query over UDP: the name, or `None` when the server says there is none.
pub fn query_ptr(name: &str, server: SocketAddr, timeout: Duration) -> io::Result<Option<String>> {
    let id = next_id();
    let query = question(id, name, PTR).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad name"))?;
    exchange(server, timeout, &query, |buf| parse_ptr_response(id, buf))
}

/// Sends `query` and waits for a response that `parse` accepts.
fn exchange<T>(
    server: SocketAddr,
    timeout: Duration,
    query: &[u8],
    parse: impl Fn(&[u8]) -> Option<T>,
) -> io::Result<T> {
    let bind: SocketAddr = if server.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }.parse().map_err(io::Error::other)?;
    let socket = UdpSocket::bind(bind)?;
    socket.set_read_timeout(Some(timeout))?;
    socket.connect(server)?;
    socket.send(query)?;
    let mut buf = [0u8; 1500];
    loop {
        let n = socket.recv(&mut buf)?;
        if let Some(answer) = parse(&buf[..n]) {
            return Ok(answer);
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
    question(id, name, A)
}

/// A recursive query for records of type `qtype`.
fn question(id: u16, name: &str, qtype: u16) -> Option<Vec<u8>> {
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
    q.extend_from_slice(&qtype.to_be_bytes());
    q.extend_from_slice(&[0, 1]); // class IN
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
        if rtype == A && class == 1 && len == 4 {
            out.push(Ipv4Addr::new(data[0], data[1], data[2], data[3]));
        }
        pos += len;
    }
    Some(out)
}

/// The name in a PTR response to query `id`: `Some(None)` when the server says there is none,
/// `None` if it isn't a usable answer to that query.
pub fn parse_ptr_response(id: u16, buf: &[u8]) -> Option<Option<String>> {
    if buf.len() < 12 || u16::from_be_bytes([buf[0], buf[1]]) != id {
        return None;
    }
    let flags = u16::from_be_bytes([buf[2], buf[3]]);
    match (flags & 0x8000, flags & 0x000f) {
        (0, _) => return None,       // not a response
        (_, 3) => return Some(None), // no such name
        (_, 0) => {}
        _ => return None, // a server error: ask the next one
    }
    let qd = u16::from_be_bytes([buf[4], buf[5]]);
    let an = u16::from_be_bytes([buf[6], buf[7]]);
    let mut pos = 12;
    for _ in 0..qd {
        pos = skip_name(buf, pos)? + 4;
    }
    for _ in 0..an {
        pos = skip_name(buf, pos)?;
        let head = buf.get(pos..pos + 10)?;
        let rtype = u16::from_be_bytes([head[0], head[1]]);
        let len = usize::from(u16::from_be_bytes([head[8], head[9]]));
        pos += 10;
        buf.get(pos..pos + len)?; // the whole record arrived
        if rtype == PTR {
            return Some(Some(read_name(buf, pos)?));
        }
        pos += len;
    }
    Some(None)
}

/// A name at `pos`, following compression pointers.
fn read_name(buf: &[u8], mut pos: usize) -> Option<String> {
    let mut labels: Vec<&str> = Vec::new();
    let mut jumps = 0;
    loop {
        let len = *buf.get(pos)?;
        if len == 0 {
            return Some(labels.join("."));
        }
        if len & 0xc0 == 0xc0 {
            jumps += 1;
            if jumps > 16 {
                return None; // a pointer loop
            }
            pos = usize::from(u16::from_be_bytes([len & 0x3f, *buf.get(pos + 1)?]));
            continue;
        }
        let label = buf.get(pos + 1..pos + 1 + usize::from(len))?;
        labels.push(std::str::from_utf8(label).ok().filter(|l| l.is_ascii())?);
        pos += 1 + usize::from(len);
    }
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

    #[test]
    fn parses_a_reverse_lookup() {
        let id = 0x5151;
        let mut r = question(id, "211.49.177.15.in-addr.arpa", PTR).expect("query");
        assert_eq!(&r[r.len() - 4..], &[0, 12, 0, 1]);
        r[2] = 0x81;
        r[3] = 0x80;
        r[7] = 1;
        let name = b"\x11ec2-15-177-49-211\x0eap-southeast-1\x07compute\x09amazonaws\x03com\x00";
        let len = u16::try_from(name.len()).expect("short name").to_be_bytes();
        r.extend_from_slice(&[0xc0, 0x0c, 0, 12, 0, 1, 0, 0, 0, 60, len[0], len[1]]);
        r.extend_from_slice(name);
        assert_eq!(
            parse_ptr_response(id, &r),
            Some(Some("ec2-15-177-49-211.ap-southeast-1.compute.amazonaws.com".into()))
        );
        assert_eq!(parse_ptr_response(id + 1, &r), None);
    }

    #[test]
    fn a_reverse_lookup_without_a_name() {
        let id = 9;
        let mut r = question(id, "22.87.115.54.in-addr.arpa", PTR).expect("query");
        r[2] = 0x81;
        r[3] = 0x83; // no such name
        assert_eq!(parse_ptr_response(id, &r), Some(None));
        r[3] = 0x82; // server failure
        assert_eq!(parse_ptr_response(id, &r), None);
    }

    #[test]
    fn follows_name_pointers_but_not_loops() {
        let buf = [3, b'a', b'w', b's', 0, 2, b'e', b'c', 0xc0, 0];
        assert_eq!(read_name(&buf, 5).as_deref(), Some("ec.aws"));
        assert_eq!(read_name(&[0xc0, 0], 0), None);
    }
}
