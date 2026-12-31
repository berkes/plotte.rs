use std::path::{Path, PathBuf};

use grbl::gcode::{parse, BedWarning, Diagnostic, Program, Severity};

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
    bed_width: f64,
    bed_height: f64,
    id: u64,
    pub(crate) reloading: bool,
}

fn error_program(message: String) -> Program {
    Program {
        diagnostics: vec![Diagnostic {
            severity: Severity::Error,
            line: 0,
            message,
        }],
        ..Program::default()
    }
}

impl GcodeEntry {
    pub(crate) fn read(path: &Path, width: f64, height: f64) -> Self {
        let program = match std::fs::read_to_string(path) {
            Ok(source) => parse(&source)
                .unwrap_or_else(|error| error_program(format!("{}: {error}", path.display()))),
            Err(error) => error_program(format!("{}: {error}", path.display())),
        };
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
        Self {
            path: path.to_path_buf(),
            name,
            state,
            program,
            bed_warnings,
            bed_width: width,
            bed_height: height,
            id: 0,
            reloading: false,
        }
    }
}

#[derive(Debug, Default)]
pub struct GcodeQueue {
    entries: Vec<GcodeEntry>,
    active: Option<usize>,
    next_entry_id: u64,
}

impl GcodeQueue {
    pub fn load(&mut self, path: &Path, width: f64, height: f64) -> Result<(), String> {
        self.push(GcodeEntry::read(path, width, height));
        Ok(())
    }

    pub(crate) fn push(&mut self, mut entry: GcodeEntry) {
        self.next_entry_id += 1;
        entry.id = self.next_entry_id;
        entry.reloading = false;
        self.entries.push(entry);
        if self.active.is_none() {
            self.active = Some(0);
        }
    }

    pub(crate) fn reload_target(&self, index: usize) -> Result<(u64, PathBuf, f64, f64), String> {
        let entry = self
            .entries
            .get(index)
            .ok_or_else(|| format!("G-code entry {index} does not exist"))?;
        if entry.reloading {
            return Err(format!("G-code entry {index} is already reloading"));
        }
        Ok((
            entry.id,
            entry.path.clone(),
            entry.bed_width,
            entry.bed_height,
        ))
    }

    pub(crate) fn set_reloading(&mut self, id: u64, reloading: bool) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
            entry.reloading = reloading;
        }
    }

    pub(crate) fn replace(&mut self, id: u64, mut entry: GcodeEntry) -> bool {
        let Some(index) = self.entries.iter().position(|entry| entry.id == id) else {
            return false;
        };
        entry.id = id;
        entry.reloading = false;
        self.entries[index] = entry;
        true
    }

    pub fn select(&mut self, index: usize) -> Result<(), String> {
        if index >= self.entries.len() {
            return Err(format!("G-code entry {index} does not exist"));
        }
        self.active = Some(index);
        Ok(())
    }

    pub fn reload(&mut self, index: usize) -> Result<(), String> {
        let (id, path, width, height) = self.reload_target(index)?;
        let replacement = GcodeEntry::read(&path, width, height);
        self.replace(id, replacement);
        Ok(())
    }

    pub fn delete(&mut self, index: usize) -> Result<(), String> {
        if index >= self.entries.len() {
            return Err(format!("G-code entry {index} does not exist"));
        }
        self.entries.remove(index);
        self.active = match self.active {
            Some(active) if active < index => Some(active),
            Some(active) if active > index => Some(active - 1),
            Some(_) if self.entries.is_empty() => None,
            Some(_) => Some(index.min(self.entries.len() - 1)),
            None => None,
        };
        Ok(())
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.active = None;
    }

    pub(crate) fn entry_id(&self, index: usize) -> Option<u64> {
        self.entries.get(index).map(|entry| entry.id)
    }

    pub fn entries(&self) -> &[GcodeEntry] {
        &self.entries
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    pub fn active_entry(&self) -> Option<&GcodeEntry> {
        self.active.and_then(|index| self.entries.get(index))
    }

    pub fn generation_locked(&self) -> bool {
        !self.entries.is_empty()
    }
}
