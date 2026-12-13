// Which game server is the game connected to?
//
// One AF_PACKET socket in "cooked" IPv4 mode on all interfaces (so Ethernet, Wi-Fi, VPN tunnels
// and interfaces that come and go later all work without picking one). A small kernel filter
// passes only the first fragment of UDP packets with a port in the game range, and only their
// first 96 bytes, so the thread wakes for game traffic only: nothing while you browse or download.
// It sleeps in poll() with no timeout and is stopped through an eventfd. Needs CAP_NET_RAW.
use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::ops::RangeInclusive;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const GAME_PORTS: RangeInclusive<u16> = 7777..=7820;
const SNAP_LEN: u32 = 96;
/// The same server is reported at most once a second; a new server is reported at once.
const REPORT_EVERY: Duration = Duration::from_secs(1);
const LOCAL_ADDR_REFRESH: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sighting {
    pub server: Ipv4Addr,
    pub port: u16,
    pub local_port: u16,
}

#[derive(Debug, Clone)]
pub enum SnifferEvent {
    Seen(Sighting),
    /// The capture stopped on its own (the socket failed).
    Failed(String),
}

/// The game server side of a UDP packet, as (server IP, server port, our port), or None.
///
/// Direction comes from our own address: the server is the side that isn't us, and it must be
/// using a game port and be on the public internet. Deciding by port alone reported our own LAN
/// IP as "the server" whenever another app used a local port in 7777-7820.
pub fn game_server_side(
    src: Ipv4Addr,
    dst: Ipv4Addr,
    src_port: u16,
    dst_port: u16,
    local: &[Ipv4Addr],
) -> Option<(Ipv4Addr, u16, u16)> {
    let (remote, remote_port, local_port) = match (local.contains(&src), local.contains(&dst)) {
        (true, false) => (dst, dst_port, src_port),
        (false, true) => (src, src_port, dst_port),
        _ => return None,
    };
    (GAME_PORTS.contains(&remote_port) && is_public(remote)).then_some((remote, remote_port, local_port))
}

fn is_public(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_unspecified()
        || o[0] == 0
        || o[0] >= 224
        || (o[0] == 100 && (o[1] & 0xC0) == 64)) // 100.64.0.0/10 carrier-grade NAT
}

/// (source, destination, source port, destination port) of an unfragmented-or-first-fragment
/// IPv4 UDP packet; None for anything else. `pkt` starts at the IP header.
pub fn parse_ipv4_udp(pkt: &[u8]) -> Option<(Ipv4Addr, Ipv4Addr, u16, u16)> {
    if pkt.len() < 20 || pkt[0] >> 4 != 4 || pkt[9] != 17 {
        return None;
    }
    let ihl = (pkt[0] & 0x0F) as usize * 4;
    if ihl < 20 || u16::from_be_bytes([pkt[6], pkt[7]]) & 0x1FFF != 0 {
        return None;
    }
    let udp = pkt.get(ihl..ihl + 4)?;
    Some((
        Ipv4Addr::new(pkt[12], pkt[13], pkt[14], pkt[15]),
        Ipv4Addr::new(pkt[16], pkt[17], pkt[18], pkt[19]),
        u16::from_be_bytes([udp[0], udp[1]]),
        u16::from_be_bytes([udp[2], udp[3]]),
    ))
}

const fn op(code: u16, jt: u8, jf: u8, k: u32) -> libc::sock_filter {
    libc::sock_filter { code, jt, jf, k }
}

// Classic BPF opcodes (linux/filter.h).
const LDB_ABS: u16 = 0x30; // A = pkt[k]
const LDH_ABS: u16 = 0x28; // A = be16(pkt[k..])
const LDXB_MSH: u16 = 0xB1; // X = 4 * (pkt[k] & 0xF): the IP header length
const LDH_IND: u16 = 0x48; // A = be16(pkt[X + k..])
const JEQ: u16 = 0x15;
const JGT: u16 = 0x25;
const JGE: u16 = 0x35;
const JSET: u16 = 0x45;
const RET: u16 = 0x06;

/// Kernel filter: UDP, first fragment, source or destination port in the game range.
pub const FILTER: [libc::sock_filter; 14] = [
    op(LDB_ABS, 0, 0, 9),                                // 0: protocol
    op(JEQ, 0, 11, 17),                                  // 1: UDP? else drop
    op(LDH_ABS, 0, 0, 6),                                // 2: flags + fragment offset
    op(JSET, 9, 0, 0x1FFF),                              // 3: later fragment -> drop
    op(LDXB_MSH, 0, 0, 0),                               // 4: X = header length
    op(LDH_IND, 0, 0, 0),                                // 5: source port
    op(JGE, 0, 2, *GAME_PORTS.start() as u32),           // 6: < start -> check destination
    op(JGT, 1, 0, *GAME_PORTS.end() as u32),             // 7: > end -> check destination
    op(RET, 0, 0, SNAP_LEN),                             // 8: accept
    op(LDH_IND, 0, 0, 2),                                // 9: destination port
    op(JGE, 0, 2, *GAME_PORTS.start() as u32),           // 10: < start -> drop
    op(JGT, 1, 0, *GAME_PORTS.end() as u32),             // 11: > end -> drop
    op(RET, 0, 0, SNAP_LEN),                             // 12: accept
    op(RET, 0, 0, 0),                                    // 13: drop
];

fn check(rc: libc::c_int) -> io::Result<libc::c_int> {
    if rc < 0 { Err(io::Error::last_os_error()) } else { Ok(rc) }
}

fn open_capture() -> io::Result<OwnedFd> {
    let proto = (libc::ETH_P_IP as u16).to_be() as libc::c_int;
    // SAFETY: plain socket(2) call; the result is checked before it is wrapped.
    let fd = check(unsafe { libc::socket(libc::AF_PACKET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, proto) })?;
    // SAFETY: fd is a freshly created descriptor that nothing else owns.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let prog = libc::sock_fprog { len: FILTER.len() as u16, filter: FILTER.as_ptr() as *mut _ };
    // SAFETY: prog points at FILTER, which outlives the call; the kernel copies the program.
    check(unsafe {
        libc::setsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_ATTACH_FILTER,
            &prog as *const libc::sock_fprog as *const libc::c_void,
            std::mem::size_of::<libc::sock_fprog>() as libc::socklen_t,
        )
    })?;
    Ok(fd)
}

fn local_addresses() -> Vec<Ipv4Addr> {
    pnet::datalink::interfaces()
        .iter()
        .flat_map(|i| i.ips.iter())
        .filter_map(|n| match n.ip() {
            IpAddr::V4(v4) if !v4.is_loopback() => Some(v4),
            _ => None,
        })
        .collect()
}

pub struct Sniffer {
    stop_fd: OwnedFd,
    handle: Option<JoinHandle<()>>,
}

impl Sniffer {
    /// Start capturing. Fails at once (e.g. without CAP_NET_RAW) instead of in the background.
    pub fn start(on_event: impl Fn(SnifferEvent) + Send + 'static) -> io::Result<Sniffer> {
        let sock = open_capture()?;
        // SAFETY: plain eventfd(2) call; checked before it is wrapped.
        let efd = check(unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) })?;
        // SAFETY: efd is a fresh descriptor; the clone below gets its own descriptor.
        let stop_fd = unsafe { OwnedFd::from_raw_fd(efd) };
        let thread_stop = stop_fd.try_clone()?;
        let handle = std::thread::Builder::new()
            .name("myc-sniffer".into())
            .spawn(move || {
                if let Err(e) = capture_loop(sock.as_raw_fd(), thread_stop.as_raw_fd(), &on_event) {
                    on_event(SnifferEvent::Failed(e.to_string()));
                }
            })?;
        Ok(Sniffer { stop_fd, handle: Some(handle) })
    }
}

impl Drop for Sniffer {
    fn drop(&mut self) {
        let one: u64 = 1;
        // SAFETY: writes 8 bytes from a valid u64 to our own eventfd.
        unsafe { libc::write(self.stop_fd.as_raw_fd(), &one as *const u64 as *const libc::c_void, 8) };
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn capture_loop(sock: RawFd, stop: RawFd, on_event: &dyn Fn(SnifferEvent)) -> io::Result<()> {
    let mut buf = [0u8; 128];
    let mut local = local_addresses();
    let mut local_at = Instant::now();
    let mut last: Option<(Ipv4Addr, Instant)> = None;
    loop {
        let mut fds = [
            libc::pollfd { fd: sock, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: stop, events: libc::POLLIN, revents: 0 },
        ];
        // SAFETY: fds is a valid array of two pollfd structs.
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        if fds[1].revents != 0 {
            return Ok(());
        }
        if fds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            return Err(io::Error::new(io::ErrorKind::Other, "capture socket closed"));
        }
        loop {
            // SAFETY: buf is a valid writable buffer of the given length.
            let n = unsafe {
                libc::recv(sock, buf.as_mut_ptr() as *mut libc::c_void, buf.len(), libc::MSG_DONTWAIT)
            };
            if n < 0 {
                let e = io::Error::last_os_error();
                match e.kind() {
                    io::ErrorKind::WouldBlock => break,
                    io::ErrorKind::Interrupted => continue,
                    _ => return Err(e),
                }
            }
            let Some((src, dst, sport, dport)) = parse_ipv4_udp(&buf[..n as usize]) else { continue };
            let now = Instant::now();
            let mut side = game_server_side(src, dst, sport, dport, &local);
            // Our address may have changed (new network, VPN up/down): re-read it, at most once
            // a second when packets don't match, and every 10 seconds anyway.
            let stale = now.duration_since(local_at);
            if stale >= LOCAL_ADDR_REFRESH || (side.is_none() && stale >= REPORT_EVERY) {
                local = local_addresses();
                local_at = now;
                side = side.or_else(|| game_server_side(src, dst, sport, dport, &local));
            }
            let Some((server, port, local_port)) = side else { continue };
            let due = match last {
                Some((ip, t)) => ip != server || now.duration_since(t) >= REPORT_EVERY,
                None => true,
            };
            if due {
                last = Some((server, now));
                on_event(SnifferEvent::Seen(Sighting { server, port, local_port }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 50);
    const SERVER: Ipv4Addr = Ipv4Addr::new(18, 225, 57, 244);

    #[test]
    fn outbound_and_inbound_report_the_server() {
        assert_eq!(game_server_side(ME, SERVER, 53209, 7792, &[ME]), Some((SERVER, 7792, 53209)));
        assert_eq!(game_server_side(SERVER, ME, 7792, 53209, &[ME]), Some((SERVER, 7792, 53209)));
    }

    #[test]
    fn local_game_port_to_a_high_remote_port_is_not_a_server() {
        assert_eq!(game_server_side(ME, Ipv4Addr::new(203, 0, 113, 9), 7777, 61000, &[ME]), None);
    }

    #[test]
    fn lan_peers_and_foreign_traffic_are_ignored() {
        assert_eq!(game_server_side(ME, Ipv4Addr::new(192, 168, 1, 20), 50000, 7777, &[ME]), None);
        assert_eq!(game_server_side(Ipv4Addr::new(198, 51, 100, 1), SERVER, 50000, 7790, &[ME]), None);
        assert_eq!(game_server_side(ME, Ipv4Addr::new(100, 64, 3, 3), 50000, 7790, &[ME]), None);
    }

    fn packet(proto: u8, ihl_words: u8, frag: u16, sport: u16, dport: u16) -> Vec<u8> {
        let ihl = ihl_words as usize * 4;
        let mut p = vec![0u8; ihl + 8 + 32];
        p[0] = 0x40 | ihl_words;
        p[6..8].copy_from_slice(&frag.to_be_bytes());
        p[9] = proto;
        p[12..16].copy_from_slice(&ME.octets());
        p[16..20].copy_from_slice(&SERVER.octets());
        p[ihl..ihl + 2].copy_from_slice(&sport.to_be_bytes());
        p[ihl + 2..ihl + 4].copy_from_slice(&dport.to_be_bytes());
        p
    }

    /// Runs FILTER the way the kernel does; returns the accepted length (0 = dropped).
    fn run_filter(pkt: &[u8]) -> u32 {
        let (mut a, mut x, mut pc) = (0u32, 0u32, 0usize);
        let byte = |i: usize| pkt.get(i).map(|b| *b as u32);
        let half = |i: usize| Some(u16::from_be_bytes([*pkt.get(i)?, *pkt.get(i + 1)?]) as u32);
        loop {
            let ins = FILTER[pc];
            let k = ins.k;
            pc += 1;
            let jump = |cond: bool| if cond { ins.jt as usize } else { ins.jf as usize };
            match ins.code {
                LDB_ABS => match byte(k as usize) { Some(v) => a = v, None => return 0 },
                LDH_ABS => match half(k as usize) { Some(v) => a = v, None => return 0 },
                LDXB_MSH => match byte(k as usize) { Some(v) => x = 4 * (v & 0xF), None => return 0 },
                LDH_IND => match half((x + k) as usize) { Some(v) => a = v, None => return 0 },
                JEQ => pc += jump(a == k),
                JGT => pc += jump(a > k),
                JGE => pc += jump(a >= k),
                JSET => pc += jump(a & k != 0),
                RET => return k,
                other => panic!("unexpected opcode {other:#x}"),
            }
        }
    }

    #[test]
    fn kernel_filter_passes_only_game_udp() {
        assert_eq!(run_filter(&packet(17, 5, 0, 53209, 7792)), SNAP_LEN, "outbound to a game port");
        assert_eq!(run_filter(&packet(17, 5, 0, 7777, 61000)), SNAP_LEN, "inbound from a game port");
        assert_eq!(run_filter(&packet(17, 5, 0, 7820, 7776)), SNAP_LEN, "range end");
        assert_eq!(run_filter(&packet(17, 6, 0x4000, 53209, 7800)), SNAP_LEN, "IP options + DF");
        assert_eq!(run_filter(&packet(17, 5, 0, 7776, 7821)), 0, "both ports outside");
        assert_eq!(run_filter(&packet(17, 5, 0, 443, 53)), 0);
        assert_eq!(run_filter(&packet(6, 5, 0, 53209, 7792)), 0, "TCP");
        assert_eq!(run_filter(&packet(17, 5, 0x0010, 53209, 7792)), 0, "later fragment");
        assert_eq!(run_filter(&packet(17, 5, 0x2000, 53209, 7792)), SNAP_LEN, "first fragment (MF)");
        assert_eq!(run_filter(&[0x45, 0, 0]), 0, "short packet");
    }

    #[test]
    fn parses_ip_and_udp_headers() {
        assert_eq!(parse_ipv4_udp(&packet(17, 5, 0, 53209, 7792)), Some((ME, SERVER, 53209, 7792)));
        assert_eq!(parse_ipv4_udp(&packet(17, 6, 0, 1, 2)), Some((ME, SERVER, 1, 2)));
        assert_eq!(parse_ipv4_udp(&packet(6, 5, 0, 1, 2)), None);
        assert_eq!(parse_ipv4_udp(&packet(17, 5, 0x0010, 1, 2)), None);
        let p = packet(17, 5, 0, 1, 2);
        assert_eq!(parse_ipv4_udp(&p[..22]), None, "cut inside the UDP header");
        let mut v6 = p.clone();
        v6[0] = 0x60;
        assert_eq!(parse_ipv4_udp(&v6), None);
    }
}
