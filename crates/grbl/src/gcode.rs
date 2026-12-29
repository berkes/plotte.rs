use ::gcode::{Code, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionKind {
    Rapid,
    Linear,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolpathMove {
    pub kind: MotionKind,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub feed: Option<f64>,
    pub line: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub line: usize,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Program {
    pub moves: Vec<ToolpathMove>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn parse(source: &str) -> Result<Program, String> {
    let parsed = ::gcode::parse(source).map_err(|error| format!("{error:?}"))?;
    let mut program = Program::default();
    let mut position = [0.0; 3];
    let mut feed = None;

    for block in parsed.blocks {
        let line = block.span.line + 1;
        for code in block.codes {
            match code {
                Code::General(code) if code.number.minor().is_none() => match code.number.major() {
                    21 | 90 => {}
                    0 | 1 => {
                        let kind = if code.number.major() == 0 {
                            MotionKind::Rapid
                        } else {
                            MotionKind::Linear
                        };
                        for argument in code.args {
                            let value = match argument.value {
                                Value::Literal(value) => f64::from(value),
                                Value::Variable(_) => {
                                    return Err(format!(
                                        "line {line}: variable arguments are unsupported"
                                    ));
                                }
                                _ => {
                                    return Err(format!("line {line}: unsupported argument value"));
                                }
                            };
                            match argument.letter.to_ascii_uppercase() {
                                'X' => position[0] = value,
                                'Y' => position[1] = value,
                                'Z' => position[2] = value,
                                'F' => feed = Some(value),
                                letter => {
                                    return Err(format!(
                                        "line {line}: unsupported argument {letter}"
                                    ));
                                }
                            }
                        }
                        program.moves.push(ToolpathMove {
                            kind,
                            x: position[0],
                            y: position[1],
                            z: position[2],
                            feed,
                            line,
                        });
                    }
                    major => {
                        program.diagnostics.push(Diagnostic {
                            severity: Severity::Error,
                            line,
                            message: format!("unsupported G{major} command"),
                        });
                    }
                },
                _ => program.diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    line,
                    message: "unsupported command".into(),
                }),
            }
        }
    }

    Ok(program)
}
