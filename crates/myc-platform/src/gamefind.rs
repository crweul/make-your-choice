//! Where Dead by Daylight may be installed on this system.

use std::path::PathBuf;

use myc_core::game::{self, Candidates};

pub fn discover() -> Option<PathBuf> {
    game::discover(&candidates())
}

#[cfg(windows)]
pub fn candidates() -> Candidates {
    use std::env;
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    use windows::core::HSTRING;

    let mut c = Candidates::default();
    let steam_keys = [
        (&windows_registry::CURRENT_USER, r"Software\Valve\Steam", "SteamPath"),
        (&windows_registry::LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
        (&windows_registry::LOCAL_MACHINE, r"SOFTWARE\Valve\Steam", "InstallPath"),
    ];
    for (root, path, value) in steam_keys {
        if let Ok(p) = root.open(path).and_then(|k| k.get_string(value)) {
            let p = PathBuf::from(p.replace('/', "\\"));
            if !c.steam_roots.contains(&p) {
                c.steam_roots.push(p);
            }
        }
    }
    if let Some(pf86) = env::var_os("ProgramFiles(x86)") {
        let p = PathBuf::from(pf86).join("Steam");
        if !c.steam_roots.contains(&p) {
            c.steam_roots.push(p);
        }
    }
    let program_data =
        env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    c.epic_manifest_dirs.push(program_data.join(r"Epic\EpicGamesLauncher\Data\Manifests"));
    if let Some(appdata) = env::var_os("APPDATA") {
        c.heroic_files.push(PathBuf::from(appdata).join(r"heroic\legendaryConfig\legendary\installed.json"));
    }
    // Xbox app installs, on fixed drives only: probing removable drives can raise "no disk" prompts.
    // SAFETY: no arguments / a valid null-terminated root path.
    let drives = unsafe { GetLogicalDrives() };
    for i in 2..26u8 {
        if drives & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", char::from(b'A' + i));
        if unsafe { GetDriveTypeW(&HSTRING::from(root.as_str())) } != 3 {
            continue; // DRIVE_FIXED
        }
        let base = PathBuf::from(&root).join("XboxGames").join("Dead by Daylight");
        c.direct.push(base.join("Content"));
        c.direct.push(base);
    }
    c
}

#[cfg(not(windows))]
pub fn candidates() -> Candidates {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mut c = Candidates::default();
    for p in [
        ".steam/steam",
        ".local/share/Steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
        "snap/steam/common/.local/share/Steam",
    ] {
        c.steam_roots.push(home.join(p));
    }
    for p in [
        ".config/heroic/legendaryConfig/legendary/installed.json",
        ".var/app/com.heroicgameslauncher.hgl/config/heroic/legendaryConfig/legendary/installed.json",
        ".config/legendary/installed.json",
    ] {
        c.heroic_files.push(home.join(p));
    }
    c
}
