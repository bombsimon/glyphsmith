//! Upgrades files from older snowb versions, following snowb's own `updateToNext` chain.
//!
//! Most versions only added fields, which the current schema reads as defaults. The three
//! changes that altered how a field is encoded are rewritten on the wire first.

use super::wire::{WireError, WireMessage, WireValue};
use super::{Gradient, Project, SbfVersion};

const PROJECT_STYLE: u32 = 6;
const STYLE_FONT: u32 = 1;
const STYLE_FILL: u32 = 2;
const STYLE_STROKE: u32 = 4;
const FILL_GRADIENT: u32 = 3;
const GRADIENT_PALETTE: u32 = 3;
const GRADIENT_COLOR_OFFSET: u32 = 2;
const FONT_RESOURCE_FONT: u32 = 1;

/// Before 1.1.0 a font held one optional font file and a family name ahead of the size.
mod font_before_1_1_0 {
    pub const FONT: u32 = 1;
    pub const SIZE: u32 = 3;
    pub const LINE_HEIGHT: u32 = 4;
}

mod font_since_1_1_0 {
    pub const FONTS: u32 = 1;
    pub const SIZE: u32 = 2;
    pub const LINE_HEIGHT: u32 = 3;
}

/// Gradient offsets became floats in 1.0.2.
const FLOAT_GRADIENT_OFFSET: SbfVersion = SbfVersion::new(1, 0, 2);
/// A font became a list of font files in 1.1.0.
const MULTIPLE_FONT_FILES: SbfVersion = SbfVersion::new(1, 1, 0);
/// The line height became a float in 1.1.2.
const FLOAT_LINE_HEIGHT: SbfVersion = SbfVersion::new(1, 1, 2);

/// Rewrites fields whose encoding changed so the payload decodes with the current schema.
pub(super) fn upgrade_wire_format(
    payload: &[u8],
    version: SbfVersion,
) -> Result<Vec<u8>, WireError> {
    if version >= FLOAT_LINE_HEIGHT {
        return Ok(payload.to_vec());
    }

    let mut project = WireMessage::decode(payload)?;
    project.update_messages(PROJECT_STYLE, |style| {
        if version < FLOAT_GRADIENT_OFFSET {
            for fill in [STYLE_FILL, STYLE_STROKE] {
                style.update_messages(fill, |fill| {
                    fill.update_messages(FILL_GRADIENT, |gradient| {
                        gradient.update_messages(GRADIENT_PALETTE, |color| {
                            color.varint_to_float(GRADIENT_COLOR_OFFSET, |raw| {
                                decode_zigzag(raw) as f32
                            });

                            Ok(())
                        })
                    })
                })?;
            }
        }

        style.update_messages(STYLE_FONT, |font| {
            if version < MULTIPLE_FONT_FILES {
                restructure_font(font);
            }

            font.varint_to_float(font_since_1_1_0::LINE_HEIGHT, |raw| raw as i32 as f32);

            Ok(())
        })
    })?;

    Ok(project.encode())
}

/// Wraps the single font file in a font resource and drops the family name.
fn restructure_font(font: &mut WireMessage) {
    font.fields = std::mem::take(&mut font.fields)
        .into_iter()
        .filter_map(|(number, value)| match number {
            font_before_1_1_0::FONT => {
                let resource = WireMessage {
                    fields: vec![(FONT_RESOURCE_FONT, value)],
                };

                Some((
                    font_since_1_1_0::FONTS,
                    WireValue::LengthDelimited(resource.encode()),
                ))
            }
            font_before_1_1_0::SIZE => Some((font_since_1_1_0::SIZE, value)),
            font_before_1_1_0::LINE_HEIGHT => Some((font_since_1_1_0::LINE_HEIGHT, value)),
            _ => None,
        })
        .collect();
}

fn decode_zigzag(raw: u64) -> i32 {
    let value = raw as u32;

    ((value >> 1) as i32) ^ -((value & 1) as i32)
}

/// Fills in the defaults snowb assigns when it upgrades a project from `version`.
pub(super) fn apply_migrations(project: &mut Project, version: SbfVersion) {
    if version <= SbfVersion::new(1, 0, 0) {
        let layout = project.layout.get_or_insert_default();
        layout.width = 1024;
        layout.height = 1024;
        layout.auto = true;
        layout.fixed_size = false;
    }

    if version <= SbfVersion::new(1, 0, 1)
        && let Some(style) = project.style.as_mut()
    {
        for fill in [style.fill.as_mut(), style.stroke.as_mut()]
            .into_iter()
            .flatten()
        {
            if let Some(gradient) = fill.gradient.as_mut() {
                spread_gradient_offsets(gradient);
            }
        }
    }

    if version <= SbfVersion::new(1, 1, 2)
        && let Some(layout) = project.layout.as_mut()
    {
        layout.page = 1;
    }

    // Sharpness was added in 1.2.1 and older projects were tuned with snowb's former fixed value.
    if version <= SbfVersion::new(1, 2, 0)
        && let Some(font) = project.style.as_mut().and_then(|style| style.font.as_mut())
    {
        font.sharp = 80;
    }
}

/// Spaces gradient stops evenly, as offsets before 1.0.2 were not positions.
fn spread_gradient_offsets(gradient: &mut Gradient) {
    let last_index = gradient.palette.len().saturating_sub(1);

    if last_index == 0 {
        return;
    }

    for (index, color) in gradient.palette.iter_mut().enumerate() {
        color.offset = index as f32 / last_index as f32;
    }
}

#[cfg(test)]
mod tests {
    use super::super::{HEADER_LENGTH, SIGNATURE, decode};
    use super::*;

    fn file(version: SbfVersion, project: &WireMessage) -> Vec<u8> {
        let mut bytes = SIGNATURE.to_vec();
        bytes.extend_from_slice(&[version.major, version.minor, version.patch]);
        bytes.extend_from_slice(&project.encode());
        assert_eq!(bytes.len(), HEADER_LENGTH + project.encode().len());

        bytes
    }

    fn message(fields: Vec<(u32, WireValue)>) -> WireValue {
        WireValue::LengthDelimited(WireMessage { fields }.encode())
    }

    fn gradient_with_offsets(offsets: &[i32]) -> WireValue {
        let palette = offsets.iter().map(|offset| {
            let zigzag = ((offset << 1) ^ (offset >> 31)) as u32 as u64;

            (
                GRADIENT_PALETTE,
                message(vec![(GRADIENT_COLOR_OFFSET, WireValue::Varint(zigzag))]),
            )
        });

        message(vec![(FILL_GRADIENT, message(palette.collect()))])
    }

    #[test]
    fn upgrades_version_1_0_0_project() {
        let font = message(vec![
            (1, WireValue::LengthDelimited(b"font bytes".to_vec())),
            (2, WireValue::LengthDelimited(b"Comic".to_vec())),
            (3, WireValue::Varint(32)),
            (4, WireValue::Varint(2)),
        ]);
        let style = message(vec![
            (STYLE_FONT, font),
            (STYLE_FILL, gradient_with_offsets(&[0, 40, 100])),
        ]);
        let layout = message(vec![(1, WireValue::Varint(2)), (3, WireValue::Varint(1))]);
        let project = WireMessage {
            fields: vec![(PROJECT_STYLE, style), (7, layout)],
        };

        let project = decode(&file(SbfVersion::new(1, 0, 0), &project)).unwrap();
        let style = project.style.unwrap();
        let font = style.font.unwrap();
        let palette = style.fill.unwrap().gradient.unwrap().palette;
        let layout = project.layout.unwrap();

        assert_eq!(font.fonts.len(), 1);
        assert_eq!(font.fonts[0].font, b"font bytes");
        assert_eq!(font.size, 32);
        assert_eq!(font.line_height, 2.0);
        assert_eq!(font.sharp, 80);
        let offsets: Vec<f32> = palette.iter().map(|color| color.offset).collect();
        assert_eq!(offsets, [0.0, 0.5, 1.0]);
        assert_eq!(layout.padding, 2);
        assert_eq!((layout.width, layout.height), (1024, 1024));
        assert!(layout.auto && !layout.fixed_size);
        assert_eq!(layout.page, 1);
    }

    #[test]
    fn keeps_single_gradient_stop_offset() {
        let style = message(vec![(STYLE_STROKE, gradient_with_offsets(&[-3]))]);
        let project = WireMessage {
            fields: vec![(PROJECT_STYLE, style)],
        };

        let project = decode(&file(SbfVersion::new(1, 0, 1), &project)).unwrap();
        let stroke = project.style.unwrap().stroke.unwrap();

        assert_eq!(stroke.gradient.unwrap().palette[0].offset, -3.0);
    }

    #[test]
    fn converts_integer_line_height_of_version_1_1_1() {
        let font = message(vec![
            (
                1,
                message(vec![(1, WireValue::LengthDelimited(vec![1, 2]))]),
            ),
            (2, WireValue::Varint(48)),
            (3, WireValue::Varint(1)),
        ]);
        let project = WireMessage {
            fields: vec![(PROJECT_STYLE, message(vec![(STYLE_FONT, font)]))],
        };

        let project = decode(&file(SbfVersion::new(1, 1, 1), &project)).unwrap();
        let font = project.style.unwrap().font.unwrap();

        assert_eq!(font.fonts[0].font, [1, 2]);
        assert_eq!(font.size, 48);
        assert_eq!(font.line_height, 1.0);
    }

    #[test]
    fn adds_sharpness_only_before_version_1_2_1() {
        let style = message(vec![(
            STYLE_FONT,
            message(vec![(2, WireValue::Varint(20))]),
        )]);
        let project = WireMessage {
            fields: vec![(PROJECT_STYLE, style)],
        };
        let sharpness = |version| {
            decode(&file(version, &project))
                .unwrap()
                .style
                .unwrap()
                .font
                .unwrap()
                .sharp
        };

        assert_eq!(sharpness(SbfVersion::new(1, 2, 0)), 80);
        assert_eq!(sharpness(SbfVersion::new(1, 2, 1)), 0);
    }
}
