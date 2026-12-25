use jiff::Timestamp;

pub(crate) fn format_log_entry(timestamp: Timestamp, text: &str) -> String {
    format!("[{}] {text}", timestamp.strftime("%Y-%m-%dT%H:%M:%SZ"))
}
