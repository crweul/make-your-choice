//! The privileged helper.
//!
//! The window runs as the user. Changing /etc/hosts and nftables runs as
//! `pkexec make-your-choice helper <command>`, which asks for the password through polkit.
//! The helper takes region codes only, never host names, and checks every code against the
//! built-in list, so a caller can't make it write anything else. The one path it takes is the
//! .deb of an update, which it installs only if the file matches the checksum GitHub publishes
//! for that release, fetched by the helper itself.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use myc_core::plan::{LastApply, Plan};
use myc_core::regions::Catalog;
use serde::{Deserialize, Serialize};

use crate::engine::{self, EngineError};

const RESULT_PREFIX: &str = "MYC-RESULT ";

#[derive(Debug, Serialize, Deserialize)]
struct Reply {
    ok: bool,
    #[serde(default)]
    last_apply: Option<LastApply>,
    #[serde(default)]
    error: Option<EngineError>,
}

// ── App side ────────────────────────────────────────────────

fn self_path() -> Result<PathBuf, EngineError> {
    crate::autostart::launch_path().ok_or_else(|| EngineError::NeedsAdmin("can't find own executable".into()))
}

fn run(args: &[&str]) -> Result<Reply, EngineError> {
    let exe = self_path()?;
    let out = Command::new("pkexec")
        .arg(exe)
        .arg("helper")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| EngineError::NeedsAdmin(format!("pkexec: {e}")))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if let Some(reply) =
        stdout.lines().rev().find_map(|l| l.strip_prefix(RESULT_PREFIX)).and_then(|j| serde_json::from_str(j).ok())
    {
        return Ok(reply);
    }
    Err(match out.status.code() {
        Some(126) => EngineError::Cancelled,
        Some(127) => EngineError::NeedsAdmin("not authorized".into()),
        _ => EngineError::NeedsAdmin(String::from_utf8_lossy(&out.stderr).trim().to_owned()),
    })
}

pub fn run_apply(plan: &Plan) -> Result<LastApply, EngineError> {
    let allow = plan.allowed.iter().cloned().collect::<Vec<_>>().join(",");
    let reply = run(&["apply", "--allow", &allow, if plan.strict { "--strict" } else { "--no-strict" }])?;
    match (reply.ok, reply.last_apply, reply.error) {
        (true, Some(last), _) => Ok(last),
        (_, _, Some(e)) => Err(e),
        _ => Err(EngineError::Hosts("unexpected helper reply".into())),
    }
}

/// Installs a downloaded .deb of `version` (after the helper has checked it).
pub fn run_install_deb(version: &str, deb: &std::path::Path) -> Result<(), EngineError> {
    let path = deb.to_str().ok_or_else(|| EngineError::Update("bad path".into()))?;
    let reply = run(&["install-deb", version, path])?;
    match (reply.ok, reply.error) {
        (true, _) => Ok(()),
        (false, Some(e)) => Err(e),
        (false, None) => Err(EngineError::Update("unexpected helper reply".into())),
    }
}

/// Starts installing a downloaded .deb without waiting for it, as the app quits: polkit asks for
/// the password and the helper installs the package after the app has gone.
pub fn spawn_install_deb(version: &str, deb: &std::path::Path) -> Result<(), EngineError> {
    let exe = self_path()?;
    Command::new("pkexec")
        .arg(exe)
        .args(["helper", "install-deb", version])
        .arg(deb)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| EngineError::NeedsAdmin(format!("pkexec: {e}")))
}

pub fn run_simple(command: &str) -> Result<(), EngineError> {
    let reply = run(&[command])?;
    match (reply.ok, reply.error) {
        (true, _) => Ok(()),
        (false, Some(e)) => Err(e),
        (false, None) => Err(EngineError::Hosts("unexpected helper reply".into())),
    }
}

// ── Helper side (runs as root) ──────────────────────────────

/// Entry point for `make-your-choice helper ...`. Returns the exit code.
pub fn main(args: &[String]) -> i32 {
    if !super::is_root() {
        eprintln!("the helper must run as root (through pkexec)");
        return 2;
    }
    let reply = match parse(args) {
        Ok(Command_::Apply(plan)) => {
            let cache = PathBuf::from(super::CACHE_DIR).join("ip-ranges.json");
            match engine::apply_local(&plan, &[], &cache) {
                Ok(last) => Reply { ok: true, last_apply: Some(last), error: None },
                Err(e) => Reply { ok: false, last_apply: None, error: Some(e) },
            }
        }
        Ok(Command_::Disable) => to_reply(engine::disable_local()),
        Ok(Command_::ResetHosts) => to_reply(engine::reset_local()),
        Ok(Command_::InstallDeb { version, path }) => to_reply(install_deb(&version, &path)),
        Err(msg) => {
            eprintln!("{msg}");
            return 2;
        }
    };
    let ok = reply.ok;
    match serde_json::to_string(&reply) {
        Ok(json) => println!("{RESULT_PREFIX}{json}"),
        Err(e) => eprintln!("{e}"),
    }
    if ok { 0 } else { 1 }
}

/// Checks a downloaded .deb against the release's published SHA-256 and installs it.
fn install_deb(version: &myc_core::update::Version, path: &std::path::Path) -> Result<(), EngineError> {
    use myc_core::update::{self, Package};
    use std::io::Read;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let fail = |e: &dyn std::fmt::Display| EngineError::Update(e.to_string());

    // Read once, then only ever use this copy: the file the caller named may change afterwards.
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| fail(&e))?
        .take(512 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|e| fail(&e))?;

    let releases = update::fetch_releases().map_err(|e| fail(&e))?;
    let release = releases.iter().find(|r| r.version == *version).ok_or_else(|| fail(&"no such release"))?;
    let asset = release.asset(Package::LinuxDeb).ok_or_else(|| fail(&"the release has no .deb"))?;
    let sum = release.checksum_for(asset).ok_or_else(|| fail(&"the release has no checksum"))?;
    let text = myc_core::net::get_text(&sum.url, 4096).map_err(|e| fail(&e))?;
    if !update::checksum_matches(&bytes, &text) {
        return Err(fail(&"checksum mismatch"));
    }

    let dir = std::path::Path::new(super::CACHE_DIR);
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|e| fail(&e))?;
    let deb = dir.join("update.deb");
    let _ = std::fs::remove_file(&deb);
    {
        use std::io::Write;
        let mut f =
            std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&deb).map_err(|e| fail(&e))?;
        f.write_all(&bytes).map_err(|e| fail(&e))?;
    }
    // apt resolves dependencies; plain dpkg is the fallback on systems without it.
    let status = Command::new("apt-get")
        .args(["install", "-y", "--no-install-recommends"])
        .arg(&deb)
        .env("DEBIAN_FRONTEND", "noninteractive")
        .stdin(Stdio::null())
        .status()
        .or_else(|_| Command::new("dpkg").arg("-i").arg(&deb).stdin(Stdio::null()).status());
    let _ = std::fs::remove_file(&deb);
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(fail(&format!("package install failed ({s})"))),
        Err(e) => Err(fail(&e)),
    }
}

fn to_reply(r: Result<(), EngineError>) -> Reply {
    match r {
        Ok(()) => Reply { ok: true, last_apply: None, error: None },
        Err(e) => Reply { ok: false, last_apply: None, error: Some(e) },
    }
}

#[derive(Debug)]
enum Command_ {
    Apply(Plan),
    Disable,
    ResetHosts,
    InstallDeb { version: myc_core::update::Version, path: PathBuf },
}

fn parse(args: &[String]) -> Result<Command_, String> {
    match args.first().map(String::as_str) {
        Some("apply") => {
            let mut allow: Option<Vec<String>> = None;
            let mut strict = None;
            let mut it = args[1..].iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--allow" => {
                        allow = Some(it.next().ok_or("--allow needs a value")?.split(',').map(str::to_owned).collect())
                    }
                    "--strict" => strict = Some(true),
                    "--no-strict" => strict = Some(false),
                    other => return Err(format!("unknown argument: {other}")),
                }
            }
            let allow = allow.ok_or("--allow is required")?;
            let catalog = Catalog::get();
            if allow.iter().any(|c| catalog.find(c).is_none()) {
                return Err("unknown region code".into());
            }
            let plan =
                Plan::new(&allow, strict.ok_or("--strict or --no-strict is required")?, catalog).ok_or("no regions")?;
            Ok(Command_::Apply(plan))
        }
        Some("disable") if args.len() == 1 => Ok(Command_::Disable),
        Some("reset-hosts") if args.len() == 1 => Ok(Command_::ResetHosts),
        Some("install-deb") if args.len() == 3 => {
            let version = myc_core::update::Version::parse(&args[1]).map_err(|_| "bad version")?;
            let path = PathBuf::from(&args[2]);
            if !path.is_absolute() || path.extension().is_none_or(|e| e != "deb") {
                return Err("install-deb needs the absolute path of a .deb".into());
            }
            Ok(Command_::InstallDeb { version, path })
        }
        _ => Err(
            "usage: helper apply --allow <codes> --strict|--no-strict | disable | reset-hosts | install-deb <version> <file.deb>"
                .into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn accepts_only_known_codes() {
        assert!(
            matches!(parse(&args("apply --allow eu-west-2,eu-west-1 --strict")), Ok(Command_::Apply(p)) if p.strict && p.allowed.len() == 2)
        );
        assert!(parse(&args("apply --allow ../../etc/passwd --strict")).is_err());
        assert!(parse(&args("apply --allow eu-west-2")).is_err());
        assert!(parse(&args("disable now")).is_err());
        assert!(matches!(parse(&args("reset-hosts")), Ok(Command_::ResetHosts)));
        assert!(matches!(parse(&args("install-deb 3.1.0 /home/me/.cache/x.deb")), Ok(Command_::InstallDeb { .. })));
        assert!(parse(&args("install-deb latest /tmp/x.deb")).is_err(), "versions only");
        assert!(parse(&args("install-deb 3.1.0 x.deb")).is_err(), "absolute paths only");
        assert!(parse(&args("install-deb 3.1.0 /etc/shadow")).is_err(), ".deb files only");
    }

    #[test]
    fn replies_round_trip() {
        let r = Reply { ok: false, last_apply: None, error: Some(EngineError::Ranges("down".into())) };
        let back: Reply = serde_json::from_str(&serde_json::to_string(&r).expect("json")).expect("parse");
        assert_eq!(back.error, Some(EngineError::Ranges("down".into())));
    }
}
