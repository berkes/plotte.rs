use eframe::egui;
use grbl::gcode::Severity;

use crate::app::PlotterApp;

pub(crate) fn ui(app: &mut PlotterApp, ui: &mut egui::Ui) {
    egui::Grid::new("gcode_loading")
        .num_columns(2)
        .show(ui, |ui| {
            ui.label("G-code");
            if ui
                .add_enabled(
                    !app.processing(),
                    egui::Button::new(format!(
                        "{}  Open G-code...",
                        egui_phosphor::regular::FOLDER_OPEN
                    )),
                )
                .clicked()
            {
                if let Some(paths) = app
                    .file_dialog()
                    .add_filter("G-code", &["gcode", "nc"])
                    .pick_files()
                {
                    if let Some(first) = paths.first() {
                        app.remember_dir(first);
                    }
                    match app.load_gcode_files(paths) {
                        Ok(()) => app.log("Loading G-code files"),
                        Err(error) => app.log(format!("Could not load G-code: {error}")),
                    }
                }
            }
            ui.end_row();
        });

    let has_gcode_entries = !app.gcode_queue.entries().is_empty();
    let loading = app.gcode_loading();
    let mut clear_gcode = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("G-code queue").heading());
        if ui
            .add_enabled(
                has_gcode_entries || loading,
                egui::Button::new("Clear queue"),
            )
            .clicked()
        {
            clear_gcode = true;
        }
    });
    if loading {
        ui.label("Loading G-code...");
    } else if !has_gcode_entries {
        ui.label("No G-code entries");
    }
    let active_gcode = app.gcode_queue.active_index();
    let mut select_gcode = None;
    let mut reload_gcode = None;
    let mut delete_gcode = None;
    egui::Grid::new("gcode_queue_entries")
        .num_columns(3)
        .show(ui, |ui| {
            for (index, entry) in app.gcode_queue.entries().iter().enumerate() {
                let state = if entry.reloading {
                    "Reloading".to_string()
                } else {
                    format!("{:?}", entry.state)
                };
                if ui
                    .selectable_label(
                        active_gcode == Some(index),
                        format!("{state} {}", entry.name),
                    )
                    .clicked()
                {
                    select_gcode = Some(index);
                }
                if ui
                    .add_enabled(!entry.reloading, egui::Button::new("Reload"))
                    .clicked()
                {
                    reload_gcode = Some(index);
                }
                if ui.button("Delete").clicked() {
                    delete_gcode = Some(index);
                }
                ui.end_row();
                for diagnostic in &entry.program.diagnostics {
                    let severity = match diagnostic.severity {
                        Severity::Error => "Error",
                        Severity::Warning => "Warning",
                    };
                    let location = if diagnostic.line == 0 {
                        "file".to_string()
                    } else {
                        format!("line {}", diagnostic.line)
                    };
                    ui.label(format!("{severity} {location}: {}", diagnostic.message));
                    ui.label("");
                    ui.label("");
                    ui.end_row();
                }
            }
        });
    if let Some(index) = select_gcode {
        if let Err(error) = app.gcode_queue.select(index) {
            app.log(format!("Could not select G-code entry: {error}"));
        }
    }
    if let Some(index) = reload_gcode {
        if let Err(error) = app.reload_gcode(index) {
            app.log(format!("Could not reload G-code entry: {error}"));
        }
    }
    if let Some(index) = delete_gcode {
        if let Err(error) = app.delete_gcode_entry(index) {
            app.log(format!("Could not delete G-code entry: {error}"));
        }
    }
    if clear_gcode {
        app.clear_gcode_queue();
    }
}
