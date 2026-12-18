//! One shared HTTP client for every web request the app makes.

use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;

use ureq::Agent;

use crate::{Error, Result};

/// A plain product token. Dead by Queue answers browser-like user agents with HTTP 500.
pub const USER_AGENT: &str = concat!("MakeYourChoice/", env!("CARGO_PKG_VERSION"));

/// The shared client: rustls with ring, a 20 s overall timeout, our user agent.
pub fn agent() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        // Another crate may have installed a provider already; either way one is in place.
        // ring lacks post-quantum key exchange (hence the deprecation), but it builds everywhere
        // without a C toolchain beyond the system one, and the app only talks to public APIs.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).user_agent(USER_AGENT).build().into()
    })
}

/// GET `url` as text, up to `limit` bytes.
pub fn get_text(url: &str, limit: u64) -> Result<String> {
    let mut resp = agent().get(url).call()?;
    Ok(resp.body_mut().with_config().limit(limit).read_to_string()?)
}

/// A GET request with extra headers (GitHub wants an Accept header).
pub fn get_text_with(url: &str, headers: &[(&str, &str)], limit: u64) -> Result<String> {
    let mut req = agent().get(url);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let mut resp = req.call()?;
    Ok(resp.body_mut().with_config().limit(limit).read_to_string()?)
}

/// Result of a conditional GET.
pub struct Fetched {
    /// `None` when the server said the cached copy is still current (HTTP 304).
    pub body: Option<String>,
    pub etag: Option<String>,
}

/// GET with `If-None-Match`, so unchanged data isn't downloaded again.
pub fn get_if_changed(url: &str, etag: Option<&str>, limit: u64) -> Result<Fetched> {
    let mut req = agent().get(url);
    if let Some(tag) = etag {
        req = req.header("If-None-Match", tag);
    }
    let mut resp = req.call()?;
    let new_tag = resp.headers().get("etag").and_then(|v| v.to_str().ok()).map(str::to_owned);
    if resp.status().as_u16() == 304 {
        return Ok(Fetched { body: None, etag: etag.map(str::to_owned) });
    }
    let body = resp.body_mut().with_config().limit(limit).read_to_string()?;
    Ok(Fetched { body: Some(body), etag: new_tag })
}

/// Downloads a file, reporting `(done, total)` bytes as it goes.
pub fn download(url: &str, limit: u64, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<Vec<u8>> {
    let mut resp = agent().get(url).header("Accept", "application/octet-stream").call()?;
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    let mut reader = resp.body_mut().with_config().limit(limit).reader();
    let mut out = Vec::with_capacity(total.unwrap_or(0).min(limit) as usize);
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|e| Error::Http(e.to_string()))?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
        progress(out.len() as u64, total);
    }
    Ok(out)
}
