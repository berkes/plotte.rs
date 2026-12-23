//! "Run" step: plot/pause/stop controls, progress, queue view, and G-code
//! export. The plot queue (issue #4) runs across all open documents'
//! enabled layers, with per-entry status and skip.

use eframe::egui;
use grbl::Command;

use crate::app::{EntryState, PlotterApp};
use crate::panels::color_label;

pub(crate) fn ui(app: &mut PlotterApp, ui: &mut egui::Ui) {
    egui::Grid::new("run").num_columns(2).show(ui, |ui| {
        ui.label("Job");
        ui.horizontal(|ui| {
            let can_plot = app.has_artwork() && app.connected && !app.queue_active;
            if ui
                .add_enabled(can_plot, egui::Button::new("Plot"))
                .clicked()
            {
                app.start_queue();
            }
            if app.queue_active {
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
            let can_save = app.has_artwork() && !app.queue_active;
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

    // Queue view: when a run is active, show the queue entries with
    // per-entry status and skip buttons. Otherwise show a preview of
    // what would be plotted (all enabled layers across documents).
    ui.label(egui::RichText::new("Queue").heading());

    let entries: Vec<(usize, usize, String, String, usize, EntryState)> = if app.queue_active {
        app.queue
            .iter()
            .enumerate()
            .filter_map(|(qi, e)| {
                let doc = app.documents.get(e.doc)?;
                let art = doc.artwork.as_ref()?;
                let layer = art.layers.get(e.layer)?;
                Some((
                    qi,
                    e.doc,
                    doc.name(),
                    layer.color.clone(),
                    layer.polylines.len(),
                    e.state,
                ))
            })
            .collect()
    } else {
        // Preview: what build_queue would produce.
        app.build_queue()
            .iter()
            .enumerate()
            .filter_map(|(qi, e)| {
                let doc = app.documents.get(e.doc)?;
                let art = doc.artwork.as_ref()?;
                let layer = art.layers.get(e.layer)?;
                Some((
                    qi,
                    e.doc,
                    doc.name(),
                    layer.color.clone(),
                    layer.polylines.len(),
                    e.state,
                ))
            })
            .collect()
    };

    if entries.is_empty() {
        ui.label("No layers yet - open an SVG first.");
        return;
    }

    // Overall queue progress.
    if app.queue_active {
        let total = app.queue.len();
        let done = app
            .queue
            .iter()
            .filter(|e| e.state == EntryState::Done || e.state == EntryState::Skipped)
            .count();
        ui.label(format!("Queue progress: {done}/{total} entries"));
    }

    let mut skip = None;
    egui::ScrollArea::vertical().show(ui, |ui| {
        egui::Grid::new("queue_list").num_columns(5).show(ui, |ui| {
            for (qi, _doc_i, name, color, n_paths, state) in &entries {
                let (icon, icon_color) = match state {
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
                let text = if *state == EntryState::Skipped {
                    egui::RichText::new(name).color(dim)
                } else {
                    egui::RichText::new(name)
                };
                ui.label(text);
                color_label(ui, color);
                ui.label(format!("{n_paths} paths"));
                // Skip button: only for Pending entries during an active run.
                if app.queue_active && *state == EntryState::Pending {
                    if ui
                        .add(
                            egui::Label::new(egui_phosphor::regular::SKIP_FORWARD)
                                .sense(egui::Sense::click()),
                        )
                        .on_hover_text("Skip this entry")
                        .clicked()
                    {
                        skip = Some(*qi);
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
