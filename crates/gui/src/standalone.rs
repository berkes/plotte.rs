use std::io::Write;
use std::path::Path;

pub fn write_new(path: &Path, lines: &[String]) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    let source = lines.join("\n") + "\n";
    let result = file.write_all(source.as_bytes());
    if result.is_err() {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
    result
}
