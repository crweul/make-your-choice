//! The language list in Preferences: Automatic, then every language in its own name, by part of
//! the world, with the flag of the country it is from.

use myc_core::i18n::{Lang, Texts};
use slint::Image;

use crate::model::State;
use crate::{Choice, fonts, letterforms};

/// The choices of the list, in the order [`at`] and [`index`] count in.
///
/// Call once a window exists: Български is written with the alternative letterforms, which are
/// made from the window's font.
pub fn choices(state: &State) -> Vec<Choice> {
    let mut choices = vec![Choice { text: state.tx().get("auto").into(), ..Choice::default() }];
    let mut part = None;
    let mut headings = 0;
    for &lang in Lang::listed() {
        let mut choice = Choice {
            text: Texts::of(lang).get("language_name").into(),
            font: font(lang).into(),
            flag: flag(lang),
            ..Choice::default()
        };
        if part != Some(lang.part()) {
            part = Some(lang.part());
            headings += 1;
            choice.heading = state.tx().get(lang.part().text_key()).into();
        }
        choice.headings = headings;
        choices.push(choice);
    }
    choices
}

/// The setting that the choice at `index` stands for; `None` is Automatic.
pub fn at(index: i32) -> Option<Lang> {
    usize::try_from(index - 1).ok().and_then(|i| Lang::listed().get(i).copied())
}

/// The place of a setting in the list.
pub fn index(language: Option<Lang>) -> i32 {
    language.and_then(|lang| Lang::listed().iter().position(|l| *l == lang)).map_or(0, |i| i as i32 + 1)
}

/// The font family for a language's name, so that it looks the same whatever the UI's language
/// and letterforms are. Empty: the window's own.
fn font(lang: Lang) -> &'static str {
    match lang {
        Lang::Ja => fonts::NOTO_SANS_JP,
        Lang::Zh => fonts::NOTO_SANS_SC,
        _ if lang.cyrillic() => letterforms::family(lang.alt_letterforms()),
        _ => "",
    }
}

/// The flag of the country a language is from: Twemoji's, drawn as osu!'s website does
/// (`assets/flags/LICENSE` says how).
fn flag(lang: Lang) -> Image {
    let svg: &[u8] = match lang {
        Lang::En => include_bytes!("../../../assets/flags/us.svg"),
        Lang::EnGb => include_bytes!("../../../assets/flags/gb.svg"),
        Lang::De => include_bytes!("../../../assets/flags/de.svg"),
        Lang::Fr => include_bytes!("../../../assets/flags/fr.svg"),
        Lang::Es => include_bytes!("../../../assets/flags/mx.svg"),
        Lang::EsEs => include_bytes!("../../../assets/flags/es.svg"),
        Lang::It => include_bytes!("../../../assets/flags/it.svg"),
        Lang::Pt => include_bytes!("../../../assets/flags/pt.svg"),
        Lang::PtBr => include_bytes!("../../../assets/flags/br.svg"),
        Lang::Nl => include_bytes!("../../../assets/flags/nl.svg"),
        Lang::Vl => include_bytes!("../../../assets/flags/be.svg"),
        Lang::Lb => include_bytes!("../../../assets/flags/lu.svg"),
        Lang::Pl => include_bytes!("../../../assets/flags/pl.svg"),
        Lang::Ru => include_bytes!("../../../assets/flags/ru.svg"),
        Lang::Uk => include_bytes!("../../../assets/flags/ua.svg"),
        Lang::Bg => include_bytes!("../../../assets/flags/bg.svg"),
        Lang::Ja => include_bytes!("../../../assets/flags/jp.svg"),
        Lang::Zh => include_bytes!("../../../assets/flags/cn.svg"),
    };
    Image::load_from_svg_data(svg).unwrap_or_else(|e| {
        log::warn!("the flag of {} doesn't load: {e}", lang.code());
        Image::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_maps_to_the_setting_and_back() {
        assert_eq!(at(0), None);
        assert_eq!(index(None), 0);
        assert_eq!(at(Lang::ALL.len() as i32 + 1), None);
        for lang in Lang::ALL {
            assert_eq!(at(index(Some(lang))), Some(lang));
        }
    }

    #[test]
    fn every_flag_loads_in_the_same_shape() {
        for lang in Lang::ALL {
            let size = flag(lang).size();
            assert_eq!((size.width, size.height), (36, 26), "{}", lang.code());
        }
    }
}
