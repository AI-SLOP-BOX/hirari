use crate::ameui::*;
use crate::ui_shared::arrange_model::hitpoint_timeline_offset;

pub(super) fn draw_arrange_track_icon(
    scene: &mut vello::Scene,
    track_name: &str,
    size: f64,
    x: f64,
    y: f64,
    color: Color,
) {
    // Authored SVG pictograms are shared by arrangement headers and mixer
    // channel badges so each instrument keeps one consistent silhouette.
    let svg = match track_name {
        "Drums" => include_str!("../../../../resources/icons/tracks/drum.svg"),
        "Bass" => include_str!("../../../../resources/icons/tracks/bass.svg"),
        "Guitar L" | "Guitar R" => {
            include_str!("../../../../resources/icons/tracks/guitar.svg")
        }
        "Sub" => include_str!("../../../../resources/icons/tracks/sub.svg"),
        "Chords" => include_str!("../../../../resources/icons/tracks/keyboard.svg"),
        "Lead" => include_str!("../../../../resources/icons/tracks/lead.svg"),
        "Pads" => include_str!("../../../../resources/icons/tracks/layer-group.svg"),
        "Vocals" => include_str!("../../../../resources/icons/tracks/microphone.svg"),
        "BGV" => include_str!("../../../../resources/icons/tracks/people-group.svg"),
        _ => include_str!("../../../../resources/icons/tracks/sparkles.svg"),
    };
    let Some((_, box_and_rest)) = svg.split_once("viewBox=\"") else {
        return;
    };
    let Some((view_box, _)) = box_and_rest.split_once('\"') else {
        return;
    };
    let values = view_box
        .split_ascii_whitespace()
        .filter_map(|value| value.parse::<f64>().ok())
        .collect::<Vec<_>>();
    if values.len() != 4 || values[2] <= 0.0 || values[3] <= 0.0 {
        return;
    }

    let scale = (size / values[2]).min(size / values[3]);
    let offset_x = x + (size - values[2] * scale) * 0.5;
    let offset_y = y + (size - values[3] * scale) * 0.5;
    let fit = Affine::translate((offset_x, offset_y))
        * Affine::scale(scale)
        * Affine::translate((-values[0], -values[1]));
    let root_width = svg
        .split_once('>')
        .and_then(|(tag, _)| svg_attribute(tag, "stroke-width"))
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(1.9);
    let mut remainder = svg;
    while let Some((_, rest)) = remainder.split_once("<path") {
        let Some((tag, rest)) = rest.split_once('>') else {
            break;
        };
        remainder = rest;
        let Some(data) = svg_attribute(tag, "d") else {
            continue;
        };
        let stroke_width = svg_attribute(tag, "stroke-width")
            .and_then(|value| value.parse::<f64>().ok())
            .unwrap_or(root_width);
        if let Ok(path) = vello::kurbo::BezPath::from_svg(data) {
            scene.stroke(
                &Stroke::new(stroke_width)
                    .with_caps(vello::kurbo::Cap::Round)
                    .with_join(vello::kurbo::Join::Round),
                fit,
                color,
                None,
                &path,
            );
        }
    }
}

fn svg_attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    tag.split_once(&key)?
        .1
        .split_once('\"')
        .map(|(value, _)| value)
}

pub(super) fn svg_paths(source: &str) -> Vec<vello::kurbo::BezPath> {
    let mut paths = Vec::new();
    let mut remainder = source;
    while let Some((_, rest)) = remainder.split_once(" d=\"") {
        let Some((data, rest)) = rest.split_once('\"') else {
            break;
        };
        remainder = rest;
        if let Ok(path) = vello::kurbo::BezPath::from_svg(data) {
            paths.push(path);
        }
    }
    paths
}

fn section_chip_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| {
            svg_paths(include_str!(
                "../../../../resources/arrangement/section_chip.svg"
            ))
        })
        .as_slice()
}

fn track_control_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| {
            svg_paths(include_str!(
                "../../../../resources/arrangement/track_control.svg"
            ))
        })
        .as_slice()
}

/// UI mirror of the core's `fade_curve_code`: the gain envelope of a
/// fade-in at `t` (0 at the clip edge, 1 at the end of the fade zone).
/// Unknown codes fall back to Linear, like the core's default.
fn fade_curve_shape(t: f32, shape: u8) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match shape {
        1 => t * t * (3.0 - 2.0 * t),
        2 => t * t,
        3 => (t * std::f32::consts::FRAC_PI_2).sin(),
        _ => t,
    }
}

/// Polyline segments sampling each fade wedge's curve boundary.
const FADE_WEDGE_SAMPLES: usize = 16;

fn clip_body_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../../resources/arrangement/clip_body.svg")))
        .as_slice()
}include!("overview_window.rs");


#[cfg(test)]
mod navigation_tests {
    include!("pointer.rs");
    include!("pencil_edits_new_and_legacy_midi_lanes_and_survives_reopening.rs");
    include!("arrange_group_move_midi_clips_is_one_undo.rs");
    include!("clip_level_drags_commit_once_and_cancel_without_editing_the_engine.rs");
}
