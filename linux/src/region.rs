// The single source of truth for region metadata, mirroring the Windows RegionCatalog: display
// name, AWS code, list group and the two GameLift endpoints. Order matters: the server list and
// the hosts file are written in this order.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Europe,
    Americas,
    Asia,
    Oceania,
}

impl Group {
    pub const ORDER: [Group; 4] = [Group::Europe, Group::Americas, Group::Asia, Group::Oceania];

    pub fn label(self) -> &'static str {
        match self {
            Group::Europe => "Europe",
            Group::Americas => "The Americas",
            Group::Asia => "Asia (Excl. Cn)",
            Group::Oceania => "Oceania",
        }
    }

    pub fn index(self) -> usize {
        Group::ORDER.iter().position(|g| *g == self).unwrap_or(0)
    }
}

#[derive(Debug)]
pub struct Region {
    pub name: &'static str,
    pub code: &'static str,
    /// None for regions that are always blocked and never shown.
    pub group: Option<Group>,
    /// hosts[0] is the GameLift service endpoint, hosts[1] the UDP ping beacon.
    pub hosts: [&'static str; 2],
}

impl Region {
    pub fn is_selectable(&self) -> bool {
        self.group.is_some()
    }
    /// "Ohio" from "US East (Ohio)", for the tray and notifications.
    pub fn short_name(&self) -> &'static str {
        match (self.name.find('('), self.name.rfind(')')) {
            (Some(a), Some(b)) if b > a + 1 => &self.name[a + 1..b],
            _ => self.name,
        }
    }
}

macro_rules! region {
    ($name:expr, $code:expr, $group:expr) => {
        Region {
            name: $name,
            code: $code,
            group: $group,
            hosts: [
                concat!("gamelift.", $code, ".amazonaws.com"),
                concat!("gamelift-ping.", $code, ".api.aws"),
            ],
        }
    };
}

pub static ALL: &[Region] = &[
    // Europe
    region!("Europe (London)", "eu-west-2", Some(Group::Europe)),
    region!("Europe (Ireland)", "eu-west-1", Some(Group::Europe)),
    region!("Europe (Frankfurt am Main)", "eu-central-1", Some(Group::Europe)),
    // The Americas
    region!("US East (N. Virginia)", "us-east-1", Some(Group::Americas)),
    region!("US East (Ohio)", "us-east-2", Some(Group::Americas)),
    region!("US West (N. California)", "us-west-1", Some(Group::Americas)),
    region!("US West (Oregon)", "us-west-2", Some(Group::Americas)),
    region!("Canada (Central)", "ca-central-1", Some(Group::Americas)),
    region!("South America (São Paulo)", "sa-east-1", Some(Group::Americas)),
    // Asia (excluding Mainland China)
    region!("Asia Pacific (Tokyo)", "ap-northeast-1", Some(Group::Asia)),
    region!("Asia Pacific (Seoul)", "ap-northeast-2", Some(Group::Asia)),
    region!("Asia Pacific (Mumbai)", "ap-south-1", Some(Group::Asia)),
    region!("Asia Pacific (Singapore)", "ap-southeast-1", Some(Group::Asia)),
    // Hong Kong's GameLift service host doesn't resolve; DBD uses the EC2 endpoint there.
    Region {
        name: "Asia Pacific (Hong Kong)",
        code: "ap-east-1",
        group: Some(Group::Asia),
        hosts: ["ec2.ap-east-1.amazonaws.com", "gamelift-ping.ap-east-1.api.aws"],
    },
    // Oceania
    region!("Asia Pacific (Sydney)", "ap-southeast-2", Some(Group::Oceania)),
    // Always blocked: DBD doesn't use these, so they aren't shown. Blocked for stability.
    region!("Africa (Cape Town)", "af-south-1", None),
    region!("Asia Pacific (Osaka)", "ap-northeast-3", None),
    region!("Europe (Stockholm)", "eu-north-1", None),
    region!("Europe (Paris)", "eu-west-3", None),
    region!("Europe (Milan)", "eu-south-1", None),
    region!("Middle East (Bahrain)", "me-south-1", None),
    region!("Asia Pacific (Malaysia)", "ap-southeast-5", None),
    region!("Asia Pacific (Thailand)", "ap-southeast-7", None),
    Region {
        name: "China (Beijing)",
        code: "cn-north-1",
        group: None,
        hosts: ["gamelift.cn-north-1.amazonaws.com.cn", "gamelift-ping.cn-north-1.api.aws"],
    },
    Region {
        name: "China (Ningxia)",
        code: "cn-northwest-1",
        group: None,
        hosts: ["gamelift.cn-northwest-1.amazonaws.com.cn", "gamelift-ping.cn-northwest-1.api.aws"],
    },
];

pub fn selectable() -> impl Iterator<Item = &'static Region> {
    ALL.iter().filter(|r| r.is_selectable())
}

pub fn by_name(name: &str) -> Option<&'static Region> {
    ALL.iter().find(|r| r.name == name)
}

pub fn by_code(code: &str) -> Option<&'static Region> {
    ALL.iter().find(|r| r.code == code)
}

/// Readable name for an AWS region code: the catalog name, a known name for regions DBD doesn't
/// use (they can still turn up through reverse DNS), or the bare code.
pub fn pretty_name(code: &str) -> String {
    if let Some(r) = by_code(code) {
        return r.name.to_string();
    }
    match code {
        "ap-south-2" => "Asia Pacific (Hyderabad)",
        "ap-southeast-3" => "Asia Pacific (Jakarta)",
        "ap-southeast-4" => "Asia Pacific (Melbourne)",
        "ca-west-1" => "Canada West (Calgary)",
        "eu-central-2" => "Europe (Zurich)",
        "eu-south-2" => "Europe (Spain)",
        "il-central-1" => "Israel (Tel Aviv)",
        "me-central-1" => "Middle East (UAE)",
        "mx-central-1" => "Mexico (Central)",
        other => other,
    }
    .to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ApplyMode {
    #[default]
    Gatekeep,
    /// Gatekeep hosts entries PLUS an nftables lock on unchosen regions' game servers.
    Enforced,
    UniversalRedirect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BlockMode {
    #[default]
    Both,
    OnlyPing,
    OnlyService,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_consistent() {
        let mut names = std::collections::HashSet::new();
        let mut codes = std::collections::HashSet::new();
        for r in ALL {
            assert!(names.insert(r.name), "duplicate name {}", r.name);
            assert!(codes.insert(r.code), "duplicate code {}", r.code);
            assert!(r.hosts[1].contains(r.code), "{} ping host", r.name);
            assert!(r.hosts[0].contains(r.code), "{} service host", r.name);
        }
        assert_eq!(selectable().count(), 15);
        assert_eq!(by_code("us-east-2").unwrap().short_name(), "Ohio");
        assert_eq!(pretty_name("eu-west-2"), "Europe (London)");
        assert_eq!(pretty_name("mx-central-1"), "Mexico (Central)");
        assert_eq!(pretty_name("xx-test-9"), "xx-test-9");
        assert!(!by_name("China (Beijing)").unwrap().is_selectable());
        assert!(by_name("Canada (Central)").unwrap().is_selectable());
    }
}
