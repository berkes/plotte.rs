use plotte_rs_grbl::gcode::{parse, MotionKind, Severity};

#[test]
fn parses_absolute_linear_moves_without_changing_coordinates() {
    let program = parse("G21\nG90\nG0 X1 Y-2 Z0 F100\nG1 X3 Y-4 F100\n")
        .expect("absolute millimetre linear G-code should parse");

    assert_eq!(program.moves.len(), 2);

    let rapid = &program.moves[0];
    assert_eq!(rapid.kind, MotionKind::Rapid);
    assert_eq!((rapid.x, rapid.y, rapid.z), (1.0, -2.0, 0.0));
    assert_eq!(rapid.line, 3);

    let linear = &program.moves[1];
    assert_eq!(linear.kind, MotionKind::Linear);
    assert_eq!((linear.x, linear.y, linear.z), (3.0, -4.0, 0.0));
    assert_eq!(linear.feed, Some(100.0));
    assert_eq!(linear.line, 4);
}

#[test]
fn unsupported_command_becomes_a_located_error_diagnostic() {
    let program = parse("G21\nG90\nG2 X1 Y1\n")
        .expect("unsupported commands should be returned in the program diagnostics");

    assert!(program.moves.is_empty());
    assert_eq!(program.diagnostics.len(), 1);

    let diagnostic = &program.diagnostics[0];
    assert_eq!(diagnostic.severity, Severity::Error);
    assert_eq!(diagnostic.line, 3);
    assert!(diagnostic.message.contains("G2"));
}

#[test]
fn preserves_decimal_coordinates_beyond_f32_precision() {
    let program = parse("G21\nG90\nG1 X12.345678 Y-0.1234567 F100\n")
        .expect("decimal coordinates should parse");

    assert_eq!(program.moves[0].x, 12.345678);
    assert_eq!(program.moves[0].y, -0.1234567);
}

#[test]
fn motion_requires_absolute_millimetre_setup() {
    let program = parse("G0 X1 F100\nG21\nG1 X2 F100\nG90\nG1 X3 F100\n")
        .expect("setup errors should be returned as diagnostics");

    assert_eq!(program.moves.len(), 1);
    assert_eq!(program.moves[0].x, 3.0);
    assert_eq!(program.moves[0].line, 5);
    assert_eq!(program.diagnostics.len(), 3);
    assert_eq!(program.diagnostics[0].line, 1);
    assert_eq!(program.diagnostics[1].line, 1);
    assert_eq!(program.diagnostics[2].line, 3);
    assert!(program
        .diagnostics
        .iter()
        .all(|diagnostic| diagnostic.severity == Severity::Error));
    assert!(program
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.message.contains("G21")));
    assert!(program
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.message.contains("G90")));
}

#[test]
fn linear_motion_requires_positive_modal_feed() {
    let program = parse("G21\nG90\nG1 X1\nG1 X2 F100\nG1 X3\nG1 X4 F0\nG1 X5 F-2\nG1 X6\n")
        .expect("feed errors should be returned as diagnostics");

    assert_eq!(program.moves.len(), 3);
    assert_eq!(program.moves[0].x, 2.0);
    assert_eq!(program.moves[1].x, 3.0);
    assert_eq!(program.moves[1].feed, Some(100.0));
    assert_eq!(program.moves[2].x, 6.0);
    assert_eq!(program.moves[2].feed, Some(100.0));

    assert_eq!(program.diagnostics.len(), 3);
    assert_eq!(program.diagnostics[0].line, 3);
    assert_eq!(program.diagnostics[1].line, 6);
    assert_eq!(program.diagnostics[2].line, 7);
    assert!(program
        .diagnostics
        .iter()
        .all(|diagnostic| diagnostic.severity == Severity::Error
            && diagnostic.message.contains("feed")));
}

#[test]
fn rapid_moves_do_not_require_feed_but_linear_moves_do() {
    let program = parse("G21\nG90\nG0 Z0.5\nG0 X10 Y-10\nG1 X20 Y-10\nG1 X30 Y-10 F2000\n")
        .expect("rapid and linear feed rules should return diagnostics");

    assert_eq!(program.moves.len(), 3);
    assert_eq!(
        program.moves.iter().map(|mv| mv.line).collect::<Vec<_>>(),
        [3, 4, 6]
    );
    assert_eq!(program.moves[0].kind, MotionKind::Rapid);
    assert_eq!(program.moves[0].feed, None);
    assert_eq!(program.moves[1].kind, MotionKind::Rapid);
    assert_eq!(program.moves[1].feed, None);
    assert_eq!(program.moves[2].kind, MotionKind::Linear);
    assert_eq!(program.moves[2].feed, Some(2000.0));

    assert_eq!(program.diagnostics.len(), 1);
    assert_eq!(program.diagnostics[0].severity, Severity::Error);
    assert_eq!(program.diagnostics[0].line, 5);
    assert!(program.diagnostics[0].message.contains("feed"));
}

#[test]
fn feed_only_motion_blocks_update_feed_without_creating_moves() {
    let program = parse("G21\nG90\nG1 F2500\nG0 F3000\nG1 X3 Y-4\nG1 F0\nG1 X5 Y-6\n")
        .expect("feed-only blocks should return diagnostics");

    assert_eq!(
        program.moves.iter().map(|mv| mv.line).collect::<Vec<_>>(),
        [5, 7]
    );
    assert_eq!(program.moves[0].feed, Some(3000.0));
    assert_eq!(program.moves[1].feed, Some(3000.0));
    assert_eq!((program.moves[0].x, program.moves[0].y), (3.0, -4.0));
    assert_eq!((program.moves[1].x, program.moves[1].y), (5.0, -6.0));

    assert_eq!(program.diagnostics.len(), 1);
    assert_eq!(program.diagnostics[0].severity, Severity::Error);
    assert_eq!(program.diagnostics[0].line, 6);
    assert!(program.diagnostics[0].message.contains("feed"));
}

#[test]
fn captures_m0_program_pauses_with_source_lines() {
    let program = parse("G21\nG90\nM0\nG1 X1 F100\nM0\n")
        .expect("M0 is part of the supported standalone contract");

    assert!(program.diagnostics.is_empty());
    assert_eq!(program.moves.len(), 1);
    assert_eq!(program.pauses.len(), 2);
    assert_eq!(program.pauses[0].line, 3);
    assert_eq!(program.pauses[1].line, 5);
}

#[test]
fn syntax_failures_become_located_error_diagnostics() {
    let program = parse("G21\nG90\nG1 Xno\n")
        .expect("syntax failures should be returned in the program diagnostics");

    assert!(program.moves.is_empty());
    assert!(!program.diagnostics.is_empty());
    assert!(program
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.line == 3 && diagnostic.severity == Severity::Error));
}

#[test]
fn unsupported_arguments_become_located_error_diagnostics() {
    let program = parse("G21\nG90\nG1 X1 S100\n")
        .expect("argument failures should be returned in the program diagnostics");

    assert!(program.moves.is_empty());
    assert_eq!(program.diagnostics.len(), 1);
    assert_eq!(program.diagnostics[0].severity, Severity::Error);
    assert_eq!(program.diagnostics[0].line, 3);
    assert!(program.diagnostics[0].message.contains('S'));
}

#[test]
fn bed_warnings_cover_travel_and_drawing_segments_in_raw_coordinates() {
    let program = parse("G21\nG90\nG0 X10 Y10 F100\nG1 X20 Y-20\nG1 X30 Y-30\nG1 X40 Y-40\n")
        .expect("linear toolpath should parse");

    let warnings = program.bed_warnings(100.0, 100.0);

    assert_eq!(warnings.len(), 2);
    assert_eq!(warnings[0].line, 3);
    assert_eq!(warnings[0].start, [0.0, 0.0]);
    assert_eq!(warnings[0].end, [10.0, 10.0]);
    assert_eq!(warnings[1].line, 4);
    assert_eq!(warnings[1].start, [10.0, 10.0]);
    assert_eq!(warnings[1].end, [20.0, -20.0]);
}

#[test]
fn g92_with_unknown_starting_position_warns_and_disables_bed_warnings() {
    let program = parse("G21\nG90\nG92 X0 Y0\nG1 X10 Y20 F100\n")
        .expect("G92 should be returned in the program diagnostics");

    assert!(!program.diagnostics.iter().any(|diagnostic| {
        diagnostic.severity == Severity::Error && diagnostic.message.contains("G92")
    }));
    let warning = program
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.severity == Severity::Warning && diagnostic.line == 3)
        .expect("unknown G92 origin should warn");
    assert!(warning.message.contains("origin"));
    assert!(program.bed_warnings(100.0, 100.0).is_empty());
    assert_eq!(program.moves.len(), 1);
    assert_eq!((program.moves[0].x, program.moves[0].y), (10.0, 20.0));
}

#[test]
fn g92_real_world_header_keeps_origin_warning_without_rapid_feed_errors() {
    let program = parse(
        "G21\nG90\nG92 X0 Y0\nG21\nG90 F2500\nG0 Z0\nG0 X0.014 Y296.986\nG0 Z5.5\nG1 X0.986 Y296.014 F2500.\n",
    )
    .expect("real-world G92 header should parse");

    assert!(program.origin_unknown);
    assert!(!program.diagnostics.iter().any(|diagnostic| {
        diagnostic.severity == Severity::Error && diagnostic.message.contains("unsupported G92")
    }));
    assert!(program.diagnostics.iter().any(|diagnostic| {
        diagnostic.severity == Severity::Warning
            && diagnostic.line == 3
            && diagnostic.message.contains("origin")
    }));
    assert!(!program
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error));
    assert!(program.bed_warnings(297.0, 420.0).is_empty());
    assert_eq!(
        program.moves.iter().map(|mv| mv.line).collect::<Vec<_>>(),
        [6, 7, 8, 9]
    );
}

#[test]
fn g92_applies_offset_after_machine_position_is_established() {
    let program = parse("G21\nG90\nG1 X90 Y-90 F100\nG92 X0 Y0\nG1 X20 Y-20\n")
        .expect("established G92 offset should parse");

    assert!(
        program.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        program.diagnostics
    );
    assert!(!program.origin_unknown);
    assert_eq!(program.moves.len(), 2);
    assert_eq!(program.moves[1].x, 20.0);
    assert_eq!(program.moves[1].y, -20.0);

    let warnings = program.bed_warnings(100.0, 100.0);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].line, 5);
    assert_eq!(warnings[0].start, [90.0, -90.0]);
    assert_eq!(warnings[0].end, [110.0, -110.0]);

    let bounds = program.bounding_box().expect("offset toolpath bounds");
    assert_eq!(bounds.max_x, 110.0);
    assert_eq!(bounds.min_y, -110.0);
}

#[test]
fn bounding_box_includes_origin_and_all_raw_xy_coordinates() {
    let program = parse("G21\nG90\nG0 X10 Y10 F100\nG1 X-5 Y-20\nG1 X30 Y-10\n")
        .expect("linear toolpath should parse");

    let bounds = program
        .bounding_box()
        .expect("a non-empty toolpath has bounds");

    assert_eq!(bounds.min_x, -5.0);
    assert_eq!(bounds.min_y, -20.0);
    assert_eq!(bounds.max_x, 30.0);
    assert_eq!(bounds.max_y, 10.0);
    assert_eq!(bounds.width(), 35.0);
    assert_eq!(bounds.height(), 30.0);
}

#[test]
fn versioned_metadata_overrides_dimensions_at_the_derived_top_left() {
    let program = parse(
        "; plotte.rs version: 1\n; plotte.rs drawing-width-mm: 210\n; plotte.rs drawing-height-mm: 297\nG21\nG90\nG0 X10 Y10 F100\nG1 X30 Y-40\n",
    )
    .expect("versioned metadata should parse");

    assert_eq!(program.metadata.version, Some(1));
    assert!(program.diagnostics.is_empty());

    let bounds = program
        .bounding_box()
        .expect("metadata dimensions have bounds");
    assert_eq!(bounds.min_x, 0.0);
    assert_eq!(bounds.max_x, 210.0);
    assert_eq!(bounds.min_y, -287.0);
    assert_eq!(bounds.max_y, 10.0);
    assert_eq!(bounds.width(), 210.0);
    assert_eq!(bounds.height(), 297.0);
}

#[test]
fn malformed_dimensions_fall_back_with_a_located_warning() {
    let program = parse(
        "; plotte.rs version: 1\n; plotte.rs drawing-width-mm: wide\n; plotte.rs drawing-height-mm: 297\nG21\nG90\nG0 X10 Y10 F100\nG1 X30 Y-40\n",
    )
    .expect("malformed metadata should not reject the toolpath");

    assert_eq!(program.diagnostics.len(), 1);
    assert_eq!(program.diagnostics[0].severity, Severity::Warning);
    assert_eq!(program.diagnostics[0].line, 2);
    assert!(program.diagnostics[0].message.contains("drawing-width-mm"));

    let bounds = program
        .bounding_box()
        .expect("derived bounds remain available");
    assert_eq!(bounds.min_x, 0.0);
    assert_eq!(bounds.max_x, 30.0);
    assert_eq!(bounds.min_y, -40.0);
    assert_eq!(bounds.max_y, 10.0);
}

#[test]
fn incomplete_dimensions_fall_back_with_a_located_warning() {
    let program = parse(
        "; plotte.rs version: 1\n; plotte.rs drawing-width-mm: 210\nG21\nG90\nG0 X10 Y10 F100\nG1 X30 Y-40\n",
    )
    .expect("incomplete metadata should not reject the toolpath");

    assert_eq!(program.diagnostics.len(), 1);
    assert_eq!(program.diagnostics[0].severity, Severity::Warning);
    assert_eq!(program.diagnostics[0].line, 2);
    assert!(program.diagnostics[0].message.contains("together"));

    let bounds = program
        .bounding_box()
        .expect("derived bounds remain available");
    assert_eq!(bounds.width(), 30.0);
    assert_eq!(bounds.height(), 50.0);
}

#[test]
fn dimensions_without_a_version_fall_back_with_a_located_warning() {
    let program = parse(
        "; plotte.rs drawing-width-mm: 210\n; plotte.rs drawing-height-mm: 297\nG21\nG90\nG0 X10 Y10 F100\n",
    )
    .expect("unversioned metadata should not reject the toolpath");

    assert_eq!(program.diagnostics.len(), 1);
    assert_eq!(program.diagnostics[0].severity, Severity::Warning);
    assert_eq!(program.diagnostics[0].line, 2);
    assert!(program.diagnostics[0].message.contains("version: 1"));

    let bounds = program
        .bounding_box()
        .expect("derived bounds remain available");
    assert_eq!(bounds.width(), 10.0);
    assert_eq!(bounds.height(), 10.0);
}
