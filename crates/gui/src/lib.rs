//! Library target for the plotter GUI, exposed so integration tests
//! (egui_kittest) can drive the app headlessly.

/// Application state and machine coordination.
pub mod app;
/// Background generation and validation of per-layer G-code jobs.
pub mod gcode_jobs;
mod gcode_loading;
mod gcode_preview;
/// Validated G-code entries and their preview selection.
pub mod gcode_queue;
/// Egui workflow panels.
pub mod panels;
/// Pen library persistence.
pub mod pen_library;
/// Application workflow shell.
pub mod shell;
/// Shared visual theme.
pub mod theme;
/// Shared application utilities.
pub mod util;
