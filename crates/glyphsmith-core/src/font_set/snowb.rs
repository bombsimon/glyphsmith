//! Bringing snowb `.sbf` projects in as fonts of a project, and sending fonts out as them.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::{FontSet, FontSetError, edit_value, font_key, invalid, settings_table, unlisted_value};
use crate::fonts_xml::resource_id;
use crate::sbf::{self, FontResource, Project, ReferenceScreen};
use crate::target::ExportTarget;

/// How far apart imported preview lines sit, as a share of the screen's height.
const PREVIEW_LINE_SPACING: f64 = 0.12;

/// A project made from `.sbf` files, and what it couldn't hold of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    /// The project file's text.
    pub text: String,
    /// What was left out, like `clock.sbf: shadow`.
    pub dropped: Vec<String>,
}

/// Makes a project with one font per `.sbf` file, to be saved in `folder`.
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

    for path in paths {
        let file_name = path.file_name().unwrap_or_default().to_string_lossy();
        let mut project = sbf::decode(&fs::read(path)?)
            .map_err(|error| invalid(format!("{file_name}: {error}")))?;
        let sbf_folder = path.parent().unwrap_or(Path::new(""));
        keep_font_files(&mut project, sbf_folder, folder)?;

        let left_out = unsupported(&project);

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

        let mut font = toml_edit::Table::new();

        if let Some(screen) = project
            .font()
            .and_then(|font| font.reference_screen.clone())
        {
            let preset = font_key(&screen_name(&screen));
            screens
                .entry(&preset)
                .or_insert_with(|| toml_edit::Item::Table(preset_table(&screen, &project)));
            font.insert("screens", toml_edit::value(&preset));
        }

        for (key, value) in settings_table(&project, folder) {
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

impl FontSet {
    /// Writes each font into `folder` as `<name>.sbf` at its design size, returning the files.
    pub fn export_snowb(&self, folder: &Path) -> Result<Vec<PathBuf>, FontSetError> {
        fs::create_dir_all(folder)?;

        self.fonts
            .iter()
            .map(|font| {
                let mut project = font.project.clone();
                // Where and for which screens it's built is the project file's to say.
                project.export_outputs.clear();
                project.export_screens.clear();
                project.design_size_in_screen_folder = false;
                let path = folder.join(format!("{}.sbf", font.name));
                fs::write(&path, sbf::encode(&project))?;

                Ok(path)
            })
            .collect()
    }
}

/// Points each embedded font at a file: where it came from when that's still there, or else
/// a copy written to `folder/fonts`.
fn keep_font_files(
    project: &mut Project,
    sbf_folder: &Path,
    folder: &Path,
) -> Result<(), FontSetError> {
    let Some(font) = project.style.as_mut().and_then(|style| style.font.as_mut()) else {
        return Ok(());
    };

    for resource in &mut font.fonts {
        let source = resource.source.clone().unwrap_or_default();

        if !source.installed_name.is_empty() {
            continue;
        }

        let original = sbf_folder.join(&source.path);

        if !source.path.is_empty() && original.is_file() {
            *resource = FontResource::from_file(resource.font.to_vec(), &original);

            continue;
        }

        if resource.is_missing() {
            continue;
        }

        let fonts_folder = folder.join("fonts");
        fs::create_dir_all(&fonts_folder)?;
        let copy = fonts_folder.join(format!("{}.ttf", font_key(&resource.name())));

        if fs::read(&copy).ok().as_deref() != Some(&resource.font[..]) {
            fs::write(&copy, &resource.font)?;
        }

        *resource = FontResource::from_file(resource.font.to_vec(), &copy);
    }

    Ok(())
}

/// What snowb can hold that a project can't, by name, when it's set to more than snowb's
/// defaults, which change nothing in a built font.
fn unsupported(project: &Project) -> Vec<&'static str> {
    let style = project.style.clone().unwrap_or_default();
    let layout = project.layout.unwrap_or_default();
    let fills = [style.fill.as_ref(), style.stroke.as_ref()];

    [
        (
            fills
                .into_iter()
                .flatten()
                .any(|fill| fill.r#type != crate::bmfont::SOLID_FILL),
            "gradient and pattern fills",
        ),
        (style.use_shadow, "shadow"),
        (style.use_inner_shadow, "inner shadow"),
        (!layout.auto || layout.fixed_size, "fixed page size"),
        (
            style.render.as_ref().is_some_and(|render| render.mode != 0),
            "distance field rendering",
        ),
        (
            project
                .glyphs
                .values()
                .any(|glyph| !glyph.kerning.is_empty()),
            "kerning",
        ),
        (!project.glyph_images.is_empty(), "glyph images"),
    ]
    .into_iter()
    .filter_map(|(found, name)| found.then_some(name))
    .collect()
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

/// A screen as the file names it: like its resource folder, or by device id.
pub fn screen_name(screen: &ReferenceScreen) -> String {
    if ReferenceScreen::parse_qualified(&screen.device).is_some() || screen.device.is_empty() {
        crate::export::resource_folder(screen)
            .trim_start_matches("resources-")
            .to_owned()
    } else {
        screen.device.clone()
    }
}

fn preset_table(screen: &ReferenceScreen, project: &Project) -> toml_edit::Table {
    let mut preset = toml_edit::Table::new();
    preset.insert("design", toml_edit::value(screen_name(screen)));

    if !project.export_screens.is_empty() {
        let sizes: toml_edit::Array = project.export_screens.iter().map(screen_name).collect();
        preset.insert("sizes", toml_edit::value(sizes));
    }

    if project.design_size_in_screen_folder {
        preset.insert("fallback", toml_edit::value(false));
    }

    preset
}

/// snowb's preview lines as texts on the face, stacked around its middle.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::DeviceCatalog;
    use crate::sbf::GlyphSource;
    use crate::test_support::sample_project;

    #[test]
    fn makes_a_font_of_each_file_and_says_what_it_left_out() {
        let folder = tempfile::tempdir().unwrap();
        let mut project = sample_project();
        project.style.get_or_insert_default().use_shadow = true;
        project.glyph_mut('1').source = Some(GlyphSource {
            letter: "7".to_owned(),
            ..Default::default()
        });
        project.ui = Some(sbf::Ui {
            preview_text: "12:30\n\n".to_owned(),
        });
        let mut date = sample_project();
        date.ui = Some(sbf::Ui {
            preview_text: "Mon 7".to_owned(),
        });
        let clock = folder.path().join("Big Clock.sbf");
        fs::write(&clock, sbf::encode(&project)).unwrap();
        fs::write(folder.path().join("date.sbf"), sbf::encode(&date)).unwrap();

        let imported = import(&[clock, folder.path().join("date.sbf")], folder.path()).unwrap();
        let path = folder.path().join("face.toml");
        fs::write(&path, &imported.text).unwrap();
        let set = FontSet::read(&path, &DeviceCatalog::default()).unwrap();

        assert_eq!(imported.dropped, ["Big Clock.sbf: shadow"]);
        assert_eq!(
            set.preview
                .iter()
                .map(|text| (text.font.as_str(), text.text.as_str(), text.y))
                .collect::<Vec<_>>(),
            [("BigClock", "12:30", 0.44), ("Date", "Mon 7", 0.56)]
        );
        assert_eq!(set.font_ids(), ["BigClock", "Date"]);
        assert_eq!(set.fonts[0].project.text, project.text);
        assert_eq!(
            set.fonts[0]
                .project
                .glyph('1')
                .unwrap()
                .source
                .as_ref()
                .unwrap()
                .letter,
            "7"
        );
        assert!(!set.fonts[0].project.font().unwrap().fonts[0].is_missing());

        let exported = set.export_snowb(&folder.path().join("out")).unwrap();
        let reread = sbf::decode(&fs::read(&exported[0]).unwrap()).unwrap();

        assert_eq!(reread.text, project.text);
        assert_eq!(reread.font().unwrap().size, project.font().unwrap().size);
    }
}
