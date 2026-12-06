//! Reading and writing a project as either `.sbf` or its readable `.toml` form.

use std::borrow::Cow;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::sbf::{self, Project, SbfError, readable};

/// The extensions a project file can end in, stripped in this order to name its exports.
const PROJECT_EXTENSIONS: [&str; 2] = [".toml", ".sbf"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectFormat {
    Binary,
    Readable,
}

impl ProjectFormat {
    /// The format a path's extension names, if it names one.
    pub fn from_path(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()? {
            "sbf" => Some(Self::Binary),
            "toml" => Some(Self::Readable),
            _ => None,
        }
    }

    /// Reads the project, with the paths in it made absolute.
    pub fn read(self, path: &Path) -> Result<Project, SbfError> {
        let mut project = match self {
            Self::Binary => sbf::decode(&fs::read(path)?)?,
            Self::Readable => readable::read(path)?,
        };
        resolve_paths(&mut project, folder_of(path));

        Ok(project)
    }

    /// Writes the project, returning every file written.
    ///
    /// Paths to files in the project's folder are written relative to it, so they move together.
    pub fn write(self, project: &Project, path: &Path) -> Result<Vec<PathBuf>, SbfError> {
        let project = relative_paths(project, folder_of(path));

        match self {
            Self::Binary => {
                fs::write(path, sbf::encode(&project))?;

                Ok(vec![path.to_path_buf()])
            }
            Self::Readable => readable::write(&project, path),
        }
    }
}

fn folder_of(path: &Path) -> &Path {
    path.parent().unwrap_or(Path::new(""))
}

/// Every file path a project holds: its font files and background image.
fn paths_mut(project: &mut Project) -> impl Iterator<Item = &mut String> {
    let font_paths = project
        .style
        .as_mut()
        .and_then(|style| style.font.as_mut())
        .into_iter()
        .flat_map(|font| &mut font.fonts)
        .filter_map(|resource| resource.source.as_mut())
        .map(|source| &mut source.path);
    let background = project
        .preview_background
        .as_mut()
        .map(|background| &mut background.image_path);

    font_paths.chain(background).filter(|path| !path.is_empty())
}

fn resolve_paths(project: &mut Project, folder: &Path) {
    for path in paths_mut(project) {
        *path = folder.join(&*path).to_string_lossy().into_owned();
    }

    for output in &mut project.export_outputs {
        output.path = normalize(&folder.join(&output.path))
            .to_string_lossy()
            .into_owned();
    }
}

/// The project with paths inside `folder` made relative, copied only when one is.
fn relative_paths<'a>(project: &'a Project, folder: &Path) -> Cow<'a, Project> {
    let relative_to_folder = |path: &str| {
        Path::new(path)
            .strip_prefix(folder)
            .ok()
            .map(|relative| relative.to_string_lossy().into_owned())
    };

    if folder.as_os_str().is_empty() {
        return Cow::Borrowed(project);
    }

    let mut copy = project.clone();
    let mut changed = false;

    for path in paths_mut(&mut copy) {
        if let Some(relative) = relative_to_folder(path) {
            *path = relative;
            changed = true;
        }
    }

    // Outputs usually sit beside the project's folder rather than in it, like `../resources`.
    for output in &mut copy.export_outputs {
        if let Some(relative) = relative_path(Path::new(&output.path), folder) {
            output.path = relative.to_string_lossy().into_owned();
            changed = true;
        }
    }

    if changed {
        Cow::Owned(copy)
    } else {
        Cow::Borrowed(project)
    }
}

/// `path` with `.` dropped and each `..` taking away the folder before it, without touching
/// the disk, where the path may not exist yet.
fn normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();

    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir
                if matches!(
                    normalized.components().next_back(),
                    Some(Component::Normal(_))
                ) =>
            {
                normalized.pop();
            }
            other => normalized.push(other),
        }
    }

    normalized
}

/// `path` as seen from `folder`, stepping out with `..` where needed, when both are absolute
/// or both relative to the same place.
pub fn relative_path(path: &Path, folder: &Path) -> Option<PathBuf> {
    if path.is_absolute() != folder.is_absolute() {
        return None;
    }

    let path = normalize(path);
    let folder = normalize(folder);
    let shared = path
        .components()
        .zip(folder.components())
        .take_while(|(left, right)| left == right)
        .count();

    // Different roots, or a folder that already steps out, can't be reached by stepping up.
    if (path.is_absolute() && shared == 0)
        || folder
            .components()
            .skip(shared)
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }

    let steps_up = folder.components().count() - shared;

    Some(
        std::iter::repeat_n(Component::ParentDir, steps_up)
            .chain(path.components().skip(shared))
            .collect(),
    )
}

/// The file name without any of `extensions`, so `comic.sbf.toml` becomes `comic`.
pub fn stem_without(path: &Path, extensions: &[&str]) -> Option<String> {
    let file_name = path.file_name()?.to_string_lossy();

    Some(
        extensions
            .iter()
            .fold(file_name.as_ref(), |name, extension| {
                name.strip_suffix(extension).unwrap_or(name)
            })
            .to_owned(),
    )
}

/// The name a project's fonts and exports are given.
pub fn project_stem(path: &Path) -> Option<String> {
    stem_without(path, &PROJECT_EXTENSIONS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sbf::{ExportOutput, FontResource, PreviewBackground};
    use crate::test_support::{sample_font, sample_project};

    #[test]
    fn keeps_files_beside_the_project_relative_to_it() {
        let folder = tempfile::tempdir().unwrap();
        let font = folder.path().join("fonts/Comic.ttf");
        fs::create_dir(folder.path().join("fonts")).unwrap();
        fs::write(&font, sample_font()).unwrap();
        let mut project = sample_project();
        project.font_mut().fonts = vec![FontResource::from_file(sample_font().to_vec(), &font)];
        project.preview_background = Some(PreviewBackground {
            image_path: folder
                .path()
                .join("art/face.png")
                .to_string_lossy()
                .into_owned(),
            ..Default::default()
        });

        for name in ["comic.sbf", "comic.sbf.toml"] {
            let path = folder.path().join(name);
            let format = ProjectFormat::from_path(&path).unwrap();
            format.write(&project, &path).unwrap();
            let stored = match format {
                ProjectFormat::Binary => sbf::decode(&fs::read(&path).unwrap()).unwrap(),
                ProjectFormat::Readable => readable::read(&path).unwrap(),
            };

            assert_eq!(
                Path::new(&stored.preview_background.as_ref().unwrap().image_path),
                Path::new("art/face.png")
            );
            assert_eq!(
                Path::new(
                    &stored.font().unwrap().fonts[0]
                        .source
                        .as_ref()
                        .unwrap()
                        .path
                ),
                Path::new("fonts/Comic.ttf")
            );
            assert_eq!(format.read(&path).unwrap(), project);
        }
    }

    #[test]
    fn keeps_outputs_beside_the_project_relative_to_it() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("fonts")).unwrap();
        let path = folder.path().join("fonts/date.sbf.toml");
        let mut project = sample_project();
        project.export_outputs = vec![ExportOutput {
            path: folder
                .path()
                .join("resources/fonts/date")
                .to_string_lossy()
                .into_owned(),
            font_id: "Date".to_owned(),
        }];

        ProjectFormat::Readable.write(&project, &path).unwrap();

        let stored = readable::read(&path).unwrap();

        assert_eq!(
            Path::new(&stored.export_outputs[0].path),
            Path::new("../resources/fonts/date")
        );
        let read_back = ProjectFormat::Readable.read(&path).unwrap();

        // Compared as paths since Windows reads back `\` where the original mixed in `/`.
        assert_eq!(
            Path::new(&read_back.export_outputs[0].path),
            Path::new(&project.export_outputs[0].path)
        );
        assert_eq!(read_back.export_outputs[0].font_id, "Date");
        assert_eq!(
            relative_path(Path::new("resources/fonts/date"), Path::new("fonts")),
            Some(PathBuf::from("../resources/fonts/date"))
        );
    }

    #[test]
    fn strips_project_extensions_from_the_name() {
        assert_eq!(
            project_stem(Path::new("fonts/comic.sbf.toml")).as_deref(),
            Some("comic")
        );
        assert_eq!(
            project_stem(Path::new("comic.toml")).as_deref(),
            Some("comic")
        );
    }
}
