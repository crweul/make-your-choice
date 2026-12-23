//! Connects the window, the tray and the background work.
//!
//! Everything UI-related lives on the UI thread in [`App`]. Slow work (network, file dialogs,
//! system changes) runs on short-lived threads that hand their result back with [`post`], so the
//! window never stalls.

use std::cell::RefCell;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use myc_core::aws::{self, Ranges};
use myc_core::credits;
use myc_core::dbq;
use myc_core::game::{self, Trailer};
use myc_core::i18n::Lang;
use myc_core::matches::{Check, Connection, History, Record, Tracker};
use myc_core::news::News;
use myc_core::plan::{LastApply, Plan};
use myc_core::regions::Catalog;
use myc_core::reverse::ReverseNames;
use myc_core::settings::{Accent, Design as DesignMode, Settings, Theme as ThemeMode, import_v2};
use myc_core::update;
use myc_core::{dns, probe};
use myc_platform::engine::{self, EngineError};
use myc_platform::paths::paths;
use myc_platform::sniffer::Sniffer;
use myc_platform::{appearance, autostart, gamefind, hostsfile, instance, netinfo, notify};
use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};

use crate::gamefiles::{Choices, Event, GameFiles, Report};
use crate::model::{BuildInfo, CurrentMatch, FolderState, Msg, PresetFetch, State, UpdatePhase};
use crate::updater::{Failure, Installed, Staged, When};
use crate::{
    AppTray, AppWindow, RegionGroup, RegionRow, T, Theme, TrayFlyout, avatars, corners, news, splash, updater, view,
};

const LOGO: &[u8] = include_bytes!("../../../assets/logo.png");

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` with the app, if it exists and isn't busy (a re-entrant call is skipped).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        guard.as_mut().map(f)
    })
}

/// Runs `f` on the UI thread with the app. Safe to call from any thread.
fn post(f: impl FnOnce(&mut App) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || run_when_free(Box::new(f)));
}

fn run_when_free(f: Box<dyn FnOnce(&mut App)>) {
    let pending = APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut guard) => {
            if let Some(app) = guard.as_mut() {
                f(app);
            }
            None
        }
        Err(_) => Some(f),
    });
    if let Some(f) = pending {
        Timer::single_shot(Duration::from_millis(15), move || run_when_free(f));
    }
}

/// Runs `f` with the app on the next turn of the event loop (outside the current callback).
fn later(f: impl FnOnce(&mut App) + 'static) {
    Timer::single_shot(Duration::ZERO, move || run_when_free(Box::new(f)));
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(f) {
        log::error!("couldn't start {name}: {e}");
    }
}

#[derive(Default)]
struct Jobs {
    presets: bool,
    observing: bool,
    probing: bool,
    dbq: bool,
    queue: bool,
    appearance: bool,
    game: bool,
    news: bool,
}

pub struct App {
    ui: AppWindow,
    /// Whether see-through parts of the window stay see-through on screen.
    see_through: bool,
    flyout: Option<TrayFlyout>,
    tray: Option<AppTray>,
    state: State,
    build: BuildInfo,
    groups: Rc<VecModel<RegionGroup>>,
    group_rows: Vec<Rc<VecModel<RegionRow>>>,
    /// The language the window shows, and whether with the alternative letterforms.
    shown_lang: Option<(Lang, bool)>,
    ranges: Option<Arc<Ranges>>,
    /// Makes every change to the game folder (splash screen, trailer).
    game_files: GameFiles,
    sniffer: Option<Sniffer>,
    sniff_ip: Option<Ipv4Addr>,
    /// Whether the game ran at the last check. The sniffer runs only while it does.
    game_running: bool,
    /// The game's connections to game servers, fed by the sniffer every second.
    tracker: Tracker,
    /// What was true when each connection first showed as the current match.
    match_notes: HashMap<Ipv4Addr, MatchNote>,
    flyout_hidden_at: Option<Instant>,
    /// Regions that reverse DNS named, for servers the AWS ranges list only as GLOBAL.
    reverse_names: ReverseNames,
    jobs: Jobs,
    /// Bumped on every change to the system, so older readings are dropped.
    change_gen: u64,
    timers: Vec<Timer>,
    /// Checks for updates again soon, while a new release's download is still being built.
    update_retry: Timer,
    /// Makes this the one running copy; let go when a new version starts in its place.
    instance: Option<instance::Primary>,
}

/// A match as it started: its region and whether it was yours, plus latency samples.
struct MatchNote {
    region: Option<String>,
    check: Check,
    latency_sum: u64,
    latency_samples: u32,
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Starts the window (or hands over to a running copy) and runs until Quit.
pub fn run(autostart: bool) -> Result<(), String> {
    // Before anything else: the log and an update still downloading belong to the running copy, so
    // a second one has to leave without touching them.
    let on_show = || {
        log::info!("started again; showing the window");
        post(|app| app.show_window());
    };
    let mut instance = match instance::acquire(on_show) {
        instance::Instance::Primary(guard) => Some(guard),
        instance::Instance::Secondary => return Ok(()),
    };

    let paths = paths();
    crate::logging::init(&paths.log_file());
    log::info!("Make Your Choice {} starting", myc_core::VERSION);
    updater::clean_up();

    // An update downloaded earlier and not installed when the app last closed (Windows shut
    // down, say) is installed now, and the new version starts in this one's place.
    match updater::install_pending(autostart) {
        Some(Installed::InstallerRunning) => return Ok(()),
        Some(Installed::Restart(path)) => {
            instance = None;
            match std::process::Command::new(&path).arg(if autostart { "--autostart" } else { "--updated" }).spawn() {
                Ok(_) => return Ok(()),
                Err(e) => log::warn!("couldn't start the new version: {e}"),
            }
        }
        Some(Installed::Done) | None => {}
    }

    let vulkan = select_backend()?;
    // Docks and taskbars find the app's name and icon by this ID, the name of its .desktop file.
    #[cfg(target_os = "linux")]
    if let Err(e) = slint::set_xdg_app_id("io.github.crweul.MakeYourChoice") {
        log::warn!("couldn't set the app's ID: {e}");
    }
    crate::fonts::register();

    let settings = load_settings();
    let sys_lang = sys_locale::get_locale().as_deref().and_then(Lang::from_locale);
    let mut state = State::new(settings, sys_lang, appearance::read());
    state.history = History::load(&paths.match_history());
    let choices = Choices {
        splash: state.settings.splash.clone(),
        splash_written: state.settings.splash_written.clone(),
        skip_trailer: state.settings.skip_trailer,
        takeover: state.settings.takeover,
    };
    let game_files = GameFiles::start(&paths.splash_library(), &paths.splash_presets(), choices, |report| {
        post(move |a| a.game_files_report(report))
    });

    let ui = AppWindow::new().map_err(|e| e.to_string())?;
    let flyout = if cfg!(windows) { TrayFlyout::new().ok() } else { None };
    let tray = AppTray::new().map_err(|e| log::warn!("no tray icon: {e}")).ok();
    notify::init("Make Your Choice", LOGO, &paths.cache);

    let groups = Rc::new(VecModel::default());
    ui.set_groups(ModelRc::from(groups.clone()));

    find_see_through(&ui, vulkan);

    let app = App {
        ui,
        see_through: false,
        flyout,
        tray,
        state,
        build: BuildInfo::current(),
        groups,
        group_rows: Vec::new(),
        shown_lang: None,
        ranges: None,
        game_files,
        sniffer: None,
        sniff_ip: None,
        game_running: false,
        tracker: Tracker::default(),
        match_notes: HashMap::new(),
        flyout_hidden_at: None,
        reverse_names: ReverseNames::default(),
        jobs: Jobs::default(),
        change_gen: 0,
        timers: Vec::new(),
        update_retry: Timer::default(),
        instance,
    };
    APP.with(|cell| *cell.borrow_mut() = Some(app));

    with_app(|app| {
        app.wire();
        app.apply_theme();
        app.render();
        app.start();
        if !autostart {
            app.show_window();
        }
    });

    let result = slint::run_event_loop_until_quit().map_err(|e| e.to_string());
    if let Some(app) = APP.with(|cell| cell.borrow_mut().take()) {
        app.save();
        drop(app);
    }
    log::info!("stopped");
    result
}

/// Picks how Slint draws. True when that is with Vulkan, as far as it's known before the window opens.
fn select_backend() -> Result<bool, String> {
    let selector = || {
        slint::BackendSelector::new().backend_name("winit".into()).with_winit_window_attributes_hook(|attrs| {
            #[cfg(windows)]
            {
                use slint::winit_030::winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
                let is_flyout = attrs.title.ends_with(" tray");
                let attrs = attrs.with_corner_preference(CornerPreference::Round).with_undecorated_shadow(true);
                if is_flyout { attrs.with_skip_taskbar(true) } else { attrs }
            }
            #[cfg(not(windows))]
            {
                attrs
            }
        })
    };
    let (renderer, vulkan) = skia_renderer();
    match selector().renderer_name(renderer.into()).select() {
        Ok(()) => Ok(vulkan),
        Err(e) => {
            log::warn!("Skia renderer unavailable ({e}); using the software renderer");
            selector().renderer_name("software".into()).select().map_err(|e| e.to_string())?;
            Ok(false)
        }
    }
}

/// The Skia renderer to ask Slint for. "skia" draws with the first Vulkan driver, then OpenGL, then the processor.
/// A software Vulkan driver draws on the processor too, and Mesa 23.2's (Ubuntu 22.04) leaves the window black
/// without an error, so Skia draws on the processor itself when that is the driver Slint would take.
///
/// The second value is true when Slint will draw with Vulkan.
#[cfg(target_os = "linux")]
fn skia_renderer() -> (&'static str, bool) {
    match corners::vulkan().1.first().map(wgpu::Adapter::get_info) {
        Some(info) if info.device_type == wgpu::DeviceType::Cpu => {
            log::info!("{} is a software Vulkan driver; drawing without it", info.name);
            ("skia-software", false)
        }
        Some(_) => ("skia", true),
        None => ("skia", false),
    }
}

#[cfg(not(target_os = "linux"))]
fn skia_renderer() -> (&'static str, bool) {
    ("skia", false)
}

/// Finds out whether see-through parts of the window stay see-through, which is only clear once it opens. Vulkan is
/// asked then. Without it Slint tries OpenGL, which can; drawing on the processor can't.
#[cfg(target_os = "linux")]
fn find_see_through(ui: &AppWindow, vulkan: bool) {
    let found = || {
        later(|a| {
            a.see_through = true;
            a.round_corners();
        });
    };
    let watching = if vulkan {
        use slint::winit_030::WinitWindowAccessor;
        let ui = ui.clone_strong();
        slint::spawn_local(async move {
            if ui.window().winit_window().await.is_ok_and(|window| corners::vulkan_blends(&window)) {
                found();
            }
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
    } else {
        ui.window()
            .set_rendering_notifier(move |state, api| {
                use slint::{GraphicsAPI::NativeOpenGL, RenderingState::RenderingSetup};
                if matches!((state, api), (RenderingSetup, NativeOpenGL { .. })) {
                    found();
                }
            })
            .map_err(|e| e.to_string())
    };
    if let Err(e) = watching {
        log::warn!("the window's corners stay square: {e}");
    }
}

#[cfg(not(target_os = "linux"))]
fn find_see_through(_ui: &AppWindow, _vulkan: bool) {}

fn load_settings() -> Settings {
    let paths = paths();
    let file = paths.settings_file();
    if file.exists() {
        return Settings::load(&file);
    }
    // First start: take over v2's choices, then keep v3's own file from now on.
    let settings = std::fs::read_to_string(paths.v2_config()).map(|yaml| import_v2(&yaml)).unwrap_or_default();
    if let Err(e) = settings.save(&file) {
        log::warn!("couldn't save settings: {e}");
    }
    settings
}

impl App {
    fn save(&self) {
        if let Err(e) = self.state.settings.save(&paths().settings_file()) {
            log::warn!("couldn't save settings: {e}");
        }
    }

    // ── Wiring ──────────────────────────────────────────

    fn wire(&mut self) {
        let ui = &self.ui;
        ui.on_drag_window(|| {
            with_app(|a| {
                use slint::winit_030::WinitWindowAccessor;
                a.ui.window().with_winit_window(|w| {
                    let _ = w.drag_window();
                });
                #[cfg(target_os = "linux")]
                a.release_after_drag();
            });
        });
        ui.on_minimize(|| {
            with_app(App::minimize);
        });
        ui.on_close_window(|| {
            with_app(App::close);
        });
        ui.window().on_close_requested(|| {
            later(App::close);
            CloseRequestResponse::KeepWindowShown
        });
        ui.on_navigate(|view| {
            with_app(|a| {
                a.ui.set_view(view);
                a.ui.set_popover_open(false);
            });
        });
        ui.on_toggle_region(|code| {
            with_app(|a| a.toggle_region(&code));
        });
        ui.on_apply(|| {
            with_app(App::apply);
        });
        ui.on_disable(|| {
            with_app(App::disable);
        });
        ui.on_undo(|| {
            with_app(App::undo);
        });
        ui.on_add_splash(|| {
            with_app(App::add_splash);
        });
        ui.on_pick_splash(|id| {
            with_app(move |a| a.pick_splash(id.into()));
        });
        ui.on_remove_splash(|id| {
            with_app(move |a| a.remove_splash(id.into()));
        });
        ui.on_toggle_trailer(|| {
            with_app(App::toggle_trailer);
        });
        ui.on_open_hosts_folder(|| {
            if let Some(dir) = hostsfile::path().parent()
                && let Err(e) = open::that_detached(dir)
            {
                log::warn!("couldn't open {}: {e}", dir.display());
            }
        });
        ui.on_confirm_reset_hosts(|| {
            with_app(App::reset_hosts);
        });
        ui.on_clear_history(|| {
            with_app(App::clear_history);
        });
        ui.on_open_url(|url| open_url(&url));
        ui.on_toggle_strict(|| {
            with_app(|a| {
                a.state.settings.strict = !a.state.settings.strict;
                a.state.servers_note = None;
                a.save();
                a.render();
            });
        });
        ui.on_set_theme(|i| {
            with_app(|a| {
                a.state.settings.theme = match i {
                    1 => ThemeMode::Light,
                    2 => ThemeMode::Dark,
                    _ => ThemeMode::System,
                };
                a.save();
                a.apply_theme();
                a.render();
            });
        });
        ui.on_set_design(|i| {
            with_app(|a| {
                a.state.settings.design = match i {
                    1 => DesignMode::Adwaita,
                    2 => DesignMode::Winui,
                    _ => DesignMode::System,
                };
                a.save();
                a.apply_theme();
                // The font size changes with the design: text-sized buttons are measured afresh.
                a.ui.set_text_epoch(a.ui.get_text_epoch().wrapping_add(1));
                a.render();
            });
        });
        ui.on_set_accent(|i| {
            with_app(|a| {
                a.state.settings.accent = if i == 1 { Accent::Slate } else { Accent::System };
                a.save();
                a.apply_theme();
                a.render();
            });
        });
        ui.on_set_lang(|i| {
            with_app(|a| {
                a.state.set_language(crate::languages::at(i));
                a.save();
                a.render();
            });
        });
        ui.on_toggle_letterforms(|| {
            with_app(|a| {
                a.state.settings.other_letterforms = !a.state.settings.other_letterforms;
                a.save();
                a.render();
            });
        });
        ui.on_toggle_start(|| {
            with_app(App::toggle_start);
        });
        ui.on_toggle_tray(|| {
            with_app(|a| {
                a.state.settings.minimize_to_tray = !a.state.settings.minimize_to_tray;
                a.save();
                a.render();
            });
        });
        ui.on_toggle_notify(|| {
            with_app(|a| {
                a.state.settings.notify_online = !a.state.settings.notify_online;
                a.save();
                a.render();
            });
        });
        ui.on_toggle_news(|| {
            with_app(App::toggle_news);
        });
        ui.on_change_folder(|| {
            with_app(App::change_folder);
        });
        ui.on_restore_defaults(|| {
            with_app(|a| {
                a.state.settings.restore_defaults();
                a.save();
                a.apply_theme();
                a.render();
                a.load_news();
                let start = a.state.settings.start_with_system;
                spawn("autostart", move || {
                    let _ = autostart::set(start);
                });
            });
        });
        ui.on_check_updates(|| {
            with_app(|a| a.check_updates(true));
        });
        ui.on_restart_update(|| {
            with_app(App::restart_update);
        });
        ui.on_retry_update(|| {
            with_app(App::retry_update);
        });
        ui.on_close_banner(|| {
            with_app(App::close_banner);
        });
        ui.on_release_notes(|| {
            with_app(|a| open_url(&a.release_page()));
        });

        if let Some(tray) = &self.tray {
            tray.on_open_app(|| {
                with_app(App::show_window);
            });
            tray.on_disable(|| {
                with_app(App::disable);
            });
            tray.on_update(|| {
                with_app(App::tray_update);
            });
            tray.on_quit(|| {
                with_app(App::quit);
            });
            tray.on_flyout(|| {
                with_app(App::tray_clicked);
            });
            #[cfg(windows)]
            if self.flyout.is_some() {
                hook_tray_right_click(0);
            }
            // The tray's own window exists even while the app starts hidden.
            #[cfg(windows)]
            Timer::single_shot(Duration::from_secs(1), hook_session_end);
        }

        if let Some(flyout) = &self.flyout {
            flyout.on_disable(|| {
                with_app(|a| {
                    a.hide_flyout();
                    a.disable();
                });
            });
            flyout.on_update(|| {
                with_app(|a| {
                    a.hide_flyout();
                    a.tray_update();
                });
            });
            flyout.on_open_app(|| {
                with_app(|a| {
                    a.hide_flyout();
                    a.show_window();
                });
            });
            flyout.on_quit(|| {
                with_app(App::quit);
            });
            use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
            flyout.window().on_winit_window_event(|_, event| {
                if let WindowEvent::Focused(false) = event {
                    later(App::hide_flyout);
                }
                EventResult::Propagate
            });
        }
    }

    // ── Background work and timers ──────────────────────

    fn start(&mut self) {
        // An update still waiting from before: a .deb (installed only with Restart now), or one
        // that couldn't be installed as the app started.
        self.state.staged = updater::staged();
        if self.state.staged.is_some() {
            self.state.update_phase = UpdatePhase::Ready;
        }
        self.observe();
        self.discover_game();
        self.load_ranges();
        self.follow_game();
        self.probe();
        self.fetch_dbq();
        self.load_credits();
        self.refresh_presets();
        self.load_news();
        self.timers.push(repeat(Duration::from_secs(4), App::observe));
        self.timers.push(repeat(Duration::from_secs(1), App::sniff_tick));
        self.timers.push(repeat(Duration::from_secs(5), App::follow_game));
        // A game update resets the splash screen and the trailer; they're put back soon after.
        self.timers.push(repeat(Duration::from_secs(10), |a| a.game_files.check()));
        self.timers.push(repeat(Duration::from_secs(12 * 3600), App::refresh_presets));
        self.timers.push(repeat(Duration::from_secs(6 * 3600), App::load_news));
        self.timers.push(repeat(Duration::from_secs(30), |a| {
            a.probe();
            a.restart_sniffer_if_moved();
        }));
        self.timers.push(repeat(Duration::from_secs(60), |a| {
            a.fetch_dbq();
            a.fetch_queue();
        }));
        self.timers.push(repeat(Duration::from_secs(if cfg!(windows) { 3 } else { 10 }), App::poll_appearance));
        self.timers.push(repeat(Duration::from_secs(6 * 3600), |a| a.check_updates(false)));
        Timer::single_shot(Duration::from_secs(5), || {
            with_app(|a| a.check_updates(false));
        });
        spawn("autostart-check", autostart::refresh_if_stale);
    }

    /// Re-reads the hosts file and firewall in the background. A reading taken while a change was
    /// running, or before the last change finished, is dropped.
    fn observe(&mut self) {
        if self.jobs.observing || self.state.busy {
            return;
        }
        self.jobs.observing = true;
        let generation = self.change_gen;
        spawn("observe", move || {
            let observed = engine::observe();
            post(move |a| {
                a.jobs.observing = false;
                if generation == a.change_gen && !a.state.busy {
                    a.state.observed = Some(observed);
                    a.render();
                }
            });
        });
    }

    fn discover_game(&mut self) {
        let chosen = self.state.settings.game_folder.clone();
        spawn("game", move || {
            let (root, folder) = match chosen.as_deref().map(game::install_root) {
                Some(Some(root)) => (Some(root), FolderState::Chosen),
                Some(None) => match gamefind::discover() {
                    Some(root) => (Some(root), FolderState::Auto),
                    None => (None, FolderState::Invalid),
                },
                None => match gamefind::discover() {
                    Some(root) => (Some(root), FolderState::Auto),
                    None => (None, FolderState::Missing),
                },
            };
            let exes = root.as_deref().map(game::find_exes).unwrap_or_default();
            post(move |a| {
                if chosen.is_some() && folder == FolderState::Auto {
                    a.state.settings.game_folder = None; // the chosen folder is gone; the found one wins
                    a.save();
                }
                log::info!("game: {:?} ({} executables)", root, exes.len());
                a.game_files.set_folder(root.clone());
                a.state.install = root;
                a.state.folder = folder;
                a.state.exes = exes;
                a.render();
            });
        });
    }

    fn load_ranges(&mut self) {
        let cache = paths().ranges_cache();
        spawn("ranges", move || {
            if let Some(cached) = aws::load_cached(&cache) {
                let cached = Arc::new(cached);
                post(move |a| a.ranges = Some(cached));
            }
            match aws::refresh(&cache) {
                Ok(fresh) => {
                    let fresh = Arc::new(fresh);
                    post(move |a| a.ranges = Some(fresh));
                }
                Err(e) => log::warn!("AWS ranges: {e}"),
            }
        });
    }

    /// Starts the sniffer when the game starts and stops it when the game closes: it sees every
    /// packet on the network, and there's nothing to find while the game is closed.
    fn follow_game(&mut self) {
        if self.jobs.game {
            return;
        }
        self.jobs.game = true;
        spawn("game-check", || {
            let running = myc_platform::process::game_running();
            post(move |a| {
                a.jobs.game = false;
                if running == a.game_running {
                    return;
                }
                a.game_running = running;
                if running {
                    log::info!("game started; watching for matches");
                    a.start_sniffer();
                } else {
                    log::info!("game closed; no longer watching for matches");
                    a.sniffer = None;
                    a.sniff_ip = None;
                }
            });
        });
    }

    fn start_sniffer(&mut self) {
        let net = netinfo::read();
        self.sniffer = None;
        self.sniff_ip = net.primary_v4;
        let Some(bind) = net.primary_v4 else { return };
        match Sniffer::start(bind, net.local_v4) {
            Ok(s) => self.sniffer = Some(s),
            Err(e) => log::info!("match detection unavailable: {e}"),
        }
    }

    fn restart_sniffer_if_moved(&mut self) {
        if !self.game_running {
            return;
        }
        let now = netinfo::read().primary_v4;
        if now != self.sniff_ip {
            log::info!("network changed; restarting match detection");
            self.start_sniffer();
        }
    }

    fn region_of(&self, ip: Ipv4Addr) -> Option<String> {
        let listed = self.ranges.as_ref().and_then(|r| r.region_for(ip));
        listed.or_else(|| self.reverse_names.region(ip)).map(str::to_owned)
    }

    /// Asks reverse DNS for the region of a game server the AWS ranges list only as GLOBAL.
    /// Some have a name that tells it: `ec2-15-177-49-211.ap-southeast-1.compute.amazonaws.com`.
    fn look_up_name(&mut self, ip: Ipv4Addr, now: u64) {
        if !self.reverse_names.start(ip, now) {
            return;
        }
        spawn("reverse-dns", move || {
            let servers = netinfo::read().dns_servers;
            let name = dns::reverse(ip, &servers, Duration::from_millis(1500));
            let region = name.as_deref().and_then(aws::region_from_reverse_dns);
            log::info!("game server {ip}: reverse DNS {}", name.as_deref().unwrap_or("has no name"));
            post(move |a| a.reverse_names.finish(ip, region, unix_now()));
        });
    }

    fn sniff_tick(&mut self) {
        let now = unix_now();
        let traffic = self.sniffer.as_ref().map(Sniffer::take).unwrap_or_default();
        let ended = self.tracker.tick(now, &traffic);
        let current = self.tracker.current(now).map(|c| CurrentMatch {
            server: c.server,
            region: self.region_of(*c.server.ip()),
            started: c.started,
        });
        if let Some(c) = &current
            && c.region.is_none()
        {
            self.look_up_name(*c.server.ip(), now);
        }
        let mut changed = false;
        for c in ended {
            changed |= self.connection_ended(c);
        }
        if current != self.state.current {
            let before = self.state.match_region();
            log::info!("match: {:?}", current);
            self.state.current = current;
            if self.state.match_region() != before {
                self.state.queue = None;
                self.fetch_queue();
            }
            changed = true;
        }
        if let Some(m) = &self.state.current {
            // The region check is taken when the match first shows, from what was in effect
            // then; applying other regions mid-match doesn't change where the game put you.
            let ip = *m.server.ip();
            if !self.match_notes.contains_key(&ip) {
                let region = self.state.match_region();
                let check = self.state.check(region.as_deref());
                self.match_notes.insert(ip, MatchNote { region, check, latency_sum: 0, latency_samples: 0 });
            }
            // Reverse DNS can name the region a moment after the match first shows.
            if let Some(note) = self.match_notes.get_mut(&ip)
                && note.region.is_none()
                && let Some(region) = self.state.match_region()
            {
                if note.check == Check::Unknown {
                    note.check = self.state.check(Some(&region));
                }
                note.region = Some(region);
            }
            if let Some(note) = self.match_notes.get_mut(&ip)
                && let Some(ms) = note.region.as_ref().and_then(|r| self.state.latency.get(r))
            {
                note.latency_sum += u64::from(*ms);
                note.latency_samples += 1;
            }
        }
        if changed {
            self.render();
        } else if self.state.current.is_some() {
            // The duration counts up.
            view::matches(&self.ui, &self.state, &chrono::Local::now());
        }
    }

    /// Logs how a connection went and adds it to the history if it was a match. True if added.
    fn connection_ended(&mut self, c: Connection) -> bool {
        let note = self.match_notes.remove(c.server.ip());
        let verdict = if c.is_match() {
            "match"
        } else if c.connected() {
            "left before the match"
        } else {
            "no answer"
        };
        log::info!(
            "game server {}: {verdict}, {} s, {} packets sent, {} received; packets/s sent/received every 10 s: {}",
            c.server,
            c.secs(),
            c.sent,
            c.received,
            c.profile()
        );
        if !c.is_match() {
            return false;
        }
        let (region, check, ping) = match note {
            Some(n) => {
                let ping = (n.latency_samples > 0)
                    .then(|| u32::try_from(n.latency_sum / u64::from(n.latency_samples)).unwrap_or(u32::MAX));
                (n.region, n.check, ping)
            }
            None => {
                let region = self.region_of(*c.server.ip());
                let check = self.state.check(region.as_deref());
                (region, check, None)
            }
        };
        self.state.history.add(Record {
            start: c.started,
            secs: u32::try_from(c.secs()).unwrap_or(u32::MAX),
            server: *c.server.ip(),
            region,
            ping,
            check,
        });
        if let Err(e) = self.state.history.save(&paths().match_history()) {
            log::warn!("couldn't save the match history: {e}");
        }
        true
    }

    fn clear_history(&mut self) {
        self.state.history = History::default();
        match std::fs::remove_file(paths().match_history()) {
            Ok(()) => log::info!("match history cleared"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => log::warn!("couldn't delete the match history: {e}"),
        }
        self.render();
    }

    fn probe(&mut self) {
        if self.jobs.probing {
            return;
        }
        self.jobs.probing = true;
        let regions: Vec<(String, String, String)> = Catalog::get()
            .regions
            .iter()
            .map(|r| (r.code.clone(), r.ping_host().to_owned(), r.service_host().to_owned()))
            .collect();
        spawn("probe", move || {
            let servers = netinfo::read().dns_servers;
            let timeout = Duration::from_millis(1500);
            let results: HashMap<String, u32> = std::thread::scope(|scope| {
                let handles: Vec<_> = regions
                    .iter()
                    .map(|(code, ping, service)| {
                        let servers = &servers;
                        scope.spawn(move || {
                            let beacon = resolve_cached(ping, servers);
                            let service = resolve_cached(service, servers);
                            (code.clone(), probe::measure(beacon, service, timeout))
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .filter_map(|h| h.join().ok())
                    .filter_map(|(code, ms)| ms.map(|ms| (code, ms)))
                    .collect()
            });
            post(move |a| {
                a.jobs.probing = false;
                a.state.latency = results;
                a.render();
            });
        });
    }

    fn fetch_dbq(&mut self) {
        if self.jobs.dbq {
            return;
        }
        self.jobs.dbq = true;
        spawn("dbq", || {
            let status = dbq::fetch_status();
            post(move |a| {
                a.jobs.dbq = false;
                if let Some(status) = status {
                    a.online_changed(status.online);
                }
            });
        });
    }

    fn online_changed(&mut self, online: HashMap<String, bool>) {
        if let Some(before) = &self.state.online
            && self.state.settings.notify_online
        {
            let tx = self.state.tx();
            for code in &self.state.settings.selected {
                if before.get(code) == Some(&false) && online.get(code) == Some(&true) {
                    let city = self.state.city(code);
                    notify::show(&tx.fill("notify_title", &[("city", &city)]), tx.get("notify_body"));
                }
            }
        }
        self.state.online = Some(online);
        self.render();
    }

    fn fetch_queue(&mut self) {
        let Some(code) = self.state.match_region() else { return };
        if self.jobs.queue {
            return;
        }
        self.jobs.queue = true;
        spawn("queue", move || {
            let queue = dbq::fetch_queue(&code);
            post(move |a| {
                a.jobs.queue = false;
                let still_there = a.state.match_region().as_deref() == Some(code.as_str());
                if let (Some(q), true) = (queue, still_there) {
                    a.state.queue = Some((code, q));
                    a.render();
                }
            });
        });
    }

    fn poll_appearance(&mut self) {
        if self.jobs.appearance {
            return;
        }
        self.jobs.appearance = true;
        spawn("appearance", || {
            let now = appearance::read();
            post(move |a| {
                a.jobs.appearance = false;
                if now != a.state.appearance {
                    a.state.appearance = now;
                    a.apply_theme();
                    a.render();
                }
            });
        });
    }

    fn load_credits(&mut self) {
        let cache = paths().credits_cache();
        self.state.credits = credits::load_cache(&cache);
        let cache_dir = paths().cache.clone();
        spawn("avatars", move || {
            let ids: Vec<u64> = std::iter::once(credits::CREATOR_ID).chain(credits::THANKS_IDS).collect();
            // Cached pictures first, so About never waits on the network.
            let cached: Vec<(u64, avatars::Pixels)> =
                ids.iter().filter_map(|&id| avatars::load_cached(&cache_dir, id).map(|p| (id, p))).collect();
            post(move |a| a.show_avatars(cached));
            let fresh: Vec<(u64, avatars::Pixels)> =
                ids.iter().filter_map(|&id| avatars::refresh(&cache_dir, id).map(|p| (id, p))).collect();
            post(move |a| a.show_avatars(fresh));
        });
        spawn("credits", move || {
            let mut people = credits::load_cache(&cache);
            let mut changed = false;
            for id in std::iter::once(credits::CREATOR_ID).chain(credits::THANKS_IDS) {
                match credits::fetch(id) {
                    Ok(p) => {
                        changed |= people.get(&id) != Some(&p);
                        people.insert(id, p);
                    }
                    Err(e) => log::info!("credits {id}: {e}"),
                }
            }
            if changed {
                credits::save_cache(&cache, &people);
            }
            post(move |a| {
                a.state.credits = people;
                a.render();
            });
        });
    }

    /// The sidebar's news: the posts kept from last time at once, then the website's newest
    /// (downloaded only when the website changed them). Nothing is downloaded while it is off.
    fn load_news(&mut self) {
        if !self.state.settings.show_news || self.jobs.news {
            return;
        }
        self.jobs.news = true;
        let dir = paths().news_cache();
        let first = self.state.news.is_empty();
        spawn("news", move || {
            let mut kept = News::load(&dir);
            if first {
                let posts = news::posts(&kept);
                post(move |a| a.show_news(posts));
            }
            let changed = kept.refresh().unwrap_or_else(|e| {
                log::info!("news: {e}");
                false
            });
            let posts = news::posts(&kept);
            post(move |a| {
                a.jobs.news = false;
                // Also when the carousel was turned off and on again while this ran.
                if changed || a.state.news.is_empty() {
                    a.show_news(posts);
                }
            });
        });
    }

    fn show_news(&mut self, posts: Vec<news::Post>) {
        if !self.state.settings.show_news {
            return;
        }
        self.state.news = posts.iter().map(news::Post::to_item).collect();
        self.render();
    }

    fn toggle_news(&mut self) {
        self.state.settings.show_news = !self.state.settings.show_news;
        self.save();
        if self.state.settings.show_news {
            self.load_news();
        } else {
            self.state.news.clear();
        }
        self.render();
    }

    fn show_avatars(&mut self, pictures: Vec<(u64, avatars::Pixels)>) {
        if pictures.is_empty() {
            return;
        }
        for (id, pixels) in pictures {
            self.state.avatars.insert(id, pixels.to_image());
        }
        self.render();
    }

    // ── Servers ─────────────────────────────────────────

    fn toggle_region(&mut self, code: &str) {
        let mut selected = self.state.selected();
        if !selected.remove(code) {
            selected.insert(code.to_owned());
        }
        self.state.settings.selected = Catalog::get().sanitize(&selected);
        self.state.servers_note = None;
        self.save();
        self.render();
    }

    fn undo(&mut self) {
        if let Some(applied) = self.state.status().allowed {
            self.state.settings.selected = Catalog::get().sanitize(&applied);
        }
        if let Some(last) = self.state.settings.last_apply {
            self.state.settings.strict = last.strict;
        }
        self.state.servers_note = None;
        self.save();
        self.render();
    }

    fn apply(&mut self) {
        if self.state.busy {
            return;
        }
        let Some(plan) = Plan::new(&self.state.settings.selected, self.state.settings.strict, Catalog::get()) else {
            return;
        };
        self.state.busy = true;
        self.state.servers_note = None;
        self.render();
        let exes = self.state.exes.clone();
        let cache = paths().ranges_cache();
        spawn("apply", move || {
            let result = engine::apply(&plan, &exes, &cache);
            // While the game runs, Windows Firewall refuses every new rule, from any program (its
            // log shows "Error Code: 2" for each), and accepts them again once the game is closed.
            let game_running = cfg!(windows)
                && matches!(result, Err(EngineError::Firewall(_)))
                && myc_platform::process::game_running();
            post(move |a| a.applied(&plan, result, game_running));
        });
    }

    fn applied(&mut self, plan: &Plan, result: Result<LastApply, EngineError>, game_running: bool) {
        if let Some(last) = engine::last_apply(plan, &result) {
            self.state.settings.last_apply = Some(last);
        }
        match result {
            Ok(_) => {
                log::info!("applied {:?}", self.state.settings.selected);
                self.state.servers_note = Some(Msg::new("restart_hint", 1));
            }
            Err(e) => {
                log::warn!("apply failed{}: {e}", if game_running { " while the game runs" } else { "" });
                let kind = if e == EngineError::Cancelled { 0 } else { 3 };
                let key = if game_running { "err_firewall_game" } else { e.text_key() };
                self.state.servers_note = Some(Msg::new(key, kind));
            }
        }
        self.save();
        self.finish_change();
    }

    fn disable(&mut self) {
        if self.state.busy {
            return;
        }
        self.state.busy = true;
        self.state.servers_note = None;
        self.render();
        spawn("disable", || {
            let result = engine::disable();
            post(move |a| {
                match result {
                    Ok(()) => {
                        log::info!("disabled");
                        a.state.settings.last_apply = None;
                        a.save();
                    }
                    Err(e) => {
                        log::warn!("disable failed: {e}");
                        let kind = if e == EngineError::Cancelled { 0 } else { 3 };
                        a.state.servers_note = Some(Msg::new(e.text_key(), kind));
                    }
                }
                a.finish_change();
            });
        });
    }

    /// After a change: reads the system state again, then leaves the busy state.
    fn finish_change(&mut self) {
        self.change_gen += 1;
        let generation = self.change_gen;
        spawn("observe", move || {
            let observed = engine::observe();
            post(move |a| {
                if generation == a.change_gen {
                    a.state.observed = Some(observed);
                    a.state.busy = false;
                    a.render();
                }
            });
        });
    }

    // ── Misc ────────────────────────────────────────────

    fn reset_hosts(&mut self) {
        if self.state.busy {
            return;
        }
        self.state.busy = true;
        self.state.hosts_note = None;
        self.render();
        spawn("reset-hosts", || {
            let result = engine::reset_hosts();
            post(move |a| {
                match result {
                    Ok(()) => {
                        a.state.settings.last_apply = None;
                        a.save();
                        a.state.hosts_note = Some(Msg::new("reset_done", 1));
                    }
                    Err(e) => {
                        log::warn!("reset failed: {e}");
                        a.state.hosts_note =
                            Some(Msg::new(e.text_key(), if e == EngineError::Cancelled { 0 } else { 3 }));
                    }
                }
                a.finish_change();
            });
        });
    }

    /// Adds images to the library's Custom tab.
    fn add_splash(&mut self) {
        let tx = self.state.tx();
        let (title, filter) = (tx.get("splash_pick").to_owned(), tx.get("images").to_owned());
        spawn("splash", move || {
            let Some(files) =
                rfd::FileDialog::new().set_title(&title).add_filter(&filter, &splash::EXTENSIONS).pick_files()
            else {
                return;
            };
            post(move |a| a.game_files.add(files));
        });
    }

    /// Downloads new official splash screens from GitHub.
    fn refresh_presets(&mut self) {
        if std::mem::replace(&mut self.jobs.presets, true) {
            return;
        }
        self.state.presets_fetch = PresetFetch::Checking;
        self.render();
        let dir = paths().splash_presets();
        spawn("splash-presets", move || {
            let mut presets = myc_core::splashes::Presets::load(&dir);
            // The library shows how far it got, and the images as they arrive.
            let progress = |p: myc_core::splashes::Progress| {
                post(move |a| {
                    a.state.presets_fetch = PresetFetch::Downloading { done: p.done, total: p.total };
                    if p.saved {
                        a.game_files.presets_changed();
                    }
                    a.render();
                });
            };
            let changed = presets.refresh(progress).unwrap_or_else(|e| {
                log::info!("splash presets: {e}");
                false
            });
            post(move |a| {
                a.jobs.presets = false;
                a.state.presets_fetch = PresetFetch::Idle;
                if changed {
                    a.game_files.presets_changed();
                }
                a.render();
            });
        });
    }

    fn pick_splash(&mut self, id: String) {
        self.game_files.pick(id);
    }

    fn remove_splash(&mut self, id: String) {
        self.game_files.remove(id);
    }

    fn toggle_trailer(&mut self) {
        if self.state.install.is_none() {
            self.state.game_note = Some(Msg::new("need_folder", 2));
            self.render();
            return;
        }
        self.game_files.set_trailer(self.state.trailer != Trailer::Skipped);
    }

    /// What the game-files worker did: your choices (saved), what's in the game folder, the
    /// splash screens to pick from, and a note when something happened.
    fn game_files_report(&mut self, r: Report) {
        let s = &mut self.state.settings;
        let c = r.choices;
        if (&s.splash, &s.splash_written, s.skip_trailer, s.takeover)
            != (&c.splash, &c.splash_written, c.skip_trailer, c.takeover)
        {
            (s.splash, s.splash_written, s.skip_trailer, s.takeover) =
                (c.splash, c.splash_written, c.skip_trailer, c.takeover);
            self.save();
        }
        self.state.trailer = r.trailer;
        if let Some(tiles) = r.tiles {
            self.state.set_splash_tiles(tiles);
        }
        match r.event {
            Some(Event::PutBack { splash, trailer }) => {
                let key = match (splash, trailer) {
                    (true, true) => "kept_both",
                    (true, false) => "kept_splash",
                    _ => "kept_trailer",
                };
                self.state.game_note = Some(Msg::new(key, 1));
            }
            Some(Event::NeedFolder) => self.state.game_note = Some(Msg::new("need_folder", 2)),
            Some(Event::TrailerMissing) => self.state.game_note = Some(Msg::new("trailer_missing", 2)),
            Some(Event::BadImage) => self.state.game_note = Some(Msg::new("splash_err", 3)),
            Some(Event::FileError) => self.state.game_note = Some(Msg::new("file_err", 3)),
            // A change you made went through: an older note no longer applies.
            None if !r.from_check => self.state.game_note = None,
            None => {}
        }
        self.render();
    }

    // ── Options ─────────────────────────────────────────

    fn toggle_start(&mut self) {
        let want = !self.state.settings.start_with_system;
        self.state.settings.start_with_system = want;
        self.save();
        self.render();
        spawn("autostart", move || {
            if let Err(e) = autostart::set(want) {
                log::warn!("autostart: {e}");
                post(move |a| {
                    a.state.settings.start_with_system = !want;
                    a.save();
                    a.render();
                });
            }
        });
    }

    fn change_folder(&mut self) {
        let title = self.state.tx().get("folder_pick").to_owned();
        spawn("folder", move || {
            let Some(folder) = rfd::FileDialog::new().set_title(&title).pick_folder() else { return };
            let root = game::install_root(&folder).or_else(|| {
                // A parent folder (a library or launcher folder) is fine too.
                game::find_exes(&folder).first().and_then(|exe| game::install_root(exe))
            });
            post(move |a| {
                a.state.folder_pick_bad = root.is_none();
                if let Some(root) = root {
                    a.state.settings.game_folder = Some(root.clone());
                    a.save();
                    a.state.exes = game::find_exes(&root);
                    a.game_files.set_folder(Some(root.clone()));
                    a.state.install = Some(root);
                    a.state.folder = FolderState::Chosen;
                    a.state.game_note = None;
                }
                a.render();
            });
        });
    }

    // ── About and updates ───────────────────────────────

    fn check_updates(&mut self, by_user: bool) {
        if self.state.checking
            || matches!(self.state.update_phase, UpdatePhase::Downloading(_) | UpdatePhase::Restarting)
        {
            return;
        }
        self.state.checking = by_user;
        self.state.up_to_date = false;
        self.state.update_note = None;
        self.render();
        spawn("update-check", move || {
            let result = update::fetch_releases().map(|releases| {
                let current = semver::Version::parse(myc_core::VERSION).ok()?;
                update::newest_update(&releases, &current).cloned()
            });
            post(move |a| {
                a.state.checking = false;
                match result {
                    Ok(newest) => {
                        a.state.up_to_date = by_user && newest.is_none();
                        a.state.update = newest.clone();
                        if let Some(release) = newest {
                            a.found_update(release);
                        }
                    }
                    Err(e) => {
                        log::info!("update check: {e}");
                        if by_user {
                            a.state.update_note = Some(Msg::new("update_err", 3));
                        }
                    }
                }
                a.render();
            });
        });
    }

    /// A check found a newer version: download it, unless it is already waiting.
    fn found_update(&mut self, release: update::Release) {
        if self.state.staged.as_ref().is_some_and(|s| s.version >= release.version) {
            self.state.update_phase = UpdatePhase::Ready;
        } else if updater::can_self_update(&release) {
            self.download_update(release);
        } else if updater::target().is_some() {
            // This copy updates itself, but the release has no download for it yet: GitHub shows a
            // release as soon as it's published, and its build attaches the files some 20 minutes
            // later. Nothing shows until they're there; look again in 10 minutes.
            log::info!("version {} has no download for this system yet", release.version);
            self.update_retry.start(TimerMode::SingleShot, Duration::from_secs(600), || {
                later(|a| a.check_updates(false));
            });
        } else if self.state.staged.is_none() {
            self.state.update_phase = UpdatePhase::Manual;
        }
    }

    /// Downloads a new version in the background, trying a few times before giving up until the
    /// next check.
    fn download_update(&mut self, release: update::Release) {
        if matches!(self.state.update_phase, UpdatePhase::Downloading(_) | UpdatePhase::Restarting) {
            return;
        }
        log::info!("downloading version {}", release.version);
        self.state.update_phase = UpdatePhase::Downloading(0.0);
        self.render();
        spawn("update-download", move || {
            let mut result = Err(Failure::Network);
            for (attempt, pause) in [0u64, 20, 90].into_iter().enumerate() {
                if pause > 0 {
                    std::thread::sleep(Duration::from_secs(pause));
                }
                let mut last = 0.0f32;
                result = updater::stage(&release, &mut |p| {
                    if p - last >= 0.01 || p >= 1.0 || p < last {
                        last = p;
                        post(move |a| {
                            if matches!(a.state.update_phase, UpdatePhase::Downloading(_)) {
                                a.state.update_phase = UpdatePhase::Downloading(p);
                                a.render();
                            }
                        });
                    }
                });
                match &result {
                    Ok(_) => break,
                    // Saving it failed: trying again won't help.
                    Err(Failure::Disk) => break,
                    Err(why) => log::info!("update download, try {}: {why:?}", attempt + 1),
                }
            }
            post(move |a| a.update_downloaded(result));
        });
    }

    fn update_downloaded(&mut self, result: Result<Staged, Failure>) {
        match result {
            Ok(staged) => {
                log::info!("version {} is downloaded; it installs at the next restart", staged.version);
                self.state.staged = Some(staged);
                self.state.update_phase = UpdatePhase::Ready;
            }
            Err(why) => {
                log::warn!("the update couldn't be downloaded ({why:?}); trying again at the next check");
                // An earlier download still waiting stays on offer.
                self.state.update_phase =
                    if self.state.staged.is_some() { UpdatePhase::Ready } else { UpdatePhase::Failed(why) };
            }
        }
        self.render();
    }

    fn retry_update(&mut self) {
        match self.state.update.clone() {
            Some(release) => self.download_update(release),
            None => self.check_updates(true),
        }
    }

    fn close_banner(&mut self) {
        self.state.banner_closed = self.state.staged.as_ref().map(|s| s.version.clone());
        self.render();
    }

    /// Restart now: install the downloaded version and start it.
    fn restart_update(&mut self) {
        let Some(staged) = self.state.staged.clone() else { return };
        if self.state.update_phase == UpdatePhase::Restarting {
            return;
        }
        log::info!("restarting to install version {}", staged.version);
        self.state.update_phase = UpdatePhase::Restarting;
        self.render();
        // A moment for "Restarting…" to show before the window closes.
        Timer::single_shot(Duration::from_millis(700), move || {
            spawn("update-install", move || {
                let result = updater::install(&staged, When::Restart);
                post(move |a| a.after_install(result));
            });
        });
    }

    fn after_install(&mut self, result: Result<Installed, Failure>) {
        match result {
            Ok(Installed::InstallerRunning | Installed::Done) => self.exit(),
            Ok(Installed::Restart(path)) => {
                // The new version becomes the one running copy.
                self.instance = None;
                match std::process::Command::new(&path).arg("--updated").spawn() {
                    Ok(_) => self.exit(),
                    Err(e) => {
                        log::warn!("couldn't start the new version: {e}");
                        self.state.update_phase = UpdatePhase::Failed(Failure::Disk);
                        self.render();
                    }
                }
            }
            Err(why) => {
                self.state.staged = updater::staged();
                self.state.update_phase = UpdatePhase::Failed(why);
                self.render();
            }
        }
    }

    /// The release's page, or the list of releases.
    fn release_page(&self) -> String {
        self.state
            .update
            .as_ref()
            .map(|r| r.page_url.clone())
            .unwrap_or_else(|| format!("{}/releases", myc_core::REPO_URL))
    }

    /// The tray's update item: Restart to update, or the page of a version this copy can't install.
    fn tray_update(&mut self) {
        match self.state.update_phase {
            UpdatePhase::Ready => self.restart_update(),
            UpdatePhase::Manual => open_url(&self.release_page()),
            _ => {
                self.show_window();
                self.ui.set_view(3);
            }
        }
    }

    // ── Window and tray ─────────────────────────────────

    /// Windows rounds the window itself. On Linux the app does, where its corners can be see-through.
    fn round_corners(&self) {
        self.ui.global::<Theme>().set_window_rounded(self.see_through && corners::blended());
    }

    fn show_window(&mut self) {
        self.round_corners();
        if let Err(e) = self.ui.show() {
            log::error!("couldn't show the window: {e}");
            return;
        }
        use slint::winit_030::WinitWindowAccessor;
        self.ui.window().with_winit_window(|w| {
            w.set_minimized(false);
            w.focus_window();
        });
        #[cfg(windows)]
        hook_session_end();
    }

    /// A Linux desktop takes over the mouse when a drag of the window starts, so the button's release never gets here:
    /// Slint would take the title bar as still pressed, and send it every later click. (On Windows winit sends the
    /// release.)
    #[cfg(target_os = "linux")]
    fn release_after_drag(&self) {
        use slint::platform::WindowEvent::PointerExited;
        use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};

        let ui = self.ui.as_weak();
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(ui) = ui.upgrade() {
                ui.window().dispatch_event(PointerExited);
            }
        });
        // Until the next click Slint also ignores the pointer leaving the window, as if something were being dragged
        // out of it, and what was under the pointer would stay highlighted.
        let mut held = true;
        self.ui.window().on_winit_window_event(move |window, event| {
            match event {
                WindowEvent::MouseInput { .. } => held = false,
                WindowEvent::CursorLeft { .. } if held => window.dispatch_event(PointerExited),
                _ => {}
            }
            EventResult::Propagate
        });
    }

    fn to_tray_allowed(&self) -> bool {
        self.state.settings.minimize_to_tray && self.tray.is_some()
    }

    /// Minimize always goes to the taskbar; closing is what hides the window in the tray.
    fn minimize(&mut self) {
        self.ui.set_popover_open(false);
        use slint::winit_030::WinitWindowAccessor;
        self.ui.window().with_winit_window(|w| w.set_minimized(true));
    }

    fn close(&mut self) {
        self.ui.set_popover_open(false);
        if self.to_tray_allowed() {
            let _ = self.ui.hide();
        } else {
            self.quit();
        }
    }

    /// Quit, from the tray or the window: a downloaded update is installed on the way out.
    fn quit(&mut self) {
        if self.state.update_phase != UpdatePhase::Restarting
            && let Some(staged) = self.state.staged.take()
        {
            match updater::install(&staged, When::Quit) {
                Ok(_) => log::info!("installing version {} as the app quits", staged.version),
                Err(why) => log::warn!("couldn't install version {} as the app quits ({why:?})", staged.version),
            }
        }
        self.exit();
    }

    /// Closes the app, installing nothing.
    fn exit(&mut self) {
        // A match still going when the app closes (Windows shutting down, say) is kept.
        for c in self.tracker.finish() {
            self.connection_ended(c);
        }
        self.save();
        self.timers.clear();
        self.sniffer = None;
        if let Some(f) = &self.flyout {
            let _ = f.hide();
        }
        let _ = self.ui.hide();
        self.tray = None;
        let _ = slint::quit_event_loop();
    }

    fn tray_clicked(&mut self) {
        if self.flyout.is_none() {
            self.show_window();
            return;
        }
        // A click that just closed the flyout (focus moved to the tray) shouldn't reopen it.
        if self.flyout_hidden_at.is_some_and(|t| t.elapsed() < Duration::from_millis(350)) {
            return;
        }
        let Some(flyout) = &self.flyout else { return };
        if flyout.window().is_visible() {
            self.hide_flyout();
            return;
        }
        self.place_flyout();
        if let Some(flyout) = &self.flyout {
            let _ = flyout.show();
        }
        self.place_flyout();
        if let Some(flyout) = &self.flyout {
            use slint::winit_030::WinitWindowAccessor;
            flyout.window().with_winit_window(|w| w.focus_window());
        }
        #[cfg(windows)]
        hook_session_end();
    }

    fn hide_flyout(&mut self) {
        if let Some(f) = &self.flyout
            && f.window().is_visible()
        {
            let _ = f.hide();
            self.flyout_hidden_at = Some(Instant::now());
        }
    }

    #[cfg(windows)]
    fn place_flyout(&self) {
        let Some(flyout) = &self.flyout else { return };
        let Some(((cx, cy), (l, t, r, b))) = myc_platform::windows::cursor_and_work_area() else { return };
        let size = flyout.window().size();
        let gap = (12.0 * flyout.window().scale_factor()).round() as i32;
        let (w, h) = (size.width as i32, size.height as i32);
        let x = if cx < l {
            l + gap
        } else if cx >= r {
            r - w - gap
        } else {
            (cx - w / 2).clamp(l + gap, (r - w - gap).max(l))
        };
        let y = if cy >= b {
            b - h - gap
        } else if cy < t {
            t + gap
        } else {
            (cy - h / 2).clamp(t + gap, (b - h - gap).max(t))
        };
        flyout.window().set_position(slint::PhysicalPosition::new(x, y));
    }

    #[cfg(not(windows))]
    fn place_flyout(&self) {}

    // ── Rendering ───────────────────────────────────────

    fn apply_theme(&self) {
        view::theme(self.ui.global::<Theme>(), &self.state);
        if let Some(f) = &self.flyout {
            view::theme(f.global::<Theme>(), &self.state);
        }
    }

    fn render_texts(&mut self) {
        let shown = (self.state.lang(), self.state.alt_letterforms());
        if self.shown_lang == Some(shown) {
            return;
        }
        self.shown_lang = Some(shown);
        view::texts(self.ui.global::<T>(), &self.state);
        view::font(self.ui.global::<Theme>(), &self.state);
        self.ui.set_text_epoch(self.ui.get_text_epoch().wrapping_add(1));
        if let Some(f) = &self.flyout {
            view::texts(f.global::<T>(), &self.state);
            view::font(f.global::<Theme>(), &self.state);
        }
        view::window_lists(&self.ui, &self.state);
    }

    fn sync_groups(&mut self) {
        let groups = self.state.groups();
        if self.group_rows.len() != groups.len() {
            self.group_rows.clear();
            let built: Vec<RegionGroup> = groups
                .into_iter()
                .map(|(name, count, rows)| {
                    let model = Rc::new(VecModel::from(rows));
                    self.group_rows.push(model.clone());
                    RegionGroup { name, count, regions: ModelRc::from(model) }
                })
                .collect();
            self.groups.set_vec(built);
            return;
        }
        for (i, (name, count, rows)) in groups.into_iter().enumerate() {
            if let Some(g) = self.groups.row_data(i)
                && (g.name != name || g.count != count)
            {
                self.groups.set_row_data(i, RegionGroup { name, count, regions: g.regions.clone() });
            }
            let model = &self.group_rows[i];
            if model.row_count() != rows.len() {
                model.set_vec(rows);
                continue;
            }
            for (j, row) in rows.into_iter().enumerate() {
                if model.row_data(j).as_ref() != Some(&row) {
                    model.set_row_data(j, row);
                }
            }
        }
    }

    fn render(&mut self) {
        self.render_texts();
        self.sync_groups();
        view::window(&self.ui, &self.state, &self.build);
        if let Some(f) = &self.flyout {
            view::flyout(f, &self.state);
        }
        if let Some(t) = &self.tray {
            view::tray(t, &self.state);
        }
    }
}

/// Quits for real when Windows ends the session or an installer (through the Restart Manager)
/// closes the app to update it; closing the window would only hide it in the tray.
#[cfg(windows)]
fn hook_session_end() {
    myc_platform::windows::on_session_end(Box::new(|| {
        log::info!("Windows is closing the app (sign-out, shutdown or an update)");
        if with_app(App::exit).is_none() {
            let _ = slint::quit_event_loop();
        }
    }));
}

/// Right-click on the tray icon opens the same flyout as left-click. Slint creates its tray
/// window on its own schedule, so this retries for a few seconds.
#[cfg(windows)]
fn hook_tray_right_click(attempt: u32) {
    if myc_platform::windows::tray_right_click_opens_flyout() {
        return;
    }
    if attempt >= 20 {
        log::warn!("tray: right-click keeps the native menu");
        return;
    }
    Timer::single_shot(Duration::from_millis(250), move || hook_tray_right_click(attempt + 1));
}

fn repeat(interval: Duration, f: fn(&mut App)) -> Timer {
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, interval, move || {
        with_app(f);
    });
    timer
}

fn open_url(url: &str) {
    if !url.starts_with("https://") {
        return;
    }
    if let Err(e) = open::that_detached(url) {
        log::warn!("couldn't open {url}: {e}");
    }
}

/// DNS answers for the latency probes, kept for ten minutes.
fn resolve_cached(name: &str, servers: &[IpAddr]) -> Option<Ipv4Addr> {
    static CACHE: OnceLock<Mutex<HashMap<String, (Ipv4Addr, Instant)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    if let Some((ip, at)) = cache.lock().ok()?.get(name)
        && at.elapsed() < Duration::from_secs(600)
    {
        return Some(*ip);
    }
    let ip = dns::resolve(name, servers, Duration::from_millis(1500)).first().copied()?;
    cache.lock().ok()?.insert(name.to_owned(), (ip, Instant::now()));
    Some(ip)
}
