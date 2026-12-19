//! UI languages and their text. Every string lives in `lang/<code>.toml`; the files are embedded at
//! build time, so a missing or broken file is a build or test failure, never a runtime one.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    En,
    De,
    Fr,
    Es,
    Ru,
    Pl,
    Zh,
}

impl Lang {
    pub const ALL: [Lang; 7] = [Lang::En, Lang::De, Lang::Fr, Lang::Es, Lang::Ru, Lang::Pl, Lang::Zh];

    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::De => "de",
            Lang::Fr => "fr",
            Lang::Es => "es",
            Lang::Ru => "ru",
            Lang::Pl => "pl",
            Lang::Zh => "zh",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|l| *l == self).unwrap_or(0)
    }

    /// The UI language for a system locale such as `de-AT` or `es_MX.UTF-8`, if we have it.
    /// Chinese is Simplified only: Traditional Chinese locales (`zh-Hant`, Taiwan, Hong Kong,
    /// Macau) get no match, so they use English rather than the other script.
    pub fn from_locale(locale: &str) -> Option<Lang> {
        let tags = locale.split(['.', '@']).next()?;
        let mut subtags = tags.split(['-', '_']).map(str::to_ascii_lowercase);
        let primary = subtags.next()?;
        if primary == "zh" {
            let rest: Vec<String> = subtags.collect();
            let has = |tag: &str| rest.iter().any(|s| s == tag);
            let traditional = !has("hans") && ["hant", "tw", "hk", "mo"].into_iter().any(has);
            return (!traditional).then_some(Lang::Zh);
        }
        Self::ALL.into_iter().find(|l| l.code() == primary)
    }

    fn source(self) -> &'static str {
        match self {
            Lang::En => include_str!("../../../lang/en.toml"),
            Lang::De => include_str!("../../../lang/de.toml"),
            Lang::Fr => include_str!("../../../lang/fr.toml"),
            Lang::Es => include_str!("../../../lang/es.toml"),
            Lang::Ru => include_str!("../../../lang/ru.toml"),
            Lang::Pl => include_str!("../../../lang/pl.toml"),
            Lang::Zh => include_str!("../../../lang/zh.toml"),
        }
    }
}

/// The text of one language. Look strings up with [`Texts::get`].
#[derive(Debug)]
pub struct Texts {
    pub lang: Lang,
    map: HashMap<String, String>,
}

impl Texts {
    /// The texts for `lang`, parsed once and kept for the life of the process.
    pub fn of(lang: Lang) -> &'static Texts {
        static CELLS: [OnceLock<Texts>; Lang::ALL.len()] = [const { OnceLock::new() }; Lang::ALL.len()];
        CELLS[lang.index()].get_or_init(|| Texts::parse(lang))
    }

    fn parse(lang: Lang) -> Texts {
        let table: toml::Table =
            toml::from_str(lang.source()).unwrap_or_else(|e| panic!("lang/{}.toml is invalid: {e}", lang.code()));
        let map = table.into_iter().filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_owned()))).collect();
        Texts { lang, map }
    }

    /// The string for `key`. Falls back to English, then to the key itself, so a gap never panics.
    pub fn get(&self, key: &str) -> &str {
        if let Some(s) = self.map.get(key) {
            return s;
        }
        if self.lang != Lang::En
            && let Some(s) = Texts::of(Lang::En).map.get(key)
        {
            return s;
        }
        log::warn!("missing text key {key}");
        // Leaking a short key once is fine; it only happens for a programming error.
        Box::leak(key.to_owned().into_boxed_str())
    }

    /// `get(key)` with `{name}` placeholders filled from `args`.
    pub fn fill(&self, key: &str, args: &[(&str, &str)]) -> String {
        fill(self.get(key), args)
    }

    /// Every key, for building the UI's text struct.
    pub fn keys(&self) -> impl Iterator<Item = (&str, &str)> {
        self.map.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
}

/// Replaces `{name}` placeholders in `template`.
pub fn fill(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end) => {
                let name = &after[..end];
                match args.iter().find(|(k, _)| *k == name) {
                    Some((_, v)) => out.push_str(v),
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn placeholders(s: &str) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        let mut rest = s;
        while let Some(i) = rest.find('{') {
            let after = &rest[i + 1..];
            if let Some(j) = after.find('}') {
                set.insert(after[..j].to_owned());
                rest = &after[j + 1..];
            } else {
                break;
            }
        }
        set
    }

    #[test]
    fn every_language_has_the_same_keys_and_placeholders() {
        let en = Texts::of(Lang::En);
        let en_keys: BTreeSet<_> = en.keys().map(|(k, _)| k.to_owned()).collect();
        for lang in Lang::ALL {
            let t = Texts::of(lang);
            let keys: BTreeSet<_> = t.keys().map(|(k, _)| k.to_owned()).collect();
            assert_eq!(keys, en_keys, "keys differ in {}", lang.code());
            for (k, v) in en.keys() {
                assert_eq!(placeholders(t.get(k)), placeholders(v), "{k} in {}", lang.code());
                assert!(!t.get(k).trim().is_empty(), "{k} is empty in {}", lang.code());
            }
        }
    }

    #[test]
    fn locales_map_to_languages() {
        assert_eq!(Lang::from_locale("de-AT"), Some(Lang::De));
        assert_eq!(Lang::from_locale("es_MX.UTF-8"), Some(Lang::Es));
        assert_eq!(Lang::from_locale("en"), Some(Lang::En));
        assert_eq!(Lang::from_locale("it-IT"), None);
        assert_eq!(Lang::from_locale("pl-PL"), Some(Lang::Pl));
        assert_eq!(Lang::from_locale("pl_PL.UTF-8"), Some(Lang::Pl));
        assert_eq!(Lang::from_locale("zh"), Some(Lang::Zh));
        assert_eq!(Lang::from_locale("zh-CN"), Some(Lang::Zh));
        assert_eq!(Lang::from_locale("zh_SG.UTF-8"), Some(Lang::Zh));
        assert_eq!(Lang::from_locale("zh-Hans-HK"), Some(Lang::Zh));
        assert_eq!(Lang::from_locale("zh-TW"), None);
        assert_eq!(Lang::from_locale("zh_HK.UTF-8"), None);
        assert_eq!(Lang::from_locale("zh-Hant"), None);
    }

    #[test]
    fn fill_replaces_known_placeholders_only() {
        assert_eq!(fill("{n} of {m}", &[("n", "2"), ("m", "3")]), "2 of 3");
        assert_eq!(fill("keep {x}", &[]), "keep {x}");
        assert_eq!(fill("open {", &[]), "open {");
    }

    #[test]
    fn apply_button_text_matches_the_design() {
        assert_eq!(Texts::of(Lang::En).get("apply"), "Apply & Enable");
        assert_eq!(Texts::of(Lang::En).get("disable"), "Disable");
    }
}
