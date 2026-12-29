use std::path::{Path, PathBuf};

use grbl::gcode::{parse, BedWarning, Program, Severity};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryState {
    Ready,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct GcodeEntry {
    pub path: PathBuf,
    pub name: String,
    pub state: EntryState,
    pub program: Program,
    pub bed_warnings: Vec<BedWarning>,
}

impl GcodeEntry {
    fn load(path: &Path, width: f64, height: f64) -> Result<Self, String> {
        let source = std::fs::read_to_string(path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let program = parse(&source)?;
        let bed_warnings = program.bed_warnings(width, height);
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let state = if program
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error)
        {
            EntryState::Error
        } else if !bed_warnings.is_empty()
            || program
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.severity == Severity::Warning)
        {
            EntryState::Warning
        } else {
            EntryState::Ready
        };
        Ok(Self {
            path: path.to_path_buf(),
            name,
            state,
            program,
            bed_warnings,
        })
    }
}

#[derive(Debug, Default)]
pub struct GcodeQueue {
    entries: Vec<GcodeEntry>,
}

impl GcodeQueue {
    pub fn load(&mut self, path: &Path, width: f64, height: f64) -> Result<(), String> {
        self.entries.push(GcodeEntry::load(path, width, height)?);
        Ok(())
    }

    pub fn entries(&self) -> &[GcodeEntry] {
        &self.entries
    }

    pub fn generation_locked(&self) -> bool {
        !self.entries.is_empty()
    }
}
