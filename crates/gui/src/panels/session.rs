//! "Session & log" step: saving/loading plot settings and exporting the
//! timestamped console log. Full session save/load remains issue #6.

use config::JobSettings;
use eframe::egui;
use jiff::Timestamp;

use crate::app::PlotterApp;
use crate::session;

pub(crate) fn ui(app: &mut PlotterApp, ui: &mut egui::Ui) {
    egui::Grid::new("session").num_columns(2).show(ui, |ui| {
        ui.label("Settings");
        ui.horizontal(|ui| {
            if ui.button("Save settings...").clicked() {
                if let Some(path) = app
                    .file_dialog()
                    .set_file_name("plot-settings.toml")
                    .add_filter("TOML", &["toml"])
                    .save_file()
                {
                    app.remember_dir(&path);
                    match app.settings.save(&path) {
                        Ok(()) => app.log(format!("Settings saved to {}", path.display())),
                        Err(e) => app.log(format!("Save failed: {e:#}")),
                    }
                }
            }
            if ui.button("Load settings...").clicked() {
                if let Some(path) = app.file_dialog().add_filter("TOML", &["toml"]).pick_file() {
                    app.remember_dir(&path);
                    match JobSettings::load(&path) {
                        Ok(s) => {
                            app.settings = s;
                            app.log(format!("Settings loaded from {}", path.display()));
                        }
                        Err(e) => app.log(format!("Load failed: {e:#}")),
                    }
                }
            }
        });
        ui.end_row();
        ui.label("Log");
        if ui.button("Save log...").clicked() {
            if let Some(path) = app
                .file_dialog()
                .set_file_name(session::log_file_name(Timestamp::now()))
                .add_filter("Log", &["log"])
                .save_file()
            {
                app.remember_dir(&path);
                match session::write_log(&path, &app.console) {
                    Ok(n) => app.log(format!("Saved {n} log entries to {}", path.display())),
                    Err(e) => app.log(format!("Log save failed: {e:#}")),
                }
            }
        }
        ui.end_row();
    });
}
