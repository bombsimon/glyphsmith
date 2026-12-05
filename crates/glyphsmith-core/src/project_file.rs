//! Reading and writing a project as either `.sbf` or its readable `.toml` form.

use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};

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

fn resolve_paths(project: &mut Project, folder: &Path) {
    if let Some(background) = project.preview_background.as_mut()
        && !background.image_path.is_empty()
    {
        background.image_path = folder
            .join(&background.image_path)
            .to_string_lossy()
            .into_owned();
    }
}

/// The project with paths inside `folder` made relative, copied only when one is.
fn relative_paths<'a>(project: &'a Project, folder: &Path) -> Cow<'a, Project> {
    let relative = project
        .preview_background
        .as_ref()
        .filter(|_| !folder.as_os_str().is_empty())
        .and_then(|background| Path::new(&background.image_path).strip_prefix(folder).ok())
        .map(|path| path.to_string_lossy().into_owned());

    let Some(relative) = relative else {
        return Cow::Borrowed(project);
    };

    let mut copy = project.clone();
    copy.preview_background.get_or_insert_default().image_path = relative;

    Cow::Owned(copy)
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
    use crate::sbf::PreviewBackground;
    use crate::test_support::sample_project;

    #[test]
    fn keeps_background_images_beside_the_project_relative_to_it() {
        let folder = tempfile::tempdir().unwrap();
        let image = folder.path().join("art/face.png");
        let mut project = sample_project();
        project.preview_background = Some(PreviewBackground {
            image_path: image.to_string_lossy().into_owned(),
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
                Path::new(&stored.preview_background.unwrap().image_path),
                Path::new("art/face.png")
            );
            assert_eq!(format.read(&path).unwrap(), project);
        }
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
