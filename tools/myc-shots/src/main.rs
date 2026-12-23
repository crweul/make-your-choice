//! Renders the Make Your Choice window to PNG files without opening anything on screen.
//!
//! Uses Slint's software renderer with an in-memory window and a sample state, through the same
//! code the app uses to fill the window. Nothing touches the system: no hosts file, no firewall,
//! no network (except for the official splash art when `MYC_SHOTS_SPLASH` is set, and the
//! news from Steam when `MYC_SHOTS_NEWS` is).
//!
//! `cargo run -p myc-shots -- <output folder> [promo background]`
//!
//! Also draws the README's screenshots (`readme/`), promo art (`promo.png`) and download buttons;
//! see [`readme`], [`desktop`] and [`promo`]. With `MYC_SHOTS_README` set, it draws only those.

mod desktop;
mod promo;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

use chrono::{DateTime, FixedOffset, TimeZone};
use myc_app::avatars::Pixels;
use myc_app::gamefiles::{Kind, Tile};
use myc_app::model::{BuildInfo, CurrentMatch, FolderState, PresetFetch, State, UpdatePhase};
use myc_app::news::Post;
use myc_app::updater::{Failure, Staged};
use myc_app::{AppWindow, T, Theme, TrayFlyout, view};
use myc_core::credits::Person as GhPerson;
use myc_core::dbq::Queue;
use myc_core::game::Trailer;
use myc_core::hosts;
use myc_core::i18n::Lang;
use myc_core::matches::{Check, History, Record};
use myc_core::news::{Article, News};
use myc_core::plan::{Firewall, LastApply, Observed, Plan};
use myc_core::regions::Catalog;
use myc_core::settings::{Design as DesignMode, GAME_SPLASH, Settings, Theme as ThemeMode};
use myc_core::splashes::{Preset, Presets};
use myc_core::update::{Release, Version};
use myc_platform::appearance::{AccentShades, Appearance};
use slint::ComponentHandle;
use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType};
use slint::platform::{Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent};

const SCALE: f32 = 2.0;

/// The previews' clock: Monday, Mar 1, 2027, 5:35 PM in UTC+1.
fn shot_now() -> DateTime<FixedOffset> {
    FixedOffset::east_opt(3600).and_then(|tz| tz.with_ymd_and_hms(2027, 3, 1, 17, 35, 0).single()).expect("time")
}

/// A time on the previews' day, or `days_ago` days before it.
fn shot_unix(days_ago: u64, hour: u32, minute: u32) -> u64 {
    let day = shot_now().date_naive() - chrono::Days::new(days_ago);
    let t = day.and_hms_opt(hour, minute, 0).and_then(|t| t.and_local_timezone(shot_now().timezone()).single());
    u64::try_from(t.expect("time").timestamp()).expect("after 1970")
}

/// A few evenings of matches, like the mockup's.
fn sample_history() -> History {
    let mut h = History::default();
    let rec = |(d, hh, mm), mins: u32, ip: [u8; 4], region: Option<&str>, ping: Option<u32>, check| Record {
        start: shot_unix(d, hh, mm),
        secs: mins * 60,
        server: Ipv4Addr::from(ip),
        region: region.map(str::to_owned),
        ping,
        check,
    };
    for r in [
        rec((0, 17, 0), 17, [3, 120, 18, 4], Some("eu-central-1"), Some(29), Check::Yours),
        rec((0, 16, 31), 22, [3, 120, 18, 9], Some("eu-central-1"), Some(31), Check::Yours),
        rec((0, 16, 7), 9, [18, 130, 2, 7], Some("eu-west-2"), Some(14), Check::Yours),
        rec((1, 20, 49), 14, [3, 80, 1, 1], Some("us-east-1"), Some(88), Check::NotYours),
        rec((1, 20, 11), 31, [3, 120, 18, 4], Some("eu-central-1"), Some(30), Check::Yours),
        rec((1, 19, 40), 12, [52, 16, 0, 3], Some("eu-west-1"), Some(24), Check::LockOff),
        rec((2, 18, 24), 18, [54, 115, 203, 219], None, None, Check::Unknown),
        rec((2, 17, 56), 26, [3, 120, 18, 4], Some("eu-central-1"), Some(32), Check::Yours),
        rec((3, 19, 19), 19, [3, 120, 18, 4], Some("eu-central-1"), Some(30), Check::Yours),
        rec((3, 18, 53), 21, [18, 130, 2, 7], Some("eu-west-2"), Some(15), Check::Yours),
    ] {
        h.add(r);
    }
    h
}

struct Headless {
    windows: RefCell<Vec<Rc<MinimalSoftwareWindow>>>,
    clock: Cell<Duration>,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        w.window().dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: SCALE });
        self.windows.borrow_mut().push(w.clone());
        Ok(w)
    }

    fn duration_since_start(&self) -> Duration {
        self.clock.get()
    }
}

thread_local! {
    static PLATFORM: RefCell<Option<Rc<Headless>>> = const { RefCell::new(None) };
}

struct Shared(Rc<Headless>);

impl Platform for Shared {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        self.0.create_window_adapter()
    }
    fn duration_since_start(&self) -> Duration {
        self.0.duration_since_start()
    }
}

fn platform() -> Rc<Headless> {
    PLATFORM.with(|p| p.borrow().clone()).expect("platform")
}

/// Lets animations finish (switch knobs, fades) before a picture is taken.
fn settle() {
    let p = platform();
    for _ in 0..8 {
        p.clock.set(p.clock.get() + Duration::from_millis(250));
        slint::platform::update_timers_and_animations();
    }
}

fn snapshot(window: &MinimalSoftwareWindow, out: &Path) {
    settle();
    let size = window.window().size();
    let (w, h) = (size.width as usize, size.height as usize);
    let mut buf = vec![PremultipliedRgbaColor::default(); w * h];
    // Two frames, as the app draws them: a page that a `changed` callback opens is made while the
    // first one is drawn, and its layout settles only by the second.
    for _ in 0..2 {
        window.request_redraw();
        window.draw_if_needed(|r| {
            r.render(&mut buf, w);
        });
        settle();
    }
    let mut img = image::RgbaImage::new(w as u32, h as u32);
    for (px, c) in img.pixels_mut().zip(buf.iter()) {
        let a = c.alpha;
        let un =
            |v: u8| if a == 0 { 0 } else { ((u16::from(v) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8 };
        *px = image::Rgba([un(c.red), un(c.green), un(c.blue), a]);
    }
    img.save(out).unwrap_or_else(|e| panic!("save {}: {e}", out.display()));
    println!("wrote {}", out.display());
}

/// The design language and theme of a set of renders.
#[derive(Clone, Copy)]
struct Look {
    dark: bool,
    design: DesignMode,
}

/// Windows 11's default accent and its shades, as the system reports them.
const WINDOWS_BLUE: [u8; 3] = [0x00, 0x78, 0xd4];
const WINDOWS_BLUE_SHADES: AccentShades = AccentShades {
    dark1: [0x00, 0x5f, 0xb8],
    dark2: [0x00, 0x3e, 0x92],
    light2: [0x60, 0xcd, 0xff],
    light3: [0x99, 0xeb, 0xff],
};

fn sample_state(lang: Option<Lang>, look: Look) -> State {
    let settings = Settings {
        selected: vec!["eu-west-2".into(), "eu-central-1".into()],
        language: lang,
        theme: if look.dark { ThemeMode::Dark } else { ThemeMode::Light },
        design: look.design,
        last_apply: Some(LastApply { strict: true, game_found: true }),
        ..Settings::default()
    };
    // WinUI's renders show Windows with its default accent; Adwaita's show no system accent.
    let appearance = if look.design == DesignMode::Winui {
        Appearance { dark: look.dark, accent: Some(WINDOWS_BLUE), shades: Some(WINDOWS_BLUE_SHADES) }
    } else {
        Appearance { dark: look.dark, accent: None, shades: None }
    };
    let mut s = State::new(settings, Some(Lang::En), appearance);

    let catalog = Catalog::get();
    let plan = Plan::new(&s.settings.selected, true, catalog).expect("plan");
    let text = hosts::write_block("", Some(&plan.hosts_block(catalog)), &catalog.managed_hosts(), "\n");
    s.observed = Some(Observed {
        hosts: hosts::read_block(&text),
        firewall: Firewall::Present { fingerprint: Some(plan.fingerprint()) },
    });

    let latency = [
        ("eu-west-2", 24),
        ("eu-central-1", 31),
        ("eu-west-1", 38),
        ("us-east-1", 97),
        ("us-east-2", 108),
        ("us-west-1", 162),
        ("us-west-2", 171),
        ("ca-central-1", 104),
        ("sa-east-1", 203),
        ("ap-south-1", 142),
        ("ap-northeast-1", 236),
        ("ap-northeast-2", 251),
        ("ap-east-1", 198),
        ("ap-southeast-1", 172),
        ("ap-southeast-2", 289),
    ];
    s.latency = latency.iter().map(|(c, ms)| ((*c).to_owned(), *ms)).collect();
    let mut online: HashMap<String, bool> = catalog.codes().into_iter().map(|c| (c, true)).collect();
    online.insert("ap-east-1".into(), false);
    online.remove("sa-east-1");
    s.online = Some(online);
    s.current = Some(CurrentMatch {
        server: SocketAddrV4::new(Ipv4Addr::new(3, 120, 18, 4), 7779),
        region: Some("eu-central-1".into()),
        started: shot_unix(0, 17, 23),
    });
    s.history = sample_history();
    s.queue = Some(("eu-central-1".into(), Queue { killer_secs: 624, survivor_secs: 12 }));
    s.install = Some(PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Dead by Daylight"));
    s.folder = FolderState::Auto;
    s.trailer = Trailer::Plays;
    let mut credits = BTreeMap::new();
    credits.insert(
        myc_core::credits::CREATOR_ID,
        GhPerson { id: myc_core::credits::CREATOR_ID, login: "crweul".into(), name: Some("Kaii".into()) },
    );
    s.credits = credits;
    // A stand-in profile picture (the previews never touch the network).
    let picture = image::RgbaImage::from_fn(128, 128, |x, y| {
        let d = ((x as f32 - 64.0).powi(2) + (y as f32 - 52.0).powi(2)).sqrt();
        if d < 26.0 || (y > 84 && (x as f32 - 64.0).abs() < 44.0 - (128 - y) as f32 * 0.3) {
            image::Rgba([236, 228, 245, 255])
        } else {
            image::Rgba([(92 + x / 4) as u8, 64, (140 + y / 4) as u8, 255])
        }
    });
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(picture.as_raw(), 128, 128);
    s.avatars.insert(myc_core::credits::CREATOR_ID, slint::Image::from_rgba8(buffer));
    sample_splashes(&mut s, true);
    s.news = sample_news().iter().map(Post::to_item).collect();
    s
}

/// The sidebar's news. With `MYC_SHOTS_NEWS` set to a folder: the newest announcements on Steam,
/// downloaded into that folder the way the app does. Without it, as many placeholders as the
/// carousel shows at most, and the previews stay offline.
fn sample_news() -> &'static [Post] {
    static POSTS: OnceLock<Vec<Post>> = OnceLock::new();
    POSTS.get_or_init(|| {
        if let Some(dir) = std::env::var_os("MYC_SHOTS_NEWS") {
            let mut news = News::load(&PathBuf::from(dir));
            news.refresh().expect("news from Steam");
            return myc_app::news::posts(&news);
        }
        (0..myc_core::news::COUNT as u32)
            .map(|i| {
                let article = Article {
                    id: (1000 + i).to_string(),
                    title: format!("Post {}", i + 1),
                    // 18 December 2026, 15:00 UTC, and a day earlier for each post.
                    published: 1_797_606_000 - i64::from(i) * 86_400,
                    url: String::new(),
                    image: String::new(),
                };
                let picture = sample_splash(10 + i);
                Post { article, picture }
            })
            .collect()
    })
}

/// A placeholder splash preview (320 × 180): a night sky in a gradient, a moon, a hill line.
/// Stands in for real splash art, which these screenshots don't use.
fn sample_splash(n: u32) -> Pixels {
    let hues = [
        (38, 30, 62),
        (20, 44, 58),
        (62, 26, 30),
        (28, 46, 36),
        (52, 40, 22),
        (40, 28, 56),
        (24, 34, 66),
        (58, 22, 44),
    ];
    let (r, g, b) = hues[n as usize % hues.len()];
    let moon = (60.0 + (n * 53 % 200) as f32, 46.0 + (n * 17 % 40) as f32);
    let img = image::RgbaImage::from_fn(320, 180, |x, y| {
        let (xf, yf) = (x as f32, y as f32);
        let hill = 128.0 + 18.0 * ((xf / 40.0 + n as f32).sin()) + 8.0 * ((xf / 13.0).cos());
        let d = ((xf - moon.0).powi(2) + (yf - moon.1).powi(2)).sqrt();
        let t = yf / 180.0;
        let shade = |c: u32| ((c as f32) * (0.55 + t * 0.9)).min(255.0) as u8;
        if yf > hill {
            image::Rgba([shade(r) / 3, shade(g) / 3, shade(b) / 3, 255])
        } else if d < 16.0 {
            image::Rgba([238, 232, 214, 255])
        } else {
            let glow = (40.0 - d).max(0.0) * 1.4;
            let c = |v: u32| (shade(v) as f32 + glow).min(255.0) as u8;
            image::Rgba([c(r), c(g), c(b), 255])
        }
    });
    Pixels { width: 320, height: 180, rgba: img.into_raw() }
}

/// With `MYC_SHOTS_SPLASH` set to a folder: the official splash art from the creator's
/// dbd-splash repository, downloaded into that folder the way the app does (only what's new or
/// changed), newest first. Without it, `None`: the previews use placeholders and stay offline.
fn official_tiles() -> Option<&'static [Tile]> {
    static TILES: OnceLock<Option<Vec<Tile>>> = OnceLock::new();
    TILES
        .get_or_init(|| {
            let dir = PathBuf::from(std::env::var_os("MYC_SHOTS_SPLASH")?);
            std::fs::create_dir_all(&dir).expect("splash art folder");
            let mut presets = Presets::load(&dir);
            presets.refresh(|_| {}).expect("official splash art");
            let tile = |p: &Preset| {
                let thumb = myc_app::splash::thumbnail(&presets.bytes(&p.id)?)?;
                Some(Tile {
                    id: p.id.clone(),
                    kind: Kind::Preset,
                    name: p.chapter.clone(),
                    same_as: None,
                    thumb: Some(thumb),
                })
            };
            Some(presets.list.iter().filter_map(tile).collect())
        })
        .as_deref()
}

/// The splash screen library with something on every tab: the game's own (named once the
/// repository has it too), the official ones (named after their chapter), three of yours. The
/// official ones are the real ones with `MYC_SHOTS_SPLASH` set (see [`official_tiles`]), the
/// newest as the game's own; else five placeholders, two sharing a chapter.
fn sample_splashes(s: &mut State, official: bool) {
    let tile = |id: &str, kind: Kind, name: &str, n: u32| Tile {
        id: id.into(),
        kind,
        name: name.into(),
        same_as: None,
        thumb: Some(sample_splash(n)),
    };
    let mut tiles = Vec::new();
    match official.then(official_tiles).flatten() {
        Some([newest, older @ ..]) => {
            tiles.push(Tile {
                id: GAME_SPLASH.into(),
                kind: Kind::GameNow,
                same_as: Some(newest.id.clone()),
                ..newest.clone()
            });
            tiles.extend(older.iter().cloned());
        }
        _ => {
            tiles.push(tile(GAME_SPLASH, Kind::GameNow, if official { "Terrifier" } else { "" }, 0));
            if official {
                let names = ["Academia", "All-Kill: Comeback", "Resident Evil: Project W", "Commitment", "Commitment"];
                for (i, name) in names.iter().enumerate() {
                    tiles.push(tile(&format!("p{i}"), Kind::Preset, name, 1 + i as u32));
                }
            }
        }
    }
    for i in 0..3 {
        tiles.push(tile(&format!("y{i}"), Kind::Yours, "", 6 + i));
    }
    s.set_splash_tiles(tiles);
    s.settings.splash = Some("y1".into());
}

fn fill(ui: &AppWindow, s: &State) {
    view::theme(ui.global::<Theme>(), s);
    view::texts(ui.global::<T>(), s);
    view::font(ui.global::<Theme>(), s);
    ui.set_text_epoch(ui.get_text_epoch() + 1);
    view::window_lists(ui, s);
    ui.set_groups(view::groups(s));
    let build = BuildInfo { git: "abc1234", date: "2026-12-18", platform: "Windows 11 (x64)".into() };
    view::window(ui, s, &build);
    view::matches(ui, s, &shot_now());
    view::splash(ui, s);
}

/// The language list in Preferences, open: `languages-<name>.png`. `y` is where the Language row
/// is with the page scrolled down by 360px.
fn languages(ui: &AppWindow, window: &MinimalSoftwareWindow, y: f32, out: &Path) {
    ui.set_view(2);
    settle();
    // The page may still be scrolled: first back to its top.
    for delta_y in [2000.0, -360.0] {
        let position = slint::LogicalPosition::new(560.0, 400.0);
        window.dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y });
        settle();
    }
    let position = slint::LogicalPosition::new(712.0, y);
    let button = PointerEventButton::Left;
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    window.dispatch_event(WindowEvent::PointerExited);
    snapshot(window, out);
    // A click outside the list closes it.
    let position = slint::LogicalPosition::new(300.0, 20.0);
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    window.dispatch_event(WindowEvent::PointerExited);
    settle();
}

/// The main menu, saved as `menu-<name>.png`. In WinUI also its Appearance submenu, which opens
/// while the pointer rests on its item: `menu-appearance-<name>.png`.
fn menu(ui: &AppWindow, window: &MinimalSoftwareWindow, design: DesignMode, out: &Path, name: &str) {
    ui.set_menu_open(true);
    snapshot(window, &out.join(format!("menu-{name}.png")));
    if design == DesignMode::Winui {
        let position = slint::LogicalPosition::new(740.0, 66.0);
        window.dispatch_event(WindowEvent::PointerMoved { position });
        snapshot(window, &out.join(format!("menu-appearance-{name}.png")));
        window.dispatch_event(WindowEvent::PointerExited);
    }
    ui.set_menu_open(false);
}

/// Sizes the window, in logical pixels.
fn resize(window: &MinimalSoftwareWindow, width: f32, height: f32) {
    window.set_size(slint::PhysicalSize::new((width * SCALE) as u32, (height * SCALE) as u32));
}

/// The pages in the smallest window, where the longest texts have the least room:
/// `smallest-<page>-<name>.png`.
fn smallest(ui: &AppWindow, window: &MinimalSoftwareWindow, out: &Path, name: &str) {
    let theme = ui.global::<Theme>();
    resize(window, theme.get_window_min_w(), theme.get_window_min_h());
    for (view, page) in [(0, "servers"), (4, "matches"), (5, "library"), (1, "misc"), (2, "options"), (3, "about")] {
        ui.set_view(view);
        snapshot(window, &out.join(format!("smallest-{page}-{name}.png")));
    }
    ui.set_view(0);
    ui.set_popover_open(true);
    snapshot(window, &out.join(format!("smallest-popover-{name}.png")));
    ui.set_popover_open(false);
    resize(window, 860.0, 640.0);
}

/// The Splash screens view on `tab`.
fn library(ui: &AppWindow, window: &MinimalSoftwareWindow, tab: i32, out: &Path) {
    ui.set_view(5);
    ui.set_library_tab(tab);
    snapshot(window, out);
}

/// A new window, showing `s`.
fn open_window(headless: &Headless, s: &State) -> (AppWindow, Rc<MinimalSoftwareWindow>) {
    let ui = AppWindow::new().expect("window");
    let window = headless.windows.borrow().last().cloned().expect("adapter");
    resize(&window, 860.0, 640.0);
    ui.show().expect("show");
    fill(&ui, s);
    (ui, window)
}

/// The tray flyout, showing `s`.
fn tray(headless: &Headless, s: &State, out: &Path) {
    let flyout = TrayFlyout::new().expect("flyout");
    let window = headless.windows.borrow().last().cloned().expect("adapter");
    view::theme(flyout.global::<Theme>(), s);
    view::texts(flyout.global::<T>(), s);
    view::font(flyout.global::<Theme>(), s);
    view::flyout(&flyout, s);
    flyout.show().expect("show");
    // As tall as its content in each design; on screen, the window follows it by itself.
    let height = if s.winui() { desktop::FLYOUT_HEIGHT } else { 206.0 };
    window.set_size(slint::PhysicalSize::new((296.0 * SCALE) as u32, (height * SCALE) as u32));
    snapshot(&window, out);
    let _ = flyout.hide();
}

/// The README's screenshots, in WinUI and without the news, into `out/readme` under their names in
/// `assets/readme/screenshots`. The promo's Servers view has the news, on its newest post: a new
/// window starts there. The system's accent color in all of them is Slate's.
fn readme(headless: &Headless, out: &Path, backdrop: Option<&Path>) {
    let dir = out.join("readme");
    std::fs::create_dir_all(&dir).expect("output folder");
    let state = |dark, show_news| {
        let mut s = sample_state(None, Look { dark, design: DesignMode::Winui });
        s.settings.show_news = show_news;
        s.appearance.accent = Some(myc_app::accent::SLATE);
        s.appearance.shades = None;
        s
    };
    for (name, view, dark) in [
        ("servers", 0, true),
        ("servers-light", 0, false),
        ("status", 0, true),
        ("matches", 4, true),
        ("splash-art", 5, true),
        ("misc", 1, true),
        ("options", 2, true),
    ] {
        let (ui, window) = open_window(headless, &state(dark, false));
        ui.set_view(view);
        // A new window switches to WinUI in its first frame, which closes the status menu.
        settle();
        ui.set_popover_open(name == "status");
        snapshot(&window, &dir.join(format!("{name}.png")));
        let _ = ui.hide();
    }
    tray(headless, &state(true, false), &out.join(desktop::FLYOUT));
    desktop::render(out, backdrop, &dir.join("tray.png"));

    let (ui, window) = open_window(headless, &state(true, true));
    snapshot(&window, &out.join(promo::APP));
    let _ = ui.hide();
}

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "target/shots".into()));
    std::fs::create_dir_all(&out).expect("output folder");
    let headless = Rc::new(Headless { windows: RefCell::new(Vec::new()), clock: Cell::new(Duration::ZERO) });
    PLATFORM.with(|p| *p.borrow_mut() = Some(headless.clone()));
    slint::platform::set_platform(Box::new(Shared(headless.clone()))).expect("platform");
    myc_app::fonts::register();

    let backdrop = std::env::args().nth(2).map(PathBuf::from);
    readme(&headless, &out, backdrop.as_deref());
    promo::render(&out, backdrop.as_deref());
    promo::buttons(&out);
    if std::env::var_os("MYC_SHOTS_README").is_some() {
        return;
    }

    // Preferences opens as a dialog over the page before it: Servers.
    let names = [(0, "servers"), (2, "options"), (1, "misc")];
    let looks = [
        (DesignMode::Adwaita, false),
        (DesignMode::Adwaita, true),
        (DesignMode::Winui, false),
        (DesignMode::Winui, true),
    ];
    for (design, dark) in looks {
        let mode = if dark { "dark" } else { "light" };
        let look = Look { dark, design };
        // WinUI's renders go into a folder of their own, under the same names.
        let out = if design == DesignMode::Winui { out.join("winui") } else { out.clone() };
        std::fs::create_dir_all(&out).expect("output folder");
        let s = sample_state(None, look);
        let (ui, window) = open_window(&headless, &s);
        for (view, name) in names {
            ui.set_view(view);
            snapshot(&window, &out.join(format!("{name}-{mode}.png")));
        }

        // Preferences with its Design language row on System, the hint naming the design it stands
        // for (WinUI on Windows, where the renders are made), then the rest of it, scrolled down with
        // the mouse wheel.
        if design == DesignMode::Winui {
            let mut system = sample_state(None, look);
            system.settings.design = DesignMode::System;
            fill(&ui, &system);
            ui.set_view(2);
            snapshot(&window, &out.join(format!("options-system-{mode}.png")));
            fill(&ui, &s);
        }
        ui.set_view(2);
        for step in 1..=3 {
            settle();
            let position = slint::LogicalPosition::new(560.0, 400.0);
            window.dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y: -360.0 });
            snapshot(&window, &out.join(format!("options-scrolled-{step}-{mode}.png")));
        }

        // The header popover, an edit waiting to be applied, an update, and the reset dialog.
        ui.set_view(0);
        ui.set_popover_open(true);
        snapshot(&window, &out.join(format!("popover-{mode}.png")));
        ui.set_popover_open(false);

        // The main menu, then the about dialog with each of its pages.
        menu(&ui, &window, design, &out, mode);
        ui.set_view(3);
        for (page, name) in ["about", "about-contributors", "about-build", "about-licenses"].iter().enumerate() {
            ui.set_about_page(page as i32);
            snapshot(&window, &out.join(format!("{name}-{mode}.png")));
        }
        ui.set_about_page(0);
        ui.set_view(0);

        // A new version: ready (the banner), failed, and one this copy can't install itself.
        for (name, phase) in [
            ("ready", UpdatePhase::Ready),
            ("failed", UpdatePhase::Failed(Failure::Network)),
            ("manual", UpdatePhase::Manual),
        ] {
            let mut s = sample_state(None, look);
            s.update = Some(Release {
                version: Version::new(3, 2, 0),
                tag: "v3.2".into(),
                page_url: String::new(),
                prerelease: false,
                assets: Vec::new(),
            });
            s.update_phase = phase;
            if phase == UpdatePhase::Ready {
                s.staged = Some(Staged::preview(Version::new(3, 2, 0)));
            }
            fill(&ui, &s);
            ui.set_view(0);
            snapshot(&window, &out.join(format!("update-{name}-{mode}.png")));
            ui.set_view(3);
            snapshot(&window, &out.join(format!("about-update-{name}-{mode}.png")));
            ui.set_view(0);
        }
        fill(&ui, &sample_state(None, look));
        // The about dialog fades out first: until it has, its backdrop takes the pointer.
        settle();

        // The news carousel under the pointer: the page dots show and the timer waits; near
        // either edge, that edge darkens under a chevron. Then the next post by a click on the
        // right, back by a click on the left, and on again by the timer.
        // Points in the picture's first fifth, its middle and its last fifth, halfway down it:
        // from the card's left edge and width in each design's sidebar, and its bottom (the same in
        // both). The picture is 16:9, 12px inside the card, over a 32px row.
        let (card_x, card_w) = if design == DesignMode::Winui { (4.0, 252.0) } else { (6.0, 223.0) };
        let (picture_w, row_y) = (card_w - 24.0, 564.0 - 32.0);
        let y = row_y - picture_w * 9.0 / 32.0;
        let at = |share: f32| slint::LogicalPosition::new(card_x + 12.0 + picture_w * share, y);
        let (left, middle, right) = (at(0.1), at(0.5), at(0.9));
        let click = |position| {
            window.dispatch_event(WindowEvent::PointerMoved { position });
            window.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
            window.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
        };
        window.dispatch_event(WindowEvent::PointerMoved { position: middle });
        snapshot(&window, &out.join(format!("news-hover-{mode}.png")));
        window.dispatch_event(WindowEvent::PointerMoved { position: left });
        snapshot(&window, &out.join(format!("news-hover-start-{mode}.png")));
        window.dispatch_event(WindowEvent::PointerMoved { position: right });
        snapshot(&window, &out.join(format!("news-hover-end-{mode}.png")));
        // The row under the pointer, at "Close news": the page indicator at its start, and no
        // chevron (the edges answer only over the picture). The row's middle, 30px in from the
        // card's end.
        let close_at = slint::LogicalPosition::new(card_x + card_w - 30.0, row_y + 16.0);
        window.dispatch_event(WindowEvent::PointerMoved { position: close_at });
        snapshot(&window, &out.join(format!("news-hover-close-{mode}.png")));
        click(right);
        snapshot(&window, &out.join(format!("news-next-{mode}.png")));
        click(left);
        snapshot(&window, &out.join(format!("news-back-{mode}.png")));
        window.dispatch_event(WindowEvent::PointerExited);
        for _ in 0..5 {
            settle();
        }
        window.dispatch_event(WindowEvent::PointerMoved { position: middle });
        snapshot(&window, &out.join(format!("news-timer-{mode}.png")));
        window.dispatch_event(WindowEvent::PointerExited);
        let mut off = sample_state(None, look);
        off.settings.show_news = false;
        fill(&ui, &off);
        snapshot(&window, &out.join(format!("news-off-{mode}.png")));

        let mut edited = sample_state(None, look);
        edited.settings.selected = vec!["eu-west-2".into()];
        edited.current = Some(CurrentMatch {
            server: SocketAddrV4::new(Ipv4Addr::new(3, 80, 1, 1), 7777),
            region: Some("us-east-1".into()),
            started: shot_unix(0, 17, 23),
        });
        edited.servers_note = None;
        fill(&ui, &edited);
        snapshot(&window, &out.join(format!("servers-edited-{mode}.png")));

        let mut off = sample_state(None, look);
        off.observed = Some(Observed { hosts: None, firewall: Firewall::Absent });
        off.settings.last_apply = None;
        off.current = None;
        off.servers_note = None;
        fill(&ui, &off);
        snapshot(&window, &out.join(format!("servers-off-{mode}.png")));

        // Matches: in a match, outside your regions, between matches, selection off, first start.
        ui.set_view(4);
        let matches = {
            let in_match = sample_state(None, look);
            let mut outside = sample_state(None, look);
            outside.current = Some(CurrentMatch {
                server: SocketAddrV4::new(Ipv4Addr::new(3, 80, 1, 1), 7777),
                region: Some("us-east-1".into()),
                started: shot_unix(0, 17, 32),
            });
            let mut between = sample_state(None, look);
            between.current = None;
            between.history.add(Record {
                start: shot_unix(0, 17, 23),
                secs: 24 * 60,
                server: Ipv4Addr::new(3, 120, 18, 4),
                region: Some("eu-central-1".into()),
                ping: Some(31),
                check: Check::Yours,
            });
            let mut off = sample_state(None, look);
            off.observed = Some(Observed { hosts: None, firewall: Firewall::Absent });
            off.settings.last_apply = None;
            off.current = Some(CurrentMatch {
                server: SocketAddrV4::new(Ipv4Addr::new(52, 16, 0, 3), 7781),
                region: Some("eu-west-1".into()),
                started: shot_unix(0, 17, 29),
            });
            let mut empty = sample_state(None, look);
            empty.current = None;
            empty.history = History::default();
            [
                ("in-match", in_match),
                ("outside", outside),
                ("between", between),
                ("selection-off", off),
                ("empty", empty),
            ]
        };
        for (name, s) in &matches {
            fill(&ui, s);
            snapshot(&window, &out.join(format!("matches-{name}-{mode}.png")));
        }
        fill(&ui, &sample_state(None, look));
        ui.set_clear_dialog_open(true);
        snapshot(&window, &out.join(format!("matches-clear-dialog-{mode}.png")));
        ui.set_clear_dialog_open(false);

        fill(&ui, &sample_state(None, look));
        ui.set_view(1);
        ui.set_reset_dialog_open(true);
        snapshot(&window, &out.join(format!("reset-dialog-{mode}.png")));
        ui.set_reset_dialog_open(false);
        for (tab, name) in ["official", "custom"].iter().enumerate() {
            library(&ui, &window, tab as i32, &out.join(format!("library-{name}-{mode}.png")));
        }
        // Hovering one of yours shows the X to remove it.
        ui.set_view(5);
        ui.set_library_tab(1);
        settle();
        window.dispatch_event(WindowEvent::PointerMoved { position: slint::LogicalPosition::new(540.0, 160.0) });
        snapshot(&window, &out.join(format!("library-custom-hover-{mode}.png")));
        window.dispatch_event(WindowEvent::PointerExited);
        // The game's art isn't in the repository yet, and new official art downloads.
        let mut fresh = sample_state(None, look);
        sample_splashes(&mut fresh, false);
        fresh.settings.splash = Some(GAME_SPLASH.into());
        fill(&ui, &fresh);
        library(&ui, &window, 0, &out.join(format!("library-official-fresh-{mode}.png")));
        ui.set_view(1);
        snapshot(&window, &out.join(format!("misc-default-{mode}.png")));
        let mut busy = sample_state(None, look);
        sample_splashes(&mut busy, true);
        busy.presets_fetch = PresetFetch::Checking;
        fill(&ui, &busy);
        library(&ui, &window, 0, &out.join(format!("library-official-checking-{mode}.png")));
        busy.presets_fetch = PresetFetch::Downloading { done: 2, total: 5 };
        fill(&ui, &busy);
        library(&ui, &window, 0, &out.join(format!("library-official-downloading-{mode}.png")));
        // No game folder and nothing downloaded yet.
        let mut empty = sample_state(None, look);
        sample_splashes(&mut empty, false);
        empty.splash_tiles.retain(|(t, _)| t.kind == Kind::Yours);
        empty.presets_fetch = PresetFetch::Downloading { done: 12, total: 69 };
        fill(&ui, &empty);
        library(&ui, &window, 0, &out.join(format!("library-official-first-download-{mode}.png")));
        empty.presets_fetch = PresetFetch::Idle;
        fill(&ui, &empty);
        library(&ui, &window, 0, &out.join(format!("library-official-empty-{mode}.png")));

        // Switching language while the window is open must resize the header pill.
        for lang in [Lang::En, Lang::De] {
            let mut off = sample_state(Some(lang), look);
            off.observed = Some(Observed { hosts: None, firewall: Firewall::Absent });
            off.settings.last_apply = None;
            off.current = None;
            fill(&ui, &off);
            ui.set_view(0);
            snapshot(&window, &out.join(format!("switch-{}-{mode}.png", lang.code())));
        }

        // The language list: at its top, and scrolled to a language in its middle and at its end.
        for (lang, adwaita, winui) in
            [(None, 150.0, 266.0), (Some(Lang::Bg), 162.0, 294.0), (Some(Lang::Zh), 136.0, 266.0)]
        {
            fill(&ui, &sample_state(lang, look));
            let name = lang.map_or("auto", |l| l.code());
            let y = if design == DesignMode::Winui { winui } else { adwaita };
            languages(&ui, &window, y, &out.join(format!("languages-{name}-{mode}.png")));
        }

        // The smallest window in every language. Its layout is the same in both themes.
        if !dark {
            for lang in Lang::ALL {
                fill(&ui, &sample_state(Some(lang), look));
                smallest(&ui, &window, &out, lang.code());
            }
        }

        // Long-text check in other languages.
        for lang in Lang::ALL.into_iter().filter(|l| *l != Lang::En) {
            let s = sample_state(Some(lang), look);
            fill(&ui, &s);
            for (view, name) in names {
                ui.set_view(view);
                snapshot(&window, &out.join(format!("{name}-{}-{mode}.png", lang.code())));
            }
            // The news footer with "Close news" next to the page indicator.
            window.dispatch_event(WindowEvent::PointerMoved { position: middle });
            snapshot(&window, &out.join(format!("news-hover-{}-{mode}.png", lang.code())));
            window.dispatch_event(WindowEvent::PointerExited);
            ui.set_view(4);
            snapshot(&window, &out.join(format!("matches-{}-{mode}.png", lang.code())));
            for (tab, name) in ["official", "custom"].iter().enumerate() {
                library(&ui, &window, tab as i32, &out.join(format!("library-{name}-{}-{mode}.png", lang.code())));
            }
            let mut busy = sample_state(Some(lang), look);
            sample_splashes(&mut busy, true);
            busy.presets_fetch = PresetFetch::Downloading { done: 12, total: 69 };
            fill(&ui, &busy);
            library(&ui, &window, 0, &out.join(format!("library-official-downloading-{}-{mode}.png", lang.code())));
            // The update banner: its title wraps, its buttons follow their text.
            let mut ready = sample_state(Some(lang), look);
            ready.update = Some(Release {
                version: Version::new(3, 2, 0),
                tag: "v3.2".into(),
                page_url: String::new(),
                prerelease: false,
                assets: Vec::new(),
            });
            ready.update_phase = UpdatePhase::Ready;
            ready.staged = Some(Staged::preview(Version::new(3, 2, 0)));
            fill(&ui, &ready);
            ui.set_view(0);
            snapshot(&window, &out.join(format!("update-ready-{}-{mode}.png", lang.code())));
            // The longest header pill: disabled and not in a match.
            let mut off = sample_state(Some(lang), look);
            off.observed = Some(Observed { hosts: None, firewall: Firewall::Absent });
            off.settings.last_apply = None;
            off.current = None;
            fill(&ui, &off);
            ui.set_view(0);
            snapshot(&window, &out.join(format!("servers-off-{}-{mode}.png", lang.code())));
            // Regions that are offline or whose status isn't known: the longest words of that column.
            let mut down = sample_state(Some(lang), look);
            down.current = None;
            down.online = Some(Catalog::get().codes().into_iter().step_by(2).map(|c| (c, false)).collect());
            fill(&ui, &down);
            snapshot(&window, &out.join(format!("servers-offline-{}-{mode}.png", lang.code())));
            // A match on an address Amazon doesn't tie to a region.
            let mut global = sample_state(Some(lang), look);
            global.current = Some(CurrentMatch {
                server: SocketAddrV4::new(Ipv4Addr::new(54, 115, 203, 219), 7786),
                region: None,
                started: shot_unix(0, 17, 23),
            });
            fill(&ui, &global);
            ui.set_popover_open(true);
            snapshot(&window, &out.join(format!("unknown-region-{}-{mode}.png", lang.code())));
            ui.set_popover_open(false);
            menu(&ui, &window, design, &out, &format!("{}-{mode}", lang.code()));
        }

        // Russian with the alternative letterforms.
        let mut alt = sample_state(Some(Lang::Ru), look);
        alt.settings.other_letterforms = true;
        fill(&ui, &alt);
        for (view, name) in names {
            ui.set_view(view);
            snapshot(&window, &out.join(format!("{name}-ru-alt-{mode}.png")));
        }
        let _ = ui.hide();

        tray(&headless, &s, &out.join(format!("tray-{mode}.png")));
    }
}
