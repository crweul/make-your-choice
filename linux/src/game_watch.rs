// Is Dead by Daylight running?
//
// Used by "Only watch connections while Dead by Daylight is running". While the game is not
// running, /proc is scanned every 5 seconds for a process whose name starts with "DeadByDaylight"
// (Proton runs DeadByDaylight-Win64-Shipping.exe, which the kernel shortens to
// "DeadByDaylight-"). Once found, only that process is checked every 5 seconds. A scan reads one
// small file per process into a stack buffer: no allocation per process.
use std::io::Read;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

pub const CHECK_INTERVAL: Duration = Duration::from_secs(5);
const GAME_PREFIX: &[u8] = b"deadbydaylight";

/// True for a /proc/<pid>/comm value (with or without its trailing newline) of the game.
pub fn is_game_comm(comm: &[u8]) -> bool {
    comm.len() >= GAME_PREFIX.len() && comm[..GAME_PREFIX.len()].eq_ignore_ascii_case(GAME_PREFIX)
}

fn read_comm(path: &str, buf: &mut [u8; 64]) -> Option<usize> {
    let mut f = std::fs::File::open(path).ok()?;
    f.read(buf).ok()
}

/// Whether process `pid` is still the game (a reused PID is not).
pub fn is_game_pid(pid: u32) -> bool {
    let mut buf = [0u8; 64];
    let path = format!("/proc/{pid}/comm");
    read_comm(&path, &mut buf).map(|n| is_game_comm(&buf[..n])).unwrap_or(false)
}

/// The PID of a running game process, if any.
pub fn find_game_pid() -> Option<u32> {
    let mut buf = [0u8; 64];
    let mut path = String::with_capacity(32);
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        path.clear();
        use std::fmt::Write;
        let _ = write!(path, "/proc/{pid}/comm");
        if let Some(n) = read_comm(&path, &mut buf) {
            if is_game_comm(&buf[..n]) {
                return Some(pid);
            }
        }
    }
    None
}

/// Background thread reporting the game starting and stopping. `on_change(true)` is sent once
/// the game is found, `on_change(false)` once it is gone; the first state is always reported.
pub struct GameWatcher {
    stop: Option<mpsc::Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

impl GameWatcher {
    pub fn start(on_change: impl Fn(bool) + Send + 'static) -> Self {
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let handle = std::thread::Builder::new()
            .name("myc-game-watch".into())
            .spawn(move || {
                let mut pid: Option<u32> = None;
                let mut reported: Option<bool> = None;
                loop {
                    pid = match pid {
                        Some(p) if is_game_pid(p) => Some(p),
                        _ => find_game_pid(),
                    };
                    let running = pid.is_some();
                    if reported != Some(running) {
                        reported = Some(running);
                        on_change(running);
                    }
                    match stop_rx.recv_timeout(CHECK_INTERVAL) {
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        _ => break, // stop requested, or the watcher was dropped
                    }
                }
            })
            .ok();
        Self { stop: Some(stop_tx), handle }
    }
}

impl Drop for GameWatcher {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_game_process_names() {
        assert!(is_game_comm(b"DeadByDaylight-\n"));
        assert!(is_game_comm(b"DeadByDaylight"));
        assert!(is_game_comm(b"deadbydaylight-w"));
        assert!(!is_game_comm(b"DeadByDaylig"));
        assert!(!is_game_comm(b"steam\n"));
        assert!(!is_game_comm(b"wineserver\n"));
        assert!(!is_game_comm(b""));
    }

    #[test]
    fn scan_finds_nothing_here_and_checks_pids() {
        assert_eq!(find_game_pid(), None);
        assert!(!is_game_pid(std::process::id()));
        assert!(!is_game_pid(u32::MAX));
    }

    #[test]
    fn watcher_reports_first_state_and_stops_promptly() {
        let (tx, rx) = mpsc::channel();
        let w = GameWatcher::start(move |running| {
            let _ = tx.send(running);
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(false));
        let t = std::time::Instant::now();
        drop(w);
        assert!(t.elapsed() < Duration::from_secs(1), "stop does not wait for the 5 s tick");
    }

    /// cargo test --release -- --ignored --nocapture scan_cost
    #[test]
    #[ignore]
    fn scan_cost() {
        let procs = std::fs::read_dir("/proc")
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_str().map(|s| s.parse::<u32>().is_ok()).unwrap_or(false))
            .count();
        let n = 200;
        let t = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(find_game_pid());
        }
        let per_scan = t.elapsed() / n;
        let t = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(is_game_pid(1));
        }
        let per_check = t.elapsed() / n;
        println!("/proc scan: {procs} processes, {per_scan:?} per scan; single-PID check {per_check:?}");
    }
}
