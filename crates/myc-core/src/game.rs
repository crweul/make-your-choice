//! Finding Dead by Daylight, and the two game-file features on Misc (splash art, launch trailer).
//!
//! The game ships under a different executable name per store, and a player can have several
//! installs. The Windows firewall rules are scoped per executable, so every one must be found.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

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

/// True when a custom splash is in place (the original is kept as a backup).
pub fn splash_is_custom(root: &Path) -> bool {
    backup(&splash_path(root)).is_file()
}

/// Puts a PNG (already 800 × 450) in place, keeping the original once.
pub fn set_splash(root: &Path, png: &[u8]) -> io::Result<()> {
    let target = splash_path(root);
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir)?;
    }
    let bak = backup(&target);
    if !bak.exists() && target.exists() {
        fs::rename(&target, &bak)?;
    }
    let tmp = target.with_extension("png.tmp");
    fs::write(&tmp, png)?;
    if target.exists() {
        fs::remove_file(&target)?;
    }
    fs::rename(&tmp, &target)
}

/// Puts the original splash back.
pub fn restore_splash(root: &Path) -> io::Result<()> {
    let target = splash_path(root);
    let bak = backup(&target);
    if !bak.is_file() {
        return Ok(());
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
        set_splash(&d, b"mine").expect("set");
        set_splash(&d, b"mine2").expect("set again");
        assert!(splash_is_custom(&d));
        restore_splash(&d).expect("restore");
        assert_eq!(fs::read(splash_path(&d)).expect("splash"), b"original");
        assert!(!splash_is_custom(&d));
        let _ = fs::remove_dir_all(&d);
    }
}
