//! Linux specifics.

pub mod helper;
pub mod nft;

use std::ffi::CStr;
use std::fs;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::netinfo::NetInfo;

/// Runtime state the helper leaves for the app (cleared on reboot, like the nftables rules).
pub const STATE_DIR: &str = "/run/make-your-choice";
/// The helper's own copy of the AWS ranges.
pub const CACHE_DIR: &str = "/var/cache/make-your-choice";

pub fn is_root() -> bool {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() == 0 }
}

/// Runs a tool and returns its output, or `None` if it fails or takes longer than `timeout`.
pub fn run_with_timeout(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                child.stdout.take()?.read_to_string(&mut out).ok()?;
                return status.success().then_some(out);
            }
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

pub fn flush_dns() {
    let _ = run_with_timeout("resolvectl", &["flush-caches"], Duration::from_secs(3));
    let _ = run_with_timeout("nscd", &["-i", "hosts"], Duration::from_secs(3));
}

pub fn netinfo() -> NetInfo {
    let mut info = NetInfo { local_v4: local_addresses(), ..NetInfo::default() };
    // The address the kernel would use for the internet. Connecting a UDP socket sends nothing.
    info.primary_v4 = UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| s.connect("1.1.1.1:53").map(|_| s))
        .and_then(|s| s.local_addr())
        .ok()
        .and_then(|a| match a.ip() {
            IpAddr::V4(v4) if !v4.is_unspecified() => Some(v4),
            _ => None,
        });
    let stub = parse_nameservers(&fs::read_to_string("/etc/resolv.conf").unwrap_or_default());
    // systemd-resolved's stub (127.0.0.53) reads /etc/hosts; ask the real upstream servers instead.
    let upstream = parse_nameservers(&fs::read_to_string("/run/systemd/resolve/resolv.conf").unwrap_or_default());
    info.dns_servers = stub.into_iter().chain(upstream).filter(|ip| !ip.is_loopback()).collect();
    info.dns_servers.dedup();
    info
}

fn parse_nameservers(text: &str) -> Vec<IpAddr> {
    text.lines()
        .filter_map(|l| l.trim().strip_prefix("nameserver"))
        .filter_map(|rest| rest.split_whitespace().next()?.split('%').next()?.parse().ok())
        .collect()
}

fn local_addresses() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills a list we walk read-only and free once.
    unsafe {
        if libc::getifaddrs(&mut list) != 0 {
            return out;
        }
        let mut cur = list;
        while let Some(ifa) = cur.as_ref() {
            cur = ifa.ifa_next;
            let up = ifa.ifa_flags & libc::IFF_UP as u32 != 0;
            let loopback = ifa.ifa_flags & libc::IFF_LOOPBACK as u32 != 0;
            let Some(addr) = ifa.ifa_addr.as_ref() else { continue };
            if !up || loopback || i32::from(addr.sa_family) != libc::AF_INET {
                continue;
            }
            let sin = &*ifa.ifa_addr.cast::<libc::sockaddr_in>();
            let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
            if !ip.is_link_local() && !out.contains(&ip) {
                out.push(ip);
            }
            let _ = CStr::from_ptr(ifa.ifa_name);
        }
        libc::freeifaddrs(list);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nameservers() {
        let text =
            "# generated\nnameserver 127.0.0.53\nnameserver 192.168.1.1\nnameserver fe80::1%eth0\noptions edns0\n";
        let ns = parse_nameservers(text);
        assert_eq!(ns.len(), 3);
        assert_eq!(ns[1], "192.168.1.1".parse::<IpAddr>().expect("ip"));
    }
}
