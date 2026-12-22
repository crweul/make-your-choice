//! UI languages and their text. Every string lives in `lang/<code>.toml`; the files are embedded at
//! build time, so a missing or broken file is a build or test failure, never a runtime one.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::regions::Group;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lang {
    /// American English, which everything falls back to.
    En,
    EnGb,
    De,
    Fr,
    /// Latin American Spanish.
    Es,
    /// Spanish as in Spain.
    EsEs,
    It,
    Pt,
    PtBr,
    Nl,
    Vl,
    Lb,
    Pl,
    Ru,
    Uk,
    Bg,
    Ja,
    Zh,
}

impl Lang {
    pub const ALL: [Lang; 18] = [
        Lang::En,
        Lang::EnGb,
        Lang::De,
        Lang::Fr,
        Lang::Es,
        Lang::EsEs,
        Lang::It,
        Lang::Pt,
        Lang::PtBr,
        Lang::Nl,
        Lang::Vl,
        Lang::Lb,
        Lang::Pl,
        Lang::Ru,
        Lang::Uk,
        Lang::Bg,
        Lang::Ja,
        Lang::Zh,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::EnGb => "en-gb",
            Lang::De => "de",
            Lang::Fr => "fr",
            Lang::Es => "es",
            Lang::EsEs => "es-es",
            Lang::It => "it",
            Lang::Pt => "pt",
            Lang::PtBr => "pt-br",
            Lang::Nl => "nl",
            Lang::Vl => "vl",
            Lang::Lb => "lb",
            Lang::Pl => "pl",
            Lang::Ru => "ru",
            Lang::Uk => "uk",
            Lang::Bg => "bg",
            Lang::Ja => "ja",
            Lang::Zh => "zh",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|l| *l == self).unwrap_or(0)
    }

    /// The languages as the language list shows them: by part of the world, each part sorted
    /// alphabetically.
    pub fn listed() -> &'static [Lang] {
        static LISTED: OnceLock<Vec<Lang>> = OnceLock::new();
        LISTED.get_or_init(|| {
            let mut langs = Self::ALL.to_vec();
            let part = |l: Lang| Self::PARTS.iter().position(|p| *p == l.part());
            langs.sort_by_key(|l| (part(*l), l.sort_name().to_lowercase()));
            langs
        })
    }

    /// The parts of the world in the language list, in order.
    const PARTS: [Group; 3] = [Group::Americas, Group::Europe, Group::Asia];

    /// The part of the world the language list has the language under.
    pub fn part(self) -> Group {
        match self {
            Lang::En | Lang::Es | Lang::PtBr => Group::Americas,
            Lang::Ja | Lang::Zh => Group::Asia,
            _ => Group::Europe,
        }
    }

    /// The language's own name in plain Latin letters. Sorting by it puts every language where its
    /// name sounds like it belongs, whatever its script: Български among the Bs.
    fn sort_name(self) -> &'static str {
        match self {
            Lang::Fr => "Francais",
            Lang::Es => "Espanol (Latinoamerica)",
            Lang::EsEs => "Espanol",
            Lang::Pt => "Portugues",
            Lang::PtBr => "Portugues (Brasil)",
            Lang::Lb => "Letzebuergesch",
            Lang::Ru => "Russkiy",
            Lang::Uk => "Ukrainska",
            Lang::Bg => "Balgarski",
            Lang::Ja => "Nihongo",
            Lang::Zh => "Jianti Zhongwen",
            _ => Texts::of(self).get("language_name"),
        }
    }

    /// Whether the language is written in Cyrillic letters.
    pub fn cyrillic(self) -> bool {
        matches!(self, Lang::Ru | Lang::Uk | Lang::Bg)
    }

    /// Whether the language's own form of the Cyrillic letters is the font's alternative one.
    pub fn alt_letterforms(self) -> bool {
        self == Lang::Bg
    }

    /// The UI language for a system locale such as `de-AT` or `es_MX.UTF-8`, if we have it.
    /// English is American in North America and the Philippines, and British everywhere else.
    /// Chinese is Simplified only: Traditional Chinese locales (`zh-Hant`, Taiwan, Hong Kong,
    /// Macau) get no match, so they use English rather than the other script.
    pub fn from_locale(locale: &str) -> Option<Lang> {
        let tags = locale.split(['.', '@']).next()?;
        let mut subtags = tags.split(['-', '_']).map(str::to_ascii_lowercase);
        let primary = subtags.next()?;
        let rest: Vec<String> = subtags.collect();
        let has = |tag: &str| rest.iter().any(|s| s == tag);
        // A two-letter country or a three-digit area, such as 419 for Latin America.
        let region = rest.iter().any(|s| s.len() == 2 || (s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit())));
        match primary.as_str() {
            "en" if region && !["us", "ca", "ph", "pr", "gu"].into_iter().any(has) => Some(Lang::EnGb),
            "es" if !region || has("es") => Some(Lang::EsEs),
            "pt" if has("br") => Some(Lang::PtBr),
            "nl" if has("be") => Some(Lang::Vl),
            "zh" => {
                let traditional = !has("hans") && ["hant", "tw", "hk", "mo"].into_iter().any(has);
                (!traditional).then_some(Lang::Zh)
            }
            _ => Self::ALL.into_iter().find(|l| l.code() == primary),
        }
    }

    fn source(self) -> &'static str {
        match self {
            Lang::En => include_str!("../../../lang/en.toml"),
            Lang::EnGb => include_str!("../../../lang/en-gb.toml"),
            Lang::De => include_str!("../../../lang/de.toml"),
            Lang::Fr => include_str!("../../../lang/fr.toml"),
            Lang::Es => include_str!("../../../lang/es.toml"),
            Lang::EsEs => include_str!("../../../lang/es-es.toml"),
            Lang::It => include_str!("../../../lang/it.toml"),
            Lang::Pt => include_str!("../../../lang/pt.toml"),
            Lang::PtBr => include_str!("../../../lang/pt-br.toml"),
            Lang::Nl => include_str!("../../../lang/nl.toml"),
            Lang::Vl => include_str!("../../../lang/vl.toml"),
            Lang::Lb => include_str!("../../../lang/lb.toml"),
            Lang::Pl => include_str!("../../../lang/pl.toml"),
            Lang::Ru => include_str!("../../../lang/ru.toml"),
            Lang::Uk => include_str!("../../../lang/uk.toml"),
            Lang::Bg => include_str!("../../../lang/bg.toml"),
            Lang::Ja => include_str!("../../../lang/ja.toml"),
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
    use crate::regions::Catalog;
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

    /// Zürich Sans joins i and j itself only in text marked as Dutch, and Slint can't mark text.
    /// The single letters have the same joined glyphs.
    #[test]
    fn dutch_and_flemish_write_ij_as_one_letter() {
        for lang in [Lang::Nl, Lang::Vl] {
            let texts = Texts::of(lang).keys().map(|(_, text)| text);
            let regions = Catalog::get().regions.iter().map(|r| r.name.get(lang));
            for text in texts.chain(regions) {
                assert!(!text.to_lowercase().contains("ij"), "write ĳ or Ĳ in {}: {text}", lang.code());
            }
        }
    }

    #[test]
    fn languages_are_listed_by_part_of_the_world_then_alphabetically() {
        let names = |part| -> Vec<&str> {
            let langs = Lang::listed().iter().filter(|l| l.part() == part);
            langs.map(|l| Texts::of(*l).get("language_name")).collect()
        };
        let americas = ["English (US)", "Español (Latinoamérica)", "Português (Brasil)"];
        let europe = [
            "Български",
            "Deutsch",
            "English",
            "Español",
            "Français",
            "Italiano",
            "Lëtzebuergesch",
            "Nederlands",
            "Polski",
            "Português",
            "Русский",
            "Українська",
            "Vlaams",
        ];
        let asia = ["简体中文", "日本語"];
        assert_eq!(names(Group::Americas), americas);
        assert_eq!(names(Group::Europe), europe);
        assert_eq!(names(Group::Asia), asia);
        let all: Vec<&str> = Lang::listed().iter().map(|l| Texts::of(*l).get("language_name")).collect();
        assert_eq!(all, [&americas[..], &europe, &asia].concat());
        assert_eq!(all.len(), Lang::ALL.len());
        for lang in Lang::ALL {
            assert!(lang.sort_name().is_ascii(), "{} needs a name in plain Latin letters to sort by", lang.code());
        }
    }

    #[test]
    fn settings_store_the_language_code() {
        for lang in Lang::ALL {
            assert_eq!(serde_json::to_value(lang).expect("a string"), lang.code());
        }
    }

    #[test]
    fn locales_map_to_languages() {
        assert_eq!(Lang::from_locale("de-AT"), Some(Lang::De));
        assert_eq!(Lang::from_locale("es_MX.UTF-8"), Some(Lang::Es));
        assert_eq!(Lang::from_locale("es-419"), Some(Lang::Es));
        assert_eq!(Lang::from_locale("es-ES_tradnl"), Some(Lang::EsEs));
        assert_eq!(Lang::from_locale("es"), Some(Lang::EsEs));
        assert_eq!(Lang::from_locale("en"), Some(Lang::En));
        assert_eq!(Lang::from_locale("en_US.UTF-8"), Some(Lang::En));
        assert_eq!(Lang::from_locale("en-CA"), Some(Lang::En));
        assert_eq!(Lang::from_locale("en-GB"), Some(Lang::EnGb));
        assert_eq!(Lang::from_locale("en-AU"), Some(Lang::EnGb));
        assert_eq!(Lang::from_locale("en-001"), Some(Lang::EnGb));
        assert_eq!(Lang::from_locale("it-IT"), Some(Lang::It));
        assert_eq!(Lang::from_locale("pt-PT"), Some(Lang::Pt));
        assert_eq!(Lang::from_locale("pt_BR.UTF-8"), Some(Lang::PtBr));
        assert_eq!(Lang::from_locale("nl-NL"), Some(Lang::Nl));
        assert_eq!(Lang::from_locale("nl-BE"), Some(Lang::Vl));
        assert_eq!(Lang::from_locale("lb-LU"), Some(Lang::Lb));
        assert_eq!(Lang::from_locale("uk-UA"), Some(Lang::Uk));
        assert_eq!(Lang::from_locale("bg-BG"), Some(Lang::Bg));
        assert_eq!(Lang::from_locale("ja-JP"), Some(Lang::Ja));
        assert_eq!(Lang::from_locale("cs-CZ"), None);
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
