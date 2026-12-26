use super::draw_piano::{
    apply_controller_stroke, begin_piano_controller_drag, begin_piano_note_expression_drag,
    controller_lane_y, controller_stroke_events, controller_value_at_lane_y,
    lane_y_for_note_expression, note_expression_at_lane_y, piano_controller_lane,
    piano_controller_lane_region, piano_lane_rect, piano_note_expression_parameter,
    set_piano_controller_lane, take_piano_controller_drag, take_piano_note_expression_drag,
    velocity_at_lane_y, velocity_bar_x, velocity_note_at, with_piano_controller_drag,
    with_piano_note_expression_drag, PianoControllerDrag, PianoControllerLane,
    PianoControllerStrokePoint, PianoNoteExpressionDrag, PianoNoteExpressionStrokePoint,
};
use crate::ameui::*;

/// Sorted `(track, pitch, start-beat bits, velocity)` keys for an
/// order-insensitive velocity comparison between two note lists,
/// with velocity clamped the way `notes_to_contracts` clamps it on
/// commit — the velocity-drag release uses it to skip the replace
/// (and its undo entry) when a drag changed nothing.
fn velocity_keys(notes: &[PianoNote]) -> Vec<(u32, u8, u32, u8)> {
    let mut keys: Vec<(u32, u8, u32, u8)> = notes
        .iter()
        .map(|note| {
            (
                note.track_id,
                note.pitch,
                note.start_beat.to_bits(),
                note.velocity.clamp(1, 127),
            )
        })
        .collect();
    keys.sort_unstable();
    keys
}

/// Inserts (or replaces) one stroke point, keeping the stroke sorted
/// by pixel column — at most one point per x-pixel column (the
/// thinning rule: a later pass through a column overwrites it).
fn push_controller_stroke_point(
    points: &mut Vec<PianoControllerStrokePoint>,
    point: PianoControllerStrokePoint,
) {
    if let Some(existing) = points
        .iter_mut()
        .find(|existing| existing.column_x == point.column_x)
    {
        *existing = point;
        return;
    }
    let at = points.partition_point(|existing| existing.column_x < point.column_x);
    points.insert(at, point);
}

/// Extends an in-flight controller stroke to a new pointer position:
/// every pixel column between the last position and this one gets a
/// point (y interpolated, like the velocity lane painting every note
/// bar it passes), then the exact endpoint overwrites its column.
fn extend_controller_drag(
    drag: &mut PianoControllerDrag,
    geometry: &PianoRollGeometry,
    canvas_height: f32,
    x: f64,
    y: f64,
) {
    let start_x = drag.last_x;
    let start_y = drag.last_y;
    let start_column = start_x.round().max(0.0) as i32;
    let end_column = x.round().max(0.0) as i32;
    if end_column != start_column {
        let direction = (end_column - start_column).signum();
        // One point per column, but a huge jump steps coarser so a
        // single Moved event cannot mint unbounded points.
        let step = (((end_column - start_column).abs() + 4095) / 4096).max(1);
        let mut column = start_column + direction * step;
        while (direction > 0 && column < end_column) || (direction < 0 && column > end_column) {
            let progress = if x == start_x {
                1.0
            } else {
                ((f64::from(column) - start_x) / (x - start_x)).clamp(0.0, 1.0)
            };
            let interp_y = start_y + (y - start_y) * progress;
            push_controller_stroke_point(
                &mut drag.points,
                PianoControllerStrokePoint {
                    column_x: column,
                    beat: f64::from(geometry.beat_at_x(column as f32)),
                    value: controller_value_at_lane_y(canvas_height, drag.lane, interp_y as f32),
                },
            );
            column += direction * step;
        }
    }
    push_controller_stroke_point(
        &mut drag.points,
        PianoControllerStrokePoint {
            column_x: end_column,
            beat: f64::from(geometry.beat_at_x(end_column as f32)),
            value: controller_value_at_lane_y(canvas_height, drag.lane, y as f32),
        },
    );
    drag.last_x = x;
    drag.last_y = y;
}include!("commit_controller_drag.rs");


#[cfg(test)]
mod tests {
    include!("pointer.rs");
    include!("controller_lane_right_click_removes_the_nearest_point.rs");
}
