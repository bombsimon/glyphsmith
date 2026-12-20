//! The projects last opened or saved, remembered between launches to open again.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How many projects are remembered, as many as macOS apps list.
pub const MAX_RECENT: usize = 10;

/// Recent projects, the latest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentProjects(Vec<PathBuf>);

impl RecentProjects {
    /// Puts a project first, wherever it was in the list.
    pub fn add(&mut self, path: &Path) {
        // The next launch may start in another folder.
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        self.remove(&path);
        self.0.insert(0, path);
        self.0.truncate(MAX_RECENT);
    }

    pub fn remove(&mut self, path: &Path) {
        self.0.retain(|recent| recent != path);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn get(&self, index: usize) -> Option<&Path> {
        self.0.get(index).map(PathBuf::as_path)
    }

    /// What the menu calls each project: its file name, with its folder when several share it.
    pub fn labels(&self) -> Vec<String> {
        self.0
            .iter()
            .map(|path| {
                let Some(name) = path.file_name() else {
                    return path.display().to_string();
                };
                let is_shared = self
                    .0
                    .iter()
                    .filter(|other| other.file_name() == Some(name))
                    .count()
                    > 1;

                match path.parent().filter(|_| is_shared) {
                    Some(folder) => format!("{} — {}", name.display(), folder.display()),
                    None => name.display().to_string(),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_each_project_once_with_the_latest_first() {
        let folder = std::env::temp_dir();
        let project = |number: usize| folder.join(format!("{number}.toml"));
        let mut recent = RecentProjects::default();

        for number in 0..MAX_RECENT + 2 {
            recent.add(&project(number));
        }

        recent.add(&project(5));

        assert_eq!(recent.labels().len(), MAX_RECENT);
        assert_eq!(recent.get(0), Some(project(5).as_path()));
        assert_eq!(recent.get(1), Some(project(11).as_path()));
        assert_eq!(recent.get(MAX_RECENT), None);

        recent.remove(&project(5));
        assert_eq!(recent.get(0), Some(project(11).as_path()));
    }

    #[test]
    fn names_the_folder_only_of_projects_sharing_a_file_name() {
        let folder = std::env::temp_dir();
        let mut recent = RecentProjects::default();
        recent.add(&folder.join("one").join("face.toml"));
        recent.add(&folder.join("two").join("face.toml"));
        recent.add(&folder.join("two").join("seaside.toml"));

        let labels = recent.labels();

        assert_eq!(labels[0], "seaside.toml");
        assert_eq!(
            labels[1],
            format!("face.toml — {}", folder.join("two").display())
        );
        assert_ne!(labels[1], labels[2]);
    }

    #[test]
    fn remembers_projects_by_their_absolute_path() {
        let mut recent = RecentProjects::default();
        recent.add(Path::new("face.toml"));

        assert!(recent.get(0).unwrap().is_absolute());
    }
}
