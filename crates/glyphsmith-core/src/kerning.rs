//! Kerning between two glyphs as the font defines it, from GPOS pair adjustments under the
//! `kern` feature or else the older `kern` table.
//!
//! See <https://learn.microsoft.com/en-us/typography/opentype/spec/gpos#lookup-type-2-pair-adjustment-positioning-subtable>.

use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
use ttf_parser::opentype_layout::LookupIndex;
use ttf_parser::{Face, GlyphId, Tag};

const KERN_FEATURE: Tag = Tag::from_bytes(b"kern");

/// The pair adjustments of one font, looked up once so each pair is cheap.
pub struct Kerning<'a> {
    face: &'a Face<'a>,
    /// Each GPOS lookup the `kern` feature uses, with its pair subtables in order.
    lookups: Vec<Vec<PairAdjustment<'a>>>,
}

impl<'a> Kerning<'a> {
    pub fn new(face: &'a Face<'a>) -> Self {
        let mut lookups = Vec::new();

        if let Some(gpos) = face.tables().gpos {
            let mut indices: Vec<LookupIndex> = gpos
                .features
                .into_iter()
                .filter(|feature| feature.tag == KERN_FEATURE)
                .flat_map(|feature| feature.lookup_indices)
                .collect();
            indices.sort_unstable();
            indices.dedup();

            for index in indices {
                let Some(lookup) = gpos.lookups.get(index) else {
                    continue;
                };
                let pairs: Vec<PairAdjustment> = lookup
                    .subtables
                    .into_iter::<PositioningSubtable>()
                    .filter_map(|subtable| match subtable {
                        PositioningSubtable::Pair(pair) => Some(pair),
                        _ => None,
                    })
                    .collect();

                if !pairs.is_empty() {
                    lookups.push(pairs);
                }
            }
        }

        Self { face, lookups }
    }

    /// How much closer, when negative, or further apart `right` sits after `left`, in font
    /// units.
    pub fn amount(&self, left: GlyphId, right: GlyphId) -> i32 {
        if self.lookups.is_empty() {
            return self.kern_table_amount(left, right);
        }

        // Like a shaper, the first subtable that covers the pair decides each lookup.
        self.lookups
            .iter()
            .filter_map(|pairs| pairs.iter().find_map(|pair| pair_amount(pair, left, right)))
            .sum()
    }

    fn kern_table_amount(&self, left: GlyphId, right: GlyphId) -> i32 {
        let Some(kern) = self.face.tables().kern else {
            return 0;
        };

        kern.subtables
            .into_iter()
            .filter(|subtable| {
                subtable.horizontal && !subtable.variable && !subtable.has_cross_stream
            })
            .filter_map(|subtable| subtable.glyphs_kerning(left, right))
            .map(i32::from)
            .sum()
    }
}

/// The advance change a subtable gives the first glyph, or `None` when it doesn't cover the
/// pair.
fn pair_amount(pair: &PairAdjustment, left: GlyphId, right: GlyphId) -> Option<i32> {
    match pair {
        PairAdjustment::Format1 { coverage, sets } => {
            let set = sets.get(coverage.get(left)?)?;
            let (first, _) = set.get(right)?;

            Some(i32::from(first.x_advance))
        }
        PairAdjustment::Format2 {
            coverage,
            classes,
            matrix,
        } => {
            if !coverage.contains(left) {
                return None;
            }

            let (first, _) = matrix.get((classes.0.get(left), classes.1.get(right)))?;

            Some(i32::from(first.x_advance))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(values: &[i32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| (*value as i16).to_be_bytes())
            .collect()
    }

    /// A font of four empty glyphs holding only the tables kerning reads, plus those every
    /// font needs.
    fn font(extra: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut head = vec![0; 54];
        head[..4].copy_from_slice(&[0, 1, 0, 0]);
        head[12..16].copy_from_slice(&0x5F0F_3CF5_u32.to_be_bytes());
        head[18..20].copy_from_slice(&1000_u16.to_be_bytes());
        let mut hhea = vec![0; 36];
        hhea[..4].copy_from_slice(&[0, 1, 0, 0]);
        hhea[34..36].copy_from_slice(&1_u16.to_be_bytes());
        let maxp = [0, 0, 0x50, 0, 0, 4].to_vec();
        let mut tables: Vec<(&[u8; 4], Vec<u8>)> =
            vec![(b"head", head), (b"hhea", hhea), (b"maxp", maxp)];
        tables.extend(extra.iter().cloned());
        tables.sort_by_key(|(tag, _)| **tag);

        let mut data = [0, 1, 0, 0].to_vec();
        data.extend(words(&[tables.len() as i32, 0, 0, 0]));
        let mut offset = data.len() + tables.len() * 16;

        for (tag, table) in &tables {
            data.extend(*tag);
            data.extend([0; 4]);
            data.extend((offset as u32).to_be_bytes());
            data.extend((table.len() as u32).to_be_bytes());
            offset += table.len().next_multiple_of(4);
        }

        for (_, table) in &tables {
            data.extend(table);
            data.resize(data.len().next_multiple_of(4), 0);
        }

        data
    }

    /// A `kern` feature with one lookup: glyph 1 then 2 by pairs, and glyph 3 then 2 by class.
    fn gpos() -> Vec<u8> {
        words(&[
            1, 0, 10, 12, 26, // header: version, script, feature and lookup lists
            0,  // no scripts
            1, 0x6B65, 0x726E, 8, // one feature, kern
            0, 1, 0, // using lookup 0
            1, 4, // one lookup
            2, 0, 2, 10, 34, // pair adjustment with two subtables
            1, 12, 4, 0, 1, 18, // format 1: coverage, x advance, one pair set
            1, 1, 1, // covering glyph 1
            1, 2, -50, // glyph 2 after it, 50 closer
            2, 24, 4, 0, 30, 38, 2, 2, // format 2: coverage, classes and 2 × 2 of them
            0, 0, 0, -30, // class 1 then class 1, 30 closer
            1, 1, 3, // covering glyph 3
            1, 3, 1, 1, // glyph 3 is first class 1
            1, 2, 1, 1, // glyph 2 is second class 1
        ])
    }

    fn kern_table() -> Vec<u8> {
        words(&[0, 1, 0, 20, 1, 1, 6, 0, 0, 1, 2, -70])
    }

    fn amount(data: &[u8], left: u16, right: u16) -> i32 {
        let face = Face::parse(data, 0).unwrap();

        Kerning::new(&face).amount(GlyphId(left), GlyphId(right))
    }

    #[test]
    fn reads_gpos_pairs_and_classes() {
        let data = font(&[(b"GPOS", gpos()), (b"kern", kern_table())]);

        assert_eq!(amount(&data, 1, 2), -50);
        assert_eq!(amount(&data, 3, 2), -30);
        assert_eq!(amount(&data, 3, 1), 0);
        assert_eq!(amount(&data, 2, 1), 0);
    }

    #[test]
    fn falls_back_to_the_kern_table() {
        let data = font(&[(b"kern", kern_table())]);

        assert_eq!(amount(&data, 1, 2), -70);
        assert_eq!(amount(&data, 2, 1), 0);
        assert_eq!(amount(&font(&[]), 1, 2), 0);
    }
}
