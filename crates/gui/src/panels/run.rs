//! "Run" step: plot/pause/stop controls, progress, queue view, and G-code
//! export. The plot queue (issue #4) runs across all open documents'
//! enabled layers, with per-entry status and skip.

use eframe::egui;
use grbl::gcode::Severity;
use grbl::Command;

use crate::app::{EntryState, PlotterApp};
use crate::panels::color_label;

pub(crate) fn ui(app: &mut PlotterApp, ui: &mut egui::Ui) {
    egui::Grid::new("run").num_columns(2).show(ui, |ui| {
        ui.label("Job");
        ui.horizontal(|ui| {
            let can_plot = app.has_artwork() && app.connected && !app.queue.active;
            if ui
                .add_enabled(can_plot, egui::Button::new("Plot"))
                .clicked()
            {
                app.start_queue();
            }
            if app.queue.active {
                let (pause_label, cmd) = if app.paused {
                    ("Resume", Command::Resume)
                } else {
                    ("Pause", Command::Pause)
                };
                if ui.button(pause_label).clicked() {
                    app.machine.send(cmd);
                }
                if ui.button("Stop").clicked() {
                    app.machine.send(Command::Stop);
                    app.stop_queue();
                }
            }
            let can_save = app.has_artwork() && !app.queue.active;
            if ui
                .add_enabled(can_save, egui::Button::new("Save G-code..."))
                .clicked()
            {
                app.save_gcode_to = app
                    .file_dialog()
                    .set_file_name("plot.gcode")
                    .add_filter("G-code", &["gcode", "nc"])
                    .save_file();
            }
        });
        ui.end_row();
        ui.label("Progress");
        let (done, total) = app.progress;
        ui.add(
            egui::ProgressBar::new(done as f32 / total.max(1) as f32)
                .text(format!("{done}/{total}")),
        );
        ui.end_row();
    });

    // Save-G-code dialog result handling.
    if let Some(path) = app.save_gcode_to.take() {
        app.remember_dir(&path);
        match app.save_gcode(&path) {
            Ok(n) => app.log(format!("Saved {n} lines to {}", path.display())),
            Err(e) => app.log(format!("Save failed: {e:#}")),
        }
    }

    let has_gcode_entries = !app.gcode_queue.entries().is_empty();
    let mut clear_gcode = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("G-code queue").heading());
        if ui
            .add_enabled(has_gcode_entries, egui::Button::new("Clear queue"))
            .clicked()
        {
            clear_gcode = true;
        }
    });
    if !has_gcode_entries {
        ui.label("No G-code entries");
    }
    let mut reload_gcode = None;
    let mut delete_gcode = None;
    for (index, entry) in app.gcode_queue.entries().iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(format!("{:?} {}", entry.state, entry.name));
            if ui.button("Reload").clicked() {
                reload_gcode = Some(index);
            }
            if ui.button("Delete").clicked() {
                delete_gcode = Some(index);
            }
        });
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
        }
    }
    if let Some(index) = reload_gcode {
        if let Err(error) = app.gcode_queue.reload(index) {
            app.log(format!("Could not reload G-code entry: {error}"));
        }
    }
    if let Some(index) = delete_gcode {
        if let Err(error) = app.gcode_queue.delete(index) {
            app.log(format!("Could not delete G-code entry: {error}"));
        }
    }
    if clear_gcode {
        app.gcode_queue.clear();
    }
    ui.add_space(8.0);

    // Queue view: while a run is active, the live queue with per-entry
    // status and skip buttons; otherwise a preview of what Plot would
    // queue (all enabled layers across documents).
    ui.label(egui::RichText::new("Queue").heading());

    let rows = app.queue_rows();
    if rows.is_empty() {
        ui.label("No layers yet - open an SVG first.");
        return;
    }

    if app.queue.active {
        let total = app.queue.entries.len();
        let done = app.queue.settled_count();
        ui.label(format!("Queue progress: {done}/{total} entries"));
    }

    let mut skip = None;
    egui::ScrollArea::vertical().show(ui, |ui| {
        egui::Grid::new("queue_list").num_columns(5).show(ui, |ui| {
            for row in &rows {
                let (icon, icon_color) = match row.state {
                    EntryState::Done => {
                        (egui_phosphor::regular::CHECK_CIRCLE, egui::Color32::GREEN)
                    }
                    EntryState::Plotting => (
                        egui_phosphor::regular::SPINNER_GAP,
                        egui::Color32::from_rgb(51, 154, 240),
                    ),
                    EntryState::PausedForPen => (
                        egui_phosphor::regular::PAUSE_CIRCLE,
                        egui::Color32::from_rgb(240, 173, 78),
                    ),
                    EntryState::Skipped => (
                        egui_phosphor::regular::SKIP_FORWARD,
                        ui.visuals().widgets.inactive.text_color(),
                    ),
                    EntryState::Pending => (
                        egui_phosphor::regular::CIRCLE,
                        ui.visuals().widgets.inactive.text_color(),
                    ),
                };
                let dim = ui.visuals().widgets.inactive.text_color();
                ui.colored_label(icon_color, icon);
                let text = if row.state == EntryState::Skipped {
                    egui::RichText::new(&row.doc_name).color(dim)
                } else {
                    egui::RichText::new(&row.doc_name)
                };
                ui.label(text);
                color_label(ui, &row.color);
                ui.label(format!("{} paths", row.n_paths));
                // Skip button: only for Pending entries during an active run.
                if app.queue.active && row.state == EntryState::Pending {
                    if ui
                        .add(
                            egui::Label::new(egui_phosphor::regular::SKIP_FORWARD)
                                .sense(egui::Sense::click()),
                        )
                        .on_hover_text("Skip this entry")
                        .clicked()
                    {
                        skip = Some(row.index);
                    }
                } else {
                    ui.label("");
                }
                ui.end_row();
            }
        });
    });

    if let Some(qi) = skip {
        app.skip_queue_entry(qi);
    }
}
