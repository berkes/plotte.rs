//! Library target for the plotter GUI, exposed so integration tests
//! (egui_kittest) can drive the app headlessly.

pub mod app;
pub mod gcode_jobs;
mod gcode_loading;
mod gcode_preview;
pub mod gcode_queue;
pub mod panels;
pub mod pen_library;
pub mod shell;
pub mod theme;
pub mod util;
