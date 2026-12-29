mod app;
mod atlas;
mod color_field;
mod command_line_tool;
mod device_art;
mod document;
mod font_names;
mod font_panel;
mod font_picker;
mod glyph_panel;
mod history;
mod menu;
mod preview;
mod project_panel;
mod recent_projects;
mod screen_menu;
mod screenshot;
mod snap;
mod text_input;
mod theme;

use std::path::PathBuf;

use app::StudioApp;
use eframe::egui;
use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup};
use eframe::wgpu::PowerPreference;
use serde::de::DeserializeOwned;

fn main() -> eframe::Result {
    let project_path = std::env::args_os().nth(1).map(PathBuf::from);
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([1000.0, 640.0])
        .with_icon(
            eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
                .expect("the bundled icon is a valid PNG"),
        );
    // On macOS the toolbar continues the title bar, as in other Mac apps.
    let viewport = if cfg!(target_os = "macos") {
        viewport
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
    } else {
        viewport
    };
    let options = eframe::NativeOptions {
        viewport,
        persistence_path: screenshot::Screenshot::state_file(),
        wgpu_options: low_power_graphics(),
        ..Default::default()
    };

    eframe::run_native(
        "Glyphsmith",
        options,
        Box::new(|creation_context| {
            let storage = creation_context.storage;

            Ok(Box::new(StudioApp::new(
                &creation_context.egui_ctx,
                project_path,
                stored(storage, app::DEVICE_SOURCE_KEY),
                stored(storage, app::CANVAS_KEY),
                stored(storage, app::APPEARANCE_KEY),
                stored(storage, app::RECENT_PROJECTS_KEY),
            )))
        }),
    )
}

/// Graphics on the integrated GPU where there is one, unless `WGPU_POWER_PREF` says otherwise.
///
/// The studio draws too little to need a dedicated GPU, whose overlay takes it for a game.
fn low_power_graphics() -> WgpuConfiguration {
    let mut configuration = WgpuConfiguration::default();

    if let WgpuSetup::CreateNew(setup) = &mut configuration.wgpu_setup {
        setup.power_preference = PowerPreference::from_env().unwrap_or(PowerPreference::LowPower);
    }

    configuration
}

/// A setting remembered from the last launch, or its default the first time.
fn stored<T: DeserializeOwned + Default>(storage: Option<&dyn eframe::Storage>, key: &str) -> T {
    storage
        .and_then(|storage| eframe::get_value(storage, key))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_the_integrated_gpu() {
        let WgpuSetup::CreateNew(setup) = low_power_graphics().wgpu_setup else {
            panic!("the studio makes its own graphics setup");
        };

        let expected = PowerPreference::from_env().unwrap_or(PowerPreference::LowPower);
        assert_eq!(setup.power_preference, expected);
    }
}

#[cfg(test)]
mod test_support {
    use glyphsmith_core::sbf::{self, Project};

    pub const SAMPLE: &[u8] =
        include_bytes!("../../glyphsmith-core/tests/fixtures/comic_relief_110_stroke.sbf");

    pub fn sample_project() -> Project {
        sbf::decode(SAMPLE).unwrap()
    }
}
