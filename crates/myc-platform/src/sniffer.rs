//! Watching for game-server traffic to tell which server a match is on.
//!
//! Windows: a raw socket in promiscuous-receive mode (the app runs elevated). Linux: a raw UDP
//! socket, which needs CAP_NET_RAW; without it the feature reports itself unavailable. On Linux a
//! socket filter has the kernel pass on only packets with a game port.
//! Only headers are read; nothing is sent, and the game's traffic isn't touched.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use myc_core::matches::Traffic;
use myc_core::sniff::{self, Dir};
use socket2::{Domain, Protocol, Socket, Type};

/// Packets per server since the last [`Sniffer::take`]: (sent, received).
type Counts = Arc<Mutex<HashMap<SocketAddrV4, (u32, u32)>>>;

/// More servers than this between two takes is not the game; the rest are dropped.
const MAX_SERVERS: usize = 64;

pub struct Sniffer {
    counts: Counts,
    stop: Arc<AtomicBool>,
}

impl Sniffer {
    /// Starts capturing on the interface with address `bind`.
    pub fn start(bind: Ipv4Addr, local: Vec<Ipv4Addr>) -> io::Result<Sniffer> {
        let socket = open(bind)?;
        socket.set_read_timeout(Some(Duration::from_millis(500)))?;
        let counts: Counts = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (c, s) = (counts.clone(), stop.clone());
        std::thread::Builder::new().name("sniffer".into()).spawn(move || run(socket, local, c, s))?;
        Ok(Sniffer { counts, stop })
    }

    /// Game traffic since the last call, per server.
    pub fn take(&self) -> Vec<Traffic> {
        let Ok(mut counts) = self.counts.lock() else { return Vec::new() };
        counts.drain().map(|(server, (sent, received))| Traffic { server, sent, received }).collect()
    }
}

impl Drop for Sniffer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn run(socket: Socket, local: Vec<Ipv4Addr>, counts: Counts, stop: Arc<AtomicBool>) {
    use std::io::Read;
    let mut buf = vec![0u8; 65_536];
    let mut socket = socket;
    while !stop.load(Ordering::Relaxed) {
        match socket.read(&mut buf) {
            Ok(n) => {
                if let Some((server, dir)) =
                    sniff::parse_ipv4_udp(&buf[..n]).and_then(|p| sniff::game_server(&p, &local))
                    && let Ok(mut counts) = counts.lock()
                    && (counts.len() < MAX_SERVERS || counts.contains_key(&server))
                {
                    let c = counts.entry(server).or_default();
                    match dir {
                        Dir::Sent => c.0 = c.0.saturating_add(1),
                        Dir::Received => c.1 = c.1.saturating_add(1),
                    }
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
                ) => {}
            Err(e) => {
                log::warn!("sniffer stopped: {e}");
                break;
            }
        }
    }
}

#[cfg(windows)]
fn open(bind: Ipv4Addr) -> io::Result<Socket> {
    use std::os::windows::io::AsRawSocket;
    use windows::Win32::Networking::WinSock::{RCVALL_ON, SIO_RCVALL, SOCKET, WSAIoctl};

    let socket = Socket::new(Domain::IPV4, Type::RAW, Some(Protocol::from(0)))?;
    socket.bind(&SocketAddrV4::new(bind, 0).into())?;
    let on: u32 = RCVALL_ON.0 as u32;
    let mut returned = 0u32;
    // SAFETY: a valid socket, a 4-byte input value and no output buffer.
    let rc = unsafe {
        WSAIoctl(
            SOCKET(socket.as_raw_socket() as usize),
            SIO_RCVALL,
            Some((&raw const on).cast()),
            4,
            None,
            0,
            &mut returned,
            None,
            None,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(socket)
}

#[cfg(not(windows))]
fn open(_bind: Ipv4Addr) -> io::Result<Socket> {
    // Receives a copy of every incoming UDP packet, IP header included.
    let socket = Socket::new(Domain::IPV4, Type::RAW, Some(Protocol::UDP))?;
    #[cfg(target_os = "linux")]
    {
        // The kernel then wakes the capture only for packets with a game port. Without the filter
        // the capture still works, and reads every UDP packet.
        let filter = sniff::game_port_filter().map(|op| socket2::SockFilter::new(op.code, op.jt, op.jf, op.k));
        if let Err(e) = socket.attach_filter(&filter) {
            log::warn!("packet filter not attached, reading every UDP packet: {e}");
        }
    }
    Ok(socket)
}
