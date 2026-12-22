//! Zürich Sans with its alternative letterforms, for the Alternative letterforms option of the
//! languages written in Cyrillic. The font keeps them in stylistic set ss09 (the Bulgarian forms
//! of в, г, д, ж, з, и, к, л, п, т and others), but Slint can't switch OpenType features on. So
//! the app registers a copy of the font whose character map points straight at the ss09 letters,
//! under its own family name, and the windows switch to that family.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::error::Error;
use std::sync::Arc;

use read_fonts::tables::gsub::{SingleSubst, SubstitutionSubtables};
use read_fonts::types::Tag;
use read_fonts::{FontRef, TableProvider};
use slint::fontique_012::fontique::{Blob, FontInfoOverride, SourceKind};

/// The family the .slint files import.
pub const FAMILY: &str = "Zürich Sans";
/// The copy with the ss09 letters.
const ALT_FAMILY: &str = "Zürich Sans ss09";
/// Only Cyrillic letters change, even where a glyph is shared with another script.
const CYRILLIC: std::ops::RangeInclusive<u32> = 0x0400..=0x052f;

/// The font family for the windows: the copy with the ss09 letters when `alt` is set, else
/// Zürich Sans. Falls back to Zürich Sans if the copy can't be made.
///
/// Call on the UI thread, once a window exists (Slint registers Zürich Sans with the window).
pub fn family(alt: bool) -> &'static str {
    if alt && alt_registered() { ALT_FAMILY } else { FAMILY }
}

/// Makes and registers the copy the first time it is asked for.
fn alt_registered() -> bool {
    thread_local! {
        static REGISTERED: OnceCell<bool> = const { OnceCell::new() };
    }
    REGISTERED.with(|registered| {
        *registered.get_or_init(|| match register_alt() {
            Ok(()) => true,
            Err(e) => {
                log::warn!("alternative letterforms unavailable: {e}");
                false
            }
        })
    })
}

fn register_alt() -> Result<(), Box<dyn Error>> {
    let mut collection = slint::fontique_012::shared_collection();
    let family = collection.family_by_name(FAMILY).ok_or("Zürich Sans isn't registered")?;
    let font = family.fonts().first().ok_or("Zürich Sans has no fonts")?;
    let SourceKind::Memory(blob) = &font.source().kind else {
        return Err("Zürich Sans isn't loaded from memory".into());
    };
    let data = with_ss09_letters(blob.as_ref())?;
    let names = FontInfoOverride { family_name: Some(ALT_FAMILY), ..Default::default() };
    if collection.register_fonts(Blob::new(Arc::new(data)), Some(names)).is_empty() {
        return Err("the copy didn't register".into());
    }
    Ok(())
}

/// `data` (a TrueType font) with the Cyrillic letters that ss09 replaces mapped straight to
/// their replacements, so text gets them with no feature turned on.
fn with_ss09_letters(data: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let font = FontRef::new(data)?;
    let swaps = ss09_swaps(&font)?;
    if swaps.is_empty() {
        return Err("the font has no ss09 letters".into());
    }
    let cmap = font.cmap()?;
    let (_, _, subtable) = cmap.best_subtable().ok_or("the font has no character map")?;
    let mut map: Vec<(u32, u32)> = subtable
        .iter()
        .map(|(c, g)| {
            let g = g.to_u32();
            (c, if CYRILLIC.contains(&c) { swaps.get(&g).copied().unwrap_or(g) } else { g })
        })
        .collect();
    map.sort_unstable();
    map.dedup_by_key(|(c, _)| *c);
    replace_table(data, &font, Tag::new(b"cmap"), &cmap_format12(&map))
}

/// The glyph swaps of the font's ss09 feature (its single substitutions).
fn ss09_swaps(font: &FontRef) -> Result<HashMap<u32, u32>, Box<dyn Error>> {
    let gsub = font.gsub()?;
    let features = gsub.feature_list()?;
    let lookups = gsub.lookup_list()?;
    let mut swaps = HashMap::new();
    for record in features.feature_records().iter().filter(|r| r.feature_tag() == Tag::new(b"ss09")) {
        let feature = record.feature(features.offset_data())?;
        for index in feature.lookup_list_indices() {
            let lookup = lookups.lookups().get(usize::from(index.get()))?;
            let SubstitutionSubtables::Single(subtables) = lookup.subtables()? else { continue };
            for subtable in subtables.iter() {
                match subtable? {
                    SingleSubst::Format1(t) => {
                        let delta = t.delta_glyph_id();
                        for g in t.coverage()?.iter() {
                            swaps.insert(g.to_u32(), u32::from(g.to_u16().wrapping_add_signed(delta)));
                        }
                    }
                    SingleSubst::Format2(t) => {
                        for (g, to) in t.coverage()?.iter().zip(t.substitute_glyph_ids()) {
                            swaps.insert(g.to_u32(), to.get().to_u32());
                        }
                    }
                }
            }
        }
    }
    Ok(swaps)
}

/// A cmap table with one format 12 subtable for `map` (sorted by character, each once), listed
/// under the two full-Unicode encodings that text shapers look for first.
fn cmap_format12(map: &[(u32, u32)]) -> Vec<u8> {
    // Runs of consecutive characters on consecutive glyphs: (first char, last char, first glyph).
    let mut groups: Vec<(u32, u32, u32)> = Vec::new();
    for &(c, g) in map {
        match groups.last_mut() {
            Some((first, last, glyph)) if c == *last + 1 && g == *glyph + (c - *first) => *last = c,
            _ => groups.push((c, c, g)),
        }
    }
    let count = groups.len() as u32;
    let mut out = Vec::with_capacity(36 + 12 * groups.len());
    out.extend(0u16.to_be_bytes()); // cmap version
    out.extend(2u16.to_be_bytes()); // encoding records
    for (platform, encoding) in [(0u16, 4u16), (3, 10)] {
        out.extend(platform.to_be_bytes());
        out.extend(encoding.to_be_bytes());
        out.extend(20u32.to_be_bytes()); // both point at the one subtable after the records
    }
    out.extend(12u16.to_be_bytes()); // format
    out.extend(0u16.to_be_bytes()); // reserved
    out.extend((16 + 12 * count).to_be_bytes()); // subtable length
    out.extend(0u32.to_be_bytes()); // language
    out.extend(count.to_be_bytes());
    for (first, last, glyph) in groups {
        out.extend(first.to_be_bytes());
        out.extend(last.to_be_bytes());
        out.extend(glyph.to_be_bytes());
    }
    out
}

/// `data` with the table `tag` replaced by `table`, which goes at the end of the file. The old
/// table stays in place, unused; readers don't check the whole-file checksum.
fn replace_table(data: &[u8], font: &FontRef, tag: Tag, table: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let index = font.table_directory.table_records().iter().position(|r| r.tag() == tag).ok_or("table not found")?;
    let mut out = data.to_vec();
    out.resize(out.len().next_multiple_of(4), 0);
    let offset = u32::try_from(out.len())?;
    out.extend_from_slice(table);
    out.resize(out.len().next_multiple_of(4), 0);
    // The table records follow the 12-byte header: tag, checksum, offset, length.
    let record = 12 + 16 * index;
    out[record + 4..record + 8].copy_from_slice(&checksum(table).to_be_bytes());
    out[record + 8..record + 12].copy_from_slice(&offset.to_be_bytes());
    out[record + 12..record + 16].copy_from_slice(&u32::try_from(table.len())?.to_be_bytes());
    Ok(out)
}

/// The OpenType table checksum: the sum of its big-endian 32-bit words, zero-padded.
fn checksum(table: &[u8]) -> u32 {
    table.chunks(4).fold(0u32, |sum, chunk| {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    static ZURICH_SANS: &[u8] = include_bytes!("../../../assets/fonts/ZurichSans-Variable.ttf");

    fn glyph(data: &[u8], c: char) -> Option<u32> {
        FontRef::new(data).ok()?.cmap().ok()?.map_codepoint(c).map(|g| g.to_u32())
    }

    #[test]
    fn the_copy_maps_cyrillic_letters_to_their_ss09_forms() {
        let font = FontRef::new(ZURICH_SANS).expect("font");
        let swaps = ss09_swaps(&font).expect("ss09");
        let copy = with_ss09_letters(ZURICH_SANS).expect("copy");
        for c in ['т', 'д', 'и', 'Д'] {
            let before = glyph(ZURICH_SANS, c).expect("mapped");
            assert_eq!(glyph(&copy, c), swaps.get(&before).copied(), "{c}");
            assert_ne!(glyph(&copy, c), Some(before), "{c}");
        }
        for c in ['a', 'g', 'm', '0', 'а', 'о', 'Т', '«'] {
            assert_eq!(glyph(&copy, c), glyph(ZURICH_SANS, c), "{c}");
        }
    }

    #[test]
    fn the_copy_keeps_every_character() {
        let count = |data: &[u8]| {
            let font = FontRef::new(data).expect("font");
            let cmap = font.cmap().expect("cmap");
            let (_, _, subtable) = cmap.best_subtable().expect("subtable");
            subtable.iter().count()
        };
        let copy = with_ss09_letters(ZURICH_SANS).expect("copy");
        assert_eq!(count(&copy), count(ZURICH_SANS));
    }

    #[test]
    fn checksums_pad_the_last_word() {
        assert_eq!(checksum(&[0, 0, 0, 1, 2]), 1 + 0x0200_0000);
    }
}
