//! Fonts bundled beyond Zürich Sans, which the .slint files import.

use std::sync::Arc;

use myc_core::i18n::Lang;
use slint::fontique_012::fontique::{Blob, GenericFamily};

/// The family names of the fonts below.
pub const NOTO_SANS_SC: &str = "Noto Sans SC";
pub const NOTO_SANS_JP: &str = "Noto Sans JP";

/// Noto Sans SC, for Chinese. Zürich Sans has no CJK glyphs.
///
/// The full font is 17.8 MB, so this copy keeps only GB 2312 (the common Simplified Chinese
/// characters), CJK punctuation (U+3000–U+303F), fullwidth forms (U+FF01–U+FF5E) and every
/// character of `lang/zh.toml` and `data/regions.toml`, with the whole weight axis: 3.8 MB.
/// It was cut from google/fonts `ofl/notosanssc/NotoSansSC[wght].ttf` (commit 2894aab31764)
/// with the fontTools subsetter, keeping all name records. If the test below fails, cut it again
/// from the full font with the new characters added.
static NOTO_SANS_SC_DATA: &[u8] = include_bytes!("../../../assets/fonts/NotoSansSC-Subset.ttf");

/// Noto Sans JP, for Japanese, which writes many of the characters it shares with Chinese
/// differently.
///
/// The full font is 9.6 MB, so this copy keeps only JIS X 0208 level 1 (the common kanji), kana
/// (U+3040–U+30FF), CJK punctuation (U+3000–U+303F), fullwidth forms (U+FF01–U+FF5E) and every
/// character of `lang/ja.toml` and the Japanese names in `data/regions.toml`, with the whole
/// weight axis: 2.2 MB. It was cut from google/fonts `ofl/notosansjp/NotoSansJP[wght].ttf`
/// (commit 295d98a7a0c1) with HarfBuzz's subsetter, keeping all name records. If the test below
/// fails, cut it again from the full font with the new characters added.
static NOTO_SANS_JP_DATA: &[u8] = include_bytes!("../../../assets/fonts/NotoSansJP-Subset.ttf");

/// Registers the fonts.
///
/// Call after the Slint platform is set up and before the first window is created.
pub fn register() {
    let mut collection = slint::fontique_012::shared_collection();
    for data in [NOTO_SANS_SC_DATA, NOTO_SANS_JP_DATA] {
        collection.register_fonts(Blob::new(Arc::new(data)), None);
    }
    use_for(Lang::En);
}

/// Puts the Noto Sans fonts first among the families Slint tries for glyphs that Zürich Sans
/// lacks (`system-ui`, then `sans-serif`), the one for `lang` before the other. Text keeps Zürich
/// Sans wherever it has the glyph, so Latin letters and digits look the same in every language,
/// and Chinese and Japanese look the same on every system.
pub fn use_for(lang: Lang) {
    let mut collection = slint::fontique_012::shared_collection();
    let names = if lang == Lang::Ja { [NOTO_SANS_JP, NOTO_SANS_SC] } else { [NOTO_SANS_SC, NOTO_SANS_JP] };
    let noto: Vec<_> = names.into_iter().filter_map(|name| collection.family_id(name)).collect();
    for generic in [GenericFamily::SystemUi, GenericFamily::SansSerif] {
        let rest: Vec<_> = collection.generic_families(generic).filter(|f| !noto.contains(f)).collect();
        collection.set_generic_families(generic, noto.iter().copied().chain(rest));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use myc_core::i18n::Texts;
    use myc_core::regions::Catalog;
    use slint::fontique_012::fontique::{Collection, CollectionOptions};

    static ZURICH_SANS: &[u8] = include_bytes!("../../../assets/fonts/ZurichSans-Variable.ttf");

    /// The characters that the app shows in `lang` and `data` (a font) has no glyph for.
    fn missing(data: &'static [u8], family: &str, lang: Lang, keep: impl Fn(char) -> bool) -> String {
        let mut collection = Collection::new(CollectionOptions { system_fonts: false, ..Default::default() });
        let fonts = collection.register_fonts(Blob::new(Arc::new(data)), None);
        assert_eq!(fonts.first().and_then(|(id, _)| collection.family_name(*id)), Some(family));
        let info = fonts.first().and_then(|(_, infos)| infos.first()).expect("the font loads");
        let charmap = info.charmap_index().charmap(data).expect("the font has a character map");
        let mut text: String = Texts::of(lang).keys().map(|(_, text)| text).collect();
        text.extend(Catalog::get().regions.iter().map(|r| r.name.get(lang)));
        text.chars().filter(|&c| keep(c) && charmap.map(c).is_none()).collect()
    }

    fn cjk(c: char) -> bool {
        u32::from(c) >= 0x2E80
    }

    #[test]
    fn noto_sans_sc_has_every_chinese_character_the_app_shows() {
        let missing = missing(NOTO_SANS_SC_DATA, NOTO_SANS_SC, Lang::Zh, cjk);
        assert!(missing.is_empty(), "assets/fonts/NotoSansSC-Subset.ttf lacks {missing}");
    }

    #[test]
    fn noto_sans_jp_has_every_japanese_character_the_app_shows() {
        let missing = missing(NOTO_SANS_JP_DATA, NOTO_SANS_JP, Lang::Ja, cjk);
        assert!(missing.is_empty(), "assets/fonts/NotoSansJP-Subset.ttf lacks {missing}");
    }

    #[test]
    fn zurich_sans_has_every_other_character_the_app_shows() {
        for lang in Lang::ALL {
            let missing = missing(ZURICH_SANS, "Zürich Sans", lang, |c| !cjk(c));
            assert!(missing.is_empty(), "Zürich Sans lacks {missing} for {}", lang.code());
        }
    }
}
