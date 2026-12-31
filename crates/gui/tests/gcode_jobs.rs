use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use config::JobSettings;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gui::app::PlotterApp;
use gui::gcode_jobs::write_new;
use gui::gcode_queue::EntryState;

static NEXT_DIR_ID: AtomicUsize = AtomicUsize::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("plotte-rs-gcode-job-{}-{id}", std::process::id()));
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

#[test]
fn write_new_preserves_existing_files_and_writes_new_snapshots() {
    let dir = TestDir::new();
    let existing = dir.path().join("existing.gcode");
    std::fs::write(&existing, "original\n").expect("write existing file");

    let error = write_new(&existing, &["replacement".into()]).expect_err("collision must fail");

    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(
        std::fs::read_to_string(&existing).expect("read existing file"),
        "original\n"
    );

    let created = dir.path().join("created.gcode");
    write_new(&created, &["G21".into(), "G90".into()]).expect("create new file");
    assert_eq!(
        std::fs::read_to_string(created).expect("read created file"),
        "G21\nG90\n"
    );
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

fn wait_for_processing(app: &mut PlotterApp) {
    for _ in 0..100 {
        app.poll_processing();
        if !app.processing() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("G-code job processing did not finish");
}

fn write_two_layer_svg(dir: &TestDir) -> PathBuf {
    let svg = dir.path().join("My drawing.svg");
    std::fs::write(
        &svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20">
<path d="M 1 1 L 2 2" fill="none" stroke="#ff0000"/>
<path d="M 3 3 L 4 4" fill="none" stroke="#0000ff"/>
</svg>"##,
    )
    .expect("write SVG fixture");
    svg
}

#[test]
fn process_all_writes_reads_back_and_appends_in_deterministic_order() {
    let dir = TestDir::new();
    let svg = write_two_layer_svg(&dir);
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.open_svg(svg.clone());
    wait_for_artwork(&mut app);

    app.process_all_to(dir.path().to_path_buf())
        .expect("start G-code job processing");
    assert!(app.processing());
    wait_for_processing(&mut app);

    let entries = app.gcode_queue().entries();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "001_my-drawing_0000ff.gcode");
    assert_eq!(entries[1].name, "002_my-drawing_ff0000.gcode");
    for entry in entries {
        assert_eq!(entry.state, EntryState::Ready);
        assert!(!entry.program.moves.is_empty());
        assert_eq!(entry.program.pauses.len(), 1);
        assert_eq!(entry.program.metadata.version, Some(1));
        let metadata = &entry.program.metadata.values;
        assert_eq!(
            metadata.get("source-svg").map(String::as_str),
            Some(svg.to_string_lossy().as_ref())
        );
        assert_eq!(
            metadata.get("drawing-width-mm").map(String::as_str),
            Some("20")
        );
        assert_eq!(
            metadata.get("drawing-height-mm").map(String::as_str),
            Some("20")
        );
        assert_eq!(metadata.get("layer-name"), metadata.get("color"));
        assert!(!metadata.contains_key("pen-name"));
        let bounds = entry.program.bounding_box().expect("generated bounds");
        assert_eq!(bounds.width(), 20.0);
        assert_eq!(bounds.height(), 20.0);
        metadata
            .get("generated-utc")
            .expect("generation timestamp")
            .parse::<config::logging::Timestamp>()
            .expect("RFC 3339 generation timestamp");
        let source = std::fs::read_to_string(&entry.path).expect("read generated G-code");
        assert!(source.contains("M0 ; parked at start position"));
        assert!(!source.contains('$'));
    }
    assert!(app.generation_locked());
}

#[test]
fn process_all_preserves_collisions_and_continues_partial_batches() {
    let dir = TestDir::new();
    let svg = write_two_layer_svg(&dir);
    let collision = dir.path().join("001_my-drawing_0000ff.gcode");
    std::fs::write(&collision, "original\n").expect("write collision fixture");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.open_svg(svg);
    wait_for_artwork(&mut app);

    app.process_all_to(dir.path().to_path_buf())
        .expect("start G-code job processing");
    wait_for_processing(&mut app);

    assert_eq!(
        std::fs::read_to_string(&collision).expect("read collision fixture"),
        "original\n"
    );
    let entries = app.gcode_queue().entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "002_my-drawing_ff0000.gcode");
    assert_eq!(entries[0].state, EntryState::Ready);

    let mut harness = Harness::new_state(
        |ctx, app: &mut PlotterApp| {
            gui::theme::install_theme(ctx);
            gui::theme::install_icons(ctx);
            gui::shell::ui(app, ctx);
        },
        app,
    );
    harness.run_steps(2);
    harness
        .query_all_by_label_contains("Process")
        .find(|node| node.raw_bounds().is_some_and(|bounds| bounds.x0 < 180.0))
        .expect("Process sidebar button")
        .click();
    harness.run_steps(2);
    assert!(harness.query_by_label("Error").is_some());
    assert!(harness.query_by_label("Processed").is_some());
}

#[test]
fn process_all_marks_readback_bed_warnings() {
    let dir = TestDir::new();
    let svg = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("line.svg");
    let mut app = PlotterApp::with_settings(JobSettings {
        machine_width_mm: 10.0,
        machine_height_mm: 10.0,
        ..JobSettings::default()
    });
    app.open_svg(svg);
    wait_for_artwork(&mut app);

    app.process_all_to(dir.path().to_path_buf())
        .expect("start G-code job processing");
    wait_for_processing(&mut app);

    let entries = app.gcode_queue().entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].state, EntryState::Warning);
    assert!(!entries[0].bed_warnings.is_empty());

    let mut harness = Harness::new_state(
        |ctx, app: &mut PlotterApp| {
            gui::theme::install_theme(ctx);
            gui::theme::install_icons(ctx);
            gui::shell::ui(app, ctx);
        },
        app,
    );
    harness.run_steps(2);
    harness
        .query_all_by_label_contains("Process")
        .find(|node| node.raw_bounds().is_some_and(|bounds| bounds.x0 < 180.0))
        .expect("Process sidebar button")
        .click();
    harness.run_steps(2);
    assert!(harness.query_by_label("Warning").is_some());
}

#[test]
fn process_all_marks_readback_errors() {
    let dir = TestDir::new();
    let svg = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("line.svg");
    let mut app = PlotterApp::with_settings(JobSettings {
        draw_feed: f64::NAN,
        ..JobSettings::default()
    });
    app.open_svg(svg);
    wait_for_artwork(&mut app);

    app.process_all_to(dir.path().to_path_buf())
        .expect("start G-code job processing");
    wait_for_processing(&mut app);

    let entries = app.gcode_queue().entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].state, EntryState::Error);
    assert!(entries[0]
        .program
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == grbl::gcode::Severity::Error));
}

#[test]
fn process_all_excludes_disabled_layers() {
    let dir = TestDir::new();
    let svg = write_two_layer_svg(&dir);
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.open_svg(svg);
    wait_for_artwork(&mut app);
    let mut harness = Harness::new_state(
        |ctx, app: &mut PlotterApp| {
            gui::theme::install_theme(ctx);
            gui::theme::install_icons(ctx);
            gui::shell::ui(app, ctx);
        },
        app,
    );
    harness.run_steps(2);
    harness
        .query_all_by_label_contains("Pens & layers")
        .find(|node| node.raw_bounds().is_some_and(|bounds| bounds.x0 < 180.0))
        .expect("Pens sidebar button")
        .click();
    harness.run_steps(2);
    harness
        .query_all_by_role(Role::CheckBox)
        .last()
        .expect("layer toggle")
        .click();
    harness.run_steps(2);

    harness
        .state_mut()
        .process_all_to(dir.path().to_path_buf())
        .expect("start G-code job processing");
    wait_for_processing(harness.state_mut());

    assert_eq!(harness.state().gcode_queue().entries().len(), 1);
    assert!(harness.state().gcode_queue().entries()[0]
        .name
        .starts_with("001_"));
}

#[test]
fn processing_and_external_loading_are_mutually_exclusive() {
    let dir = TestDir::new();
    let svg = write_two_layer_svg(&dir);
    let external = dir.path().join("external.gcode");
    std::fs::write(&external, "G21\nG90\nG1 X10 Y-10 F100\n").expect("write external fixture");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.open_svg(svg);
    wait_for_artwork(&mut app);
    app.load_gcode(external).expect("start external load");

    assert!(app.process_all_to(dir.path().to_path_buf()).is_err());

    app.clear_gcode_queue();
    app.process_all_to(dir.path().to_path_buf())
        .expect("start processing after clearing the pending load");
    assert!(app.load_gcode(dir.path().join("other.gcode")).is_err());
    app.clear_gcode_queue();
}

#[test]
fn process_panel_shows_preparation_state_and_prevents_duplicate_processing() {
    let dir = TestDir::new();
    let svg = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("line.svg");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.open_svg(svg);
    wait_for_artwork(&mut app);
    app.process_all_to(dir.path().to_path_buf())
        .expect("start G-code job processing");
    wait_for_processing(&mut app);

    let mut harness = Harness::new_state(
        |ctx, app: &mut PlotterApp| {
            gui::theme::install_theme(ctx);
            gui::theme::install_icons(ctx);
            gui::shell::ui(app, ctx);
        },
        app,
    );
    harness.run_steps(2);
    harness
        .query_all_by_label_contains("Process")
        .find(|node| node.raw_bounds().is_some_and(|bounds| bounds.x0 < 180.0))
        .expect("Process sidebar button")
        .click();
    harness.run_steps(2);

    assert!(harness.query_by_label("Processed").is_some());
    assert!(harness
        .query_by_label_contains("Process all...")
        .expect("Process all button")
        .is_disabled());

    harness
        .query_all_by_label_contains("Queue")
        .find(|node| node.raw_bounds().is_some_and(|bounds| bounds.x0 < 180.0))
        .expect("Queue sidebar button")
        .click();
    harness.run_steps(2);
    harness
        .query_by_label("Clear queue")
        .expect("Clear queue button")
        .click();
    harness.run_steps(2);
    assert!(harness.state().gcode_queue().entries().is_empty());

    harness
        .query_all_by_label_contains("Process")
        .find(|node| node.raw_bounds().is_some_and(|bounds| bounds.x0 < 180.0))
        .expect("Process sidebar button")
        .click();
    harness.run_steps(2);
    assert!(harness.query_by_label("Unprocessed").is_some());
    assert!(!harness
        .query_by_label_contains("Process all...")
        .expect("Process all button")
        .is_disabled());
}
