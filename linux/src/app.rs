// The application: wires the pages to the backends and keeps the UI in sync.
//
// Everything here runs on the GTK main thread. Network and file work runs on a small tokio
// runtime; results come back through futures awaited on the GLib main loop, and the sniffer, game
// watcher and tray report through channels read the same way. Nothing polls on a timer except
// the status poll (the user's interval) and the adaptive latency pass (paused while hidden).
use crate::aws_ranges::{AwsIpService, IpRegionInfo};
use crate::dns::{self, DnsCache};
use crate::firewall;
use crate::game_installs;
use crate::game_watch::GameWatcher;
use crate::hosts::{self, HostsFile};
use crate::latency::{self, Cadence};
use crate::lookup::{Decision, LookupCache};
use crate::model::{self, Model, Origin};
use crate::region::{self, ApplyMode, BlockMode};
use crate::settings::{SortMode, UserSettings};
use crate::sniff::{Sniffer, SnifferEvent};
use crate::status::StatusClient;
use crate::system;
use crate::tray::{Tray, TrayIcons, TrayMsg};
use crate::ui::dialogs::{self, Choice, UpdateChoice, DISCORD_URL, NO_IDENTITY};
use crate::ui::misc::MiscPage;
use crate::ui::options::OptionsPage;
use crate::ui::servers::{self, set_class, set_text, swap_class, ServersPage};
use crate::ui::style;
use crate::ui::window::{set_dot, Dot, Page, Shell};
use crate::update;
use gtk4 as gtk;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::net::Ipv4Addr;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

const IDLE_AFTER: Duration = Duration::from_secs(5);
const MANUAL_REFRESH_COOLDOWN: Duration = Duration::from_secs(5);
const LAST_SEEN_REFRESH_INTERVAL: Duration = Duration::from_secs(300);

pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(4)
            .thread_name("myc-worker")
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

pub fn version() -> String {
    #[derive(serde::Deserialize)]
    struct VersInf {
        version: String,
    }
    serde_yaml::from_str::<VersInf>(include_str!("../../VERSINF.yml"))
        .map(|v| v.version)
        .unwrap_or_else(|_| format!("v{}", env!("CARGO_PKG_VERSION")))
}

enum Event {
    Sniffer(SnifferEvent),
    Game(bool),
}

#[derive(Default)]
struct Connection {
    ip: Option<Ipv4Addr>,
    port: u16,
    /// None while the region is being looked up.
    info: Option<IpRegionInfo>,
    detail: Option<String>,
    last_event: Option<Instant>,
    last_event_unix: Option<i64>,
    /// The chip shows a connection (not the idle text).
    active: bool,
    idle_timer: Option<glib::SourceId>,
}

pub struct App {
    version: String,
    settings: RefCell<UserSettings>,
    developer: RefCell<Option<String>>,
    caps_problem: Option<String>,
    hosts: HostsFile,
    aws: AwsIpService,
    status_client: Arc<StatusClient>,
    dns: Arc<DnsCache>,
    shell: Shell,
    servers: ServersPage,
    options: OptionsPage,
    misc: MiscPage,
    tx: UnboundedSender<Event>,
    applied: RefCell<HashSet<&'static str>>,
    model: RefCell<Model>,
    lookup: RefCell<LookupCache>,
    conn: RefCell<Connection>,
    sniffer: RefCell<Option<Sniffer>>,
    sniffer_error: RefCell<Option<String>>,
    watcher: RefCell<Option<GameWatcher>>,
    game_running: Cell<bool>,
    tray: RefCell<Option<Tray>>,
    tray_available: Cell<bool>,
    status_timer: RefCell<Option<glib::SourceId>>,
    ping_timer: RefCell<Option<glib::SourceId>>,
    last_seen_fetch: Cell<Option<Instant>>,
    cadence: Cell<Cadence>,
    status_busy: Cell<bool>,
    ping_busy: Cell<bool>,
    apply_busy: Cell<bool>,
    manual_busy: Cell<bool>,
    blocked_hosts: RefCell<HashSet<String>>,
    preferred_prev: RefCell<Option<(&'static str, Option<bool>)>>,
    loading: Cell<bool>,
}

fn codes() -> Vec<&'static str> {
    region::selectable().map(|r| r.code).collect()
}

/// "9:41ᴘᴍ", like the Windows chip tooltip.
fn small_caps_time(unix: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(unix, 0)
        .single()
        .map(|t| t.format("%-I:%M%p").to_string().replace("AM", "ᴀᴍ").replace("PM", "ᴘᴍ"))
        .unwrap_or_default()
}

/// Start the app, or bring the running window forward (GApplication makes this single-instance).
pub fn activate(gtk_app: &gtk::Application, autostart: bool, caps_problem: Option<String>) {
    if let Some(w) = gtk_app.windows().first() {
        w.present();
        return;
    }
    style::install();
    let version = version();
    let mut settings = UserSettings::load();
    if settings.last_launched_version != version {
        settings.last_launched_version = version.clone();
        settings.auto_update_check_paused_until = None;
        let _ = settings.save();
    }
    style::apply_theme(settings.theme);

    let servers = ServersPage::build();
    let options = OptionsPage::build();
    let misc = MiscPage::build();
    let shell = Shell::build(
        gtk_app,
        &version,
        vec![
            Page { name: "servers", title: "Servers", icon: "network-server-symbolic", widget: servers.root.clone().upcast() },
            Page { name: "misc", title: "Misc", icon: "applications-utilities-symbolic", widget: misc.root.clone().upcast() },
            Page { name: "options", title: "Options", icon: "emblem-system-symbolic", widget: options.root.clone().upcast() },
        ],
    );
    let (tx, rx) = unbounded_channel();
    let start_hidden = autostart && settings.minimize_to_tray;
    let app = Rc::new(App {
        version,
        settings: RefCell::new(settings),
        developer: RefCell::new(None),
        caps_problem,
        hosts: HostsFile::system(),
        aws: AwsIpService::new(AwsIpService::default_cache_dir()),
        status_client: Arc::new(StatusClient::new()),
        dns: Arc::new(DnsCache::default()),
        shell,
        servers,
        options,
        misc,
        tx,
        applied: RefCell::new(HashSet::new()),
        model: RefCell::new(Model::default()),
        lookup: RefCell::new(LookupCache::default()),
        conn: RefCell::new(Connection::default()),
        sniffer: RefCell::new(None),
        sniffer_error: RefCell::new(None),
        watcher: RefCell::new(None),
        game_running: Cell::new(false),
        tray: RefCell::new(None),
        tray_available: Cell::new(false),
        status_timer: RefCell::new(None),
        ping_timer: RefCell::new(None),
        last_seen_fetch: Cell::new(None),
        cadence: Cell::new(Cadence::default()),
        status_busy: Cell::new(false),
        ping_busy: Cell::new(false),
        apply_busy: Cell::new(false),
        manual_busy: Cell::new(false),
        blocked_hosts: RefCell::new(HashSet::new()),
        preferred_prev: RefCell::new(None),
        loading: Cell::new(true),
    });
    app.load_state();
    app.connect_signals();
    app.listen(rx);
    app.start_tray();
    app.apply_sniffer_mode();
    app.start_background();
    app.loading.set(false);

    if start_hidden {
        // Straight to the tray, unless no tray shows up (then there'd be no way back).
        let a = app.clone();
        glib::timeout_add_local_once(Duration::from_secs(3), move || {
            if !a.tray_available.get() {
                a.show_window();
            }
        });
    } else {
        app.show_window();
    }
}

impl App {
    fn window(&self) -> gtk::Window {
        self.shell.window.clone().upcast()
    }

    fn save_settings(&self) {
        if let Err(e) = self.settings.borrow().save() {
            eprintln!("Saving settings failed: {e:#}");
        }
    }

    fn show_window(&self) {
        self.shell.window.present();
    }

    fn quit(&self) {
        self.sniffer.borrow_mut().take();
        self.watcher.borrow_mut().take();
        if let Some(t) = self.tray.borrow_mut().take() {
            t.shutdown();
        }
        if let Some(a) = self.shell.window.application() {
            a.quit();
        }
    }

    // ── State ──────────────────────────────────────────────────────

    fn load_state(self: &Rc<Self>) {
        let s = self.settings.borrow().clone();
        for r in &self.servers.rows {
            r.check.set_active(s.selected_regions.iter().any(|n| n == r.region.name));
        }
        let mut applied = HashSet::new();
        if self.hosts.is_section_active() {
            // The selection last applied; older configs only had the ticked selection.
            let source = if s.applied_regions.is_empty() { &s.selected_regions } else { &s.applied_regions };
            for name in source {
                if let Some(r) = region::by_name(name).filter(|r| r.is_selectable()) {
                    applied.insert(r.name);
                }
            }
            if applied.is_empty() {
                // A section written by hand or by an older version: read it.
                let blocked = self.hosts.blocked_hostnames();
                let idx = if s.block_mode == BlockMode::OnlyPing { 1 } else { 0 };
                for r in region::selectable() {
                    if !blocked.contains(&r.hosts[idx].to_ascii_lowercase()) {
                        applied.insert(r.name);
                    }
                }
            }
        }
        *self.applied.borrow_mut() = applied;
        self.options.load(&s);
        self.update_game_status();
        self.servers.sort.set_selected(servers::sort_index(s.sort_mode));
        self.refresh_blocked_hosts();
        self.update_sort_keys();
        self.update_rules_ui();
        self.set_idle_chip();
    }

    fn persist_selection(&self) {
        let names: Vec<String> = self.servers.checked_names().iter().map(|s| s.to_string()).collect();
        self.settings.borrow_mut().selected_regions = names;
        self.save_settings();
    }

    fn set_applied(&self, names: &[&'static str]) {
        *self.applied.borrow_mut() = names.iter().copied().collect();
        self.settings.borrow_mut().applied_regions = names.iter().map(|s| s.to_string()).collect();
        self.save_settings();
        self.refresh_blocked_hosts();
        self.update_rules_ui();
        self.refresh_latency_ui();
    }

    fn refresh_blocked_hosts(&self) {
        *self.blocked_hosts.borrow_mut() = self.hosts.blocked_hostnames();
    }

    fn is_blocked(&self, r: &region::Region) -> bool {
        let blocked = self.blocked_hosts.borrow();
        r.hosts.iter().any(|h| blocked.contains(&h.to_ascii_lowercase()))
    }

    fn firewall_active(&self) -> bool {
        let s = self.settings.borrow();
        s.firewall_lock_boot_id.is_some() && s.firewall_lock_boot_id == firewall::boot_id()
    }

    // ── Signals ────────────────────────────────────────────────────

    fn connect_signals(self: &Rc<Self>) {
        let win = self.window();
        dialogs::attach_support_menu(&self.shell.kofi, system::open_url);

        let a = self.clone();
        self.shell.github.connect_clicked(move |_| {
            let dev = a.developer.borrow().clone();
            match dev {
                None => dialogs::warning(&a.window(), "Repository", &format!("Unable to open repository.\n\n{NO_IDENTITY}")),
                Some(dev) => dialogs::confirm(
                    &a.window(),
                    "Repository",
                    "Pressing \"OK\" will open the project's public repository.\n\nPlease star the repository if you are able to do so as it increases awareness of the project! <3",
                    "OK",
                    move || system::open_url(&update::repo_url(&dev)),
                ),
            }
        });
        let a = self.clone();
        self.shell.about.connect_clicked(move |_| {
            dialogs::about(&a.window(), &a.version, a.developer.borrow().as_deref());
        });
        let a = self.clone();
        self.shell.update.connect_clicked(move |_| {
            if let Some(dev) = a.developer.borrow().as_deref() {
                system::open_url(&update::releases_url(dev));
            }
        });
        let a = self.clone();
        self.shell.chip.connect_query_tooltip(move |_, _, _, _, tip| {
            tip.set_text(Some(&a.connection_tooltip()));
            true
        });

        // Servers page
        for (i, row) in self.servers.rows.iter().enumerate() {
            let a = self.clone();
            row.check.connect_toggled(move |_| {
                if a.loading.get() {
                    return;
                }
                a.persist_selection();
                a.update_rules_ui();
                a.update_tray();
            });
            let a = self.clone();
            row.status.set_has_tooltip(true);
            row.status.connect_query_tooltip(move |_, _, _, _, tip| {
                let code = a.servers.rows[i].region.code;
                tip.set_text(Some(&a.model.borrow().status_detail(code, Instant::now(), model::now_unix())));
                true
            });
        }
        let a = self.clone();
        self.servers.freshness.connect_query_tooltip(move |_, _, _, _, tip| {
            let f = a.freshness();
            tip.set_text(Some(&f.tooltip));
            true
        });
        let a = self.clone();
        self.servers.refresh.connect_clicked(move |_| a.manual_refresh());
        let a = self.clone();
        self.servers.sort.connect_selected_notify(move |d| {
            if a.loading.get() {
                return;
            }
            a.settings.borrow_mut().sort_mode = servers::sort_mode(d.selected());
            a.save_settings();
            a.update_sort_keys();
        });
        let a = self.clone();
        self.servers.apply.connect_clicked(move |_| a.on_apply());
        let a = self.clone();
        self.servers.revert.connect_clicked(move |_| a.on_revert());

        // Options page
        let a = self.clone();
        self.options.game_path.connect_changed(move |_| a.update_game_status());
        let a = self.clone();
        self.options.browse.connect_clicked(move |_| {
            let a2 = a.clone();
            dialogs::pick_folder(&a.window(), "Select the game install folder", move |path| {
                let text = path.display().to_string();
                if game_installs::is_usable_game_path(&text) {
                    a2.options.game_path.set_text(&text);
                } else {
                    dialogs::warning(
                        &a2.window(),
                        "Invalid game folder",
                        "That folder doesn't look like a Dead by Daylight install.\n\nPick the folder that contains the \
                         DeadByDaylight and EasyAntiCheat folders (Steam: \"Dead by Daylight\", Epic: \"DeadByDaylight\").",
                    );
                }
            });
        });
        let a = self.clone();
        self.options.defaults.connect_clicked(move |_| a.options.load(&UserSettings::default()));
        let a = self.clone();
        self.options.apply.connect_clicked(move |_| a.on_options_apply());

        // Misc page
        let a = self.clone();
        self.misc.splash.connect_clicked(move |_| a.on_custom_splash());
        let a = self.clone();
        self.misc.trailer.connect_clicked(move |_| a.on_skip_trailer());
        self.misc.open_hosts.connect_clicked(|_| system::open_url("file:///etc"));
        let a = self.clone();
        self.misc.reset_hosts.connect_clicked(move |_| a.on_reset_hosts());
        let a = self.clone();
        self.misc.updates.connect_clicked(move |_| a.check_updates(false));
        self.misc.discord.connect_clicked(|_| system::open_url(DISCORD_URL));

        // Window
        let a = self.clone();
        self.shell.window.connect_close_request(move |w| {
            if a.settings.borrow().minimize_to_tray && a.tray_available.get() {
                w.set_visible(false);
                return glib::Propagation::Stop;
            }
            a.quit();
            glib::Propagation::Proceed
        });
        let a = self.clone();
        self.shell.window.connect_visible_notify(move |w| a.on_visibility(w.is_visible()));
        let _ = win;
    }

    fn listen(self: &Rc<Self>, mut rx: UnboundedReceiver<Event>) {
        let a = self.clone();
        glib::spawn_future_local(async move {
            while let Some(ev) = rx.recv().await {
                match ev {
                    Event::Sniffer(SnifferEvent::Seen(s)) => a.on_sighting(s.server, s.port),
                    Event::Sniffer(SnifferEvent::Failed(e)) => a.on_sniffer_failed(e),
                    Event::Game(running) => a.on_game(running),
                }
            }
        });
    }

    fn start_tray(self: &Rc<Self>) {
        let (tray, mut rx) = Tray::start(TrayIcons::build());
        *self.tray.borrow_mut() = Some(tray);
        let a = self.clone();
        glib::spawn_future_local(async move {
            while let Some(msg) = rx.recv().await {
                match msg {
                    TrayMsg::Show => a.show_window(),
                    TrayMsg::Exit => a.quit(),
                    TrayMsg::Available(on) => {
                        a.tray_available.set(on);
                        if on {
                            a.update_tray();
                        } else if !a.shell.window.is_visible() {
                            a.show_window();
                        }
                    }
                }
            }
        });
        self.update_tray();
    }

    fn start_background(self: &Rc<Self>) {
        // AWS ranges: the disk cache at once, a conditional refresh when it is over a day old.
        let aws = self.aws.clone();
        runtime().spawn(async move {
            aws.ensure_loaded().await;
            aws.revalidate_if_stale().await;
        });
        self.poll_status(false);
        self.schedule_status_timer();
        if self.settings.borrow().auto_start {
            let _ = system::set_auto_start(true); // heals an entry pointing at an old location
        }
        let a = self.clone();
        glib::spawn_future_local(async move {
            let dev = runtime().spawn(update::fetch_developer()).await.ok().flatten();
            *a.developer.borrow_mut() = dev;
            a.check_updates(true);
        });
    }

    // ── Visibility ─────────────────────────────────────────────────

    fn on_visibility(self: &Rc<Self>, visible: bool) {
        if !visible {
            if let Some(id) = self.ping_timer.borrow_mut().take() {
                id.remove();
            }
            return;
        }
        let now = model::now_unix();
        let (last_ping, last_checked) = {
            let m = self.model.borrow();
            (m.last_ping, m.last_checked)
        };
        if last_ping.map(|t| now - t >= self.cadence.get().seconds() as i64).unwrap_or(true) {
            self.ping_pass();
        } else {
            self.schedule_ping(self.cadence.get().seconds() as u64);
        }
        // Queue times aren't fetched while hidden: catch up when shown.
        let poll = self.settings.borrow().poll_interval() as i64;
        if last_checked.map(|t| now - t >= poll).unwrap_or(true) {
            self.poll_status(false);
        }
    }

    // ── Server status ──────────────────────────────────────────────

    fn schedule_status_timer(self: &Rc<Self>) {
        if let Some(id) = self.status_timer.borrow_mut().take() {
            id.remove();
        }
        let secs = self.settings.borrow().poll_interval() as u32;
        let a = self.clone();
        let id = glib::timeout_add_seconds_local(secs, move || {
            a.poll_status(false);
            glib::ControlFlow::Continue
        });
        *self.status_timer.borrow_mut() = Some(id);
    }

    fn poll_status(self: &Rc<Self>, manual: bool) {
        if self.status_busy.get() {
            return;
        }
        self.status_busy.set(true);
        let want_queues = self.shell.window.is_visible() || !self.model.borrow().status_loaded;
        let want_last_seen = manual
            || self
                .last_seen_fetch
                .get()
                .map(|t| t.elapsed() >= LAST_SEEN_REFRESH_INTERVAL)
                .unwrap_or(true);
        if manual {
            self.update_freshness();
        }
        let client = self.status_client.clone();
        let a = self.clone();
        glib::spawn_future_local(async move {
            let result = runtime()
                .spawn(async move { client.poll(want_queues, want_last_seen, &codes()).await })
                .await
                .unwrap_or_default();
            if result.last_seen.is_some() {
                a.last_seen_fetch.set(Some(Instant::now()));
            }
            let status_changed = a.model.borrow_mut().apply_poll(result, want_queues, model::now_unix());
            if status_changed {
                let mut c = a.cadence.get();
                c.reset();
                a.cadence.set(c);
            }
            a.status_busy.set(false);
            a.refresh_status_ui();
        });
    }

    fn manual_refresh(self: &Rc<Self>) {
        if self.manual_busy.get() {
            return;
        }
        self.manual_busy.set(true);
        self.servers.refresh.set_sensitive(false);
        self.poll_status(true);
        let mut c = self.cadence.get();
        c.reset();
        self.cadence.set(c);
        self.ping_pass();
        let a = self.clone();
        glib::timeout_add_local_once(MANUAL_REFRESH_COOLDOWN, move || {
            a.manual_busy.set(false);
            a.servers.refresh.set_sensitive(true);
            a.update_freshness();
        });
    }

    fn freshness(&self) -> model::Freshness {
        let now = Instant::now();
        let m = self.model.borrow();
        let any_online = m.any_online(&codes(), now);
        let updating = self.status_busy.get() && (self.manual_busy.get() || !m.status_loaded);
        m.freshness(updating, any_online, self.settings.borrow().poll_interval(), model::now_unix())
    }

    fn update_freshness(&self) {
        let f = self.freshness();
        set_text(&self.servers.freshness, &f.text);
        set_class(&self.servers.freshness, "warning", f.warning);
    }

    /// Status pills, queue cells, sort order, freshness, tray. Cheap: 15 rows, only on new data.
    fn refresh_status_ui(&self) {
        let now = Instant::now();
        {
            let m = self.model.borrow();
            for r in &self.servers.rows {
                let online = m.online(r.region.code, now);
                let (text, class) = match online {
                    Some(true) => ("Online", "online"),
                    Some(false) => ("Offline", "offline"),
                    None => ("Unknown", "unknown"),
                };
                set_text(&r.status, text);
                swap_class(&r.status, &["online", "offline", "unknown"], class);
                set_class(&r.row, "offline", online == Some(false));
                let q = m.queue(r.region.code, now);
                set_text(&r.killer, &model::queue_text(q.and_then(|q| q.killer)));
                set_text(&r.survivor, &model::queue_text(q.and_then(|q| q.survivor)));
                let summary = q.map(|q| q.summary());
                r.killer.set_tooltip_text(summary.as_deref());
                r.survivor.set_tooltip_text(summary.as_deref());
            }
        }
        self.update_sort_keys();
        self.update_freshness();
        self.update_tray();
    }

    fn refresh_latency_ui(&self) {
        let m = self.model.borrow();
        for r in &self.servers.rows {
            let Some(ms) = m.latency.get(r.region.code).copied() else { continue };
            set_text(&r.latency, &ms.map(|v| format!("{v} ms")).unwrap_or_else(|| "disconnected".into()));
            swap_class(&r.latency, &["lat-good", "lat-ok", "lat-bad", "lat-awful", "lat-none"], model::latency_class(ms));
            let blocked = self.is_blocked(r.region);
            set_class(&r.latency, "blocked", blocked);
            r.latency.set_tooltip_text(blocked.then_some("Blocked by your current rules; this is its real latency."));
        }
    }

    fn update_sort_keys(&self) {
        let mode = self.settings.borrow().sort_mode;
        let now = Instant::now();
        let m = self.model.borrow();
        let keys: Vec<u64> = self
            .servers
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let v = match mode {
                    SortMode::Default => Some(i as u32),
                    SortMode::Killer => m.queue(r.region.code, now).and_then(|q| q.killer),
                    SortMode::Survivor => m.queue(r.region.code, now).and_then(|q| q.survivor),
                    SortMode::Ping => m.latency.get(r.region.code).copied().flatten(),
                };
                v.map(u64::from).unwrap_or(u64::MAX)
            })
            .collect();
        let changed = *self.servers.sort_keys.borrow() != keys;
        if changed {
            *self.servers.sort_keys.borrow_mut() = keys;
            self.servers.list.invalidate_sort();
            self.servers.list.invalidate_headers();
        }
    }

    // ── Latency ────────────────────────────────────────────────────

    fn schedule_ping(self: &Rc<Self>, secs: u64) {
        if let Some(id) = self.ping_timer.borrow_mut().take() {
            id.remove();
        }
        let a = self.clone();
        let id = glib::timeout_add_seconds_local_once(secs as u32, move || {
            a.ping_timer.borrow_mut().take();
            a.ping_pass();
        });
        *self.ping_timer.borrow_mut() = Some(id);
    }

    fn ping_pass(self: &Rc<Self>) {
        if self.ping_busy.get() || !self.shell.window.is_visible() {
            return;
        }
        if let Some(id) = self.ping_timer.borrow_mut().take() {
            id.remove();
        }
        self.ping_busy.set(true);
        let dns = self.dns.clone();
        let a = self.clone();
        glib::spawn_future_local(async move {
            let regions: Vec<&'static region::Region> = region::selectable().collect();
            let results = runtime().spawn(latency::measure_all(regions, dns)).await.unwrap_or_default();
            a.refresh_blocked_hosts();
            let mut stable = true;
            {
                let mut m = a.model.borrow_mut();
                for (r, ms) in results {
                    if ms.is_none() && !a.is_blocked(r) {
                        stable = false;
                    }
                    m.latency.insert(r.code, ms);
                }
                m.last_ping = Some(model::now_unix());
            }
            let mut c = a.cadence.get();
            c.record(stable);
            a.cadence.set(c);
            a.refresh_latency_ui();
            a.update_sort_keys();
            a.ping_busy.set(false);
            if a.shell.window.is_visible() {
                a.schedule_ping(c.seconds() as u64);
            }
        });
    }

    // ── Tray + notification ────────────────────────────────────────

    fn update_tray(&self) {
        let now = Instant::now();
        let preferred = self.servers.rows.iter().find(|r| r.check.is_active()).map(|r| r.region);
        let Some(r) = preferred else {
            if let Some(t) = self.tray.borrow().as_ref() {
                t.update(None, "Make Your Choice — select a region to track".into());
            }
            *self.preferred_prev.borrow_mut() = None;
            return;
        };
        let (online, queue, origin) = {
            let m = self.model.borrow();
            (m.online(r.code, now), m.queue(r.code, now), m.origin(r.code, now))
        };
        let state = match online {
            Some(true) => "ONLINE",
            Some(false) => "OFFLINE",
            None => "status unknown",
        };
        let queue = queue.map(|q| format!("  -  {}", q.summary())).unwrap_or_default();
        let src = match origin {
            Some(Origin::Live) => "  [live]",
            Some(Origin::Data) => "  [dbq]",
            None => "",
        };
        if let Some(t) = self.tray.borrow().as_ref() {
            t.update(online, format!("{}: {state}{queue}{src}", r.short_name()));
        }
        let prev = self.preferred_prev.replace(Some((r.name, online)));
        if self.settings.borrow().notify_server_online
            && prev == Some((r.name, Some(false)))
            && online == Some(true)
        {
            if let Some(app) = self.shell.window.application() {
                let n = gio::Notification::new("Server online");
                n.set_body(Some(&format!("{} is now online.", r.short_name())));
                app.send_notification(Some("myc-server-online"), &n);
            }
        }
    }

    // ── Rules pill ─────────────────────────────────────────────────

    fn update_rules_ui(&self) {
        let checked: HashSet<&'static str> = self.servers.checked_names().into_iter().collect();
        let applied = self.applied.borrow().clone();
        let order = |set: &HashSet<&'static str>, pick: &dyn Fn(&str) -> bool| -> Vec<&'static str> {
            region::selectable().map(|r| r.name).filter(|n| set.contains(n) && pick(n)).collect()
        };
        let pending_allowed = order(&checked, &|n| !applied.contains(n));
        let pending_removed = order(&applied, &|n| !checked.contains(n));
        let enforced = self.settings.borrow().apply_mode == ApplyMode::Enforced;
        let firewall_gone = enforced && !applied.is_empty() && !self.firewall_active();
        let pending = !pending_allowed.is_empty() || !pending_removed.is_empty() || firewall_gone;
        let count = applied.len();
        let (text, dot) = if pending {
            ("Rules: Pending".to_string(), Dot::Orange)
        } else if count > 0 {
            (format!("Rules: Active ({count})"), Dot::Green)
        } else {
            ("Rules: Default".to_string(), Dot::Grey)
        };
        set_text(&self.shell.rules_text, &text);
        set_dot(&self.shell.rules_dot, dot);
        let mut tip = if count > 0 {
            format!("Active rules allow:\n{}", order(&applied, &|_| true).join("\n"))
        } else {
            "No selection is applied. The game is routed normally.".to_string()
        };
        if pending {
            tip.push_str("\n\nPending changes (click Apply to save):");
            if !pending_allowed.is_empty() {
                tip.push_str(&format!("\nAllow: {}", pending_allowed.join(", ")));
            }
            if !pending_removed.is_empty() {
                tip.push_str(&format!("\nStop allowing: {}", pending_removed.join(", ")));
            }
            if firewall_gone {
                tip.push_str("\nThe Enforced firewall rules were cleared by a restart; Apply restores them.");
            }
        }
        self.shell.rules.set_tooltip_text(Some(&tip));
        for r in &self.servers.rows {
            set_class(&r.row, "pending", r.check.is_active() != applied.contains(r.region.name));
        }
        let n = checked.len();
        self.servers.apply.set_label(&if n > 0 { format!("Apply Selection ({n})") } else { "Apply Selection".into() });
    }

    // ── Connection chip ────────────────────────────────────────────

    fn idle_text(&self) -> &'static str {
        if self.sniffer_error.borrow().is_some() {
            "Unavailable"
        } else if self.settings.borrow().sniff_only_while_game_running && !self.game_running.get() {
            "Waiting for Dead by Daylight…"
        } else {
            "Waiting for match…"
        }
    }

    fn set_idle_chip(&self) {
        self.conn.borrow_mut().active = false;
        set_text(&self.shell.chip_value, self.idle_text());
        set_dot(&self.shell.chip_dot, Dot::Grey);
    }

    fn connection_tooltip(&self) -> String {
        let c = self.conn.borrow();
        let mut out = String::new();
        if let Some(e) = self.sniffer_error.borrow().as_ref() {
            out.push_str(&format!("Connection detection is unavailable:\n{e}\n\n"));
        }
        match (c.last_event, c.last_event_unix) {
            (Some(t), Some(unix)) => out.push_str(&format!(
                "Most recent connection: {}s ago, at {}",
                t.elapsed().as_secs(),
                small_caps_time(unix)
            )),
            _ => out.push_str("Most recent connection: —"),
        }
        out.push_str("\n\n");
        if let Some(d) = &c.detail {
            out.push_str(d);
            out.push_str("\n\n");
        }
        out.push_str("This is the region that Dead by Daylight chose\nwhen connecting you to their game.");
        if self.settings.borrow().sniff_only_while_game_running {
            out.push_str("\n\nConnections are only watched while Dead by Daylight\nis running (Options).");
        }
        out
    }

    fn arm_idle_timer(self: &Rc<Self>, after: Duration) {
        if self.conn.borrow().idle_timer.is_some() {
            return;
        }
        let a = self.clone();
        let id = glib::timeout_add_local_once(after, move || {
            let elapsed = {
                let mut c = a.conn.borrow_mut();
                c.idle_timer = None;
                c.last_event.map(|t| t.elapsed())
            };
            match elapsed {
                Some(e) if e < IDLE_AFTER => a.arm_idle_timer(IDLE_AFTER - e),
                _ => a.set_idle_chip(),
            }
        });
        self.conn.borrow_mut().idle_timer = Some(id);
    }

    fn on_sighting(self: &Rc<Self>, ip: Ipv4Addr, port: u16) {
        let now = Instant::now();
        {
            let mut c = self.conn.borrow_mut();
            c.last_event = Some(now);
            c.last_event_unix = Some(model::now_unix());
        }
        self.arm_idle_timer(IDLE_AFTER);
        let generation = self.aws.generation();
        let decision = self.lookup.borrow_mut().decide(ip, generation, now);
        match decision {
            Decision::Use(info) => self.show_connection(ip, port, info),
            Decision::Resolve { show_looking_up, previous } => {
                match previous {
                    // Re-checking an IP already shown: keep its answer on screen meanwhile.
                    Some(prev) => self.show_connection(ip, port, prev),
                    None if show_looking_up => self.show_looking_up(ip, port),
                    None => {}
                }
                self.resolve_ip(ip, port, generation);
            }
            Decision::Wait => {
                let reshow = {
                    let c = self.conn.borrow();
                    (c.ip == Some(ip) && !c.active).then(|| c.info.clone()).flatten()
                };
                if let Some(info) = reshow {
                    self.show_connection(ip, port, info);
                }
            }
        }
    }

    fn resolve_ip(self: &Rc<Self>, ip: Ipv4Addr, port: u16, generation: u64) {
        let aws = self.aws.clone();
        let a = self.clone();
        glib::spawn_future_local(async move {
            match runtime().spawn(async move { aws.resolve(ip).await }).await {
                Ok(info) => {
                    a.lookup.borrow_mut().complete(ip, info.clone(), generation, Instant::now());
                    let current = a.conn.borrow().ip == Some(ip);
                    if current {
                        a.show_connection(ip, port, info);
                    }
                }
                Err(_) => a.lookup.borrow_mut().abandon(ip),
            }
        });
    }

    fn show_looking_up(&self, ip: Ipv4Addr, port: u16) {
        {
            let mut c = self.conn.borrow_mut();
            if c.ip == Some(ip) && c.active {
                return;
            }
            c.ip = Some(ip);
            c.port = port;
            c.info = None;
            c.detail = Some(format!("Server: {ip}:{port}"));
            c.active = true;
        }
        set_text(&self.shell.chip_value, "Looking up server…");
        set_dot(&self.shell.chip_dot, Dot::Grey);
    }

    fn show_connection(&self, ip: Ipv4Addr, port: u16, info: IpRegionInfo) {
        let region = info.region_code.as_deref().and_then(region::by_code);
        // Live ground truth: we're connected to a server in this region, so it is online now.
        if let Some(r) = region.filter(|r| r.is_selectable()) {
            let changed = self.model.borrow_mut().mark_live(r.code, Instant::now(), model::now_unix());
            if changed {
                let mut c = self.cadence.get();
                c.reset();
                self.cadence.set(c);
                self.refresh_status_ui();
            }
        }
        {
            let c = self.conn.borrow();
            if c.active && c.ip == Some(ip) && c.port == port && c.info.as_ref() == Some(&info) {
                return;
            }
        }
        let pretty = info.pretty_region();
        let (text, dot) = match (&pretty, region) {
            // Issue #50: AWS's "GLOBAL" address space is not a location; never show it as one.
            (None, _) if info.is_aws_global => ("Unknown region (AWS global IP)".to_string(), Dot::Orange),
            (None, _) => (format!("Unknown region [{ip}]"), Dot::Orange),
            (Some(name), Some(r)) if r.is_selectable() => {
                (name.clone(), if self.is_blocked(r) { Dot::Red } else { Dot::Green })
            }
            // A region Make Your Choice doesn't manage: it can't tell whether you allowed it.
            (Some(name), _) => (name.clone(), Dot::Orange),
        };
        let mut detail = format!("Server: {ip}:{port}");
        if !info.service.is_empty() {
            if info.is_aws_global {
                detail.push_str(&format!(" (AWS {}, region GLOBAL)", info.service));
            } else {
                detail.push_str(&format!(" (AWS {})", info.service));
            }
        }
        if let Some(ptr) = &info.reverse_dns {
            detail.push_str(&format!("\nReverse DNS: {ptr}"));
        }
        if pretty.is_none() && info.is_aws_global {
            detail.push_str(
                "\n\nAWS lists this address as GLOBAL rather than under a region\n(e.g. a relay or anycast address), \
                 so the server's region\ncan't be read from it.",
            );
        } else if pretty.is_none() && !info.ranges_loaded {
            detail.push_str("\n\nAWS IP ranges couldn't be downloaded yet; retrying.");
        }
        {
            let mut c = self.conn.borrow_mut();
            c.ip = Some(ip);
            c.port = port;
            c.info = Some(info);
            c.detail = Some(detail);
            c.active = true;
        }
        set_text(&self.shell.chip_value, &text);
        set_dot(&self.shell.chip_dot, dot);
    }

    // ── Sniffer + game watcher ─────────────────────────────────────

    fn apply_sniffer_mode(self: &Rc<Self>) {
        let only_game = self.settings.borrow().sniff_only_while_game_running;
        if only_game {
            if self.watcher.borrow().is_none() {
                let tx = self.tx.clone();
                *self.watcher.borrow_mut() = Some(GameWatcher::start(move |running| {
                    let _ = tx.send(Event::Game(running));
                }));
            }
            if self.game_running.get() {
                self.start_sniffer();
            } else {
                self.stop_sniffer();
            }
        } else {
            self.watcher.borrow_mut().take();
            self.game_running.set(false);
            self.start_sniffer();
        }
        if !self.conn.borrow().active {
            self.set_idle_chip();
        }
    }

    fn start_sniffer(&self) {
        if self.sniffer.borrow().is_some() {
            return;
        }
        let tx = self.tx.clone();
        match Sniffer::start(move |e| {
            let _ = tx.send(Event::Sniffer(e));
        }) {
            Ok(s) => {
                *self.sniffer.borrow_mut() = Some(s);
                *self.sniffer_error.borrow_mut() = None;
            }
            Err(e) => {
                let msg = if e.kind() == std::io::ErrorKind::PermissionDenied {
                    format!(
                        "Seeing which server the game connects to needs the CAP_NET_RAW permission.\n{}\nTo grant it by hand:\n{}",
                        self.caps_problem.as_deref().unwrap_or(""),
                        system::manual_caps_hint()
                    )
                } else {
                    e.to_string()
                };
                *self.sniffer_error.borrow_mut() = Some(msg);
            }
        }
    }

    fn stop_sniffer(&self) {
        self.sniffer.borrow_mut().take();
    }

    fn on_sniffer_failed(self: &Rc<Self>, e: String) {
        self.sniffer.borrow_mut().take();
        *self.sniffer_error.borrow_mut() = Some(e);
        self.set_idle_chip();
        // Try again in a while (e.g. after a suspend/resume hiccup).
        let a = self.clone();
        glib::timeout_add_seconds_local_once(30, move || {
            *a.sniffer_error.borrow_mut() = None;
            a.apply_sniffer_mode();
        });
    }

    fn on_game(self: &Rc<Self>, running: bool) {
        self.game_running.set(running);
        if self.settings.borrow().sniff_only_while_game_running {
            if running {
                self.start_sniffer();
            } else {
                self.stop_sniffer();
            }
        }
        if !self.conn.borrow().active {
            self.set_idle_chip();
        }
    }

    // ── Apply / revert ─────────────────────────────────────────────

    fn ensure_can_write(&self) -> bool {
        if system::has_required_caps() {
            return true;
        }
        dialogs::error(
            &self.window(),
            "Permission needed",
            &format!(
                "Make Your Choice can't change /etc/hosts without the cap_dac_override permission.\n{}\n\n\
                 Restart it to be asked again, or grant it by hand:\n\n{}",
                self.caps_problem.as_deref().unwrap_or(""),
                system::manual_caps_hint()
            ),
        );
        false
    }

    fn write_error(&self, e: &std::io::Error) {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            dialogs::warning(&self.window(), "Permission Denied", &format!("Could not write /etc/hosts.\n\n{}", system::manual_caps_hint()));
        } else {
            dialogs::error(&self.window(), "Error", &e.to_string());
        }
    }

    fn begin_apply(&self) -> bool {
        if self.apply_busy.get() {
            return false;
        }
        self.apply_busy.set(true);
        self.servers.apply.set_sensitive(false);
        self.servers.revert.set_sensitive(false);
        true
    }

    fn end_apply(&self) {
        self.apply_busy.set(false);
        self.servers.apply.set_sensitive(true);
        self.servers.revert.set_sensitive(true);
        self.update_rules_ui();
    }

    fn on_apply(self: &Rc<Self>) {
        if self.apply_busy.get() || !self.ensure_can_write() {
            return;
        }
        let conflicts = self.hosts.conflicts();
        if conflicts.is_empty() {
            self.apply_selection(true);
            return;
        }
        let a = self.clone();
        dialogs::conflicts(&self.window(), move |clear| {
            if clear {
                if let Err(e) = a.hosts.clear_conflicts(&conflicts) {
                    a.write_error(&e);
                    return;
                }
            }
            a.apply_selection(true);
        });
    }

    /// Write the ticked selection. `interactive` = show the outcome (false for the silent re-apply
    /// after the method changes in Options).
    fn apply_selection(self: &Rc<Self>, interactive: bool) {
        let checked = self.servers.checked_names();
        self.persist_selection();
        if checked.is_empty() {
            self.clear_all(interactive);
            return;
        }
        if !self.begin_apply() {
            return;
        }
        let (mode, block_mode) = {
            let s = self.settings.borrow();
            (s.apply_mode, s.block_mode)
        };
        let a = self.clone();
        glib::spawn_future_local(async move {
            if mode == ApplyMode::UniversalRedirect {
                a.apply_redirect(&checked, interactive).await;
            } else {
                a.apply_gatekeep(&checked, block_mode, interactive).await;
            }
            a.end_apply();
        });
    }

    async fn apply_redirect(self: &Rc<Self>, checked: &[&'static str], interactive: bool) {
        if checked.len() != 1 {
            if interactive {
                dialogs::warning(&self.window(), "Universal Redirect", "Please select only one server when using Universal Redirect mode.");
            }
            return;
        }
        let Some(r) = region::by_name(checked[0]) else { return };
        // Real DNS, not our own hosts entries (issue #5).
        let resolved = runtime()
            .spawn(async move {
                let svc = dns::resolve_bypassing_hosts(r.hosts[0]).await;
                let ping = dns::resolve_bypassing_hosts(r.hosts[1]).await;
                svc.zip(ping)
            })
            .await
            .ok()
            .flatten();
        let Some((svc, ping)) = resolved else {
            dialogs::error(
                &self.window(),
                "Universal Redirect Error",
                "Failed to resolve IP addresses for Universal Redirect mode via DNS:\nno DNS server answered.",
            );
            return;
        };
        let section = hosts::redirect_section(&svc[0].to_string(), &ping[0].to_string(), DISCORD_URL);
        if let Err(e) = self.hosts.write_section(&section) {
            self.write_error(&e);
            return;
        }
        self.set_applied(checked);
        self.remove_firewall_if_active().await;
        if interactive {
            dialogs::info(
                &self.window(),
                "Success",
                "The hosts file was updated successfully (Universal Redirect).\n\nPlease restart the game in order for changes to take effect.",
            );
        }
    }

    async fn apply_gatekeep(self: &Rc<Self>, checked: &[&'static str], block_mode: BlockMode, interactive: bool) {
        let allowed: HashSet<&str> = checked.iter().copied().collect();
        if let Err(e) = self.hosts.write_section(&hosts::gatekeep_section(&allowed, block_mode, DISCORD_URL)) {
            self.write_error(&e);
            return;
        }
        self.set_applied(checked);
        let lock = self.reconcile_firewall(checked).await;
        if !interactive {
            if let Some(Err(m)) = &lock {
                dialogs::warning(
                    &self.window(),
                    "Firewall",
                    &format!("Firewall enforcement could not be applied:\n{m}"),
                );
            }
            return;
        }
        let (header, note) = match &lock {
            Some(Ok(())) => (
                "Applied Enforced mode.\n\nYour hosts file was updated to steer matchmaking, and the firewall blocks unchosen regions.",
                "\n\nFirewall enforcement applied: unchosen regions' game-server traffic is blocked.".to_string(),
            ),
            Some(Err(m)) => (
                "The hosts file was updated successfully (Gatekeep).",
                format!("\n\nFirewall enforcement could NOT be applied: {m}"),
            ),
            None => ("The hosts file was updated successfully (Gatekeep).", String::new()),
        };
        dialogs::info(
            &self.window(),
            "Success",
            &format!("{header}{note}\n\nPlease restart the game in order for changes to take effect."),
        );
    }

    /// Enforced: (re)load the firewall lock for everything not allowed. Other methods: remove a
    /// lock that is still active. Some(result) only when a lock was applied or attempted.
    async fn reconcile_firewall(self: &Rc<Self>, allowed: &[&'static str]) -> Option<Result<(), String>> {
        if self.settings.borrow().apply_mode != ApplyMode::Enforced {
            self.remove_firewall_if_active().await;
            return None;
        }
        self.servers.set_progress(true);
        let codes = firewall::block_codes(&allowed.iter().copied().collect());
        let aws = self.aws.clone();
        let result = runtime()
            .spawn(async move {
                let cidrs = aws.get_cidrs_for_regions(&codes).await;
                tokio::task::spawn_blocking(move || firewall::apply_lock(&cidrs))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        self.servers.set_progress(false);
        if result.is_ok() {
            self.settings.borrow_mut().firewall_lock_boot_id = firewall::boot_id();
            self.save_settings();
        }
        Some(result)
    }

    async fn remove_firewall_if_active(self: &Rc<Self>) {
        if !self.firewall_active() {
            return;
        }
        let r = runtime().spawn_blocking(firewall::remove_lock).await.unwrap_or_else(|e| Err(e.to_string()));
        match r {
            Ok(()) => {
                self.settings.borrow_mut().firewall_lock_boot_id = None;
                self.save_settings();
            }
            Err(e) => dialogs::warning(&self.window(), "Firewall", &format!("The firewall rules could not be removed: {e}")),
        }
    }

    /// Remove every restriction: the hosts section and the firewall lock.
    fn clear_all(self: &Rc<Self>, show_message: bool) {
        if !self.begin_apply() {
            return;
        }
        if let Err(e) = self.hosts.write_section("") {
            self.write_error(&e);
            self.end_apply();
            return;
        }
        self.set_applied(&[]);
        let a = self.clone();
        glib::spawn_future_local(async move {
            a.remove_firewall_if_active().await;
            a.end_apply();
            if show_message {
                dialogs::info(
                    &a.window(),
                    "Restrictions cleared",
                    "All Make Your Choice restrictions were cleared.\n\nPlease restart the game for changes to take effect.",
                );
            }
        });
    }

    fn on_revert(self: &Rc<Self>) {
        if self.apply_busy.get() || !self.ensure_can_write() {
            return;
        }
        self.loading.set(true);
        for r in &self.servers.rows {
            r.check.set_active(false);
        }
        self.loading.set(false);
        self.persist_selection();
        self.update_tray();
        self.clear_all(true);
    }

    fn on_reset_hosts(self: &Rc<Self>) {
        if !self.ensure_can_write() {
            return;
        }
        let a = self.clone();
        dialogs::confirm(
            &self.window(),
            "Reset hosts file",
            "If you are having problems, or the program doesn't seem to work correctly, try resetting your hosts file.\n\n\
             This removes Make Your Choice's section and every other entry for the game's servers. The rest of \
             /etc/hosts (localhost, this computer's name, your own entries) is kept.\n\n\
             A backup will be saved as /etc/hosts.bak. Continue?",
            "Reset",
            move || {
                if let Err(e) = a.hosts.reset() {
                    a.write_error(&e);
                    return;
                }
                a.set_applied(&[]);
                // Resetting also clears the firewall rules; Enforced drops back to Gatekeep.
                if a.settings.borrow().apply_mode == ApplyMode::Enforced {
                    a.settings.borrow_mut().apply_mode = ApplyMode::Gatekeep;
                    a.save_settings();
                    a.options.load(&a.settings.borrow());
                }
                let a2 = a.clone();
                glib::spawn_future_local(async move {
                    a2.remove_firewall_if_active().await;
                    a2.update_rules_ui();
                    dialogs::info(&a2.window(), "Success", "The hosts file was reset.");
                });
            },
        );
    }

    // ── Options ────────────────────────────────────────────────────

    fn update_game_status(&self) {
        let typed = self.options.game_path.text().trim().to_string();
        let text = if !typed.is_empty() {
            if game_installs::is_usable_game_path(&typed) {
                "Using this folder.".to_string()
            } else {
                "No Dead by Daylight install was found at this path.".to_string()
            }
        } else {
            let found = game_installs::detect_install_roots();
            match found.len() {
                0 => "Not found automatically. Set it only if you want custom splash art or the trailer skip.".to_string(),
                1 => format!("Found automatically: {}", found[0].display()),
                n => format!("Found automatically: {} (+{} more)", found[0].display(), n - 1),
            }
        };
        set_text(&self.options.game_status, &text);
    }

    fn on_options_apply(self: &Rc<Self>) {
        let mut new = self.settings.borrow().clone();
        self.options.read_into(&mut new);
        if !new.game_path.is_empty() && !game_installs::is_usable_game_path(&new.game_path) {
            dialogs::warning(
                &self.window(),
                "Invalid game folder",
                "That doesn't look like a Dead by Daylight install. Pick the folder that contains the DeadByDaylight \
                 and EasyAntiCheat folders.",
            );
            return;
        }
        let old = self.settings.replace(new.clone());
        self.save_settings();
        if old.auto_start != new.auto_start {
            if let Err(e) = system::set_auto_start(new.auto_start) {
                dialogs::warning(&self.window(), "Start with PC", &format!("The autostart entry could not be changed: {e}"));
            }
        }
        if old.poll_interval() != new.poll_interval() {
            self.schedule_status_timer(); // takes effect now
            self.update_freshness();
        }
        if old.sniff_only_while_game_running != new.sniff_only_while_game_running {
            self.apply_sniffer_mode();
        }
        if old.theme != new.theme {
            style::apply_theme(new.theme);
        }
        // Keep the backend in sync: a gatekeep-based selection that is already applied is
        // re-applied when the firewall part of the method changed.
        let was_enforced = old.apply_mode == ApplyMode::Enforced;
        let enforced = new.apply_mode == ApplyMode::Enforced;
        if new.apply_mode != ApplyMode::UniversalRedirect && was_enforced != enforced && self.hosts.is_section_active() {
            self.apply_selection(false);
        } else if was_enforced && !enforced {
            let a = self.clone();
            glib::spawn_future_local(async move { a.remove_firewall_if_active().await });
        }
        self.update_rules_ui();
    }

    // ── Misc ───────────────────────────────────────────────────────

    fn game_root(&self) -> Option<std::path::PathBuf> {
        let root = game_installs::resolve_or_detect(&self.settings.borrow().game_path);
        if root.is_none() {
            dialogs::info(
                &self.window(),
                "Game folder required",
                "Dead by Daylight wasn't found automatically. Please set the game folder in Options.\n\n\
                 Tip: In Steam, right-click Dead by Daylight → Manage → Browse local files. The folder that opens is \
                 the one you should select.\n\nThis setting is only needed for custom splash art and auto-skip trailer.",
            );
        }
        root
    }

    fn on_custom_splash(self: &Rc<Self>) {
        let Some(root) = self.game_root() else { return };
        let win = self.window();
        dialogs::choose(
            &win.clone(),
            "Custom splash art",
            "This lets you use custom artwork for the EAC splash screen that pops up when you launch the game.\n\n\
             Requirements:\n• PNG image\n• 800 x 450 pixels\n\nChoose Upload to select an image, or Revert to restore default.",
            "Upload image…",
            "Revert to default",
            move |choice| match choice {
                Choice::Primary => {
                    let w = win.clone();
                    dialogs::pick_image(&win, move |path| {
                        let result = gtk::gdk_pixbuf::Pixbuf::from_file(&path)
                            .map_err(|e| e.to_string())
                            .and_then(|pb| {
                                game_installs::check_splash_size(pb.width(), pb.height())?;
                                pb.save_to_bufferv("png", &[]).map_err(|e| e.to_string())
                            })
                            .and_then(|png| game_installs::apply_custom_splash(&root, &png));
                        match result {
                            Ok(()) => dialogs::info(&w, "Custom splash art", "Custom splash art applied."),
                            Err(e) => dialogs::error(&w, "Custom splash art", &format!("Failed to apply custom splash art:\n{e}")),
                        }
                    });
                }
                Choice::Secondary => match game_installs::revert_custom_splash(&root) {
                    Ok(true) => dialogs::info(&win, "Custom splash art", "Reverted to default splash art."),
                    Ok(false) => dialogs::warning(&win, "Custom splash art", "No backup found to restore."),
                    Err(e) => dialogs::error(&win, "Custom splash art", &format!("Failed to revert splash art:\n{e}")),
                },
            },
        );
    }

    fn on_skip_trailer(self: &Rc<Self>) {
        let Some(root) = self.game_root() else { return };
        let win = self.window();
        dialogs::choose(
            &win.clone(),
            "Auto-skip loading screen trailer",
            "This will automatically skip the current DbD chapter's trailer video that plays every time you launch the game.",
            "Disable trailer",
            "Revert to default",
            move |choice| match choice {
                Choice::Primary => match game_installs::apply_skip_trailer(&root) {
                    Ok(()) => dialogs::info(&win, "Skip trailer", "Trailer disabled."),
                    Err(e) => dialogs::error(&win, "Skip trailer", &format!("Failed to disable trailer:\n{e}")),
                },
                Choice::Secondary => match game_installs::revert_skip_trailer(&root) {
                    Ok(true) => dialogs::info(&win, "Skip trailer", "Reverted to default trailer."),
                    Ok(false) => dialogs::warning(&win, "Skip trailer", "No backup found to restore."),
                    Err(e) => dialogs::error(&win, "Skip trailer", &format!("Failed to revert trailer:\n{e}")),
                },
            },
        );
    }

    fn check_updates(self: &Rc<Self>, silent: bool) {
        // A paused automatic check still fetches, so the sidebar Update button can appear; only
        // the prompt stays quiet.
        let paused = silent
            && self
                .settings
                .borrow()
                .auto_update_check_paused_until
                .as_deref()
                .and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok())
                .map(|d| chrono::Local::now() < d)
                .unwrap_or(false);
        let Some(dev) = self.developer.borrow().clone() else {
            if !silent {
                dialogs::warning(&self.window(), "Check For Updates", &format!("Unable to check for updates.\n\n{NO_IDENTITY}"));
            }
            return;
        };
        let current = self.version.clone();
        let a = self.clone();
        glib::spawn_future_local(async move {
            let (d, c) = (dev.clone(), current.clone());
            let result = runtime()
                .spawn(async move { update::newer_release(&d, &c).await })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            match result {
                Ok(Some(tag)) => {
                    a.shell.update.set_visible(true);
                    if paused {
                        return;
                    }
                    let a2 = a.clone();
                    dialogs::update_prompt(&a.window(), &tag, &current, move |choice| match choice {
                        UpdateChoice::Now => system::open_url(&update::releases_url(&dev)),
                        UpdateChoice::PauseDays(days) => {
                            let until = chrono::Local::now() + chrono::Duration::days(days);
                            a2.settings.borrow_mut().auto_update_check_paused_until = Some(until.to_rfc3339());
                            a2.save_settings();
                        }
                    });
                }
                Ok(None) if !silent => {
                    dialogs::info(&a.window(), "Check For Updates", "You're already using the latest release! :D")
                }
                Err(e) if !silent => {
                    dialogs::error(&a.window(), "Error", &format!("Error while checking for updates:\n{e}"))
                }
                _ => {}
            }
        });
    }
}
