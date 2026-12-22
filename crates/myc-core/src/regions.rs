//! The region catalog from `data/regions.toml`.

use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

use serde::Deserialize;

use crate::i18n::Lang;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    Europe,
    Americas,
    Asia,
    Oceania,
}

impl Group {
    pub const ALL: [Group; 4] = [Group::Europe, Group::Americas, Group::Asia, Group::Oceania];

    /// The text key for the group's heading.
    pub fn text_key(self) -> &'static str {
        match self {
            Group::Europe => "group_europe",
            Group::Americas => "group_americas",
            Group::Asia => "group_asia",
            Group::Oceania => "group_oceania",
        }
    }
}

/// A region's name in every language.
#[derive(Debug, Clone, Deserialize)]
pub struct Names(HashMap<Lang, String>);

impl Names {
    pub fn get(&self, lang: Lang) -> &str {
        self.0.get(&lang).or_else(|| self.0.get(&Lang::En)).map_or("", String::as_str)
    }
}

/// A region the user can pick.
#[derive(Debug, Clone, Deserialize)]
pub struct Region {
    pub code: String,
    pub group: Group,
    pub hosts: Vec<String>,
    pub name: Names,
}

impl Region {
    /// The UDP ping beacon host (`gamelift-ping.<code>.api.aws`).
    pub fn ping_host(&self) -> &str {
        self.hosts.iter().find(|h| h.starts_with("gamelift-ping.")).unwrap_or(&self.hosts[0])
    }

    /// The service host, used for the TCP latency fallback.
    pub fn service_host(&self) -> &str {
        self.hosts.iter().find(|h| !h.starts_with("gamelift-ping.")).unwrap_or(&self.hosts[0])
    }
}

/// A region the game doesn't offer. Always blocked and never shown.
#[derive(Debug, Clone, Deserialize)]
pub struct HiddenRegion {
    pub code: String,
    pub hosts: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Catalog {
    #[serde(rename = "region")]
    pub regions: Vec<Region>,
    pub always_blocked: Vec<HiddenRegion>,
}

impl Catalog {
    /// The built-in catalog.
    pub fn get() -> &'static Catalog {
        static CATALOG: OnceLock<Catalog> = OnceLock::new();
        CATALOG.get_or_init(|| {
            toml::from_str(include_str!("../../../data/regions.toml"))
                .unwrap_or_else(|e| panic!("data/regions.toml is invalid: {e}"))
        })
    }

    pub fn find(&self, code: &str) -> Option<&Region> {
        self.regions.iter().find(|r| r.code == code)
    }

    pub fn in_group(&self, group: Group) -> impl Iterator<Item = &Region> {
        self.regions.iter().filter(move |r| r.group == group)
    }

    /// Codes of every region the user can pick.
    pub fn codes(&self) -> BTreeSet<String> {
        self.regions.iter().map(|r| r.code.clone()).collect()
    }

    /// Only codes that are in the catalog, in catalog order, without duplicates.
    pub fn sanitize<'a>(&self, codes: impl IntoIterator<Item = &'a String>) -> Vec<String> {
        let wanted: BTreeSet<&str> = codes.into_iter().map(String::as_str).collect();
        self.regions.iter().filter(|r| wanted.contains(r.code.as_str())).map(|r| r.code.clone()).collect()
    }

    /// The display name of any AWS region code: the catalog's city name when we have it, an
    /// English AWS name for other regions, or the code itself.
    pub fn city(&self, code: &str, lang: Lang) -> String {
        if let Some(r) = self.find(code) {
            return r.name.get(lang).to_owned();
        }
        aws_region_name(code).map(str::to_owned).unwrap_or_else(|| code.to_owned())
    }

    /// Every hostname the app manages, lower-case.
    pub fn managed_hosts(&self) -> BTreeSet<String> {
        self.regions
            .iter()
            .flat_map(|r| r.hosts.iter())
            .chain(self.always_blocked.iter().flat_map(|r| r.hosts.iter()))
            .map(|h| h.to_ascii_lowercase())
            .collect()
    }
}

/// Short English names for AWS regions outside the catalog, shown when the game connects there.
pub fn aws_region_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "af-south-1" => "Cape Town",
        "ap-northeast-3" => "Osaka",
        "ap-south-2" => "Hyderabad",
        "ap-southeast-3" => "Jakarta",
        "ap-southeast-4" => "Melbourne",
        "ap-southeast-5" => "Malaysia",
        "ap-southeast-7" => "Thailand",
        "ca-west-1" => "Calgary",
        "eu-central-2" => "Zurich",
        "eu-north-1" => "Stockholm",
        "eu-south-1" => "Milan",
        "eu-south-2" => "Spain",
        "eu-west-3" => "Paris",
        "il-central-1" => "Tel Aviv",
        "me-central-1" => "UAE",
        "me-south-1" => "Bahrain",
        "mx-central-1" => "Mexico",
        "cn-north-1" => "Beijing",
        "cn-northwest-1" => "Ningxia",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_fifteen_unique_regions_in_four_groups() {
        let c = Catalog::get();
        assert_eq!(c.regions.len(), 15);
        assert_eq!(c.codes().len(), 15);
        for g in Group::ALL {
            assert!(c.in_group(g).count() > 0, "{g:?} is empty");
        }
        for r in &c.regions {
            assert_eq!(r.hosts.len(), 2, "{}", r.code);
            assert!(r.ping_host().starts_with("gamelift-ping."), "{}", r.code);
        }
    }

    #[test]
    fn every_region_has_a_name_in_every_language() {
        for r in &Catalog::get().regions {
            for lang in Lang::ALL {
                assert!(r.name.0.get(&lang).is_some_and(|n| !n.is_empty()), "{} in {}", r.code, lang.code());
            }
        }
    }

    #[test]
    fn frankfurt_is_always_frankfurt_am_main() {
        let c = Catalog::get();
        assert_eq!(c.city("eu-central-1", Lang::En), "Frankfurt am Main");
        assert_eq!(c.city("eu-central-1", Lang::De), "Frankfurt am Main");
        assert!(c.city("eu-central-1", Lang::Fr).contains("Main"));
        assert_eq!(c.city("eu-central-1", Lang::Pl), "Frankfurt nad Menem");
        assert_eq!(c.city("eu-central-1", Lang::Zh), "美因河畔法兰克福");
    }

    #[test]
    fn hidden_regions_never_overlap_pickable_ones() {
        let c = Catalog::get();
        let codes = c.codes();
        assert!(c.always_blocked.iter().all(|h| !codes.contains(&h.code)));
    }

    #[test]
    fn unknown_codes_fall_back_gracefully() {
        let c = Catalog::get();
        assert_eq!(c.city("eu-west-3", Lang::En), "Paris");
        assert_eq!(c.city("xx-made-up-9", Lang::En), "xx-made-up-9");
        assert_eq!(
            c.sanitize(&["us-east-1".to_owned(), "bogus".to_owned(), "eu-west-2".to_owned()]),
            vec!["eu-west-2", "us-east-1"]
        );
    }
}
