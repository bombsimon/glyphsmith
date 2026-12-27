//! Reading AngelCode BMFont `.fnt` files, in the text or XML format, as projects to rebuild.
//!
//! A `.fnt` holds the font's name, size, characters and spacing but not the font itself, which
//! is looked up beside the file and among installed fonts.
//! See <https://www.angelcode.com/products/bmfont/doc/file_format.html>.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use ttf_parser::{Face, name_id};

use super::{FontSetError, invalid};
use crate::installed_fonts;
use crate::project::new_project;
use crate::render::{VerticalMetrics, face_name};
use crate::sbf::{Fill, FontResource, Metric, Project, Ui};

/// What binary `.fnt` files start with.
const BINARY_SIGNATURE: &[u8] = b"BMF";
/// Font files looked at beside a `.fnt`.
const FONT_EXTENSIONS: [&str; 3] = ["ttf", "otf", "ttc"];
/// How many characters the imported preview line shows.
const PREVIEW_CHARACTERS: usize = 12;
/// The glyph colour, so the outline thickens glyphs where Connect IQ reads brightness.
const GLYPH_COLOR: &str = "#ffffff";

/// What a `.fnt` says about how it was made.
#[derive(Debug, Default, PartialEq)]
struct FntFile {
    face: String,
    /// The font size, which BMFont writes negative when it's the em size and positive when
    /// it's the height of the whole cell, ascent and descent together.
    size: i32,
    bold: bool,
    italic: bool,
    /// Up, right, down and left.
    padding: [i32; 4],
    /// Across and down.
    spacing: [i32; 2],
    outline: i32,
    line_height: i32,
    base: i32,
    pages: i32,
    characters: Vec<char>,
    has_kerning: bool,
}

/// Reads a `.fnt` as a project, with what the project couldn't keep of it.
pub(super) fn read_project(path: &Path) -> Result<(Project, Vec<String>), FontSetError> {
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let bytes = fs::read(path)?;

    if bytes.starts_with(BINARY_SIGNATURE) {
        return Err(invalid(format!(
            "{file_name}: binary .fnt files can't be read, save it as text or XML in BMFont"
        )));
    }

    let file = parse(&String::from_utf8_lossy(&bytes));

    if file.characters.is_empty() {
        return Err(invalid(format!("{file_name}: no characters found")));
    }

    let folder = path.parent().unwrap_or(Path::new(""));

    Ok(project(&file, find_font(&file, folder).as_ref()))
}

fn parse(text: &str) -> FntFile {
    let text = text.trim_start_matches('\u{feff}');
    let is_xml = text.trim_start().starts_with('<');
    let mut file = FntFile::default();
    let tags: Box<dyn Iterator<Item = &str>> = if is_xml {
        Box::new(text.split('<'))
    } else {
        Box::new(text.lines())
    };

    for tag in tags {
        let Some((name, attributes)) = parse_tag(tag, is_xml) else {
            continue;
        };
        let number = |key: &str| {
            attributes
                .get(key)
                .and_then(|value| value.trim().parse::<i32>().ok())
                .unwrap_or_default()
        };
        let numbers = |key: &str| -> Vec<i32> {
            attributes
                .get(key)
                .map(|value| {
                    value
                        .split(',')
                        .filter_map(|part| part.trim().parse().ok())
                        .collect()
                })
                .unwrap_or_default()
        };

        match name {
            "info" => {
                file.face = attributes.get("face").cloned().unwrap_or_default();
                file.size = number("size");
                file.bold = number("bold") != 0;
                file.italic = number("italic") != 0;
                file.outline = number("outline");

                if let [up, right, down, left] = numbers("padding")[..] {
                    file.padding = [up, right, down, left];
                }

                if let [across, down] = numbers("spacing")[..] {
                    file.spacing = [across, down];
                }
            }
            "common" => {
                file.line_height = number("lineHeight");
                file.base = number("base");
                file.pages = number("pages");
            }
            "char" => {
                let character = u32::try_from(number("id")).ok().and_then(char::from_u32);

                if let Some(character) = character.filter(|character| !character.is_control())
                    && !file.characters.contains(&character)
                {
                    file.characters.push(character);
                }
            }
            "kerning" if number("amount") != 0 => file.has_kerning = true,
            _ => {}
        }
    }

    file
}

/// A tag's name and attributes, like `char id=65 x=3` or the XML `char id="65" x="3"/>`.
fn parse_tag(tag: &str, is_xml: bool) -> Option<(&str, HashMap<&str, String>)> {
    let tag = tag.trim();
    let tag = tag
        .strip_suffix("/>")
        .or_else(|| tag.strip_suffix('>'))
        .unwrap_or(tag);
    let (name, mut rest) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));

    if name.is_empty() || !name.starts_with(|character: char| character.is_ascii_alphabetic()) {
        return None;
    }

    let mut attributes = HashMap::new();

    while let Some((key, after)) = rest.split_once('=') {
        let after = after.trim_start();
        let (value, remaining) = match after.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => after.split_once(char::is_whitespace).unwrap_or((after, "")),
        };
        let value = if is_xml {
            unescape_xml(value)
        } else {
            value.to_owned()
        };
        attributes.insert(key.trim(), value);
        rest = remaining;
    }

    Some((name, attributes))
}

fn unescape_xml(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// The font the `.fnt` names: a font file beside it, then an installed font.
fn find_font(file: &FntFile, folder: &Path) -> Option<FontResource> {
    font_beside(file, folder).or_else(|| {
        let face = installed_fonts::find_face(&file.face, file.bold, file.italic)?;
        let font = face.read().ok()?;

        Some(FontResource::installed(font, &face.post_script_name))
    })
}

/// A font file in `folder` named like the `.fnt`'s face, preferring matching bold and italic.
fn font_beside(file: &FntFile, folder: &Path) -> Option<FontResource> {
    let entries = fs::read_dir(folder).ok()?;
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            path.extension().is_some_and(|extension| {
                FONT_EXTENSIONS
                    .iter()
                    .any(|wanted| extension.eq_ignore_ascii_case(wanted))
            })
        })
        .collect();
    paths.sort();

    paths
        .into_iter()
        .filter_map(|path| {
            let font = crate::font_file::extract_face(fs::read(&path).ok()?, 0).ok()?;
            let face = Face::parse(&font, 0).ok()?;
            let named = [
                name_id::FAMILY,
                name_id::TYPOGRAPHIC_FAMILY,
                name_id::POST_SCRIPT_NAME,
            ]
            .into_iter()
            .filter_map(|wanted| english_name(&face, wanted))
            .chain([face_name(&face)])
            .any(|name| name.eq_ignore_ascii_case(&file.face));
            let mismatches =
                u8::from(face.is_bold() != file.bold) + u8::from(face.is_italic() != file.italic);

            named.then(|| (mismatches, FontResource::from_file(font, &path)))
        })
        .min_by_key(|(mismatches, _)| *mismatches)
        .map(|(_, font)| font)
}

fn english_name(face: &Face, wanted: u16) -> Option<String> {
    face.names()
        .into_iter()
        .filter(|name| name.name_id == wanted && name.is_unicode())
        .find_map(|name| name.to_string())
}

/// The project rebuilding the `.fnt`, with its font or listed as missing without one.
fn project(file: &FntFile, font: Option<&FontResource>) -> (Project, Vec<String>) {
    let mut left_out = Vec::new();
    let text: String = file
        .characters
        .iter()
        .filter(|character| !character.is_whitespace())
        .collect();
    let face = font.and_then(|font| Face::parse(&font.font, 0).ok());
    let size = em_size(file, face.as_ref());
    let fonts: Vec<FontResource> = font.into_iter().cloned().collect();
    let mut project = new_project(&file.face, fonts, size, &text)
        .expect("fonts found for a .fnt were read before");

    match &face {
        Some(face) => {
            if file.bold && !face.is_bold() {
                left_out.push("bold".to_owned());
            }

            if file.italic && !face.is_italic() {
                left_out.push("italic".to_owned());
            }
        }
        None => {
            left_out.push(format!(
                "the font {}, which isn't installed or beside the file",
                file.face
            ));
            project.font_mut().fonts.push(missing_font(file));
        }
    }

    if file.line_height > 0 {
        let ratio = file.line_height as f32 / size as f32;
        project.font_mut().line_height = (ratio * 1000.0).round() / 1000.0;
    }

    // Keeping the baseline where it was keeps text where the watch face's layout put it.
    if let Some(face) = &face {
        let ascender = VerticalMetrics::of(face, size as f32).ascender.round() as i32;
        project.global_adjust_metric = Some(Metric {
            y_offset: file.base - ascender,
            ..Default::default()
        });
    }

    let layout = project.layout.get_or_insert_default();
    layout.padding = file.padding.into_iter().max().unwrap_or_default().max(0);
    layout.spacing = file.spacing.into_iter().max().unwrap_or_default().max(0);
    layout.page = file.pages.max(1);

    if file.padding.iter().any(|side| *side != file.padding[0]) {
        left_out.push("uneven padding, now the largest side all round".to_owned());
    }

    if file.outline > 0 {
        let style = project.style.get_or_insert_default();
        style.use_stroke = true;
        style.stroke = Some(Fill {
            color: GLYPH_COLOR.to_owned(),
            width: file.outline,
            ..Default::default()
        });
    }

    if file.has_kerning {
        left_out.push("kerning".to_owned());
    }

    project.ui = Some(Ui {
        preview_text: text.chars().take(PREVIEW_CHARACTERS).collect(),
    });

    (project, left_out)
}

/// The em size in pixels, which is what a project's size is.
///
/// A positive BMFont size is the cell height, which only the font can turn into an em size.
/// Glyphsmith writes its em size there too, so the line height tells the two apart.
fn em_size(file: &FntFile, face: Option<&Face>) -> i32 {
    let size = file.size.abs().max(1);
    let Some(face) = face.filter(|_| file.size > 0) else {
        return size;
    };
    let Some(os2) = face.tables().os2 else {
        return size;
    };
    let cell = i32::from(os2.windows_ascender()) - i32::from(os2.windows_descender());

    if cell <= 0 {
        return size;
    }

    let em_from_cell = size as f32 * face.units_per_em() as f32 / cell as f32;
    let line_height = file.line_height as f32;
    let cell_when_em = size as f32 * cell as f32 / face.units_per_em() as f32;

    if (line_height - size as f32).abs() < (line_height - cell_when_em).abs() {
        em_from_cell.round().max(1.0) as i32
    } else {
        size
    }
}

/// Where the font should come from once installed, by the PostScript name it most likely has.
fn missing_font(file: &FntFile) -> FontResource {
    let family: String = file
        .face
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let style = match (file.bold, file.italic) {
        (true, true) => "-BoldItalic",
        (true, false) => "-Bold",
        (false, true) => "-Italic",
        (false, false) => "",
    };

    FontResource::installed(Vec::new(), &format!("{family}{style}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bmfont::BitmapFontBuilder;
    use crate::device::DeviceCatalog;
    use crate::font_set::FontSet;
    use crate::font_set::import::import;
    use crate::test_support::sample_font;

    const BMFONT_TEXT: &str = "\
info face=\"Nowhere Sans\" size=-32 bold=1 italic=0 charset=\"\" unicode=1 stretchH=100 \
smooth=1 aa=1 padding=1,2,1,2 spacing=1,1 outline=2
common lineHeight=40 base=31 scaleW=256 scaleH=256 pages=1 packed=0
page id=0 file=\"clock_0.png\"
chars count=4
char id=32   x=0 y=0 width=0 height=0 xoffset=0 yoffset=0 xadvance=8 page=0 chnl=15
char id=48   x=0 y=0 width=9 height=20 xoffset=1 yoffset=6 xadvance=11 page=0 chnl=15
char id=49   x=9 y=0 width=9 height=20 xoffset=1 yoffset=6 xadvance=11 page=0 chnl=15
char id=58   x=18 y=0 width=4 height=14 xoffset=1 yoffset=10 xadvance=6 page=0 chnl=15
kernings count=1
kerning first=49 second=49 amount=-1
";

    #[test]
    fn reads_the_text_and_xml_formats_alike() {
        let xml = r#"<?xml version="1.0"?>
<font>
  <info face="Nowhere &amp; Sans" size="-32" bold="1" italic="0" padding="1,2,1,2" spacing="1,1" outline="2"/>
  <common lineHeight="40" base="31" scaleW="256" scaleH="256" pages="1"/>
  <chars count="4">
    <char id="32" x="0" y="0"/><char id="48" x="0" y="0"/>
    <char id="49" x="9" y="0"/>
    <char id="58" x="18" y="0"/>
  </chars>
  <kernings count="1"><kerning first="49" second="49" amount="-1"/></kernings>
</font>"#;

        let text = parse(BMFONT_TEXT);
        let mut from_xml = parse(xml);

        assert_eq!(from_xml.face, "Nowhere & Sans");
        from_xml.face = text.face.clone();
        assert_eq!(from_xml, text);
        assert_eq!(
            text,
            FntFile {
                face: "Nowhere Sans".to_owned(),
                size: -32,
                bold: true,
                italic: false,
                padding: [1, 2, 1, 2],
                spacing: [1, 1],
                outline: 2,
                line_height: 40,
                base: 31,
                pages: 1,
                characters: vec![' ', '0', '1', ':'],
                has_kerning: true,
            }
        );
    }

    #[test]
    fn lists_a_font_it_cant_find_as_missing_and_says_what_it_left_out() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("clock.fnt");
        fs::write(&path, BMFONT_TEXT).unwrap();

        let imported = import(&[path], folder.path()).unwrap();
        let project = folder.path().join("face.toml");
        fs::write(&project, &imported.text).unwrap();
        let set = FontSet::read(&project, &DeviceCatalog::default()).unwrap();
        let font = &set.fonts[0].project;

        assert_eq!(
            imported.dropped,
            [
                "clock.fnt: the font Nowhere Sans, which isn't installed or beside the file, \
                 uneven padding, now the largest side all round, kerning"
            ]
        );
        assert_eq!(set.font_ids(), ["Clock"]);
        assert_eq!(font.text, "01:");
        assert_eq!(font.font().unwrap().size, 32);
        assert_eq!(font.font().unwrap().line_height, 1.25);
        assert_eq!(font.layout.unwrap().padding, 2);
        assert_eq!(
            font.style.as_ref().unwrap().stroke.as_ref().unwrap().width,
            2
        );
        assert!(imported.text.contains("installed = \"NowhereSans-Bold\""));
    }

    #[test]
    fn rebuilds_its_own_fnt_files_with_the_font_beside_them() {
        let folder = tempfile::tempdir().unwrap();
        let font_path = folder.path().join("sample.ttf");
        fs::write(&font_path, sample_font()).unwrap();
        let original = new_project(
            "Clock",
            vec![FontResource::from_file(sample_font().to_vec(), &font_path)],
            40,
            "0123456789:",
        )
        .unwrap();
        let built = BitmapFontBuilder::new(&original).build().unwrap();
        let fnt_path = folder.path().join("clock.fnt");
        fs::write(&fnt_path, built.fnt_text("clock")).unwrap();

        let imported = import(&[fnt_path], folder.path()).unwrap();
        let project = folder.path().join("face.toml");
        fs::write(&project, &imported.text).unwrap();
        let set = FontSet::read(&project, &DeviceCatalog::default()).unwrap();
        let rebuilt = BitmapFontBuilder::new(&set.fonts[0].project)
            .build()
            .unwrap();

        assert_eq!(imported.dropped, Vec::<String>::new());
        assert!(imported.text.contains("file = \"sample.ttf\""));
        assert_eq!(set.fonts[0].project.text, "0123456789:");
        assert_eq!(rebuilt.fnt_text("clock"), built.fnt_text("clock"));
    }

    #[test]
    fn refuses_binary_files() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("clock.fnt");
        fs::write(&path, b"BMF\x03\x01").unwrap();

        let error = read_project(&path).unwrap_err().to_string();

        assert!(error.contains("binary"), "{error}");
    }
}
