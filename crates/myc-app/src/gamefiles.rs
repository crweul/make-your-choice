//! Everything the app changes in the game folder (the splash screen and the launch trailer), done
//! on one background thread, one change at a time.
//!
//! The worker owns your choices and the splash library. Every few seconds it checks the game
//! folder: a game update puts the game's own splash screen and trailer back, and the worker puts
//! your choices back, but never while the game or its Easy Anti-Cheat launcher runs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{SystemTime, UNIX_EPOCH};

use myc_core::game::{self, Legacy, SplashFile, Trailer};
use myc_core::settings::GAME_SPLASH;
use myc_core::splashes::{Library, Presets};

use crate::avatars::Pixels;
use crate::splash;

/// Your choices, as kept in the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choices {
    pub splash: Option<String>,
    pub splash_written: Option<String>,
    pub skip_trailer: Option<bool>,
    /// See `Settings::takeover`.
    pub takeover: u32,
}

/// The takeover of choices made with an older version of the app that this one does.
const TAKEOVER: u32 = 2;

/// Where an image in the library comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The game's splash screen now, first on Official and labeled Current Version: picking it
    /// puts the game's own back.
    GameNow,
    /// From the dbd-splash repository on GitHub (Official), unless it's the game's own now.
    Preset,
    /// Added by you (Custom).
    Yours,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    /// What [`Choices::splash`] holds when this is picked.
    pub id: String,
    pub kind: Kind,
    /// A preset's chapter, and the game's own once the repository has it. Empty when the
    /// repository doesn't name it (yet).
    pub name: String,
    /// The game's own: the official copy of the same image, which isn't shown.
    pub same_as: Option<String>,
    pub thumb: Option<Pixels>,
}

/// What happened, for the note under the Game card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A game update reset the splash screen, the trailer, or both, and they were put back.
    PutBack {
        splash: bool,
        trailer: bool,
    },
    NeedFolder,
    TrailerMissing,
    BadImage,
    FileError,
}

/// Sent to the window after every change and check.
#[derive(Debug, Clone)]
pub struct Report {
    pub choices: Choices,
    pub trailer: Trailer,
    /// The library's images, when they changed.
    pub tiles: Option<Vec<Tile>>,
    pub event: Option<Event>,
    /// From the regular check rather than something you did.
    pub from_check: bool,
}

enum Cmd {
    Folder(Option<PathBuf>),
    Check,
    Pick(String),
    Add(Vec<PathBuf>),
    Remove(String),
    SetTrailer(bool),
    /// The official splash screens were downloaded again.
    PresetsChanged,
}

pub struct GameFiles {
    tx: Sender<Cmd>,
}

impl GameFiles {
    /// Starts the worker. `report` is called on the worker thread.
    pub fn start(
        library: &Path,
        presets: &Path,
        choices: Choices,
        report: impl Fn(Report) + Send + 'static,
    ) -> GameFiles {
        let (tx, rx) = mpsc::channel();
        let (lib_dir, presets_dir) = (library.to_path_buf(), presets.to_path_buf());
        let spawned = std::thread::Builder::new().name("game-files".into()).spawn(move || {
            let worker = Worker {
                root: None,
                lib: Library::load(&lib_dir),
                presets: Presets::load(&presets_dir),
                choices,
                thumbs: HashMap::new(),
                shown: None,
                report: Box::new(report),
            };
            worker.run(rx);
        });
        if let Err(e) = spawned {
            log::error!("couldn't start the game-files worker: {e}");
        }
        GameFiles { tx }
    }

    fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }

    /// The game folder was found, changed or lost.
    pub fn set_folder(&self, root: Option<PathBuf>) {
        self.send(Cmd::Folder(root));
    }

    /// Looks for a game update that reset your choices.
    pub fn check(&self) {
        self.send(Cmd::Check);
    }

    pub fn pick(&self, id: String) {
        self.send(Cmd::Pick(id));
    }

    /// Adds images to the library (Custom).
    pub fn add(&self, files: Vec<PathBuf>) {
        self.send(Cmd::Add(files));
    }

    pub fn remove(&self, id: String) {
        self.send(Cmd::Remove(id));
    }

    pub fn set_trailer(&self, skip: bool) {
        self.send(Cmd::SetTrailer(skip));
    }

    pub fn presets_changed(&self) {
        self.send(Cmd::PresetsChanged);
    }
}

/// A preview from the cache, made on first use.
fn thumb(thumbs: &mut HashMap<String, Pixels>, id: &str, bytes: impl FnOnce() -> Vec<u8>) -> Option<Pixels> {
    if let Some(p) = thumbs.get(id) {
        return Some(p.clone());
    }
    let p = splash::thumbnail(&bytes())?;
    thumbs.insert(id.to_owned(), p.clone());
    Some(p)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

struct Worker {
    root: Option<PathBuf>,
    lib: Library,
    presets: Presets,
    choices: Choices,
    thumbs: HashMap<String, Pixels>,
    /// The tiles last sent, to send them again only when they change.
    shown: Option<Vec<(String, Kind, String)>>,
    report: Box<dyn Fn(Report) + Send>,
}

impl Worker {
    fn run(mut self, rx: Receiver<Cmd>) {
        while let Ok(cmd) = rx.recv() {
            let from_check = matches!(cmd, Cmd::Check | Cmd::Folder(_) | Cmd::PresetsChanged);
            let event = match cmd {
                Cmd::Folder(root) => {
                    self.root = root;
                    self.check()
                }
                Cmd::Check => self.check(),
                Cmd::Pick(id) => self.pick(&id),
                Cmd::Add(files) => self.add(&files),
                Cmd::Remove(id) => self.remove(&id),
                Cmd::SetTrailer(skip) => self.set_trailer(skip),
                Cmd::PresetsChanged => {
                    self.presets = Presets::load(&self.presets.dir());
                    None
                }
            };
            self.send(event, from_check);
        }
    }

    fn send(&mut self, event: Option<Event>, from_check: bool) {
        let trailer = self.root.as_deref().map(game::trailer_state).unwrap_or(Trailer::Missing);
        let tiles = self.tiles();
        let key: Vec<(String, Kind, String)> = tiles.iter().map(|t| (t.id.clone(), t.kind, t.name.clone())).collect();
        let tiles = (self.shown.as_ref() != Some(&key)).then(|| {
            self.shown = Some(key);
            tiles
        });
        (self.report)(Report { choices: self.choices.clone(), trailer, tiles, event, from_check });
    }

    /// The library's images: the game's now; the official ones from GitHub; yours (newest
    /// first). An image shows once.
    fn tiles(&mut self) -> Vec<Tile> {
        let ours = self.choices.splash_written.clone();
        let game_now = self.root.as_deref().and_then(|r| game::game_splash(r, ours.as_deref()));
        let game_now_id = game_now.as_deref().map(game::image_id);
        // Once the repository has the game's own art too, it shows once: as the game's own,
        // named after the chapter.
        let copy = self.presets.list.iter().find(|p| game_now_id.as_deref() == Some(p.id.as_str()));
        let mut tiles = Vec::new();
        if let Some(bytes) = &game_now {
            tiles.push(Tile {
                id: GAME_SPLASH.into(),
                kind: Kind::GameNow,
                name: copy.map(|p| p.chapter.clone()).unwrap_or_default(),
                same_as: copy.map(|p| p.id.clone()),
                thumb: thumb(&mut self.thumbs, game_now_id.as_deref().unwrap_or_default(), || bytes.clone()),
            });
        }
        let presets = self.presets.list.clone();
        let yours: Vec<_> = self.lib.entries.iter().rev().cloned().collect();
        for p in presets.iter().filter(|p| game_now_id.as_deref() != Some(p.id.as_str())) {
            // An image that doesn't open isn't offered.
            let Some(thumb) = thumb(&mut self.thumbs, &p.id, || self.presets.bytes(&p.id).unwrap_or_default()) else {
                continue;
            };
            tiles.push(Tile {
                id: p.id.clone(),
                kind: Kind::Preset,
                name: p.chapter.clone(),
                same_as: None,
                thumb: Some(thumb),
            });
        }
        for e in &yours {
            let thumb = thumb(&mut self.thumbs, &e.id, || self.lib.bytes(&e.id).unwrap_or_default());
            tiles.push(Tile { id: e.id.clone(), kind: Kind::Yours, name: String::new(), same_as: None, thumb });
        }
        tiles
    }

    /// Takes over choices made before and puts your choices back after a game update.
    fn check(&mut self) -> Option<Event> {
        let root = self.root.clone()?;
        self.take_over(&root);

        let trailer_reset = self.choices.skip_trailer == Some(true) && game::trailer_state(&root) == Trailer::Plays;
        let chosen = self.choices.splash.clone().filter(|id| id != GAME_SPLASH);
        let splash_reset =
            chosen.is_some() && game::splash_file(&root, self.choices.splash_written.as_deref()) != SplashFile::Ours;
        if !(trailer_reset || splash_reset) {
            return None;
        }
        if myc_platform::process::game_running() {
            return None; // put back once the game has closed
        }
        let mut put_back = (false, false);
        if trailer_reset {
            match game::set_trailer_skipped(&root, true) {
                Ok(()) => put_back.1 = true,
                Err(e) => log::warn!("game files: couldn't skip the trailer again: {e}"),
            }
        }
        if let Some(id) = chosen.filter(|_| splash_reset) {
            match splash::resolve(&self.lib, &self.presets, &id) {
                Some(png) => match game::set_splash(&root, &png, self.choices.splash_written.as_deref()) {
                    Ok(written) => {
                        self.choices.splash_written = Some(written);
                        put_back.0 = true;
                    }
                    Err(e) => log::warn!("game files: couldn't put the splash screen back: {e}"),
                },
                None => {
                    log::warn!("game files: the chosen splash screen {id} is gone; using the game's own");
                    self.choices.splash = Some(GAME_SPLASH.into());
                }
            }
        }
        log::info!("game files: a game update reset them; put back splash={} trailer={}", put_back.0, put_back.1);
        (put_back.0 || put_back.1).then_some(Event::PutBack { splash: put_back.0, trailer: put_back.1 })
    }

    /// Takes over the choices made with an older version of the app, once.
    fn take_over(&mut self, root: &Path) {
        let c = &mut self.choices;
        if c.skip_trailer.is_none() {
            c.skip_trailer = Some(game::trailer_was_skipped(root));
        }
        if c.takeover < TAKEOVER
            && let Some(id) = c.splash.clone()
            && c.splash_written.as_ref() == Some(&id)
            && self.lib.get(&id).is_some()
            && std::fs::read(game::splash_path(root)).is_ok_and(|b| game::image_id(&b) == id)
            && game::written_with_game(root, &game::splash_path(root))
        {
            // The first takeover took a game update's splash screen for yours. Look again.
            log::info!("game files: {id} is the game's splash screen, not yours");
            if let Err(e) = self.lib.remove(&id) {
                log::warn!("game files: remove {id}: {e}");
            }
            (c.splash, c.splash_written) = (None, None);
        }
        if c.splash.is_none() {
            c.splash = Some(GAME_SPLASH.into());
            match game::legacy_splash(root) {
                Legacy::None => {}
                // The image in place becomes one of yours.
                Legacy::Custom(bytes) => {
                    if let Ok((id, _)) = self.lib.add(&bytes, now()) {
                        (c.splash, c.splash_written) = (Some(id.clone()), Some(id));
                    }
                }
                // A game update replaced it: the update's art is the game's own, and the older
                // art in the backup goes (the official ones are on GitHub).
                Legacy::Replaced => {
                    if let Err(e) = game::drop_splash_backup(root) {
                        log::warn!("game files: remove the old splash backup: {e}");
                    }
                }
            }
            log::info!("game files: took over splash={:?} trailer={:?}", c.splash, c.skip_trailer);
        }
        c.takeover = TAKEOVER;
    }

    fn pick(&mut self, id: &str) -> Option<Event> {
        let Some(root) = self.root.clone() else { return Some(Event::NeedFolder) };
        if id == GAME_SPLASH {
            if let Err(e) = game::restore_splash(&root, self.choices.splash_written.as_deref()) {
                log::warn!("game files: restore the splash screen: {e}");
                return Some(Event::FileError);
            }
            self.choices.splash = Some(GAME_SPLASH.into());
            self.choices.splash_written = None;
            return None;
        }
        let Some(png) = splash::resolve(&self.lib, &self.presets, id) else { return Some(Event::BadImage) };
        match game::set_splash(&root, &png, self.choices.splash_written.as_deref()) {
            Ok(written) => {
                self.choices.splash = Some(id.to_owned());
                self.choices.splash_written = Some(written);
                None
            }
            Err(e) => {
                log::warn!("game files: set the splash screen: {e}");
                Some(Event::FileError)
            }
        }
    }

    fn add(&mut self, files: &[PathBuf]) -> Option<Event> {
        let mut failed = false;
        for file in files {
            let result = std::fs::read(file)
                .map_err(|e| e.to_string())
                .and_then(|bytes| splash::fit(&bytes).map_err(|e| e.to_string()))
                .and_then(|png| self.lib.add(&png, now()).map_err(|e| e.to_string()));
            if let Err(e) = result {
                log::warn!("game files: couldn't add {}: {e}", file.display());
                failed = true;
            }
        }
        failed.then_some(Event::BadImage)
    }

    fn remove(&mut self, id: &str) -> Option<Event> {
        if let Err(e) = self.lib.remove(id) {
            log::warn!("game files: remove {id}: {e}");
            return Some(Event::FileError);
        }
        self.thumbs.remove(id);
        if self.choices.splash.as_deref() == Some(id) {
            return self.pick(GAME_SPLASH);
        }
        None
    }

    fn set_trailer(&mut self, skip: bool) -> Option<Event> {
        let Some(root) = self.root.clone() else { return Some(Event::NeedFolder) };
        match game::set_trailer_skipped(&root, skip) {
            Ok(()) => {
                self.choices.skip_trailer = Some(skip);
                None
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Event::TrailerMissing),
            Err(e) => {
                log::warn!("game files: trailer: {e}");
                Some(Event::FileError)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::{Arc, Mutex};
    use std::time::UNIX_EPOCH;

    fn png(color: u8) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbaImage::from_pixel(800, 450, image::Rgba([color, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .expect("encode");
        out
    }

    fn fake_install(root: &Path) {
        fs::create_dir_all(root.join("DeadByDaylight/Content/Movies")).expect("dirs");
        fs::create_dir_all(root.join("EasyAntiCheat")).expect("dirs");
        fs::write(game::trailer_path(root), b"movie").expect("movie");
        fs::write(game::splash_path(root), png(1)).expect("splash");
    }

    /// Runs the worker's steps directly (no thread) and returns what it reported last.
    fn worker(dir: &Path, choices: Choices) -> (Worker, Arc<Mutex<Vec<Report>>>) {
        let reports = Arc::new(Mutex::new(Vec::new()));
        let sink = reports.clone();
        let w = Worker {
            root: Some(dir.join("game")),
            lib: Library::load(&dir.join("library")),
            presets: Presets::load(&dir.join("presets")),
            choices,
            thumbs: HashMap::new(),
            shown: None,
            report: Box::new(move |r| sink.lock().expect("lock").push(r)),
        };
        (w, reports)
    }

    #[test]
    fn choices_come_back_after_a_game_update() {
        let dir = std::env::temp_dir().join(format!("myc-gamefiles-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("game");
        fake_install(&root);
        let mine = dir.join("mine.png");
        fs::write(&mine, png(2)).expect("mine");

        let (mut w, reports) = worker(&dir, Choices::default());
        assert_eq!(w.check(), None);
        // Nothing chosen before: the game's own, trailer playing, and no copy of the game's art.
        assert_eq!(w.choices.splash.as_deref(), Some(GAME_SPLASH));
        assert_eq!(w.choices.skip_trailer, Some(false));
        assert!(w.lib.entries.is_empty());

        assert_eq!(w.add(std::slice::from_ref(&mine)), None);
        assert_eq!(w.choices.splash.as_deref(), Some(GAME_SPLASH), "adding doesn't pick");
        let picked = w.lib.entries.first().map(|e| e.id.clone()).expect("added");
        assert_eq!(w.pick(&picked), None);
        assert_eq!(w.set_trailer(true), None);
        assert!(game::splash_is_custom(&root));

        // A game update: new art, trailer back.
        fs::write(game::splash_path(&root), png(3)).expect("update");
        fs::write(game::trailer_path(&root), b"new movie").expect("update");
        if myc_platform::process::game_running() {
            return; // can't run the rest while the game is open on this PC
        }
        assert_eq!(w.check(), Some(Event::PutBack { splash: true, trailer: true }));
        assert_eq!(game::trailer_state(&root), Trailer::Skipped);
        assert_eq!(game::splash_file(&root, w.choices.splash_written.as_deref()), SplashFile::Ours);
        assert_eq!(w.choices.splash.as_ref(), Some(&picked));
        // Default shows the update's art; the older art isn't kept.
        w.send(None, true);
        assert_eq!(kinds(&reports), [Kind::GameNow, Kind::Yours]);
        assert_eq!(w.check(), None, "nothing to do the second time");

        // Picking the game's own puts the update's art in place; removing yours keeps it so.
        assert_eq!(w.pick(GAME_SPLASH), None);
        assert_eq!(fs::read(game::splash_path(&root)).expect("splash"), png(3));
        assert_eq!(w.remove(&picked), None);
        assert_eq!(w.choices.splash.as_deref(), Some(GAME_SPLASH));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_choice_made_with_an_older_version_is_taken_over() {
        let dir = std::env::temp_dir().join(format!("myc-gamefiles-old-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("game");
        fake_install(&root);
        game::set_trailer_skipped(&root, true).expect("skip");
        fs::rename(game::splash_path(&root), game::splash_path(&root).with_extension("png.bak")).expect("bak");
        // An older version copied the image with its own date.
        fs::write(game::splash_path(&root), png(4)).expect("custom");
        dated(&game::splash_path(&root), UPDATE - 400 * DAY);

        let (mut w, _) = worker(&dir, Choices::default());
        assert_eq!(w.check(), None);
        assert_eq!(w.choices.skip_trailer, Some(true));
        let id = w.choices.splash.clone().expect("taken over");
        assert_ne!(id, GAME_SPLASH);
        assert!(w.lib.get(&id).is_some());
        assert_eq!(w.choices.splash_written, Some(id));
        // The original is still the game's own art.
        assert_eq!(game::game_splash(&root, w.choices.splash_written.as_deref()), Some(png(1)));
        assert_eq!(w.choices.takeover, TAKEOVER);
        let _ = fs::remove_dir_all(&dir);
    }

    const UPDATE: u64 = 1_796_000_000;
    const DAY: u64 = 86_400;

    fn dated(path: &Path, secs: u64) {
        let file = fs::OpenOptions::new().write(true).open(path).expect("open");
        file.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(secs)).expect("date");
    }

    /// An older version set a custom splash (the game's art from 120 days before in the backup),
    /// then a game update wrote its new art along with three other files.
    fn updated_over_an_old_choice(root: &Path) {
        fake_install(root);
        let bak = game::splash_path(root).with_extension("png.bak");
        fs::rename(game::splash_path(root), &bak).expect("bak");
        dated(&bak, UPDATE - 120 * DAY);
        for name in ["a.pak", "b.pak", "c.ucas"] {
            let file = root.join("DeadByDaylight").join(name);
            fs::write(&file, b"data").expect("pak");
            dated(&file, UPDATE);
        }
        fs::write(game::splash_path(root), png(5)).expect("update");
        dated(&game::splash_path(root), UPDATE + 1);
    }

    fn kinds(reports: &Arc<Mutex<Vec<Report>>>) -> Vec<Kind> {
        let tiles = reports.lock().expect("lock").last().and_then(|r| r.tiles.clone()).expect("tiles");
        tiles.iter().map(|t| t.kind).collect()
    }

    #[test]
    fn the_games_art_shows_once_whether_or_not_the_repository_has_it() {
        let dir = std::env::temp_dir().join(format!("myc-gamefiles-once-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fake_install(&dir.join("game"));
        let presets = dir.join("presets");
        fs::create_dir_all(&presets).expect("dirs");
        let preset = |name: &str, chapter: &str, bytes: &[u8]| {
            fs::write(presets.join(format!("{name}.png")), bytes).expect("preset");
            myc_core::splashes::Preset {
                name: name.into(),
                chapter: chapter.into(),
                id: game::image_id(bytes),
                sha: name.into(),
                file: format!("{name}.png"),
            }
        };
        let shown = |reports: &Arc<Mutex<Vec<Report>>>| -> Vec<(Kind, String)> {
            let r = reports.lock().expect("lock");
            let tiles = r.last().and_then(|r| r.tiles.clone()).expect("tiles");
            tiles.into_iter().map(|t| (t.kind, t.name)).collect()
        };
        let (mut w, reports) = worker(&dir, Choices::default());

        // A new game version whose art isn't in the repository yet: it shows once, unnamed.
        w.presets.list = vec![preset("old", "Older", &png(5))];
        w.send(None, true);
        assert_eq!(shown(&reports), [(Kind::GameNow, String::new()), (Kind::Preset, "Older".into())]);

        // Days later it's added: still once, now named after its chapter.
        let newest = preset("new", "Newest", &png(1));
        let newest_id = newest.id.clone();
        w.presets.list.insert(0, newest);
        w.send(None, true);
        assert_eq!(shown(&reports), [(Kind::GameNow, "Newest".into()), (Kind::Preset, "Older".into())]);
        let r = reports.lock().expect("lock");
        let first = r.last().and_then(|r| r.tiles.as_ref()).and_then(|t| t.first().cloned()).expect("tile");
        assert_eq!(first.same_as, Some(newest_id));
        drop(r);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_game_update_since_an_older_versions_choice_is_the_games_own() {
        let dir = std::env::temp_dir().join(format!("myc-gamefiles-replaced-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("game");
        updated_over_an_old_choice(&root);

        let (mut w, reports) = worker(&dir, Choices::default());
        assert_eq!(w.check(), None);
        assert_eq!(w.choices.splash.as_deref(), Some(GAME_SPLASH));
        assert_eq!(w.choices.splash_written, None);
        assert!(!game::splash_is_custom(&root), "the stale backup is gone");
        assert_eq!(fs::read(game::splash_path(&root)).expect("splash"), png(5));
        w.send(None, true);
        // Default: the update's art. The older art isn't kept.
        assert_eq!(kinds(&reports), [Kind::GameNow]);
        assert!(w.lib.entries.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_first_takeovers_mistake_is_undone() {
        let dir = std::env::temp_dir().join(format!("myc-gamefiles-repair-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("game");
        updated_over_an_old_choice(&root);
        // What the first takeover did: the update's art as one of yours.
        let mut lib = Library::load(&dir.join("library"));
        let (mistaken, _) = lib.add(&png(5), UPDATE + 24 * DAY).expect("add");
        let choices = Choices {
            splash: Some(mistaken.clone()),
            splash_written: Some(mistaken.clone()),
            skip_trailer: Some(false),
            takeover: 0,
        };

        let (mut w, reports) = worker(&dir, choices);
        assert_eq!(w.check(), None);
        assert_eq!(w.choices.splash.as_deref(), Some(GAME_SPLASH));
        assert!(w.lib.get(&mistaken).is_none(), "the game's art, not yours");
        assert!(!game::splash_is_custom(&root));
        assert_eq!(w.choices.takeover, TAKEOVER);
        w.send(None, true);
        assert_eq!(kinds(&reports), [Kind::GameNow]);

        // A choice made in this version stays, whatever the dates say.
        let (mut w, _) = worker(
            &dir,
            Choices { splash: Some(mistaken.clone()), splash_written: Some(mistaken), skip_trailer: None, takeover: 2 },
        );
        w.lib.add(&png(5), 3).expect("add");
        assert_eq!(w.check(), None);
        assert_ne!(w.choices.splash.as_deref(), Some(GAME_SPLASH));
        let _ = fs::remove_dir_all(&dir);
    }
}
