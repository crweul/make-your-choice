// Finding the Dead by Daylight install folder.
//
// The game folder setting is optional: it is only used by custom splash art and the trailer skip.
// When it is empty the install is found from Steam's library list (native, Flatpak and Snap Steam)
// and Heroic's Epic install list (native and Flatpak).
use std::path::{Path, PathBuf};

/// The install root holds the game's content tree and the EAC folder, the two things the content
/// features write into. Steam names it "Dead by Daylight", Epic "DeadByDaylight".
pub fn looks_like_install_root(dir: &Path) -> bool {
    dir.join("DeadByDaylight").join("Content").is_dir() || dir.join("EasyAntiCheat").is_dir()
}

/// True when `path` can be used as the game folder setting.
pub fn is_usable_game_path(path: &str) -> bool {
    resolve_install_root(path).is_some()
}

/// The install root for a configured path: the folder itself, or, for a path inside the install
/// (e.g. the Binaries folder or an executable), the nearest parent that looks like the root.
pub fn resolve_install_root(path: &str) -> Option<PathBuf> {
    let path = path.trim();
    if path.is_empty() {
        return None;
    }
    let mut dir = Some(PathBuf::from(path));
    for _ in 0..6 {
        let d = dir?;
        if d.is_dir() && looks_like_install_root(&d) {
            return Some(d);
        }
        dir = d.parent().map(Path::to_path_buf);
    }
    None
}

/// The configured install root, or else the first one found automatically.
pub fn resolve_or_detect(configured: &str) -> Option<PathBuf> {
    resolve_install_root(configured).or_else(|| detect_install_roots().into_iter().next())
}

/// The "path" values of a Steam libraryfolders.vdf, with VDF escapes undone.
pub fn parse_steam_library_paths(vdf: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in vdf.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix('"') else { continue };
        let Some((key, value)) = rest.split_once('"') else { continue };
        if !key.eq_ignore_ascii_case("path") {
            continue;
        }
        let value = value.trim();
        let Some(value) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else { continue };
        let mut unescaped = String::with_capacity(value.len());
        let mut chars = value.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(n) = chars.next() {
                    unescaped.push(n);
                }
            } else {
                unescaped.push(c);
            }
        }
        out.push(unescaped);
    }
    out
}

/// Install locations of Dead by Daylight in Heroic's legendary installed.json (Epic via Heroic).
pub fn parse_heroic_installed(json: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    let Some(map) = v.as_object() else { return Vec::new() };
    map.values()
        .filter(|g| {
            g.get("title")
                .and_then(|t| t.as_str())
                .map(|t| t.trim().eq_ignore_ascii_case("Dead by Daylight"))
                .unwrap_or(false)
        })
        .filter_map(|g| g.get("install_path").and_then(|p| p.as_str()).map(str::to_string))
        .collect()
}

fn steam_roots(home: &Path) -> Vec<PathBuf> {
    [
        ".steam/steam",
        ".steam/root",
        ".local/share/Steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
        "snap/steam/common/.local/share/Steam",
    ]
    .iter()
    .map(|p| home.join(p))
    .collect()
}

fn heroic_configs(home: &Path) -> Vec<PathBuf> {
    [
        ".config/heroic/legendaryConfig/legendary/installed.json",
        ".var/app/com.heroicgameslauncher.hgl/config/heroic/legendaryConfig/legendary/installed.json",
        ".config/legendary/installed.json",
    ]
    .iter()
    .map(|p| home.join(p))
    .collect()
}

/// Candidate install folders under `home` (before checking that they exist).
pub fn candidate_roots(home: &Path) -> Vec<PathBuf> {
    let mut libraries: Vec<PathBuf> = Vec::new();
    for root in steam_roots(home) {
        let vdf = root.join("steamapps").join("libraryfolders.vdf");
        libraries.push(root);
        if let Ok(text) = std::fs::read_to_string(vdf) {
            libraries.extend(parse_steam_library_paths(&text).into_iter().map(PathBuf::from));
        }
    }
    let mut out: Vec<PathBuf> = libraries
        .into_iter()
        .map(|l| l.join("steamapps").join("common").join("Dead by Daylight"))
        .collect();
    for cfg in heroic_configs(home) {
        if let Ok(text) = std::fs::read_to_string(cfg) {
            out.extend(parse_heroic_installed(&text).into_iter().map(PathBuf::from));
        }
    }
    out
}

/// Dead by Daylight install folders found automatically. Folders reached through several links
/// (~/.steam/steam is usually a symlink to ~/.local/share/Steam) are listed once.
pub fn detect_install_roots() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else { return Vec::new() };
    detect_under(&home)
}

fn detect_under(home: &Path) -> Vec<PathBuf> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for dir in candidate_roots(home) {
        if !dir.is_dir() || !looks_like_install_root(&dir) {
            continue;
        }
        let canonical = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if !seen.contains(&canonical) {
            seen.push(canonical);
            out.push(dir);
        }
    }
    out
}

/// The splash screen must be exactly 800 x 450.
pub fn check_splash_size(width: i32, height: i32) -> Result<(), String> {
    if (width, height) == (800, 450) {
        Ok(())
    } else {
        Err(format!("The image is {width} x {height} pixels; it must be exactly 800 x 450."))
    }
}

/// Install a custom EAC splash image (PNG data, 800x450). The original is kept as
/// SplashScreen.png.bak.
pub fn apply_custom_splash(root: &Path, png: &[u8]) -> Result<(), String> {
    let dir = root.join("EasyAntiCheat");
    let target = dir.join("SplashScreen.png");
    let backup = dir.join("SplashScreen.png.bak");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Keep the FIRST backup: applying twice must not overwrite the original with our own image.
    if target.exists() && !backup.exists() {
        std::fs::rename(&target, &backup).map_err(|e| e.to_string())?;
    }
    std::fs::write(&target, png).map_err(|e| e.to_string())
}

/// Put the original splash back. Ok(false) when there is no backup to restore.
pub fn revert_custom_splash(root: &Path) -> Result<bool, String> {
    let dir = root.join("EasyAntiCheat");
    restore(&dir.join("SplashScreen.png.bak"), &dir.join("SplashScreen.png"))
}

fn trailer_path(root: &Path) -> PathBuf {
    root.join("DeadByDaylight").join("Content").join("Movies").join("LoadingScreen.bk2")
}

/// Skip the chapter trailer by moving LoadingScreen.bk2 aside.
pub fn apply_skip_trailer(root: &Path) -> Result<(), String> {
    let target = trailer_path(root);
    let backup = target.with_extension("bk2.bak");
    if !target.exists() {
        return if backup.exists() {
            Ok(()) // already skipped
        } else {
            Err("LoadingScreen.bk2 was not found in this install.".to_string())
        };
    }
    if backup.exists() {
        let _ = std::fs::remove_file(&backup); // a game update brought a new trailer
    }
    std::fs::rename(&target, &backup).map_err(|e| e.to_string())
}

pub fn revert_skip_trailer(root: &Path) -> Result<bool, String> {
    let target = trailer_path(root);
    restore(&target.with_extension("bk2.bak"), &target)
}

fn restore(backup: &Path, target: &Path) -> Result<bool, String> {
    if !backup.exists() {
        return Ok(false);
    }
    if target.exists() {
        std::fs::remove_file(target).map_err(|e| e.to_string())?;
    }
    std::fs::rename(backup, target).map(|_| true).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steam_library_folders() {
        let vdf = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"/home/player/.local/share/Steam"
		"label"		""
		"apps"
		{
			"381210"		"48000000000"
		}
	}
	"1"
	{
		"PATH"		"/mnt/games/Steam \"Library\""
	}
	"2"
	{
		"path"		"D:\\SteamLibrary"
	}
}"#;
        assert_eq!(
            parse_steam_library_paths(vdf),
            vec![
                "/home/player/.local/share/Steam".to_string(),
                "/mnt/games/Steam \"Library\"".to_string(),
                "D:\\SteamLibrary".to_string(),
            ]
        );
        assert!(parse_steam_library_paths("").is_empty());
    }

    #[test]
    fn parses_heroic_installed_games() {
        let json = r#"{
          "Brill": {"app_name":"Brill","title":"Dead by Daylight","install_path":"/home/p/Games/Heroic/DeadByDaylight"},
          "Fortnite": {"app_name":"Fortnite","title":"Fortnite","install_path":"/home/p/Games/Heroic/Fortnite"}
        }"#;
        assert_eq!(parse_heroic_installed(json), vec!["/home/p/Games/Heroic/DeadByDaylight".to_string()]);
        assert!(parse_heroic_installed("not json").is_empty());
    }

    #[test]
    fn detects_installs_and_resolves_paths_inside_them() {
        let home = crate::testutil::temp_dir("installs");
        let steam = home.join(".local/share/Steam");
        let lib = home.join("games/SteamLibrary");
        let install = lib.join("steamapps/common/Dead by Daylight");
        std::fs::create_dir_all(steam.join("steamapps")).unwrap();
        std::fs::create_dir_all(install.join("DeadByDaylight/Content/Movies")).unwrap();
        std::fs::create_dir_all(install.join("DeadByDaylight/Binaries/Win64")).unwrap();
        std::fs::write(
            steam.join("steamapps/libraryfolders.vdf"),
            format!("\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n", lib.display()),
        )
        .unwrap();
        // ~/.steam/steam -> ~/.local/share/Steam, as Steam sets it up.
        std::fs::create_dir_all(home.join(".steam")).unwrap();
        std::os::unix::fs::symlink(&steam, home.join(".steam/steam")).unwrap();

        assert_eq!(detect_under(&home), vec![install.clone()]);
        let inside = install.join("DeadByDaylight/Binaries/Win64");
        assert_eq!(resolve_install_root(inside.to_str().unwrap()), Some(install.clone()));
        assert!(is_usable_game_path(install.to_str().unwrap()));
        assert!(!is_usable_game_path(home.to_str().unwrap()));
        assert!(!is_usable_game_path("  "));
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn trailer_skip_round_trips() {
        let root = crate::testutil::temp_dir("trailer");
        let movies = root.join("DeadByDaylight/Content/Movies");
        std::fs::create_dir_all(&movies).unwrap();
        std::fs::write(movies.join("LoadingScreen.bk2"), b"trailer").unwrap();
        apply_skip_trailer(&root).unwrap();
        assert!(!movies.join("LoadingScreen.bk2").exists());
        apply_skip_trailer(&root).unwrap(); // twice is fine
        assert_eq!(revert_skip_trailer(&root), Ok(true));
        assert_eq!(std::fs::read(movies.join("LoadingScreen.bk2")).unwrap(), b"trailer");
        assert_eq!(revert_skip_trailer(&root), Ok(false));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn splash_keeps_the_original_backup() {
        let root = crate::testutil::temp_dir("splash");
        let eac = root.join("EasyAntiCheat");
        std::fs::create_dir_all(&eac).unwrap();
        std::fs::write(eac.join("SplashScreen.png"), b"original").unwrap();
        assert!(check_splash_size(640, 360).is_err());
        assert!(check_splash_size(800, 450).is_ok());
        apply_custom_splash(&root, b"custom").unwrap();
        apply_custom_splash(&root, b"custom").unwrap();
        assert_eq!(std::fs::read(eac.join("SplashScreen.png.bak")).unwrap(), b"original");
        assert_eq!(revert_custom_splash(&root), Ok(true));
        assert_eq!(std::fs::read(eac.join("SplashScreen.png")).unwrap(), b"original");
        let _ = std::fs::remove_dir_all(root);
    }
}
