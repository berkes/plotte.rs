use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use gui::standalone::write_new;

static NEXT_DIR_ID: AtomicUsize = AtomicUsize::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("plotte-rs-standalone-{}-{id}", std::process::id()));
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
