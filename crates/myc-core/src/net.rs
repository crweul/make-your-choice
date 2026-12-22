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

/// How long a download waits for each step, and for more data, before the connection counts as dead.
const DOWNLOAD_WAIT: Duration = Duration::from_secs(20);

/// Downloads a file, reporting `(done, total)` bytes as it goes.
pub fn download(url: &str, limit: u64, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<Vec<u8>> {
    download_with(agent(), url, limit, DOWNLOAD_WAIT, progress)
}

fn download_with(
    agent: &Agent,
    url: &str,
    limit: u64,
    wait: Duration,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Vec<u8>> {
    let mut resp = agent
        .get(url)
        .header("Accept", "application/octet-stream")
        .config()
        // No overall timeout: an update takes minutes on a slow connection. The limit per read
        // starts again whenever data arrives, so only a connection that went quiet fails.
        .timeout_global(None)
        .timeout_resolve(Some(wait))
        .timeout_connect(Some(wait))
        .timeout_recv_response(Some(wait))
        .timeout_per_read(Some(wait))
        .build()
        .call()?;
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

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpListener;
    use std::thread;
    use std::time::Instant;

    use super::*;

    const WAIT: Duration = Duration::from_millis(500);
    const PIECE: [u8; 100] = [7; 100];
    const PIECES: usize = 14;

    /// Answers one request on this computer: announces `PIECES` pieces, sends `sent` of them 50 ms
    /// apart, then goes quiet with the connection open.
    fn serve(sent: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let url = format!("http://{}/file", listener.local_addr().expect("the port"));
        thread::spawn(move || {
            let (mut conn, _) = listener.accept().expect("a request");
            let _ = conn.read(&mut [0; 4096]);
            let _ = write!(conn, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", PIECES * PIECE.len());
            for _ in 0..sent {
                thread::sleep(Duration::from_millis(50));
                let _ = conn.write_all(&PIECE);
            }
            // Until the client hangs up, or long enough that one without a limit fails the test.
            let _ = conn.set_read_timeout(Some(WAIT * 10));
            let _ = conn.read(&mut [0; 1]);
        });
        url
    }

    /// Downloads with an agent whose overall timeout is as short as the wait for data.
    fn fetch(url: &str) -> Result<Vec<u8>> {
        let agent: Agent = Agent::config_builder().timeout_global(Some(WAIT)).proxy(None).build().into();
        download_with(&agent, url, 1024 * 1024, WAIT, &mut |_, _| {})
    }

    #[test]
    fn a_slow_download_may_outlast_every_timeout() {
        let started = Instant::now();
        let bytes = fetch(&serve(PIECES)).expect("a slow but steady download");
        assert_eq!(bytes, PIECE.repeat(PIECES));
        assert!(started.elapsed() > WAIT);
    }

    #[test]
    fn a_stalled_download_fails() {
        let error = fetch(&serve(2)).expect_err("a download that went quiet").to_string();
        assert!(error.contains("timeout: per read"), "{error}");
    }
}
