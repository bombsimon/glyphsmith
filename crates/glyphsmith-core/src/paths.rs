//! Paths as a project file writes them: relative to its folder where they can be.

use std::path::{Component, Path, PathBuf};

/// `path` with `.` dropped and each `..` taking away the folder before it, without touching
/// the disk, where the path may not exist yet.
pub fn normalize(path: &Path) -> PathBuf {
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

/// The file name without its extension, so `seaside.toml` becomes `seaside`.
pub fn project_stem(path: &Path) -> Option<String> {
    Some(path.file_stem()?.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_out_of_the_folder_to_reach_a_path_beside_it() {
        assert_eq!(
            relative_path(Path::new("resources/fonts/date"), Path::new("fonts")),
            Some(PathBuf::from("../resources/fonts/date"))
        );
        assert_eq!(relative_path(Path::new("/a/b"), Path::new("c")), None);
        assert_eq!(normalize(Path::new("a/./b/../c")), PathBuf::from("a/c"));
    }
}
