use std::collections::BTreeMap;

use ::gcode::{Code, CommentKind, Value};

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
    pub machine_position: Option<[f64; 3]>,
}

impl ToolpathMove {
    pub fn display_position(&self) -> [f64; 3] {
        self.machine_position.unwrap_or([self.x, self.y, self.z])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub line: usize,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pause {
    pub line: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    pub version: Option<u32>,
    pub values: BTreeMap<String, String>,
    lines: BTreeMap<String, usize>,
}

impl Metadata {
    fn drawing_size(&self) -> Option<(f64, f64)> {
        if self.version != Some(1) {
            return None;
        }
        let width = self.values.get("drawing-width-mm")?.parse::<f64>().ok()?;
        let height = self.values.get("drawing-height-mm")?.parse::<f64>().ok()?;
        (width.is_finite() && width > 0.0 && height.is_finite() && height > 0.0)
            .then_some((width, height))
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Program {
    pub moves: Vec<ToolpathMove>,
    pub pauses: Vec<Pause>,
    pub diagnostics: Vec<Diagnostic>,
    pub metadata: Metadata,
    pub origin_unknown: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BedWarning {
    pub line: usize,
    pub start: [f64; 2],
    pub end: [f64; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundingBox {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
}

impl BoundingBox {
    pub fn width(&self) -> f64 {
        self.max_x - self.min_x
    }

    pub fn height(&self) -> f64 {
        self.max_y - self.min_y
    }
}

impl Program {
    pub fn bed_warnings(&self, width: f64, height: f64) -> Vec<BedWarning> {
        if self.origin_unknown {
            return Vec::new();
        }
        let mut warnings = Vec::new();
        let mut start = [0.0, 0.0];
        let outside = |point: [f64; 2]| {
            point[0] < 0.0 || point[0] > width || point[1] > 0.0 || point[1] < -height
        };

        for mv in &self.moves {
            let position = mv.display_position();
            let end = [position[0], position[1]];
            if start != end && (outside(start) || outside(end)) {
                warnings.push(BedWarning {
                    line: mv.line,
                    start,
                    end,
                });
            }
            start = end;
        }

        warnings
    }

    pub fn bounding_box(&self) -> Option<BoundingBox> {
        if self.moves.is_empty() {
            return None;
        }

        let mut bounds = BoundingBox {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 0.0,
            max_y: 0.0,
        };
        for mv in &self.moves {
            let position = mv.display_position();
            bounds.min_x = bounds.min_x.min(position[0]);
            bounds.min_y = bounds.min_y.min(position[1]);
            bounds.max_x = bounds.max_x.max(position[0]);
            bounds.max_y = bounds.max_y.max(position[1]);
        }
        if let Some((width, height)) = self.metadata.drawing_size() {
            bounds.max_x = bounds.min_x + width;
            bounds.min_y = bounds.max_y - height;
        }
        Some(bounds)
    }
}

fn push_metadata_warning(program: &mut Program, line: usize, message: String) {
    program.diagnostics.push(Diagnostic {
        severity: Severity::Warning,
        line,
        message,
    });
}

fn parse_metadata_comment(text: &str, line: usize, program: &mut Program) {
    let text = text.trim();
    let Some(rest) = text.strip_prefix("plotte.rs") else {
        return;
    };
    if !rest.chars().next().is_some_and(char::is_whitespace) {
        return;
    }
    let Some((key, value)) = rest.split_once(':') else {
        push_metadata_warning(program, line, "malformed plotte.rs metadata".into());
        return;
    };
    let key = key.trim();
    let value = value.trim();
    if key.is_empty() || value.is_empty() {
        push_metadata_warning(program, line, "malformed plotte.rs metadata".into());
        return;
    }

    program.metadata.lines.insert(key.to_string(), line);
    match key {
        "version" => match value.parse::<u32>() {
            Ok(version) => {
                program.metadata.version = Some(version);
                if version != 1 {
                    push_metadata_warning(
                        program,
                        line,
                        format!("unsupported plotte.rs metadata version {version}"),
                    );
                }
            }
            Err(_) => {
                program.metadata.version = None;
                push_metadata_warning(program, line, "invalid plotte.rs version".into());
            }
        },
        "drawing-width-mm" | "drawing-height-mm" => {
            program
                .metadata
                .values
                .insert(key.to_string(), value.to_string());
            match value.parse::<f64>() {
                Ok(value) if value.is_finite() && value > 0.0 => {}
                _ => push_metadata_warning(program, line, format!("invalid {key}")),
            }
        }
        _ => {
            program
                .metadata
                .values
                .insert(key.to_string(), value.to_string());
        }
    }
}

fn validate_metadata(program: &mut Program) {
    let width_line = program.metadata.lines.get("drawing-width-mm").copied();
    let height_line = program.metadata.lines.get("drawing-height-mm").copied();
    let has_version = program.metadata.lines.contains_key("version");

    match (width_line, height_line) {
        (Some(line), None) | (None, Some(line)) => push_metadata_warning(
            program,
            line,
            "drawing-width-mm and drawing-height-mm must be provided together".into(),
        ),
        (Some(width_line), Some(height_line)) if !has_version => push_metadata_warning(
            program,
            width_line.max(height_line),
            "drawing dimensions require plotte.rs version: 1".into(),
        ),
        _ => {}
    }
}

fn argument_value(source: &str, argument: &::gcode::Argument) -> Result<f64, String> {
    match &argument.value {
        Value::Literal(_) => {
            let text = source
                .get(argument.span.start..argument.span.end())
                .ok_or_else(|| "invalid argument span".to_string())?;
            text.get(1..)
                .unwrap_or_default()
                .parse::<f64>()
                .map_err(|_| format!("invalid numeric argument {text}"))
        }
        Value::Variable(_) => Err("variable arguments are unsupported".into()),
        _ => Err("unsupported argument value".into()),
    }
}

pub fn parse(source: &str) -> Result<Program, String> {
    let parsed = match ::gcode::parse(source) {
        Ok(parsed) => parsed,
        Err(errors) => {
            return Ok(Program {
                diagnostics: errors
                    .iter()
                    .map(|error| Diagnostic {
                        severity: Severity::Error,
                        line: error.span.line + 1,
                        message: error.kind.to_string(),
                    })
                    .collect(),
                ..Program::default()
            });
        }
    };
    let mut program = Program::default();
    let mut position = [0.0; 3];
    let mut machine_position = None;
    let mut offset = [0.0; 3];
    let mut feed = None;
    let mut millimetres = false;
    let mut absolute = false;

    for block in parsed.blocks {
        let line = block.span.line + 1;
        for comment in block.comments {
            if matches!(comment.kind, CommentKind::Semicolon) {
                parse_metadata_comment(&comment.value, line, &mut program);
            }
        }
        for code in block.codes {
            match code {
                Code::General(code) if code.number.minor().is_none() => match code.number.major() {
                    21 => millimetres = true,
                    90 => absolute = true,
                    0 | 1 => {
                        let mut setup_valid = true;
                        if !millimetres {
                            program.diagnostics.push(Diagnostic {
                                severity: Severity::Error,
                                line,
                                message: "motion requires G21 millimetre units".into(),
                            });
                            setup_valid = false;
                        }
                        if !absolute {
                            program.diagnostics.push(Diagnostic {
                                severity: Severity::Error,
                                line,
                                message: "motion requires G90 absolute distance mode".into(),
                            });
                            setup_valid = false;
                        }
                        if !setup_valid {
                            continue;
                        }
                        let kind = if code.number.major() == 0 {
                            MotionKind::Rapid
                        } else {
                            MotionKind::Linear
                        };
                        let mut next_position = position;
                        let mut next_feed = feed;
                        let mut has_axis = false;
                        let mut has_feed = false;
                        let mut valid = true;
                        for argument in code.args {
                            let value = match argument_value(source, &argument) {
                                Ok(value) => value,
                                Err(message) => {
                                    program.diagnostics.push(Diagnostic {
                                        severity: Severity::Error,
                                        line,
                                        message,
                                    });
                                    valid = false;
                                    break;
                                }
                            };
                            match argument.letter.to_ascii_uppercase() {
                                'X' => {
                                    next_position[0] = value;
                                    has_axis = true;
                                }
                                'Y' => {
                                    next_position[1] = value;
                                    has_axis = true;
                                }
                                'Z' => {
                                    next_position[2] = value;
                                    has_axis = true;
                                }
                                'F' => {
                                    has_feed = true;
                                    if value.is_finite() && value > 0.0 {
                                        next_feed = Some(value);
                                    } else {
                                        program.diagnostics.push(Diagnostic {
                                            severity: Severity::Error,
                                            line,
                                            message: "feed rate must be positive and finite".into(),
                                        });
                                        valid = false;
                                        break;
                                    }
                                }
                                letter => {
                                    program.diagnostics.push(Diagnostic {
                                        severity: Severity::Error,
                                        line,
                                        message: format!("unsupported argument {letter}"),
                                    });
                                    valid = false;
                                    break;
                                }
                            }
                        }
                        if valid && !has_axis && has_feed {
                            feed = next_feed;
                            continue;
                        }
                        if valid && kind == MotionKind::Linear && next_feed.is_none() {
                            program.diagnostics.push(Diagnostic {
                                severity: Severity::Error,
                                line,
                                message: "motion requires a positive modal feed rate".into(),
                            });
                            valid = false;
                        }
                        if valid {
                            let next_machine_position = if program.origin_unknown {
                                None
                            } else {
                                let machine = [
                                    next_position[0] + offset[0],
                                    next_position[1] + offset[1],
                                    next_position[2] + offset[2],
                                ];
                                machine_position = Some(machine);
                                Some(machine)
                            };
                            position = next_position;
                            feed = next_feed;
                            program.moves.push(ToolpathMove {
                                kind,
                                x: position[0],
                                y: position[1],
                                z: position[2],
                                feed,
                                line,
                                machine_position: next_machine_position,
                            });
                        }
                    }
                    92 => {
                        let mut next_position = position;
                        let mut valid = true;
                        for argument in code.args {
                            let value = match argument_value(source, &argument) {
                                Ok(value) => value,
                                Err(message) => {
                                    program.diagnostics.push(Diagnostic {
                                        severity: Severity::Error,
                                        line,
                                        message,
                                    });
                                    valid = false;
                                    break;
                                }
                            };
                            match argument.letter.to_ascii_uppercase() {
                                'X' => next_position[0] = value,
                                'Y' => next_position[1] = value,
                                'Z' => next_position[2] = value,
                                letter => {
                                    program.diagnostics.push(Diagnostic {
                                        severity: Severity::Error,
                                        line,
                                        message: format!("unsupported argument {letter}"),
                                    });
                                    valid = false;
                                    break;
                                }
                            }
                        }
                        if valid {
                            position = next_position;
                            match machine_position {
                                Some(current) if !program.origin_unknown => {
                                    for axis in 0..3 {
                                        offset[axis] = current[axis] - next_position[axis];
                                    }
                                }
                                _ => {
                                    program.origin_unknown = true;
                                    machine_position = None;
                                    program.diagnostics.push(Diagnostic {
                                        severity: Severity::Warning,
                                        line,
                                        message: "G92 work origin is unknown until a machine position is established; bed warnings are disabled".into(),
                                    });
                                }
                            }
                        }
                    }
                    major => {
                        program.diagnostics.push(Diagnostic {
                            severity: Severity::Error,
                            line,
                            message: format!("unsupported G{major} command"),
                        });
                    }
                },
                Code::Miscellaneous(code)
                    if code.number.minor().is_none()
                        && code.number.major() == 0
                        && code.args.is_empty() =>
                {
                    program.pauses.push(Pause { line });
                }
                _ => program.diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    line,
                    message: "unsupported command".into(),
                }),
            }
        }
    }

    validate_metadata(&mut program);
    Ok(program)
}
