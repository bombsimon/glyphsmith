mod app;
mod atlas;
mod command_line_tool;
mod device_art;
mod document;
mod font_panel;
mod font_picker;
mod glyph_panel;
mod menu;
mod preview;
mod text_input;
mod theme;

use std::path::PathBuf;

use app::StudioApp;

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

            let canvas = creation_context
                .storage
                .and_then(|storage| eframe::get_value(storage, app::CANVAS_KEY))
                .unwrap_or_default();

            let appearance = creation_context
                .storage
                .and_then(|storage| eframe::get_value(storage, app::APPEARANCE_KEY))
                .unwrap_or_default();

            Ok(Box::new(StudioApp::new(
                &creation_context.egui_ctx,
                project_path,
                device_source,
                canvas,
                appearance,
            )))
        }),
    )
}
