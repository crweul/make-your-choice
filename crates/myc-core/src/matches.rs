//! Telling matches from lobbies you leave, and the match history.
//!
//! The game talks to one game server from the moment it joins a match's lobby until the match
//! ends, so the lobby counts as part of the match. What isn't a match: a lobby you join and leave
//! before the trial starts (it ends within a few minutes), the game pinging regions from the
//! menus (port 7770, never counted), and stray packets (the server has to keep answering).

use std::fs;
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::Path;

use serde::{Deserialize, Serialize};

/// A connection this long went on into a match. Lobbies you leave end well before this; the
/// trial itself starts a minute or two after the lobby fills.
pub const MATCH_AFTER_SECS: u64 = 240;
/// The server answered in this many separate seconds before the connection counts.
pub const CONNECT_SECS: u32 = 3;
/// A connection ends after this much silence. Loading the map can pause traffic for a moment.
pub const END_AFTER_SECS: u64 = 30;
/// The current match shows while the server was heard from this recently.
pub const SHOW_SECS: u64 = 8;
/// How many matches the history keeps.
pub const KEEP: usize = 65;
/// Connections followed at once; more means something other than the game is on these ports.
const MAX_LIVE: usize = 8;

/// One second of game traffic with one server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Traffic {
    pub server: SocketAddrV4,
    pub sent: u32,
    pub received: u32,
}

/// The game's connection to one game server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    /// The server; its port is the latest one seen.
    pub server: SocketAddrV4,
    /// Unix seconds of the first and the latest packet.
    pub started: u64,
    pub last: u64,
    /// Packets each way. Linux only sees what comes in, so `sent` stays 0 there.
    pub sent: u64,
    pub received: u64,
    /// Seconds in which the server sent something.
    answered: u32,
    /// Packets each way per 10 seconds over the first 6 minutes, for the log.
    buckets: Vec<(u32, u32)>,
}

impl Connection {
    fn new(server: SocketAddrV4, now: u64) -> Connection {
        Connection { server, started: now, last: now, sent: 0, received: 0, answered: 0, buckets: Vec::new() }
    }

    fn add(&mut self, now: u64, t: &Traffic) {
        self.server = t.server;
        self.last = now;
        self.sent += u64::from(t.sent);
        self.received += u64::from(t.received);
        self.answered += u32::from(t.received > 0);
        let i = usize::try_from(now.saturating_sub(self.started) / 10).unwrap_or(usize::MAX);
        if i < 36 {
            self.buckets.resize(self.buckets.len().max(i + 1), (0, 0));
            let b = &mut self.buckets[i];
            *b = (b.0.saturating_add(t.sent), b.1.saturating_add(t.received));
        }
    }

    /// Seconds from the first to the latest packet.
    pub fn secs(&self) -> u64 {
        self.last.saturating_sub(self.started)
    }

    /// The server keeps answering: a real connection, not a stray packet or one the firewall
    /// blocks on the way out.
    pub fn connected(&self) -> bool {
        self.answered >= CONNECT_SECS
    }

    /// The connection went on past the lobby into a match.
    pub fn is_match(&self) -> bool {
        self.connected() && self.secs() >= MATCH_AFTER_SECS
    }

    /// Packets per second each way, every 10 seconds of the first 6 minutes ("sent/received ..."),
    /// for the log.
    pub fn profile(&self) -> String {
        self.buckets.iter().map(|(s, r)| format!("{}/{}", s / 10, r / 10)).collect::<Vec<_>>().join(" ")
    }
}

/// Follows the game's connections to game servers, one second at a time. Each server is followed
/// on its own, so the next lobby starting while the last match winds down cuts neither short.
#[derive(Debug, Default)]
pub struct Tracker {
    live: Vec<Connection>,
}

impl Tracker {
    /// Feeds one second of traffic. Returns the connections that ended: those silent for
    /// [`END_AFTER_SECS`].
    pub fn tick(&mut self, now: u64, traffic: &[Traffic]) -> Vec<Connection> {
        for t in traffic.iter().filter(|t| t.sent + t.received > 0) {
            match self.live.iter_mut().find(|c| c.server.ip() == t.server.ip()) {
                Some(c) => c.add(now, t),
                None => {
                    let mut c = Connection::new(t.server, now);
                    c.add(now, t);
                    self.live.push(c);
                }
            }
        }
        let (ended, live): (Vec<_>, Vec<_>) =
            self.live.drain(..).partition(|c| now.saturating_sub(c.last) > END_AFTER_SECS);
        self.live = live;
        if self.live.len() > MAX_LIVE {
            // Keep the connections that look most like the game's.
            self.live.sort_by_key(|c| std::cmp::Reverse((c.connected(), c.last)));
            self.live.truncate(MAX_LIVE);
        }
        ended
    }

    /// The connection to show as the current match: connected, heard from recently, and the
    /// newest of those.
    pub fn current(&self, now: u64) -> Option<&Connection> {
        self.live.iter().filter(|c| c.connected() && now.saturating_sub(c.last) <= SHOW_SECS).max_by_key(|c| c.started)
    }

    /// Ends every connection now, as when the app quits.
    pub fn finish(&mut self) -> Vec<Connection> {
        std::mem::take(&mut self.live)
    }
}

/// Whether a match was in the regions you picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Check {
    Yours,
    NotYours,
    /// The region lock was disabled, so any region was fine.
    LockOff,
    /// The server's address doesn't tell its region.
    Unknown,
}

/// One match in the history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// Unix seconds when the game joined the lobby.
    pub start: u64,
    /// How long the match lasted, lobby included.
    pub secs: u32,
    pub server: Ipv4Addr,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// Your average ping to the region during the match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ping: Option<u32>,
    pub check: Check,
}

/// The newest matches, newest first. Kept on this PC only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    #[serde(default)]
    pub matches: Vec<Record>,
}

impl History {
    /// Reads a saved history. A missing or unreadable file is an empty history.
    pub fn load(path: &Path) -> History {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                log::warn!("match history unreadable, starting over: {e}");
                History::default()
            }),
            Err(_) => History::default(),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)
    }

    /// Adds a match, keeping the [`KEEP`] newest.
    pub fn add(&mut self, record: Record) {
        self.matches.push(record);
        self.matches.sort_by_key(|m| std::cmp::Reverse(m.start));
        self.matches.truncate(KEEP);
    }

    /// Matches in your regions, out of those the region lock decided.
    pub fn summary(&self) -> (usize, usize) {
        let decided = self.matches.iter().filter(|m| matches!(m.check, Check::Yours | Check::NotYours));
        let (mut yours, mut all) = (0, 0);
        for m in decided {
            all += 1;
            yours += usize::from(m.check == Check::Yours);
        }
        (yours, all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVER: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(3, 120, 1, 2), 7779);
    const OTHER: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(52, 1, 2, 3), 7781);

    fn traffic(server: SocketAddrV4, sent: u32, received: u32) -> Vec<Traffic> {
        vec![Traffic { server, sent, received }]
    }

    /// Runs `secs` seconds of steady traffic from `from`; returns any connection that ended.
    fn play(t: &mut Tracker, server: SocketAddrV4, from: u64, secs: u64) -> Vec<Connection> {
        (from..from + secs).flat_map(|now| t.tick(now, &traffic(server, 30, 30))).collect()
    }

    /// Silence until the connection ends.
    fn wait_out(t: &mut Tracker, from: u64) -> Option<Connection> {
        (from..from + END_AFTER_SECS + 2).find_map(|now| t.tick(now, &[]).pop())
    }

    #[test]
    fn a_lobby_you_leave_is_not_a_match() {
        let mut t = Tracker::default();
        assert!(play(&mut t, SERVER, 1000, 90).is_empty());
        assert!(t.current(1089).is_some(), "the lobby shows as the current match while you're in it");
        let ended = wait_out(&mut t, 1090).expect("ended");
        assert!(ended.connected() && !ended.is_match());
        assert!(t.current(1200).is_none());
    }

    #[test]
    fn a_lobby_that_goes_on_into_a_match_counts_from_the_lobby() {
        let mut t = Tracker::default();
        play(&mut t, SERVER, 1000, 70);
        // Loading the map: 20 seconds without traffic don't end the connection.
        for now in 1070..1090 {
            assert!(t.tick(now, &[]).is_empty());
        }
        play(&mut t, SERVER, 1090, 600);
        let ended = wait_out(&mut t, 1690).expect("ended");
        assert!(ended.is_match());
        assert_eq!(ended.started, 1000);
        assert_eq!(ended.secs(), 689);
        assert!(!ended.profile().is_empty());
    }

    #[test]
    fn stray_and_one_way_packets_never_connect() {
        let mut t = Tracker::default();
        t.tick(1000, &traffic(SERVER, 1, 0));
        assert!(t.current(1000).is_none());
        for now in 1001..1300 {
            t.tick(now, &traffic(SERVER, 5, 0));
        }
        assert!(t.current(1299).is_none(), "nothing came back from the server");
        let ended = t.finish().pop().expect("live");
        assert!(!ended.connected() && !ended.is_match());
    }

    #[test]
    fn incoming_traffic_alone_is_enough() {
        // Linux only sees packets coming in.
        let mut t = Tracker::default();
        for now in 1000..1300 {
            t.tick(now, &traffic(SERVER, 0, 30));
        }
        assert!(t.current(1299).is_some());
        assert!(t.finish().pop().expect("live").is_match());
    }

    #[test]
    fn the_next_lobby_shows_while_the_last_match_winds_down() {
        let mut t = Tracker::default();
        play(&mut t, SERVER, 1000, 300);
        // A few more packets from the old server while the next lobby starts.
        let mut ended = Vec::new();
        for now in 1300..1340 {
            let mut both = traffic(OTHER, 30, 30);
            if now < 1305 {
                both.extend(traffic(SERVER, 2, 2));
            }
            ended.extend(t.tick(now, &both));
            if now >= 1303 {
                assert_eq!(t.current(now).map(|c| c.server), Some(OTHER), "at {now}");
            }
        }
        assert_eq!(ended.len(), 1);
        assert_eq!(*ended[0].server.ip(), *SERVER.ip());
        assert_eq!(ended[0].secs(), 304);
        assert!(ended[0].is_match());
        assert_eq!(t.current(1339).map(|c| c.started), Some(1300), "the new lobby wasn't cut short");
    }

    #[test]
    fn the_current_match_hides_soon_after_the_server_goes_quiet() {
        let mut t = Tracker::default();
        play(&mut t, SERVER, 1000, 60);
        assert!(t.current(1059 + SHOW_SECS).is_some());
        assert!(t.current(1060 + SHOW_SECS).is_none());
    }

    fn record(start: u64, check: Check) -> Record {
        Record {
            start,
            secs: 900,
            server: Ipv4Addr::new(3, 120, 1, 2),
            region: Some("eu-central-1".into()),
            ping: Some(31),
            check,
        }
    }

    #[test]
    fn history_keeps_the_newest_65_and_counts_your_regions() {
        let mut h = History::default();
        for i in 0..70 {
            h.add(record(1000 + i, if i % 10 == 0 { Check::NotYours } else { Check::Yours }));
        }
        h.add(record(10, Check::LockOff));
        assert_eq!(h.matches.len(), KEEP);
        assert_eq!(h.matches[0].start, 1069, "newest first");
        assert!(h.matches.iter().all(|m| m.start >= 1005), "the oldest are dropped");
        assert_eq!(h.summary(), (59, 65));
    }

    #[test]
    fn history_survives_a_round_trip_and_bad_files() {
        let dir = std::env::temp_dir().join(format!("myc-matches-{}", std::process::id()));
        let path = dir.join("matches.json");
        let mut h = History::default();
        h.add(record(1000, Check::Yours));
        h.add(Record { region: None, ping: None, check: Check::Unknown, ..record(2000, Check::Yours) });
        h.save(&path).expect("save");
        assert_eq!(History::load(&path), h);
        fs::write(&path, "{ not json").expect("write");
        assert_eq!(History::load(&path), History::default());
        assert_eq!(History::load(&dir.join("missing.json")), History::default());
        let _ = fs::remove_dir_all(dir);
    }
}
