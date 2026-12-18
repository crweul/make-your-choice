//! Latency to a region.
//!
//! The game measures regions with GameLift's UDP ping beacons (port 7770), so that is tried first.
//! Some regions don't answer ICMP at all (Hong Kong), which is why plain ping isn't used. When the
//! beacon doesn't answer, a TCP handshake to the service endpoint on port 443 stands in.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

pub const BEACON_PORT: u16 = 7770;

/// Round trip to a UDP ping beacon.
pub fn udp_beacon(ip: Ipv4Addr, timeout: Duration) -> Option<Duration> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.set_read_timeout(Some(timeout)).ok()?;
    socket.connect(SocketAddrV4::new(ip, BEACON_PORT)).ok()?;
    let payload = b"MakeYourChoice-ping";
    let start = Instant::now();
    socket.send(payload).ok()?;
    let mut buf = [0u8; 64];
    let n = socket.recv(&mut buf).ok()?;
    (n > 0).then(|| start.elapsed())
}

/// Time to complete a TCP handshake.
pub fn tcp_handshake(ip: Ipv4Addr, port: u16, timeout: Duration) -> Option<Duration> {
    let start = Instant::now();
    let stream = TcpStream::connect_timeout(&SocketAddr::V4(SocketAddrV4::new(ip, port)), timeout).ok()?;
    let rtt = start.elapsed();
    drop(stream);
    Some(rtt)
}

/// Best of two beacon tries, or the TCP fallback, in whole milliseconds.
pub fn measure(beacon_ip: Option<Ipv4Addr>, service_ip: Option<Ipv4Addr>, timeout: Duration) -> Option<u32> {
    let mut best: Option<Duration> = None;
    if let Some(ip) = beacon_ip {
        for _ in 0..2 {
            if let Some(rtt) = udp_beacon(ip, timeout) {
                best = Some(best.map_or(rtt, |b| b.min(rtt)));
            }
        }
    }
    if best.is_none()
        && let Some(ip) = service_ip.or(beacon_ip)
    {
        best = tcp_handshake(ip, 443, timeout);
    }
    best.map(|d| d.as_millis().clamp(1, 9999) as u32)
}
