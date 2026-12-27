//! Bringing snowb `.sbf` projects in as fonts of a project, and sending fonts out as them.

use std::fs;
use std::path::{Path, PathBuf};

use super::{FontSet, FontSetError, ImageFiles, font_key, invalid};
use crate::sbf::{self, FontResource, Project, ReferenceScreen};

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

/// Reads a `.sbf` for importing into a project saved in `folder`, with what the project
/// can't hold of it.
pub(super) fn read_project(
    path: &Path,
    folder: &Path,
) -> Result<(Project, Vec<String>), FontSetError> {
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut project =
        sbf::decode(&fs::read(path)?).map_err(|error| invalid(format!("{file_name}: {error}")))?;
    keep_font_files(&mut project, path.parent().unwrap_or(Path::new("")), folder)?;
    let left_out = unsupported(&project)
        .into_iter()
        .map(str::to_owned)
        .collect();

    Ok((project, left_out))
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
                .filter(|fill| fill.r#type == crate::bmfont::PATTERN_FILL)
                .any(|fill| {
                    !fill
                        .pattern_texture
                        .as_ref()
                        .is_some_and(|texture| ImageFiles::is_png(&texture.buffer))
                }),
            "patterns that aren't PNG images",
        ),
        (layout.page > 1, "several pages"),
        (
            style.render.as_ref().is_some_and(|render| render.mode != 0),
            "distance field rendering",
        ),
        (
            project
                .glyph_images
                .iter()
                .any(|image| image.selected && !ImageFiles::is_png(&image.buffer)),
            "glyph images that aren't PNG images",
        ),
    ]
    .into_iter()
    .filter_map(|(found, name)| found.then_some(name))
    .collect()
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

pub(super) fn preset_table(screen: &ReferenceScreen, project: &Project) -> toml_edit::Table {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::DeviceCatalog;
    use crate::font_set::import::import;
    use crate::sbf::GlyphSource;
    use crate::test_support::sample_project;

    #[test]
    fn writes_png_glyph_images_beside_the_project_with_their_metrics() {
        let folder = tempfile::tempdir().unwrap();
        let star = tiny_skia::Pixmap::new(2, 2).unwrap().encode_png().unwrap();
        let mut project = sample_project();
        project.glyph_images.push(sbf::GlyphImage {
            letter: "1".to_owned(),
            buffer: star.clone(),
            selected: true,
            adjust_metric: Some(sbf::Metric {
                x_advance: 4,
                ..Default::default()
            }),
            ..Default::default()
        });
        // Only the selected image is drawn, so another for the same character is left be.
        project.glyph_images.push(sbf::GlyphImage {
            letter: "2".to_owned(),
            buffer: b"GIF89a".to_vec(),
            ..Default::default()
        });
        let clock = folder.path().join("clock.sbf");
        fs::write(&clock, sbf::encode(&project)).unwrap();

        let imported = import(&[clock], folder.path()).unwrap();
        let path = folder.path().join("face.toml");
        fs::write(&path, &imported.text).unwrap();
        let set = FontSet::read(&path, &DeviceCatalog::default()).unwrap();

        assert_eq!(
            fs::read(folder.path().join("clock-0031.png")).unwrap(),
            star
        );
        assert_eq!(imported.dropped, Vec::<String>::new());
        assert_eq!(set.fonts[0].project.glyph_image('1').unwrap().buffer, star);
        assert_eq!(
            set.fonts[0].value(&["glyphs", "1", "x_advance"]),
            Some(&toml::Value::Integer(4))
        );
    }

    #[test]
    fn writes_png_patterns_beside_the_project() {
        let folder = tempfile::tempdir().unwrap();
        let image = tiny_skia::Pixmap::new(2, 2).unwrap().encode_png().unwrap();
        let mut project = sample_project();
        let style = project.style.get_or_insert_default();
        style.fill = Some(sbf::Fill {
            r#type: crate::bmfont::PATTERN_FILL,
            color: "#ffffff".to_owned(),
            pattern_texture: Some(sbf::PatternTexture {
                buffer: image.clone(),
                scale: 2.0,
                repetition: "repeat-y".to_owned(),
            }),
            ..Default::default()
        });
        let mut jpeg = project.clone();
        jpeg.style
            .as_mut()
            .unwrap()
            .fill
            .as_mut()
            .unwrap()
            .pattern_texture
            .as_mut()
            .unwrap()
            .buffer = b"\xff\xd8\xff".to_vec();
        let clock = folder.path().join("clock.sbf");
        let photo = folder.path().join("photo.sbf");
        fs::write(&clock, sbf::encode(&project)).unwrap();
        fs::write(&photo, sbf::encode(&jpeg)).unwrap();

        let imported = import(&[clock, photo], folder.path()).unwrap();
        let path = folder.path().join("face.toml");
        fs::write(&path, &imported.text).unwrap();
        let set = FontSet::read(&path, &DeviceCatalog::default()).unwrap();

        assert_eq!(
            fs::read(folder.path().join("clock-pattern.png")).unwrap(),
            image
        );
        assert!(
            imported.text.contains(
                r#"pattern = { image = "clock-pattern.png", scale = 2.0, repeat = "repeat-y" }"#
            ),
            "{}",
            imported.text
        );
        assert_eq!(
            imported.dropped,
            ["photo.sbf: patterns that aren't PNG images"]
        );
        assert_eq!(set.fonts.len(), 2);
    }

    #[test]
    fn makes_a_font_of_each_file_and_says_what_it_left_out() {
        let folder = tempfile::tempdir().unwrap();
        let mut project = sample_project();
        project.glyph_images.push(sbf::GlyphImage {
            letter: "1".to_owned(),
            buffer: b"GIF89a".to_vec(),
            selected: true,
            ..Default::default()
        });
        let layout = project.layout.get_or_insert_default();
        layout.auto = false;
        layout.width = 300;
        layout.height = 200;
        layout.fixed_size = true;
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

        assert_eq!(
            imported.dropped,
            ["Big Clock.sbf: glyph images that aren't PNG images"]
        );
        assert!(
            imported
                .text
                .contains("page_size = { width = 300, height = 200, fixed = true }"),
            "{}",
            imported.text
        );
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
