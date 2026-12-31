use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use config::JobSettings;
use grbl::gcode::{parse, BedWarning, Diagnostic, Program, Severity};

use crate::gcode_preview::{PreviewPreparation, PreviewSettings};

/// Validation state of one G-code queue entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryState {
    /// The snapshot has no errors or warnings.
    Ready,
    /// The snapshot has warnings but no errors.
    Warning,
    /// The snapshot has at least one error.
    Error,
}

/// One source file and the validated snapshot used by preview and plotting.
#[derive(Debug, Clone)]
pub struct GcodeEntry {
    /// Source path used by an explicit reload.
    pub path: PathBuf,
    /// File name shown in the queue.
    pub name: String,
    /// Validation state of the snapshot.
    pub state: EntryState,
    /// Canonical parsed program.
    pub program: Program,
    /// Out-of-bed segments found during validation.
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
        Self::from_program(path, program, width, height)
    }

    pub(crate) fn error(path: &Path, width: f64, height: f64, message: &str) -> Self {
        let program = error_program(format!("{}: {message}", path.display()));
        Self::from_program(path, program, width, height)
    }

    fn from_program(path: &Path, program: Program, width: f64, height: f64) -> Self {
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

/// G-code entries in load order, with one active preview selection.
#[derive(Debug, Default)]
pub struct GcodeQueue {
    entries: Vec<GcodeEntry>,
    active: Option<usize>,
    next_entry_id: u64,
    preview_cache: BTreeMap<u64, PreviewPreparation>,
}

impl GcodeQueue {
    /// Read, validate, and append one entry synchronously.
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
        self.preview_cache.remove(&id);
        self.entries[index] = entry;
        true
    }

    pub(crate) fn prepared(
        &mut self,
        index: usize,
        settings: &JobSettings,
    ) -> Option<(&GcodeEntry, &PreviewPreparation)> {
        let id = self.entry_id(index)?;
        let preview_settings = PreviewSettings::from(settings);
        let recalculate = self
            .preview_cache
            .get(&id)
            .is_none_or(|prepared| prepared.settings != preview_settings);
        if recalculate {
            let preparation = {
                let entry = &self.entries[index];
                PreviewPreparation::new(&entry.program, settings)
            };
            self.preview_cache.insert(id, preparation);
        }
        Some((&self.entries[index], self.preview_cache.get(&id)?))
    }

    /// Select an entry for the central preview.
    pub fn select(&mut self, index: usize) -> Result<(), String> {
        if index >= self.entries.len() {
            return Err(format!("G-code entry {index} does not exist"));
        }
        self.active = Some(index);
        Ok(())
    }

    /// Replace an entry from its source path synchronously.
    pub fn reload(&mut self, index: usize) -> Result<(), String> {
        let (id, path, width, height) = self.reload_target(index)?;
        let replacement = GcodeEntry::read(&path, width, height);
        self.replace(id, replacement);
        Ok(())
    }

    /// Delete an entry and keep the active selection on a surviving neighbor.
    pub fn delete(&mut self, index: usize) -> Result<(), String> {
        if index >= self.entries.len() {
            return Err(format!("G-code entry {index} does not exist"));
        }
        let removed = self.entries.remove(index);
        self.preview_cache.remove(&removed.id);
        self.active = match self.active {
            Some(active) if active < index => Some(active),
            Some(active) if active > index => Some(active - 1),
            Some(_) if self.entries.is_empty() => None,
            Some(_) => Some(index.min(self.entries.len() - 1)),
            None => None,
        };
        Ok(())
    }

    /// Remove every entry and its cached preview preparation.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.active = None;
        self.preview_cache.clear();
    }

    pub(crate) fn entry_id(&self, index: usize) -> Option<u64> {
        self.entries.get(index).map(|entry| entry.id)
    }

    /// Return entries in load order.
    pub fn entries(&self) -> &[GcodeEntry] {
        &self.entries
    }

    /// Return the selected entry index, if the queue is non-empty.
    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    /// Return the selected entry, if the queue is non-empty.
    pub fn active_entry(&self) -> Option<&GcodeEntry> {
        self.active.and_then(|index| self.entries.get(index))
    }

    /// Return whether queue entries lock generation settings.
    pub fn generation_locked(&self) -> bool {
        !self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_preparation_is_reused_and_invalidated_by_reload() {
        let path = std::env::temp_dir().join(format!(
            "plotte-rs-preview-cache-{}.gcode",
            std::process::id()
        ));
        std::fs::write(&path, "G21\nG90\nG1 X10 Y0 F100\n").expect("write initial fixture");
        let mut queue = GcodeQueue::default();
        queue
            .load(&path, 100.0, 100.0)
            .expect("load initial fixture");
        let settings = JobSettings::default();

        let first = queue.prepared(0, &settings).expect("initial preparation").1;
        assert_eq!(first.path_len, 10.0);
        let first_pointer = first as *const _ as usize;
        let second_pointer =
            queue.prepared(0, &settings).expect("cached preparation").1 as *const _ as usize;
        assert_eq!(first_pointer, second_pointer);

        std::fs::write(&path, "G21\nG90\nG1 X20 Y0 F100\n").expect("write replacement fixture");
        queue.reload(0).expect("reload replacement fixture");
        let reloaded = queue
            .prepared(0, &settings)
            .expect("reloaded preparation")
            .1;
        assert_eq!(reloaded.path_len, 20.0);

        queue
            .load(&path, 100.0, 100.0)
            .expect("load second fixture");
        queue.prepared(1, &settings).expect("second preparation");
        assert_eq!(queue.preview_cache.len(), 2);
        queue.delete(0).expect("delete first entry");
        assert_eq!(queue.preview_cache.len(), 1);
        queue.clear();
        assert!(queue.preview_cache.is_empty());

        std::fs::remove_file(path).expect("remove fixture");
    }

    #[test]
    fn preview_preparation_tracks_relevant_settings() {
        let mut queue = GcodeQueue::default();
        queue
            .load(Path::new("missing-preview-settings.gcode"), 100.0, 100.0)
            .expect("load fixture");
        let mut settings = JobSettings {
            machine_width_mm: 100.0,
            machine_height_mm: 100.0,
            pen_up_z: 0.0,
            pen_down_z: 10.0,
            ..JobSettings::default()
        };

        let first = queue.prepared(0, &settings).expect("initial preparation").1;
        assert_eq!(first.max_x, 100.0);
        assert_eq!(first.settings.pen_up_z, 0.0);

        settings.machine_width_mm = 200.0;
        settings.pen_up_z = 2.0;
        let changed = queue.prepared(0, &settings).expect("changed preparation").1;
        assert_eq!(changed.max_x, 200.0);
        assert_eq!(changed.settings.pen_up_z, 2.0);
    }
}
