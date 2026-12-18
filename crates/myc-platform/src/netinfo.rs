//! This machine's addresses and DNS servers.

use std::net::{IpAddr, Ipv4Addr};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetInfo {
    /// Every IPv4 address on an interface that is up (no loopback).
    pub local_v4: Vec<Ipv4Addr>,
    /// The address of the interface with the default gateway, used to capture game traffic.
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
