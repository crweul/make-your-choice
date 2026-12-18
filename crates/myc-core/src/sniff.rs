//! Recognizing game-server traffic in captured IPv4 packets.
//!
//! The capture itself is platform code. This module decides which packets are game traffic: UDP
//! to or from a public address on the game-server ports, with the direction taken from our own
//! addresses, so a LAN device can never show up as the server.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::ops::RangeInclusive;

/// Ports GameLift game servers use. 7770 (the ping beacon) is left out on purpose: the game pings
/// beacons from the menus, which isn't a match.
pub const GAME_PORTS: RangeInclusive<u16> = 7777..=7820;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UdpPacket {
    pub src: Ipv4Addr,
    pub dst: Ipv4Addr,
    pub src_port: u16,
    pub dst_port: u16,
}

/// Reads the addresses and ports of an IPv4 UDP packet. `None` for anything else, including
/// non-first fragments (they carry no UDP header).
pub fn parse_ipv4_udp(buf: &[u8]) -> Option<UdpPacket> {
    let first = *buf.first()?;
    if first >> 4 != 4 {
        return None;
    }
    let ihl = usize::from(first & 0x0f) * 4;
    if ihl < 20 || buf.len() < ihl + 8 || buf[9] != 17 {
        return None;
    }
    let frag_offset = u16::from_be_bytes([buf[6], buf[7]]) & 0x1fff;
    if frag_offset != 0 {
        return None;
    }
    Some(UdpPacket {
        src: Ipv4Addr::new(buf[12], buf[13], buf[14], buf[15]),
        dst: Ipv4Addr::new(buf[16], buf[17], buf[18], buf[19]),
        src_port: u16::from_be_bytes([buf[ihl], buf[ihl + 1]]),
        dst_port: u16::from_be_bytes([buf[ihl + 2], buf[ihl + 3]]),
    })
}

/// Which way a packet went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Sent,
    Received,
}

/// The game server a packet was exchanged with, and which way it went, if it is game traffic.
pub fn game_server(p: &UdpPacket, local: &[Ipv4Addr]) -> Option<(SocketAddrV4, Dir)> {
    let (remote, remote_port, dir) = if local.contains(&p.src) {
        (p.dst, p.dst_port, Dir::Sent)
    } else if local.contains(&p.dst) || GAME_PORTS.contains(&p.src_port) {
        (p.src, p.src_port, Dir::Received)
    } else {
        (p.dst, p.dst_port, Dir::Sent)
    };
    (is_public(remote) && GAME_PORTS.contains(&remote_port)).then(|| (SocketAddrV4::new(remote, remote_port), dir))
}

/// True for globally routable unicast addresses.
pub fn is_public(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_unspecified()
        || ip.is_documentation()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // shared address space 100.64.0.0/10
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // benchmarking 198.18.0.0/15
        || o[0] >= 240)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(src: [u8; 4], dst: [u8; 4], sp: u16, dp: u16) -> Vec<u8> {
        let mut b = vec![0x45, 0, 0, 28, 0, 0, 0x40, 0, 64, 17, 0, 0];
        b.extend_from_slice(&src);
        b.extend_from_slice(&dst);
        b.extend_from_slice(&sp.to_be_bytes());
        b.extend_from_slice(&dp.to_be_bytes());
        b.extend_from_slice(&[0, 8, 0, 0]);
        b
    }

    #[test]
    fn finds_the_server_in_both_directions() {
        let me = [Ipv4Addr::new(192, 168, 1, 20)];
        let out = parse_ipv4_udp(&packet([192, 168, 1, 20], [3, 120, 1, 2], 50000, 7779)).expect("udp");
        let server = SocketAddrV4::new(Ipv4Addr::new(3, 120, 1, 2), 7779);
        assert_eq!(game_server(&out, &me), Some((server, Dir::Sent)));
        let back = parse_ipv4_udp(&packet([3, 120, 1, 2], [192, 168, 1, 20], 7779, 50000)).expect("udp");
        assert_eq!(game_server(&back, &me), Some((server, Dir::Received)));
    }

    #[test]
    fn ignores_lan_devices_beacons_and_other_protocols() {
        let me = [Ipv4Addr::new(192, 168, 1, 20)];
        let lan = parse_ipv4_udp(&packet([192, 168, 1, 30], [192, 168, 1, 20], 7777, 50000)).expect("udp");
        assert_eq!(game_server(&lan, &me), None);
        let beacon = parse_ipv4_udp(&packet([192, 168, 1, 20], [3, 120, 1, 2], 50000, 7770)).expect("udp");
        assert_eq!(game_server(&beacon, &me), None);
        let mut tcp = packet([3, 120, 1, 2], [192, 168, 1, 20], 7779, 50000);
        tcp[9] = 6;
        assert_eq!(parse_ipv4_udp(&tcp), None);
        assert_eq!(parse_ipv4_udp(&[0x60, 0, 0]), None);
    }

    #[test]
    fn public_address_rules() {
        assert!(is_public(Ipv4Addr::new(3, 120, 1, 2)));
        assert!(!is_public(Ipv4Addr::new(10, 0, 0, 1)));
        assert!(!is_public(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(!is_public(Ipv4Addr::new(169, 254, 1, 1)));
        assert!(!is_public(Ipv4Addr::new(255, 255, 255, 255)));
    }
}
