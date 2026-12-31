use std::io::Write;
use std::path::{Path, PathBuf};

use config::{logging, JobSettings};
use crossbeam_channel::{unbounded, Receiver, TryRecvError};
use svg2gcode::{generate_gcode_job, ColorLayer, GcodeJobMetadata};

use crate::app::PlotterApp;
use crate::gcode_queue::{EntryState as GcodeEntryState, GcodeEntry};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GcodeJobState {
    #[default]
    Unprocessed,
    Processing,
    Processed,
    Warning,
    Error,
}

impl GcodeJobState {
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
pub struct GcodeJobProgress {
    pub state: GcodeJobState,
    pub message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct GcodeJobLayer {
    pub doc: usize,
    pub layer: usize,
    pub pen: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct GcodeJob {
    pub generation: u64,
    pub doc: usize,
    pub layer: usize,
    pub path: PathBuf,
    pub artwork_layer: ColorLayer,
    pub settings: JobSettings,
    pub metadata: GcodeJobMetadata,
    pub drawing_size: Option<(f64, f64)>,
}

/// Outcome of writing and validating one generated G-code job.
#[derive(Debug)]
pub struct GcodeJobResult {
    /// Identifier shared by all jobs in one processing batch.
    pub generation: u64,
    /// Source document index.
    pub doc: usize,
    /// Source layer index.
    pub layer: usize,
    /// Validated queue entry, or the file creation error.
    pub result: Result<GcodeEntry, String>,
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

/// Generate, write, read back, and validate one G-code job.
pub fn run_gcode_job(job: GcodeJob) -> GcodeJobResult {
    let GcodeJob {
        generation,
        doc,
        layer,
        path,
        artwork_layer,
        settings,
        metadata,
        drawing_size,
    } = job;
    let metadata = GcodeJobMetadata {
        generated_utc: logging::system_now()
            .strftime("%Y-%m-%dT%H:%M:%SZ")
            .to_string(),
        ..metadata
    };
    let lines = generate_gcode_job(&artwork_layer, &settings, &metadata, drawing_size);
    let result = write_new(&path, &lines)
        .map_err(|error| format!("{}: {error}", path.display()))
        .map(|()| GcodeEntry::read(&path, settings.machine_width_mm, settings.machine_height_mm));
    GcodeJobResult {
        generation,
        doc,
        layer,
        result,
    }
}

pub(crate) struct GcodeJobBatch {
    pub(crate) generation: u64,
    pub(crate) receiver: Receiver<GcodeJobResult>,
    pub(crate) remaining: usize,
    pub(crate) processed: usize,
    pub(crate) warnings: usize,
    pub(crate) errors: usize,
}

impl PlotterApp {
    pub(crate) fn process_layers(&self) -> Vec<GcodeJobLayer> {
        let mut layers = Vec::new();
        for (doc_index, doc) in self.documents.iter().enumerate() {
            let Some(artwork) = &doc.artwork else {
                continue;
            };
            for (layer_index, _) in artwork.layers.iter().enumerate() {
                if !doc.layer_enabled.get(layer_index).copied().unwrap_or(false) {
                    continue;
                }
                layers.push(GcodeJobLayer {
                    doc: doc_index,
                    layer: layer_index,
                    pen: doc.layer_pen.get(layer_index).copied().flatten(),
                });
            }
        }
        layers.sort_by_key(|row| {
            let color = self.documents[row.doc]
                .artwork
                .as_ref()
                .and_then(|artwork| artwork.layers.get(row.layer))
                .map(|layer| layer.color.clone())
                .unwrap_or_default();
            (row.pen.unwrap_or(usize::MAX), row.doc, color, row.layer)
        });
        layers
    }

    pub fn processing(&self) -> bool {
        self.processing.is_some()
    }

    pub fn process_all_to(&mut self, directory: PathBuf) -> Result<(), String> {
        if self.processing.is_some() {
            return Err("G-code job processing is already running".into());
        }
        if self.gcode_loading.is_loading() || self.gcode_queue.generation_locked() {
            return Err("Clear the G-code queue before processing more layers".into());
        }
        let rows = self.process_layers();
        if rows.is_empty() {
            return Err("No enabled layers to process".into());
        }

        self.process_generation += 1;
        let generation = self.process_generation;
        let mut jobs = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let doc = &self.documents[row.doc];
            let artwork = doc.artwork.as_ref().expect("process row has artwork");
            let layer = &artwork.layers[row.layer];
            let pen_name = row
                .pen
                .and_then(|pen| self.pens.get(pen))
                .map(|pen| pen.name.clone());
            jobs.push(GcodeJob {
                generation,
                doc: row.doc,
                layer: row.layer,
                path: directory.join(svg2gcode::gcode_job_filename(
                    index + 1,
                    &doc.path,
                    &layer.color,
                )),
                artwork_layer: layer.clone(),
                settings: self.settings.clone(),
                metadata: svg2gcode::GcodeJobMetadata {
                    source_svg: doc.path.display().to_string(),
                    generated_utc: String::new(),
                    layer_name: layer.color.clone(),
                    pen_name,
                },
                drawing_size: Some((artwork.page_w, artwork.page_h)),
            });
        }
        for row in &rows {
            if let Some(process) = self
                .documents
                .get_mut(row.doc)
                .and_then(|doc| doc.process.get_mut(row.layer))
            {
                *process = GcodeJobProgress {
                    state: GcodeJobState::Processing,
                    message: None,
                };
            }
        }

        let (sender, receiver) = unbounded();
        self.processing = Some(GcodeJobBatch {
            generation,
            receiver,
            remaining: jobs.len(),
            processed: 0,
            warnings: 0,
            errors: 0,
        });
        std::thread::spawn(move || {
            for job in jobs {
                if sender.send(run_gcode_job(job)).is_err() {
                    break;
                }
            }
        });
        Ok(())
    }

    fn complete_process(&mut self, result: GcodeJobResult) -> GcodeJobState {
        let GcodeJobResult {
            doc, layer, result, ..
        } = result;
        let (state, message) = match result {
            Err(error) => (GcodeJobState::Error, error),
            Ok(entry) => {
                let state = match entry.state {
                    GcodeEntryState::Ready => GcodeJobState::Processed,
                    GcodeEntryState::Warning => GcodeJobState::Warning,
                    GcodeEntryState::Error => GcodeJobState::Error,
                };
                let mut messages = entry
                    .program
                    .diagnostics
                    .iter()
                    .map(|diagnostic| diagnostic.message.clone())
                    .collect::<Vec<_>>();
                if !entry.bed_warnings.is_empty() {
                    messages.push(format!("{} bed warning(s)", entry.bed_warnings.len()));
                }
                let message = if messages.is_empty() {
                    entry.path.display().to_string()
                } else {
                    messages.join("; ")
                };
                self.gcode_queue.push(entry);
                (state, message)
            }
        };
        if let Some(process) = self
            .documents
            .get_mut(doc)
            .and_then(|doc| doc.process.get_mut(layer))
        {
            *process = GcodeJobProgress {
                state,
                message: Some(message),
            };
        }
        state
    }

    fn finish_processing(&mut self) {
        if let Some(batch) = self.processing.take() {
            self.log(format!(
                "Processing finished: {} processed, {} warning, {} error.",
                batch.processed, batch.warnings, batch.errors
            ));
        }
    }

    pub fn poll_processing(&mut self) {
        loop {
            let message = {
                let Some(batch) = &self.processing else {
                    return;
                };
                batch.receiver.try_recv()
            };
            match message {
                Ok(result) => {
                    if self
                        .processing
                        .as_ref()
                        .is_none_or(|batch| batch.generation != result.generation)
                    {
                        continue;
                    }
                    let state = self.complete_process(result);
                    let finished = {
                        let Some(batch) = &mut self.processing else {
                            return;
                        };
                        match state {
                            GcodeJobState::Processed => batch.processed += 1,
                            GcodeJobState::Warning => batch.warnings += 1,
                            GcodeJobState::Error => batch.errors += 1,
                            GcodeJobState::Unprocessed | GcodeJobState::Processing => {}
                        }
                        batch.remaining = batch.remaining.saturating_sub(1);
                        batch.remaining == 0
                    };
                    if finished {
                        self.finish_processing();
                    }
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    let mut failed = 0;
                    for doc in &mut self.documents {
                        for process in &mut doc.process {
                            if process.state == GcodeJobState::Processing {
                                *process = GcodeJobProgress {
                                    state: GcodeJobState::Error,
                                    message: Some("Processing worker stopped".into()),
                                };
                                failed += 1;
                            }
                        }
                    }
                    if let Some(batch) = &mut self.processing {
                        batch.errors += failed;
                        batch.remaining = 0;
                    }
                    self.finish_processing();
                    return;
                }
            }
        }
    }

    fn cancel_processing(&mut self) {
        if self.processing.take().is_some() {
            self.process_generation += 1;
            for doc in &mut self.documents {
                for process in &mut doc.process {
                    if process.state == GcodeJobState::Processing {
                        *process = GcodeJobProgress::default();
                    }
                }
            }
        }
    }

    fn reset_process_states(&mut self) {
        for doc in &mut self.documents {
            for process in &mut doc.process {
                *process = GcodeJobProgress::default();
            }
        }
    }

    /// Cancel pending G-code work and remove every queue entry.
    pub fn clear_gcode_queue(&mut self) {
        self.cancel_processing();
        self.gcode_loading.cancel();
        self.gcode_queue.clear();
        self.reset_process_states();
    }

    pub(crate) fn delete_gcode_entry(&mut self, index: usize) -> Result<(), String> {
        if index >= self.gcode_queue.entries().len() {
            return Err(format!("G-code entry {index} does not exist"));
        }
        self.cancel_processing();
        if let Some(id) = self.gcode_queue.entry_id(index) {
            self.gcode_loading.cancel_reload(id);
        }
        let result = self.gcode_queue.delete(index);
        if !self.gcode_queue.generation_locked() {
            self.reset_process_states();
        }
        result
    }
}
