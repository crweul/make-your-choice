use pnet::datalink::{self, Channel::Ethernet};
use pnet::packet::ethernet::{EthernetPacket, EtherTypes};
use pnet::packet::ipv4::Ipv4Packet;
use pnet::packet::udp::UdpPacket;
use pnet::packet::Packet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::thread;

const GAME_PORTS: std::ops::RangeInclusive<u16> = 7777..=7820;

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

pub struct TrafficSniffer {
    running: Arc<AtomicBool>,
}

impl TrafficSniffer {
    pub fn new<F>(callback: F) -> Self
    where F: Fn(String, u16, u16) + Send + 'static + Sync
    {
        let running = Arc::new(AtomicBool::new(true));
        
        // Spawn sniffing thread
        let running_clone = running.clone();
        thread::spawn(move || {
            Self::sniff(running_clone, callback);
        });

        Self {
            running,
        }
    }

    fn sniff<F>(running: Arc<AtomicBool>, callback: F)
    where F: Fn(String, u16, u16)
    {
        let interfaces = datalink::interfaces();
        let interface = interfaces
            .into_iter()
            .find(|iface| iface.is_up() && !iface.is_loopback() && !iface.ips.is_empty());

        let interface = match interface {
            Some(i) => i,
            None => {
                eprintln!("Sniffer: No suitable network interface found.");
                return;
            }
        };

        let local: Vec<Ipv4Addr> = interface
            .ips
            .iter()
            .filter_map(|n| match n.ip() {
                IpAddr::V4(v4) => Some(v4),
                IpAddr::V6(_) => None,
            })
            .collect();

        let (_, mut rx) = match datalink::channel(&interface, Default::default()) {
            Ok(Ethernet(tx, rx)) => (tx, rx),
            Ok(_) => {
                eprintln!("Sniffer: Unhandled channel type or error.");
                return;
            }
            Err(e) => {
                eprintln!("Sniffer: Failed to create channel: {}", e);
                return;
            }
        };

        while running.load(Ordering::Relaxed) {
            if let Ok(packet) = rx.next() {
                if let Some(packet) = EthernetPacket::new(packet) {
                    if packet.get_ethertype() == EtherTypes::Ipv4 {
                        if let Some(header) = Ipv4Packet::new(packet.payload()) {
                            if header.get_next_level_protocol()
                                == pnet::packet::ip::IpNextHeaderProtocols::Udp
                            {
                                if let Some(udp) = UdpPacket::new(header.payload()) {
                                    if let Some((remote_ip, port, local_port)) = game_server_side(
                                        header.get_source(),
                                        header.get_destination(),
                                        udp.get_source(),
                                        udp.get_destination(),
                                        &local,
                                    ) {
                                        callback(remote_ip.to_string(), port, local_port);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[allow(dead_code)]
    pub fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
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
}
