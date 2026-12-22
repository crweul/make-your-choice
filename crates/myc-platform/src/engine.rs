//! Apply, disable, reset and read back: the same steps on every system.
//!
//! 1. Enforced mode: work out the firewall ranges first. If that fails, nothing has been touched.
//! 2. Write the hosts block.
//! 3. Replace (or remove) the firewall rules.
//! 4. Flush the DNS cache.
//!
//! [`apply`] and friends run these steps directly where the process may (Windows, elevated; or the
//! Linux helper, as root) and otherwise hand them to the Linux helper.

use std::path::{Path, PathBuf};

use myc_core::aws;
use myc_core::hosts;
use myc_core::plan::{Firewall, LastApply, Observed, Plan};
use myc_core::regions::Catalog;
use serde::{Deserialize, Serialize};

/// Why an operation failed. Each kind has its own translated message in the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum EngineError {
    #[error("cancelled")]
    Cancelled,
    #[error("administrator rights needed: {0}")]
    NeedsAdmin(String),
    #[error("hosts file: {0}")]
    Hosts(String),
    #[error("hosts file blocked: {0}")]
    HostsBlocked(String),
    #[error("firewall: {0}")]
    Firewall(String),
    #[error("AWS IP ranges: {0}")]
    Ranges(String),
    #[error("update: {0}")]
    Update(String),
}

impl EngineError {
    pub fn text_key(&self) -> &'static str {
        match self {
            EngineError::Cancelled => "err_cancelled",
            EngineError::NeedsAdmin(_) => "err_admin",
            EngineError::Hosts(_) => "err_hosts",
            EngineError::HostsBlocked(_) => "err_hosts_blocked",
            EngineError::Firewall(_) => "err_firewall",
            EngineError::Ranges(_) => "err_ranges",
            EngineError::Update(_) => "update_failed",
        }
    }
}

fn hosts_err(e: std::io::Error) -> EngineError {
    hosts_err_with(has_rights(), e)
}

/// Access denied only means missing rights if the process lacks them. If it has them, something else
/// blocks the file: on Windows typically an antivirus, or changed file permissions.
fn hosts_err_with(has_rights: bool, e: std::io::Error) -> EngineError {
    let denied = e.kind() == std::io::ErrorKind::PermissionDenied;
    if denied && !has_rights {
        EngineError::NeedsAdmin(e.to_string())
    } else if denied && cfg!(windows) {
        EngineError::HostsBlocked(e.to_string())
    } else {
        EngineError::Hosts(e.to_string())
    }
}

/// Whether this process may change system files.
fn has_rights() -> bool {
    #[cfg(windows)]
    {
        crate::windows::is_elevated()
    }
    #[cfg(target_os = "linux")]
    {
        crate::linux::is_root()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        false
    }
}

/// What is in effect right now. Never needs extra rights.
pub fn observe() -> Observed {
    let hosts = crate::hostsfile::read().ok().and_then(|h| hosts::read_block(&h.text));
    Observed { hosts, firewall: firewall_observe() }
}

fn firewall_observe() -> Firewall {
    #[cfg(windows)]
    {
        crate::windows::firewall::observe()
    }
    #[cfg(target_os = "linux")]
    {
        crate::linux::nft::observe()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Firewall::Unknown
    }
}

/// Puts `plan` in place. `game_exes` scopes the Windows firewall rules to the game.
pub fn apply(plan: &Plan, game_exes: &[PathBuf], ranges_cache: &Path) -> Result<LastApply, EngineError> {
    #[cfg(target_os = "linux")]
    if !crate::linux::is_root() {
        return crate::linux::helper::run_apply(plan);
    }
    apply_local(plan, game_exes, ranges_cache)
}

/// What to keep as the last apply after [`apply`], or `None` if the one before it still holds.
///
/// When the firewall refuses the rules of Enforced mode, the hosts file is already written. That
/// counts as an apply, or the status would call the hosts block alone active. With Enforced mode
/// off, the rules that couldn't be removed are still the ones from before.
pub fn last_apply(plan: &Plan, result: &Result<LastApply, EngineError>) -> Option<LastApply> {
    match result {
        Ok(last) => Some(*last),
        // Without the game there are no rules to refuse.
        Err(EngineError::Firewall(_)) if plan.strict => Some(LastApply { strict: true, game_found: true }),
        Err(_) => None,
    }
}

/// Removes the hosts block and the firewall rules.
pub fn disable() -> Result<(), EngineError> {
    #[cfg(target_os = "linux")]
    if !crate::linux::is_root() {
        return crate::linux::helper::run_simple("disable");
    }
    disable_local()
}

/// Replaces the hosts file with the system default and removes the firewall rules.
pub fn reset_hosts() -> Result<(), EngineError> {
    #[cfg(target_os = "linux")]
    if !crate::linux::is_root() {
        return crate::linux::helper::run_simple("reset-hosts");
    }
    reset_local()
}

/// The steps themselves, for a process that may change system files.
pub fn apply_local(plan: &Plan, game_exes: &[PathBuf], ranges_cache: &Path) -> Result<LastApply, EngineError> {
    let catalog = Catalog::get();
    let scoped = cfg!(windows);
    let exes: Vec<PathBuf> = game_exes.iter().filter(|p| p.is_file()).cloned().collect();
    let game_found = !scoped || !exes.is_empty();

    // 1. Ranges first: if they can't be had, nothing has changed yet.
    let cidrs = if plan.strict && game_found {
        let ranges = aws::refresh(ranges_cache).map_err(|e| EngineError::Ranges(e.to_string()))?;
        let cidrs = ranges.cidrs_for(&plan.blocked_codes(catalog));
        // An empty list would block the game ports to every address. Never write that.
        if cidrs.is_empty() {
            return Err(EngineError::Ranges("no ranges for the blocked regions".into()));
        }
        Some(cidrs)
    } else {
        None
    };

    // 2. Hosts.
    crate::hostsfile::set_block(Some(&plan.hosts_block(catalog))).map_err(hosts_err)?;

    // 3. Firewall.
    let fw = match &cidrs {
        Some(cidrs) => firewall_replace(&exes, cidrs, &plan.fingerprint()),
        None => firewall_remove(),
    };

    // 4. DNS, whatever happened above, so the hosts change takes effect.
    crate::hostsfile::flush_dns();
    fw.map_err(EngineError::Firewall)?;
    Ok(LastApply { strict: plan.strict, game_found })
}

pub fn disable_local() -> Result<(), EngineError> {
    let hosts = crate::hostsfile::set_block(None).map_err(hosts_err);
    let fw = firewall_remove().map_err(EngineError::Firewall);
    crate::hostsfile::flush_dns();
    hosts.and(fw)
}

pub fn reset_local() -> Result<(), EngineError> {
    let hosts = crate::hostsfile::reset_to_default().map_err(hosts_err);
    let fw = firewall_remove().map_err(EngineError::Firewall);
    crate::hostsfile::flush_dns();
    hosts.and(fw)
}

#[allow(unused_variables)]
fn firewall_replace(exes: &[PathBuf], cidrs: &[String], fingerprint: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        crate::windows::firewall::replace(exes, cidrs, fingerprint).map(|_| ())
    }
    #[cfg(target_os = "linux")]
    {
        crate::linux::nft::replace(cidrs, fingerprint)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Err("no firewall support on this system".into())
    }
}

fn firewall_remove() -> Result<(), String> {
    #[cfg(windows)]
    {
        crate::windows::firewall::remove_all().map(|_| ())
    }
    #[cfg(target_os = "linux")]
    {
        crate::linux::nft::remove()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};

    #[test]
    fn access_denied_only_means_missing_rights_without_them() {
        let key = |has_rights, kind| hosts_err_with(has_rights, Error::from(kind)).text_key();
        assert_eq!(key(false, ErrorKind::PermissionDenied), "err_admin");
        let blocked = if cfg!(windows) { "err_hosts_blocked" } else { "err_hosts" };
        assert_eq!(key(true, ErrorKind::PermissionDenied), blocked);
        assert_eq!(key(true, ErrorKind::StorageFull), "err_hosts");
    }
}
