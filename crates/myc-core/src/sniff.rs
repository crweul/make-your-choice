//! Recognizing game-server traffic in captured IPv4 packets.
//!
//! The capture itself is platform code. This module decides which packets are game traffic: UDP
//! to or from a public address on the game-server ports, with the direction taken from our own
//! addresses, so a LAN device can never show up as the server. On Linux, [`game_port_filter`] has
//! the kernel drop other traffic before the capture sees it.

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

/// One instruction of a classic BPF socket filter, as Linux's `struct sock_filter` holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilterOp {
    pub code: u16,
    pub jt: u8,
    pub jf: u8,
    pub k: u32,
}

// Classic BPF opcodes (linux/filter.h).
const LDB_ABS: u16 = 0x30; // A = the byte at k
const LDH_ABS: u16 = 0x28; // A = the big-endian u16 at k
const LDXB_MSH: u16 = 0xb1; // X = 4 * (the byte at k & 0xf): the IP header length
const LDH_IND: u16 = 0x48; // A = the big-endian u16 at X + k
const JEQ: u16 = 0x15;
const JGT: u16 = 0x25;
const JGE: u16 = 0x35;
const JSET: u16 = 0x45;
const RET: u16 = 0x06;

/// A Linux socket filter for the capture. The kernel passes on only UDP packets with a game port
/// at either end, and no later fragments, and drops the rest before the capture wakes for them.
/// It reads the packet from its IP header, as a raw socket gets it. Everything [`game_server`]
/// counts gets through.
pub fn game_port_filter() -> [FilterOp; 13] {
    let (low, high) = (u32::from(*GAME_PORTS.start()), u32::from(*GAME_PORTS.end()));
    let op = |code, jt, jf, k| FilterOp { code, jt, jf, k };
    [
        op(LDB_ABS, 0, 0, 9),    // 0: the protocol
        op(JEQ, 0, 10, 17),      // 1: not UDP: drop
        op(LDH_ABS, 0, 0, 6),    // 2: the flags and fragment offset
        op(JSET, 8, 0, 0x1fff),  // 3: a later fragment: drop
        op(LDXB_MSH, 0, 0, 0),   // 4: X = the IP header length
        op(LDH_IND, 0, 0, 0),    // 5: the source port
        op(JGE, 0, 1, low),      // 6: below the game ports: check the destination
        op(JGT, 0, 3, high),     // 7: a game port: keep
        op(LDH_IND, 0, 0, 2),    // 8: the destination port
        op(JGE, 0, 2, low),      // 9: below the game ports: drop
        op(JGT, 1, 0, high),     // 10: above the game ports: drop
        op(RET, 0, 0, u32::MAX), // 11: keep the whole packet
        op(RET, 0, 0, 0),        // 12: drop it
    ]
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

    /// Runs the socket filter the way the kernel does: the bytes kept, 0 for a dropped packet. A
    /// load past the end drops it.
    fn run_filter(pkt: &[u8]) -> u32 {
        let program = game_port_filter();
        let byte = |i: u32| pkt.get(usize::try_from(i).ok()?).copied();
        let half = |i: u32| Some(u16::from_be_bytes([byte(i)?, byte(i.checked_add(1)?)?]));
        let (mut a, mut x, mut pc) = (0u32, 0u32, 0usize);
        loop {
            let FilterOp { code, jt, jf, k } = *program.get(pc).expect("the program ends in a return");
            pc += 1;
            let jump = |taken: bool| usize::from(if taken { jt } else { jf });
            match code {
                LDB_ABS => match byte(k) {
                    Some(v) => a = u32::from(v),
                    None => return 0,
                },
                LDH_ABS => match half(k) {
                    Some(v) => a = u32::from(v),
                    None => return 0,
                },
                LDXB_MSH => match byte(k) {
                    Some(v) => x = 4 * u32::from(v & 0xf),
                    None => return 0,
                },
                LDH_IND => match x.checked_add(k).and_then(half) {
                    Some(v) => a = u32::from(v),
                    None => return 0,
                },
                JEQ => pc += jump(a == k),
                JGT => pc += jump(a > k),
                JGE => pc += jump(a >= k),
                JSET => pc += jump(a & k != 0),
                RET => return k,
                _ => panic!("opcode {code:#x} isn't handled here"),
            }
        }
    }

    #[test]
    fn the_socket_filter_keeps_game_traffic_only() {
        let (server, me) = ([3, 120, 1, 2], [192, 168, 1, 20]);
        assert_ne!(run_filter(&packet(server, me, 7779, 50000)), 0);
        assert_ne!(run_filter(&packet(me, server, 50000, 7820)), 0);
        assert_eq!(run_filter(&packet(server, me, 443, 50000)), 0, "a video stream");
        assert_eq!(run_filter(&packet(server, me, 7770, 50000)), 0, "a ping beacon");
        assert_eq!(run_filter(&packet(me, server, 50000, 7821)), 0);

        let mut tcp = packet(server, me, 7779, 50000);
        tcp[9] = 6;
        assert_eq!(run_filter(&tcp), 0);
        let mut first_fragment = packet(server, me, 7779, 50000);
        first_fragment[6] = 0x20; // more fragments follow, offset 0
        assert_ne!(run_filter(&first_fragment), 0);
        let mut later_fragment = packet(server, me, 7779, 50000);
        later_fragment[7] = 1;
        assert_eq!(run_filter(&later_fragment), 0);
        assert_eq!(run_filter(&packet(server, me, 7779, 50000)[..21]), 0, "cut short");
    }

    #[test]
    fn the_socket_filter_reads_past_ip_options() {
        let mut p = packet([3, 120, 1, 2], [192, 168, 1, 20], 7779, 50000);
        p[0] = 0x46; // 24-byte header: 4 bytes of options before the UDP header
        p.splice(20..20, [1, 1, 1, 1]);
        assert_eq!(parse_ipv4_udp(&p).map(|u| u.src_port), Some(7779));
        assert_ne!(run_filter(&p), 0);
    }

    #[test]
    fn the_socket_filter_keeps_everything_the_capture_counts() {
        let me = [Ipv4Addr::new(192, 168, 1, 20)];
        let ports = [53, 443, 7770, 7776, 7777, 7790, 7820, 7821, 50000];
        let ends = [([3, 120, 1, 2], [192, 168, 1, 20]), ([192, 168, 1, 20], [3, 120, 1, 2])];
        for (src, dst) in ends {
            for sp in ports {
                for dp in ports {
                    let p = packet(src, dst, sp, dp);
                    let kept = run_filter(&p) != 0;
                    let counted = parse_ipv4_udp(&p).and_then(|u| game_server(&u, &me)).is_some();
                    assert!(kept || !counted, "dropped game traffic {sp} -> {dp}");
                    assert_eq!(kept, GAME_PORTS.contains(&sp) || GAME_PORTS.contains(&dp), "{sp} -> {dp}");
                }
            }
        }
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
