use eframe::egui;

use crate::app::PlotterApp;

pub(crate) fn ui(app: &mut PlotterApp, ui: &mut egui::Ui) {
    let locked = app.generation_locked();
    if ui
        .add_enabled(!locked, egui::Button::new("Process all..."))
        .clicked()
    {
        app.process_gcode_to = app.file_dialog().pick_folder();
    }
    if let Some(directory) = app.process_gcode_to.take() {
        app.remember_folder(&directory);
        if let Err(error) = app.process_all_to(directory) {
            app.log(format!("Could not process layers: {error}"));
        }
    }

    if app.processing() {
        ui.label("Processing standalone G-code...");
    } else if app.gcode_queue.generation_locked() {
        ui.label("Clear the G-code queue to process more layers.");
    }

    let rows = app.process_layers();
    if rows.is_empty() {
        ui.label("No enabled layers to process.");
        return;
    }
    for row in rows {
        let (doc_name, color, process) = {
            let doc = &app.documents[row.doc];
            let layer = &doc
                .artwork
                .as_ref()
                .expect("process row has artwork")
                .layers[row.layer];
            (
                doc.name(),
                layer.color.clone(),
                doc.process.get(row.layer).cloned().unwrap_or_default(),
            )
        };
        ui.horizontal(|ui| {
            ui.label(format!("{doc_name} — {color}"));
            ui.label(process.state.title());
        });
        if let Some(message) = process.message {
            ui.label(message);
        }
    }
}
