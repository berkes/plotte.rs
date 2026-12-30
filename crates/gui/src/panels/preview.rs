//! Canonical standalone G-code preview with raw machine coordinates,
//! bed warnings, dimensions, selectable flat thumbnails and manual path coverage.

use eframe::egui;

use crate::app::PlotterApp;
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
    let rect = ui.available_rect_before_wrap();
    let thumb_rect = egui::Rect::from_min_size(
        egui::pos2(rect.right() - THUMB_W, rect.top()),
        egui::vec2(THUMB_W, rect.height()),
    );
    let canvas_rect =
        egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() - THUMB_W, rect.height()));
    let mut canvas = ui.new_child(egui::UiBuilder::new().max_rect(canvas_rect));
    gcode_canvas_ui(app, &mut canvas);
    let mut thumbs = ui.new_child(egui::UiBuilder::new().max_rect(thumb_rect));
    gcode_thumbs_ui(app, &mut thumbs);
}

fn gcode_canvas_ui(app: &PlotterApp, ui: &mut egui::Ui) {
    let Some(entry) = app.gcode_queue.active_entry() else {
        return;
    };
    let rect = egui::Rect::from_min_size(ui.cursor().left_top(), ui.available_size());
    paint_gcode(
        &ui.painter_at(rect),
        rect,
        entry,
        &app.settings,
        true,
        24.0,
        Some(app.sim_progress),
    );
}

fn gcode_thumbs_ui(app: &mut PlotterApp, ui: &mut egui::Ui) {
    let active = app.gcode_queue.active_index();
    let mut selected = None;
    egui::ScrollArea::vertical()
        .id_salt("gcode_preview_thumbnails")
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (index, entry) in app.gcode_queue.entries().iter().enumerate() {
                let is_active = active == Some(index);
                if gcode_thumbnail(
                    ui,
                    entry,
                    &app.settings,
                    is_active,
                    THUMB_W - 8.0,
                    THUMB_H_DOC,
                )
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
    settings: &config::JobSettings,
    active: bool,
    w: f32,
    h: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
    paint_gcode(&painter, rect, entry, settings, false, 4.0, None);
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

fn pen_state(z: f64, settings: &config::JobSettings) -> PenState {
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

fn gcode_path_len(entry: &GcodeEntry) -> f64 {
    let mut previous = [0.0; 3];
    let mut total = 0.0;
    for mv in &entry.program.moves {
        let current = mv.display_position();
        total += (current[0] - previous[0])
            .hypot(current[1] - previous[1])
            .hypot(current[2] - previous[2]);
        previous = current;
    }
    total
}

fn paint_gcode(
    painter: &egui::Painter,
    rect: egui::Rect,
    entry: &GcodeEntry,
    settings: &config::JobSettings,
    show_dimensions: bool,
    pad: f64,
    coverage: Option<f64>,
) {
    let bed_w = settings.machine_width_mm;
    let bed_h = settings.machine_height_mm;
    let origin_unknown = entry.program.origin_unknown;
    let bounds = entry.program.bounding_box();
    let mut min_x = 0.0_f64;
    let mut max_x = if origin_unknown { 0.0 } else { bed_w };
    let mut min_y = if origin_unknown { 0.0 } else { -bed_h };
    let mut max_y = 0.0_f64;
    if let Some(bounds) = bounds {
        min_x = min_x.min(bounds.min_x);
        max_x = max_x.max(bounds.max_x);
        min_y = min_y.min(bounds.min_y);
        max_y = max_y.max(bounds.max_y);
    }
    for mv in &entry.program.moves {
        let position = mv.display_position();
        min_x = min_x.min(position[0]);
        max_x = max_x.max(position[0]);
        min_y = min_y.min(position[1]);
        max_y = max_y.max(position[1]);
    }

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

    let budget = coverage.map(|coverage| coverage * gcode_path_len(entry));
    let mut covered = 0.0;
    let mut start = [0.0, 0.0];
    let mut previous_z = 0.0;
    for mv in &entry.program.moves {
        if budget.is_some_and(|budget| covered >= budget) {
            break;
        }
        let position = mv.display_position();
        let segment_len = (position[0] - start[0])
            .hypot(position[1] - start[1])
            .hypot(position[2] - previous_z);
        if segment_len <= f64::EPSILON {
            start = [position[0], position[1]];
            previous_z = position[2];
            continue;
        }
        let fraction = budget.map_or(1.0, |budget| {
            ((budget - covered) / segment_len).clamp(0.0, 1.0)
        });
        if fraction <= 0.0 {
            break;
        }
        let end = [
            start[0] + (position[0] - start[0]) * fraction,
            start[1] + (position[1] - start[1]) * fraction,
        ];
        if start != end {
            let color = match pen_state(position[2], settings) {
                PenState::Up => egui::Color32::GRAY,
                PenState::Down => egui::Color32::BLACK,
                PenState::Unknown => egui::Color32::DARK_GRAY,
            };
            painter.line_segment(
                [to_screen(start[0], start[1]), to_screen(end[0], end[1])],
                egui::Stroke::new(if show_dimensions { 1.0_f32 } else { 0.75_f32 }, color),
            );
        }
        if fraction >= 1.0 && position[2] != previous_z {
            painter.circle_filled(
                to_screen(end[0], end[1]),
                if show_dimensions { 3.0_f32 } else { 1.5_f32 },
                egui::Color32::DARK_GRAY,
            );
        }
        if fraction < 1.0 {
            break;
        }
        covered += segment_len;
        start = [position[0], position[1]];
        previous_z = position[2];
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
