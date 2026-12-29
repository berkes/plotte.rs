use plotte_rs_grbl::gcode::{parse, MotionKind, Severity};

#[test]
fn parses_absolute_linear_moves_without_changing_coordinates() {
    let program = parse("G21\nG90\nG0 X1 Y-2 Z0\nG1 X3 Y-4 F100\n")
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
