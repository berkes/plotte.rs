use std::path::{Path, PathBuf};

use config::JobSettings;
use eframe::egui::{self, Color32, Shape};
use gui::app::PlotterApp;

struct TestFile(PathBuf);

impl TestFile {
    fn new(contents: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "plotte-rs-gcode-preview-{}.gcode",
            std::process::id()
        ));
        std::fs::write(&path, contents).expect("write G-code fixture");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn render(app: &mut PlotterApp) -> egui::FullOutput {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 700.0),
        )),
        ..egui::RawInput::default()
    };
    ctx.run(input, |ctx| {
        gui::theme::install_theme(ctx);
        gui::theme::install_icons(ctx);
        gui::shell::ui(app, ctx);
    })
}

#[test]
fn gcode_preview_draws_raw_machine_coordinates_and_bed_warnings() {
    let file = TestFile::new("G21\nG90\nG1 Z5\nG0 X10 Y-10\nG1 Z0\nG1 X20 Y-10\nG0 X30 Y10\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("load G-code fixture");

    let output = render(&mut app);
    let segments = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            Shape::LineSegment { points, stroke } => Some((points, stroke)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let warnings = segments
        .iter()
        .filter(|(_, stroke)| stroke.color == Color32::RED)
        .collect::<Vec<_>>();

    assert_eq!(warnings.len(), 1, "expected one red bed-warning segment");
    let warning = warnings[0].0;
    assert!(warning[0].x < warning[1].x);
    assert!(warning[0].y > warning[1].y);
    assert!(segments.iter().any(|(points, stroke)| {
        stroke.color != Color32::RED
            && (points[0].y - points[1].y).abs() < 0.01
            && points[0].x < points[1].x
            && (points[1].x - warning[0].x).abs() < 0.01
            && (points[1].y - warning[0].y).abs() < 0.01
    }));
}
