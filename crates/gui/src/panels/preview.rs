//! Canonical G-code preview with raw machine coordinates,
//! bed warnings, dimensions, selectable flat thumbnails and manual path coverage.

use config::JobSettings;
use eframe::egui;

use crate::app::PlotterApp;
use crate::gcode_preview::{PreviewPreparation, PreviewSettings};
use crate::gcode_queue::GcodeEntry;

/// Width of the miniature column on the right edge of the preview.
const THUMB_W: f32 = 110.0;
/// Height of a G-code entry thumbnail.
const THUMB_H_DOC: f32 = 130.0;

pub(crate) fn ui(app: &mut PlotterApp, ui: &mut egui::Ui) {
    if app.gcode_queue.entries().is_empty() {
        ui.centered_and_justified(|ui| ui.label("Open G-code to see the preview."));
        return;
    }
    gcode_ui(app, ui);
}

fn gcode_ui(app: &mut PlotterApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label("Path coverage");
        ui.add_sized(
            [160.0, 22.0],
            egui::Slider::new(&mut app.sim_progress, 0.0..=1.0)
                .show_value(false)
                .clamping(egui::SliderClamping::Always),
        );
        ui.label(format!("{}%", (app.sim_progress * 100.0).round() as i64));
    });
    let settings = app.settings.clone();
    let rect = ui.available_rect_before_wrap();
    let thumb_rect = egui::Rect::from_min_size(
        egui::pos2(rect.right() - THUMB_W, rect.top()),
        egui::vec2(THUMB_W, rect.height()),
    );
    let canvas_rect =
        egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() - THUMB_W, rect.height()));
    let mut canvas = ui.new_child(egui::UiBuilder::new().max_rect(canvas_rect));
    gcode_canvas_ui(app, &settings, &mut canvas);
    let mut thumbs = ui.new_child(egui::UiBuilder::new().max_rect(thumb_rect));
    gcode_thumbs_ui(app, &settings, &mut thumbs);
}

fn gcode_canvas_ui(app: &mut PlotterApp, settings: &JobSettings, ui: &mut egui::Ui) {
    let Some(index) = app.gcode_queue.active_index() else {
        return;
    };
    let rect = egui::Rect::from_min_size(ui.cursor().left_top(), ui.available_size());
    let coverage = app.sim_progress;
    let Some((entry, prepared)) = app.gcode_queue.prepared(index, settings) else {
        return;
    };
    paint_gcode(
        &ui.painter_at(rect),
        rect,
        entry,
        prepared,
        true,
        24.0,
        Some(coverage),
    );
}

fn gcode_thumbs_ui(app: &mut PlotterApp, settings: &JobSettings, ui: &mut egui::Ui) {
    let active = app.gcode_queue.active_index();
    let mut selected = None;
    egui::ScrollArea::vertical()
        .id_salt("gcode_preview_thumbnails")
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for index in 0..app.gcode_queue.entries().len() {
                let is_active = active == Some(index);
                let Some((entry, prepared)) = app.gcode_queue.prepared(index, settings) else {
                    continue;
                };
                if gcode_thumbnail(ui, entry, prepared, is_active, THUMB_W - 8.0, THUMB_H_DOC)
                    .clicked()
                {
                    selected = Some(index);
                }
                if ui
                    .selectable_label(is_active, egui::RichText::new(&entry.name).small())
                    .clicked()
                {
                    selected = Some(index);
                }
                ui.add_space(6.0);
            }
        });
    if let Some(index) = selected {
        if let Err(error) = app.gcode_queue.select(index) {
            app.log(format!("Could not select G-code entry: {error}"));
        }
    }
}

fn gcode_thumbnail(
    ui: &mut egui::Ui,
    entry: &GcodeEntry,
    prepared: &PreviewPreparation,
    active: bool,
    w: f32,
    h: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
    paint_gcode(&painter, rect, entry, prepared, false, 4.0, None);
    if active {
        painter.rect_stroke(
            rect,
            4.0,
            egui::Stroke::new(2.0_f32, ui.visuals().selection.stroke.color),
            egui::StrokeKind::Middle,
        );
    }
    response
}

#[derive(Clone, Copy)]
enum PenState {
    Up,
    Down,
    Unknown,
}

fn pen_state(z: f64, settings: &PreviewSettings) -> PenState {
    const DELTA: f64 = 5.0;

    let up = (z - settings.pen_up_z).abs();
    let down = (z - settings.pen_down_z).abs();
    match (up <= DELTA, down <= DELTA) {
        (true, true) if up <= down => PenState::Up,
        (true, true) => PenState::Down,
        (true, false) => PenState::Up,
        (false, true) => PenState::Down,
        (false, false) => PenState::Unknown,
    }
}

fn paint_gcode(
    painter: &egui::Painter,
    rect: egui::Rect,
    entry: &GcodeEntry,
    prepared: &PreviewPreparation,
    show_dimensions: bool,
    pad: f64,
    coverage: Option<f64>,
) {
    let bed_w = prepared.settings.machine_width;
    let bed_h = prepared.settings.machine_height;
    let origin_unknown = prepared.origin_unknown;
    let bounds = prepared.drawing_bounds;
    let min_x = prepared.min_x;
    let max_x = prepared.max_x;
    let min_y = prepared.min_y;
    let max_y = prepared.max_y;

    let size = rect.size();
    let panel_origin = rect.min;
    let world_w = (max_x - min_x).max(1e-6);
    let world_h = (max_y - min_y).max(1e-6);
    let scale = (((size.x as f64 - 2.0 * pad) / world_w)
        .min((size.y as f64 - 2.0 * pad) / world_h))
    .max(1e-6);
    let offset_x = panel_origin.x as f64 + (size.x as f64 - world_w * scale) / 2.0;
    let offset_y = panel_origin.y as f64 + (size.y as f64 - world_h * scale) / 2.0;
    let to_screen = |x: f64, y: f64| {
        egui::pos2(
            (offset_x + (x - min_x) * scale) as f32,
            (offset_y + (max_y - y) * scale) as f32,
        )
    };

    if !origin_unknown {
        painter.rect_filled(
            egui::Rect::from_two_pos(to_screen(0.0, 0.0), to_screen(bed_w, -bed_h)),
            1.0,
            egui::Color32::from_gray(245),
        );
        painter.rect_stroke(
            egui::Rect::from_two_pos(to_screen(0.0, 0.0), to_screen(bed_w, -bed_h)),
            1.0,
            egui::Stroke::new(1.0_f32, egui::Color32::LIGHT_GRAY),
            egui::StrokeKind::Middle,
        );
    } else if show_dimensions {
        painter.text(
            egui::pos2(rect.left() + pad as f32, rect.top() + pad as f32),
            egui::Align2::LEFT_TOP,
            "G92 work origin unknown — showing work coordinates; bed warnings unavailable",
            egui::FontId::proportional(12.0),
            egui::Color32::DARK_GRAY,
        );
    }

    if let Some(bounds) = bounds {
        let rect = egui::Rect::from_two_pos(
            to_screen(bounds.min_x, bounds.max_y),
            to_screen(bounds.max_x, bounds.min_y),
        );
        let color = egui::Color32::DARK_GRAY;
        painter.rect_stroke(
            rect,
            0.0,
            egui::Stroke::new(if show_dimensions { 1.0_f32 } else { 0.75_f32 }, color),
            egui::StrokeKind::Middle,
        );
        if show_dimensions {
            let font = egui::FontId::proportional(12.0);
            painter.text(
                egui::pos2(rect.center().x, rect.top() - 6.0),
                egui::Align2::CENTER_BOTTOM,
                format!("{} mm", svg2gcode::fmt_num(bounds.width())),
                font.clone(),
                color,
            );
            painter.text(
                egui::pos2(rect.left() - 6.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                format!("{} mm", svg2gcode::fmt_num(bounds.height())),
                font,
                color,
            );
        }
    }

    let budget = coverage.map(|coverage| coverage * prepared.path_len);
    let mut covered = 0.0;
    for segment in &prepared.segments {
        if budget.is_some_and(|budget| covered >= budget) {
            break;
        }
        if segment.length <= f64::EPSILON {
            continue;
        }
        let fraction = budget.map_or(1.0, |budget| {
            ((budget - covered) / segment.length).clamp(0.0, 1.0)
        });
        if fraction <= 0.0 {
            break;
        }
        let start = segment.start;
        let end = [
            start[0] + (segment.end[0] - start[0]) * fraction,
            start[1] + (segment.end[1] - start[1]) * fraction,
        ];
        if start != end {
            let color = match pen_state(segment.z, &prepared.settings) {
                PenState::Up => egui::Color32::GRAY,
                PenState::Down => egui::Color32::BLACK,
                PenState::Unknown => egui::Color32::DARK_GRAY,
            };
            painter.line_segment(
                [to_screen(start[0], start[1]), to_screen(end[0], end[1])],
                egui::Stroke::new(if show_dimensions { 1.0_f32 } else { 0.75_f32 }, color),
            );
        }
        if fraction >= 1.0 && segment.z != segment.previous_z {
            painter.circle_filled(
                to_screen(end[0], end[1]),
                if show_dimensions { 3.0_f32 } else { 1.5_f32 },
                egui::Color32::DARK_GRAY,
            );
        }
        if fraction < 1.0 {
            break;
        }
        covered += segment.length;
    }
    for warning in &entry.bed_warnings {
        painter.line_segment(
            [
                to_screen(warning.start[0], warning.start[1]),
                to_screen(warning.end[0], warning.end[1]),
            ],
            egui::Stroke::new(
                if show_dimensions { 2.0_f32 } else { 1.0_f32 },
                egui::Color32::RED,
            ),
        );
    }
}
