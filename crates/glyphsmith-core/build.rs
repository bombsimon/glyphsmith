const PROTO_FILE: &str = "proto/project.proto";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed={PROTO_FILE}");

    let file_descriptors = protox::compile([PROTO_FILE], ["proto"])?;
    let base64_bytes = r#"#[serde(with = "crate::sbf::readable::base64_bytes")]"#;
    let skip_zero = r#"#[serde(skip_serializing_if = "crate::sbf::readable::is_zero")]"#;
    let skip_empty_map =
        r#"#[serde(skip_serializing_if = "::std::collections::BTreeMap::is_empty")]"#;

    prost_build::Config::new()
        // Sorted maps keep encoded files and the readable form stable between saves.
        .btree_map(["."])
        // Font files can be megabytes and projects are cloned on every rebuild, so they're shared.
        .bytes([".FontResource.font"])
        .type_attribute(
            ".",
            "#[derive(serde::Serialize, serde::Deserialize)] #[serde(default)]",
        )
        // Fonts are written as separate files next to the readable form instead.
        .field_attribute("Font.fonts", "#[serde(skip)]")
        // A glyph's letter is its key in the glyph map, which is also how snowb reads it.
        .field_attribute("GlyphFont.letter", "#[serde(skip)]")
        .field_attribute(
            "GlyphSource.letter",
            r#"#[serde(with = "crate::sbf::readable::code_point_text")]"#,
        )
        .field_attribute("GlyphFont.page", skip_zero)
        .field_attribute(
            "Project.target",
            r#"#[serde(skip_serializing_if = "::std::string::String::is_empty")]"#,
        )
        .field_attribute("Metric.xAdvance", skip_zero)
        .field_attribute("Metric.xOffset", skip_zero)
        .field_attribute("Metric.yOffset", skip_zero)
        .field_attribute("PatternTexture.buffer", base64_bytes)
        .field_attribute("GlyphImage.buffer", base64_bytes)
        // Protobuf can't tell an empty map or list from a missing one, so leaving them out is lossless.
        .field_attribute("GlyphFont.kerning", skip_empty_map)
        .field_attribute("GlyphImage.kerning", skip_empty_map)
        .field_attribute("Font.variationSettings", skip_empty_map)
        .field_attribute(
            "Project.glyphImages",
            r#"#[serde(skip_serializing_if = "::std::vec::Vec::is_empty")]"#,
        )
        .compile_fds(file_descriptors)?;

    Ok(())
}
