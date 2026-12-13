// Latency to each region.
//
// The round trip of a TCP handshake with the region's GameLift service endpoint (port 443; no
// privileges needed, and it works for Hong Kong, whose endpoint ignores ICMP). When that fails,
// the region's GameLift UDP ping beacon on port 7770, which echoes each datagram back. Addresses
// are looked up past /etc/hosts (see dns.rs), so regions your rules block still show their real
// latency, greyed out, instead of "disconnected".
//
// A pass starts the probes 50 ms apart, at most 8 at a time: a burst of simultaneous probes gets
// dropped on many home connections. Failed regions get one sequential retry.
use crate::dns::DnsCache;
use crate::region::Region;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{TcpStream, UdpSocket};

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const STAGGER: Duration = Duration::from_millis(50);
const MAX_CONCURRENCY: usize = 8;
const BEACON_PORT: u16 = 7770;

/// Round trip in ms, or None when the region didn't answer.
pub type Latency = Option<u32>;

async fn tcp_rtt(ip: Ipv4Addr) -> Option<u32> {
    let start = Instant::now();
    let stream = tokio::time::timeout(PROBE_TIMEOUT, TcpStream::connect(SocketAddr::from((ip, 443))))
        .await
        .ok()?
        .ok()?;
    let ms = start.elapsed().as_millis() as u32;
    drop(stream);
    Some(ms.max(1))
}

async fn beacon_rtt(ip: Ipv4Addr) -> Option<u32> {
    let sock = UdpSocket::bind("0.0.0.0:0").await.ok()?;
    sock.connect(SocketAddr::from((ip, BEACON_PORT))).await.ok()?;
    let payload = crate::dns::random_u64().to_be_bytes();
    let start = Instant::now();
    sock.send(&payload).await.ok()?;
    let mut buf = [0u8; 64];
    tokio::time::timeout(PROBE_TIMEOUT, async {
        loop {
            let n = sock.recv(&mut buf).await.ok()?;
            if buf[..n] == payload {
                return Some((start.elapsed().as_millis() as u32).max(1));
            }
        }
    })
    .await
    .ok()
    .flatten()
}

pub async fn probe(region: &Region, dns: &DnsCache) -> Latency {
    if let Some(ip) = dns.lookup(region.hosts[0]).await {
        if let Some(ms) = tcp_rtt(ip).await {
            return Some(ms);
        }
    }
    let beacon = dns.lookup(region.hosts[1]).await?;
    beacon_rtt(beacon).await
}

/// One pass over `regions`: (region index, latency) for each.
pub async fn measure_all(regions: Vec<&'static Region>, dns: Arc<DnsCache>) -> Vec<(&'static Region, Latency)> {
    let gate = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENCY));
    let mut tasks = Vec::with_capacity(regions.len());
    for (i, region) in regions.iter().copied().enumerate() {
        let (gate, dns) = (gate.clone(), dns.clone());
        tasks.push(tokio::spawn(async move {
            tokio::time::sleep(STAGGER * i as u32).await;
            let _permit = gate.acquire().await.ok()?;
            probe(region, &dns).await
        }));
    }
    let mut results = Vec::with_capacity(regions.len());
    for (region, task) in regions.into_iter().zip(tasks) {
        results.push((region, task.await.ok().flatten()));
    }
    // One sequential retry, so a single lost packet doesn't show "disconnected" until next time.
    for (region, ms) in results.iter_mut() {
        if ms.is_none() {
            *ms = probe(region, &dns).await;
        }
    }
    results
}

/// Adaptive cadence: 15 s while things change, relaxing by 15 s after every 3 stable passes, up
/// to 60 s. A change (a region going unreachable, a new connection) resets it to 15 s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cadence {
    seconds: u32,
    stable_passes: u32,
}

impl Default for Cadence {
    fn default() -> Self {
        Self { seconds: Self::FAST, stable_passes: 0 }
    }
}

impl Cadence {
    const FAST: u32 = 15;
    const SLOW: u32 = 60;
    const STEP: u32 = 15;
    const PASSES_PER_STEP: u32 = 3;

    pub fn seconds(&self) -> u32 {
        self.seconds
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn record(&mut self, stable: bool) {
        if !stable {
            self.reset();
            return;
        }
        if self.seconds >= Self::SLOW {
            return;
        }
        self.stable_passes += 1;
        if self.stable_passes >= Self::PASSES_PER_STEP {
            self.stable_passes = 0;
            self.seconds = (self.seconds + Self::STEP).min(Self::SLOW);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cadence_relaxes_and_resets() {
        let mut c = Cadence::default();
        let mut seen = vec![c.seconds()];
        for _ in 0..12 {
            c.record(true);
            seen.push(c.seconds());
        }
        assert_eq!(seen, vec![15, 15, 15, 30, 30, 30, 45, 45, 45, 60, 60, 60, 60]);
        c.record(false);
        assert_eq!(c.seconds(), 15);
    }

    #[test]
    fn beacon_echo_is_measured() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            // A local echo stands in for the beacon (the port is fixed, so bind it if free).
            let Ok(echo) = UdpSocket::bind(("127.0.0.1", BEACON_PORT)).await else { return };
            tokio::spawn(async move {
                let mut buf = [0u8; 64];
                if let Ok((n, from)) = echo.recv_from(&mut buf).await {
                    let _ = echo.send_to(&buf[..n], from).await;
                }
            });
            assert!(beacon_rtt(Ipv4Addr::LOCALHOST).await.is_some());
        });
    }
}
