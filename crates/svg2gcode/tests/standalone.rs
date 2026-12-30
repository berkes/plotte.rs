use config::JobSettings;
use kurbo::Point;
use std::path::Path;

use plotte_rs_svg2gcode::{
    standalone_filename, standalone_layer_gcode, ColorLayer, StandaloneMetadata,
};

#[test]
fn standalone_layer_contains_metadata_and_complete_job() {
    let layer = ColorLayer {
        color: "#ff0000".into(),
        polylines: vec![vec![Point::new(0.0, 0.0), Point::new(10.0, 10.0)]],
    };
    let metadata = StandaloneMetadata {
        source_svg: "/tmp/My drawing.svg".into(),
        generated_utc: "2026-12-30T23:00:00Z".into(),
        layer_name: "#ff0000".into(),
        pen_name: Some("Red pen".into()),
    };

    let lines = standalone_layer_gcode(
        &layer,
        &JobSettings::default(),
        &metadata,
        Some((210.0, 297.0)),
    );
    let source = lines.join("\n");

    assert!(source.contains("; plotte.rs version: 1\n"));
    assert!(source.contains("; plotte.rs source-svg: /tmp/My drawing.svg\n"));
    assert!(source.contains("; plotte.rs generated-utc: 2026-12-30T23:00:00Z\n"));
    assert!(source.contains("; plotte.rs layer-name: #ff0000\n"));
    assert!(source.contains("; plotte.rs pen-name: Red pen\n"));
    assert!(source.contains("; plotte.rs color: #ff0000\n"));
    assert!(source.contains("; plotte.rs drawing-width-mm: 210\n"));
    assert!(source.contains("; plotte.rs drawing-height-mm: 297\n"));
    assert!(source.contains("G21\nG90\n"));
    assert!(source.contains("M0 ; parked at start position"));
    assert!(source.contains("G1 X15 Y-15 F2000"));
    assert!(lines
        .last()
        .is_some_and(|line| line.starts_with("G0 X5 Y-5")));
    assert!(!source.contains('$'));
}

#[test]
fn standalone_layer_sanitizes_metadata_and_omits_invalid_dimensions() {
    let layer = ColorLayer {
        color: "#ff0000".into(),
        polylines: vec![vec![Point::new(0.0, 0.0)]],
    };
    let metadata = StandaloneMetadata {
        source_svg: "first\nsecond".into(),
        generated_utc: "2026-12-30T23:00:00Z".into(),
        layer_name: "#ff0000".into(),
        pen_name: None,
    };

    let source = standalone_layer_gcode(
        &layer,
        &JobSettings::default(),
        &metadata,
        Some((f64::NAN, 297.0)),
    )
    .join("\n");

    assert!(source.contains("; plotte.rs source-svg: first second\n"));
    assert!(!source.contains("drawing-width-mm"));
    assert!(!source.contains("drawing-height-mm"));
    assert!(!source.contains("pen-name"));
}

#[test]
fn standalone_filename_is_ordered_and_sanitized() {
    assert_eq!(
        standalone_filename(7, Path::new("/tmp/My drawing.svg"), "#ff0000"),
        "007_my-drawing_ff0000.gcode"
    );
    assert_eq!(
        standalone_filename(8, Path::new("/tmp/___ .svg"), "###"),
        "008_svg_layer.gcode"
    );
}
