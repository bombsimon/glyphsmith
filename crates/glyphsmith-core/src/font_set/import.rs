//! Making a project from fonts built or designed elsewhere: snowb `.sbf` projects and BMFont
//! `.fnt` files.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::{
    FontSetError, ImageFiles, edit_value, fnt, font_key, settings_table, snowb, unlisted_value,
};
use crate::bmfont::PATTERN_FILL;
use crate::fonts_xml::resource_id;
use crate::sbf::Project;
use crate::target::ExportTarget;

/// How far apart imported preview lines sit, as a share of the screen's height.
const PREVIEW_LINE_SPACING: f64 = 0.12;

/// A project made from imported files, and what it couldn't hold of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    /// The project file's text.
    pub text: String,
    /// What was left out, like `clock.sbf: shadow`.
    pub dropped: Vec<String>,
}

/// Writes the PNG patterns a project holds into `folder`, so its settings can name them.
fn write_patterns(
    project: &Project,
    name: &str,
    folder: &Path,
    images: &mut ImageFiles,
) -> Result<(), FontSetError> {
    let Some(style) = &project.style else {
        return Ok(());
    };

    for (fill, stem) in [
        (style.fill.as_ref(), format!("{name}-pattern")),
        (style.stroke.as_ref(), format!("{name}-stroke-pattern")),
    ] {
        let texture = fill
            .filter(|fill| fill.r#type == PATTERN_FILL)
            .and_then(|fill| fill.pattern_texture.as_ref())
            .filter(|texture| ImageFiles::is_png(&texture.buffer));

        if let Some(texture) = texture {
            images.write_new(folder, &stem, &texture.buffer)?;
        }
    }

    Ok(())
}

/// Writes the PNG glyph images snowb draws into `folder`, and makes each character's
/// offsets and kerning those of its image, as snowb measures it by the image.
fn write_glyph_images(
    project: &mut Project,
    name: &str,
    folder: &Path,
    images: &mut ImageFiles,
) -> Result<(), FontSetError> {
    let characters: Vec<char> = project.characters().collect();

    for letter in characters {
        let Some(image) = project
            .glyph_image(letter)
            .filter(|image| ImageFiles::is_png(&image.buffer))
            .cloned()
        else {
            continue;
        };

        images.write_new(
            folder,
            &format!("{name}-{:04x}", u32::from(letter)),
            &image.buffer,
        )?;
        let glyph = project.glyph_mut(letter);
        glyph.adjust_metric = image.adjust_metric;
        glyph.kerning = image.kerning;
    }

    Ok(())
}

/// The file extensions [`import`] reads.
pub const EXTENSIONS: [&str; 2] = ["sbf", "fnt"];

/// Makes a project with one font per `.sbf` or `.fnt` file, to be saved in `folder`.
///
/// Embedded fonts no longer found where they came from are written to `folder/fonts`.
pub fn import(paths: &[PathBuf], folder: &Path) -> Result<Imported, FontSetError> {
    let mut document = toml_edit::DocumentMut::new();
    document.insert("output", toml_edit::value("resources/fonts"));
    let mut screens = toml_edit::Table::new();
    let mut fonts = toml_edit::Table::new();
    let mut names = BTreeSet::new();
    let mut targets: Vec<ExportTarget> = Vec::new();
    let mut dropped = Vec::new();
    let mut previews: Vec<(String, String)> = Vec::new();
    let mut images = ImageFiles::default();

    for path in paths {
        let file_name = path.file_name().unwrap_or_default().to_string_lossy();
        let is_fnt = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("fnt"));
        let (mut project, left_out) = if is_fnt {
            fnt::read_project(path)?
        } else {
            snowb::read_project(path, folder)?
        };

        if !left_out.is_empty() {
            dropped.push(format!("{file_name}: {}", left_out.join(", ")));
        }

        let target = ExportTarget::of(&project);

        if !targets.contains(&target) {
            targets.push(target);
        }

        let name = unused_name(&font_key(&project_name(&project, path)), &names);
        names.insert(name.clone());
        let preview_text = project.ui.as_ref().map(|ui| ui.preview_text.as_str());

        for line in preview_text.unwrap_or_default().lines() {
            if !line.trim().is_empty() {
                previews.push((resource_id(&name), line.trim().to_owned()));
            }
        }

        write_patterns(&project, &name, folder, &mut images)?;
        write_glyph_images(&mut project, &name, folder, &mut images)?;
        let mut font = toml_edit::Table::new();

        if let Some(screen) = project
            .font()
            .and_then(|font| font.reference_screen.clone())
        {
            let preset = font_key(&snowb::screen_name(&screen));
            screens
                .entry(&preset)
                .or_insert_with(|| toml_edit::Item::Table(snowb::preset_table(&screen, &project)));
            font.insert("screens", toml_edit::value(&preset));
        }

        for (key, value) in settings_table(&project, folder, &images) {
            let unlisted = unlisted_value(&[key.as_str()]);
            let empty = matches!(&value, toml::Value::Table(table) if table.is_empty());

            if empty || unlisted.as_ref() == Some(&value) {
                continue;
            }

            match (key.as_str(), value) {
                ("glyphs", toml::Value::Table(glyphs)) => {
                    font.insert("glyphs", glyph_tables(&glyphs));
                }
                (key, value) => {
                    font.insert(key, toml_edit::Item::Value(edit_value(&value)));
                }
            }
        }

        fonts.insert(&name, toml_edit::Item::Table(font));
    }

    if targets.len() > 1 {
        dropped.push("the files are for different targets, so all are built for one".to_owned());
    }

    if let Some(target) = targets
        .first()
        .filter(|target| **target != ExportTarget::ConnectIq)
    {
        document.insert("target", toml_edit::value(target.name()));
    }

    if !screens.is_empty() {
        screens.set_implicit(true);
        document.insert("screens", toml_edit::Item::Table(screens));
    }

    fonts.set_implicit(true);
    document.insert("fonts", toml_edit::Item::Table(fonts));

    if !previews.is_empty() {
        document.insert("preview", preview_tables(&previews));
    }

    Ok(Imported {
        text: document.to_string(),
        dropped,
    })
}

fn project_name(project: &Project, path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();

    if stem.is_empty() {
        project.name.clone()
    } else {
        stem.into_owned()
    }
}

/// `name`, or `name_2`, `name_3` and so on when that's taken.
fn unused_name(name: &str, taken: &BTreeSet<String>) -> String {
    let name = if name.is_empty() { "font" } else { name };

    (1..)
        .map(|number| {
            if number == 1 {
                name.to_owned()
            } else {
                format!("{name}_{number}")
            }
        })
        .find(|candidate| !taken.contains(candidate))
        .unwrap_or_default()
}

/// The imported preview lines as texts on the face, stacked around its middle.
fn preview_tables(previews: &[(String, String)]) -> toml_edit::Item {
    let middle = (previews.len() as f64 - 1.0) / 2.0;
    let mut tables = toml_edit::ArrayOfTables::new();

    for (index, (font, text)) in previews.iter().enumerate() {
        let y = 0.5 + (index as f64 - middle) * PREVIEW_LINE_SPACING;
        let mut table = toml_edit::Table::new();
        table.insert("font", toml_edit::value(font));
        table.insert("text", toml_edit::value(text));
        table.insert("x", toml_edit::value(0.5));
        table.insert(
            "y",
            toml_edit::value((y.clamp(0.05, 0.95) * 1000.0).round() / 1000.0),
        );
        tables.push(table);
    }

    toml_edit::Item::ArrayOfTables(tables)
}

/// A group per glyph, named after its character, so each sets only its own.
fn glyph_tables(glyphs: &toml::Table) -> toml_edit::Item {
    let mut tables = toml_edit::Table::new();
    tables.set_implicit(true);

    for (character, state) in glyphs {
        let Some(state) = state.as_table() else {
            continue;
        };
        let mut group = toml_edit::Table::new();

        for (key, value) in state {
            group.insert(key, toml_edit::Item::Value(edit_value(value)));
        }

        tables.insert(character, toml_edit::Item::Table(group));
    }

    toml_edit::Item::Table(tables)
}
