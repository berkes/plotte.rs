use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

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
fn out_of_bed_motion_appends_a_warning_entry() {
    let file = TestFile::new("G21\nG90\nG0 X10 Y10\n");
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
    let file = TestFile::new("G21\nG90\nG0 X10 Y10\nG2 X1 Y1\n");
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
        "; plotte.rs version: 1\n; plotte.rs drawing-width-mm: wide\n; plotte.rs drawing-height-mm: 297\nG21\nG90\nG1 X10 Y-10\n",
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
