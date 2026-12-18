//! Watching for game-server traffic to tell which server a match is on.
//!
//! Windows: a raw socket in promiscuous-receive mode (the app runs elevated). Linux: a raw UDP
//! socket, which needs CAP_NET_RAW; without it the feature reports itself unavailable.
//! Only headers are read; nothing is sent, and the game's traffic isn't touched.

use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use myc_core::sniff;
use socket2::{Domain, Protocol, Socket, Type};

type Latest = Arc<Mutex<Option<(SocketAddrV4, Instant)>>>;

pub struct Sniffer {
    latest: Latest,
    stop: Arc<AtomicBool>,
}

impl Sniffer {
    /// Starts capturing on the interface with address `bind`.
    pub fn start(bind: Ipv4Addr, local: Vec<Ipv4Addr>) -> io::Result<Sniffer> {
        let socket = open(bind)?;
        socket.set_read_timeout(Some(Duration::from_millis(500)))?;
        let latest: Latest = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (l, s) = (latest.clone(), stop.clone());
        std::thread::Builder::new().name("sniffer".into()).spawn(move || run(socket, local, l, s))?;
        Ok(Sniffer { latest, stop })
    }

    /// The game server seen within `max_age`, if any.
    pub fn current(&self, max_age: Duration) -> Option<SocketAddrV4> {
        let guard = self.latest.lock().ok()?;
        guard.filter(|(_, at)| at.elapsed() <= max_age).map(|(addr, _)| addr)
    }
}

impl Drop for Sniffer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn run(socket: Socket, local: Vec<Ipv4Addr>, latest: Latest, stop: Arc<AtomicBool>) {
    use std::io::Read;
    let mut buf = vec![0u8; 65_536];
    let mut socket = socket;
    while !stop.load(Ordering::Relaxed) {
        match socket.read(&mut buf) {
            Ok(n) => {
                if let Some(server) = sniff::parse_ipv4_udp(&buf[..n]).and_then(|p| sniff::game_server(&p, &local))
                    && let Ok(mut g) = latest.lock()
                {
                    *g = Some((server, Instant::now()));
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
    Socket::new(Domain::IPV4, Type::RAW, Some(Protocol::UDP))
}
