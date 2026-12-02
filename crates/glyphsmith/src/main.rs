mod app;
mod atlas;
mod document;
mod font_panel;
mod font_picker;
mod glyph_panel;
mod preview;
mod text_input;

use std::path::PathBuf;

use app::StudioApp;

fn main() -> eframe::Result {
    let project_path = std::env::args_os().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1400.0, 900.0])
            .with_min_inner_size([900.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Glyphsmith",
        options,
        Box::new(|creation_context| {
            let device_source = creation_context
                .storage
                .and_then(|storage| eframe::get_value(storage, app::DEVICE_SOURCE_KEY))
                .unwrap_or_default();

            Ok(Box::new(StudioApp::new(project_path, device_source)))
        }),
    )
}
