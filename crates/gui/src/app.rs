//! Application state and non-UI behavior for plotter-gui: machine
//! connection events, SVG documents, job building and G-code export.
//! Rendering lives in the `panels/` modules, laid out by `shell`.

use std::collections::VecDeque;
use std::path::PathBuf;

use config::logging;
use config::{JobSettings, MachineCaps};
use crossbeam_channel::{unbounded, Receiver, TryRecvError};
use eframe::egui;
use grbl::{Command, Event, LayerJob, MachineHandle, PlotJob};
use svg2gcode::{self, Artwork};

use crate::gcode_queue::{EntryState as GcodeEntryState, GcodeQueue};
use crate::shell::{self, Step};
use crate::standalone::{
    process_job, LayerProcess, ProcessJob, ProcessLayer, ProcessResult, ProcessState,
};
use crate::util::{load_last_dir, state_file, LoadResult};

/// One open SVG file in the session (issue #3).
pub(crate) struct Document {
    pub(crate) path: PathBuf,
    pub(crate) artwork: Option<Artwork>,
    /// Layer selection, parallel to `artwork.layers`.
    pub(crate) layer_enabled: Vec<bool>,
    /// Pen binding per layer, parallel to `artwork.layers`; an index into
    /// `PlotterApp::pens`, or None for "auto" (match by color / layer order).
    pub(crate) layer_pen: Vec<Option<usize>>,
    pub(crate) process: Vec<LayerProcess>,
    pub(crate) loader: Option<Receiver<LoadResult>>,
    /// Whether the document's layer tree is expanded in the Pens & layers panel.
    pub(crate) expanded: bool,
}

/// A physical pen in the pen library (issue #2).
#[derive(Clone)]
pub(crate) struct Pen {
    pub(crate) name: String,
    pub(crate) color: String, // hex
}

/// Info for the pen-change pause dialog.
pub(crate) struct PenChange {
    pub(crate) color: String,
    pub(crate) pen_name: Option<String>,
}

/// Status of one entry in the plot queue (issue #4).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum EntryState {
    Pending,
    Plotting,
    PausedForPen,
    Done,
    Skipped,
}

/// One (document, layer, pen) entry in the plot queue (issue #4).
/// Named `QueueEntry` rather than `PlotJob` to avoid clashing with
/// `grbl::PlotJob` (the G-code bundle sent to the machine).
#[derive(Clone, Debug)]
pub(crate) struct QueueEntry {
    pub(crate) doc: usize,
    pub(crate) layer: usize,
    pub(crate) pen: Option<usize>,
    pub(crate) state: EntryState,
}

/// The plot queue (issue #4): entries across all documents plus the run
/// state. A dedicated struct so the queue can later be serialized and
/// restored between runs (issue #6).
#[derive(Clone, Debug, Default)]
pub(crate) struct PlotQueue {
    pub(crate) entries: Vec<QueueEntry>,
    /// Index of the entry currently being plotted or awaiting a pen change.
    pub(crate) pos: usize,
    /// Whether a queue run is in progress (Plot pressed, not yet finished
    /// or stopped).
    pub(crate) active: bool,
}

impl PlotQueue {
    /// The entry currently being plotted or awaiting a pen change.
    pub(crate) fn current(&self) -> Option<&QueueEntry> {
        self.entries.get(self.pos)
    }

    pub(crate) fn current_mut(&mut self) -> Option<&mut QueueEntry> {
        self.entries.get_mut(self.pos)
    }

    /// Entries finished or skipped.
    pub(crate) fn settled_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| matches!(e.state, EntryState::Done | EntryState::Skipped))
            .count()
    }
}

/// One display row in the Run panel's queue list (issue #4): a queue
/// entry with its document name and layer details resolved.
pub(crate) struct QueueRow {
    pub(crate) index: usize,
    pub(crate) doc_name: String,
    pub(crate) color: String,
    pub(crate) n_paths: usize,
    pub(crate) state: EntryState,
}

/// Normalize a hex color for comparison.
fn norm_hex(s: &str) -> String {
    s.trim_start_matches('#').to_lowercase()
}

impl Document {
    pub(crate) fn name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string())
    }
}

struct ProcessingBatch {
    generation: u64,
    receiver: Receiver<ProcessResult>,
    remaining: usize,
    processed: usize,
    warnings: usize,
    errors: usize,
}

pub struct PlotterApp {
    pub(crate) machine: MachineHandle,
    pub(crate) ports: Vec<(String, String)>,
    pub(crate) port_sel: usize,
    pub(crate) connected: bool,
    pub(crate) plotting: bool,
    pub(crate) paused: bool,
    pub(crate) caps: Option<MachineCaps>,

    /// Open SVG documents; `active` indexes the current SVG document.
    pub(crate) documents: Vec<Document>,
    pub(crate) active: usize,
    /// Reveal fraction for the manual G-code path-coverage slider.
    pub(crate) sim_progress: f64,

    /// The pen library (issue #2).
    pub(crate) pens: Vec<Pen>,

    pub(crate) settings: JobSettings,
    /// Last directory used in a file dialog, persisted across runs.
    pub(crate) last_dir: Option<PathBuf>,

    pub(crate) console: VecDeque<String>,
    logger: logging::PlotLogger,
    pub(crate) progress: (usize, usize),
    pub(crate) status: Option<String>,
    pub(crate) pen_change: Option<PenChange>,
    pub(crate) save_gcode_to: Option<PathBuf>,

    /// The plot queue across all documents (issue #4).
    pub(crate) queue: PlotQueue,
    pub(crate) gcode_queue: GcodeQueue,
    processing: Option<ProcessingBatch>,
    process_generation: u64,
    pub(crate) process_gcode_to: Option<PathBuf>,

    /// Currently selected workflow step in the navigation shell.
    pub(crate) step: Step,
    /// Whether the steps sidebar is collapsed to the icon-only rail.
    pub(crate) steps_collapsed: bool,
}

impl PlotterApp {
    pub fn new() -> Self {
        Self::with_settings(JobSettings::load_or_default())
    }

    pub fn with_settings(settings: JobSettings) -> Self {
        Self {
            machine: MachineHandle::spawn(),
            ports: grbl::list_serial_ports(),
            port_sel: 0,
            connected: false,
            plotting: false,
            paused: false,
            caps: None,
            documents: Vec::new(),
            active: 0,
            sim_progress: 1.0,
            pens: Vec::new(),
            settings,
            last_dir: load_last_dir(),
            console: VecDeque::new(),
            logger: logging::PlotLogger::default(),
            progress: (0, 1),
            status: None,
            pen_change: None,
            save_gcode_to: None,
            queue: PlotQueue::default(),
            gcode_queue: GcodeQueue::default(),
            processing: None,
            process_generation: 0,
            process_gcode_to: None,
            step: Step::Documents,
            steps_collapsed: false,
        }
    }

    pub fn load_gcode(&mut self, path: PathBuf) -> Result<(), String> {
        let width = self.settings.machine_width_mm;
        let height = self.settings.machine_height_mm;
        self.gcode_queue.load(&path, width, height)
    }

    pub fn load_gcode_files(&mut self, mut paths: Vec<PathBuf>) -> Result<(), String> {
        paths.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
        for path in paths {
            self.load_gcode(path)?;
        }
        Ok(())
    }

    pub(crate) fn process_layers(&self) -> Vec<ProcessLayer> {
        let mut layers = Vec::new();
        for (doc_index, doc) in self.documents.iter().enumerate() {
            let Some(artwork) = &doc.artwork else {
                continue;
            };
            for (layer_index, _) in artwork.layers.iter().enumerate() {
                if !doc.layer_enabled.get(layer_index).copied().unwrap_or(false) {
                    continue;
                }
                layers.push(ProcessLayer {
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
            return Err("Standalone processing is already running".into());
        }
        if self.gcode_queue.generation_locked() {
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
            jobs.push(ProcessJob {
                generation,
                doc: row.doc,
                layer: row.layer,
                path: directory.join(svg2gcode::standalone_filename(
                    index + 1,
                    &doc.path,
                    &layer.color,
                )),
                artwork_layer: layer.clone(),
                settings: self.settings.clone(),
                metadata: svg2gcode::StandaloneMetadata {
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
                *process = LayerProcess {
                    state: ProcessState::Processing,
                    message: None,
                };
            }
        }

        let (sender, receiver) = unbounded();
        self.processing = Some(ProcessingBatch {
            generation,
            receiver,
            remaining: jobs.len(),
            processed: 0,
            warnings: 0,
            errors: 0,
        });
        std::thread::spawn(move || {
            for job in jobs {
                if sender.send(process_job(job)).is_err() {
                    break;
                }
            }
        });
        Ok(())
    }

    fn complete_process(&mut self, result: &ProcessResult) -> ProcessState {
        let (state, message) = match &result.result {
            Err(error) => (ProcessState::Error, error.clone()),
            Ok(path) => match self.load_gcode(path.clone()) {
                Err(error) => (ProcessState::Error, error),
                Ok(()) => {
                    let entry = self
                        .gcode_queue
                        .entries()
                        .last()
                        .expect("successful load appends an entry");
                    let state = match entry.state {
                        GcodeEntryState::Ready => ProcessState::Processed,
                        GcodeEntryState::Warning => ProcessState::Warning,
                        GcodeEntryState::Error => ProcessState::Error,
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
                        path.display().to_string()
                    } else {
                        messages.join("; ")
                    };
                    (state, message)
                }
            },
        };
        if let Some(process) = self
            .documents
            .get_mut(result.doc)
            .and_then(|doc| doc.process.get_mut(result.layer))
        {
            *process = LayerProcess {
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
                    let state = self.complete_process(&result);
                    let finished = {
                        let Some(batch) = &mut self.processing else {
                            return;
                        };
                        match state {
                            ProcessState::Processed => batch.processed += 1,
                            ProcessState::Warning => batch.warnings += 1,
                            ProcessState::Error => batch.errors += 1,
                            ProcessState::Unprocessed | ProcessState::Processing => {}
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
                            if process.state == ProcessState::Processing {
                                *process = LayerProcess {
                                    state: ProcessState::Error,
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
                    if process.state == ProcessState::Processing {
                        *process = LayerProcess::default();
                    }
                }
            }
        }
    }

    fn reset_process_states(&mut self) {
        for doc in &mut self.documents {
            for process in &mut doc.process {
                *process = LayerProcess::default();
            }
        }
    }

    pub(crate) fn clear_gcode_queue(&mut self) {
        self.cancel_processing();
        self.gcode_queue.clear();
        self.reset_process_states();
    }

    pub(crate) fn delete_gcode_entry(&mut self, index: usize) -> Result<(), String> {
        if index >= self.gcode_queue.entries().len() {
            return Err(format!("G-code entry {index} does not exist"));
        }
        self.cancel_processing();
        let result = self.gcode_queue.delete(index);
        if !self.gcode_queue.generation_locked() {
            self.reset_process_states();
        }
        result
    }

    pub fn gcode_queue(&self) -> &GcodeQueue {
        &self.gcode_queue
    }

    pub fn generation_locked(&self) -> bool {
        self.processing.is_some() || self.gcode_queue.generation_locked()
    }

    pub fn start_logging(&mut self) {
        self.start_logging_with_clock(logging::system_now);
    }

    pub fn start_logging_with_clock(&mut self, clock: logging::Clock) {
        self.logger = logging::PlotLogger::with_clock(&self.settings, clock);
    }

    /// A file dialog that starts in the last-used directory (if known).
    pub(crate) fn file_dialog(&self) -> rfd::FileDialog {
        let dlg = rfd::FileDialog::new();
        match &self.last_dir {
            Some(dir) => dlg.set_directory(dir),
            None => dlg,
        }
    }

    /// Remember the directory of a chosen path, persisted across runs.
    pub(crate) fn remember_dir(&mut self, path: &std::path::Path) {
        if let Some(dir) = path.parent().filter(|d| d.is_dir()) {
            self.remember_folder(dir);
        }
    }

    pub(crate) fn remember_folder(&mut self, directory: &std::path::Path) {
        if !directory.is_dir() {
            return;
        }
        self.last_dir = Some(directory.to_path_buf());
        if let Some(state) = state_file() {
            if let Some(parent) = state.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(&state, directory.to_string_lossy().as_bytes());
        }
    }

    pub(crate) fn log(&mut self, text: impl Into<String>) {
        let text = text.into();
        let entry = self.logger.entry(&text);
        println!("{entry}");
        if let Err(error) = self.logger.write(&entry) {
            eprintln!("Failed to write log entry: {error}");
        }
        self.console.push_back(entry);
        while self.console.len() > 1000 {
            self.console.pop_front();
        }
    }

    pub fn on_event(&mut self, ev: Event) {
        match ev {
            Event::Connected { port, banner } => {
                self.connected = true;
                self.log(format!("Connected to {port}"));
                self.log(banner);
                self.machine.send(Command::QuerySettings);
            }
            Event::ConnectionFailed(e) => {
                self.connected = false;
                self.log(format!("Connection failed: {e}"));
            }
            Event::Disconnected => {
                self.connected = false;
                self.plotting = false;
                self.log("Disconnected.");
            }
            Event::Settings(caps) => {
                self.log(format!(
                    "Firmware limits: max rate X={} Y={} mm/min, accel X={} Y={} mm/s^2, homing {}",
                    svg2gcode::fmt_num(caps.max_feed_x),
                    svg2gcode::fmt_num(caps.max_feed_y),
                    svg2gcode::fmt_num(caps.accel_x),
                    svg2gcode::fmt_num(caps.accel_y),
                    if caps.homing_enabled { "on" } else { "off" },
                ));
                let cap = caps.feed_cap();
                if cap > 0.0 && cap < self.settings.draw_feed {
                    self.log(format!(
                        "NOTE: firmware caps feed at {} mm/min; your draw feed will be limited.",
                        svg2gcode::fmt_num(cap)
                    ));
                }
                self.caps = Some(caps);
                // Home if the firmware supports it; otherwise set the
                // origin at the current carriage position.
                if caps.homing_enabled {
                    self.log("Homing ($H)... the carriage will move.");
                    self.machine
                        .send(Command::SendLines(vec!["$X".into(), "$H".into()]));
                } else {
                    self.log("Homing is disabled ($22=0); using the current position as origin.");
                    self.machine.send(Command::SendLines(vec![
                        "$X".into(),
                        "G92 X0 Y0".into(),
                        "G90".into(),
                    ]));
                }
            }
            Event::Status(st) => self.status = Some(st.state),
            Event::JobStarted { total_lines } => {
                self.plotting = true;
                self.paused = false;
                self.progress = (0, total_lines);
            }
            Event::LayerStarted { index: _, color } => {
                self.log(format!(">> plotting: {}", color));
                if self.queue.active {
                    if let Some(entry) = self.queue.current_mut() {
                        entry.state = EntryState::Plotting;
                    }
                }
            }
            Event::PenChange { index: _, color } => {
                let pen_name = if self.queue.active {
                    self.queue
                        .current()
                        .and_then(|e| e.pen)
                        .and_then(|pi| self.pens.get(pi))
                        .map(|p| p.name.clone())
                } else {
                    None
                };
                if self.queue.active {
                    if let Some(entry) = self.queue.current_mut() {
                        entry.state = EntryState::PausedForPen;
                    }
                }
                self.pen_change = Some(PenChange { color, pen_name });
            }
            Event::Progress { done, total } => self.progress = (done, total),
            Event::Paused => self.paused = true,
            Event::Resumed => self.paused = false,
            Event::JobEnded { ok, message } => {
                self.plotting = false;
                self.paused = false;
                self.pen_change = None;
                self.log(format!(
                    ">> job ended ({}): {}",
                    if ok { "ok" } else { "stopped" },
                    message
                ));
                if self.queue.active {
                    if ok {
                        if let Some(entry) = self.queue.current_mut() {
                            entry.state = EntryState::Done;
                        }
                        self.queue.pos += 1;
                        self.send_next_queue_entry();
                    } else {
                        self.stop_queue();
                    }
                }
            }
            Event::CommandDone => {}
            Event::Log(text) => self.log(text),
        }
    }

    // ---- SVG documents ----

    pub(crate) fn active_document(&self) -> Option<&Document> {
        self.documents.get(self.active)
    }

    pub fn has_artwork(&self) -> bool {
        self.active_document().is_some_and(|d| d.artwork.is_some())
    }

    fn spawn_loader(&mut self, path: &std::path::Path) -> Receiver<LoadResult> {
        let flatness = self.settings.flatness_mm;
        let (tx, rx) = unbounded();
        self.log(format!(
            "Loading {} (quality {} mm)...",
            path.display(),
            svg2gcode::fmt_num(flatness)
        ));
        let thread_path = path.to_path_buf();
        std::thread::spawn(move || {
            let result = match svg2gcode::load_svg(&thread_path, flatness) {
                Ok(art) => LoadResult::Loaded(art),
                Err(e) => LoadResult::Failed(format!("{e:#}")),
            };
            let _ = tx.send(result);
        });
        rx
    }

    /// Open an SVG as a new document in the session and make it active.
    pub fn open_svg(&mut self, path: PathBuf) {
        let rx = self.spawn_loader(&path);
        self.documents.push(Document {
            path,
            artwork: None,
            layer_enabled: Vec::new(),
            layer_pen: Vec::new(),
            process: Vec::new(),
            loader: Some(rx),
            expanded: true,
        });
        self.active = self.documents.len() - 1;
    }

    /// Re-parse a document's SVG from disk (e.g. after editing the source
    /// file in external software). Keeps the old artwork until the new
    /// one loads successfully.
    pub(crate) fn reload_document(&mut self, index: usize) {
        let Some(path) = self.documents.get(index).map(|d| d.path.clone()) else {
            return;
        };
        let rx = self.spawn_loader(&path);
        if let Some(doc) = self.documents.get_mut(index) {
            doc.loader = Some(rx);
        }
    }

    /// Close a document, keeping the active document stable when possible.
    pub(crate) fn close_document(&mut self, index: usize) {
        if index >= self.documents.len() || self.processing.is_some() {
            return;
        }
        let doc = self.documents.remove(index);
        self.log(format!("Closed {}", doc.path.display()));
        if self.active > index {
            self.active -= 1;
        }
        if self.active >= self.documents.len() {
            self.active = self.documents.len().saturating_sub(1);
        }
    }

    pub fn poll_loader(&mut self) {
        let pens = self.pens.clone();
        let mut logs = Vec::new();
        for doc in &mut self.documents {
            let Some(rx) = &doc.loader else { continue };
            let Ok(result) = rx.try_recv() else { continue };
            doc.loader = None;
            match result {
                LoadResult::Loaded(art) => {
                    let n_colors = art.layers.len();
                    let n_paths = art.total_polylines();
                    doc.layer_enabled = art.layers.iter().map(|_| true).collect();
                    // Default pen binding: match the layer color to a pen color.
                    doc.layer_pen = art
                        .layers
                        .iter()
                        .map(|l| {
                            pens.iter()
                                .position(|p| norm_hex(&p.color) == norm_hex(&l.color))
                        })
                        .collect();
                    doc.process = art.layers.iter().map(|_| LayerProcess::default()).collect();
                    doc.artwork = Some(art);
                    logs.push(format!(
                        "Loaded {} ({} color(s), {} path(s)).",
                        doc.name(),
                        n_colors,
                        n_paths
                    ));
                }
                LoadResult::Failed(e) => {
                    logs.push(format!("Could not load {}: {e}", doc.path.display()));
                }
            }
        }
        for msg in logs {
            self.log(msg);
        }
    }

    /// Enabled layer indices of the active document, in plot order:
    /// layers bound to a pen come first, ordered by pen (then layer);
    /// unbound layers follow in layer order.
    pub(crate) fn selected_layers(&self) -> Vec<usize> {
        let Some(doc) = self.active_document() else {
            return Vec::new();
        };
        let mut v: Vec<usize> = doc
            .layer_enabled
            .iter()
            .enumerate()
            .filter(|(_, enabled)| **enabled)
            .map(|(i, _)| i)
            .collect();
        v.sort_by_key(|&i| {
            (
                doc.layer_pen
                    .get(i)
                    .copied()
                    .flatten()
                    .unwrap_or(usize::MAX),
                i,
            )
        });
        v
    }

    /// Remove a pen from the library and fix up all layer bindings.
    pub(crate) fn remove_pen(&mut self, pen_i: usize) {
        if pen_i >= self.pens.len() {
            return;
        }
        self.pens.remove(pen_i);
        for doc in &mut self.documents {
            for lp in &mut doc.layer_pen {
                match *lp {
                    Some(p) if p == pen_i => *lp = None,
                    Some(p) if p > pen_i => *lp = Some(p - 1),
                    _ => {}
                }
            }
        }
    }

    /// Build the plot queue from all open documents' enabled layers
    /// (issue #4). Entries are sorted by pen binding (pen-bound layers
    /// first, ordered by pen index), then by document and layer order.
    pub(crate) fn build_queue(&self) -> Vec<QueueEntry> {
        let mut entries = Vec::new();
        for (di, doc) in self.documents.iter().enumerate() {
            let Some(art) = &doc.artwork else { continue };
            for (li, _layer) in art.layers.iter().enumerate() {
                if !doc.layer_enabled.get(li).copied().unwrap_or(false) {
                    continue;
                }
                let pen = doc.layer_pen.get(li).copied().flatten();
                entries.push(QueueEntry {
                    doc: di,
                    layer: li,
                    pen,
                    state: EntryState::Pending,
                });
            }
        }
        entries.sort_by_key(|e| (e.pen.unwrap_or(usize::MAX), e.doc, e.layer));
        entries
    }

    /// Build a single-layer PlotJob for one queue entry.
    pub fn build_layer_job(&self, doc_i: usize, layer_i: usize) -> Option<PlotJob> {
        let doc = self.documents.get(doc_i)?;
        let art = doc.artwork.as_ref()?;
        let layer = art.layers.get(layer_i)?;
        let s = &self.settings;
        Some(PlotJob {
            layers: vec![LayerJob {
                color: layer.color.clone(),
                gcode: svg2gcode::generate_layer_gcode(layer, s),
            }],
            header: svg2gcode::header_gcode(s),
            footer: svg2gcode::footer_gcode(s),
            park_xy: s.park_position(),
            pen_up_z: s.pen_up_z,
            z_feed: s.z_feed,
        })
    }

    /// Send the next pending queue entry to the machine. Skips entries
    /// marked Skipped. When the queue is exhausted, marks the run inactive.
    pub(crate) fn send_next_queue_entry(&mut self) {
        while self.queue.pos < self.queue.entries.len() {
            if self.queue.entries[self.queue.pos].state != EntryState::Pending {
                self.queue.pos += 1;
                continue;
            }
            let (doc, layer) = {
                let e = &self.queue.entries[self.queue.pos];
                (e.doc, e.layer)
            };
            if let Some(job) = self.build_layer_job(doc, layer) {
                self.queue.entries[self.queue.pos].state = EntryState::Plotting;
                let n = job.total_lines();
                self.log(format!(
                    "Queue [{}/{}]: doc {} layer {} ({} lines).",
                    self.queue.pos + 1,
                    self.queue.entries.len(),
                    doc,
                    layer,
                    n
                ));
                self.machine.send(Command::SendJob(job));
            } else {
                self.queue.entries[self.queue.pos].state = EntryState::Skipped;
                self.queue.pos += 1;
                continue;
            }
            return;
        }
        self.queue.active = false;
        self.plotting = false;
        self.log("Queue complete.");
    }

    /// Build the queue from all documents and start plotting (issue #4).
    pub fn start_queue(&mut self) {
        self.queue = PlotQueue {
            entries: self.build_queue(),
            pos: 0,
            active: true,
        };
        if self.queue.entries.is_empty() {
            self.queue.active = false;
            self.log("No layers ticked -- nothing to plot.");
            return;
        }
        self.log(format!(
            "Starting queue: {} entr{}.",
            self.queue.entries.len(),
            if self.queue.entries.len() == 1 {
                "y"
            } else {
                "ies"
            }
        ));
        self.send_next_queue_entry();
    }

    /// Mark a pending queue entry as skipped (issue #4).
    pub(crate) fn skip_queue_entry(&mut self, idx: usize) {
        if let Some(entry) = self.queue.entries.get_mut(idx) {
            if entry.state == EntryState::Pending {
                entry.state = EntryState::Skipped;
            }
        }
    }

    /// Abort the queue run: clear active flag, leave remaining entries
    /// as Pending so they can be re-plotted later (issue #4).
    pub(crate) fn stop_queue(&mut self) {
        self.queue.active = false;
        self.plotting = false;
        self.paused = false;
        self.pen_change = None;
        self.log("Queue stopped.");
    }

    /// Display rows for the Run panel's queue list (issue #4). While a
    /// run is active these reflect the live queue; otherwise they preview
    /// what `build_queue` would plot.
    pub(crate) fn queue_rows(&self) -> Vec<QueueRow> {
        let preview;
        let entries: &[QueueEntry] = if self.queue.active {
            &self.queue.entries
        } else {
            preview = self.build_queue();
            &preview
        };
        entries
            .iter()
            .enumerate()
            .filter_map(|(index, e)| {
                let doc = self.documents.get(e.doc)?;
                let art = doc.artwork.as_ref()?;
                let layer = art.layers.get(e.layer)?;
                Some(QueueRow {
                    index,
                    doc_name: doc.name(),
                    color: layer.color.clone(),
                    n_paths: layer.polylines.len(),
                    state: e.state,
                })
            })
            .collect()
    }

    pub(crate) fn save_gcode(&self, path: &std::path::Path) -> anyhow::Result<usize> {
        let doc = self
            .active_document()
            .ok_or_else(|| anyhow::anyhow!("no document"))?;
        let art = doc
            .artwork
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("no artwork"))?;
        let s = &self.settings;
        let mut lines = vec!["; plotter-gui export".to_string()];
        lines.extend(svg2gcode::export_header_gcode(s));
        for (i, &idx) in self.selected_layers().iter().enumerate() {
            let layer = &art.layers[idx];
            lines.push(format!("; ---- layer {}: {} ----", i + 1, layer.color));
            if i > 0 {
                lines.push(svg2gcode::park_move_gcode(s));
                lines.push("M0 ; pen change -- press cycle start to resume".into());
            }
            lines.extend(svg2gcode::generate_layer_gcode(layer, s));
        }
        lines.extend(svg2gcode::footer_gcode(s));
        std::fs::write(path, lines.join("\n") + "\n")?;
        Ok(lines.len())
    }
}

impl Default for PlotterApp {
    fn default() -> Self {
        Self::new()
    }
}

impl eframe::App for PlotterApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(ev) = self.machine.events.try_recv() {
            self.on_event(ev);
        }
        self.poll_loader();
        self.poll_processing();

        shell::ui(self, ctx);
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::Point;
    use svg2gcode::ColorLayer;

    /// Spec for a mock document: (layer_colors, layer_enabled, layer_pen_bindings).
    type DocSpec = (Vec<&'static str>, Vec<bool>, Vec<Option<usize>>);

    /// Build a PlotterApp with mock documents.
    fn app_with_docs(docs: Vec<DocSpec>) -> PlotterApp {
        let mut app = PlotterApp::new();
        for (colors, enabled, pens) in docs {
            let layers: Vec<ColorLayer> = colors
                .iter()
                .map(|c| ColorLayer {
                    color: c.to_string(),
                    polylines: vec![vec![Point::new(0.0, 0.0), Point::new(1.0, 1.0)]],
                })
                .collect();
            let art = Artwork {
                layers,
                min_x: 0.0,
                min_y: 0.0,
                max_x: 10.0,
                max_y: 10.0,
                page_x: 0.0,
                page_y: 0.0,
                page_w: 10.0,
                page_h: 10.0,
            };
            let process = art.layers.iter().map(|_| LayerProcess::default()).collect();
            app.documents.push(Document {
                path: PathBuf::from("test.svg"),
                artwork: Some(art),
                layer_enabled: enabled,
                layer_pen: pens,
                process,
                loader: None,
                expanded: true,
            });
        }
        app
    }

    #[test]
    fn log_adds_rfc3339_timestamp() {
        let mut app = PlotterApp::new();
        app.log("hello");

        let entry = app.console.back().expect("log entry");
        let (timestamp, message) = entry
            .strip_prefix('[')
            .and_then(|entry| entry.split_once("] "))
            .expect("timestamped log entry");
        assert_eq!(message, "hello");
        timestamp
            .parse::<config::logging::Timestamp>()
            .expect("RFC 3339 timestamp");
    }

    #[test]
    fn build_queue_includes_all_enabled_layers_from_all_docs() {
        let app = app_with_docs(vec![
            (
                vec!["#ff0000", "#00ff00"],
                vec![true, true],
                vec![None, None],
            ),
            (vec!["#0000ff"], vec![true], vec![None]),
        ]);
        let queue = app.build_queue();
        assert_eq!(queue.len(), 3);
        assert!(queue.iter().all(|e| e.state == EntryState::Pending));
    }

    #[test]
    fn build_queue_excludes_disabled_layers() {
        let app = app_with_docs(vec![(
            vec!["#ff0000", "#00ff00", "#0000ff"],
            vec![true, false, true],
            vec![None, None, None],
        )]);
        let queue = app.build_queue();
        assert_eq!(queue.len(), 2);
        assert_eq!(queue[0].layer, 0);
        assert_eq!(queue[1].layer, 2);
    }

    #[test]
    fn build_queue_sorts_by_pen_then_doc_then_layer() {
        let mut app = app_with_docs(vec![
            (
                vec!["#ff0000", "#00ff00"],
                vec![true, true],
                vec![Some(1), Some(0)],
            ),
            (vec!["#0000ff"], vec![true], vec![Some(0)]),
        ]);
        app.pens = vec![
            Pen {
                name: "Pen A".into(),
                color: "#00ff00".into(),
            },
            Pen {
                name: "Pen B".into(),
                color: "#ff0000".into(),
            },
        ];
        let queue = app.build_queue();
        assert_eq!(queue.len(), 3);
        // Pen 0 entries first (doc 0 layer 1, then doc 1 layer 0),
        // then pen 1 (doc 0 layer 0).
        assert_eq!(queue[0].pen, Some(0));
        assert_eq!(queue[0].doc, 0);
        assert_eq!(queue[0].layer, 1);
        assert_eq!(queue[1].pen, Some(0));
        assert_eq!(queue[1].doc, 1);
        assert_eq!(queue[1].layer, 0);
        assert_eq!(queue[2].pen, Some(1));
        assert_eq!(queue[2].doc, 0);
        assert_eq!(queue[2].layer, 0);
    }

    #[test]
    fn build_queue_unbound_layers_go_last() {
        let mut app = app_with_docs(vec![(
            vec!["#ff0000", "#00ff00"],
            vec![true, true],
            vec![None, Some(0)],
        )]);
        app.pens = vec![Pen {
            name: "Pen A".into(),
            color: "#00ff00".into(),
        }];
        let queue = app.build_queue();
        assert_eq!(queue.len(), 2);
        // Pen-bound layer first, unbound second.
        assert_eq!(queue[0].pen, Some(0));
        assert_eq!(queue[0].layer, 1);
        assert_eq!(queue[1].pen, None);
        assert_eq!(queue[1].layer, 0);
    }

    #[test]
    fn start_queue_sets_first_entry_plotting() {
        let mut app = app_with_docs(vec![(
            vec!["#ff0000", "#00ff00"],
            vec![true, true],
            vec![None, None],
        )]);
        app.start_queue();
        assert!(app.queue.active);
        assert_eq!(app.queue.entries.len(), 2);
        assert_eq!(app.queue.entries[0].state, EntryState::Plotting);
        assert_eq!(app.queue.entries[1].state, EntryState::Pending);
        assert_eq!(app.queue.pos, 0);
    }

    #[test]
    fn start_queue_with_no_enabled_layers_does_nothing() {
        let mut app = app_with_docs(vec![(vec!["#ff0000"], vec![false], vec![None])]);
        app.start_queue();
        assert!(!app.queue.active);
        assert!(app.queue.entries.is_empty());
    }

    #[test]
    fn pen_change_marks_entry_paused_for_pen() {
        let mut app = app_with_docs(vec![(vec!["#ff0000"], vec![true], vec![None])]);
        app.start_queue();
        app.on_event(Event::PenChange {
            index: 0,
            color: "#ff0000".into(),
        });
        assert_eq!(app.queue.entries[0].state, EntryState::PausedForPen);
        assert!(app.pen_change.is_some());
    }

    #[test]
    fn layer_started_marks_entry_plotting() {
        let mut app = app_with_docs(vec![(vec!["#ff0000"], vec![true], vec![None])]);
        app.start_queue();
        app.on_event(Event::PenChange {
            index: 0,
            color: "#ff0000".into(),
        });
        assert_eq!(app.queue.entries[0].state, EntryState::PausedForPen);
        app.on_event(Event::LayerStarted {
            index: 0,
            color: "#ff0000".into(),
        });
        assert_eq!(app.queue.entries[0].state, EntryState::Plotting);
    }

    #[test]
    fn job_ended_ok_advances_queue() {
        let mut app = app_with_docs(vec![(
            vec!["#ff0000", "#00ff00"],
            vec![true, true],
            vec![None, None],
        )]);
        app.start_queue();
        assert_eq!(app.queue.entries[0].state, EntryState::Plotting);

        app.on_event(Event::JobEnded {
            ok: true,
            message: "done".into(),
        });

        assert_eq!(app.queue.entries[0].state, EntryState::Done);
        assert_eq!(app.queue.entries[1].state, EntryState::Plotting);
        assert_eq!(app.queue.pos, 1);
        assert!(app.queue.active);
    }

    #[test]
    fn job_ended_ok_on_last_entry_completes_queue() {
        let mut app = app_with_docs(vec![(vec!["#ff0000"], vec![true], vec![None])]);
        app.start_queue();
        app.on_event(Event::JobEnded {
            ok: true,
            message: "done".into(),
        });
        assert_eq!(app.queue.entries[0].state, EntryState::Done);
        assert!(!app.queue.active);
    }

    #[test]
    fn job_ended_error_stops_queue() {
        let mut app = app_with_docs(vec![(
            vec!["#ff0000", "#00ff00"],
            vec![true, true],
            vec![None, None],
        )]);
        app.start_queue();
        app.on_event(Event::JobEnded {
            ok: false,
            message: "aborted".into(),
        });
        assert!(!app.queue.active);
        assert!(!app.plotting);
    }

    #[test]
    fn skip_pending_entry_marks_skipped() {
        let mut app = app_with_docs(vec![(
            vec!["#ff0000", "#00ff00"],
            vec![true, true],
            vec![None, None],
        )]);
        app.start_queue();
        app.skip_queue_entry(1);
        assert_eq!(app.queue.entries[1].state, EntryState::Skipped);
        // First entry still plotting.
        assert_eq!(app.queue.entries[0].state, EntryState::Plotting);
    }

    #[test]
    fn skip_does_not_affect_non_pending_entries() {
        let mut app = app_with_docs(vec![(
            vec!["#ff0000", "#00ff00"],
            vec![true, true],
            vec![None, None],
        )]);
        app.start_queue();
        // Entry 0 is Plotting, not Pending — skip should be a no-op.
        app.skip_queue_entry(0);
        assert_eq!(app.queue.entries[0].state, EntryState::Plotting);
    }

    #[test]
    fn skipped_entries_are_not_sent() {
        let mut app = app_with_docs(vec![(
            vec!["#ff0000", "#00ff00", "#0000ff"],
            vec![true, true, true],
            vec![None, None, None],
        )]);
        app.start_queue();
        // Skip entry 1 (second layer).
        app.skip_queue_entry(1);

        // Finish entry 0.
        app.on_event(Event::JobEnded {
            ok: true,
            message: "done".into(),
        });

        // Entry 1 was skipped, so entry 2 should now be plotting.
        assert_eq!(app.queue.entries[0].state, EntryState::Done);
        assert_eq!(app.queue.entries[1].state, EntryState::Skipped);
        assert_eq!(app.queue.entries[2].state, EntryState::Plotting);
        assert_eq!(app.queue.pos, 2);
    }

    #[test]
    fn stop_queue_clears_active_flag() {
        let mut app = app_with_docs(vec![(
            vec!["#ff0000", "#00ff00"],
            vec![true, true],
            vec![None, None],
        )]);
        app.start_queue();
        assert!(app.queue.active);
        app.stop_queue();
        assert!(!app.queue.active);
        assert!(!app.plotting);
        assert!(app.pen_change.is_none());
    }

    #[test]
    fn build_layer_job_produces_single_layer_job() {
        let app = app_with_docs(vec![(
            vec!["#ff0000", "#00ff00"],
            vec![true, true],
            vec![None, None],
        )]);
        let job = app.build_layer_job(0, 0).expect("job should build");
        assert_eq!(job.layers.len(), 1);
        assert_eq!(job.layers[0].color, "#ff0000");
        assert!(!job.layers[0].gcode.is_empty());
    }

    #[test]
    fn build_layer_job_returns_none_for_invalid_indices() {
        let app = app_with_docs(vec![(vec!["#ff0000"], vec![true], vec![None])]);
        assert!(app.build_layer_job(99, 0).is_none());
        assert!(app.build_layer_job(0, 99).is_none());
    }

    #[test]
    fn close_document_is_blocked_during_standalone_processing() {
        let mut app = app_with_docs(vec![(vec!["#ff0000"], vec![true], vec![None])]);
        let (_sender, receiver) = unbounded();
        app.processing = Some(ProcessingBatch {
            generation: 1,
            receiver,
            remaining: 1,
            processed: 0,
            warnings: 0,
            errors: 0,
        });

        app.close_document(0);

        assert_eq!(app.documents.len(), 1);
    }
}
