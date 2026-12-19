//! Fonts bundled beyond Zürich Sans, which the .slint files import.

use std::sync::Arc;

use slint::fontique_012::fontique::{Blob, GenericFamily};

/// Noto Sans SC, for Chinese. Zürich Sans has no CJK glyphs.
///
/// The full font is 17.8 MB, so this copy keeps only GB 2312 (the common Simplified Chinese
/// characters), CJK punctuation (U+3000–U+303F), fullwidth forms (U+FF01–U+FF5E) and every
/// character of `lang/zh.toml` and `data/regions.toml`, with the whole weight axis: 3.8 MB.
/// It was cut from google/fonts `ofl/notosanssc/NotoSansSC[wght].ttf` (commit 2894aab31764)
/// with the fontTools subsetter, keeping all name records. If the test below fails, cut it again
/// from the full font with the new characters added.
static NOTO_SANS_SC: &[u8] = include_bytes!("../../../assets/fonts/NotoSansSC-Subset.ttf");

/// Puts Noto Sans SC first among the families Slint tries for glyphs that Zürich Sans lacks
/// (`system-ui`, then `sans-serif`). Text keeps Zürich Sans wherever it has the glyph, so Latin
/// letters and digits look the same in every language, and Chinese uses Noto Sans SC on every
/// system instead of whatever CJK font the system would pick.
///
/// Call after the Slint platform is set up and before the first window is created.
pub fn register() {
    let mut collection = slint::fontique_012::shared_collection();
    let noto: Vec<_> = collection
        .register_fonts(Blob::new(Arc::new(NOTO_SANS_SC)), None)
        .into_iter()
        .map(|(family, _)| family)
        .collect();
    for generic in [GenericFamily::SystemUi, GenericFamily::SansSerif] {
        let rest: Vec<_> = collection.generic_families(generic).filter(|f| !noto.contains(f)).collect();
        collection.set_generic_families(generic, noto.iter().copied().chain(rest));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::fontique_012::fontique::{Collection, CollectionOptions};

    #[test]
    fn noto_sans_sc_has_every_chinese_character_the_app_shows() {
        let mut collection = Collection::new(CollectionOptions { system_fonts: false, ..Default::default() });
        let fonts = collection.register_fonts(Blob::new(Arc::new(NOTO_SANS_SC)), None);
        let info = fonts.first().and_then(|(_, infos)| infos.first()).expect("Noto Sans SC loads");
        let charmap = info.charmap_index().charmap(NOTO_SANS_SC).expect("Noto Sans SC has a character map");
        let text = [include_str!("../../../lang/zh.toml"), include_str!("../../../data/regions.toml")].concat();
        let missing: String = text.chars().filter(|&c| u32::from(c) >= 0x2E80 && charmap.map(c).is_none()).collect();
        assert!(missing.is_empty(), "assets/fonts/NotoSansSC-Subset.ttf lacks {missing}");
    }
}
