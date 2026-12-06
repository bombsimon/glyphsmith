//! The places a project exports to, and which folder its design size goes into.

use std::path::Path;

use eframe::egui::{self, Align, Layout, TextEdit, Ui};
use glyphsmith_core::export::resource_folder;
use glyphsmith_core::fonts_xml::resource_id;
use glyphsmith_core::project_file::{project_stem, relative_path};
use glyphsmith_core::sbf::{ExportOutput, Project};
use glyphsmith_core::screen_scale::reference_screen;

use crate::theme;

const ROW_HEIGHT: f32 = 24.0;
const FONT_ID_WIDTH: f32 = 110.0;

/// Lists the saved outputs with their font ids, returning whether any changed.
///
/// `project_path` is where the project is saved, which paths are shown relative to.
pub fn outputs(ui: &mut Ui, project: &mut Project, project_path: Option<&Path>) -> bool {
    let project_folder = project_path.and_then(Path::parent);
    let mut changed = false;
    let mut removed = None;

    theme::property_block(ui, "Outputs", |ui| {
        if !project.export_outputs.is_empty() {
            theme::list_frame(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0;

                for (index, output) in project.export_outputs.iter_mut().enumerate() {
                    if output_row(ui, output, project_folder, &mut changed) {
                        removed = Some(index);
                    }
                }
            });
        }

        if ui
            .button("Add…")
            .on_hover_text("Export to another .fnt every time")
            .clicked()
            && let Some(path) = output_dialog(project, project_path).save_file()
        {
            project.export_outputs.push(ExportOutput {
                path: path.with_extension("").to_string_lossy().into_owned(),
                font_id: String::new(),
            });
            changed = true;
        }
    });

    if let Some(index) = removed {
        project.export_outputs.remove(index);
        changed = true;
    }

    theme::caption(
        ui,
        if project.export_outputs.is_empty() {
            "Without outputs, Export asks where to save."
        } else {
            "Export writes to each output. An empty id uses the file name."
        },
    );

    changed
}

/// Whether the design size goes into the output's folder or its screen's own resource folder.
pub fn design_size_folder(ui: &mut Ui, project: &mut Project) -> bool {
    let Some(screen) = reference_screen(project) else {
        return false;
    };
    let folder = resource_folder(screen);
    let mut changed = false;

    theme::property_row(ui, "Design size", |ui| {
        changed = theme::segmented(
            ui,
            &mut project.design_size_in_screen_folder,
            &[(false, "Output folder"), (true, "Screen folder")],
        );
    });
    theme::caption(
        ui,
        if project.design_size_in_screen_folder {
            format!("Written to {folder}, so projects for other screens can share outputs.")
        } else {
            "Written to the output's folder, as the fallback for other screens.".to_owned()
        },
    );

    changed
}

/// One output's path, font id and menu, returning whether it was removed.
fn output_row(
    ui: &mut Ui,
    output: &mut ExportOutput,
    project_folder: Option<&Path>,
    changed: &mut bool,
) -> bool {
    let hint = default_font_id(output);
    let mut removed = false;

    ui.horizontal(|ui| {
        ui.set_min_height(ROW_HEIGHT);
        ui.add_space(4.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            theme::menu_button(ui, "⋯", |ui| {
                removed = ui.button("Remove").clicked();
            })
            .on_hover_text("Output options");
            *changed |= ui
                .add(
                    TextEdit::singleline(&mut output.font_id)
                        .hint_text(hint)
                        .desired_width(FONT_ID_WIDTH),
                )
                .on_hover_text("The id the font is declared under in fonts.xml")
                .changed();
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(shown_path(output, project_folder)).truncate())
                    .on_hover_text(&output.path);
            });
        });
    });

    removed
}

/// A save dialog opening where the last output is, named after the project.
fn output_dialog(project: &Project, project_path: Option<&Path>) -> rfd::FileDialog {
    let stem = project_path
        .and_then(project_stem)
        .unwrap_or_else(|| "font".to_owned());
    let dialog = rfd::FileDialog::new()
        .add_filter("BMFont", &["fnt"])
        .set_file_name(format!("{stem}.fnt"));
    let last_folder = project
        .export_outputs
        .last()
        .and_then(|output| Path::new(&output.path).parent());

    match last_folder {
        Some(folder) => dialog.set_directory(folder),
        None => dialog,
    }
}

fn default_font_id(output: &ExportOutput) -> String {
    Path::new(&output.path)
        .file_name()
        .map(|name| resource_id(&name.to_string_lossy()))
        .unwrap_or_default()
}

fn shown_path(output: &ExportOutput, project_folder: Option<&Path>) -> String {
    let path = Path::new(&output.path);

    project_folder
        .and_then(|folder| relative_path(path, folder))
        .unwrap_or_else(|| path.to_path_buf())
        .display()
        .to_string()
}
