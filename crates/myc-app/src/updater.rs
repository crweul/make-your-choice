//! Updating the app.
//!
//! When a check finds a newer release, it is downloaded in the background, matched against its
//! published SHA-256 and kept ("staged") with a file holding that checksum. It is installed when
//! the user clicks Restart now, when they quit the app, or, if neither happened (Windows shut
//! down, say), the next time the app starts.
//!
//! Windows: the staged file is the release's installer, kept next to the installed exe, a folder
//! only administrators can write to, so nothing can swap it before it runs elevated. It runs
//! silently, replaces the installed copy and starts the new version (unless the user quit).
//!
//! Linux AppImage: the new AppImage is staged next to the running one. Installing moves the
//! running file aside and puts the new one in its place.
//!
//! Linux .deb: the package is staged in the cache and handed to the privileged helper, which
//! checks it against the release's checksum itself and installs it with apt. That asks for a
//! password, so it never happens by itself when the app starts.

use std::fs;
use std::path::{Path, PathBuf};

use myc_core::update::{self, Package, Release, Version};

/// Why an update couldn't be downloaded or installed, for the message in About.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// GitHub couldn't be reached, or the download broke off.
    Network,
    /// The file didn't match its published checksum.
    Damaged,
    /// It couldn't be saved or started.
    Disk,
}

/// A downloaded and checked update, waiting to be installed.
#[derive(Debug, Clone, PartialEq)]
pub struct Staged {
    pub version: Version,
    file: PathBuf,
}

/// When an install happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// The user clicked Restart now: install, then start the new version.
    Restart,
    /// The user quit the app: install, start nothing.
    Quit,
    /// The app is starting with an update still staged: install, then start the new version the
    /// way this one was started.
    Start { autostart: bool },
}

/// What to do once [`install`] succeeded.
pub enum Installed {
    /// Start this file, then quit.
    #[cfg_attr(windows, allow(dead_code))]
    Restart(PathBuf),
    /// The installer is running and starts the new version itself when it should; just quit.
    #[cfg_attr(not(windows), allow(dead_code))]
    InstallerRunning,
    /// Nothing more to do.
    #[cfg_attr(windows, allow(dead_code))]
    Done,
}

impl Staged {
    /// A stand-in for screenshots and tests.
    #[doc(hidden)]
    pub fn preview(version: Version) -> Staged {
        Staged { version, file: PathBuf::new() }
    }
}

fn current() -> Version {
    Version::parse(myc_core::VERSION).unwrap_or_else(|_| Version::new(0, 0, 0))
}

/// The file to replace (Linux) or the running exe (Windows), when this copy can update itself.
pub fn target() -> Option<(PathBuf, Package)> {
    // Development builds never replace themselves.
    if cfg!(debug_assertions) {
        return None;
    }
    #[cfg(windows)]
    {
        // Only a copy our installer put there (its uninstaller sits next to it) is one it updates.
        let exe = std::env::current_exe().ok()?;
        exe.with_file_name("unins000.exe").exists().then_some((exe, Package::WindowsSetup))
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(appimage) = std::env::var_os("APPIMAGE") {
            return Some((PathBuf::from(appimage), Package::LinuxAppImage));
        }
        // Installed from our .deb: dpkg owns the binary.
        let exe = std::env::current_exe().ok()?;
        let from_deb = exe == Path::new("/usr/bin/make-your-choice")
            && Path::new("/var/lib/dpkg/info/make-your-choice.list").exists();
        from_deb.then_some((exe, Package::LinuxDeb))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

/// True when the release has a download for this system with a checksum next to it.
pub fn can_self_update(release: &Release) -> bool {
    target().is_some_and(|(_, package)| release.asset(package).and_then(|a| release.checksum_for(a)).is_some())
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn checksum_file(file: &Path) -> PathBuf {
    sibling(file, ".sha256")
}

/// Marks an update the app tried to install as it started.
fn tried_file(file: &Path) -> PathBuf {
    sibling(file, ".tried")
}

/// Where updates for this copy are kept, and how their files are named: (folder, prefix, suffix).
fn staging(path: &Path, package: Package) -> (PathBuf, &'static str, &'static str) {
    let beside = path.parent().map(Path::to_path_buf).unwrap_or_default();
    match package {
        Package::WindowsSetup => (beside, "update-", "-setup.exe"),
        Package::LinuxAppImage => (beside, ".make-your-choice-update-", ".AppImage"),
        Package::LinuxDeb => (myc_platform::paths::paths().cache.clone(), "update-", ".deb"),
    }
}

/// The version in a staged file's name, or one of its companions' (`.sha256`, `.part`, `.tried`).
fn version_in(name: &str, prefix: &str, suffix: &str) -> Option<Version> {
    let rest = name.strip_prefix(prefix)?;
    Version::parse(&rest[..rest.find(suffix)?]).ok()
}

/// The newest update downloaded and waiting, if any.
pub fn staged() -> Option<Staged> {
    let (path, package) = target()?;
    let (dir, prefix, suffix) = staging(&path, package);
    let current = current();
    fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let version = version_in(&name, prefix, suffix)?;
            let file = dir.join(&name);
            (name.ends_with(suffix) && version > current && checksum_file(&file).exists())
                .then_some(Staged { version, file })
        })
        .max_by(|a, b| a.version.cmp(&b.version))
}

/// Removes what earlier updates left behind: installed or broken downloads, and older leftovers.
pub fn clean_up() {
    let Some((path, package)) = target() else { return };
    // Left by 3.0.0's updater.
    let _ = fs::remove_file(sibling(&path, ".old"));
    let _ = fs::remove_file(sibling(&path, ".new"));
    let _ = fs::remove_file(path.with_file_name("update-setup.exe"));

    let (dir, prefix, suffix) = staging(&path, package);
    let current = current();
    let Ok(entries) = fs::read_dir(&dir) else { return };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        if !name.starts_with(prefix) {
            continue;
        }
        let keep = version_in(&name, prefix, suffix).is_some_and(|v| {
            let file = dir.join(format!("{prefix}{v}{suffix}"));
            v > current && !name.ends_with(".part") && file.exists() && checksum_file(&file).exists()
        });
        if !keep {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Removes a staged update, so it is downloaded again.
fn discard(staged: &Staged) {
    for file in [staged.file.clone(), checksum_file(&staged.file), tried_file(&staged.file)] {
        let _ = fs::remove_file(file);
    }
}

/// Checks a staged file against the checksum saved with it.
fn verify(file: &Path) -> Result<(), Failure> {
    let want = fs::read_to_string(checksum_file(file)).map_err(|_| Failure::Damaged)?;
    let bytes = fs::read(file).map_err(|_| Failure::Damaged)?;
    if update::checksum_matches(&bytes, &want) { Ok(()) } else { Err(Failure::Damaged) }
}

/// Downloads the release for this system, checks it against its published checksum and keeps it
/// until it is installed. `progress` gets 0 to 1.
pub fn stage(release: &Release, progress: &mut dyn FnMut(f32)) -> Result<Staged, Failure> {
    let (path, package) = target().ok_or(Failure::Disk)?;
    let asset = release.asset(package).ok_or(Failure::Network)?;
    let sum = release.checksum_for(asset).ok_or(Failure::Network)?;
    let (dir, prefix, suffix) = staging(&path, package);
    let file = dir.join(format!("{prefix}{}{suffix}", release.version));

    let net = |e: myc_core::Error| {
        log::info!("update download: {e}");
        Failure::Network
    };
    let expected = myc_core::net::get_text(&sum.url, 4096).map_err(net)?;
    let bytes = myc_core::net::download(&asset.url, 512 * 1024 * 1024, &mut |done, total| {
        if let Some(total) = total.filter(|t| *t > 0) {
            progress((done as f32 / total as f32).clamp(0.0, 1.0));
        }
    })
    .map_err(net)?;
    if bytes.len() < 1024 || !update::checksum_matches(&bytes, &expected) {
        log::warn!("update download: {} doesn't match its checksum", asset.name);
        return Err(Failure::Damaged);
    }

    let disk = |e: std::io::Error| {
        log::warn!("update download: couldn't save it in {}: {e}", dir.display());
        Failure::Disk
    };
    fs::create_dir_all(&dir).map_err(disk)?;
    let part = sibling(&file, ".part");
    fs::write(&part, &bytes).map_err(disk)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&part, fs::Permissions::from_mode(0o755)).map_err(disk)?;
    }
    fs::rename(&part, &file).map_err(disk)?;
    // Written last: a file without it is an unfinished download.
    fs::write(checksum_file(&file), update::sha256_hex(&bytes)).map_err(disk)?;
    Ok(Staged { version: release.version.clone(), file })
}

/// Installs an update that is still staged as the app starts. Returns what to do when the app
/// should quit for it.
pub fn install_pending(autostart: bool) -> Option<Installed> {
    let staged = staged()?;
    if target().is_some_and(|(_, package)| package == Package::LinuxDeb) {
        return None;
    }
    match install(&staged, When::Start { autostart }) {
        Ok(installed) => {
            log::info!("installing version {}, downloaded earlier", staged.version);
            Some(installed)
        }
        Err(e) => {
            log::warn!("couldn't install version {} at start ({e:?})", staged.version);
            None
        }
    }
}

/// Installs a staged update.
pub fn install(staged: &Staged, when: When) -> Result<Installed, Failure> {
    let (path, package) = target().ok_or(Failure::Disk)?;
    if let Err(e) = verify(&staged.file) {
        log::warn!("the downloaded version {} is damaged; it will be downloaded again", staged.version);
        discard(staged);
        return Err(e);
    }
    if let When::Start { .. } = when {
        // The install the app started last time evidently didn't work: don't try it at every
        // start. The update is downloaded again and offered with Restart now.
        let tried = tried_file(&staged.file);
        if tried.exists() {
            discard(staged);
            return Err(Failure::Disk);
        }
        let _ = fs::write(&tried, b"");
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        let _ = (&path, package);
        let log = myc_platform::paths::paths().logs.join("update-setup.log");
        let mut setup = std::process::Command::new(&staged.file);
        setup.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/NOCANCEL", "/SP-"]);
        setup.arg(format!("/LOG={}", log.display()));
        match when {
            When::Quit => {
                setup.arg("/NOLAUNCH=1");
            }
            When::Start { autostart: true } => {
                setup.arg("/AUTOSTART=1");
            }
            _ => {}
        }
        setup.creation_flags(DETACHED_PROCESS).spawn().map_err(|e| {
            log::warn!("couldn't start the installer: {e}");
            Failure::Disk
        })?;
        Ok(Installed::InstallerRunning)
    }

    #[cfg(target_os = "linux")]
    {
        use myc_platform::linux::helper;
        if package == Package::LinuxDeb {
            let version = staged.version.to_string();
            return match when {
                When::Restart => {
                    helper::run_install_deb(&version, &staged.file).map_err(|e| {
                        log::warn!("the .deb wasn't installed: {e}");
                        Failure::Disk
                    })?;
                    discard(staged);
                    Ok(Installed::Restart(path))
                }
                // The password prompt opens as the app goes; the file is removed at next start.
                When::Quit => {
                    helper::spawn_install_deb(&version, &staged.file).map_err(|e| {
                        log::warn!("couldn't start installing the .deb: {e}");
                        Failure::Disk
                    })?;
                    Ok(Installed::Done)
                }
                When::Start { .. } => Err(Failure::Disk),
            };
        }
        let old = sibling(&path, ".old");
        let _ = fs::remove_file(&old);
        let moved = fs::rename(&path, &old).and_then(|()| {
            fs::rename(&staged.file, &path).inspect_err(|_| {
                let _ = fs::rename(&old, &path);
            })
        });
        if let Err(e) = moved {
            log::warn!("couldn't put the new AppImage in place: {e}");
            return Err(Failure::Disk);
        }
        discard(staged);
        Ok(if when == When::Quit { Installed::Done } else { Installed::Restart(path) })
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (path, package);
        Err(Failure::Disk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_names_carry_their_version() {
        let v = |n| version_in(n, "update-", "-setup.exe");
        assert_eq!(v("update-3.1.0-setup.exe"), Some(Version::new(3, 1, 0)));
        assert_eq!(v("update-3.1.0-setup.exe.sha256"), Some(Version::new(3, 1, 0)));
        assert_eq!(v("update-3.2.0-beta.1-setup.exe.part").map(|v| v.to_string()), Some("3.2.0-beta.1".into()));
        assert_eq!(v("update-setup.exe"), None);
        assert_eq!(v("unins000.exe"), None);
        let a = |n| version_in(n, ".make-your-choice-update-", ".AppImage");
        assert_eq!(a(".make-your-choice-update-3.1.0.AppImage.tried"), Some(Version::new(3, 1, 0)));
    }

    #[test]
    fn verify_needs_the_saved_checksum() {
        let dir = std::env::temp_dir().join(format!("myc-updater-test-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("temp folder");
        let file = dir.join("update-9.9.9-setup.exe");
        fs::write(&file, b"installer bytes").expect("write");
        assert_eq!(verify(&file), Err(Failure::Damaged));
        fs::write(checksum_file(&file), update::sha256_hex(b"installer bytes")).expect("write");
        assert_eq!(verify(&file), Ok(()));
        fs::write(&file, b"something else").expect("write");
        assert_eq!(verify(&file), Err(Failure::Damaged));
        let _ = fs::remove_dir_all(&dir);
    }
}
