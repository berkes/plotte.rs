use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use config::JobSettings;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use grbl::gcode::Severity;
use gui::app::PlotterApp;
use gui::gcode_queue::{EntryState, GcodeQueue};

static NEXT_FILE_ID: AtomicUsize = AtomicUsize::new(0);

struct TestFile(PathBuf);

impl TestFile {
    fn new(contents: &str) -> Self {
        let id = NEXT_FILE_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "plotte-rs-gcode-queue-{}-{id}.gcode",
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

fn wait_for_gcode(app: &mut PlotterApp) {
    for _ in 0..100 {
        app.poll_gcode_loading();
        if !app.gcode_loading() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("G-code loading did not finish");
}

#[test]
fn load_appends_a_ready_entry_and_locks_generation() {
    let file = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let mut queue = GcodeQueue::default();
    assert!(!queue.generation_locked());

    queue
        .load(file.path(), 100.0, 100.0)
        .expect("valid G-code file should load");

    assert!(queue.generation_locked());
    assert_eq!(queue.entries().len(), 1);
    let entry = &queue.entries()[0];
    assert_eq!(entry.state, EntryState::Ready);
    assert_eq!(entry.path, file.path());
    assert_eq!(entry.program.moves.len(), 1);
    assert!(entry.bed_warnings.is_empty());
}

#[test]
fn active_gcode_entry_can_be_selected_without_reordering_entries() {
    let first = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let second = TestFile::new("G21\nG90\nG1 X20 Y-20 F100\n");
    let mut queue = GcodeQueue::default();
    assert_eq!(queue.active_index(), None);
    queue.load(first.path(), 100.0, 100.0).expect("load first");
    queue
        .load(second.path(), 100.0, 100.0)
        .expect("load second");
    assert_eq!(queue.active_index(), Some(0));

    queue.select(1).expect("select second entry");

    assert_eq!(queue.active_index(), Some(1));
    assert_eq!(
        queue.active_entry().expect("active entry").path,
        second.path()
    );
    assert_eq!(queue.entries()[0].path, first.path());
    assert_eq!(queue.entries()[1].path, second.path());
}

#[test]
fn out_of_bed_motion_appends_a_warning_entry() {
    let file = TestFile::new("G21\nG90\nG0 X10 Y10 F100\n");
    let mut queue = GcodeQueue::default();

    queue
        .load(file.path(), 100.0, 100.0)
        .expect("warning G-code should remain loaded");

    let entry = &queue.entries()[0];
    assert_eq!(entry.state, EntryState::Warning);
    assert_eq!(entry.bed_warnings.len(), 1);
    assert_eq!(entry.program.moves.len(), 1);
}

#[test]
fn unsupported_commands_append_an_error_entry_with_diagnostics() {
    let file = TestFile::new("G21\nG90\nG0 X10 Y10 F100\nG2 X1 Y1\n");
    let mut queue = GcodeQueue::default();

    queue
        .load(file.path(), 100.0, 100.0)
        .expect("error G-code should remain loaded");

    let entry = &queue.entries()[0];
    assert_eq!(entry.state, EntryState::Error);
    assert_eq!(entry.program.diagnostics.len(), 1);
    assert_eq!(entry.bed_warnings.len(), 1);
}

#[test]
fn metadata_warnings_mark_an_otherwise_valid_entry_as_warning() {
    let file = TestFile::new(
        "; plotte.rs version: 1\n; plotte.rs drawing-width-mm: wide\n; plotte.rs drawing-height-mm: 297\nG21\nG90\nG1 X10 Y-10 F100\n",
    );
    let mut queue = GcodeQueue::default();

    queue
        .load(file.path(), 100.0, 100.0)
        .expect("metadata warnings should remain loaded");

    let entry = &queue.entries()[0];
    assert_eq!(entry.state, EntryState::Warning);
    assert!(entry.bed_warnings.is_empty());
    assert_eq!(entry.program.diagnostics.len(), 1);
}

#[test]
fn explicit_reload_replaces_the_snapshot_and_revalidates_state() {
    let file = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let mut queue = GcodeQueue::default();
    queue
        .load(file.path(), 100.0, 100.0)
        .expect("initial G-code should load");

    std::fs::write(file.path(), "G21\nG90\nG1 X20 Y20 F100\n").expect("change G-code fixture");
    assert_eq!(queue.entries()[0].program.moves[0].x, 10.0);
    assert_eq!(queue.entries()[0].state, EntryState::Ready);

    queue.reload(0).expect("changed G-code should reload");

    assert_eq!(queue.entries()[0].program.moves[0].x, 20.0);
    assert_eq!(queue.entries()[0].state, EntryState::Warning);
    assert_eq!(queue.entries()[0].bed_warnings.len(), 1);
}

#[test]
fn delete_and_clear_preserve_order_and_release_lock_when_empty() {
    let first = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let second = TestFile::new("G21\nG90\nG1 X20 Y-20 F100\n");
    let mut queue = GcodeQueue::default();
    queue.load(first.path(), 100.0, 100.0).expect("load first");
    queue
        .load(second.path(), 100.0, 100.0)
        .expect("load second");
    assert_eq!(queue.entries().len(), 2);

    queue.delete(0).expect("delete first entry");

    assert_eq!(queue.entries().len(), 1);
    assert_eq!(queue.entries()[0].path, second.path());
    assert!(queue.generation_locked());

    queue.clear();

    assert!(queue.entries().is_empty());
    assert!(!queue.generation_locked());
}

#[test]
fn active_gcode_entry_follows_delete_and_clear() {
    let first = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let second = TestFile::new("G21\nG90\nG1 X20 Y-20 F100\n");
    let third = TestFile::new("G21\nG90\nG1 X30 Y-30 F100\n");
    let mut queue = GcodeQueue::default();
    queue.load(first.path(), 100.0, 100.0).expect("load first");
    queue
        .load(second.path(), 100.0, 100.0)
        .expect("load second");
    queue.select(1).expect("select second");

    queue.delete(0).expect("delete entry before active");
    assert_eq!(queue.active_index(), Some(0));
    assert_eq!(
        queue.active_entry().expect("active entry").path,
        second.path()
    );

    queue.load(third.path(), 100.0, 100.0).expect("load third");
    queue.select(1).expect("select third");
    queue.delete(1).expect("delete active entry");
    assert_eq!(queue.active_index(), Some(0));
    assert_eq!(
        queue.active_entry().expect("active entry").path,
        second.path()
    );

    queue.clear();
    assert_eq!(queue.active_index(), None);
    assert!(queue.active_entry().is_none());
}

#[test]
fn plotter_app_loads_gcode_with_its_bed_settings() {
    let file = TestFile::new("G21\nG90\nG0 X150 Y-10 F100\n");
    let mut app = PlotterApp::with_settings(JobSettings {
        machine_width_mm: 100.0,
        machine_height_mm: 100.0,
        ..JobSettings::default()
    });
    assert!(!app.generation_locked());

    app.load_gcode(file.path().to_path_buf())
        .expect("application should start loading G-code");
    assert!(app.gcode_loading());
    assert!(app.gcode_queue().entries().is_empty());

    wait_for_gcode(&mut app);

    assert!(!app.gcode_loading());
    assert!(app.generation_locked());
    let entry = &app.gcode_queue().entries()[0];
    assert_eq!(entry.state, EntryState::Warning);
    assert_eq!(entry.bed_warnings.len(), 1);
}

#[test]
fn large_gcode_load_finishes_without_dropping_moves() {
    let mut source = String::from("G21\nG90\nG1 F100\n");
    for index in 0..5_000 {
        source.push_str(&format!("G1 X{} Y-10\n", index % 100));
    }
    let file = TestFile::new(&source);
    let mut app = PlotterApp::with_settings(JobSettings::default());

    app.load_gcode(file.path().to_path_buf())
        .expect("start large load");
    assert!(app.gcode_loading());
    assert!(app.gcode_queue().entries().is_empty());
    wait_for_gcode(&mut app);

    assert_eq!(app.gcode_queue().entries().len(), 1);
    assert_eq!(app.gcode_queue().entries()[0].program.moves.len(), 5_000);
}

#[test]
fn plotter_app_reload_preserves_the_snapshot_until_the_worker_finishes() {
    let file = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("start initial load");
    wait_for_gcode(&mut app);
    std::fs::write(file.path(), "G21\nG90\nG1 X20 Y-20 F100\n").expect("change G-code fixture");

    app.reload_gcode(0).expect("start explicit reload");

    assert!(app.gcode_loading());
    assert_eq!(app.gcode_queue().entries()[0].program.moves[0].x, 10.0);
    wait_for_gcode(&mut app);
    assert!(!app.gcode_loading());
    assert_eq!(app.gcode_queue().entries()[0].program.moves[0].x, 20.0);
}

#[test]
fn reload_failure_replaces_the_snapshot_with_a_visible_error() {
    let file = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("start initial load");
    wait_for_gcode(&mut app);
    std::fs::remove_file(file.path()).expect("remove G-code fixture");

    app.reload_gcode(0).expect("start explicit reload");
    assert_eq!(app.gcode_queue().entries()[0].state, EntryState::Ready);
    wait_for_gcode(&mut app);

    let entry = &app.gcode_queue().entries()[0];
    assert_eq!(entry.state, EntryState::Error);
    assert_eq!(entry.program.diagnostics[0].line, 0);
    assert!(entry.program.diagnostics[0]
        .message
        .contains(&file.path().display().to_string()));
}

#[test]
fn batch_load_sorts_by_filename_before_appending() {
    let id = NEXT_FILE_ID.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("plotte-rs-gcode-batch-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create batch fixture directory");
    let b = dir.join("b.gcode");
    let a = dir.join("a.gcode");
    std::fs::write(&b, "G21\nG90\nG1 X20 Y-20 F100\n").expect("write b fixture");
    std::fs::write(&a, "G21\nG90\nG1 X10 Y-10 F100\n").expect("write a fixture");
    let mut app = PlotterApp::with_settings(JobSettings::default());

    app.load_gcode_files(vec![b, a]).expect("load batch");
    wait_for_gcode(&mut app);

    let names = app
        .gcode_queue()
        .entries()
        .iter()
        .map(|entry| entry.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["a.gcode", "b.gcode"]);
    std::fs::remove_dir_all(dir).expect("remove batch fixtures");
}

#[test]
fn batch_load_preserves_file_errors_and_continues_in_filename_order() {
    let id = NEXT_FILE_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "plotte-rs-gcode-errors-{}-{id}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create batch fixture directory");
    let missing = dir.join("a-missing.gcode");
    let valid = dir.join("b-valid.gcode");
    std::fs::write(&valid, "G21\nG90\nG1 X20 Y-20 F100\n").expect("write valid fixture");
    let mut app = PlotterApp::with_settings(JobSettings::default());

    app.load_gcode_files(vec![valid, missing.clone()])
        .expect("file errors should not abort the batch");
    wait_for_gcode(&mut app);

    let entries = app.gcode_queue().entries();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "a-missing.gcode");
    assert_eq!(entries[0].state, EntryState::Error);
    assert_eq!(entries[1].name, "b-valid.gcode");
    assert_eq!(entries[1].state, EntryState::Ready);
    assert_eq!(entries[1].program.moves.len(), 1);

    let diagnostic = &entries[0].program.diagnostics[0];
    assert_eq!(diagnostic.severity, Severity::Error);
    assert_eq!(diagnostic.line, 0);
    assert!(diagnostic.message.contains(&missing.display().to_string()));
    std::fs::remove_dir_all(dir).expect("remove batch fixtures");
}

#[test]
fn queue_panel_shows_loading_and_can_clear_a_pending_batch() {
    let file = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("start pending load");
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
        .query_all_by_label_contains("Queue")
        .next()
        .expect("Queue sidebar button")
        .click();
    harness.run_steps(2);

    assert!(harness.query_by_label("Loading G-code...").is_some());
    assert!(harness.query_by_label("No G-code entries").is_none());
    let clear = harness
        .query_by_label("Clear queue")
        .expect("Clear queue button");
    assert!(!clear.is_disabled());
    clear.click();
    harness.run_steps(2);

    assert!(!harness.state().gcode_loading());
    assert!(harness.state().gcode_queue().entries().is_empty());
}

#[test]
fn queue_panel_deletes_and_clears_gcode_entries() {
    let first = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let second = TestFile::new("G21\nG90\nG1 X20 Y-20 F100\n");
    let first_name = first
        .path()
        .file_name()
        .expect("fixture filename")
        .to_string_lossy()
        .into_owned();
    let mut sorted_paths = [first.path().to_path_buf(), second.path().to_path_buf()];
    sorted_paths.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    let expected_remaining = sorted_paths[1].clone();
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode_files(vec![
        second.path().to_path_buf(),
        first.path().to_path_buf(),
    ])
    .expect("load UI fixtures");
    wait_for_gcode(&mut app);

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
        .query_all_by_label_contains("Queue")
        .next()
        .expect("Queue sidebar button")
        .click();
    harness.run_steps(2);

    assert!(harness.query_by_label("G-code queue").is_some());
    assert!(harness
        .query_by_label(&format!("Ready {first_name}"))
        .is_some());
    assert!(harness.query_all_by_label_contains("Ready").count() >= 2);
    assert_eq!(harness.query_all_by_label("Delete").count(), 2);

    harness
        .query_all_by_label("Delete")
        .next()
        .expect("delete first G-code entry")
        .click();
    harness.run_steps(2);
    assert_eq!(harness.state().gcode_queue().entries().len(), 1);
    assert_eq!(
        harness.state().gcode_queue().entries()[0].path,
        expected_remaining
    );

    harness
        .query_by_label("Clear queue")
        .expect("Clear queue button")
        .click();
    harness.run_steps(2);
    assert!(harness.state().gcode_queue().entries().is_empty());
    assert!(!harness.state().generation_locked());

    harness
        .query_all_by_label_contains("Run")
        .next()
        .expect("Run sidebar button")
        .click();
    harness.run_steps(2);
    assert!(harness.query_by_label("G-code queue").is_none());
    assert!(harness.query_by_label("Clear queue").is_none());
}

#[test]
fn queue_panel_selects_the_previewed_gcode_entry() {
    let first = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let second = TestFile::new("G21\nG90\nG1 X20 Y-20 F100\n");
    let second_name = second
        .path()
        .file_name()
        .expect("fixture filename")
        .to_string_lossy()
        .into_owned();
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(first.path().to_path_buf())
        .expect("load first G-code");
    wait_for_gcode(&mut app);
    app.load_gcode(second.path().to_path_buf())
        .expect("load second G-code");
    wait_for_gcode(&mut app);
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
        .query_all_by_label_contains("Queue")
        .next()
        .expect("Queue sidebar button")
        .click();
    harness.run_steps(2);
    assert_eq!(harness.state().gcode_queue().active_index(), Some(0));

    harness
        .query_by_label(&format!("Ready {second_name}"))
        .expect("second G-code entry")
        .click();
    harness.run_steps(2);

    assert_eq!(harness.state().gcode_queue().active_index(), Some(1));
}

#[test]
fn queue_panel_reloads_a_gcode_snapshot_only_on_request() {
    let file = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("load initial G-code");
    wait_for_gcode(&mut app);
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
        .query_all_by_label_contains("Queue")
        .next()
        .expect("Queue sidebar button")
        .click();
    harness.run_steps(2);

    std::fs::write(file.path(), "G21\nG90\nG1 X20 Y20 F100\n").expect("change G-code fixture");
    harness.run_steps(2);
    assert_eq!(
        harness.state().gcode_queue().entries()[0].program.moves[0].x,
        10.0
    );
    assert_eq!(
        harness.state().gcode_queue().entries()[0].state,
        EntryState::Ready
    );

    harness
        .query_by_label("Reload")
        .expect("Reload G-code button")
        .click();
    harness.run_steps(2);
    wait_for_gcode(harness.state_mut());
    harness.run_steps(2);

    assert_eq!(
        harness.state().gcode_queue().entries()[0].program.moves[0].x,
        20.0
    );
    assert_eq!(
        harness.state().gcode_queue().entries()[0].state,
        EntryState::Warning
    );
}

#[test]
fn queue_panel_marks_reload_pending_and_allows_delete() {
    let file = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let name = file
        .path()
        .file_name()
        .expect("fixture filename")
        .to_string_lossy()
        .into_owned();
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("load initial G-code");
    wait_for_gcode(&mut app);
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
        .query_all_by_label_contains("Queue")
        .next()
        .expect("Queue sidebar button")
        .click();
    harness.run_steps(2);

    harness
        .query_by_label("Reload")
        .expect("Reload G-code button")
        .click();
    harness.run_steps(2);

    assert!(harness
        .query_by_label(&format!("Reloading {name}"))
        .is_some());
    assert!(harness
        .query_by_label("Reload")
        .expect("Reload G-code button")
        .is_disabled());
    harness
        .query_by_label("Delete")
        .expect("Delete G-code button")
        .click();
    harness.run_steps(2);
    assert!(harness.state().gcode_queue().entries().is_empty());
    assert!(!harness.state().gcode_loading());
}

#[test]
fn queue_panel_shows_file_level_error_diagnostics() {
    let file = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let path = file.path().to_path_buf();
    let name = file
        .path()
        .file_name()
        .expect("fixture filename")
        .to_string_lossy()
        .into_owned();
    std::fs::remove_file(&path).expect("remove G-code fixture");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(path.clone())
        .expect("unreadable file should become an error entry");
    wait_for_gcode(&mut app);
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
        .query_all_by_label_contains("Queue")
        .next()
        .expect("Queue sidebar button")
        .click();
    harness.run_steps(2);

    assert!(harness.query_by_label(&format!("Error {name}")).is_some());
    let expected = format!("Error file: {}", path.display());
    harness
        .query_by_label_contains(&expected)
        .expect("file-level error reason");
}

#[test]
fn gcode_loading_is_additive_in_queue_and_absent_from_documents() {
    let file = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("load initial G-code");
    wait_for_gcode(&mut app);
    let mut harness = Harness::new_state(
        |ctx, app: &mut PlotterApp| {
            gui::theme::install_theme(ctx);
            gui::theme::install_icons(ctx);
            gui::shell::ui(app, ctx);
        },
        app,
    );

    harness.run_steps(2);

    let svg_button = harness
        .query_by_label_contains("Open SVG...")
        .expect("Open SVG button");
    assert!(svg_button.is_disabled());
    assert!(harness.query_by_label_contains("Open G-code...").is_none());

    harness
        .query_all_by_label_contains("Queue")
        .next()
        .expect("Queue sidebar button")
        .click();
    harness.run_steps(2);

    let button = harness
        .query_by_label_contains("Open G-code...")
        .expect("Open G-code button in Queue panel");
    assert!(!button.is_disabled());
}

#[test]
fn machine_panel_locks_generation_except_pen_z_and_manual_controls() {
    let file = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("load initial G-code");
    wait_for_gcode(&mut app);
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
        .query_all_by_label_contains("Machine")
        .next()
        .expect("Machine sidebar button")
        .click();
    harness.run_steps(2);

    let draw_feed = harness
        .query_all_by(|node| node.numeric_value() == Some(2000.0))
        .next()
        .expect("draw feed");
    assert!(draw_feed.is_disabled());

    let pen_up = harness
        .query_all_by(|node| node.numeric_value() == Some(0.5))
        .next()
        .expect("pen-up Z setting");
    assert!(!pen_up.is_disabled());
    let pen_down = harness
        .query_all_by(|node| node.numeric_value() == Some(5.0))
        .last()
        .expect("pen-down Z setting");
    assert!(!pen_down.is_disabled());

    let manual = harness
        .query_by_label_contains("Pen up")
        .expect("manual pen-up button");
    assert!(!manual.is_disabled());
}

#[test]
fn pens_panel_disables_pen_library_while_gcode_is_loaded() {
    let file = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("load initial G-code");
    wait_for_gcode(&mut app);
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
        .next()
        .expect("Pens sidebar button")
        .click();
    harness.run_steps(2);

    let add_pen = harness
        .query_by_label_contains("Add pen")
        .expect("Add pen button");
    assert!(add_pen.is_disabled());
}

#[test]
fn pens_panel_disables_layer_edits_but_keeps_expansion() {
    let svg = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("line.svg");
    let gcode = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.open_svg(svg);
    app.load_gcode(gcode.path().to_path_buf())
        .expect("load G-code fixture");
    wait_for_gcode(&mut app);
    let mut harness = Harness::new_eframe(|cc| {
        gui::theme::install_theme(&cc.egui_ctx);
        gui::theme::install_icons(&cc.egui_ctx);
        app
    });
    for _ in 0..100 {
        harness.run_steps(1);
        if harness.state().has_artwork() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(harness.state().has_artwork());
    harness
        .query_all_by_label_contains("Pens & layers")
        .next()
        .expect("Pens sidebar button")
        .click();
    harness.run_steps(2);

    let layer_toggle = harness.query_by_role(Role::CheckBox).expect("layer toggle");
    assert!(layer_toggle.is_disabled());
    let pen_binding = harness
        .query_all_by_role(Role::ComboBox)
        .find(|node| node.raw_bounds().is_some_and(|bounds| bounds.x0 < 540.0))
        .expect("layer pen binding");
    assert!(pen_binding.is_disabled());

    let document = harness
        .query_all_by_label_contains("line.svg")
        .find(|node| {
            node.role() == Role::Label
                && node
                    .raw_bounds()
                    .is_some_and(|bounds| (180.0..540.0).contains(&bounds.x0))
        })
        .expect("document expansion label");
    assert!(!document.is_disabled());
    document.click();
    harness.run_steps(2);
    assert_eq!(
        harness
            .query_all_by_role(Role::ComboBox)
            .filter(|node| { node.raw_bounds().is_some_and(|bounds| bounds.x0 < 540.0) })
            .count(),
        0
    );

    let document = harness
        .query_all_by_label_contains("line.svg")
        .find(|node| {
            node.role() == Role::Label
                && node
                    .raw_bounds()
                    .is_some_and(|bounds| (180.0..540.0).contains(&bounds.x0))
        })
        .expect("document expansion label");
    document.click();
    harness.run_steps(2);
    assert_eq!(
        harness
            .query_all_by_role(Role::ComboBox)
            .filter(|node| { node.raw_bounds().is_some_and(|bounds| bounds.x0 < 540.0) })
            .count(),
        1
    );
}

#[test]
fn documents_panel_disables_svg_reload_while_gcode_is_loaded() {
    let svg = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("line.svg");
    let gcode = TestFile::new("G21\nG90\nG1 X10 Y-10 F100\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.open_svg(svg);
    app.load_gcode(gcode.path().to_path_buf())
        .expect("load G-code fixture");
    wait_for_gcode(&mut app);
    let mut harness = Harness::new_eframe(|cc| {
        gui::theme::install_theme(&cc.egui_ctx);
        gui::theme::install_icons(&cc.egui_ctx);
        app
    });

    for _ in 0..100 {
        harness.run_steps(1);
        if harness.state().has_artwork() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(harness.state().has_artwork());

    let reload = harness
        .query_by_label_contains("Reload")
        .expect("reload button");
    assert!(reload.is_disabled());
}
