//! This machine's addresses and DNS servers.

use std::net::{IpAddr, Ipv4Addr, UdpSocket};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetInfo {
    /// Every IPv4 address on an interface that is up (no loopback).
    pub local_v4: Vec<Ipv4Addr>,
    /// The address this machine uses for the internet, used to capture game traffic.
    pub primary_v4: Option<Ipv4Addr>,
    /// The network's DNS servers.
    pub dns_servers: Vec<IpAddr>,
}

pub fn read() -> NetInfo {
    #[cfg(windows)]
    {
        crate::windows::netinfo()
    }
    #[cfg(target_os = "linux")]
    {
        crate::linux::netinfo()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        NetInfo::default()
    }
}

/// The address the system's routing picks for the internet. Connecting a UDP socket sends nothing.
pub(crate) fn routed_v4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:53").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if !v4.is_unspecified() => Some(v4),
        _ => None,
    }
}
