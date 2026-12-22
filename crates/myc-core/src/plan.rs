//! The desired state for a selection, and how to judge what is actually in effect.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::hosts::{self, BlockState};
use crate::regions::Catalog;

/// What Apply & Enable should put in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Regions the game may use. Never empty.
    pub allowed: BTreeSet<String>,
    /// Also add firewall rules (Enforced mode).
    pub strict: bool,
}

impl Plan {
    /// A plan for `allowed`, keeping only codes the catalog knows. `None` if nothing is left.
    pub fn new<'a>(allowed: impl IntoIterator<Item = &'a String>, strict: bool, catalog: &Catalog) -> Option<Plan> {
        let allowed: BTreeSet<String> = catalog.sanitize(allowed).into_iter().collect();
        (!allowed.is_empty()).then_some(Plan { allowed, strict })
    }

    /// The lines that go between the hosts markers.
    pub fn hosts_block(&self, catalog: &Catalog) -> String {
        hosts::render_block(&self.allowed, catalog)
    }

    /// AWS regions whose game servers the firewall blocks: everything not allowed.
    pub fn blocked_codes(&self, catalog: &Catalog) -> BTreeSet<String> {
        catalog
            .regions
            .iter()
            .map(|r| r.code.clone())
            .chain(catalog.always_blocked.iter().map(|r| r.code.clone()))
            .filter(|c| !self.allowed.contains(c))
            .collect()
    }

    /// A short tag stored with the firewall rules so a later status check can tell whether they
    /// match the current selection.
    pub fn fingerprint(&self) -> String {
        format!("{FINGERPRINT_PREFIX}{}", self.allowed.iter().cloned().collect::<Vec<_>>().join(","))
    }
}

const FINGERPRINT_PREFIX: &str = "myc3 allow=";

/// The allowed regions recorded in a firewall fingerprint.
pub fn parse_fingerprint(text: &str) -> Option<BTreeSet<String>> {
    let start = text.find(FINGERPRINT_PREFIX)? + FINGERPRINT_PREFIX.len();
    let list = text[start..].split_whitespace().next().unwrap_or("");
    let set: BTreeSet<String> = list.split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect();
    (!set.is_empty()).then_some(set)
}

/// What the firewall currently holds, as far as the app can tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Firewall {
    Absent,
    /// Rules exist. `fingerprint` is `None` for rules without one (from v2).
    Present {
        fingerprint: Option<String>,
    },
    /// The app can't read the firewall on this system.
    Unknown,
}

/// The system state the status is judged from.
#[derive(Debug, Clone)]
pub struct Observed {
    pub hosts: Option<BlockState>,
    pub firewall: Firewall,
}

/// How the last Apply & Enable went, kept in the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastApply {
    pub strict: bool,
    /// False when Enforced mode was on but no game executable was found to scope the rules to.
    pub game_found: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarnReason {
    FirewallMissing,
    FirewallOutdated,
    HostsMissing,
    HostsOutdated,
    NoGame,
}

impl WarnReason {
    /// The text key that explains the problem.
    pub fn text_key(self) -> &'static str {
        match self {
            WarnReason::FirewallMissing => "warn_d",
            WarnReason::FirewallOutdated => "warn_fw_old_d",
            WarnReason::HostsMissing | WarnReason::HostsOutdated => "warn_hosts_d",
            WarnReason::NoGame => "warn_no_game",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Active,
    Partly(WarnReason),
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub health: Health,
    /// Regions in effect. `None` when nothing is enforced.
    pub allowed: Option<BTreeSet<String>>,
}

/// Judges what is in effect from what the hosts file and firewall hold.
pub fn evaluate(obs: &Observed, last: Option<LastApply>, catalog: &Catalog) -> Status {
    let Some(block) = &obs.hosts else {
        return match &obs.firewall {
            Firewall::Present { fingerprint } => Status {
                health: Health::Partly(WarnReason::HostsMissing),
                allowed: fingerprint.as_deref().and_then(parse_fingerprint),
            },
            _ => Status { health: Health::Disabled, allowed: None },
        };
    };
    let allowed = block.allowed_regions(catalog);
    let health = if block.redirected {
        Health::Partly(WarnReason::HostsOutdated)
    } else {
        match &obs.firewall {
            Firewall::Present { fingerprint } => {
                if fingerprint.as_deref().and_then(parse_fingerprint).as_ref() == Some(&allowed) {
                    Health::Active
                } else {
                    Health::Partly(WarnReason::FirewallOutdated)
                }
            }
            Firewall::Absent => match last {
                Some(LastApply { strict: true, game_found: false }) => Health::Partly(WarnReason::NoGame),
                Some(LastApply { strict: true, game_found: true }) => Health::Partly(WarnReason::FirewallMissing),
                _ => Health::Active,
            },
            Firewall::Unknown => Health::Active,
        }
    };
    Status { health, allowed: Some(allowed) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    fn observed(plan: &Plan, firewall: Firewall) -> Observed {
        let c = Catalog::get();
        let text = hosts::write_block("", Some(&plan.hosts_block(c)), &c.managed_hosts(), "\n");
        Observed { hosts: hosts::read_block(&text), firewall }
    }

    #[test]
    fn empty_or_unknown_selections_give_no_plan() {
        let c = Catalog::get();
        assert!(Plan::new(&codes(&[]), true, c).is_none());
        assert!(Plan::new(&codes(&["mars-1"]), true, c).is_none());
    }

    #[test]
    fn blocked_codes_cover_everything_not_allowed() {
        let c = Catalog::get();
        let plan = Plan::new(&codes(&["eu-west-2"]), true, c).expect("plan");
        let blocked = plan.blocked_codes(c);
        assert!(!blocked.contains("eu-west-2"));
        assert!(blocked.contains("us-east-1"));
        assert!(blocked.contains("cn-north-1"));
        assert_eq!(blocked.len(), 14 + c.always_blocked.len());
    }

    #[test]
    fn fingerprints_round_trip() {
        let c = Catalog::get();
        let plan = Plan::new(&codes(&["eu-west-2", "eu-central-1"]), true, c).expect("plan");
        let fp = plan.fingerprint();
        assert_eq!(parse_fingerprint(&format!("Blocks game traffic. {fp}")), Some(plan.allowed.clone()));
        assert_eq!(parse_fingerprint("MakeYourChoice RegionLock"), None);
    }

    #[test]
    fn status_rules() {
        let c = Catalog::get();
        let plan = Plan::new(&codes(&["eu-west-2"]), true, c).expect("plan");
        let other = Plan::new(&codes(&["us-east-1"]), true, c).expect("plan");
        let strict = Some(LastApply { strict: true, game_found: true });

        let fw = Firewall::Present { fingerprint: Some(plan.fingerprint()) };
        assert_eq!(evaluate(&observed(&plan, fw), strict, c).health, Health::Active);

        let missing = evaluate(&observed(&plan, Firewall::Absent), strict, c);
        assert_eq!(missing.health, Health::Partly(WarnReason::FirewallMissing));
        assert_eq!(missing.allowed, Some(plan.allowed.clone()));

        let loose = Some(LastApply { strict: false, game_found: true });
        assert_eq!(evaluate(&observed(&plan, Firewall::Absent), loose, c).health, Health::Active);

        let no_game = Some(LastApply { strict: true, game_found: false });
        assert_eq!(evaluate(&observed(&plan, Firewall::Absent), no_game, c).health, Health::Partly(WarnReason::NoGame));

        let stale = Firewall::Present { fingerprint: Some(other.fingerprint()) };
        assert_eq!(evaluate(&observed(&plan, stale), strict, c).health, Health::Partly(WarnReason::FirewallOutdated));

        let v2 = Firewall::Present { fingerprint: None };
        assert_eq!(evaluate(&observed(&plan, v2), strict, c).health, Health::Partly(WarnReason::FirewallOutdated));

        let off = Observed { hosts: None, firewall: Firewall::Absent };
        assert_eq!(evaluate(&off, strict, c), Status { health: Health::Disabled, allowed: None });

        let orphan = Observed { hosts: None, firewall: Firewall::Present { fingerprint: Some(plan.fingerprint()) } };
        let s = evaluate(&orphan, strict, c);
        assert_eq!(s.health, Health::Partly(WarnReason::HostsMissing));
        assert_eq!(s.allowed, Some(plan.allowed));
    }
}
