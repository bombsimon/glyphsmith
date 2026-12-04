//! Turning one face of a font collection (`.ttc`) into a standalone font file.
//!
//! A project embeds whole font files and renders their first face, so a face picked from a
//! collection is copied out with only its own tables.
//! See <https://learn.microsoft.com/en-us/typography/opentype/spec/otff#font-collections>.

use thiserror::Error;

const COLLECTION_TAG: &[u8; 4] = b"ttcf";
const COLLECTION_HEADER_LENGTH: usize = 12;
const OFFSET_TABLE_LENGTH: usize = 12;
const TABLE_RECORD_LENGTH: usize = 16;
const HEAD_TAG: &[u8; 4] = b"head";
/// Where `checksumAdjustment` sits inside the `head` table.
const HEAD_CHECKSUM_ADJUSTMENT_OFFSET: usize = 8;
/// The whole file's checksum plus `checksumAdjustment` must add up to this.
const CHECKSUM_MAGIC: u32 = 0xB1B0_AFBA;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FontFileError {
    #[error("the font file is truncated or malformed")]
    Malformed,
    #[error("the font file has no face {0}")]
    MissingFace(u32),
}

/// Returns face `index` as a standalone font, or the data unchanged when it isn't a collection.
pub fn extract_face(data: &[u8], index: u32) -> Result<Vec<u8>, FontFileError> {
    if !data.starts_with(COLLECTION_TAG) {
        return match index {
            0 => Ok(data.to_vec()),
            _ => Err(FontFileError::MissingFace(index)),
        };
    }

    let face_count = read_u32(data, 8)?;

    if index >= face_count {
        return Err(FontFileError::MissingFace(index));
    }

    let face_offset = read_u32(data, COLLECTION_HEADER_LENGTH + 4 * index as usize)? as usize;
    let offset_table = slice(data, face_offset, OFFSET_TABLE_LENGTH)?;
    let table_count = u16::from_be_bytes([offset_table[4], offset_table[5]]) as usize;
    let records = slice(
        data,
        face_offset + OFFSET_TABLE_LENGTH,
        table_count * TABLE_RECORD_LENGTH,
    )?;

    let mut font = offset_table.to_vec();
    font.resize(OFFSET_TABLE_LENGTH + table_count * TABLE_RECORD_LENGTH, 0);
    let mut head_offset = None;

    for (table_index, record) in records
        .as_chunks::<TABLE_RECORD_LENGTH>()
        .0
        .iter()
        .enumerate()
    {
        let source_offset = read_u32(record, 8)? as usize;
        let length = read_u32(record, 12)? as usize;
        let table = slice(data, source_offset, length)?;
        let new_offset = font.len();

        if &record[..4] == HEAD_TAG {
            head_offset = Some(new_offset);
        }

        let record_position = OFFSET_TABLE_LENGTH + table_index * TABLE_RECORD_LENGTH;
        font[record_position..record_position + 8].copy_from_slice(&record[..8]);
        font[record_position + 8..record_position + 12]
            .copy_from_slice(&(new_offset as u32).to_be_bytes());
        font[record_position + 12..record_position + 16].copy_from_slice(&record[12..16]);
        font.extend_from_slice(table);
        // Tables start on four byte boundaries.
        font.resize(font.len().next_multiple_of(4), 0);
    }

    if let Some(head_offset) = head_offset {
        update_checksum_adjustment(&mut font, head_offset)?;
    }

    Ok(font)
}

/// Recomputes the `head` checksum adjustment for the new file.
fn update_checksum_adjustment(font: &mut [u8], head_offset: usize) -> Result<(), FontFileError> {
    let adjustment_position = head_offset + HEAD_CHECKSUM_ADJUSTMENT_OFFSET;
    slice(font, adjustment_position, 4)?;
    font[adjustment_position..adjustment_position + 4].fill(0);
    let checksum = font
        .chunks(4)
        .map(|word| {
            let mut padded = [0u8; 4];
            padded[..word.len()].copy_from_slice(word);

            u32::from_be_bytes(padded)
        })
        .fold(0u32, u32::wrapping_add);
    font[adjustment_position..adjustment_position + 4]
        .copy_from_slice(&CHECKSUM_MAGIC.wrapping_sub(checksum).to_be_bytes());

    Ok(())
}

fn slice(data: &[u8], offset: usize, length: usize) -> Result<&[u8], FontFileError> {
    data.get(offset..offset.checked_add(length).ok_or(FontFileError::Malformed)?)
        .ok_or(FontFileError::Malformed)
}

fn read_u32(data: &[u8], offset: usize) -> Result<u32, FontFileError> {
    let bytes = slice(data, offset, 4)?;

    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

#[cfg(test)]
mod tests {
    use ttf_parser::Face;

    use super::*;
    use crate::sbf;

    const SAMPLE: &[u8] = include_bytes!("../tests/fixtures/comic_relief_110_stroke.sbf");

    fn sample_font() -> Vec<u8> {
        sbf::decode(SAMPLE)
            .unwrap()
            .style
            .unwrap()
            .font
            .unwrap()
            .fonts
            .remove(0)
            .font
    }

    /// A collection holding the same font twice, with table offsets moved past the header.
    fn collection_of_two(font: &[u8]) -> Vec<u8> {
        let header_length = COLLECTION_HEADER_LENGTH + 8;
        let mut collection = COLLECTION_TAG.to_vec();
        collection.extend_from_slice(&[0, 1, 0, 0]);
        collection.extend_from_slice(&2u32.to_be_bytes());
        collection.extend_from_slice(&(header_length as u32).to_be_bytes());
        collection.extend_from_slice(&(header_length as u32).to_be_bytes());
        let mut shifted = font.to_vec();
        let table_count = u16::from_be_bytes([font[4], font[5]]) as usize;

        for table_index in 0..table_count {
            let position = OFFSET_TABLE_LENGTH + table_index * TABLE_RECORD_LENGTH + 8;
            let offset = read_u32(font, position).unwrap() + header_length as u32;
            shifted[position..position + 4].copy_from_slice(&offset.to_be_bytes());
        }

        collection.extend_from_slice(&shifted);

        collection
    }

    #[test]
    fn leaves_single_fonts_unchanged() {
        let font = sample_font();

        assert_eq!(extract_face(&font, 0).unwrap(), font);
        assert_eq!(extract_face(&font, 1), Err(FontFileError::MissingFace(1)));
    }

    #[test]
    fn extracts_a_face_that_parses_like_the_original() {
        let font = sample_font();
        let collection = collection_of_two(&font);

        let extracted = extract_face(&collection, 1).unwrap();
        let (original, copy) = (
            Face::parse(&font, 0).unwrap(),
            Face::parse(&extracted, 0).unwrap(),
        );

        assert!(!extracted.starts_with(COLLECTION_TAG));
        assert_eq!(copy.number_of_glyphs(), original.number_of_glyphs());
        assert_eq!(copy.glyph_index('7'), original.glyph_index('7'));
        assert_eq!(
            copy.glyph_hor_advance(copy.glyph_index('7').unwrap()),
            original.glyph_hor_advance(original.glyph_index('7').unwrap())
        );
    }

    #[test]
    fn writes_a_valid_whole_file_checksum() {
        let extracted = extract_face(&collection_of_two(&sample_font()), 0).unwrap();
        let checksum = extracted
            .chunks(4)
            .map(|word| u32::from_be_bytes(word.try_into().unwrap()))
            .fold(0u32, u32::wrapping_add);

        assert_eq!(checksum, CHECKSUM_MAGIC);
    }

    #[test]
    fn rejects_missing_and_malformed_faces() {
        let collection = collection_of_two(&sample_font());

        assert_eq!(
            extract_face(&collection, 2),
            Err(FontFileError::MissingFace(2))
        );
        assert_eq!(
            extract_face(&collection[..30], 0),
            Err(FontFileError::Malformed)
        );
    }
}
