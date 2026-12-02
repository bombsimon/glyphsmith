//! Keeping a Connect IQ `fonts.xml` in step with the fonts built next to it.
//!
//! The file is streamed through an XML reader and writer, so everything but the changed `<font>`
//! is written back exactly as it was, comments and indentation included.
//! See <https://developer.garmin.com/connect-iq/core-topics/resources/#fonts>.

use std::fs;
use std::io;
use std::path::Path;

use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesEnd, BytesStart, Event};
use quick_xml::{Reader, Writer, XmlVersion};

use crate::bmfont::BitmapFont;

pub const FILE_NAME: &str = "fonts.xml";

const FONTS_ELEMENT: &str = "fonts";
const FONT_ELEMENT: &str = "font";
const DEFAULT_INDENT: &str = "    ";

/// How a font is declared in `fonts.xml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontDeclaration {
    pub id: String,
    /// The `.fnt` file, relative to `fonts.xml`.
    pub filename: String,
    /// The characters the compiler keeps from the font.
    pub filter: String,
}

impl FontDeclaration {
    /// Declares a font file, naming it after the file: `heart_rate.fnt` becomes `HeartRate`.
    pub fn for_file(filename: &str, characters: &str) -> Self {
        let stem = filename.strip_suffix(".fnt").unwrap_or(filename);

        Self {
            id: resource_id(stem),
            filename: filename.to_owned(),
            filter: filter_characters(characters),
        }
    }

    /// Declares a built font, leaving out characters it couldn't render.
    pub fn for_built_font(filename: &str, characters: &str, font: &BitmapFont) -> Self {
        let mut declaration = Self::for_file(filename, characters);
        declaration
            .filter
            .retain(|character| font.glyph(character).is_some());

        declaration
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// The font was already declared with this file and filter.
    Unchanged,
    Updated,
    Added,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FontsXmlError {
    #[error("fonts.xml has no <fonts> element to declare the font in")]
    MissingFontsElement,
    #[error("fonts.xml is not valid XML: {0}")]
    Malformed(String),
}

impl From<quick_xml::Error> for FontsXmlError {
    fn from(error: quick_xml::Error) -> Self {
        Self::Malformed(error.to_string())
    }
}

impl From<quick_xml::events::attributes::AttrError> for FontsXmlError {
    fn from(error: quick_xml::events::attributes::AttrError) -> Self {
        Self::Malformed(error.to_string())
    }
}

/// Turns a file name such as `comic_relief-time` into a resource id like `ComicReliefTime`.
pub fn resource_id(stem: &str) -> String {
    stem.split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut characters = word.chars();
            let first = characters.next().map(|first| first.to_ascii_uppercase());

            first.into_iter().chain(characters).collect::<String>()
        })
        .collect()
}

/// The distinct characters of a project's text, in order, without line breaks.
pub fn filter_characters(text: &str) -> String {
    let mut characters = String::new();

    for character in text.chars().filter(|character| !character.is_control()) {
        if !characters.contains(character) {
            characters.push(character);
        }
    }

    characters
}

/// Updates the matching `<font>` of the `<fonts>` element, or adds one before `</fonts>`.
///
/// A font with the same file keeps its id, and one with the same id gets the new file.
pub fn update(xml: &str, font: &FontDeclaration) -> Result<(String, Change), FontsXmlError> {
    let declared = declared_fonts(xml)?;
    let matching = declared
        .iter()
        .position(|declared| declared.filename.as_deref() == Some(font.filename.as_str()))
        .or_else(|| {
            declared
                .iter()
                .position(|declared| declared.id.as_deref() == Some(font.id.as_str()))
        });
    let change = match matching.map(|index| &declared[index]) {
        Some(declared)
            if declared.filename.as_ref() == Some(&font.filename)
                && declared.filter.as_ref() == Some(&font.filter) =>
        {
            Change::Unchanged
        }
        Some(_) => Change::Updated,
        None => Change::Added,
    };

    Ok((rewrite(xml, font, matching)?, change))
}

/// Updates `fonts.xml` in `folder` when there is one, returning what changed.
pub fn update_in_folder(folder: &Path, font: &FontDeclaration) -> io::Result<Option<Change>> {
    let path = folder.join(FILE_NAME);

    if !path.is_file() {
        return Ok(None);
    }

    let (xml, change) = update(&fs::read_to_string(&path)?, font)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    fs::write(&path, xml)?;

    Ok(Some(change))
}

/// A `<font>` already in the file, as far as matching needs it.
struct DeclaredFont {
    id: Option<String>,
    filename: Option<String>,
    filter: Option<String>,
}

/// Every `<font>` in the `<fonts>` element, in order.
fn declared_fonts(xml: &str) -> Result<Vec<DeclaredFont>, FontsXmlError> {
    let mut reader = Reader::from_str(xml);
    let mut open_elements: Vec<String> = Vec::new();
    let mut fonts = Vec::new();
    let mut has_fonts_element = false;

    loop {
        let (tag, is_empty) = match reader.read_event()? {
            Event::Start(tag) => (tag, false),
            Event::Empty(tag) => (tag, true),
            Event::End(_) => {
                open_elements.pop();

                continue;
            }
            Event::Eof => break,
            _ => continue,
        };

        let name = element_name(&tag);
        has_fonts_element |= name == FONTS_ELEMENT;

        if name == FONT_ELEMENT && is_inside_fonts(&open_elements) {
            fonts.push(DeclaredFont {
                id: attribute_value(&tag, "id")?,
                filename: attribute_value(&tag, "filename")?,
                filter: attribute_value(&tag, "filter")?,
            });
        }

        if !is_empty {
            open_elements.push(name);
        }
    }

    if !has_fonts_element {
        return Err(FontsXmlError::MissingFontsElement);
    }

    Ok(fonts)
}

/// Writes the XML back, changing font `matching` or adding the font to the `<fonts>` element.
fn rewrite(
    xml: &str,
    font: &FontDeclaration,
    matching: Option<usize>,
) -> Result<String, FontsXmlError> {
    let mut reader = Reader::from_str(xml);
    let mut writer = Writer::new(Vec::new());
    let mut open_elements: Vec<String> = Vec::new();
    let mut font_index = 0;
    let mut font_indent: Option<String> = None;
    let mut added = matching.is_some();

    loop {
        let event = reader.read_event()?;

        match &event {
            Event::Eof => break,
            Event::Start(tag) | Event::Empty(tag) => {
                let name = element_name(tag);
                let is_empty = matches!(event, Event::Empty(_));

                if name == FONT_ELEMENT && is_inside_fonts(&open_elements) {
                    font_indent = Some(current_line_indent(writer.get_ref()));

                    let updated = match matching == Some(font_index) {
                        true => with_declaration(tag, font)?,
                        false => None,
                    };

                    match updated {
                        Some(updated) if is_empty => write(&mut writer, Event::Empty(updated)),
                        Some(updated) => write(&mut writer, Event::Start(updated)),
                        None => write(&mut writer, event.clone()),
                    }

                    font_index += 1;
                } else if name == FONTS_ELEMENT && is_empty && !added {
                    // A self-closing `<fonts/>` is opened up to hold the new font.
                    write(&mut writer, Event::Start(tag.to_owned()));
                    let indent = font_indent.as_deref().unwrap_or(DEFAULT_INDENT);
                    insert_before_closing_tag(writer.get_mut(), indent, font);
                    write(&mut writer, Event::End(BytesEnd::new(FONTS_ELEMENT)));
                    added = true;
                } else {
                    write(&mut writer, event.clone());
                }

                if !is_empty {
                    open_elements.push(name);
                }
            }
            Event::End(tag) => {
                let closes_fonts = open_elements.pop().as_deref() == Some(FONTS_ELEMENT)
                    && tag.name().as_ref() == FONTS_ELEMENT;

                if closes_fonts && !added {
                    let indent = font_indent.as_deref().unwrap_or(DEFAULT_INDENT);
                    insert_before_closing_tag(writer.get_mut(), indent, font);
                    added = true;
                }

                write(&mut writer, event.clone());
            }
            _ => write(&mut writer, event.clone()),
        }
    }

    Ok(String::from_utf8(writer.into_inner()).expect("the XML was read from a string"))
}

fn write(writer: &mut Writer<Vec<u8>>, event: Event<'_>) {
    writer
        .write_event(event)
        .expect("writing to memory cannot fail");
}

/// The tag with `filename` and `filter` set, or `None` when it already has those values.
fn with_declaration(
    tag: &BytesStart<'_>,
    font: &FontDeclaration,
) -> Result<Option<BytesStart<'static>>, FontsXmlError> {
    if attribute_value(tag, "filename")?.as_ref() == Some(&font.filename)
        && attribute_value(tag, "filter")?.as_ref() == Some(&font.filter)
    {
        return Ok(None);
    }

    let name = element_name(tag);
    let mut updated = BytesStart::new(name.clone());
    let mut values = [
        ("filename", Some(&font.filename)),
        ("filter", Some(&font.filter)),
    ];

    for attribute in tag.attributes() {
        let attribute = attribute?;
        let replacement = values
            .iter_mut()
            .find(|(name, _)| attribute.key.as_ref() == *name)
            .and_then(|(_, value)| value.take());

        match replacement {
            Some(value) => updated.push_attribute((attribute.key.as_ref(), value.as_str())),
            None => updated.push_attribute(Attribute {
                key: attribute.key,
                value: attribute.value,
            }),
        }
    }

    for (attribute_name, value) in values {
        if let Some(value) = value {
            updated.push_attribute((attribute_name, value.as_str()));
        }
    }

    Ok(Some(with_trailing_space(
        &updated,
        trailing_space(tag),
        name.len(),
    )))
}

/// The whitespace a tag ends with before its `>` or `/>`, such as in `<font a="b" />`.
fn trailing_space<'a>(tag: &'a BytesStart<'_>) -> &'a str {
    let content: &str = tag;

    &content[content.trim_end().len()..]
}

fn with_trailing_space(
    tag: &BytesStart<'_>,
    space: &str,
    name_length: usize,
) -> BytesStart<'static> {
    let content: &str = tag;

    BytesStart::from_content(format!("{content}{space}"), name_length)
}

/// Adds the font on its own line, keeping `</fonts>` on the line it was on.
fn insert_before_closing_tag(output: &mut Vec<u8>, indent: &str, font: &FontDeclaration) {
    let mut element = BytesStart::new(FONT_ELEMENT);
    element.push_attribute(("id", font.id.as_str()));
    element.push_attribute(("filename", font.filename.as_str()));
    element.push_attribute(("filter", font.filter.as_str()));
    element.push_attribute(("antialias", "true"));
    // Connect IQ resource files are usually written with a space before `/>`.
    let element = with_trailing_space(&element, " ", FONT_ELEMENT.len());
    let mut element_writer = Writer::new(Vec::new());
    write(&mut element_writer, Event::Empty(element));
    let element = String::from_utf8(element_writer.into_inner()).expect("written from strings");
    let line_start = output
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |newline| newline + 1);
    let closing_line_is_blank = output[line_start..]
        .iter()
        .all(|byte| byte.is_ascii_whitespace());

    if closing_line_is_blank && line_start > 0 {
        let closing_indent = output.split_off(line_start);
        output.extend_from_slice(format!("{indent}{element}\n").as_bytes());
        output.extend_from_slice(&closing_indent);
    } else {
        output.extend_from_slice(format!("\n{indent}{element}\n").as_bytes());
    }
}

/// The whitespace a tag about to be written on the current line is indented by.
fn current_line_indent(output: &[u8]) -> String {
    let line_start = output
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |newline| newline + 1);
    let line = String::from_utf8_lossy(&output[line_start..]);

    if line.trim().is_empty() {
        line.into_owned()
    } else {
        DEFAULT_INDENT.to_owned()
    }
}

fn is_inside_fonts(open_elements: &[String]) -> bool {
    open_elements.last().map(String::as_str) == Some(FONTS_ELEMENT)
}

fn element_name(tag: &BytesStart<'_>) -> String {
    tag.name().as_ref().to_owned()
}

fn attribute_value(tag: &BytesStart<'_>, name: &str) -> Result<Option<String>, FontsXmlError> {
    for attribute in tag.attributes() {
        let attribute = attribute?;

        if attribute.key.as_ref() == name {
            return Ok(Some(
                attribute
                    .normalized_value(XmlVersion::Implicit1_0)?
                    .into_owned(),
            ));
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONTS_XML: &str = r#"<fonts xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
    <!-- Generated by tools/generate_fonts.py. -->
    <font id="Time" filename="comic_relief_time.fnt" filter="0123456789:" antialias="true" />
    <!-- The heart icon is drawn with the # character. -->
    <font id="HeartRate" filename="comic_relief_heart_rate.fnt" filter="0123456789-#" antialias="true" />
</fonts>
"#;

    fn declaration(id: &str, filename: &str, filter: &str) -> FontDeclaration {
        FontDeclaration {
            id: id.to_owned(),
            filename: filename.to_owned(),
            filter: filter.to_owned(),
        }
    }

    #[test]
    fn writes_unchanged_fonts_back_byte_for_byte() {
        let font = declaration("Time", "comic_relief_time.fnt", "0123456789:");

        let (xml, change) = update(FONTS_XML, &font).unwrap();

        assert_eq!(change, Change::Unchanged);
        assert_eq!(xml, FONTS_XML);
    }

    #[test]
    fn updates_font_with_the_same_file_and_keeps_its_id() {
        let font = declaration("Clock", "comic_relief_time.fnt", "0123456789:%");

        let (xml, change) = update(FONTS_XML, &font).unwrap();

        assert_eq!(change, Change::Updated);
        assert_eq!(
            xml,
            FONTS_XML.replace("filter=\"0123456789:\"", "filter=\"0123456789:%\"")
        );
    }

    #[test]
    fn updates_font_with_the_same_id_to_the_new_file() {
        let font = declaration("HeartRate", "heart_rate.fnt", "0123456789#");

        let (xml, change) = update(FONTS_XML, &font).unwrap();

        assert_eq!(change, Change::Updated);
        assert!(xml.contains(
            r#"<font id="HeartRate" filename="heart_rate.fnt" filter="0123456789#" antialias="true" />"#
        ));
        assert!(xml.contains("<!-- The heart icon is drawn with the # character. -->"));
    }

    #[test]
    fn adds_new_fonts_before_the_closing_tag_with_matching_indent() {
        let font = declaration("Steps", "steps.fnt", "0123456789");

        let (xml, change) = update(FONTS_XML, &font).unwrap();

        assert_eq!(change, Change::Added);
        assert!(xml.ends_with(
            "    <font id=\"Steps\" filename=\"steps.fnt\" filter=\"0123456789\" antialias=\"true\" />\n</fonts>\n"
        ));
        assert_eq!(update(&xml, &font).unwrap(), (xml, Change::Unchanged));
    }

    #[test]
    fn adds_to_empty_and_self_closing_fonts_elements() {
        let font = declaration("Steps", "steps.fnt", "0");
        let expected = "<fonts>\n    <font id=\"Steps\" filename=\"steps.fnt\" filter=\"0\" antialias=\"true\" />\n</fonts>";

        assert_eq!(update("<fonts></fonts>", &font).unwrap().0, expected);
        assert_eq!(update("<fonts/>", &font).unwrap().0, expected);
    }

    #[test]
    fn only_counts_fonts_inside_the_fonts_element() {
        let xml = r#"<resources>
  <!-- <font id="Old" filename="steps.fnt" filter="1" /> -->
  <strings><string id="font"><![CDATA[<font filename="steps.fnt"/>]]></string></strings>
  <fonts>
    <font id="Date" filename="date.fnt" filter="1" />
  </fonts>
</resources>
"#;

        let (updated, change) = update(xml, &declaration("Steps", "steps.fnt", "2")).unwrap();

        assert_eq!(change, Change::Added);
        assert!(updated.contains(
            "    <font id=\"Steps\" filename=\"steps.fnt\" filter=\"2\" antialias=\"true\" />\n  </fonts>"
        ));
        assert!(
            updated.contains("<!-- <font id=\"Old\" filename=\"steps.fnt\" filter=\"1\" /> -->")
        );
        assert!(updated.contains("<![CDATA[<font filename=\"steps.fnt\"/>]]>"));
    }

    #[test]
    fn adds_missing_filter_and_escapes_special_characters() {
        let xml = "<fonts>\n  <font id='Date' filename='date.fnt'/>\n</fonts>\n";

        let (updated, _) = update(xml, &declaration("Date", "date.fnt", "<&\"")).unwrap();

        // A changed tag is written again, which quotes every attribute the same way.
        assert_eq!(
            updated,
            "<fonts>\n  <font id=\"Date\" filename=\"date.fnt\" filter=\"&lt;&amp;&quot;\"/>\n</fonts>\n"
        );
    }

    #[test]
    fn reports_files_it_cannot_update() {
        let font = declaration("Steps", "steps.fnt", "0");

        assert_eq!(
            update("<resources></resources>", &font),
            Err(FontsXmlError::MissingFontsElement)
        );
        assert!(matches!(
            update("<fonts><font id=\"A\" </fonts>", &font),
            Err(FontsXmlError::Malformed(_))
        ));
        assert!(matches!(
            update("<fonts><font id=\"A\"></fonts>", &font),
            Err(FontsXmlError::Malformed(_))
        ));
    }

    #[test]
    fn names_fonts_after_their_files() {
        assert_eq!(resource_id("heart_rate"), "HeartRate");
        assert_eq!(resource_id("comic-relief time2"), "ComicReliefTime2");
        assert_eq!(
            FontDeclaration::for_file("heart_rate.fnt", "0123\n0#"),
            declaration("HeartRate", "heart_rate.fnt", "0123#")
        );
    }

    #[test]
    fn updates_only_existing_files_in_a_folder() {
        let folder = tempfile::tempdir().unwrap();
        let font = declaration("Steps", "steps.fnt", "0");

        assert_eq!(update_in_folder(folder.path(), &font).unwrap(), None);

        fs::write(folder.path().join(FILE_NAME), FONTS_XML).unwrap();

        assert_eq!(
            update_in_folder(folder.path(), &font).unwrap(),
            Some(Change::Added)
        );
        assert!(
            fs::read_to_string(folder.path().join(FILE_NAME))
                .unwrap()
                .contains("id=\"Steps\"")
        );
    }
}
