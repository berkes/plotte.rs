use config::JobSettings;
use grbl::gcode::{BoundingBox, Program};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PreviewSettings {
    pub(crate) machine_width: f64,
    pub(crate) machine_height: f64,
    pub(crate) pen_up_z: f64,
    pub(crate) pen_down_z: f64,
}

impl From<&JobSettings> for PreviewSettings {
    fn from(settings: &JobSettings) -> Self {
        Self {
            machine_width: settings.machine_width_mm,
            machine_height: settings.machine_height_mm,
            pen_up_z: settings.pen_up_z,
            pen_down_z: settings.pen_down_z,
        }
    }
}

#[derive(Debug)]
pub(crate) struct PreviewSegment {
    pub(crate) start: [f64; 2],
    pub(crate) end: [f64; 2],
    pub(crate) z: f64,
    pub(crate) previous_z: f64,
    pub(crate) length: f64,
}

#[derive(Debug)]
pub(crate) struct PreviewPreparation {
    pub(crate) settings: PreviewSettings,
    pub(crate) origin_unknown: bool,
    pub(crate) drawing_bounds: Option<BoundingBox>,
    pub(crate) min_x: f64,
    pub(crate) max_x: f64,
    pub(crate) min_y: f64,
    pub(crate) max_y: f64,
    pub(crate) path_len: f64,
    pub(crate) segments: Vec<PreviewSegment>,
}

impl PreviewPreparation {
    pub(crate) fn new(program: &Program, settings: &JobSettings) -> Self {
        let preview_settings = PreviewSettings::from(settings);
        let drawing_bounds = program.bounding_box();
        let mut min_x = 0.0_f64;
        let mut max_x = if program.origin_unknown {
            0.0
        } else {
            settings.machine_width_mm
        };
        let mut min_y = if program.origin_unknown {
            0.0
        } else {
            -settings.machine_height_mm
        };
        let mut max_y = 0.0_f64;
        if let Some(bounds) = drawing_bounds {
            min_x = min_x.min(bounds.min_x);
            max_x = max_x.max(bounds.max_x);
            min_y = min_y.min(bounds.min_y);
            max_y = max_y.max(bounds.max_y);
        }

        let mut start = [0.0, 0.0];
        let mut previous_z = 0.0;
        let mut path_len = 0.0;
        let mut segments = Vec::with_capacity(program.moves.len());
        for mv in &program.moves {
            let position = mv.display_position();
            min_x = min_x.min(position[0]);
            max_x = max_x.max(position[0]);
            min_y = min_y.min(position[1]);
            max_y = max_y.max(position[1]);
            let end = [position[0], position[1]];
            let length = (end[0] - start[0])
                .hypot(end[1] - start[1])
                .hypot(position[2] - previous_z);
            path_len += length;
            segments.push(PreviewSegment {
                start,
                end,
                z: position[2],
                previous_z,
                length,
            });
            start = end;
            previous_z = position[2];
        }

        Self {
            settings: preview_settings,
            origin_unknown: program.origin_unknown,
            drawing_bounds,
            min_x,
            max_x,
            min_y,
            max_y,
            path_len,
            segments,
        }
    }
}
