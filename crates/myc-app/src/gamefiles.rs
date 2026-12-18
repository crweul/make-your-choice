//! Everything the app changes in the game folder (the splash screen and the launch trailer), done
//! on one background thread, one change at a time.
//!
//! The worker owns your choices and the splash library. Every few seconds it checks the game
//! folder: a game update puts the game's own splash screen and trailer back, and the worker puts
//! your choices back, but never while the game or its Easy Anti-Cheat launcher runs. It also keeps
//! a copy of each splash screen the game ships, so earlier ones can be picked later.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{SystemTime, UNIX_EPOCH};

use myc_core::game::{self, SplashFile, Trailer};
use myc_core::settings::GAME_SPLASH;
use myc_core::splashes::{Library, Presets, Source};

use crate::avatars::Pixels;
use crate::splash;

/// Your choices, as kept in the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choices {
    pub splash: Option<String>,
    pub splash_written: Option<String>,
    pub skip_trailer: Option<bool>,
}

/// Where an image in the library comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The game's splash screen now (the Default tab): picking it puts the game's own back.
    GameNow,
    /// One the game shipped before (Official).
    GameEarlier,
    /// Built into the app (Official).
    Preset,
    /// Added by you (Custom).
    Yours,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    /// What [`Choices::splash`] holds when this is picked.
    pub id: String,
    pub kind: Kind,
    /// A preset's name.
    pub name: String,
    /// Unix seconds it was added (the game's art: first seen).
    pub added: u64,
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
    shown: Option<Vec<(String, Kind)>>,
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
        let key: Vec<(String, Kind)> = tiles.iter().map(|t| (t.id.clone(), t.kind)).collect();
        let tiles = (self.shown.as_ref() != Some(&key)).then(|| {
            self.shown = Some(key);
            tiles
        });
        (self.report)(Report { choices: self.choices.clone(), trailer, tiles, event, from_check });
    }

    /// The library's images: the game's now; the game's earlier ones (newest first), then the
    /// official ones from GitHub; yours (newest first). An image shows once.
    fn tiles(&mut self) -> Vec<Tile> {
        let ours = self.choices.splash_written.clone();
        let game_now = self.root.as_deref().and_then(|r| game::game_splash(r, ours.as_deref()));
        let game_now_id = game_now.as_deref().map(game::image_id);
        let mut tiles = Vec::new();
        if let Some(bytes) = &game_now {
            tiles.push(Tile {
                id: GAME_SPLASH.into(),
                kind: Kind::GameNow,
                name: String::new(),
                added: 0,
                thumb: thumb(&mut self.thumbs, game_now_id.as_deref().unwrap_or_default(), || bytes.clone()),
            });
        }
        let presets = self.presets.list.clone();
        let is_shown = |id: &str| game_now_id.as_deref() == Some(id) || presets.iter().any(|p| p.id == id);
        let earlier: Vec<_> =
            self.lib.entries.iter().rev().filter(|e| e.source == Source::Game && !is_shown(&e.id)).cloned().collect();
        let yours: Vec<_> = self.lib.entries.iter().rev().filter(|e| e.source == Source::Yours).cloned().collect();
        for (e, kind) in earlier.iter().map(|e| (e, Kind::GameEarlier)) {
            let thumb = thumb(&mut self.thumbs, &e.id, || self.lib.bytes(&e.id).unwrap_or_default());
            tiles.push(Tile { id: e.id.clone(), kind, name: String::new(), added: e.added, thumb });
        }
        for p in presets.iter().filter(|p| game_now_id.as_deref() != Some(p.id.as_str())) {
            // An image that doesn't open isn't offered.
            let Some(thumb) = thumb(&mut self.thumbs, &p.id, || self.presets.bytes(&p.id).unwrap_or_default()) else {
                continue;
            };
            tiles.push(Tile {
                id: p.id.clone(),
                kind: Kind::Preset,
                name: p.name.clone(),
                added: 0,
                thumb: Some(thumb),
            });
        }
        for e in &yours {
            let thumb = thumb(&mut self.thumbs, &e.id, || self.lib.bytes(&e.id).unwrap_or_default());
            tiles.push(Tile { id: e.id.clone(), kind: Kind::Yours, name: String::new(), added: e.added, thumb });
        }
        tiles
    }

    /// Takes over choices made before, keeps a copy of the game's art, and puts your choices back
    /// after a game update.
    fn check(&mut self) -> Option<Event> {
        let root = self.root.clone()?;
        let c = &mut self.choices;
        if c.skip_trailer.is_none() {
            c.skip_trailer = Some(game::trailer_state(&root) == Trailer::Skipped);
        }
        if c.splash.is_none() {
            // Chosen with an older version: the image in place becomes one of yours.
            let current = game::splash_is_custom(&root).then(|| std::fs::read(game::splash_path(&root)).ok()).flatten();
            c.splash = Some(GAME_SPLASH.into());
            if let Some(bytes) = current
                && let Ok((id, _)) = self.lib.add(&bytes, Source::Yours, now())
            {
                c.splash_written = Some(id.clone());
                c.splash = Some(id);
            }
        }
        if let Some(art) = game::game_splash(&root, self.choices.splash_written.as_deref())
            && let Ok((id, true)) = self.lib.add(&art, Source::Game, now())
        {
            log::info!("game files: kept a copy of the game's splash screen ({id})");
        }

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
                .and_then(|png| self.lib.add(&png, Source::Yours, now()).map_err(|e| e.to_string()));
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
        // Nothing chosen before: the game's own, trailer playing, and a copy of the game's art.
        assert_eq!(w.choices.splash.as_deref(), Some(GAME_SPLASH));
        assert_eq!(w.choices.skip_trailer, Some(false));
        assert_eq!(w.lib.entries.len(), 1);

        assert_eq!(w.add(std::slice::from_ref(&mine)), None);
        assert_eq!(w.choices.splash.as_deref(), Some(GAME_SPLASH), "adding doesn't pick");
        let picked = w.lib.entries.iter().find(|e| e.source == Source::Yours).map(|e| e.id.clone()).expect("added");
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
        // The update's art was kept, so both game versions can be picked.
        w.send(None, true);
        let tiles = reports.lock().expect("lock").last().and_then(|r| r.tiles.clone()).expect("tiles");
        let kinds: Vec<Kind> = tiles.iter().map(|t| t.kind).collect();
        assert_eq!(kinds, [Kind::GameNow, Kind::GameEarlier, Kind::Yours]);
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
        fs::write(game::splash_path(&root), png(4)).expect("custom");

        let (mut w, _) = worker(&dir, Choices::default());
        assert_eq!(w.check(), None);
        assert_eq!(w.choices.skip_trailer, Some(true));
        let id = w.choices.splash.clone().expect("taken over");
        assert_ne!(id, GAME_SPLASH);
        assert_eq!(w.lib.get(&id).map(|e| e.source), Some(Source::Yours));
        assert_eq!(w.choices.splash_written, Some(id));
        // The original is still the game's own art.
        assert_eq!(game::game_splash(&root, w.choices.splash_written.as_deref()), Some(png(1)));
        let _ = fs::remove_dir_all(&dir);
    }
}
