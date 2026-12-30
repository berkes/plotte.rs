//! Live preview (issue #5): the central panel shows the machine bed,
//! safety margin, page, artwork, park position and dimensions, plus a
//! simulation transport (play/pause, scrub slider, speed) that reveals
//! the toolpath progressively with pen-up travel moves in a distinct
//! style. It reads settings + artwork directly every frame, so it
//! updates live on any settings change. A scrollable column of
//! miniatures on the right edge shows one thumbnail per document (the
//! whole file) with one thumbnail per enabled layer beneath it;
//! clicking a miniature activates that document or layer. Draw segments
//! outside the safe bed area (bed minus safety margin) are highlighted red
//! and counted in the transport row; the row also shows the feed-rate
//! time and draw-distance estimate.

use eframe::egui;
use svg2gcode::Artwork;

use crate::app::PlotterApp;
use crate::gcode_queue::GcodeEntry;
use crate::util::hex_rgb;

/// Width of the miniature column on the right edge of the preview.
const THUMB_W: f32 = 110.0;
/// Height of a layer miniature box.
const THUMB_H: f32 = 100.0;
/// Height of a document miniature box (larger, to show the hierarchy).
const THUMB_H_DOC: f32 = 130.0;
/// Indent of layer miniatures under their document miniature; they are
/// right-aligned, so the right edges of all miniatures in a group align.
const LAYER_INDENT: f32 = 14.0;

/// One toolpath move in artwork (svg) coordinates: a pen-down draw segment
/// in the layer's color, or a pen-up travel move (drawn grey).
struct Move {
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
    color: egui::Color32,
    travel: bool,
}

impl Move {
    fn len(&self) -> f64 {
        (self.bx - self.ax).hypot(self.by - self.ay)
    }
}

/// Toolpath stats for the simulation: total length and a feed-rate-based
/// time estimate using the same settings as the G-code output.
struct PathStats {
    total_len: f64,
    draw_len: f64,
    total_secs: f64,
}

/// Flatten the given layers' polylines into an ordered list of moves:
/// draw segments in plot order, with travel moves between polylines and
/// layers. Returns the moves plus their stats.
fn build_moves(art: &Artwork, layers: &[usize], s: &config::JobSettings) -> (Vec<Move>, PathStats) {
    let mut moves = Vec::new();
    let mut draw_len = 0.0_f64;
    let mut travel_len = 0.0_f64;
    let mut lifts = 0.0_f64;
    let mut last: Option<(f64, f64)> = None;
    for &li in layers {
        let layer = &art.layers[li];
        let (r, g, b) = hex_rgb(&layer.color);
        let color = egui::Color32::from_rgb(r, g, b);
        for pl in &layer.polylines {
            lifts += 1.0;
            if let Some((lx, ly)) = last {
                if let Some(first) = pl.first() {
                    travel_len += (first.x - lx).hypot(first.y - ly);
                    moves.push(Move {
                        ax: lx,
                        ay: ly,
                        bx: first.x,
                        by: first.y,
                        color,
                        travel: true,
                    });
                }
            }
            for w in pl.windows(2) {
                draw_len += w[0].distance(w[1]);
                moves.push(Move {
                    ax: w[0].x,
                    ay: w[0].y,
                    bx: w[1].x,
                    by: w[1].y,
                    color,
                    travel: false,
                });
            }
            last = pl.last().map(|p| (p.x, p.y));
        }
    }
    let z_travel = lifts * 2.0 * (s.pen_up_z - s.pen_down_z).abs();
    let total_secs = draw_len / s.draw_feed.max(1.0)
        + travel_len / s.travel_feed.max(1.0)
        + z_travel / s.z_feed.max(1.0);
    (
        moves,
        PathStats {
            total_len: draw_len + travel_len,
            draw_len,
            total_secs,
        },
    )
}

pub(crate) fn ui(app: &mut PlotterApp, ui: &mut egui::Ui) {
    if !app.gcode_queue.entries().is_empty() {
        gcode_ui(app, ui);
        return;
    }
    if app.documents.is_empty() {
        ui.centered_and_justified(|ui| ui.label("Open an SVG to see the preview."));
        return;
    }
    // Split the preview: the bed canvas takes all but the rightmost strip,
    // which holds the vertically scrollable miniature column.
    let rect = ui.available_rect_before_wrap();
    let thumb_rect = egui::Rect::from_min_size(
        egui::pos2(rect.right() - THUMB_W, rect.top()),
        egui::vec2(THUMB_W, rect.height()),
    );
    let canvas_rect =
        egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() - THUMB_W, rect.height()));
    let mut canvas = ui.new_child(egui::UiBuilder::new().max_rect(canvas_rect));
    canvas_ui(app, &mut canvas);
    let mut thumbs = ui.new_child(egui::UiBuilder::new().max_rect(thumb_rect));
    thumbs_ui(app, &mut thumbs);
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
        let current = [mv.x, mv.y, mv.z];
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
    let bounds = entry.program.bounding_box();
    let mut min_x = 0.0_f64;
    let mut max_x = bed_w;
    let mut min_y = -bed_h;
    let mut max_y = 0.0_f64;
    if let Some(bounds) = bounds {
        min_x = min_x.min(bounds.min_x);
        max_x = max_x.max(bounds.max_x);
        min_y = min_y.min(bounds.min_y);
        max_y = max_y.max(bounds.max_y);
    }
    for mv in &entry.program.moves {
        min_x = min_x.min(mv.x);
        max_x = max_x.max(mv.x);
        min_y = min_y.min(mv.y);
        max_y = max_y.max(mv.y);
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
        let segment_len = (mv.x - start[0])
            .hypot(mv.y - start[1])
            .hypot(mv.z - previous_z);
        if segment_len <= f64::EPSILON {
            start = [mv.x, mv.y];
            previous_z = mv.z;
            continue;
        }
        let fraction = budget.map_or(1.0, |budget| {
            ((budget - covered) / segment_len).clamp(0.0, 1.0)
        });
        if fraction <= 0.0 {
            break;
        }
        let end = [
            start[0] + (mv.x - start[0]) * fraction,
            start[1] + (mv.y - start[1]) * fraction,
        ];
        if start != end {
            let color = match pen_state(mv.z, settings) {
                PenState::Up => egui::Color32::GRAY,
                PenState::Down => egui::Color32::BLACK,
                PenState::Unknown => egui::Color32::DARK_GRAY,
            };
            painter.line_segment(
                [to_screen(start[0], start[1]), to_screen(end[0], end[1])],
                egui::Stroke::new(if show_dimensions { 1.0_f32 } else { 0.75_f32 }, color),
            );
        }
        if fraction >= 1.0 && mv.z != previous_z {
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
        start = [mv.x, mv.y];
        previous_z = mv.z;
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

/// The miniature column: one document thumbnail per open SVG, with one
/// layer thumbnail per enabled layer hierarchically beneath it. Layers
/// disabled in the pen/layer selection get no miniature.
fn thumbs_ui(app: &mut PlotterApp, ui: &mut egui::Ui) {
    egui::ScrollArea::vertical()
        .id_salt("preview_thumbnails")
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut clicked: Option<(usize, Option<usize>)> = None;
            for (di, doc) in app.documents.iter().enumerate() {
                let Some(art) = &doc.artwork else {
                    ui.label(egui::RichText::new(format!("{} (loading...)", doc.name())).small());
                    continue;
                };
                let enabled: Vec<usize> = doc
                    .layer_enabled
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| **e)
                    .map(|(i, _)| i)
                    .collect();
                let doc_active = app.active == di && app.preview_layer.is_none();
                if thumbnail(ui, art, &enabled, doc_active, THUMB_W - 8.0, THUMB_H_DOC).clicked() {
                    clicked = Some((di, None));
                }
                ui.label(egui::RichText::new(doc.name()).small());
                ui.add_space(2.0);
                for &li in &enabled {
                    let active = app.active == di && app.preview_layer == Some(li);
                    // Layer miniature on its own row, right-aligned and
                    // indented, so its right edge aligns with the document
                    // miniature's right edge.
                    let row = egui::Rect::from_min_size(
                        ui.cursor().left_top(),
                        egui::vec2(ui.available_width(), THUMB_H),
                    );
                    ui.allocate_rect(row, egui::Sense::hover());
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(row)
                            .layout(egui::Layout::right_to_left(egui::Align::Min)),
                    );
                    if thumbnail(
                        &mut child,
                        art,
                        &[li],
                        active,
                        THUMB_W - 8.0 - LAYER_INDENT,
                        THUMB_H,
                    )
                    .clicked()
                    {
                        clicked = Some((di, Some(li)));
                    }
                    // Layer label (color pill) below the miniature,
                    // right-aligned with it.
                    let lrow = egui::Rect::from_min_size(
                        ui.cursor().left_top(),
                        egui::vec2(ui.available_width(), 20.0),
                    );
                    ui.allocate_rect(lrow, egui::Sense::hover());
                    let mut lchild = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(lrow)
                            .layout(egui::Layout::right_to_left(egui::Align::Center)),
                    );
                    crate::panels::color_label(&mut lchild, &art.layers[li].color);
                    ui.add_space(2.0);
                }
                ui.add_space(6.0);
            }
            if let Some((d, l)) = clicked {
                app.active = d;
                app.preview_layer = l;
            }
        });
}

/// One miniature: fits the artwork's page and the given layers into a
/// box of the given size. Clickable; highlighted border when active.
fn thumbnail(
    ui: &mut egui::Ui,
    art: &Artwork,
    layers: &[usize],
    active: bool,
    w: f32,
    h: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);

    // Bounds: the page plus the selected layers' points.
    let mut x0 = art.page_x;
    let mut y0 = art.page_y;
    let mut x1 = art.page_x + art.page_w;
    let mut y1 = art.page_y + art.page_h;
    for &li in layers {
        let layer = &art.layers[li];
        for pl in &layer.polylines {
            for p in pl {
                x0 = x0.min(p.x);
                y0 = y0.min(p.y);
                x1 = x1.max(p.x);
                y1 = y1.max(p.y);
            }
        }
    }
    let pad = 6.0_f64;
    let span_x = (x1 - x0).max(1e-6);
    let span_y = (y1 - y0).max(1e-6);
    let scale = ((rect.width() as f64 - 2.0 * pad) / span_x)
        .min((rect.height() as f64 - 2.0 * pad) / span_y);
    let to_px = |x: f64, y: f64| {
        egui::pos2(
            (rect.left() as f64 + (rect.width() as f64 - span_x * scale) / 2.0 + (x - x0) * scale)
                as f32,
            (rect.top() as f64 + (rect.height() as f64 - span_y * scale) / 2.0 + (y - y0) * scale)
                as f32,
        )
    };

    // Page (white).
    let a = to_px(art.page_x, art.page_y);
    let b = to_px(art.page_x + art.page_w, art.page_y + art.page_h);
    painter.rect_filled(egui::Rect::from_two_pos(a, b), 1.0, egui::Color32::WHITE);
    // Layers in their colors.
    for &li in layers {
        let layer = &art.layers[li];
        let (r, g, b) = hex_rgb(&layer.color);
        let stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(r, g, b));
        for pl in &layer.polylines {
            let mut prev: Option<egui::Pos2> = None;
            for p in pl {
                let sp = to_px(p.x, p.y);
                if let Some(pp) = prev {
                    painter.line_segment([pp, sp], stroke);
                }
                prev = Some(sp);
            }
        }
    }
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

/// The main bed view. Shows the whole active document, or only the layer
/// selected via the thumbnail column (`app.preview_layer`).
fn canvas_ui(app: &mut PlotterApp, ui: &mut egui::Ui) {
    let Some(doc) = app.active_document() else {
        ui.centered_and_justified(|ui| ui.label("Open an SVG to see the preview."));
        return;
    };
    let Some(art) = &doc.artwork else {
        ui.centered_and_justified(|ui| ui.label("Loading..."));
        return;
    };
    // Snapshot everything the painter needs into owned values, so the
    // transport controls below can mutate `app` (sim state) freely.
    // Artwork space: SVG user units are mm, drawn as-is (Y-down).
    // The bed spans (0,0)..(W,H) here (machine Y is negated). Like the
    // G-code mapping, the artwork is inset by the safety margin, so
    // the page's top-left (the svg's 0,0) sits at (margin, margin).
    let s = &app.settings;
    let m = s.safety_margin_mm;
    let page_x0 = m;
    let page_y0 = m;
    let page_w = art.page_w;
    let page_h = art.page_h;
    // Park position: machine coords -> artwork space (machine Y = -svg Y).
    let (park_mx, park_my) = s.park_position();
    let park = (park_mx, -park_my);
    let bed_w = s.machine_width_mm;
    let bed_h = s.machine_height_mm;
    // Layers to show: only the activated layer when a layer miniature is
    // selected, otherwise all enabled layers in plot order.
    let to_draw: Vec<usize> = match app.preview_layer {
        Some(li) if doc.layer_enabled.get(li).copied().unwrap_or(false) => vec![li],
        _ => app.selected_layers(),
    };
    let (moves, stats) = build_moves(art, &to_draw, s);
    let art_min = (art.min_x, art.min_y);
    let art_max = (art.max_x, art.max_y);

    // Out-of-bounds draw segments: artwork (mapped by the safety margin)
    // must stay inside the bed minus the margin on both sides, i.e. svg
    // coordinates in [0, bed-2m].
    let safe_w = bed_w - 2.0 * m;
    let safe_h = bed_h - 2.0 * m;
    let oob_count = moves
        .iter()
        .filter(|mv| {
            !mv.travel
                && (mv.ax < 0.0
                    || mv.ay < 0.0
                    || mv.bx < 0.0
                    || mv.by < 0.0
                    || mv.ax > safe_w
                    || mv.ay > safe_h
                    || mv.bx > safe_w
                    || mv.by > safe_h)
        })
        .count();
    if oob_count != app.oob_logged.unwrap_or(0) {
        app.oob_logged = Some(oob_count);
        if oob_count > 0 {
            app.log(format!(
                "WARNING: {oob_count} draw segment(s) outside the safe bed area (bed minus safety margin)."
            ));
        }
    }

    // Simulation transport: play/pause, scrub slider, speed factor.
    ui.horizontal(|ui| {
        let icon = if app.sim_playing {
            egui_phosphor::regular::PAUSE
        } else {
            egui_phosphor::regular::PLAY
        };
        if ui
            .add(egui::Label::new(icon).sense(egui::Sense::click()))
            .clicked()
        {
            if !app.sim_playing && app.sim_progress >= 1.0 {
                app.sim_progress = 0.0;
            }
            app.sim_playing = !app.sim_playing;
        }
        ui.add_sized(
            [160.0, 22.0],
            egui::Slider::new(&mut app.sim_progress, 0.0..=1.0)
                .show_value(false)
                .clamping(egui::SliderClamping::Always),
        );
        egui::ComboBox::from_id_salt("sim_speed")
            .selected_text(format!("{}x", app.sim_speed))
            .show_ui(ui, |ui| {
                for v in [0.5_f64, 1.0, 2.0, 4.0, 8.0] {
                    ui.selectable_value(&mut app.sim_speed, v, format!("{v}x"));
                }
            });
        ui.label(format!("{}%", (app.sim_progress * 100.0).round() as i64));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mins = stats.total_secs / 60.0;
            ui.label(format!(
                "est {} min · {:.1} m",
                svg2gcode::fmt_num(mins),
                stats.draw_len / 1000.0
            ));
            if oob_count > 0 {
                ui.colored_label(
                    egui::Color32::RED,
                    format!("{oob_count} segment(s) outside the safe area"),
                );
            }
        });
    });
    // Advance the reveal while playing (1x = real plot time).
    if app.sim_playing && stats.total_secs > 0.0 {
        let dt = ui.ctx().input(|i| i.stable_dt) as f64;
        app.sim_progress += dt * app.sim_speed / stats.total_secs;
        if app.sim_progress >= 1.0 {
            app.sim_progress = 1.0;
            app.sim_playing = false;
        }
        ui.ctx().request_repaint();
    }

    // Span covers the bed, the (inset) page and artwork, the park marker.
    let x0 = (art_min.0 + m).min(0.0).min(park.0);
    let y0 = (art_min.1 + m).min(0.0).min(park.1);
    let x1 = (art_max.0 + m).max(page_x0 + page_w).max(bed_w).max(park.0);
    let y1 = (art_max.1 + m).max(page_y0 + page_h).max(bed_h).max(park.1);

    let size = ui.available_size();
    let panel_origin = ui.cursor().left_top();
    let painter = ui.painter_at(egui::Rect::from_min_size(panel_origin, size));
    let pad = 24.0_f64;
    let margin = 30.0_f64;
    let span_x = (x1 - x0) + 2.0 * margin;
    let span_y = (y1 - y0) + 2.0 * margin;
    let scale = ((size.x as f64 - 2.0 * pad) / span_x)
        .min((size.y as f64 - 2.0 * pad) / span_y)
        .max(1e-6);
    let to_screen = |mx: f64, my: f64| -> egui::Pos2 {
        let x = panel_origin.x as f64 + (mx - (x0 - margin)) * scale + pad;
        let y = panel_origin.y as f64 + (my - (y0 - margin)) * scale + pad;
        egui::pos2(x as f32, y as f32)
    };

    // Machine bed (light grey).
    let bed_a = to_screen(0.0, 0.0);
    let bed_b = to_screen(bed_w, bed_h);
    painter.rect_filled(
        egui::Rect::from_two_pos(bed_a, bed_b),
        1.0,
        egui::Color32::from_gray(245),
    );
    painter.rect_stroke(
        egui::Rect::from_two_pos(bed_a, bed_b),
        1.0,
        egui::Stroke::new(1.0_f32, egui::Color32::LIGHT_GRAY),
        egui::StrokeKind::Middle,
    );
    // Safety margin: light red rectangle inset by the margin from the
    // bed edges, plus two lines from the bed's left/top edges to the
    // image's top-left corner.
    let margin_color = egui::Color32::from_rgb(255, 170, 170);
    let margin_stroke = egui::Stroke::new(1.5_f32, margin_color);
    let mc_a = to_screen(m, m);
    let mc_b = to_screen(bed_w - m, bed_h - m);
    painter.rect_stroke(
        egui::Rect::from_two_pos(mc_a, mc_b),
        0.0,
        margin_stroke,
        egui::StrokeKind::Middle,
    );
    let img_corner = to_screen(m, m);
    painter.line_segment([to_screen(0.0, m), img_corner], margin_stroke);
    painter.line_segment([to_screen(m, 0.0), img_corner], margin_stroke);

    // Paper page, inset by the margin (white), on top.
    let a = to_screen(page_x0, page_y0);
    let b = to_screen(page_x0 + page_w, page_y0 + page_h);
    painter.rect_filled(egui::Rect::from_two_pos(a, b), 1.0, egui::Color32::WHITE);
    painter.rect_stroke(
        egui::Rect::from_two_pos(a, b),
        1.0,
        egui::Stroke::new(1.0_f32, egui::Color32::GRAY),
        egui::StrokeKind::Middle,
    );

    // Artwork toolpath, revealed progressively by the simulation: draw
    // moves in the layer color, pen-up travel moves in grey.
    let travel_stroke = egui::Stroke::new(0.75_f32, egui::Color32::GRAY);
    let budget = app.sim_progress * stats.total_len;
    let mut cum = 0.0_f64;
    let mut pen_pos: Option<egui::Pos2> = None;
    for mv in &moves {
        let seg = mv.len();
        if seg <= 0.0 || cum >= budget {
            if cum >= budget {
                break;
            }
            continue;
        }
        let frac = ((budget - cum) / seg).clamp(0.0, 1.0);
        let a = to_screen(mv.ax + m, mv.ay + m);
        let b_full = to_screen(mv.bx + m, mv.by + m);
        let b = if frac >= 1.0 {
            b_full
        } else {
            a + (b_full - a) * frac as f32
        };
        let stroke = if mv.travel {
            travel_stroke
        } else {
            egui::Stroke::new(1.0_f32, mv.color)
        };
        painter.line_segment([a, b], stroke);
        pen_pos = Some(b);
        cum += seg;
    }
    // Pen position marker at the reveal head.
    if let Some(p) = pen_pos {
        if app.sim_progress < 1.0 {
            painter.circle_filled(p, 3.0, egui::Color32::from_rgb(204, 68, 68));
        }
    }
    // Out-of-bounds draw segments highlighted in red on top.
    let oob_stroke = egui::Stroke::new(2.0_f32, egui::Color32::RED);
    for mv in &moves {
        if mv.travel {
            continue;
        }
        let oob = mv.ax < 0.0
            || mv.ay < 0.0
            || mv.bx < 0.0
            || mv.by < 0.0
            || mv.ax > safe_w
            || mv.ay > safe_h
            || mv.bx > safe_w
            || mv.by > safe_h;
        if oob {
            painter.line_segment(
                [
                    to_screen(mv.ax + m, mv.ay + m),
                    to_screen(mv.bx + m, mv.by + m),
                ],
                oob_stroke,
            );
        }
    }

    // Dimension arrows (grey): page width above the image, height left.
    let dim_stroke = egui::Stroke::new(1.0_f32, egui::Color32::DARK_GRAY);
    let arrow = |p1: egui::Pos2, p2: egui::Pos2| {
        painter.line_segment([p1, p2], dim_stroke);
        let d = (p2 - p1).normalized();
        let perp = egui::vec2(-d.y, d.x);
        let h = 7.0_f32;
        painter.line_segment([p2, p2 - d * h + perp * (h * 0.5)], dim_stroke);
        painter.line_segment([p2, p2 - d * h - perp * (h * 0.5)], dim_stroke);
        painter.line_segment([p1, p1 + d * h + perp * (h * 0.5)], dim_stroke);
        painter.line_segment([p1, p1 + d * h - perp * (h * 0.5)], dim_stroke);
    };
    let dim_font = egui::FontId::proportional(12.0);
    let dim_color = egui::Color32::DARK_GRAY;
    let dim_off = 14.0_f32;

    // Width, above the image.
    let wy = a.y - dim_off;
    arrow(egui::pos2(a.x, wy), egui::pos2(b.x, wy));
    painter.text(
        egui::pos2((a.x + b.x) / 2.0, wy - 3.0),
        egui::Align2::CENTER_BOTTOM,
        format!("{} mm", svg2gcode::fmt_num(page_w)),
        dim_font.clone(),
        dim_color,
    );

    // Height, left of the image.
    let hx = a.x - dim_off;
    arrow(egui::pos2(hx, a.y), egui::pos2(hx, b.y));
    painter.text(
        egui::pos2(hx - 4.0, (a.y + b.y) / 2.0),
        egui::Align2::RIGHT_CENTER,
        format!("{} mm", svg2gcode::fmt_num(page_h)),
        dim_font.clone(),
        dim_color,
    );

    // Origin (0,0): grey L aside the image's top-left corner -- one
    // line up from the left edge, one left from the top edge -- with
    // the "0,0" label in the pit. Same style as the dimension arrows.
    let o = to_screen(0.0, 0.0);
    let leg = 14.0_f32;
    painter.line_segment([o, egui::pos2(o.x, o.y - leg)], dim_stroke);
    painter.line_segment([o, egui::pos2(o.x - leg, o.y)], dim_stroke);
    painter.text(
        egui::pos2(o.x - leg, o.y - leg),
        egui::Align2::RIGHT_BOTTOM,
        "0,0",
        dim_font.clone(),
        dim_color,
    );

    // Park position: red bullseye where the pen will wait.
    let p = to_screen(park.0, park.1);
    let marker = egui::Color32::from_rgb(204, 68, 68);
    let marker_stroke = egui::Stroke::new(1.5_f32, marker);
    painter.circle_filled(p, 3.0, marker);
    painter.circle_stroke(p, 7.0, marker_stroke);
    let tick = 11.0_f32;
    painter.line_segment(
        [egui::pos2(p.x - tick, p.y), egui::pos2(p.x + tick, p.y)],
        marker_stroke,
    );
    painter.line_segment(
        [egui::pos2(p.x, p.y - tick), egui::pos2(p.x, p.y + tick)],
        marker_stroke,
    );
}
