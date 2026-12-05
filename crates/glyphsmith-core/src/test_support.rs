//! The sample project the tests build from.

use bytes::Bytes;

use crate::sbf::{self, Project};

pub const SAMPLE: &[u8] = include_bytes!("../tests/fixtures/comic_relief_110_stroke.sbf");

pub fn sample_project() -> Project {
    sbf::decode(SAMPLE).unwrap()
}

/// The sample's only font file.
pub fn sample_font() -> Bytes {
    sample_project().font().unwrap().fonts[0].font.clone()
}
