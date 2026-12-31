use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use config::JobSettings;
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Color32, Shape};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gui::app::PlotterApp;

static NEXT_FILE_ID: AtomicUsize = AtomicUsize::new(0);

struct TestFile(PathBuf);

impl TestFile {
    fn new(contents: &str) -> Self {
        let id = NEXT_FILE_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "plotte-rs-gcode-preview-{}-{id}.gcode",
            std::process::id()
        ));
        std::fs::write(&path, contents).expect("write G-code fixture");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn wait_for_gcode(app: &mut PlotterApp) {
    for _ in 0..100 {
        app.poll_gcode_loading();
        if !app.gcode_loading() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("G-code loading did not finish");
}

fn render(app: &mut PlotterApp) -> egui::FullOutput {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 700.0),
        )),
        ..egui::RawInput::default()
    };
    ctx.run(input, |ctx| {
        gui::theme::install_theme(ctx);
        gui::theme::install_icons(ctx);
        gui::shell::ui(app, ctx);
    })
}

fn text_labels(output: &egui::FullOutput) -> Vec<&str> {
    output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        })
        .collect()
}

#[test]
fn svg_artwork_without_gcode_shows_gcode_empty_state() {
    let svg = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("line.svg");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.open_svg(svg);
    for _ in 0..100 {
        app.poll_loader();
        if app.has_artwork() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(app.has_artwork());

    let output = render(&mut app);
    let texts = text_labels(&output);
    assert!(texts.contains(&"Open G-code to see the preview."));
    assert!(!texts.contains(&"Open an SVG to see the preview."));
    assert!(!texts.contains(&"0,0"));
}

#[test]
fn gcode_preview_draws_raw_machine_coordinates_and_bed_warnings() {
    let file = TestFile::new("G21\nG90\nG1 Z5 F100\nG0 X10 Y-10\nG1 Z0\nG1 X20 Y-10\nG0 X30 Y10\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("load G-code fixture");
    wait_for_gcode(&mut app);

    let output = render(&mut app);
    let segments = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            Shape::LineSegment { points, stroke } => Some((points, stroke)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let warnings = segments
        .iter()
        .filter(|(_, stroke)| stroke.color == Color32::RED && stroke.width == 2.0)
        .collect::<Vec<_>>();

    assert_eq!(warnings.len(), 1, "expected one red bed-warning segment");
    let warning = warnings[0].0;
    assert!(warning[0].x < warning[1].x);
    assert!(warning[0].y > warning[1].y);
    assert!(segments.iter().any(|(points, stroke)| {
        stroke.color != Color32::RED
            && (points[0].y - points[1].y).abs() < 0.01
            && points[0].x < points[1].x
            && (points[1].x - warning[0].x).abs() < 0.01
            && (points[1].y - warning[0].y).abs() < 0.01
    }));
}

#[test]
fn g92_unknown_origin_is_visible_and_disables_bed_warnings() {
    let file = TestFile::new("G21\nG90\nG92 X0 Y0\nG1 X10 Y20 F100\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("load G-code fixture");
    wait_for_gcode(&mut app);
    assert!(app.gcode_queue().entries()[0].program.origin_unknown);

    let output = render(&mut app);

    assert!(text_labels(&output)
        .iter()
        .any(|text| text.contains("G92 work origin unknown")));
    assert!(!output.shapes.iter().any(|clipped| match &clipped.shape {
        Shape::Rect(rect) => rect.fill == Color32::from_gray(245),
        _ => false,
    }));
    assert!(!output.shapes.iter().any(|clipped| match &clipped.shape {
        Shape::LineSegment { stroke, .. } => {
            stroke.color == Color32::RED && stroke.width == 2.0
        }
        _ => false,
    }));
}

#[test]
fn g92_established_origin_preview_uses_machine_positions() {
    let file = TestFile::new("G21\nG90\nG1 X290 Y-410 F100\nG92 X0 Y0\nG1 X20 Y-20\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("load G-code fixture");
    wait_for_gcode(&mut app);

    let output = render(&mut app);
    let segments = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            Shape::LineSegment { points, stroke } => Some((points, stroke)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let warnings = segments
        .iter()
        .filter(|(_, stroke)| stroke.color == Color32::RED && stroke.width == 2.0)
        .collect::<Vec<_>>();
    assert_eq!(warnings.len(), 1);
    let warning_end = warnings[0].0[1];

    assert!(
        segments.iter().any(|(points, stroke)| {
            stroke.color != Color32::RED
                && (points[1].x - warning_end.x).abs() < 0.01
                && (points[1].y - warning_end.y).abs() < 0.01
        }),
        "painted path should meet the offset machine-coordinate warning"
    );
}

#[test]
fn gcode_preview_draws_metadata_bounding_box_and_dimensions() {
    let file = TestFile::new(
        "; plotte.rs version: 1\n; plotte.rs drawing-width-mm: 210\n; plotte.rs drawing-height-mm: 297\nG21\nG90\nG0 X10 Y-20 F100\nG1 X30 Y-40\n",
    );
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("load G-code fixture");
    wait_for_gcode(&mut app);

    let output = render(&mut app);
    let bed = output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            Shape::Rect(rect) if rect.fill == Color32::from_gray(245) => Some(rect),
            _ => None,
        })
        .expect("machine bed");
    let bounding_box = output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            Shape::Rect(rect)
                if rect.stroke.color == Color32::DARK_GRAY && rect.stroke.width == 1.0 =>
            {
                Some(rect)
            }
            _ => None,
        })
        .expect("bounding-box outline");

    assert!((bounding_box.rect.left() - bed.rect.left()).abs() < 0.01);
    assert!((bounding_box.rect.top() - bed.rect.top()).abs() < 0.01);
    assert!((bounding_box.rect.width() - bed.rect.width() * (210.0 / 297.0)).abs() < 0.01);
    assert!((bounding_box.rect.height() - bed.rect.height() * (297.0 / 420.0)).abs() < 0.01);

    let texts = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(texts.contains(&"210 mm"));
    assert!(texts.contains(&"297 mm"));
}

#[test]
fn gcode_preview_classifies_pen_state_from_configured_z_bands() {
    let file = TestFile::new(
        "G21\nG90\nG1 Z5 F100\nG0 X10 Y-10\nG1 Z6\nG1 X20 Y-10\nG1 Z20\nG1 X30 Y-10\n",
    );
    let mut app = PlotterApp::with_settings(JobSettings {
        pen_up_z: 0.0,
        pen_down_z: 10.0,
        ..JobSettings::default()
    });
    app.load_gcode(file.path().to_path_buf())
        .expect("load G-code fixture");
    wait_for_gcode(&mut app);

    let output = render(&mut app);
    let segments = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            Shape::LineSegment { points, stroke } if stroke.width == 1.0 => Some((points, stroke)),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert!(segments.iter().any(|(points, stroke)| {
        stroke.color == Color32::GRAY && points[0].x < points[1].x && points[0].y < points[1].y
    }));
    assert!(segments.iter().any(|(points, stroke)| {
        stroke.color == Color32::BLACK
            && (points[0].y - points[1].y).abs() < 0.01
            && points[0].x < points[1].x
    }));
    assert!(segments.iter().any(|(points, stroke)| {
        stroke.color == Color32::DARK_GRAY
            && (points[0].y - points[1].y).abs() < 0.01
            && points[0].x < points[1].x
    }));

    let markers = output
        .shapes
        .iter()
        .filter(|clipped| match &clipped.shape {
            Shape::Circle(circle) => circle.fill == Color32::DARK_GRAY && circle.radius == 3.0,
            _ => false,
        })
        .count();
    assert_eq!(markers, 3);
}

#[test]
fn gcode_preview_uses_idraw_default_pen_positions() {
    let file = TestFile::new("G21\nG90\nG1 Z0.5 F100\nG0 X10 Y-10\nG1 Z5\nG1 X20 Y-10\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("load G-code fixture");
    wait_for_gcode(&mut app);

    let output = render(&mut app);
    let segments = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            Shape::LineSegment { points, stroke } if stroke.width == 1.0 => Some((points, stroke)),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert!(segments.iter().any(|(points, stroke)| {
        stroke.color == Color32::GRAY && points[0].x < points[1].x && points[0].y < points[1].y
    }));
    assert!(segments.iter().any(|(points, stroke)| {
        stroke.color == Color32::BLACK
            && (points[0].y - points[1].y).abs() < 0.01
            && points[0].x < points[1].x
    }));
    let markers = output
        .shapes
        .iter()
        .filter(|clipped| match &clipped.shape {
            Shape::Circle(circle) => circle.fill == Color32::DARK_GRAY && circle.radius == 3.0,
            _ => false,
        })
        .count();
    assert_eq!(markers, 2);
}

#[test]
fn gcode_coverage_slider_reveals_paths_and_pen_markers_without_timing() {
    let file =
        TestFile::new("G21\nG90\nG1 Z0 F100\nG0 X10 Y0\nG1 Z10\nG1 X20 Y0\nG1 Z0\nG0 X30 Y0\n");
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(file.path().to_path_buf())
        .expect("load G-code fixture");
    wait_for_gcode(&mut app);
    let black_length = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::LineSegment { points, stroke }
                    if stroke.color == Color32::BLACK && stroke.width == 1.0 =>
                {
                    Some(points[0].distance(points[1]))
                }
                _ => None,
            })
            .sum::<f32>()
    };
    let marker_count = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .filter(|clipped| match &clipped.shape {
                Shape::Circle(circle) => circle.fill == Color32::DARK_GRAY && circle.radius == 3.0,
                _ => false,
            })
            .count()
    };

    let initial = render(&mut app);
    let full_length = black_length(&initial);
    assert!(full_length > 0.0);
    assert_eq!(marker_count(&initial), 2);

    let mut harness = Harness::new_state(
        |ctx, app: &mut PlotterApp| {
            gui::theme::install_theme(ctx);
            gui::theme::install_icons(ctx);
            gui::shell::ui(app, ctx);
        },
        app,
    );
    harness.run_steps(2);
    assert!(harness.query_by_label("Play").is_none());
    assert_eq!(harness.query_all_by_role(Role::ComboBox).count(), 0);

    harness
        .query_by_role(Role::Slider)
        .expect("path coverage slider")
        .simulate_click();
    harness.run_steps(2);
    let progress = harness
        .query_by_role(Role::Slider)
        .expect("path coverage slider")
        .numeric_value()
        .expect("coverage value");
    assert!((progress - 0.5).abs() < 0.01);

    let selected = render(harness.state_mut());
    let partial_length = black_length(&selected);
    assert!((partial_length - full_length * 0.5).abs() < 1.0);
    assert_eq!(marker_count(&selected), 1);
    assert!(!text_labels(&selected)
        .iter()
        .any(|text| text.starts_with("est ")));
}

#[test]
fn gcode_thumbnails_select_the_previewed_entry() {
    let first = TestFile::new(
        "; plotte.rs version: 1\n; plotte.rs drawing-width-mm: 10\n; plotte.rs drawing-height-mm: 10\nG21\nG90\nG1 X10 Y-10 F100\n",
    );
    let second = TestFile::new(
        "; plotte.rs version: 1\n; plotte.rs drawing-width-mm: 20\n; plotte.rs drawing-height-mm: 20\nG21\nG90\nG1 X20 Y-20 F100\n",
    );
    let mut app = PlotterApp::with_settings(JobSettings::default());
    app.load_gcode(first.path().to_path_buf())
        .expect("load first G-code");
    wait_for_gcode(&mut app);
    app.load_gcode(second.path().to_path_buf())
        .expect("load second G-code");
    wait_for_gcode(&mut app);
    let first_name = app.gcode_queue().entries()[0].name.clone();
    let second_name = app.gcode_queue().entries()[1].name.clone();
    let mut harness = Harness::new_state(
        |ctx, app: &mut PlotterApp| {
            gui::theme::install_theme(ctx);
            gui::theme::install_icons(ctx);
            gui::shell::ui(app, ctx);
        },
        app,
    );
    harness.run_steps(2);

    assert_eq!(harness.state().gcode_queue().active_index(), Some(0));
    let initial = render(harness.state_mut());
    assert!(text_labels(&initial).contains(&"10 mm"));
    harness
        .query_by_label(&second_name)
        .expect("second G-code thumbnail")
        .click();
    harness.run_steps(2);

    assert_eq!(harness.state().gcode_queue().active_index(), Some(1));
    assert!(harness.query_by_label(&first_name).is_some());
    let selected = render(harness.state_mut());
    let texts = text_labels(&selected);
    assert!(texts.contains(&"20 mm"));
    assert!(!texts.contains(&"10 mm"));
}
