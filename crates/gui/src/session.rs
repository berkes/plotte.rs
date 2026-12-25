use std::collections::VecDeque;
use std::path::Path;

use jiff::Timestamp;

pub(crate) fn format_log_entry(timestamp: Timestamp, text: &str) -> String {
    format!("[{}] {text}", timestamp.strftime("%Y-%m-%dT%H:%M:%SZ"))
}

pub(crate) fn log_file_name(timestamp: Timestamp) -> String {
    format!("plot-{}.log", timestamp.strftime("%Y%m%d-%H%M%S"))
}

pub(crate) fn write_log(path: &Path, console: &VecDeque<String>) -> anyhow::Result<usize> {
    let mut output = String::new();
    for entry in console {
        output.push_str(entry);
        output.push('\n');
    }
    std::fs::write(path, output)?;
    Ok(console.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_file_name_uses_utc_timestamp() {
        assert_eq!(
            log_file_name(Timestamp::UNIX_EPOCH),
            "plot-19700101-000000.log"
        );
        assert_eq!(
            log_file_name(Timestamp::from_second(946_684_800).expect("timestamp")),
            "plot-20000101-000000.log"
        );
    }

    #[test]
    fn write_log_preserves_entries_in_order() {
        let console = std::collections::VecDeque::from([
            "[1970-01-01T00:00:00Z] first".to_string(),
            "[1970-01-01T00:00:01Z] second".to_string(),
        ]);
        let path =
            std::env::temp_dir().join(format!("plotte-rs-log-export-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&path);

        let written = write_log(&path, &console).expect("write log");

        assert_eq!(written, 2);
        assert_eq!(
            std::fs::read_to_string(&path).expect("read log"),
            "[1970-01-01T00:00:00Z] first\n[1970-01-01T00:00:01Z] second\n"
        );
        std::fs::remove_file(path).expect("remove test log");
    }
}
