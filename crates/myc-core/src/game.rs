//! Finding Dead by Daylight, and the two game-file features on Misc (splash art, launch trailer).
//!
//! The game ships under a different executable name per store, and a player can have several
//! installs. The Windows firewall rules are scoped per executable, so every one must be found.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::Value;
use sha2::{Digest, Sha256};

pub const EXE_NAMES: [&str; 3] = [
    "DeadByDaylight-Win64-Shipping.exe",  // Steam (also Proton)
    "DeadByDaylight-EGS-Shipping.exe",    // Epic Games, Heroic, Legendary
    "DeadByDaylight-WinGDK-Shipping.exe", // Microsoft Store / Xbox app
];

pub const STEAM_APP_ID: &str = "381210";

/// How deep the fallback search goes below a chosen folder: enough for a launcher folder that
/// nests the install, without turning a drive root into a disk scan.
const MAX_DEPTH: usize = 6;

/// Every game executable under `root`, which may be an install folder or an executable.
pub fn find_exes(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if root.is_file() {
        if is_game_exe(root) {
            found.push(root.to_path_buf());
        }
        return found;
    }
    if !root.is_dir() {
        return found;
    }
    for sub in ["Win64", "WinGDK"] {
        for name in EXE_NAMES {
            push_if_file(&mut found, root.join("DeadByDaylight").join("Binaries").join(sub).join(name));
        }
    }
    if !found.is_empty() {
        return found;
    }
    let mut level = vec![root.to_path_buf()];
    for _ in 0..=MAX_DEPTH {
        let mut next = Vec::new();
        for dir in &level {
            for name in EXE_NAMES {
                push_if_file(&mut found, dir.join(name));
            }
            if let Ok(entries) = fs::read_dir(dir) {
                next.extend(entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()));
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    found
}

fn is_game_exe(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).is_some_and(|n| EXE_NAMES.iter().any(|e| e.eq_ignore_ascii_case(n)))
}

fn push_if_file(found: &mut Vec<PathBuf>, path: PathBuf) {
    if path.is_file() && !found.iter().any(|p| p == &path) {
        found.push(path);
    }
}

/// The install folder (the one holding `DeadByDaylight` and `EasyAntiCheat`) for a folder or an
/// executable path.
pub fn install_root(path: &Path) -> Option<PathBuf> {
    if path.is_dir() {
        if looks_like_install(path) {
            return Some(path.to_path_buf());
        }
        // A storefront folder like Xbox's `Content` one level up or down.
        let content = path.join("Content");
        return looks_like_install(&content).then_some(content);
    }
    let mut dir = path.parent();
    for _ in 0..6 {
        let d = dir?;
        if looks_like_install(d) {
            return Some(d.to_path_buf());
        }
        dir = d.parent();
    }
    None
}

pub fn looks_like_install(dir: &Path) -> bool {
    dir.join("DeadByDaylight").join("Content").is_dir() || dir.join("EasyAntiCheat").is_dir()
}

/// Steam library folders listed in `libraryfolders.vdf`.
pub fn steam_libraries(vdf: &str) -> Vec<PathBuf> {
    vdf_values(vdf, "path").into_iter().map(|p| PathBuf::from(p.replace("\\\\", "\\"))).collect()
}

/// The `installdir` from a Steam `appmanifest_381210.acf`.
pub fn steam_installdir(acf: &str) -> Option<String> {
    vdf_values(acf, "installdir").into_iter().next()
}

/// Quoted values of a key in Valve's KeyValues text format.
fn vdf_values(text: &str, key: &str) -> Vec<String> {
    let needle = format!("\"{key}\"");
    text.lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix(&needle)?;
            let rest = rest.trim();
            let inner = rest.strip_prefix('"')?.strip_suffix('"')?;
            Some(inner.to_owned())
        })
        .collect()
}

/// The install folder from an Epic Games Launcher `.item` manifest, if it is Dead by Daylight.
pub fn epic_install(manifest: &str) -> Option<PathBuf> {
    let v: Value = serde_json::from_str(manifest).ok()?;
    let name = v.get("DisplayName").and_then(Value::as_str).unwrap_or("");
    if !name.to_ascii_lowercase().contains("dead by daylight") {
        return None;
    }
    v.get("InstallLocation").and_then(Value::as_str).map(PathBuf::from)
}

/// The install folder from Heroic/Legendary's `installed.json`.
pub fn heroic_install(installed: &str) -> Option<PathBuf> {
    let v: Value = serde_json::from_str(installed).ok()?;
    v.as_object()?.values().find_map(|game| {
        let title = game.get("title").and_then(Value::as_str).unwrap_or("");
        title
            .to_ascii_lowercase()
            .contains("dead by daylight")
            .then(|| game.get("install_path")?.as_str().map(PathBuf::from))?
    })
}

/// Places to look for the game, gathered by the platform crate.
#[derive(Debug, Default, Clone)]
pub struct Candidates {
    /// Steam installs (folders holding `steamapps`).
    pub steam_roots: Vec<PathBuf>,
    /// Folders with Epic `.item` manifests.
    pub epic_manifest_dirs: Vec<PathBuf>,
    /// Heroic/Legendary `installed.json` files.
    pub heroic_files: Vec<PathBuf>,
    /// Folders that may directly be an install (e.g. `C:\XboxGames\Dead by Daylight`).
    pub direct: Vec<PathBuf>,
}

/// The first install found among the candidates.
pub fn discover(c: &Candidates) -> Option<PathBuf> {
    for root in &c.steam_roots {
        let mut libraries = vec![root.clone()];
        if let Ok(vdf) = fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")) {
            libraries.extend(steam_libraries(&vdf));
        }
        for lib in libraries {
            let steamapps = lib.join("steamapps");
            let Ok(acf) = fs::read_to_string(steamapps.join(format!("appmanifest_{STEAM_APP_ID}.acf"))) else {
                continue;
            };
            let dir =
                steamapps.join("common").join(steam_installdir(&acf).unwrap_or_else(|| "Dead by Daylight".into()));
            if let Some(root) = install_root(&dir) {
                return Some(root);
            }
        }
    }
    for dir in &c.epic_manifest_dirs {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        for e in entries.flatten() {
            if e.path().extension().is_some_and(|x| x == "item")
                && let Some(root) =
                    fs::read_to_string(e.path()).ok().and_then(|t| epic_install(&t)).and_then(|p| install_root(&p))
            {
                return Some(root);
            }
        }
    }
    for file in &c.heroic_files {
        if let Some(root) =
            fs::read_to_string(file).ok().and_then(|t| heroic_install(&t)).and_then(|p| install_root(&p))
        {
            return Some(root);
        }
    }
    c.direct.iter().find_map(|d| install_root(d))
}

// ── Splash art ──────────────────────────────────────────────

pub const SPLASH_W: u32 = 800;
pub const SPLASH_H: u32 = 450;

pub fn splash_path(root: &Path) -> PathBuf {
    root.join("EasyAntiCheat").join("SplashScreen.png")
}

fn backup(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".bak");
    PathBuf::from(s)
}

/// A short fingerprint of an image file, to recognize it later.
pub fn image_id(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// True when a custom splash is in place (the original is kept as a backup).
pub fn splash_is_custom(root: &Path) -> bool {
    backup(&splash_path(root)).is_file()
}

/// Where the game's splash file stands against the one the app put there last (`ours`, its
/// [`image_id`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplashFile {
    /// No splash file at all.
    Missing,
    /// The app's choice is in place.
    Ours,
    /// The game's own art: nothing was chosen, or a game update put its own back.
    Game(Vec<u8>),
}

pub fn splash_file(root: &Path, ours: Option<&str>) -> SplashFile {
    match fs::read(splash_path(root)) {
        Ok(bytes) if ours.is_some_and(|id| id == image_id(&bytes)) => SplashFile::Ours,
        // Chosen with an older version that didn't note what it wrote: assume it's ours.
        Ok(_) if ours.is_none() && splash_is_custom(root) => SplashFile::Ours,
        Ok(bytes) => SplashFile::Game(bytes),
        Err(_) => SplashFile::Missing,
    }
}

/// The game's own splash art: the backup while a custom one is in place, else the file itself.
pub fn game_splash(root: &Path, ours: Option<&str>) -> Option<Vec<u8>> {
    match splash_file(root, ours) {
        SplashFile::Game(bytes) => Some(bytes),
        SplashFile::Ours | SplashFile::Missing => fs::read(backup(&splash_path(root))).ok(),
    }
}

/// When the game wrote its own splash art (unix seconds), as [`game_splash`] finds it. A backup
/// keeps the date, so this is when the game version that shipped the art was installed.
pub fn game_splash_date(root: &Path, ours: Option<&str>) -> Option<u64> {
    let path = match splash_file(root, ours) {
        SplashFile::Game(_) => splash_path(root),
        SplashFile::Ours | SplashFile::Missing => backup(&splash_path(root)),
    };
    let written = fs::metadata(path).and_then(|m| m.modified()).ok()?;
    written.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// How far apart in time the files of one game update or install are written.
const SAME_UPDATE: Duration = Duration::from_secs(60);

/// Whether the game (an update or the install) wrote `file`: at least three other files of the
/// game were written within a minute of it. Only for choices made with older versions of the
/// app, which kept no record of what they wrote: they copied your image with its own date, which
/// no game file shares.
pub fn written_with_game(root: &Path, file: &Path) -> bool {
    let Ok(when) = fs::metadata(file).and_then(|m| m.modified()) else { return false };
    let mut found = 0;
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                dirs.push(e.path());
                continue;
            }
            // Links aren't followed; the splash files themselves don't count.
            if !kind.is_file() || e.file_name().to_string_lossy().starts_with("SplashScreen") {
                continue;
            }
            let Ok(t) = e.metadata().and_then(|m| m.modified()) else { continue };
            let gap = t.duration_since(when).unwrap_or_else(|e| e.duration());
            if gap <= SAME_UPDATE {
                found += 1;
                if found >= 3 {
                    return true;
                }
            }
        }
    }
    false
}

/// A splash screen set by an older version of the app, which kept the game's art as the backup
/// but no record of what it wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Legacy {
    /// No backup: nothing was set.
    None,
    /// The splash screen in place is the custom one; the backup is the game's own.
    Custom(Vec<u8>),
    /// A game update has put its own splash screen in place since. The backup holds the game's
    /// art from before.
    Replaced(Vec<u8>),
}

pub fn legacy_splash(root: &Path) -> Legacy {
    let target = splash_path(root);
    let Ok(before) = fs::read(backup(&target)) else { return Legacy::None };
    match fs::read(&target) {
        Ok(_) if written_with_game(root, &target) => Legacy::Replaced(before),
        Ok(custom) => Legacy::Custom(custom),
        Err(_) => Legacy::None,
    }
}

/// Removes the backup of the game's older art after a game update put its own in place.
pub fn drop_splash_backup(root: &Path) -> io::Result<()> {
    match fs::remove_file(backup(&splash_path(root))) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Puts `png` in place as the splash and returns its id. The game's own art is kept as the
/// backup: what is there now, unless it is `ours` (what the app put there last). After a game
/// update replaced our file, the update's art becomes the new backup.
pub fn set_splash(root: &Path, png: &[u8], ours: Option<&str>) -> io::Result<String> {
    let target = splash_path(root);
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir)?;
    }
    let bak = backup(&target);
    if let SplashFile::Game(original) = splash_file(root, ours) {
        write_atomic(&bak, &original)?;
    }
    write_atomic(&target, png)?;
    Ok(image_id(png))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, bytes)?;
    if path.exists() {
        fs::remove_file(path)?;
    }
    fs::rename(&tmp, path)
}

/// Puts the original splash back.
/// Puts the game's own splash screen back. When a game update already replaced the app's file
/// (`ours`), the update's art stays and the older backup is dropped.
pub fn restore_splash(root: &Path, ours: Option<&str>) -> io::Result<()> {
    let target = splash_path(root);
    let bak = backup(&target);
    if !bak.is_file() {
        return Ok(());
    }
    if let SplashFile::Game(_) = splash_file(root, ours) {
        return fs::remove_file(&bak);
    }
    if target.exists() {
        fs::remove_file(&target)?;
    }
    fs::rename(&bak, &target)
}

// ── Launch trailer ──────────────────────────────────────────

pub fn trailer_path(root: &Path) -> PathBuf {
    root.join("DeadByDaylight").join("Content").join("Movies").join("LoadingScreen.bk2")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trailer {
    Plays,
    Skipped,
    /// Neither the trailer nor our backup is there.
    Missing,
}

/// Whether the trailer was skipped at some point: its backup is there, even when a game update
/// has since put a new trailer next to it.
pub fn trailer_was_skipped(root: &Path) -> bool {
    backup(&trailer_path(root)).is_file()
}

pub fn trailer_state(root: &Path) -> Trailer {
    let path = trailer_path(root);
    match (path.is_file(), backup(&path).is_file()) {
        (true, _) => Trailer::Plays,
        (false, true) => Trailer::Skipped,
        (false, false) => Trailer::Missing,
    }
}

/// Skips the trailer by moving it aside, or puts it back.
pub fn set_trailer_skipped(root: &Path, skip: bool) -> io::Result<()> {
    let path = trailer_path(root);
    let bak = backup(&path);
    if skip {
        if !path.is_file() {
            return if bak.is_file() {
                Ok(())
            } else {
                Err(io::Error::new(io::ErrorKind::NotFound, "trailer not found"))
            };
        }
        if bak.exists() {
            fs::remove_file(&bak)?; // a game update brought the trailer back; the new one wins
        }
        fs::rename(&path, &bak)
    } else {
        if path.is_file() || !bak.is_file() {
            return Ok(());
        }
        fs::rename(&bak, &path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("myc-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).expect("temp dir");
        d
    }

    fn fake_install(root: &Path) {
        fs::create_dir_all(root.join("DeadByDaylight/Content/Movies")).expect("dirs");
        fs::create_dir_all(root.join("DeadByDaylight/Binaries/Win64")).expect("dirs");
        fs::create_dir_all(root.join("EasyAntiCheat")).expect("dirs");
        fs::write(root.join("DeadByDaylight/Binaries/Win64").join(EXE_NAMES[0]), b"exe").expect("exe");
        fs::write(trailer_path(root), b"movie").expect("movie");
        fs::write(splash_path(root), b"original").expect("splash");
    }

    #[test]
    fn finds_exes_and_the_install_root() {
        let d = temp_dir("find");
        let root = d.join("Dead by Daylight");
        fake_install(&root);
        let exes = find_exes(&root);
        assert_eq!(exes.len(), 1);
        assert_eq!(install_root(&exes[0]).as_deref(), Some(root.as_path()));
        // A parent folder works through the bounded search.
        assert_eq!(find_exes(&d).len(), 1);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn steam_library_discovery() {
        let d = temp_dir("steam");
        let steam = d.join("Steam");
        let lib = d.join("Games");
        fs::create_dir_all(steam.join("steamapps")).expect("dirs");
        fs::create_dir_all(lib.join("steamapps")).expect("dirs");
        let vdf = format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
            lib.display().to_string().replace('\\', "\\\\")
        );
        fs::write(steam.join("steamapps/libraryfolders.vdf"), vdf).expect("vdf");
        fs::write(
            lib.join("steamapps/appmanifest_381210.acf"),
            "\"AppState\"\n{\n\t\"installdir\"\t\t\"Dead by Daylight\"\n}\n",
        )
        .expect("acf");
        let root = lib.join("steamapps/common/Dead by Daylight");
        fake_install(&root);
        let c = Candidates { steam_roots: vec![steam], ..Default::default() };
        assert_eq!(discover(&c), Some(root));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn epic_and_heroic_manifests() {
        let item = r#"{"DisplayName":"Dead by Daylight","InstallLocation":"D:\\Epic\\DeadByDaylight"}"#;
        assert_eq!(epic_install(item), Some(PathBuf::from("D:\\Epic\\DeadByDaylight")));
        assert_eq!(epic_install(r#"{"DisplayName":"Fortnite","InstallLocation":"x"}"#), None);
        let heroic = r#"{"Brill":{"title":"Dead by Daylight","install_path":"/games/dbd"}}"#;
        assert_eq!(heroic_install(heroic), Some(PathBuf::from("/games/dbd")));
    }

    #[test]
    fn trailer_and_splash_round_trip() {
        let d = temp_dir("files");
        fake_install(&d);
        assert_eq!(trailer_state(&d), Trailer::Plays);
        set_trailer_skipped(&d, true).expect("skip");
        assert_eq!(trailer_state(&d), Trailer::Skipped);
        set_trailer_skipped(&d, false).expect("restore");
        assert_eq!(fs::read(trailer_path(&d)).expect("movie"), b"movie");

        assert!(!splash_is_custom(&d));
        assert_eq!(splash_file(&d, None), SplashFile::Game(b"original".to_vec()));
        let ours = set_splash(&d, b"mine", None).expect("set");
        assert_eq!(splash_file(&d, Some(&ours)), SplashFile::Ours);
        let ours = set_splash(&d, b"mine2", Some(&ours)).expect("set again");
        assert!(splash_is_custom(&d));
        assert_eq!(game_splash(&d, Some(&ours)).as_deref(), Some(&b"original"[..]));
        restore_splash(&d, Some(&ours)).expect("restore");
        assert_eq!(fs::read(splash_path(&d)).expect("splash"), b"original");
        assert!(!splash_is_custom(&d));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_game_update_over_a_custom_splash_becomes_the_new_original() {
        let d = temp_dir("update");
        fake_install(&d);
        let ours = set_splash(&d, b"mine", None).expect("set");
        // The update writes its own art over ours.
        fs::write(splash_path(&d), b"new art").expect("update");
        assert_eq!(splash_file(&d, Some(&ours)), SplashFile::Game(b"new art".to_vec()));
        assert_eq!(game_splash(&d, Some(&ours)).as_deref(), Some(&b"new art"[..]));
        let again = set_splash(&d, b"mine", Some(&ours)).expect("re-apply");
        assert_eq!(again, ours);
        assert_eq!(fs::read(splash_path(&d)).expect("splash"), b"mine");
        restore_splash(&d, Some(&again)).expect("restore");
        assert_eq!(fs::read(splash_path(&d)).expect("splash"), b"new art");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn restoring_after_an_update_keeps_the_updates_art() {
        let d = temp_dir("restore-after-update");
        fake_install(&d);
        let ours = set_splash(&d, b"mine", None).expect("set");
        fs::write(splash_path(&d), b"new art").expect("update");
        restore_splash(&d, Some(&ours)).expect("restore");
        assert_eq!(fs::read(splash_path(&d)).expect("splash"), b"new art");
        assert!(!splash_is_custom(&d));
        let _ = fs::remove_dir_all(&d);
    }

    /// Sets a file's modified time to `secs` after the unix epoch.
    fn dated(path: &Path, secs: u64) {
        let file = fs::OpenOptions::new().write(true).open(path).expect("open");
        file.set_modified(UNIX_EPOCH + Duration::from_secs(secs)).expect("date");
    }

    #[test]
    fn tells_a_game_updates_splash_from_a_custom_one() {
        let d = temp_dir("legacy-dates");
        fake_install(&d);
        let update = 1_796_000_000;
        for (i, name) in ["a.pak", "b.pak", "c.ucas"].iter().enumerate() {
            let file = d.join("DeadByDaylight").join(name);
            fs::write(&file, b"data").expect("pak");
            dated(&file, update + i as u64 * 3);
        }
        fs::rename(splash_path(&d), backup(&splash_path(&d))).expect("backup");
        dated(&backup(&splash_path(&d)), update - 120 * 86_400);

        // Copied by an older version with the image's own date: yours.
        fs::write(splash_path(&d), b"custom").expect("custom");
        dated(&splash_path(&d), update - 400 * 86_400);
        assert!(!written_with_game(&d, &splash_path(&d)));
        assert_eq!(legacy_splash(&d), Legacy::Custom(b"custom".to_vec()));

        // Written by the update along with its other files: the game's.
        fs::write(splash_path(&d), b"new art").expect("update");
        dated(&splash_path(&d), update + 1);
        assert!(written_with_game(&d, &splash_path(&d)));
        assert_eq!(legacy_splash(&d), Legacy::Replaced(b"original".to_vec()));
        drop_splash_backup(&d).expect("drop");
        assert!(!splash_is_custom(&d));
        assert_eq!(legacy_splash(&d), Legacy::None);
        assert_eq!(game_splash_date(&d, None), Some(update + 1));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_trailer_skipped_before_an_update_counts_as_skipped() {
        let d = temp_dir("legacy-trailer");
        fake_install(&d);
        assert!(!trailer_was_skipped(&d));
        set_trailer_skipped(&d, true).expect("skip");
        fs::write(trailer_path(&d), b"new movie").expect("update");
        assert_eq!(trailer_state(&d), Trailer::Plays);
        assert!(trailer_was_skipped(&d));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_custom_splash_from_an_older_version_keeps_its_original() {
        let d = temp_dir("legacy");
        fake_install(&d);
        // Set the old way: original moved to the backup, no record of what was written.
        fs::rename(splash_path(&d), backup(&splash_path(&d))).expect("backup");
        fs::write(splash_path(&d), b"old custom").expect("custom");
        assert_eq!(splash_file(&d, None), SplashFile::Ours);
        let ours = set_splash(&d, b"new custom", None).expect("set");
        restore_splash(&d, Some(&ours)).expect("restore");
        assert_eq!(fs::read(splash_path(&d)).expect("splash"), b"original");
        let _ = fs::remove_dir_all(&d);
    }
}
