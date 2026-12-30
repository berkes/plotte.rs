use std::io::Write;
use std::path::{Path, PathBuf};

use config::{logging, JobSettings};
use svg2gcode::{standalone_layer_gcode, ColorLayer, StandaloneMetadata};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProcessState {
    #[default]
    Unprocessed,
    Processing,
    Processed,
    Warning,
    Error,
}

impl ProcessState {
    pub fn title(self) -> &'static str {
        match self {
            Self::Unprocessed => "Unprocessed",
            Self::Processing => "Processing",
            Self::Processed => "Processed",
            Self::Warning => "Warning",
            Self::Error => "Error",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LayerProcess {
    pub state: ProcessState,
    pub message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProcessLayer {
    pub doc: usize,
    pub layer: usize,
    pub pen: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct ProcessJob {
    pub generation: u64,
    pub doc: usize,
    pub layer: usize,
    pub path: PathBuf,
    pub artwork_layer: ColorLayer,
    pub settings: JobSettings,
    pub metadata: StandaloneMetadata,
    pub drawing_size: Option<(f64, f64)>,
}

#[derive(Debug)]
pub struct ProcessResult {
    pub generation: u64,
    pub doc: usize,
    pub layer: usize,
    pub result: Result<PathBuf, String>,
}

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

pub fn process_job(job: ProcessJob) -> ProcessResult {
    let ProcessJob {
        generation,
        doc,
        layer,
        path,
        artwork_layer,
        settings,
        metadata,
        drawing_size,
    } = job;
    let metadata = StandaloneMetadata {
        generated_utc: logging::system_now()
            .strftime("%Y-%m-%dT%H:%M:%SZ")
            .to_string(),
        ..metadata
    };
    let lines = standalone_layer_gcode(&artwork_layer, &settings, &metadata, drawing_size);
    let result = write_new(&path, &lines)
        .map(|()| path.clone())
        .map_err(|error| format!("{}: {error}", path.display()));
    ProcessResult {
        generation,
        doc,
        layer,
        result,
    }
}
