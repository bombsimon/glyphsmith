//! The example projects in the repository build cleanly, for their own and other screens.

use std::fs;
use std::path::PathBuf;

use glyphsmith_core::bmfont::BitmapFontBuilder;
use glyphsmith_core::sbf::{self, ReferenceScreen, readable};
use glyphsmith_core::screen_scale::scale_for_screen;

const OTHER_SCREENS: [u32; 3] = [260, 416, 454];

fn example_projects() -> Vec<PathBuf> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut projects: Vec<PathBuf> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().ends_with(".sbf.toml"))
        .collect();
    projects.sort();

    projects
}

#[test]
fn examples_build_without_warnings_on_every_screen() {
    let projects = example_projects();
    assert!(!projects.is_empty());

    for path in projects {
        let project = readable::read(&path).unwrap();

        for screen in OTHER_SCREENS {
            let screen = ReferenceScreen::of_size(screen, screen);
            let font = BitmapFontBuilder::new(&scale_for_screen(&project, &screen))
                .build()
                .unwrap();

            assert!(
                font.warnings.is_empty(),
                "{}: {:?}",
                path.display(),
                font.warnings
            );
            assert_eq!(
                font.glyphs.len(),
                project.text.chars().count(),
                "{}",
                path.display()
            );
        }
    }
}

#[test]
fn examples_survive_conversion_to_sbf() {
    for path in example_projects() {
        let project = readable::read(&path).unwrap();

        assert_eq!(
            sbf::decode(&sbf::encode(&project)).unwrap(),
            project,
            "{}",
            path.display()
        );
    }
}
