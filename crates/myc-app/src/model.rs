//! The app's state, and everything the window and tray show, derived from it.
//!
//! Kept free of Slint windows and of system calls so it can be tested directly.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::SocketAddrV4;
use std::path::PathBuf;

use chrono::{DateTime, Datelike, TimeZone, Timelike};
use myc_core::credits::{self, Person as GhPerson};
use myc_core::dbq::Queue;
use myc_core::format;
use myc_core::game::Trailer;
use myc_core::i18n::{Lang, Texts};
use myc_core::matches::{Check, History, Record};
use myc_core::news::Article;
use myc_core::plan::{self, Firewall, Health, Observed, Status};
use myc_core::regions::{Catalog, Group};
use myc_core::settings::{Accent, Design as DesignMode, GAME_SPLASH, Settings, Theme as ThemeMode};
use myc_core::update::{Release, Version};
use myc_platform::appearance::Appearance;
use slint::SharedString;

use crate::gamefiles::{Kind, Tile};
use crate::updater::{Failure, Staged};
use crate::{
    KeyValue, MatchDay, MatchKind, MatchNow, MatchRow, NewsPost, Note, Person, RegionRow, SplashTile, StatusInfo,
    StatusKind, UpdateInfo,
};

/// The splash screen library as the window shows it.
#[derive(Debug, Clone, Default)]
pub struct SplashView {
    pub tiles: Vec<SplashTile>,
    /// Tiles on Official and Custom (which counts the add tile).
    pub counts: [i32; 2],
    /// The tab of the splash screen in place.
    pub tab: i32,
    /// While official splash art is checked for or downloads: what's happening, and how far
    /// (0 to 1, or below 0 while that isn't known yet).
    pub fetch: Option<(String, f32)>,
}

/// How the official splash art download is going.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PresetFetch {
    #[default]
    Idle,
    /// Looking for new splash art in the repository.
    Checking,
    /// `done` of `total` new images are in.
    Downloading { done: usize, total: usize },
}

/// A message shown in the window, kept as a text key so it follows language changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Msg {
    pub key: &'static str,
    /// 0 neutral, 1 success, 2 warning, 3 error
    pub kind: i32,
    pub args: Vec<(&'static str, String)>,
}

impl Msg {
    pub fn new(key: &'static str, kind: i32) -> Msg {
        Msg { key, kind, args: Vec::new() }
    }

    pub fn note(&self, tx: &Texts) -> Note {
        let args: Vec<(&str, &str)> = self.args.iter().map(|(k, v)| (*k, v.as_str())).collect();
        Note { text: tx.fill(self.key, &args).into(), kind: self.kind }
    }
}

fn note(msg: Option<&Msg>, tx: &Texts) -> Note {
    msg.map(|m| m.note(tx)).unwrap_or_default()
}

/// Where a new version stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UpdatePhase {
    /// Nothing to do: up to date, or not checked yet.
    Idle,
    /// Downloading in the background (0 to 1).
    Downloading(f32),
    /// Downloaded and checked; it installs at the next restart.
    Ready,
    /// Restart now was clicked.
    Restarting,
    /// The download failed, retries included.
    Failed(Failure),
    /// A new version is out, but this copy can't install it itself.
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderState {
    /// Found automatically.
    Auto,
    /// Chosen in Options, and the game is there.
    Chosen,
    /// Nothing found and nothing chosen.
    Missing,
    /// Chosen, but the game isn't there.
    Invalid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentMatch {
    pub server: SocketAddrV4,
    /// The AWS region of the server, when its address is in the AWS ranges.
    pub region: Option<String>,
    /// Unix seconds when the game joined the match's lobby.
    pub started: u64,
}

pub struct State {
    pub settings: Settings,
    pub sys_lang: Option<Lang>,
    pub appearance: Appearance,
    pub linux: bool,
    pub observed: Option<Observed>,
    pub busy: bool,
    pub servers_note: Option<Msg>,
    pub latency: HashMap<String, u32>,
    pub online: Option<HashMap<String, bool>>,
    pub current: Option<CurrentMatch>,
    pub queue: Option<(String, Queue)>,
    pub install: Option<PathBuf>,
    pub folder: FolderState,
    /// The last folder picked in Options didn’t contain the game.
    pub folder_pick_bad: bool,
    pub exes: Vec<PathBuf>,
    pub trailer: Trailer,
    pub game_note: Option<Msg>,
    pub hosts_note: Option<Msg>,
    /// The newest release, when it is newer than this copy.
    pub update: Option<Release>,
    pub update_phase: UpdatePhase,
    /// The update downloaded and waiting to be installed.
    pub staged: Option<Staged>,
    /// The version whose banner the user closed.
    pub banner_closed: Option<Version>,
    pub checking: bool,
    pub up_to_date: bool,
    pub update_note: Option<Msg>,
    pub credits: BTreeMap<u64, GhPerson>,
    pub avatars: HashMap<u64, slint::Image>,
    /// Matches played earlier, newest first.
    pub history: History,
    /// The splash screens to pick from, with their previews.
    pub splash_tiles: Vec<(Tile, slint::Image)>,
    /// How the official splash art download is going.
    pub presets_fetch: PresetFetch,
    /// The newest announcements on Steam that have their picture, newest first.
    pub news: Vec<NewsItem>,
}

/// A post in the sidebar's news carousel, with its picture.
pub struct NewsItem {
    pub article: Article,
    pub picture: slint::Image,
}

impl State {
    pub fn new(settings: Settings, sys_lang: Option<Lang>, appearance: Appearance) -> State {
        State {
            settings,
            sys_lang,
            appearance,
            linux: cfg!(target_os = "linux"),
            observed: None,
            busy: false,
            servers_note: None,
            latency: HashMap::new(),
            online: None,
            current: None,
            queue: None,
            install: None,
            folder: FolderState::Missing,
            folder_pick_bad: false,
            exes: Vec::new(),
            trailer: Trailer::Missing,
            game_note: None,
            hosts_note: None,
            update: None,
            update_phase: UpdatePhase::Idle,
            staged: None,
            banner_closed: None,
            checking: false,
            up_to_date: false,
            update_note: None,
            credits: BTreeMap::new(),
            avatars: HashMap::new(),
            history: History::default(),
            splash_tiles: Vec::new(),
            presets_fetch: PresetFetch::Idle,
            news: Vec::new(),
        }
    }

    /// The library's tabs.
    pub fn splash_view(&self) -> SplashView {
        let tx = self.tx();
        let chosen = self.settings.splash.as_deref().unwrap_or(GAME_SPLASH);
        let mut view = SplashView { counts: [0, 1], ..SplashView::default() };
        for (t, image) in &self.splash_tiles {
            let tab = match t.kind {
                Kind::GameNow | Kind::Preset => 0,
                Kind::Yours => 1,
            };
            let slot = &mut view.counts[tab];
            // The game's own also stands for its official copy, which isn't shown.
            let selected = t.id == chosen || t.same_as.as_deref() == Some(chosen);
            if selected {
                view.tab = tab as i32;
            }
            view.tiles.push(SplashTile {
                id: t.id.as_str().into(),
                tab: tab as i32,
                pos: *slot,
                image: image.clone(),
                caption: t.name.as_str().into(),
                current: t.kind == Kind::GameNow,
                selected,
            });
            *slot += 1;
        }
        view.fetch = match self.presets_fetch {
            PresetFetch::Idle => None,
            PresetFetch::Checking => Some((tx.get("lib_checking").to_owned(), -1.0)),
            PresetFetch::Downloading { done, total } => Some((
                tx.fill("lib_downloading", &[("n", &done.to_string()), ("m", &total.to_string())]),
                done as f32 / total.max(1) as f32,
            )),
        };
        view
    }

    /// Takes the worker's tiles, turning their previews into images once.
    pub fn set_splash_tiles(&mut self, tiles: Vec<Tile>) {
        self.splash_tiles = tiles
            .into_iter()
            .map(|mut t| {
                let image = t.thumb.take().map(|p| p.to_image()).unwrap_or_default();
                (t, image)
            })
            .collect();
    }

    pub fn lang(&self) -> Lang {
        self.settings.language.or(self.sys_lang).unwrap_or(Lang::En)
    }

    pub fn tx(&self) -> &'static Texts {
        Texts::of(self.lang())
    }

    /// Picks the UI language; `None` is Automatic. Another language starts with its own form of
    /// the Cyrillic letters: Alternative letterforms goes off for Russian and Ukrainian, and on
    /// for Bulgarian.
    pub fn set_language(&mut self, language: Option<Lang>) {
        let before = self.lang();
        self.settings.language = language;
        if self.lang() != before {
            self.settings.other_letterforms = false;
        }
    }

    /// Whether the window uses Zürich Sans's alternative letterforms: the option is on and the
    /// UI is in a language written in Cyrillic.
    pub fn alt_letterforms(&self) -> bool {
        self.lang().cyrillic() && self.lang().alt_letterforms() != self.settings.other_letterforms
    }

    pub fn dark(&self) -> bool {
        match self.settings.theme {
            ThemeMode::System => self.appearance.dark,
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        }
    }

    /// Whether the window takes WinUI's design. System: WinUI on Windows, Adwaita elsewhere.
    pub fn winui(&self) -> bool {
        match self.settings.design {
            DesignMode::System => cfg!(windows),
            DesignMode::Adwaita => false,
            DesignMode::Winui => true,
        }
    }

    /// The Design language row's choice: 0 System, 1 Adwaita, 2 WinUI.
    pub fn design_index(&self) -> i32 {
        match self.settings.design {
            DesignMode::System => 0,
            DesignMode::Adwaita => 1,
            DesignMode::Winui => 2,
        }
    }

    /// Under System: the design language that it stands for.
    pub fn design_hint(&self) -> String {
        if self.settings.design != DesignMode::System {
            return String::new();
        }
        self.tx().fill("design_hint", &[("name", if self.winui() { "WinUI" } else { "Adwaita" })])
    }

    /// WinUI's accent fills and text: the system's own shades of its accent on Windows, else
    /// derived from the accent in use.
    pub fn win_accent(&self) -> crate::accent::WinTokens {
        match (self.settings.accent, self.appearance.shades) {
            (Accent::System, Some(s)) => crate::accent::WinTokens {
                ac_light: s.dark1,
                acx_light: s.dark2,
                ac_dark: s.light2,
                acx_dark: s.light3,
            },
            _ => crate::accent::winui(self.accent_base()),
        }
    }

    pub fn accent_base(&self) -> [u8; 3] {
        match (self.settings.accent, self.appearance.accent) {
            (Accent::System, Some(c)) => c,
            _ => crate::accent::SLATE,
        }
    }

    pub fn status(&self) -> Status {
        let obs = self.observed.clone().unwrap_or(Observed { hosts: None, firewall: Firewall::Absent });
        plan::evaluate(&obs, self.settings.last_apply, Catalog::get())
    }

    pub fn selected(&self) -> BTreeSet<String> {
        self.settings.selected.iter().cloned().collect()
    }

    fn kind(&self, status: &Status) -> StatusKind {
        if self.busy {
            return StatusKind::Busy;
        }
        match status.health {
            Health::Active => StatusKind::Ok,
            Health::Partly(_) => StatusKind::Warn,
            Health::Disabled => StatusKind::Off,
        }
    }

    /// Edits on Servers or a Enforced mode change that aren't applied yet.
    pub fn dirty(&self) -> bool {
        let status = self.status();
        let Some(applied) = &status.allowed else { return false };
        !self.busy && (applied != &self.selected() || self.strict_pending())
    }

    pub fn strict_pending(&self) -> bool {
        let applied = self.status().allowed.is_some();
        applied && !self.busy && self.settings.last_apply.is_some_and(|l| l.strict != self.settings.strict)
    }

    pub fn can_apply(&self) -> bool {
        let status = self.status();
        let same = status.allowed.as_ref() == Some(&self.selected()) && !self.strict_pending();
        !self.busy && !self.settings.selected.is_empty() && !(same && status.health == Health::Active)
    }

    pub fn can_disable(&self) -> bool {
        !self.busy && self.status().health != Health::Disabled
    }

    pub fn city(&self, code: &str) -> String {
        Catalog::get().city(code, self.lang())
    }

    fn match_ms(&self, region: Option<&str>) -> String {
        region
            .and_then(|code| self.latency.get(code))
            .map(|ms| format::latency(*ms, self.tx()))
            .unwrap_or_else(|| "–".into())
    }

    /// The region of the current match. Some game servers use addresses Amazon lists as GLOBAL
    /// rather than under a region; then the region comes from the server's reverse DNS name if it
    /// has one, or else is only known when the lock is active with a single region, because the
    /// game can't be anywhere else.
    pub fn match_region(&self) -> Option<String> {
        let m = self.current.as_ref()?;
        if let Some(region) = &m.region {
            return Some(region.clone());
        }
        let status = self.status();
        match (&status.health, &status.allowed) {
            (Health::Active, Some(allowed)) if allowed.len() == 1 => allowed.iter().next().cloned(),
            _ => None,
        }
    }

    /// Whether a match on `region` is in your regions, judged by what is in effect now.
    pub fn check(&self, region: Option<&str>) -> Check {
        let status = self.status();
        match (&status.allowed, region) {
            (None, _) => Check::LockOff,
            (Some(_), None) => Check::Unknown,
            (Some(allowed), Some(code)) if allowed.contains(code) => Check::Yours,
            (Some(_), Some(_)) => Check::NotYours,
        }
    }

    /// The current match at the top of Matches.
    pub fn match_now<Tz: TimeZone>(&self, now: &DateTime<Tz>) -> MatchNow {
        let Some(m) = &self.current else { return MatchNow::default() };
        let tx = self.tx();
        let region = self.match_region();
        let check = self.check(region.as_deref());
        let latency = region.as_deref().and_then(|c| self.latency.get(c)).copied();
        let started = local(now, m.started).map(|t| format::clock(t.hour(), t.minute(), tx)).unwrap_or_default();
        let secs = u64::try_from(now.timestamp()).unwrap_or(0).saturating_sub(m.started);
        MatchNow {
            active: true,
            city: self.city_or_unknown(region.as_deref()).into(),
            code: region.clone().unwrap_or_else(|| m.server.ip().to_string()).into(),
            check: check_index(check),
            check_text: tx
                .get(match check {
                    Check::Yours => "in_yours",
                    Check::NotYours => "not_yours_short",
                    Check::LockOff => "sel_is_off",
                    Check::Unknown => "unknown_region",
                })
                .into(),
            started: tx.fill("started", &[("t", &started)]).into(),
            latency: latency.map(|ms| format::latency(ms, tx)).unwrap_or_else(|| "–".into()).into(),
            lat_level: latency.map(format::latency_level).unwrap_or(4),
            duration: format::duration(u32::try_from(secs).unwrap_or(u32::MAX), tx).into(),
        }
    }

    /// The match history, one entry per day, newest first.
    pub fn match_days<Tz: TimeZone>(&self, now: &DateTime<Tz>) -> Vec<MatchDay> {
        let tx = self.tx();
        let today = now.date_naive();
        let mut days: Vec<(chrono::NaiveDate, Vec<MatchRow>)> = Vec::new();
        for r in &self.history.matches {
            let Some(t) = local(now, r.start) else { continue };
            let row = self.match_row(r, t.hour(), t.minute());
            match days.last_mut() {
                Some((day, rows)) if *day == t.date_naive() => rows.push(row),
                _ => days.push((t.date_naive(), vec![row])),
            }
        }
        days.into_iter()
            .map(|(day, rows)| {
                let ymd = (day.year(), day.month(), day.day());
                let ago = (today - day).num_days();
                let title = format::day(ymd, day.weekday().num_days_from_monday(), ago, today.year(), tx);
                MatchDay { title: title.into(), rows: slint::ModelRc::new(slint::VecModel::from(rows)) }
            })
            .collect()
    }

    fn match_row(&self, r: &Record, hour: u32, minute: u32) -> MatchRow {
        let tx = self.tx();
        let (note, label) = match r.check {
            Check::Yours => ("", "in_yours"),
            Check::NotYours => ("not_yours_short", "not_yours_short"),
            Check::LockOff => ("sel_was_off", "sel_was_off"),
            Check::Unknown => ("", "unknown_region"),
        };
        MatchRow {
            time: format::clock(hour, minute, tx).into(),
            city: self.city_or_unknown(r.region.as_deref()).into(),
            code: r.region.clone().unwrap_or_else(|| r.server.to_string()).into(),
            note: if note.is_empty() { "".into() } else { tx.get(note).into() },
            check: check_index(r.check),
            check_text: tx.get(label).into(),
            latency: r.ping.map(|ms| format::latency(ms, tx)).unwrap_or_else(|| "–".into()).into(),
            lat_level: r.ping.map(format::latency_level).unwrap_or(4),
            duration: format::duration(r.secs, tx).into(),
        }
    }

    /// "47 of the last 50 in your regions"; empty when no match was judged by your regions.
    pub fn match_summary(&self) -> String {
        match self.history.summary() {
            (_, 0) => String::new(),
            (yours, all) => self.tx().fill("history_sum", &[("n", &yours.to_string()), ("m", &all.to_string())]),
        }
    }

    fn city_or_unknown(&self, region: Option<&str>) -> String {
        region.map(|c| self.city(c)).unwrap_or_else(|| self.tx().get("unknown_region").to_owned())
    }

    pub fn status_info(&self) -> StatusInfo {
        let tx = self.tx();
        let status = self.status();
        let kind = self.kind(&status);
        let (title, detail) = match kind {
            StatusKind::Ok => (tx.get("ok_t"), tx.get("ok_d").to_owned()),
            StatusKind::Warn => {
                let reason = match status.health {
                    Health::Partly(r) => r.text_key(),
                    _ => "warn_d",
                };
                (tx.get("warn_t"), tx.get(self.page_key(reason)).to_owned())
            }
            StatusKind::Off => (tx.get("pill_off"), tx.get("off_d").to_owned()),
            StatusKind::Busy => (tx.get("applying"), tx.get("busy_d").to_owned()),
        };
        let (regions_text, regions_set) = match &status.allowed {
            Some(set) if !set.is_empty() => {
                // Catalog order, not alphabetical.
                let cities: Vec<String> = Catalog::get()
                    .regions
                    .iter()
                    .filter(|r| set.contains(&r.code))
                    .map(|r| self.city(&r.code))
                    .collect();
                (format::city_list(&cities, tx), true)
            }
            _ => (tx.get("any_region").to_owned(), false),
        };
        let mut info = StatusInfo {
            kind,
            title: title.into(),
            pill_label: title.into(),
            detail: detail.into(),
            regions_text: regions_text.into(),
            regions_set,
            match_kind: MatchKind::Idle,
            can_disable: matches!(kind, StatusKind::Ok | StatusKind::Warn),
            ..Default::default()
        };
        if self.current.is_some() {
            let region = self.match_region();
            let region = region.as_deref();
            info.match_city =
                region.map(|c| self.city(c)).unwrap_or_else(|| tx.get("unknown_region").to_owned()).into();
            info.match_ms = if region.is_some() { self.match_ms(region).into() } else { "".into() };
            let foreign = !self.busy
                && match (&status.allowed, region) {
                    (Some(allowed), Some(code)) => !allowed.contains(code),
                    _ => false,
                };
            info.match_kind = if foreign { MatchKind::Foreign } else { MatchKind::Ours };
            if foreign {
                info.mismatch_text = tx.fill("not_yours", &[("city", &info.match_city)]).into();
            }
            if let (Some((code, q)), Some(region)) = (&self.queue, region)
                && code == region
            {
                info.queue_text = format::queue(*q, tx).into();
            }
        }
        info
    }

    /// The Servers list, group by group.
    pub fn groups(&self) -> Vec<(SharedString, SharedString, Vec<RegionRow>)> {
        let tx = self.tx();
        let catalog = Catalog::get();
        let selected = self.selected();
        let connected = self.match_region();
        Group::ALL
            .iter()
            .map(|&g| {
                let rows: Vec<RegionRow> = catalog
                    .in_group(g)
                    .map(|r| {
                        let is_connected = connected.as_deref() == Some(r.code.as_str());
                        let ms = self.latency.get(&r.code).copied();
                        let online = self.online.as_ref().and_then(|o| o.get(&r.code).copied());
                        let (status_text, status_kind) = if is_connected {
                            (tx.get("connected_l"), 3)
                        } else {
                            match online {
                                Some(true) => (tx.get("on"), 0),
                                Some(false) => (tx.get("off"), 1),
                                None => (tx.get("unknown"), 2),
                            }
                        };
                        let queue = match (&self.queue, is_connected) {
                            (Some((code, q)), true) if code == &r.code => format::queue(*q, tx),
                            _ => String::new(),
                        };
                        RegionRow {
                            code: r.code.as_str().into(),
                            city: r.name.get(self.lang()).into(),
                            latency: ms.map(|ms| format::latency(ms, tx)).unwrap_or_else(|| "–".into()).into(),
                            lat_level: ms.map(format::latency_level).unwrap_or(4),
                            status: status_text.into(),
                            status_kind,
                            checked: selected.contains(&r.code),
                            connected: is_connected,
                            queue: queue.into(),
                        }
                    })
                    .collect();
                let n = rows.iter().filter(|r| r.checked).count().to_string();
                let m = rows.len().to_string();
                (tx.get(g.text_key()).into(), tx.fill("of", &[("n", &n), ("m", &m)]).into(), rows)
            })
            .collect()
    }

    pub fn servers_note(&self) -> Note {
        match &self.servers_note {
            Some(m) => m.note(self.tx()),
            None => Note { text: self.tx().get("tip").into(), kind: 0 },
        }
    }

    pub fn game_note(&self) -> Note {
        let msg = self.game_note.clone().map(|m| Msg { key: self.page_key(m.key), ..m });
        note(msg.as_ref(), self.tx())
    }

    /// The key of a text that names the page with the game folder, for the window's design: the page
    /// is Preferences in Adwaita and Settings in WinUI.
    fn page_key(&self, key: &'static str) -> &'static str {
        match key {
            "warn_no_game" if self.winui() => "warn_no_game_settings",
            "need_folder" if self.winui() => "need_folder_settings",
            _ => key,
        }
    }

    pub fn hosts_note(&self) -> Note {
        note(self.hosts_note.as_ref(), self.tx())
    }

    pub fn update_note(&self) -> Note {
        note(self.update_note.as_ref(), self.tx())
    }

    pub fn accent_hint(&self) -> &'static str {
        let tx = self.tx();
        match (self.settings.accent, self.appearance.accent) {
            (Accent::Slate, _) => tx.get("accent_hint_slate"),
            (Accent::System, None) => tx.get("accent_hint_none"),
            (Accent::System, Some(_)) => tx.get("accent_hint_sys"),
        }
    }

    pub fn lang_hint(&self) -> String {
        if self.settings.language.is_some() {
            return String::new();
        }
        let tx = self.tx();
        match self.sys_lang {
            Some(l) => tx.fill("auto_hint", &[("name", Texts::of(l).get("language_name"))]),
            None => tx.get("auto_fallback").to_owned(),
        }
    }

    pub fn folder_path(&self) -> String {
        match (&self.install, &self.settings.game_folder) {
            (Some(p), _) => p.display().to_string(),
            (None, Some(p)) => p.display().to_string(),
            (None, None) => self.tx().get("no_folder").to_owned(),
        }
    }

    pub fn folder_note(&self) -> Note {
        let tx = self.tx();
        if self.folder_pick_bad {
            return Note { text: tx.get("folder_bad").into(), kind: 2 };
        }
        let (key, kind) = match self.folder {
            FolderState::Auto => ("folder_d", 1),
            FolderState::Chosen => ("folder_set", 1),
            FolderState::Missing => ("folder_missing", 2),
            FolderState::Invalid => ("folder_bad", 2),
        };
        Note { text: tx.get(key).into(), kind }
    }

    /// The update area in About, the sidebar's version and the banner.
    pub fn update_info(&self) -> UpdateInfo {
        let tx = self.tx();
        let ready = self.staged.as_ref().map(|s| myc_core::update::short(&s.version)).unwrap_or_default();
        let newest = self.update.as_ref().map(|r| myc_core::update::short(&r.version)).unwrap_or_default();
        let fill = |key: &str, v: &str| tx.fill(key, &[("v", v)]);
        let (state, title, detail) = match self.update_phase {
            UpdatePhase::Idle => (0, String::new(), ""),
            UpdatePhase::Downloading(p) if p > 0.0 => {
                let percent = format!("{}", (p * 100.0).floor() as u32);
                (1, tx.fill("upd_progress", &[("v", &newest), ("p", &percent)]), "")
            }
            UpdatePhase::Downloading(_) => (1, fill("upd_downloading", &newest), ""),
            UpdatePhase::Ready => (2, fill("upd_ready", &ready), ""),
            UpdatePhase::Restarting => (3, fill("upd_ready", &ready), ""),
            UpdatePhase::Failed(why) => {
                let key = match why {
                    Failure::Network => "upd_fail_net",
                    Failure::Damaged => "upd_fail_bad",
                    Failure::Disk => "upd_fail_disk",
                };
                (4, fill("upd_failed", &newest), tx.get(key))
            }
            UpdatePhase::Manual => (5, fill("upd_manual", &newest), tx.get("upd_manual_d")),
        };
        // Restarting keeps the banner (as "Restarting…") when it was showing.
        let banner = matches!(self.update_phase, UpdatePhase::Ready | UpdatePhase::Restarting)
            && self.staged.as_ref().is_some_and(|s| self.banner_closed.as_ref() != Some(&s.version));
        UpdateInfo {
            state,
            title: title.into(),
            detail: detail.into(),
            ready_label: fill("ver_ready", &ready).into(),
            banner,
        }
    }

    /// The tray's update item: Restart to update, or a link to a version this copy can't install.
    pub fn tray_update_label(&self) -> String {
        match self.update_phase {
            UpdatePhase::Ready => self.tx().get("tray_restart").to_owned(),
            UpdatePhase::Manual => self.update_to(),
            _ => String::new(),
        }
    }

    pub fn update_to(&self) -> String {
        self.update
            .as_ref()
            .map(|r| self.tx().fill("update_to", &[("v", &myc_core::update::short(&r.version))]))
            .unwrap_or_default()
    }

    pub fn person(&self, id: u64) -> Person {
        match self.credits.get(&id) {
            Some(p) => Person {
                ready: true,
                name: p.display_name().into(),
                handle: p.handle().unwrap_or_default().into(),
                initial: p.initial().into(),
                url: p.profile_url().into(),
                avatar: self.avatars.get(&id).cloned().unwrap_or_default(),
                has_avatar: self.avatars.contains_key(&id),
            },
            None => Person { url: myc_core::REPO_URL.into(), ..Default::default() },
        }
    }

    pub fn creator(&self) -> Person {
        self.person(credits::CREATOR_ID)
    }

    pub fn thanks(&self) -> Vec<Person> {
        credits::THANKS_IDS.iter().map(|id| self.person(*id)).collect()
    }

    /// The sidebar's news carousel; empty while the option is off.
    pub fn news_posts(&self) -> Vec<NewsPost> {
        if !self.settings.show_news {
            return Vec::new();
        }
        let tx = self.tx();
        let total = self.news.len().to_string();
        (1usize..)
            .zip(&self.news)
            .map(|(n, item)| NewsPost {
                title: item.article.title.as_str().into(),
                url: item.article.url.as_str().into(),
                image: item.picture.clone(),
                place: tx.fill("news_of", &[("n", &n.to_string()), ("m", &total)]).into(),
            })
            .collect()
    }

    pub fn build_rows(&self, build: &BuildInfo) -> Vec<KeyValue> {
        let tx = self.tx();
        let version = semver::Version::parse(myc_core::VERSION).ok();
        let beta = version.as_ref().is_some_and(|v| !v.pre.is_empty());
        let released = format::parse_ymd(build.date)
            .map(|(y, m, d)| format::date(y, m, d, tx))
            .unwrap_or_else(|| build.date.to_owned());
        let mut rows = vec![
            (tx.get("version"), myc_core::version_shown()),
            (tx.get("channel"), tx.get(if beta { "channel_beta" } else { "stable" }).to_owned()),
        ];
        if !build.git.is_empty() {
            rows.push((tx.get("build"), build.git.to_owned()));
        }
        rows.push((tx.get("released"), released));
        rows.push((tx.get("platform"), build.platform.clone()));
        rows.push((tx.get("license"), "GPL-3.0".to_owned()));
        rows.into_iter().map(|(k, v)| KeyValue { k: k.into(), v: v.into() }).collect()
    }

    /// One line for the native tray menu: "Active · Frankfurt am Main".
    pub fn tray_status_line(&self) -> String {
        let info = self.status_info();
        let place = match info.match_kind {
            MatchKind::Idle => self.tx().get("no_match").to_owned(),
            _ => format!("{} {}", info.match_city, info.match_ms).trim_end().to_owned(),
        };
        format!("{} · {}", info.pill_label, place)
    }
}

/// Unix seconds as a time in `now`'s time zone.
fn local<Tz: TimeZone>(now: &DateTime<Tz>, unix: u64) -> Option<DateTime<Tz>> {
    now.timezone().timestamp_opt(i64::try_from(unix).ok()?, 0).earliest()
}

/// The UI's number for a region check: 0 yours, 1 not yours, 2 selection off, 3 unknown.
fn check_index(check: Check) -> i32 {
    match check {
        Check::Yours => 0,
        Check::NotYours => 1,
        Check::LockOff => 2,
        Check::Unknown => 3,
    }
}

#[derive(Debug, Clone)]
pub struct BuildInfo {
    pub git: &'static str,
    pub date: &'static str,
    pub platform: String,
}

impl BuildInfo {
    pub fn current() -> BuildInfo {
        BuildInfo { git: env!("MYC_GIT_HASH"), date: env!("MYC_BUILD_DATE"), platform: myc_platform::platform_label() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use myc_core::hosts;
    use myc_core::plan::{LastApply, Plan, WarnReason};
    use myc_platform::engine::{self, EngineError};
    use std::net::Ipv4Addr;

    fn state_with(selected: &[&str], applied: Option<(&[&str], bool)>) -> State {
        let settings = Settings { selected: selected.iter().map(|s| (*s).to_owned()).collect(), ..Settings::default() };
        let mut s = State::new(settings, Some(Lang::En), Appearance::default());
        if let Some((codes, strict)) = applied {
            let codes: Vec<String> = codes.iter().map(|c| (*c).to_owned()).collect();
            let catalog = Catalog::get();
            let plan = Plan::new(&codes, strict, catalog).expect("plan");
            let block = plan.hosts_block(catalog);
            let text = hosts::write_block("", Some(&block), &catalog.managed_hosts(), "\n");
            s.observed = Some(Observed {
                hosts: hosts::read_block(&text),
                firewall: if strict {
                    Firewall::Present { fingerprint: Some(plan.fingerprint()) }
                } else {
                    Firewall::Absent
                },
            });
            s.settings.last_apply = Some(LastApply { strict, game_found: true });
            s.settings.strict = strict;
        }
        s
    }

    #[test]
    fn news_posts_link_to_steam_and_hide_while_off() {
        let mut s = state_with(&[], None);
        let item = |id: &str| NewsItem {
            article: Article {
                id: id.into(),
                title: format!("About {id}"),
                published: 1_796_137_200,
                url: format!("https://steamcommunity.com/ogg/381210/announcements/detail/{id}"),
                image: format!("https://clan.akamai.steamstatic.com/images/1/{id}.png"),
            },
            picture: slint::Image::default(),
        };
        s.news = vec![item("101"), item("102")];
        let posts = s.news_posts();
        assert_eq!(posts.len(), 2);
        assert_eq!(posts[0].title, "About 101");
        assert_eq!(posts[1].url, "https://steamcommunity.com/ogg/381210/announcements/detail/102");
        assert_eq!(posts[1].place, "2 of 2");
        s.settings.language = Some(Lang::De);
        assert_eq!(s.news_posts()[0].place, "1 von 2");
        s.settings.show_news = false;
        assert!(s.news_posts().is_empty());
    }

    #[test]
    fn nothing_applied_is_off() {
        let s = state_with(&["eu-west-2"], None);
        let info = s.status_info();
        assert_eq!(info.kind, StatusKind::Off);
        assert_eq!(info.pill_label, "Disabled");
        assert_eq!(info.regions_text, "Any region");
        assert!(s.can_apply());
        assert!(!s.can_disable());
        assert!(!s.dirty());
    }

    #[test]
    fn applied_selection_is_active_and_clean() {
        let s = state_with(&["eu-west-2", "eu-central-1"], Some((&["eu-west-2", "eu-central-1"], true)));
        let info = s.status_info();
        assert_eq!(info.kind, StatusKind::Ok);
        assert_eq!(info.regions_text, "London and Frankfurt am Main");
        assert!(!s.dirty());
        assert!(!s.can_apply(), "nothing to apply");
        assert!(s.can_disable());
    }

    #[test]
    fn edits_and_strict_changes_are_dirty() {
        let mut s = state_with(&["eu-west-2"], Some((&["eu-west-2", "eu-central-1"], true)));
        assert!(s.dirty());
        assert!(s.can_apply());
        s.settings.selected = vec!["eu-west-2".into(), "eu-central-1".into()];
        assert!(!s.dirty());
        s.settings.strict = false;
        assert!(s.strict_pending());
        assert!(s.dirty());
    }

    #[test]
    fn a_first_apply_the_firewall_refused_can_be_tried_again() {
        let mut s = state_with(&["eu-west-2"], Some((&["eu-west-2"], true)));
        let plan = Plan::new(&s.settings.selected, true, Catalog::get()).expect("plan");
        let rules = s.observed.as_ref().expect("applied").firewall.clone();
        s.observed.as_mut().expect("applied").firewall = Firewall::Absent;
        s.settings.last_apply = engine::last_apply(&plan, &Err(EngineError::Firewall("refused".into())));
        assert_eq!(s.status().health, Health::Partly(WarnReason::FirewallMissing));
        assert!(!s.dirty());
        assert!(s.can_apply());
        assert!(s.can_disable());
        // Enforced mode turned off instead: a change to apply or undo.
        s.settings.strict = false;
        assert!(s.dirty());
        assert!(s.can_apply());
        s.settings.strict = true;
        // The next try goes through.
        s.observed.as_mut().expect("applied").firewall = rules;
        s.settings.last_apply = engine::last_apply(&plan, &Ok(LastApply { strict: true, game_found: true }));
        assert_eq!(s.status().health, Health::Active);
        assert!(!s.can_apply(), "nothing to apply");
    }

    #[test]
    fn rules_that_could_not_be_removed_can_be_tried_again() {
        let mut s = state_with(&["eu-west-2"], Some((&["eu-west-2"], true)));
        s.settings.strict = false;
        let plan = Plan::new(&s.settings.selected, false, Catalog::get()).expect("plan");
        let refused = Err(EngineError::Firewall("refused".into()));
        assert_eq!(engine::last_apply(&plan, &refused), None, "the rules are still those of the apply before");
        assert!(s.dirty());
        assert!(s.can_apply());
    }

    #[test]
    fn a_failure_before_the_hosts_file_changed_is_not_an_apply() {
        let plan = Plan::new(&["eu-west-2".to_owned()], true, Catalog::get()).expect("plan");
        for e in [EngineError::Cancelled, EngineError::Hosts("busy".into()), EngineError::Ranges("down".into())] {
            assert_eq!(engine::last_apply(&plan, &Err(e)), None);
        }
    }

    #[test]
    fn texts_name_the_page_with_the_game_folder_as_the_design_does() {
        let mut s = state_with(&["eu-west-2"], Some((&["eu-west-2"], true)));
        s.observed.as_mut().expect("applied").firewall = Firewall::Absent;
        s.settings.last_apply = Some(LastApply { strict: true, game_found: false });
        s.game_note = Some(Msg::new("need_folder", 2));
        assert_eq!(s.status().health, Health::Partly(WarnReason::NoGame));
        for (design, page, other) in
            [(DesignMode::Winui, "Settings", "Preferences"), (DesignMode::Adwaita, "Preferences", "Settings")]
        {
            s.settings.design = design;
            for text in [s.status_info().detail, s.game_note().text] {
                assert!(text.contains(page) && !text.contains(other), "{text}");
            }
        }
    }

    #[test]
    fn a_server_without_a_region_never_shows_its_address() {
        let global = CurrentMatch {
            server: SocketAddrV4::new(Ipv4Addr::new(54, 115, 203, 219), 7786),
            region: None,
            started: 0,
        };
        // Locked to one region: the game can't be anywhere else.
        let mut s = state_with(&["eu-central-1"], Some((&["eu-central-1"], true)));
        s.current = Some(global.clone());
        assert_eq!(s.match_region().as_deref(), Some("eu-central-1"));
        assert_eq!(s.status_info().match_city, "Frankfurt am Main");
        // Two regions allowed: unknown, and no ping to show.
        let mut s = state_with(&["eu-west-2", "eu-central-1"], Some((&["eu-west-2", "eu-central-1"], true)));
        s.current = Some(global);
        let info = s.status_info();
        assert_eq!(info.match_city, "Unknown region");
        assert_eq!(info.match_ms, "");
        assert!(!s.tray_status_line().contains("54.115"));
    }

    #[test]
    fn a_match_outside_the_selection_is_flagged() {
        let mut s = state_with(&["eu-central-1"], Some((&["eu-central-1"], true)));
        s.current = Some(CurrentMatch {
            server: SocketAddrV4::new(Ipv4Addr::new(3, 80, 0, 1), 7777),
            region: Some("us-east-1".into()),
            started: 0,
        });
        s.latency.insert("us-east-1".into(), 97);
        let info = s.status_info();
        assert_eq!(info.match_kind, MatchKind::Foreign);
        assert_eq!(info.match_ms, "97 ms");
        assert_eq!(info.mismatch_text, "N. Virginia isn’t one of your regions.");
    }

    #[test]
    fn rows_show_latency_status_and_queue() {
        let mut s = state_with(&["eu-central-1"], Some((&["eu-central-1"], true)));
        s.latency.insert("eu-central-1".into(), 31);
        s.online = Some([("eu-west-2".to_owned(), false)].into_iter().collect());
        s.current = Some(CurrentMatch {
            server: SocketAddrV4::new(Ipv4Addr::new(3, 120, 0, 1), 7777),
            region: Some("eu-central-1".into()),
            started: 0,
        });
        s.queue = Some(("eu-central-1".into(), Queue { killer_secs: 624, survivor_secs: 12 }));
        let groups = s.groups();
        let europe = &groups[0];
        assert_eq!(europe.0, "Europe");
        assert_eq!(europe.1, "1 of 3 selected");
        let fra = europe.2.iter().find(|r| r.code == "eu-central-1").expect("frankfurt");
        assert_eq!(fra.latency, "31 ms");
        assert_eq!(fra.status, "Connected");
        assert_eq!(fra.queue, "Killer 10 min · Survivor 12 s");
        let lon = europe.2.iter().find(|r| r.code == "eu-west-2").expect("london");
        assert_eq!(lon.status, "Offline");
        assert_eq!(lon.lat_level, 4);
    }

    #[test]
    fn language_follows_the_setting() {
        let mut s = state_with(&[], None);
        assert_eq!(s.lang_hint(), "Uses your system language: English (US).");
        s.settings.language = Some(Lang::De);
        assert_eq!(s.lang_hint(), "");
        assert_eq!(s.status_info().pill_label, Texts::of(Lang::De).get("pill_off"));
    }

    #[test]
    fn alternative_letterforms_follow_the_language_until_they_are_switched() {
        let mut s = state_with(&[], None);
        for (lang, usual) in [(Lang::Ru, false), (Lang::Bg, true), (Lang::Uk, false)] {
            s.set_language(Some(lang));
            assert_eq!(s.alt_letterforms(), usual, "{}", lang.code());
            // Switched by hand, they stay so until another language is picked.
            s.settings.other_letterforms = true;
            s.set_language(Some(lang));
            assert_eq!(s.alt_letterforms(), !usual, "{}", lang.code());
        }
        s.set_language(Some(Lang::En));
        assert!(!s.alt_letterforms());
        // Automatic, in a system set to Bulgarian.
        s.sys_lang = Some(Lang::Bg);
        s.set_language(None);
        assert!(s.alt_letterforms());
    }

    fn with_update(phase: UpdatePhase) -> State {
        let mut s = state_with(&["eu-west-2"], None);
        s.update = Some(Release {
            version: Version::new(3, 1, 0),
            tag: "v3.1.0".into(),
            page_url: String::new(),
            prerelease: false,
            assets: Vec::new(),
        });
        s.update_phase = phase;
        if phase == UpdatePhase::Ready {
            s.staged = Some(Staged::preview(Version::new(3, 1, 0)));
        }
        s
    }

    #[test]
    fn the_banner_shows_until_closed_for_that_version() {
        let mut s = with_update(UpdatePhase::Ready);
        let info = s.update_info();
        assert_eq!((info.state, info.banner), (2, true));
        assert!(info.title.contains("3.1") && !info.title.contains("3.1.0"), "{}", info.title);
        assert_eq!(s.tray_update_label(), "Restart to update");
        s.banner_closed = Some(Version::new(3, 1, 0));
        assert!(!s.update_info().banner);
        assert_eq!(s.update_info().ready_label, "3.1 ready");
        s.banner_closed = Some(Version::new(3, 0, 9));
        assert!(s.update_info().banner);
    }

    #[test]
    fn update_states_say_what_happens() {
        let s = with_update(UpdatePhase::Downloading(0.424));
        assert_eq!(s.update_info().title, "Downloading version 3.1 · 42%");
        assert!(!s.update_info().banner);
        assert_eq!(s.tray_update_label(), "");

        let s = with_update(UpdatePhase::Failed(Failure::Network));
        let info = s.update_info();
        assert_eq!(info.state, 4);
        assert_eq!(info.title, "Version 3.1 couldn’t be downloaded.");
        assert!(info.detail.starts_with("GitHub didn’t respond."));

        let s = with_update(UpdatePhase::Manual);
        assert_eq!(s.update_info().state, 5);
        assert_eq!(s.tray_update_label(), "Update to 3.1");
        assert_eq!(with_update(UpdatePhase::Idle).update_info().state, 0);
    }

    #[test]
    fn region_checks() {
        let s = state_with(&["eu-central-1"], Some((&["eu-central-1"], true)));
        assert_eq!(s.check(Some("eu-central-1")), Check::Yours);
        assert_eq!(s.check(Some("us-east-1")), Check::NotYours);
        assert_eq!(s.check(None), Check::Unknown);
        let off = state_with(&["eu-central-1"], None);
        assert_eq!(off.check(Some("us-east-1")), Check::LockOff);
        assert_eq!(off.check(None), Check::LockOff);
    }

    #[test]
    fn matches_view_groups_history_by_day() {
        use chrono::Utc;
        use slint::Model;
        let now = Utc.with_ymd_and_hms(2026, 12, 18, 20, 30, 0).single().expect("time");
        let at = |d, h, m| Utc.with_ymd_and_hms(2026, 12, d, h, m, 0).single().expect("time").timestamp() as u64;
        let mut s = state_with(&["eu-central-1"], Some((&["eu-central-1"], true)));
        let rec = |start, region: Option<&str>, check| Record {
            start,
            secs: 1020,
            server: Ipv4Addr::new(54, 115, 203, 219),
            region: region.map(str::to_owned),
            ping: region.map(|_| 31),
            check,
        };
        s.history.add(rec(at(18, 19, 51), Some("eu-central-1"), Check::Yours));
        s.history.add(rec(at(18, 18, 58), Some("eu-central-1"), Check::Yours));
        s.history.add(rec(at(17, 23, 40), Some("us-east-1"), Check::NotYours));
        s.history.add(rec(at(16, 21, 15), None, Check::Unknown));
        s.history.add(rec(at(16, 20, 47), Some("eu-west-1"), Check::LockOff));

        let days = s.match_days(&now);
        let titles: Vec<String> = days.iter().map(|d| d.title.to_string()).collect();
        assert_eq!(titles, ["Today", "Yesterday", "Wed, Dec 16"]);
        let rows = |i: usize| days[i].rows.iter().collect::<Vec<MatchRow>>();
        assert_eq!(rows(0).len(), 2);
        assert_eq!(rows(0)[0].time, "7:51 PM");
        assert_eq!(rows(0)[0].city, "Frankfurt am Main");
        assert_eq!(rows(0)[0].latency, "31 ms");
        assert_eq!(rows(0)[0].duration, "17 min");
        assert_eq!(rows(1)[0].note, "Not one of your regions");
        assert_eq!(rows(1)[0].check, 1);
        let unknown = &rows(2)[0];
        assert_eq!(
            (unknown.city.as_str(), unknown.code.as_str(), unknown.latency.as_str()),
            ("Unknown region", "54.115.203.219", "–")
        );
        assert_eq!(rows(2)[1].note, "Region selection was off");
        assert_eq!(s.match_summary(), "2 of the last 3 in your regions");

        s.history = History::default();
        assert!(s.match_days(&now).is_empty());
        assert_eq!(s.match_summary(), "");
    }

    #[test]
    fn the_current_match_card() {
        use chrono::Utc;
        let now = Utc.with_ymd_and_hms(2026, 12, 18, 20, 26, 0).single().expect("time");
        let mut s = state_with(&["eu-central-1"], Some((&["eu-central-1"], true)));
        assert!(!s.match_now(&now).active);
        s.current = Some(CurrentMatch {
            server: SocketAddrV4::new(Ipv4Addr::new(3, 120, 0, 1), 7777),
            region: Some("eu-central-1".into()),
            started: (now.timestamp() - 12 * 60) as u64,
        });
        s.latency.insert("eu-central-1".into(), 31);
        let m = s.match_now(&now);
        assert!(m.active);
        assert_eq!((m.city.as_str(), m.code.as_str()), ("Frankfurt am Main", "eu-central-1"));
        assert_eq!((m.check, m.check_text.as_str()), (0, "In your regions"));
        assert_eq!(m.started, "Started 8:14 PM");
        assert_eq!((m.latency.as_str(), m.lat_level), ("31 ms", 0));
        assert_eq!(m.duration, "12 min");
    }
}
