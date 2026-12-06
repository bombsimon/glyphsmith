//! The example projects make fonts without warnings, for every screen they list.

use std::fs;
use std::path::PathBuf;

use glyphsmith_core::bmfont::BitmapFontBuilder;
use glyphsmith_core::device::DeviceCatalog;
use glyphsmith_core::font_set::FontSet;
use glyphsmith_core::sbf;
use glyphsmith_core::screen_scale::scale_for_screen;

/// The projects next to the example fonts. Seaside needs fonts installed, so it's left out.
fn example_sets() -> Vec<(PathBuf, FontSet)> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut paths: Vec<PathBuf> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "toml")
        })
        .collect();
    paths.sort();

    paths
        .into_iter()
        .map(|path| {
            let set = FontSet::read(&path, &DeviceCatalog::default()).unwrap();

            (path, set)
        })
        .collect()
}

#[test]
fn examples_build_without_warnings_on_every_screen() {
    let sets = example_sets();
    assert!(!sets.is_empty());

    for (path, set) in sets {
        assert!(
            set.problems.is_empty(),
            "{}: {:?}",
            path.display(),
            set.problems
        );

        for font in &set.fonts {
            let project = &font.project;

            for screen in &project.export_screens {
                let built = BitmapFontBuilder::new(&scale_for_screen(project, screen))
                    .build()
                    .unwrap();

                assert!(
                    built.warnings.is_empty(),
                    "{}: {:?}",
                    font.name,
                    built.warnings
                );
                assert_eq!(
                    built.glyphs.len(),
                    project.text.chars().count(),
                    "{}",
                    font.name
                );
            }
        }
    }
}

#[test]
fn examples_survive_conversion_to_sbf() {
    for (_, set) in example_sets() {
        for font in &set.fonts {
            assert_eq!(
                sbf::decode(&sbf::encode(&font.project)).unwrap(),
                font.project
            );
        }
    }
}
