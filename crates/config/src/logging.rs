use std::ffi::OsString;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::JobSettings;
pub use jiff::Timestamp;

pub type Clock = fn() -> Timestamp;

pub fn system_now() -> Timestamp {
    Timestamp::now()
}

fn format_log_entry(timestamp: Timestamp, text: &str) -> String {
    format!("[{}] {text}", timestamp.strftime("%Y-%m-%dT%H:%M:%SZ"))
}

fn log_file_name(timestamp: Timestamp) -> String {
    format!("plot-{}.log", timestamp.strftime("%Y%m%d-%H%M%S%.6f"))
}

fn default_log_dir_for(
    os: &str,
    xdg_state_home: Option<OsString>,
    home: Option<OsString>,
    local_app_data: Option<OsString>,
) -> Option<PathBuf> {
    match os {
        "macos" => home.map(|home| {
            PathBuf::from(home)
                .join("Library")
                .join("Logs")
                .join("plotte.rs")
        }),
        "windows" => local_app_data.map(|dir| PathBuf::from(dir).join("plotte.rs").join("logs")),
        _ => {
            let state = xdg_state_home
                .map(PathBuf::from)
                .or_else(|| home.map(|home| PathBuf::from(home).join(".local").join("state")))?;
            Some(state.join("plotte.rs").join("logs"))
        }
    }
}

fn default_log_dir() -> Option<PathBuf> {
    default_log_dir_for(
        std::env::consts::OS,
        std::env::var_os("XDG_STATE_HOME"),
        std::env::var_os("HOME"),
        std::env::var_os("LOCALAPPDATA"),
    )
}

pub struct PlotLogger {
    file: Option<File>,
    path: Option<PathBuf>,
    clock: Clock,
}

impl Default for PlotLogger {
    fn default() -> Self {
        Self {
            file: None,
            path: None,
            clock: system_now,
        }
    }
}

impl PlotLogger {
    pub fn new(settings: &JobSettings) -> Self {
        Self::with_clock(settings, system_now)
    }

    pub fn with_clock(settings: &JobSettings, clock: Clock) -> Self {
        if !settings.logging_enabled {
            return Self {
                clock,
                ..Self::default()
            };
        }
        let Some(dir) = settings.log_dir.clone().or_else(default_log_dir) else {
            eprintln!("Logging is enabled but no log directory is available");
            return Self {
                clock,
                ..Self::default()
            };
        };
        match Self::create(&dir, clock()) {
            Ok(mut logger) => {
                logger.clock = clock;
                logger
            }
            Err(error) => {
                eprintln!("Failed to create log file in {}: {error:#}", dir.display());
                Self {
                    clock,
                    ..Self::default()
                }
            }
        }
    }

    fn create(dir: &Path, started: Timestamp) -> anyhow::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(log_file_name(started));
        let file = File::create(&path)?;
        Ok(Self {
            file: Some(file),
            path: Some(path),
            clock: system_now,
        })
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn entry(&self, text: &str) -> String {
        format_log_entry((self.clock)(), text)
    }

    pub fn write(&mut self, entry: &str) -> std::io::Result<()> {
        if let Some(file) = &mut self.file {
            writeln!(file, "{entry}")?;
            file.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("plotte-rs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn log_file_name_uses_utc_timestamp_with_microseconds() {
        assert_eq!(
            log_file_name(Timestamp::UNIX_EPOCH),
            "plot-19700101-000000.000000.log"
        );
        let timestamp = "2000-01-01T00:00:00.123456Z"
            .parse::<Timestamp>()
            .expect("timestamp");
        assert_eq!(log_file_name(timestamp), "plot-20000101-000000.123456.log");
    }

    #[test]
    fn default_log_dir_uses_os_standard_locations() {
        let os = |value: &str| Some(std::ffi::OsString::from(value));

        assert_eq!(
            default_log_dir_for("linux", os("/xdg/state"), os("/home/me"), None),
            Some(std::path::PathBuf::from("/xdg/state/plotte.rs/logs"))
        );
        assert_eq!(
            default_log_dir_for("linux", None, os("/home/me"), None),
            Some(std::path::PathBuf::from(
                "/home/me/.local/state/plotte.rs/logs"
            ))
        );
        assert_eq!(
            default_log_dir_for("macos", None, os("/Users/me"), None),
            Some(std::path::PathBuf::from("/Users/me/Library/Logs/plotte.rs"))
        );
        assert_eq!(
            default_log_dir_for("windows", None, None, os(r"C:\Users\me\AppData\Local")),
            Some(
                std::path::PathBuf::from(r"C:\Users\me\AppData\Local")
                    .join("plotte.rs")
                    .join("logs")
            )
        );
        assert_eq!(default_log_dir_for("linux", None, None, None), None);
    }

    #[test]
    fn logger_writes_entries_to_run_file() {
        let dir = test_dir("logger");
        let started = "2000-01-01T00:00:00.123456Z"
            .parse::<Timestamp>()
            .expect("timestamp");
        let mut logger = PlotLogger::create(&dir, started).expect("create logger");
        let path = logger.path().expect("log path").to_path_buf();

        logger.write("first").expect("write first entry");
        logger.write("second").expect("write second entry");

        assert_eq!(path, dir.join(log_file_name(started)));
        assert_eq!(
            std::fs::read_to_string(path).expect("read log"),
            "first\nsecond\n"
        );
        std::fs::remove_dir_all(dir).expect("remove test log dir");
    }

    #[test]
    fn logger_honors_logging_config() {
        let dir = test_dir("configured-logger");
        let settings = crate::JobSettings {
            logging_enabled: true,
            log_dir: Some(dir.clone()),
            ..Default::default()
        };
        let logger = PlotLogger::new(&settings);
        let path = logger.path().expect("enabled log path").to_path_buf();
        assert_eq!(path.parent(), Some(dir.as_path()));
        assert!(path.exists());
        drop(logger);

        let disabled_dir = test_dir("disabled-logger");
        let disabled = crate::JobSettings {
            logging_enabled: false,
            log_dir: Some(disabled_dir.clone()),
            ..Default::default()
        };
        let logger = PlotLogger::new(&disabled);
        assert!(logger.path().is_none());
        assert!(!disabled_dir.exists());

        std::fs::remove_dir_all(dir).expect("remove test log dir");
    }
}
