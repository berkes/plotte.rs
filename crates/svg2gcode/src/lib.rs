//! SVG -> G-code conversion for GRBL pen plotters (iDraw / UUNA TEK
//! DrawCore boards).
//!
//! Domain boundary: pure computation, no I/O. Parses an SVG into
//! color-grouped polylines flattened to a chord tolerance, then emits
//! them as G-code. All output coordinates are machine millimetres,
//! in the SVG's own coordinate system (viewBox origin = machine 0,0).
//!
//! Zero-length paths are kept as single-point polylines ("dots") and
//! emitted as a pen down/up cycle without XY drawing moves. This
//! includes semantic dots such as a move-only `<path d="M x y"/>`
//! (which SVG renders as a dot when stroked with a round linecap):
//! usvg drops those, so they are recovered from the source text
//! before parsing, see [`puff_semantic_dots`].
//!
//! Coordinate conventions (ported from the Python original):
//!   * SVG Y grows downward, machine Y away from the operator.
//!   * Pen Z is configurable; iDraw reference defaults are Z0.5 RAISED and Z5 DOWN.

use std::path::Path;

use anyhow::{bail, Context};
use config::JobSettings;
use kurbo::{Affine, PathEl, Point};

/// User units (px) per millimetre at the standard 96 dpi.
const USER_UNITS_PER_MM: f64 = 96.0 / 25.4;

/// Prefix of the `id` tag marking recovered semantic dots in the
/// source text given to usvg. usvg preserves `id` on path nodes, so
/// the flattened result of a tagged path can be recognized and
/// collapsed back to a single point.
const DOT_TAG_PREFIX: &str = "__plrs_dot_";

/// Microscopic line segment appended to a move-only path so usvg keeps
/// it (usvg drops paths with fewer than 2 verbs). ~0.26 µm at 96 dpi;
/// tagged paths are collapsed back to their start point anyway.
const DOT_PUFF: &str = " l 0.001 0";

/// Ancestor elements whose geometry usvg consumes without rendering it
/// directly (through `<use>`, clipping, masking, ...). Puffing a dot
/// inside one of these would alter that geometry, so they are skipped.
const DOT_SKIP_ANCESTORS: &[&str] = &[
    "defs",
    "symbol",
    "clipPath",
    "mask",
    "marker",
    "pattern",
    "linearGradient",
    "radialGradient",
    "filter",
];

/// One pen color: all polylines that share it.
#[derive(Debug, Clone)]
pub struct ColorLayer {
    /// "#rrggbb"
    pub color: String,
    /// Each polyline is an open sequence of user-space points.
    pub polylines: Vec<Vec<Point>>,
}

/// A parsed SVG: layers by color plus the bounding box in millimetres.
#[derive(Debug, Clone)]
pub struct Artwork {
    pub layers: Vec<ColorLayer>,
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
    /// The SVG page (viewBox/viewport) in millimetres. For the
    /// usual `viewBox="0 0 w h"` the top-left corner is (0,0).
    pub page_x: f64,
    pub page_y: f64,
    pub page_w: f64,
    pub page_h: f64,
}

impl Artwork {
    pub fn width(&self) -> f64 {
        self.max_x - self.min_x
    }

    pub fn height(&self) -> f64 {
        self.max_y - self.min_y
    }

    pub fn total_polylines(&self) -> usize {
        self.layers.iter().map(|l| l.polylines.len()).sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcodeJobMetadata {
    pub source_svg: String,
    pub generated_utc: String,
    pub layer_name: String,
    pub pen_name: Option<String>,
}

/// Recover semantic dots that usvg would drop.
///
/// usvg drops any path whose tiny-skia verb count ends up below 2,
/// which is exactly the paths whose segments are all MoveTo: a
/// move-only path (`<path d="M x y"/>`), or several of them
/// (`M 10 10 M 20 20` — tiny-skia overwrites consecutive moves).
/// SVG renders a stroked zero-length subpath with a round linecap as
/// a dot, so these are worth plotting. This rewrites each such
/// `<path>` in the source text before usvg sees it: `d` is rebuilt
/// with a microscopic line segment after every moveto (so the node
/// survives parsing, with usvg resolving transforms, colors and
/// visibility exactly as for any other path) and its `id` is tagged
/// with [`DOT_TAG_PREFIX`] so the flattened result can be collapsed
/// back to single points.
///
/// A path that already has an `id` is only rewritten when nothing
/// references that id (`href="#id"`, `url(#id)`, CSS `#id` selectors);
/// dots inside non-rendering contexts (defs, clipPath, ...) are left
/// alone. On any parse problem the text is returned unchanged.
fn puff_semantic_dots(text: &str) -> std::borrow::Cow<'_, str> {
    let Ok(doc) = roxmltree::Document::parse(text) else {
        return std::borrow::Cow::Borrowed(text);
    };
    if text.contains(DOT_TAG_PREFIX) {
        // Pathological: the tag prefix is already in use. Leave the
        // document alone rather than risk colliding with a real id.
        return std::borrow::Cow::Borrowed(text);
    }

    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let mut tagged = 0usize;
    for node in doc.descendants() {
        if !node.is_element() || node.tag_name().name() != "path" {
            continue;
        }
        if node
            .ancestors()
            .any(|a| a.is_element() && DOT_SKIP_ANCESTORS.contains(&a.tag_name().name()))
        {
            continue;
        }
        let Some(d_attr) = node
            .attributes()
            .find(|a| a.name() == "d" && a.namespace().is_none())
        else {
            continue;
        };
        // The same parser usvg uses, with the same stop-at-first-error
        // behavior. usvg drops the path exactly when every segment is
        // a MoveTo (tiny-skia overwrites consecutive moves, and
        // `finish()` bails on a single-verb path), so that is the
        // candidate rule; the moveto coordinates are the dot positions.
        let mut moves: Vec<(f64, f64)> = Vec::new();
        for segment in svgtypes::SimplifyingPathParser::from(d_attr.value()) {
            match segment {
                Ok(svgtypes::SimplePathSegment::MoveTo { x, y }) => moves.push((x, y)),
                Ok(_) => {
                    moves.clear();
                    break;
                }
                Err(_) => break,
            }
        }
        if moves.is_empty() {
            continue;
        }

        let tag = format!("{DOT_TAG_PREFIX}{tagged}");
        match node
            .attributes()
            .find(|a| a.name() == "id" && a.namespace().is_none())
        {
            Some(id_attr) => {
                // Overwrite the id only when nothing references it.
                if text.contains(&format!("#{}", id_attr.value())) {
                    continue;
                }
                edits.push((id_attr.range_value(), tag));
            }
            None => {
                // Insert the tag right after the `d` attribute.
                let at = d_attr.range().end;
                edits.push((at..at, format!(" id=\"{tag}\"")));
            }
        }
        tagged += 1;
        // Rebuild `d` with a microscopic line after every moveto, so
        // each dot survives as its own subpath.
        let puffed = moves
            .iter()
            .map(|(x, y)| format!("M {x} {y}{DOT_PUFF}"))
            .collect::<Vec<_>>()
            .join(" ");
        let value_range = d_attr.range_value();
        edits.push((value_range, puffed));
    }

    if edits.is_empty() {
        return std::borrow::Cow::Borrowed(text);
    }
    // Apply back to front so earlier ranges stay valid.
    edits.sort_by_key(|(range, _)| range.start);
    let mut out = text.to_string();
    for (range, replacement) in edits.into_iter().rev() {
        out.replace_range(range, &replacement);
    }
    std::borrow::Cow::Owned(out)
}

/// Parse and flatten an SVG file. `flatness_mm` is the maximum chord
/// deviation in millimetres (all output coordinates are machine mm).
pub fn load_svg(path: &std::path::Path, flatness_mm: f64) -> anyhow::Result<Artwork> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    load_svg_str(&text, flatness_mm, path.display().to_string())
}

pub fn load_svg_str(text: &str, flatness_mm: f64, name: String) -> anyhow::Result<Artwork> {
    // Recover semantic dots (move-only paths) that usvg would
    // otherwise drop before we ever see them.
    let text = puff_semantic_dots(text);
    let text = text.as_ref();
    // Parse at the CSS/SVG-standard 96 dpi (what browsers and Inkscape
    // use): unitless and px lengths become user units 1:1, while
    // physical units (mm, in, pt, ...) are converted at 96 px/inch.
    // User units are then scaled to machine millimetres (1 px =
    // 25.4/96 mm), so both px-authored and mm-authored documents land
    // at their true physical size.
    let options = usvg::Options {
        dpi: 96.0,
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(text, &options).map_err(|e| anyhow::anyhow!("{name}: {e}"))?;
    // The page (viewport), converted from user units to millimetres.
    let sz = tree.size();
    let (page_w, page_h) = (
        sz.width() as f64 / USER_UNITS_PER_MM,
        sz.height() as f64 / USER_UNITS_PER_MM,
    );

    // Collect visible paths with their resolved absolute transform and
    // pen color, plus a rough bounding box, all converted to millimetres.
    // The bool marks recovered semantic dots (tagged by
    // `puff_semantic_dots`), which collapse to a single point below.
    let to_mm = Affine::scale(1.0 / USER_UNITS_PER_MM);
    let mut items: Vec<(tiny_skia_path::Path, Affine, String, bool)> = Vec::new();
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    collect_paths(tree.root(), &mut |node: &usvg::Path| {
        let bb = node.abs_bounding_box();
        min_x = min_x.min(bb.left() as f64 / USER_UNITS_PER_MM);
        min_y = min_y.min(bb.top() as f64 / USER_UNITS_PER_MM);
        max_x = max_x.max(bb.right() as f64 / USER_UNITS_PER_MM);
        max_y = max_y.max(bb.bottom() as f64 / USER_UNITS_PER_MM);
        items.push((
            node.data().clone(),
            // Apply the transform in user units first, then scale to mm:
            // (A * B) * p applies B first, so this is to_mm(T(p)). The
            // reverse order would add the transform's translations (user
            // units) as if they were already millimetres.
            to_mm * to_affine(node.abs_transform()),
            element_color(node),
            node.id().starts_with(DOT_TAG_PREFIX),
        ));
    });

    if items.is_empty() {
        bail!(
            "{name}: no drawable vector shapes found \
             (text must be converted to paths first)"
        );
    }

    // Tolerance in millimetres: coordinates are already machine mm,
    // so the mm tolerance applies directly.
    let span = (max_x - min_x).max(max_y - min_y).max(1e-6);
    let flatness_units = flatness_mm.max(span * 1e-5);

    let mut by_color: std::collections::HashMap<String, Vec<Vec<Point>>> =
        std::collections::HashMap::new();
    for (data, transform, color, is_dot) in items {
        for polyline in flatten_path(&data, &transform, flatness_units) {
            // A recovered semantic dot keeps only its touch point; the
            // microscopic puff segment is discarded.
            let polyline = if is_dot {
                match polyline.first() {
                    Some(&p) => vec![p],
                    None => continue,
                }
            } else {
                polyline
            };
            by_color.entry(color.clone()).or_default().push(polyline);
        }
    }

    // Largest layer first (same ordering as the Python original).
    let mut layers: Vec<(String, Vec<Vec<Point>>)> = by_color.into_iter().collect();
    layers.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));

    // Coordinates are millimetres in the SVG's own system: the
    // viewBox origin is the machine origin (0,0).
    Ok(Artwork {
        layers: layers
            .into_iter()
            .map(|(color, polylines)| ColorLayer { color, polylines })
            .collect(),
        min_x,
        min_y,
        max_x,
        max_y,
        page_x: 0.0,
        page_y: 0.0,
        page_w,
        page_h,
    })
}

fn collect_paths<'a>(group: &'a usvg::Group, out: &mut impl FnMut(&'a usvg::Path)) {
    for node in group.children() {
        match node {
            usvg::Node::Path(p) if p.is_visible() => out(p),
            usvg::Node::Group(g) => collect_paths(g, out),
            _ => {}
        }
    }
}

fn to_affine(t: usvg::Transform) -> Affine {
    // usvg: x' = sx*x + kx*y + tx, y' = ky*x + sy*y + ty.
    // kurbo Affine coeffs: [a, b, c, d, e, f] with
    // x' = a*x + c*y + e, y' = b*x + d*y + f.
    Affine::new([
        t.sx as f64,
        t.ky as f64,
        t.kx as f64,
        t.sy as f64,
        t.tx as f64,
        t.ty as f64,
    ])
}

/// Pen color for a shape: stroke first, then fill; a white fill falls
/// back to black (same rules as the Python original).
fn element_color(node: &usvg::Path) -> String {
    if let Some(stroke) = node.stroke() {
        if let usvg::Paint::Color(c) = stroke.paint() {
            return hex(c);
        }
    }
    if let Some(fill) = node.fill() {
        if let usvg::Paint::Color(c) = fill.paint() {
            if *c != usvg::Color::white() {
                return hex(c);
            }
        }
    }
    "#000000".to_string()
}

fn hex(c: &usvg::Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.red, c.green, c.blue)
}

/// Flatten one tiny-skia path into polylines in millimetres, with chord
/// deviation bounded by `tolerance`. kurbo's adaptive flattener does
/// the curvature-aware subdivision; RDP then drops near-collinear
/// points so GRBL's planner sees longer segments. Single-point
/// subpaths (zero-length moves) are kept as one-point polylines:
/// dots.
fn flatten_path(
    data: &tiny_skia_path::Path,
    transform: &Affine,
    tolerance: f64,
) -> Vec<Vec<Point>> {
    let verbs = data.verbs();
    let pts = data.points();
    let mut bez = kurbo::BezPath::new();
    let mut i = 0usize;
    for verb in verbs {
        let take = |i: &mut usize| -> Point {
            let p = pts[*i];
            *i += 1;
            Point::new(p.x as f64, p.y as f64)
        };
        match verb {
            tiny_skia_path::PathVerb::Move => {
                let p = *transform * take(&mut i);
                bez.push(PathEl::MoveTo(p));
            }
            tiny_skia_path::PathVerb::Line => {
                let p = *transform * take(&mut i);
                bez.push(PathEl::LineTo(p));
            }
            tiny_skia_path::PathVerb::Quad => {
                let c1 = take(&mut i);
                let to = take(&mut i);
                bez.push(PathEl::QuadTo(*transform * c1, *transform * to));
            }
            tiny_skia_path::PathVerb::Cubic => {
                let c1 = take(&mut i);
                let c2 = take(&mut i);
                let to = take(&mut i);
                bez.push(PathEl::CurveTo(
                    *transform * c1,
                    *transform * c2,
                    *transform * to,
                ));
            }
            tiny_skia_path::PathVerb::Close => {
                bez.push(PathEl::ClosePath);
            }
        }
    }

    let mut polylines: Vec<Vec<Point>> = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    kurbo::flatten(&bez, tolerance, |el| match el {
        PathEl::MoveTo(p) => {
            if !current.is_empty() {
                polylines.push(std::mem::take(&mut current));
            }
            current = vec![p];
        }
        PathEl::LineTo(p) => {
            if current.is_empty() {
                current.push(p);
            }
            let last = *current.last().expect("current has a start");
            if p.distance(last) > 1e-9 {
                current.push(p);
            }
        }
        PathEl::ClosePath => {
            if let Some(first) = current.first() {
                let last = *current.last().expect("current has a start");
                if first.distance(last) > 1e-9 {
                    current.push(*first);
                }
                if !current.is_empty() {
                    polylines.push(std::mem::take(&mut current));
                }
            }
        }
        _ => {}
    });
    if !current.is_empty() {
        polylines.push(current);
    }

    polylines
        .into_iter()
        .map(|pl| simplify_polyline(&pl, tolerance))
        .collect()
}

/// Ramer-Douglas-Peucker simplification, iterative. Max deviation from
/// the original path is bounded by `epsilon`; `epsilon <= 0` keeps all
/// points.
pub fn simplify_polyline(points: &[Point], epsilon: f64) -> Vec<Point> {
    let n = points.len();
    if epsilon <= 0.0 || n < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0usize, n - 1usize)];
    while let Some((a, b)) = stack.pop() {
        if b < a + 2 {
            continue;
        }
        let pa = points[a];
        let pb = points[b];
        let d = pb - pa;
        let norm = d.hypot();
        let mut best_i = 0usize;
        let mut best_d = 0.0f64;
        for (k, p) in points[a + 1..b].iter().enumerate() {
            let dist = if norm < 1e-12 {
                p.distance(pa)
            } else {
                ((p.x - pa.x) * d.y - (p.y - pa.y) * d.x).abs() / norm
            };
            if dist > best_d {
                best_d = dist;
                best_i = k;
            }
        }
        if best_d > epsilon {
            let idx = a + 1 + best_i;
            keep[idx] = true;
            stack.push((a, idx));
            stack.push((idx, b));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(p, k)| k.then_some(*p))
        .collect()
}

/// Greedy nearest-neighbour ordering to cut pen-up travel time;
/// reverses a polyline when its far end is closer.
pub fn order_polylines(polylines: Vec<Vec<Point>>) -> Vec<Vec<Point>> {
    let mut remaining = polylines;
    let mut ordered: Vec<Vec<Point>> = Vec::with_capacity(remaining.len());
    let mut cur = Point::ZERO;
    while !remaining.is_empty() {
        let mut best_i = 0usize;
        let mut best_rev = false;
        let mut best_d = f64::INFINITY;
        for (i, line) in remaining.iter().enumerate() {
            let head = line[0];
            let tail = line[line.len() - 1];
            let dh = head.distance_squared(cur);
            let dt = tail.distance_squared(cur);
            if dh < best_d {
                best_i = i;
                best_rev = false;
                best_d = dh;
            }
            if dt < best_d {
                best_i = i;
                best_rev = true;
                best_d = dt;
            }
        }
        let mut line = remaining.swap_remove(best_i);
        if best_rev {
            line.reverse();
        }
        cur = line[line.len() - 1];
        ordered.push(line);
    }
    ordered
}

/// Number formatting shared by all emitters: three decimals, trailing
/// zeros stripped ("10.000" -> "10", "0.500" -> "0.5").
pub fn fmt_num(v: f64) -> String {
    let mut s = format!("{v:.3}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    s
}

/// SVG user space -> machine space: machine +X is right from the homed
/// top-left origin and +Y is up ("down the page" is negative machine Y),
/// so Y is negated; both axes are shifted by the safety margin so the
/// artwork stays inside the bed's safe area (svg 0,0 plots at machine
/// (margin, -margin)).
pub fn to_machine(p: Point, margin_mm: f64) -> Point {
    Point::new(p.x + margin_mm, -(p.y + margin_mm))
}

/// G-code for one color layer (no header/footer). Points are SVG user
/// units (= mm), mapped into machine space with [`to_machine`].
/// A one-point polyline is a dot: it emits the travel move, pen down
/// and pen up, and no XY drawing moves (`&pl[1..]` is empty).
pub fn generate_layer_gcode(layer: &ColorLayer, s: &JobSettings) -> Vec<String> {
    let mut lines = Vec::new();
    let travel_cmd = if s.use_rapids {
        "G0".to_string()
    } else {
        format!("G1 F{}", fmt_num(s.travel_feed))
    };

    let polylines: Vec<Vec<Point>> = layer
        .polylines
        .iter()
        .map(|pl| {
            let machine: Vec<Point> = pl
                .iter()
                .map(|p| to_machine(*p, s.safety_margin_mm))
                .collect();
            simplify_polyline(&machine, s.effective_simplify_mm())
        })
        .collect();

    for pl in order_polylines(polylines) {
        let start = pl[0];
        lines.push(format!(
            "{travel_cmd} X{} Y{}",
            fmt_num(start.x),
            fmt_num(start.y)
        ));
        lines.push(format!(
            "G1 Z{} F{}",
            fmt_num(s.pen_down_z),
            fmt_num(s.z_feed)
        ));
        let mut first = true;
        for p in &pl[1..] {
            let feed = if first {
                format!(" F{}", fmt_num(s.draw_feed))
            } else {
                String::new()
            };
            lines.push(format!("G1 X{} Y{}{}", fmt_num(p.x), fmt_num(p.y), feed));
            first = false;
        }
        lines.push(format!(
            "G1 Z{} F{}",
            fmt_num(s.pen_up_z),
            fmt_num(s.z_feed)
        ));
    }
    lines
}

/// Header for a streamed plot: units, absolute mode, pen up. The
/// streamer itself moves to the park position and pauses for the pen
/// (see `PlotJob::park_xy`).
pub fn header_gcode(s: &JobSettings) -> Vec<String> {
    vec![
        "G21".into(),                                                  // millimetres
        "G90".into(),                                                  // absolute
        format!("G1 Z{} F{}", fmt_num(s.pen_up_z), fmt_num(s.z_feed)), // pen up
    ]
}

/// Rapid move to the park (start) position, machine mm.
pub fn park_move_gcode(s: &JobSettings) -> String {
    let (px, py) = s.park_position();
    format!("G0 X{} Y{}", fmt_num(px), fmt_num(py))
}

/// Header for an exported G-code file: move to the start position and
/// stop, so the correct pen can be loaded before plotting begins.
pub fn export_header_gcode(s: &JobSettings) -> Vec<String> {
    let mut lines = header_gcode(s);
    lines.push(park_move_gcode(s));
    lines.push("M0 ; parked at start position -- load the pen, then cycle start".into());
    lines
}

/// Footer: lift the pen and return to the start position.
pub fn footer_gcode(s: &JobSettings) -> Vec<String> {
    vec![
        format!("G1 Z{} F{}", fmt_num(s.pen_up_z), fmt_num(s.z_feed)),
        park_move_gcode(s),
    ]
}

fn filename_component(value: &str, fallback: &str) -> String {
    let mut result = String::new();
    let mut separator = false;
    for character in value.chars() {
        if character.is_ascii_alphanumeric() {
            if separator && !result.is_empty() {
                result.push('-');
            }
            separator = false;
            result.push(character.to_ascii_lowercase());
        } else {
            separator = true;
        }
    }
    if result.is_empty() {
        fallback.to_string()
    } else {
        result
    }
}

pub fn gcode_job_filename(order: usize, source_svg: &Path, layer_name: &str) -> String {
    let source = source_svg
        .file_stem()
        .map(|name| name.to_string_lossy())
        .unwrap_or_else(|| "svg".into());
    format!(
        "{order:03}_{}_{}.gcode",
        filename_component(&source, "svg"),
        filename_component(layer_name, "layer")
    )
}

fn push_metadata(lines: &mut Vec<String>, key: &str, value: &str) {
    let value = value.replace(['\r', '\n'], " ");
    lines.push(format!("; plotte.rs {key}: {value}"));
}

pub fn generate_gcode_job(
    layer: &ColorLayer,
    settings: &JobSettings,
    metadata: &GcodeJobMetadata,
    drawing_size: Option<(f64, f64)>,
) -> Vec<String> {
    let mut lines = Vec::new();
    push_metadata(&mut lines, "version", "1");
    push_metadata(&mut lines, "source-svg", &metadata.source_svg);
    push_metadata(&mut lines, "generated-utc", &metadata.generated_utc);
    push_metadata(&mut lines, "layer-name", &metadata.layer_name);
    if let Some(pen_name) = &metadata.pen_name {
        push_metadata(&mut lines, "pen-name", pen_name);
    }
    push_metadata(&mut lines, "color", &layer.color);
    if let Some((width, height)) = drawing_size {
        if width.is_finite() && width > 0.0 && height.is_finite() && height > 0.0 {
            push_metadata(&mut lines, "drawing-width-mm", &fmt_num(width));
            push_metadata(&mut lines, "drawing-height-mm", &fmt_num(height));
        }
    }
    lines.extend(export_header_gcode(settings));
    lines.extend(generate_layer_gcode(layer, settings));
    lines.extend(footer_gcode(settings));
    lines
}

/// (count, avg_len_mm) of drawing segments in generated G-code.
pub fn segment_stats(gcode_lines: &[String]) -> (usize, f64) {
    let mut count = 0usize;
    let mut total = 0.0f64;
    let mut last: Option<(f64, f64)> = None;
    for line in gcode_lines {
        let is_g1 = line.starts_with("G1 X");
        let is_g0 = line.starts_with("G0 X");
        if !(is_g1 || is_g0) {
            continue;
        }
        let Some((x, y)) = parse_xy(line) else {
            continue;
        };
        if is_g1 {
            if let Some((lx, ly)) = last {
                count += 1;
                total += (x - lx).hypot(y - ly);
            }
        }
        last = Some((x, y));
    }
    (count, if count > 0 { total / count as f64 } else { 0.0 })
}

fn parse_xy(line: &str) -> Option<(f64, f64)> {
    let x = line.split_once(" X")?.1.split_whitespace().next()?;
    let rest = line.split_once(" Y")?.1;
    let y = rest.split_whitespace().next()?;
    Some((x.parse().ok()?, y.parse().ok()?))
}

/// Rough plot-time estimate for one layer, minutes.
pub fn estimate_time_minutes(layer: &ColorLayer, s: &JobSettings) -> f64 {
    let mut draw = 0.0f64;
    for pl in &layer.polylines {
        for w in pl.windows(2) {
            draw += w[0].distance(w[1]);
        }
    }
    let lifts = layer.polylines.len() as f64;
    let z_travel = lifts * 2.0 * (s.pen_up_z - s.pen_down_z).abs();
    draw / s.draw_feed.max(1.0) + z_travel / s.z_feed.max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
      <rect x="10" y="10" width="20" height="20" fill="none" stroke="#ff0000"/>
      <circle cx="50" cy="50" r="15" fill="#0000ff"/>
      <path d="M 80 80 L 90 80 L 90 90 Z" fill="#00ff00"/>
    </svg>"##;

    #[test]
    fn parses_and_groups_by_color() {
        let art = load_svg_str(SAMPLE, 0.05, "sample".into()).unwrap();
        assert_eq!(art.layers.len(), 3);
        assert!(art.width() > 0.0 && art.height() > 0.0);
        // Coordinates are millimetres in the SVG's own system: the
        // sample's rect starts at user-unit (10,10), i.e. 10 px =
        // 10 * 25.4/96 mm, so the bbox starts there too.
        let mm = 10.0 / USER_UNITS_PER_MM;
        assert!((art.min_x - mm).abs() < 1e-9);
        assert!((art.min_y - mm).abs() < 1e-9);
        // The page is the viewBox "0 0 100 100", converted to mm.
        assert_eq!(art.page_x, 0.0);
        assert_eq!(art.page_y, 0.0);
        let page = 100.0 / USER_UNITS_PER_MM;
        assert!((art.page_w - page).abs() < 1e-9);
        assert!((art.page_h - page).abs() < 1e-9);
        let colors: Vec<&str> = art.layers.iter().map(|l| l.color.as_str()).collect();
        assert!(colors.contains(&"#ff0000"));
        assert!(colors.contains(&"#0000ff"));
        assert!(colors.contains(&"#00ff00"));
        // Largest layer first.
        assert_eq!(
            art.layers[0].polylines.len(),
            art.layers.iter().map(|l| l.polylines.len()).max().unwrap()
        );
    }

    #[test]
    fn a4_authored_in_px_loads_as_210x297_mm() {
        // Unitless width/height are px at 96 dpi (CSS/SVG spec): A4 in px.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="793.7017873408344" height="1122.52109923918" viewBox="0 0 793.7017873408344 1122.52109923918">
          <rect x="0" y="0" width="793.7017873408344" height="1122.52109923918" fill="none" stroke="#000000"/>
        </svg>"##;
        let art = load_svg_str(svg, 0.05, "a4px".into()).unwrap();
        assert!((art.page_w - 210.0).abs() < 0.01, "page_w {}", art.page_w);
        assert!((art.page_h - 297.0).abs() < 0.01, "page_h {}", art.page_h);
        assert!((art.max_x - 210.0).abs() < 0.01, "max_x {}", art.max_x);
        assert!((art.max_y - 297.0).abs() < 0.01, "max_y {}", art.max_y);
    }

    #[test]
    fn a4_authored_in_mm_loads_as_210x297_mm() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="210mm" height="297mm" viewBox="0 0 210 297">
          <rect x="0" y="0" width="210" height="297" fill="none" stroke="#000000"/>
        </svg>"##;
        let art = load_svg_str(svg, 0.05, "a4mm".into()).unwrap();
        assert!((art.page_w - 210.0).abs() < 0.01, "page_w {}", art.page_w);
        assert!((art.page_h - 297.0).abs() < 0.01, "page_h {}", art.page_h);
        assert!((art.max_x - 210.0).abs() < 0.01, "max_x {}", art.max_x);
        assert!((art.max_y - 297.0).abs() < 0.01, "max_y {}", art.max_y);
    }

    #[test]
    fn group_translate_is_applied_in_user_units() {
        // translate(10 20) on a px-authored viewBox: 10 px = 10 * 25.4/96
        // mm, NOT 10 mm. Guards the to_mm * transform composition order.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <g transform="translate(10 20)">
            <rect x="0" y="0" width="5" height="5" fill="none" stroke="#000000"/>
          </g>
        </svg>"##;
        let art = load_svg_str(svg, 0.05, "t".into()).unwrap();
        let mm = 10.0 / USER_UNITS_PER_MM;
        let mm_y = 20.0 / USER_UNITS_PER_MM;
        // Bbox (from abs_bounding_box) and polylines must agree and both
        // reflect the translate in mm.
        assert!((art.min_x - mm).abs() < 1e-6, "min_x {}", art.min_x);
        assert!((art.min_y - mm_y).abs() < 1e-6, "min_y {}", art.min_y);
        let first = art.layers[0].polylines[0][0];
        assert!((first.x - mm).abs() < 1e-6, "first.x {}", first.x);
        assert!((first.y - mm_y).abs() < 1e-6, "first.y {}", first.y);
    }

    #[test]
    fn rejects_empty_svg() {
        assert!(load_svg_str(
            "<svg xmlns='http://www.w3.org/2000/svg'/>",
            0.05,
            "e".into()
        )
        .is_err());
    }

    #[test]
    fn rdp_removes_collinear_points() {
        let pts: Vec<Point> = [(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (3.0, 0.0)]
            .iter()
            .map(|p| Point::new(p.0, p.1))
            .collect();
        let out = simplify_polyline(&pts, 1e-6);
        assert_eq!(out.len(), 2);
        // A point off the line must survive.
        let pts2: Vec<Point> = [(0.0, 0.0), (1.0, 0.6), (2.0, 0.0)]
            .iter()
            .map(|p| Point::new(p.0, p.1))
            .collect();
        let out2 = simplify_polyline(&pts2, 0.1);
        assert_eq!(out2.len(), 3);
    }

    #[test]
    fn layer_gcode_shape() {
        let art = load_svg_str(SAMPLE, 0.05, "s".into()).unwrap();
        let s = JobSettings::default();
        let layer = &art.layers[0];
        let lines = generate_layer_gcode(layer, &s);
        assert!(lines.iter().any(|l| l == "G21" || l.starts_with("G0 X"))); // travel present
        assert!(lines.iter().any(|l| l.starts_with("G1 Z5 F5000"))); // pen down
        assert!(lines.iter().any(|l| l.starts_with("G1 Z0.5 F5000"))); // pen up
        assert!(lines
            .iter()
            .any(|l| l.starts_with("G1 X") && l.contains(" F2000")));
        let (count, avg) = segment_stats(&lines);
        assert!(count > 0);
        assert!(avg > 0.0);
        assert!(estimate_time_minutes(layer, &s) > 0.0);
    }

    #[test]
    fn gcode_is_in_machine_space() {
        // Machine +Y is up and the artwork is inset by the safety
        // margin (default 5): every plotted X >= 5 and Y <= -5.
        let art = load_svg_str(SAMPLE, 0.05, "s".into()).unwrap();
        let s = JobSettings::default();
        let lines = generate_layer_gcode(&art.layers[0], &s);
        let mut any = false;
        for line in &lines {
            if line.starts_with("G0 X") || line.starts_with("G1 X") {
                let (x, y) = parse_xy(line).unwrap();
                assert!(x >= 5.0 - 1e-9, "machine X must be >= margin: {line}");
                assert!(y <= -5.0 + 1e-9, "machine Y must be <= -margin: {line}");
                any = true;
            }
        }
        assert!(any);
    }

    #[test]
    fn export_header_parks_and_pauses_footer_returns() {
        let s = JobSettings::default(); // parks at (5, -5)
        let head = export_header_gcode(&s);
        assert!(head.iter().any(|l| l == "G21"));
        assert!(head.contains(&"G0 X5 Y-5".to_string()));
        assert!(head.iter().any(|l| l.starts_with("M0")));
        let foot = footer_gcode(&s);
        assert_eq!(foot.last().unwrap(), "G0 X5 Y-5");
    }

    #[test]
    fn number_formatting() {
        assert_eq!(fmt_num(10.0), "10");
        assert_eq!(fmt_num(0.5), "0.5");
        assert_eq!(fmt_num(12.3456), "12.346");
        assert_eq!(fmt_num(-0.25), "-0.25");
    }

    const DOT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
      <path d="M 50 50" fill="none" stroke="#ff0000" stroke-linecap="round"/>
    </svg>"##;

    #[test]
    fn move_only_path_becomes_a_dot() {
        // A move-only path is dropped by usvg; puffing recovers it.
        // This SVG contains nothing else, so it also proves a
        // dots-only document no longer errors out.
        let art = load_svg_str(DOT, 0.05, "dot".into()).unwrap();
        assert_eq!(art.total_polylines(), 1);
        assert_eq!(art.layers[0].color, "#ff0000");
        let pl = &art.layers[0].polylines[0];
        assert_eq!(pl.len(), 1, "a dot is a single-point polyline");
        let mm = 50.0 / USER_UNITS_PER_MM;
        assert!((pl[0].x - mm).abs() < 1e-6, "x {}", pl[0].x);
        assert!((pl[0].y - mm).abs() < 1e-6, "y {}", pl[0].y);
    }

    #[test]
    fn dot_gcode_is_pen_cycle_without_xy_moves() {
        let art = load_svg_str(DOT, 0.05, "dot".into()).unwrap();
        let s = JobSettings::default();
        let lines = generate_layer_gcode(&art.layers[0], &s);
        // Travel to the dot, pen down, pen up; no drawing moves.
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].starts_with("G0 X"), "{}", lines[0]);
        assert!(lines[1].starts_with("G1 Z5 F5000"), "{}", lines[1]);
        assert!(lines[2].starts_with("G1 Z0.5 F5000"), "{}", lines[2]);
    }

    #[test]
    fn zero_length_shapes_become_dots() {
        // These survive usvg (>= 2 verbs) but flatten to a single point.
        for (name, body) in [
            (
                "zero_line",
                r##"<path d="M 50 50 L 50 50" fill="none" stroke="#000000"/>"##,
            ),
            (
                "zero_line_el",
                r##"<line x1="50" y1="50" x2="50" y2="50" stroke="#000000"/>"##,
            ),
            (
                "move_close",
                r##"<path d="M 50 50 Z" fill="none" stroke="#000000"/>"##,
            ),
        ] {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">{body}</svg>"##
            );
            let art = load_svg_str(&svg, 0.05, name.into()).unwrap();
            assert_eq!(art.total_polylines(), 1, "{name}");
            assert_eq!(art.layers[0].polylines[0].len(), 1, "{name}");
        }
    }

    #[test]
    fn multi_move_path_becomes_multiple_dots() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <path d="M 10 10 M 20 20" fill="none" stroke="#000000"/>
        </svg>"##;
        let art = load_svg_str(svg, 0.05, "multi".into()).unwrap();
        assert_eq!(art.total_polylines(), 2);
        assert!(art.layers[0].polylines.iter().all(|pl| pl.len() == 1));
    }

    #[test]
    fn dot_inside_transformed_group_lands_at_transformed_position() {
        // The puffed path stays in place in the source, so usvg
        // resolves the group transform for it.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <g transform="translate(10 20)">
            <path d="M 50 50" fill="none" stroke="#000000"/>
          </g>
        </svg>"##;
        let art = load_svg_str(svg, 0.05, "t".into()).unwrap();
        let pl = &art.layers[0].polylines[0];
        assert_eq!(pl.len(), 1);
        let mm_x = 60.0 / USER_UNITS_PER_MM;
        let mm_y = 70.0 / USER_UNITS_PER_MM;
        assert!((pl[0].x - mm_x).abs() < 1e-6, "x {}", pl[0].x);
        assert!((pl[0].y - mm_y).abs() < 1e-6, "y {}", pl[0].y);

        // viewBox -> viewport scaling applies to dots too.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200" viewBox="0 0 100 100">
          <path d="M 50 50" fill="none" stroke="#000000"/>
        </svg>"##;
        let art = load_svg_str(svg, 0.05, "vb".into()).unwrap();
        let pl = &art.layers[0].polylines[0];
        assert_eq!(pl.len(), 1);
        let mm = 100.0 / USER_UNITS_PER_MM;
        assert!((pl[0].x - mm).abs() < 1e-6, "x {}", pl[0].x);
        assert!((pl[0].y - mm).abs() < 1e-6, "y {}", pl[0].y);
    }

    #[test]
    fn dot_color_comes_from_style_attribute() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <path d="M 50 50" style="fill:none;stroke:#00ff00"/>
        </svg>"##;
        let art = load_svg_str(svg, 0.05, "s".into()).unwrap();
        assert_eq!(art.layers[0].color, "#00ff00");
        assert_eq!(art.layers[0].polylines[0].len(), 1);
    }

    #[test]
    fn move_only_path_with_unreferenced_id_is_recovered() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <path id="dot1" d="M 50 50" fill="none" stroke="#000000"/>
        </svg>"##;
        let art = load_svg_str(svg, 0.05, "id".into()).unwrap();
        assert_eq!(art.total_polylines(), 1);
        assert_eq!(art.layers[0].polylines[0].len(), 1);
    }

    #[test]
    fn dots_in_defs_and_with_referenced_ids_are_left_alone() {
        // A dot inside <defs> is not rendered directly; puffing it
        // would change what <use> clones render, so it stays dropped.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <defs><path d="M 50 50" fill="none" stroke="#000000"/></defs>
          <rect x="10" y="10" width="20" height="20" fill="none" stroke="#000000"/>
        </svg>"##;
        let art = load_svg_str(svg, 0.05, "defs".into()).unwrap();
        assert_eq!(art.total_polylines(), 1);
        assert!(art.layers[0].polylines[0].len() >= 2);

        // An id referenced by <use> must not be overwritten.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <path id="dot1" d="M 50 50" fill="none" stroke="#000000"/>
          <use href="#dot1" x="10" y="10"/>
          <rect x="10" y="10" width="20" height="20" fill="none" stroke="#000000"/>
        </svg>"##;
        let art = load_svg_str(svg, 0.05, "ref".into()).unwrap();
        assert_eq!(art.total_polylines(), 1);
        assert!(art.layers[0].polylines[0].len() >= 2);
    }
}
