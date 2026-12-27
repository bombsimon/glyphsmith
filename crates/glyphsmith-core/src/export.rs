//! Writing a built font's files, for the reference screen and for other screen sizes.
//!
//! Each other size goes into a folder named the way Connect IQ names a resource folder for a
//! screen shape and size, like `resources-round-260x260`, so the compiler picks the font for
//! that size. Folders are created when missing.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use thiserror::Error;

use crate::bmfont::{BitmapFont, BitmapFontBuilder, BuildError};
use crate::device::ScreenShape;
use crate::fonts_xml::{self, Change, FontDeclaration, FontsXmlError};
use crate::sbf::{ExportOutput, Project, ReferenceScreen};
use crate::screen_scale::{reference_screen, scale_for_screen};
use crate::target::ExportTarget;

/// The folder name every resource folder name starts with.
const RESOURCES: &str = "resources";

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("{0} needs a file name")]
    NoFileName(PathBuf),
    #[error("other screen sizes need the screen the project is designed for")]
    NoReferenceScreen,
    #[error("the design size's own folder needs the design screen's shape, like round-454x454")]
    NoDesignScreenShape,
    #[error(transparent)]
    Build(#[from] BuildError),
    #[error("writing {path}: {source}")]
    Write { path: PathBuf, source: io::Error },
    #[error("updating {path}: {source}")]
    FontsXml {
        path: PathBuf,
        source: FontsXmlError,
    },
}

/// Whether an export writes its files, or only finds the files that writing would change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportMode {
    Write,
    /// Writes nothing, so CI can tell built fonts that weren't rebuilt after a change.
    Check,
}

/// What exporting one font wrote.
#[derive(Debug)]
pub struct Export {
    /// Every file written, the `.fnt` first. In a check, every file writing would change,
    /// `fonts.xml` included.
    pub written: Vec<PathBuf>,
    /// How the `fonts.xml` beside the font changed, with the font's id, when there is one.
    pub fonts_xml: Option<(Change, String)>,
}

impl Export {
    /// What happened to `fonts.xml`, like `added Time to fonts.xml`, when it changed.
    pub fn fonts_xml_summary(&self) -> Option<String> {
        match &self.fonts_xml {
            Some((Change::Added, id)) => Some(format!("added {id} to {}", fonts_xml::FILE_NAME)),
            Some((Change::Updated, id)) => {
                Some(format!("updated {id} in {}", fonts_xml::FILE_NAME))
            }
            Some((Change::Unchanged, _)) | None => None,
        }
    }
}

/// What exporting to one output wrote, for the design screen and each other size.
#[derive(Debug)]
pub struct OutputExport {
    pub export: Export,
    pub screens: Vec<ScreenExport>,
}

/// What exporting the font for another screen size wrote.
#[derive(Debug)]
pub struct ScreenExport {
    pub screen: ReferenceScreen,
    pub export: Export,
    /// Settings that were approximated or characters that were skipped at this size.
    pub warnings: Vec<String>,
}

/// Writes the font's files for its target beside `fnt_path`.
///
/// For Connect IQ, the font is also declared in a `fonts.xml` already in that folder, with
/// `font_id` as its id when given. A `fonts.xml` is never created.
pub fn export_font(
    font: &BitmapFont,
    characters: &str,
    fnt_path: &Path,
    font_id: Option<&str>,
    mode: ExportMode,
) -> Result<Export, ExportError> {
    let stem = file_stem(fnt_path)?;
    let folder = fnt_path.parent().unwrap_or(Path::new(""));
    let mut written = Vec::new();

    for file in font.files(&stem)? {
        let path = folder.join(&file.name);

        match mode {
            ExportMode::Write => {
                fs::write(&path, &file.contents).map_err(|source| ExportError::Write {
                    path: path.clone(),
                    source,
                })?;
            }
            ExportMode::Check if fs::read(&path).ok().as_deref() == Some(&file.contents[..]) => {
                continue;
            }
            ExportMode::Check => {}
        }

        written.push(path);
    }

    if font.target != ExportTarget::ConnectIq {
        return Ok(Export {
            written,
            fonts_xml: None,
        });
    }

    let mut declaration = FontDeclaration::for_built_font(&format!("{stem}.fnt"), characters, font);

    if let Some(id) = font_id {
        declaration.id = id.to_owned();
    }

    let change = fonts_xml::update_in_folder(folder, &declaration, mode).map_err(|source| {
        ExportError::FontsXml {
            path: folder.join(fonts_xml::FILE_NAME),
            source,
        }
    })?;

    if mode == ExportMode::Check && change.is_some_and(|change| change != Change::Unchanged) {
        written.push(folder.join(fonts_xml::FILE_NAME));
    }

    Ok(Export {
        written,
        fonts_xml: change.map(|change| (change, declaration.id)),
    })
}

/// Writes a font built for the design screen to each output, then the project's other sizes.
///
/// Each size is built once and written to every output, so naming one font twice costs little.
pub fn export_all(
    font: &BitmapFont,
    project: &Project,
    outputs: &[ExportOutput],
    mode: ExportMode,
) -> Result<Vec<OutputExport>, ExportError> {
    let design_screen = design_screen_folder(project)?;
    let needs_reference = !project.export_screens.is_empty() || design_screen.is_some();

    if needs_reference && reference_screen(project).is_none() {
        return Err(ExportError::NoReferenceScreen);
    }

    // With the design size in its own folder, the same screen among the others would be written twice.
    let screen_fonts = project
        .export_screens
        .iter()
        .filter(|screen| design_screen.is_none_or(|design| !same_screen(design, screen)))
        .map(|screen| {
            let font = BitmapFontBuilder::new(&scale_for_screen(project, screen)).build()?;

            Ok((screen, font))
        })
        .collect::<Result<Vec<_>, ExportError>>()?;

    outputs
        .iter()
        .map(|output| {
            let fnt_path = fnt_path(output);
            let font_id = Some(output.font_id.as_str()).filter(|id| !id.is_empty());
            let design_path = match design_screen {
                Some(screen) => path_for_screen(&fnt_path, screen),
                None => fnt_path.clone(),
            };
            create_folder_for(&design_path, mode)?;
            let export = export_font(font, &project.text, &design_path, font_id, mode)?;
            let screens = screen_fonts
                .iter()
                .map(|(screen, screen_font)| {
                    let path = path_for_screen(&fnt_path, screen);
                    create_folder_for(&path, mode)?;

                    Ok(ScreenExport {
                        screen: (*screen).clone(),
                        export: export_font(screen_font, &project.text, &path, font_id, mode)?,
                        warnings: screen_font.warnings.clone(),
                    })
                })
                .collect::<Result<_, ExportError>>()?;

            Ok(OutputExport { export, screens })
        })
        .collect()
}

/// Where an output's `.fnt` goes. The extension is added rather than swapped, so a name
/// with a dot, like `date.v2`, keeps it.
pub fn fnt_path(output: &ExportOutput) -> PathBuf {
    PathBuf::from(format!("{}.fnt", output.path))
}

/// The design screen, when the design size goes into that screen's own folder.
fn design_screen_folder(project: &Project) -> Result<Option<&ReferenceScreen>, ExportError> {
    if !project.design_size_in_screen_folder {
        return Ok(None);
    }

    match reference_screen(project) {
        None => Err(ExportError::NoReferenceScreen),
        // A screen known only by its size would land in a rectangle folder, wrong for a watch.
        Some(screen) if screen.shape.is_empty() => Err(ExportError::NoDesignScreenShape),
        Some(screen) => Ok(Some(screen)),
    }
}

fn same_screen(left: &ReferenceScreen, right: &ReferenceScreen) -> bool {
    resource_folder(left) == resource_folder(right)
}

fn create_folder_for(path: &Path, mode: ExportMode) -> Result<(), ExportError> {
    match path.parent() {
        Some(folder) if mode == ExportMode::Write && !folder.as_os_str().is_empty() => {
            fs::create_dir_all(folder).map_err(|source| ExportError::Write {
                path: folder.to_path_buf(),
                source,
            })
        }
        _ => Ok(()),
    }
}

/// The resource folder for a screen's shape and size, like `resources-round-260x260`.
pub fn resource_folder(screen: &ReferenceScreen) -> String {
    format!(
        "{RESOURCES}-{}-{}x{}",
        ScreenShape::from_sdk(&screen.shape).resource_qualifier(),
        screen.width,
        screen.height
    )
}

/// Where the font for `screen` goes, given where the font for the reference screen goes.
///
/// Inside a resource folder, such as `resources/fonts/time.fnt`, that folder is swapped for
/// the screen's own, giving `resources-round-260x260/fonts/time.fnt`. Anywhere else the
/// screen's folder is made beside the font, giving `resources-round-260x260/time.fnt`.
pub fn path_for_screen(fnt_path: &Path, screen: &ReferenceScreen) -> PathBuf {
    let folder = resource_folder(screen);
    let components: Vec<Component> = fnt_path.components().collect();
    let resources = components[..components.len().saturating_sub(1)]
        .iter()
        .rposition(|component| is_resource_folder(component.as_os_str()));

    match resources {
        Some(index) => components
            .iter()
            .enumerate()
            .map(|(position, component)| {
                if position == index {
                    folder.as_str().as_ref()
                } else {
                    component.as_os_str()
                }
            })
            .collect(),
        None => {
            let parent = fnt_path.parent().unwrap_or(Path::new(""));

            parent
                .join(&folder)
                .join(fnt_path.file_name().unwrap_or_default())
        }
    }
}

fn is_resource_folder(name: &std::ffi::OsStr) -> bool {
    name.to_str().is_some_and(|name| {
        name == RESOURCES
            || name
                .strip_prefix(RESOURCES)
                .is_some_and(|qualifiers| qualifiers.starts_with('-'))
    })
}

fn file_stem(fnt_path: &Path) -> Result<String, ExportError> {
    fnt_path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .ok_or_else(|| ExportError::NoFileName(fnt_path.to_path_buf()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::sample_project;

    fn screen(width: i32, height: i32, shape: &str) -> ReferenceScreen {
        ReferenceScreen {
            width,
            height,
            shape: shape.to_owned(),
            ..Default::default()
        }
    }

    #[test]
    fn names_folders_the_way_connect_iq_qualifies_them() {
        assert_eq!(
            resource_folder(&screen(260, 260, "round")),
            "resources-round-260x260"
        );
        assert_eq!(
            resource_folder(&screen(215, 180, "semi-round")),
            "resources-semiround-215x180"
        );
        assert_eq!(
            resource_folder(&screen(240, 400, "rectangle")),
            "resources-rectangle-240x400"
        );
    }

    #[test]
    fn swaps_the_resource_folder_for_the_screens_own() {
        let round = screen(260, 260, "round");

        assert_eq!(
            path_for_screen(Path::new("app/resources/fonts/time.fnt"), &round),
            Path::new("app/resources-round-260x260/fonts/time.fnt")
        );
        assert_eq!(
            path_for_screen(Path::new("app/resources-fr965/time.fnt"), &round),
            Path::new("app/resources-round-260x260/time.fnt")
        );
    }

    #[test]
    fn makes_the_screens_folder_beside_fonts_outside_resources() {
        let round = screen(260, 260, "round");

        assert_eq!(
            path_for_screen(Path::new("game/assets/time.fnt"), &round),
            Path::new("game/assets/resources-round-260x260/time.fnt")
        );
        assert_eq!(
            path_for_screen(Path::new("my-resources/time.fnt"), &round),
            Path::new("my-resources/resources-round-260x260/time.fnt")
        );
    }

    #[test]
    fn exports_font_and_page() {
        let folder = tempfile::tempdir().unwrap();
        let project = sample_project();
        let font = BitmapFontBuilder::new(&project).build().unwrap();

        let export = export_font(
            &font,
            &project.text,
            &folder.path().join("time.fnt"),
            None,
            ExportMode::Write,
        )
        .unwrap();

        assert!(
            fs::read_to_string(&export.written[0])
                .unwrap()
                .contains("file=\"time.png\"")
        );
        assert!(export.written[1].ends_with("time.png") && export.written[1].is_file());
        assert!(export.fonts_xml.is_none());
    }

    #[test]
    fn exports_playdate_fonts_without_touching_fonts_xml() {
        let folder = tempfile::tempdir().unwrap();
        let mut project = sample_project();
        ExportTarget::Playdate.set_on(&mut project);
        let font = BitmapFontBuilder::new(&project).build().unwrap();
        fs::write(
            folder.path().join(fonts_xml::FILE_NAME),
            "<fonts>\n</fonts>\n",
        )
        .unwrap();

        let export = export_font(
            &font,
            &project.text,
            &folder.path().join("time.fnt"),
            None,
            ExportMode::Write,
        )
        .unwrap();

        assert!(export.written.iter().all(|path| path.is_file()));
        assert!(export.fonts_xml.is_none());
        assert_eq!(
            fs::read_to_string(folder.path().join(fonts_xml::FILE_NAME)).unwrap(),
            "<fonts>\n</fonts>\n"
        );
    }

    #[test]
    fn declares_exported_font_in_existing_fonts_xml() {
        let folder = tempfile::tempdir().unwrap();
        let project = sample_project();
        let font = BitmapFontBuilder::new(&project).build().unwrap();
        fs::write(
            folder.path().join(fonts_xml::FILE_NAME),
            "<fonts>\n</fonts>\n",
        )
        .unwrap();

        let export = export_font(
            &font,
            "0123456789:\u{f004}",
            &folder.path().join("time.fnt"),
            None,
            ExportMode::Write,
        )
        .unwrap();
        let xml = fs::read_to_string(folder.path().join(fonts_xml::FILE_NAME)).unwrap();

        assert_eq!(export.fonts_xml, Some((Change::Added, "Time".to_owned())));
        assert_eq!(
            export.fonts_xml_summary().as_deref(),
            Some("added Time to fonts.xml")
        );
        assert!(xml.contains(
            r#"<font id="Time" filename="time.fnt" filter="0123456789:" antialias="true" />"#
        ));
    }

    /// The heart rate font of the example face, which draws `#` from another font.
    fn example_project() -> Project {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/face.toml");
        let set = crate::font_set::FontSet::read(&path, &crate::device::DeviceCatalog::default())
            .unwrap();

        set.fonts[1].project.clone()
    }

    fn output(path: &Path, font_id: &str) -> ExportOutput {
        ExportOutput {
            path: path.to_string_lossy().into_owned(),
            font_id: font_id.to_owned(),
        }
    }

    #[test]
    fn checks_which_files_a_build_would_change_without_writing_them() {
        let folder = tempfile::tempdir().unwrap();
        let mut project = example_project();
        project.export_screens = vec![screen(260, 260, "round")];
        let font = BitmapFontBuilder::new(&project).build().unwrap();
        let outputs = [output(
            &folder.path().join("resources/fonts/heart_rate"),
            "",
        )];
        let changed = |project: &Project| -> Vec<PathBuf> {
            let font = BitmapFontBuilder::new(project).build().unwrap();
            let mut paths: Vec<PathBuf> = export_all(&font, project, &outputs, ExportMode::Check)
                .unwrap()
                .into_iter()
                .flat_map(|output| {
                    let screens = output.screens.into_iter().map(|screen| screen.export);
                    std::iter::once(output.export).chain(screens)
                })
                .flat_map(|export| export.written)
                .collect();
            paths.sort();

            paths
        };
        let relative = |path: &str| folder.path().join(path);

        assert_eq!(
            changed(&project),
            [
                relative("resources/fonts/heart_rate.fnt"),
                relative("resources/fonts/heart_rate.png"),
                relative("resources-round-260x260/fonts/heart_rate.fnt"),
                relative("resources-round-260x260/fonts/heart_rate.png"),
            ]
        );
        assert!(!folder.path().join("resources").exists());

        export_all(&font, &project, &outputs, ExportMode::Write).unwrap();
        let fonts_xml = relative("resources/fonts").join(fonts_xml::FILE_NAME);
        fs::write(&fonts_xml, "<resources><fonts></fonts></resources>").unwrap();

        assert_eq!(changed(&project), [fonts_xml]);

        export_all(&font, &project, &outputs, ExportMode::Write).unwrap();
        assert_eq!(changed(&project), Vec::<PathBuf>::new());

        project.font_mut().size += 2;
        assert_eq!(changed(&project).len(), 4);
    }

    #[test]
    fn exports_every_size_into_its_own_folder() {
        let folder = tempfile::tempdir().unwrap();
        let declared = folder.path().join("resources-round-260x260/fonts");
        fs::create_dir_all(&declared).unwrap();
        fs::write(
            declared.join(fonts_xml::FILE_NAME),
            r#"<resources><fonts><font id="HeartRate" filename="heart_rate.fnt" filter="0"/></fonts></resources>"#,
        )
        .unwrap();
        let mut project = example_project();
        project.export_screens = vec![screen(260, 260, "round"), screen(390, 390, "round")];
        let font = BitmapFontBuilder::new(&project).build().unwrap();
        let outputs = [output(
            &folder.path().join("resources/fonts/heart_rate"),
            "",
        )];

        let exports = export_all(&font, &project, &outputs, ExportMode::Write).unwrap();
        let screens = &exports[0].screens;

        assert_eq!(screens.len(), 2);
        assert!(declared.join("heart_rate.fnt").is_file());
        assert!(
            folder
                .path()
                .join("resources-round-390x390/fonts/heart_rate.fnt")
                .is_file()
        );
        assert!(matches!(
            screens[0].export.fonts_xml,
            Some((Change::Updated, _))
        ));
        assert!(screens[1].export.fonts_xml.is_none());
        assert!(
            !folder
                .path()
                .join("resources-round-390x390/fonts")
                .join(fonts_xml::FILE_NAME)
                .exists()
        );
    }

    #[test]
    fn puts_the_design_size_in_its_own_folder_under_each_name() {
        let folder = tempfile::tempdir().unwrap();
        let mut project = example_project();
        project.font_mut().reference_screen = Some(screen(240, 240, "round"));
        project.export_screens = vec![screen(240, 240, "round"), screen(454, 454, "round")];
        project.design_size_in_screen_folder = true;
        let font = BitmapFontBuilder::new(&project).build().unwrap();
        let base = folder.path().join("resources/fonts");
        let outputs = [
            output(&base.join("date"), "Date"),
            output(&base.join("date_large"), ""),
        ];

        let exports = export_all(&font, &project, &outputs, ExportMode::Write).unwrap();

        assert_eq!(exports.len(), 2);
        assert_eq!(
            exports[0].screens.len(),
            1,
            "the design screen is written once"
        );
        assert!(!base.exists());

        for name in ["date", "date_large"] {
            for size in ["240x240", "454x454"] {
                let path = folder
                    .path()
                    .join(format!("resources-round-{size}/fonts/{name}.fnt"));
                assert!(path.is_file(), "{}", path.display());
            }
        }
    }

    #[test]
    fn other_sizes_need_a_reference_screen() {
        let mut project = example_project();
        let font = BitmapFontBuilder::new(&project).build().unwrap();
        project.font_mut().reference_screen = None;
        project.export_screens = vec![screen(260, 260, "round")];

        assert!(matches!(
            export_all(
                &font,
                &project,
                &[output(Path::new("heart_rate"), "")],
                ExportMode::Write
            ),
            Err(ExportError::NoReferenceScreen)
        ));
    }
}
