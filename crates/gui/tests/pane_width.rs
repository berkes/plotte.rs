use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use config::JobSettings;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gui::app::PlotterApp;

static NEXT_DIR_ID: AtomicUsize = AtomicUsize::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("plotte-rs-pane-width-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create test directory");
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wait_for_artwork(app: &mut PlotterApp) {
    for _ in 0..100 {
        app.poll_loader();
        if app.has_artwork() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("SVG artwork did not load");
}

fn harness(app: PlotterApp) -> Harness<'static, PlotterApp> {
    Harness::new_state(
        |ctx, app: &mut PlotterApp| {
            gui::theme::install_theme(ctx);
            gui::theme::install_icons(ctx);
            gui::shell::ui(app, ctx);
        },
        app,
    )
}

fn overflowing_nodes(harness: &Harness<'_, PlotterApp>) -> Vec<String> {
    harness
        .query_all_by(|_| true)
        .filter_map(|node| {
            let bounds = node.raw_bounds()?;
            // Step panel spans x=180 to x=540. Catch nodes that:
            // 1. Start inside the panel but extend beyond it, OR
            // 2. Are step-panel-specific buttons found beyond x=540 (pushed
            //    out by horizontal overflow). We match on button labels that
            //    only appear in step panels, not in the central preview.
            let starts_inside_and_overflows =
                bounds.x0 >= 180.0 && bounds.x0 < 540.0 && bounds.x1 > 540.5;
            let is_step_panel_button_overflow = {
                let label = node.label().unwrap_or_default();
                bounds.x0 >= 540.0
                    && bounds.x0 < 700.0
                    && node.role() == eframe::egui::accesskit::Role::Button
                    && (label.contains("Reload")
                        || label.contains("Delete")
                        || label.contains("Clear queue"))
            };
            (starts_inside_and_overflows || is_step_panel_button_overflow).then(|| {
                format!(
                    "{:?} label={:?} value={:?} bounds={bounds:?}",
                    node.role(),
                    node.label(),
                    node.value()
                )
            })
        })
        .collect()
}

#[test]
fn long_document_names_stay_inside_the_step_panel() {
    let dir = TestDir::new();
    let svg = dir
        .path()
        .join(format!("{}.svg", "long-drawing-name-".repeat(8)));
    std::fs::write(&svg, include_str!("fixtures/line.svg")).expect("write SVG fixture");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.open_svg(svg);
    wait_for_artwork(&mut app);
    let mut harness = harness(app);
    harness.run_steps(2);

    assert!(
        overflowing_nodes(&harness).is_empty(),
        "pane overflow: {:#?}",
        overflowing_nodes(&harness)
    );
    assert!(
        harness
            .query_all_by(|_| true)
            .any(|node| node.value().is_some_and(|value| value.contains('…'))),
        "long document name should be elided"
    );
}

#[test]
fn active_run_buttons_stay_inside_the_step_panel() {
    let svg = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("line.svg");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.open_svg(svg);
    wait_for_artwork(&mut app);
    app.start_queue();
    let mut harness = harness(app);
    harness
        .query_all_by_label_contains("Run")
        .find(|node| node.raw_bounds().is_some_and(|bounds| bounds.x0 < 180.0))
        .expect("Run sidebar button")
        .click();
    harness.run_steps(2);

    assert!(
        overflowing_nodes(&harness).is_empty(),
        "pane overflow: {:#?}",
        overflowing_nodes(&harness)
    );
}

#[test]
fn long_gcode_queue_entry_names_stay_inside_the_step_panel() {
    let dir = TestDir::new();
    let gcode = dir.path().join(format!(
        "{}.gcode",
        "very-long-gcode-file-name-for-testing-overflow-".repeat(4)
    ));
    std::fs::write(&gcode, "G21\nG90\nG1 X10 Y-10 F100\n").expect("write G-code fixture");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode_files(vec![gcode]).expect("load G-code file");
    for _ in 0..100 {
        app.poll_gcode_loading();
        if !app.gcode_loading() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!app.gcode_loading());
    let mut harness = harness(app);
    harness
        .query_all_by_label_contains("Queue")
        .find(|node| node.raw_bounds().is_some_and(|bounds| bounds.x0 < 180.0))
        .expect("Queue sidebar button")
        .click();
    harness.run_steps(2);

    assert!(
        overflowing_nodes(&harness).is_empty(),
        "pane overflow: {:#?}",
        overflowing_nodes(&harness)
    );
}
