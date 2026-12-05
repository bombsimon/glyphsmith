//! Reading and writing a project as either `.sbf` or its readable `.toml` form.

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

    pub fn read(self, path: &Path) -> Result<Project, SbfError> {
        match self {
            Self::Binary => sbf::decode(&fs::read(path)?),
            Self::Readable => readable::read(path),
        }
    }

    /// Writes the project, returning every file written.
    pub fn write(self, project: &Project, path: &Path) -> Result<Vec<PathBuf>, SbfError> {
        match self {
            Self::Binary => {
                fs::write(path, sbf::encode(project))?;

                Ok(vec![path.to_path_buf()])
            }
            Self::Readable => readable::write(project, path),
        }
    }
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
